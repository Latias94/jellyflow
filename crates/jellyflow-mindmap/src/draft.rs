//! Sparse node overlay for speculative edits. No payload or edge copies.
use crate::{MindmapError, PendingNodeSpec};
use jellyflow::{
    CanvasPoint, EdgeFacts, EdgeId, GraphId, GraphIndexCapabilities, GraphRevisions, GraphSource,
    NodeFacts, NodeId, StoreError,
};
use rustc_hash::{FxHashMap, FxHashSet};

pub(crate) struct Draft<'a> {
    base: &'a dyn GraphSource,
    edits: FxHashMap<NodeId, NodeFacts<'a>>,
    deleted: FxHashSet<NodeId>,
    // Indexed sources need only the lists rewritten by this command.
    lists: FxHashMap<Option<NodeId>, Vec<NodeId>>,
    added: Vec<NodeId>,
}
impl<'a> Draft<'a> {
    pub fn new(base: &'a dyn GraphSource) -> Self {
        let mut lists = FxHashMap::default();
        if !base.index_capabilities().branch_children {
            // The default visitor scans the full graph on every child lookup.
            let mut groups = FxHashMap::<_, Vec<_>>::default();
            base.for_each_node(&mut |n| {
                groups
                    .entry(n.branch_parent)
                    .or_default()
                    .push((n.sibling_order, n.id));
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
        }
    }
    pub fn set_children(&mut self, parent: Option<NodeId>, ids: Vec<NodeId>) {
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
    pub fn place(
        &mut self,
        id: NodeId,
        parent: Option<NodeId>,
        order: i64,
    ) -> Result<(), MindmapError> {
        let n = self.edit(id)?;
        n.branch_parent = parent;
        n.sibling_order = order;
        Ok(())
    }
    pub fn add(&mut self, spec: PendingNodeSpec, pos: CanvasPoint) -> Result<(), MindmapError> {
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
        Ok(())
    }
    pub fn remove(&mut self, removed: FxHashSet<NodeId>) -> Result<(), MindmapError> {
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
        indexes.container_children = false;
        indexes
    }
    fn node(&self, id: NodeId) -> Option<NodeFacts<'_>> {
        if self.deleted.contains(&id) {
            return None;
        }
        self.edits.get(&id).cloned().or_else(|| self.base.node(id))
    }
    fn for_each_node(&self, f: &mut dyn FnMut(NodeFacts<'_>)) {
        self.base.for_each_node(&mut |n| {
            if !self.deleted.contains(&n.id) {
                f(self.edits.get(&n.id).cloned().unwrap_or(n));
            }
        });
        for &id in &self.added {
            if let Some(n) = self.node(id) {
                f(n);
            }
        }
    }
    fn for_each_branch_child(&self, p: Option<NodeId>, f: &mut dyn FnMut(NodeId)) {
        let mut visit = |id| {
            if !self.deleted.contains(&id)
                && self.edits.get(&id).is_none_or(|n| n.branch_parent == p)
            {
                f(id);
            }
        };
        if let Some(list) = self.lists.get(&p) {
            for &id in list {
                visit(id);
            }
        } else if self.base.index_capabilities().branch_children {
            self.base.for_each_branch_child(p, &mut visit);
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
