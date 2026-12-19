//! Sparse node overlay for speculative edits. No payload or edge copies.
use crate::{MindmapError, PendingNodeSpec, ordering::ancestry};
use jellyflow::{
    BranchConnectorStyle, BranchSide, BranchSummary, CanvasPoint, EdgeFacts, EdgeId, GraphId,
    GraphIndexCapabilities, GraphRevisions, GraphSource, GraphValidationError, NodeFacts, NodeId,
    StoreError,
};
use rustc_hash::{FxHashMap, FxHashSet};
use std::collections::BTreeSet;

type SummaryIndex = FxHashMap<NodeId, BTreeSet<NodeId>>;

fn summary_owners(indexed: bool, visit: impl FnOnce(&mut dyn FnMut(NodeId))) -> BTreeSet<NodeId> {
    let mut ids = BTreeSet::new();
    if indexed {
        visit(&mut |owner| {
            ids.insert(owner);
        });
    }
    ids
}

pub(crate) struct Draft<'a> {
    base: &'a dyn GraphSource,
    edits: FxHashMap<NodeId, NodeFacts<'a>>,
    deleted: FxHashSet<NodeId>,
    // Indexed sources need only the lists rewritten by this command.
    lists: FxHashMap<Option<NodeId>, Vec<NodeId>>,
    added: Vec<NodeId>,
    // NodeFacts borrows summaries. Own replacements separately and lend them on reads.
    summaries: FxHashMap<NodeId, Option<BranchSummary>>,
    summaries_by_parent: SummaryIndex,
    summaries_by_target: SummaryIndex,
    detached: BTreeSet<NodeId>,
}
impl<'a> Draft<'a> {
    pub fn new(base: &'a dyn GraphSource) -> Self {
        let mut lists = FxHashMap::default();
        let caps = base.index_capabilities();
        let mut summaries_by_parent = SummaryIndex::default();
        let mut summaries_by_target = SummaryIndex::default();
        if !caps.branch_children || !caps.branch_summaries {
            // The default visitor scans the full graph on every child lookup.
            let mut groups = FxHashMap::<_, Vec<_>>::default();
            base.for_each_node(&mut |n| {
                if let Some(summary) = n.branch_summary {
                    summaries_by_parent
                        .entry(summary.parent)
                        .or_default()
                        .insert(n.id);
                    for &target in &summary.targets {
                        summaries_by_target.entry(target).or_default().insert(n.id);
                    }
                } else if !caps.branch_children {
                    groups
                        .entry(n.branch_parent)
                        .or_default()
                        .push((n.sibling_order, n.id));
                }
            });
            for (parent, mut children) in groups {
                children.sort_unstable();
                lists.insert(parent, children.into_iter().map(|(_, id)| id).collect());
            }
        }
        Self {
            base,
            edits: Default::default(),
            deleted: Default::default(),
            lists,
            added: vec![],
            summaries: Default::default(),
            summaries_by_parent,
            summaries_by_target,
            detached: Default::default(),
        }
    }
    pub fn set_children(&mut self, parent: Option<NodeId>, ids: Vec<NodeId>) {
        if parent.is_none() {
            for id in &ids {
                self.detached.remove(id);
            }
        }
        self.lists.insert(parent, ids);
    }
    pub fn edit(&mut self, id: NodeId) -> Result<&mut NodeFacts<'a>, MindmapError> {
        if self.deleted.contains(&id) {
            return Err(StoreError::MissingNode(id).into());
        }
        Ok(match self.edits.entry(id) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => {
                e.insert(self.base.node(id).ok_or(StoreError::MissingNode(id))?)
            }
        })
    }
    pub fn reparent(
        &mut self,
        id: NodeId,
        parent: Option<NodeId>,
        order: i64,
        side: BranchSide,
    ) -> Result<(), MindmapError> {
        let old = self.node(id).ok_or(StoreError::MissingNode(id))?;
        if parent.is_some() && old.branch_summary.is_some() {
            return Err(invalid_summary(id));
        }
        let previous = old.branch_parent;
        let n = self.edit(id)?;
        n.branch_parent = parent;
        n.sibling_order = order;
        n.branch_side = side;
        if previous != parent {
            self.check_summaries(previous, Some(id))?;
        }
        self.check_summaries(parent, Some(id))
    }

    pub fn check_summaries(
        &mut self,
        parent: Option<NodeId>,
        moved: Option<NodeId>,
    ) -> Result<(), MindmapError> {
        let Some(parent) = parent else { return Ok(()) };
        let owners = summary_owners(true, |visit| {
            self.for_each_branch_summary_child(parent, visit)
        });
        if owners.is_empty() {
            return Ok(());
        }
        // A newly attached child precedes the planner's final reorder.
        if let Some(id) = moved.filter(|&id| {
            self.node(id)
                .is_some_and(|n| n.branch_parent == Some(parent))
        }) {
            let mut children = crate::ordering::children(self, Some(parent));
            if !children.contains(&id) {
                children.push(id);
                self.set_children(Some(parent), children);
            }
        }
        for owner in owners {
            let range = self.node(owner).unwrap().branch_summary.unwrap();
            if range.valid_range(owner, self) {
                continue;
            }
            let mut after = range.clone();
            after.targets.retain(|&id| Some(id) != moved);
            if after.targets.len() == range.targets.len()
                || (!after.targets.is_empty() && !after.valid_range(owner, self))
            {
                return Err(StoreError::InvalidSummary(owner).into());
            }
            self.replace_summary(owner, (!after.targets.is_empty()).then_some(after));
        }
        Ok(())
    }

    pub fn set_connector(
        &mut self,
        id: NodeId,
        connector: Option<BranchConnectorStyle>,
    ) -> Result<(), MindmapError> {
        if connector.is_some_and(|style| !style.is_valid()) {
            return Err(StoreError::InvalidGeometry.into());
        }
        self.edit(id)?.branch_connector = connector;
        Ok(())
    }

    pub fn set_summary(
        &mut self,
        id: NodeId,
        summary: Option<BranchSummary>,
    ) -> Result<(), MindmapError> {
        let node = self.node(id).ok_or(StoreError::MissingNode(id))?;
        if let Some(range) = &summary {
            if node.branch_parent.is_some() || !range.valid_range(id, self) {
                return Err(invalid_summary(id));
            }
            if ancestry(self, range.parent)?.contains(&id) {
                return Err(StoreError::BranchCycle {
                    node: id,
                    parent: range.parent,
                }
                .into());
            }
        }
        self.replace_summary(id, summary);
        Ok(())
    }

    fn replace_summary(&mut self, id: NodeId, next: Option<BranchSummary>) {
        let old = self.node(id).and_then(|n| n.branch_summary.cloned());
        if old.is_some() && next.is_none() {
            self.detached.insert(id);
        } else {
            self.detached.remove(&id);
        }
        // Copy only affected buckets from indexed sources, once per command.
        let base = self.base;
        let indexed = base.index_capabilities().branch_summaries;
        for (range, insert) in [(old.as_ref(), false), (next.as_ref(), true)] {
            let Some(range) = range else { continue };
            let update = |ids: &mut BTreeSet<NodeId>| {
                if insert {
                    ids.insert(id);
                } else {
                    ids.remove(&id);
                }
            };
            let owners = self
                .summaries_by_parent
                .entry(range.parent)
                .or_insert_with(|| {
                    summary_owners(indexed, |f| {
                        base.for_each_branch_summary_child(range.parent, f)
                    })
                });
            update(owners);
            for &target in &range.targets {
                let owners = self.summaries_by_target.entry(target).or_insert_with(|| {
                    summary_owners(indexed, |f| base.for_each_summary_for_target(target, f))
                });
                update(owners);
            }
        }
        self.summaries.insert(id, next);
    }

    fn prune(&mut self, removed: &FxHashSet<NodeId>) {
        let mut affected = FxHashSet::default();
        for &id in removed {
            self.for_each_summary_for_target(id, &mut |owner| {
                affected.insert(owner);
            });
            self.for_each_branch_summary_child(id, &mut |owner| {
                affected.insert(owner);
            });
        }
        for &owner in affected.difference(removed) {
            if let Some(mut summary) = self.node(owner).and_then(|n| n.branch_summary.cloned()) {
                summary.targets.retain(|target| !removed.contains(target));
                let detach = summary.targets.is_empty() || removed.contains(&summary.parent);
                self.replace_summary(owner, (!detach).then_some(summary));
            }
        }
    }
    pub fn add(&mut self, spec: &PendingNodeSpec, pos: CanvasPoint) -> Result<(), MindmapError> {
        let id = spec.id;
        if self.node(id).is_some() {
            return Err(StoreError::DuplicateNode(id).into());
        }
        if !spec.sizing.is_valid()
            || !spec.size_hint.is_positive_finite()
            || !pos.is_finite()
            || ![spec.origin.0, spec.origin.1]
                .into_iter()
                .all(|v| (0.0..=1.0).contains(&v))
        {
            return Err(StoreError::InvalidGeometry.into());
        }
        if let Some(c) = spec.container
            && self.node(c).is_none()
        {
            return Err(StoreError::MissingNode(c).into());
        }
        let mut n = NodeFacts::new(id, "", pos);
        n.sizing = spec.sizing;
        n.origin = spec.origin;
        n.container = spec.container;
        self.added.push(id);
        self.edits.insert(id, n);
        self.set_connector(id, spec.branch_connector)?;
        if spec.branch_summary.is_some() {
            self.set_summary(id, spec.branch_summary.clone())?;
        }
        Ok(())
    }
    pub fn remove(&mut self, removed: FxHashSet<NodeId>) -> Result<(), MindmapError> {
        self.prune(&removed);
        // Deletion is the only edit in this command. Read membership from the
        // original index and resolve each deleted container chain once.
        let mut members = Vec::new();
        if self.base.index_capabilities().container_children {
            for &id in &removed {
                self.base.for_each_container_child(id, &mut |child| {
                    if !removed.contains(&child) {
                        members.push((child, id));
                    }
                });
            }
        } else {
            self.base.for_each_node(&mut |n| {
                if let Some(parent) = n.container
                    && removed.contains(&parent)
                    && !removed.contains(&n.id)
                {
                    members.push((n.id, parent));
                }
            });
        }
        let mut promoted = FxHashMap::default();
        for (member, parent) in members {
            let mut next = Some(parent);
            let mut path = Vec::new();
            while let Some(id) = next.filter(|id| removed.contains(id)) {
                if let Some(&ancestor) = promoted.get(&id) {
                    next = ancestor;
                    break;
                }
                // A repeated entry in this walk breaks a malformed cycle.
                promoted.insert(id, None);
                path.push(id);
                next = self.base.node(id).and_then(|n| n.container);
            }
            for id in path {
                promoted.insert(id, next);
            }
            self.edit(member)?.container = next.filter(|&id| id != member);
        }
        self.deleted = removed;
        Ok(())
    }

    fn overlay<'b>(&'b self, mut n: NodeFacts<'b>) -> NodeFacts<'b> {
        if let Some(summary) = self.summaries.get(&n.id) {
            n.branch_summary = summary.as_ref();
        }
        n
    }
}

fn invalid_summary(id: NodeId) -> MindmapError {
    StoreError::Validation(1, vec![GraphValidationError::InvalidBranchSummary(id)]).into()
}

impl GraphSource for Draft<'_> {
    fn source_id(&self) -> GraphId {
        self.base.source_id()
    }
    fn revisions(&self) -> Option<GraphRevisions> {
        None
    }
    fn index_capabilities(&self) -> GraphIndexCapabilities {
        let mut indexes = self.base.index_capabilities();
        indexes.branch_children = true;
        indexes.branch_summaries = true;
        indexes.container_children = false;
        indexes
    }
    fn node(&self, id: NodeId) -> Option<NodeFacts<'_>> {
        if self.deleted.contains(&id) {
            return None;
        }
        Some(
            self.overlay(
                self.edits
                    .get(&id)
                    .cloned()
                    .or_else(|| self.base.node(id))?,
            ),
        )
    }
    fn for_each_node(&self, f: &mut dyn FnMut(NodeFacts<'_>)) {
        self.base.for_each_node(&mut |n| {
            if !self.deleted.contains(&n.id) {
                f(self.overlay(self.edits.get(&n.id).cloned().unwrap_or(n)));
            }
        });
        for &id in &self.added {
            if let Some(n) = self.node(id) {
                f(n);
            }
        }
    }
    fn for_each_branch_summary_child(&self, key: NodeId, f: &mut dyn FnMut(NodeId)) {
        let mut visit = |id| {
            if !self.deleted.contains(&id) {
                f(id)
            }
        };
        if let Some(ids) = self.summaries_by_parent.get(&key) {
            ids.iter().copied().for_each(visit);
        } else if self.base.index_capabilities().branch_summaries {
            self.base.for_each_branch_summary_child(key, &mut visit);
        }
    }
    fn for_each_summary_for_target(&self, key: NodeId, f: &mut dyn FnMut(NodeId)) {
        let mut visit = |id| {
            if !self.deleted.contains(&id) {
                f(id)
            }
        };
        if let Some(ids) = self.summaries_by_target.get(&key) {
            ids.iter().copied().for_each(visit);
        } else if self.base.index_capabilities().branch_summaries {
            self.base.for_each_summary_for_target(key, &mut visit);
        }
    }
    fn for_each_branch_child(&self, p: Option<NodeId>, f: &mut dyn FnMut(NodeId)) {
        let merge_roots = p.is_none() && !self.detached.is_empty();
        let mut roots = Vec::new();
        let mut visit = |id| {
            if !self.deleted.contains(&id)
                && self.edits.get(&id).is_none_or(|n| n.branch_parent == p)
                && !self.summaries.get(&id).is_some_and(Option::is_some)
            {
                if merge_roots {
                    if let Some(n) = self.node(id) {
                        roots.push((n.sibling_order, id));
                    }
                } else {
                    f(id);
                }
            }
        };
        if let Some(list) = self.lists.get(&p) {
            for &id in list {
                visit(id);
            }
        } else if self.base.index_capabilities().branch_children {
            self.base.for_each_branch_child(p, &mut visit);
        }
        if merge_roots {
            self.detached.iter().copied().for_each(visit);
            roots.sort_unstable();
            for (_, id) in roots {
                f(id);
            }
        }
    }
    fn edge(&self, id: EdgeId) -> Option<EdgeFacts<'_>> {
        self.base
            .edge(id)
            .filter(|e| !self.deleted.contains(&e.source) && !self.deleted.contains(&e.target))
    }
    fn for_each_edge(&self, f: &mut dyn FnMut(EdgeFacts<'_>)) {
        self.base.for_each_edge(&mut |e| {
            if !self.deleted.contains(&e.source) && !self.deleted.contains(&e.target) {
                f(e);
            }
        });
    }
    fn for_each_node_edge(&self, id: NodeId, f: &mut dyn FnMut(EdgeId)) {
        self.base.for_each_node_edge(id, f);
    }
}
