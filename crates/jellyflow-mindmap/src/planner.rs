use crate::{
    BlankDragBehavior, BranchDeleteMode, MindmapCommand as Command, MindmapError as Error,
    MindmapPlan, MindmapPolicy, PendingNodePlacement, PendingNodeSpec, SiblingDirection,
    SiblingPosition, draft::Draft, ordering::*, queries::solve,
};
use jellyflow::{
    BranchSide as Side, BranchSummary, CanvasPoint, ChangeBatch, DropIntent, DropRequest,
    GraphChange as Change, GraphSource, NodeId, StoreError,
};
use jellyflow_layout::{
    ContainerFitGeometry, ContainerFitMode, ContainerFitOptions, LayoutApplyOptions,
    LayoutGeometry, LayoutScratch, fit_containers,
};
use rustc_hash::{FxHashMap, FxHashSet};

type Result<T> = std::result::Result<T, Error>;

/// Prepare a replayable edit without creating payloads or changing the graph.
pub fn plan_mindmap_command(
    source: &dyn GraphSource,
    policy: &MindmapPolicy,
    geometry: &LayoutGeometry,
    scratch: &mut LayoutScratch,
    command: &Command,
) -> Result<MindmapPlan> {
    let (draft, mut plan) = prepare(source, policy, geometry, scratch, command)?;
    finish(
        &draft,
        policy,
        document_sizes(geometry),
        scratch,
        command,
        &mut plan,
    )?;
    Ok(plan)
}

struct Editor<'a, 'b> {
    draft: Draft<'a>,
    branches: BranchIndex<'b>,
    policy: &'b MindmapPolicy,
    geometry: &'b LayoutGeometry,
    plan: MindmapPlan,
}

enum Slot {
    First,
    Append,
    Between(Option<NodeId>, Option<NodeId>),
    // Keep the exact document slot and let the summary group determine the wing.
    AutoSibling(NodeId, SiblingPosition),
}

pub(crate) fn prepare<'a>(
    source: &'a dyn GraphSource,
    policy: &MindmapPolicy,
    geometry: &LayoutGeometry,
    scratch: &mut LayoutScratch,
    command: &Command,
) -> Result<(Draft<'a>, MindmapPlan)> {
    if let Command::Drop(r) = command {
        r.default_batch.validate(source)?;
    } else {
        ChangeBatch::default().validate(source)?;
    }
    let mut e = Editor {
        draft: Draft::new(source),
        branches: BranchIndex::new(source, policy, Measurements::Layout(geometry)),
        policy,
        geometry,
        plan: MindmapPlan {
            base_source_id: source.source_id(),
            base_revisions: source.revisions(),
            create_nodes: vec![],
            changes: vec![],
            affected_roots: vec![],
            preview_positions: Default::default(),
            next_selection: None,
            edit_target: None,
        },
    };
    match command {
        Command::InsertChild {
            parent,
            new_node,
            side,
        } => e.insert(new_node, *parent, *side, Slot::Append)?,
        Command::InsertSibling {
            anchor,
            position,
            new_node,
            side,
        } => {
            let n = facts(source, *anchor)?;
            if n.branch_summary.is_some() {
                return Err(Error::Invalid("an attached summary has no sibling slot"));
            }
            if let Some(parent) = n.branch_parent {
                let mut grouped = false;
                if n.branch_side == Side::Auto && side.is_none_or(|s| s == Side::Auto) {
                    e.draft
                        .for_each_summary_for_target(*anchor, &mut |_| grouped = true);
                }
                let slot = match position {
                    _ if grouped => Slot::AutoSibling(*anchor, *position),
                    SiblingPosition::Before => Slot::Between(None, Some(*anchor)),
                    SiblingPosition::After => Slot::Between(Some(*anchor), None),
                };
                e.insert(new_node, parent, *side, slot)?;
            } else {
                // Enter on the document root always opens the first document slot,
                // including when the previous first child is hidden or on another wing.
                e.insert(new_node, *anchor, *side, Slot::First)?;
            }
        }
        Command::AddSummary {
            parent,
            targets,
            node,
        } => {
            e.touch(*parent)?;
            let spec = node
                .clone()
                .with_branch_summary(BranchSummary::new(*parent, targets.iter().copied()));
            e.draft.add(&spec, facts(source, *parent)?.pos)?;
            e.record_creation(spec)?;
        }
        Command::UpdateSummary { summary, targets } => {
            if targets.is_empty() {
                return Err(Error::Invalid("a summary requires at least one target"));
            }
            let range = attached_summary(source, *summary)?;
            e.touch(range.parent)?;
            e.set_summary(
                *summary,
                Some(BranchSummary::new(range.parent, targets.iter().copied())),
            )?;
        }
        Command::DetachSummary { summary } => {
            let range = attached_summary(source, *summary)?;
            e.touch(range.parent)?;
            e.set_summary(*summary, None)?;
            e.plan
                .preview_positions
                .insert(*summary, facts(source, *summary)?.pos);
        }
        Command::SetBranchConnector { node, connector } => {
            e.draft.set_connector(*node, *connector)?;
            e.plan.changes.push(Change::SetBranchConnector {
                node: *node,
                connector: *connector,
            });
            e.plan
                .preview_positions
                .insert(*node, facts(source, *node)?.pos);
        }
        Command::Drop(r) => e.drop_nodes(r, scratch)?,
        Command::Indent { nodes } | Command::Outdent { nodes } => {
            e.change_depth(nodes, matches!(command, Command::Indent { .. }))?
        }
        Command::MoveSibling { node, direction } => e.swap(*node, *direction)?,
        Command::SwitchSide { node, side } => {
            let parent = facts(source, *node)?.branch_parent;
            if !e.branches.splits(parent) || *side == Side::Auto {
                return Err(Error::Invalid(
                    "expected a bilateral branch and a concrete wing",
                ));
            }
            e.touch(*node)?;
            e.set_side(*node, *side, true)?;
        }
        Command::DetachToRoot { nodes } => {
            e.detach(&selected_roots(source, nodes)?, CanvasPoint::default())?
        }
        Command::Delete { nodes, mode } => e.delete(source, nodes, *mode)?,
        Command::SetSubtreeLayout { node, layout } => {
            e.touch(*node)?;
            e.draft.edit(*node)?.branch_layout = *layout;
            e.plan.changes.push(Change::SetBranchLayout {
                node: *node,
                layout: *layout,
            });
        }
        Command::TidySubtree {
            root,
            clear_manual_offsets,
            rebalance_wings,
        } => {
            e.touch(*root)?;
            e.tidy(&[*root], *clear_manual_offsets, *rebalance_wings)?;
        }
        Command::TidyAllForest {
            clear_manual_offsets,
            rebalance_wings,
        } => {
            let roots = children(&e.draft, None);
            e.plan.affected_roots = roots.clone();
            e.tidy(&roots, *clear_manual_offsets, *rebalance_wings)?;
        }
        Command::ReflowOnSizeChange {
            changed_nodes,
            anchor,
        } => {
            for &id in changed_nodes {
                e.touch(id)?;
            }
            if let Some(id) = anchor {
                facts(source, *id)?;
            }
        }
    }
    e.plan.affected_roots.retain(|&id| {
        e.draft
            .node(id)
            .is_some_and(|n| n.hierarchy_parent().is_none())
    });
    e.plan.affected_roots.sort_unstable();
    e.plan.affected_roots.dedup();
    Ok((e.draft, e.plan))
}

fn attached_summary(source: &dyn GraphSource, id: NodeId) -> Result<&BranchSummary> {
    facts(source, id)?
        .branch_summary
        .ok_or(Error::Invalid("expected an attached summary"))
}

impl Editor<'_, '_> {
    fn touch(&mut self, id: NodeId) -> Result<()> {
        self.plan.affected_roots.push(self.branches.get(id)?.root);
        Ok(())
    }
    fn set_side(&mut self, node: NodeId, side: Side, locked: bool) -> Result<()> {
        let n = facts(&self.draft, node)?;
        if n.branch_side != side {
            let (parent, sibling_order) = (n.branch_parent, n.sibling_order);
            self.draft.reparent(node, parent, sibling_order, side)?;
            self.plan.changes.push(Change::ReparentBranch {
                node,
                parent,
                sibling_order,
                side: Some(side),
            });
        }
        let n = self.draft.edit(node)?;
        if n.branch_side_locked != locked {
            n.branch_side_locked = locked;
            self.plan
                .changes
                .push(Change::SetBranchSideLocked { node, locked });
        }
        Ok(())
    }
    fn offset(&mut self, node: NodeId, offset: CanvasPoint) -> Result<()> {
        let n = self.draft.edit(node)?;
        if n.branch_offset != offset {
            n.branch_offset = offset;
            self.plan
                .changes
                .push(Change::SetBranchOffset { node, offset });
        }
        Ok(())
    }
    fn tidy(&mut self, roots: &[NodeId], clear: bool, rebalance: bool) -> Result<()> {
        if !clear && !rebalance {
            return Ok(());
        }
        for node in descendants(&self.draft, roots) {
            if clear {
                self.offset(node, CanvasPoint::default())?;
            }
            if rebalance && self.branches.splits(Some(node)) {
                for child in children(&self.draft, Some(node)) {
                    if !facts(&self.draft, child)?.branch_side_locked {
                        self.set_side(child, Side::Auto, false)?;
                    }
                }
            }
        }
        Ok(())
    }
    fn reorder(&mut self, parent: Option<NodeId>, ids: Vec<NodeId>) -> Result<()> {
        let mut changed = false;
        for (i, &id) in ids.iter().enumerate() {
            if facts(&self.draft, id)?.sibling_order != i as i64 * 10 {
                self.draft.edit(id)?.sibling_order = i as i64 * 10;
                changed = true;
            }
        }
        if changed {
            self.plan.changes.push(Change::ReorderSiblings {
                parent,
                ordered_nodes: ids.clone(),
            });
        }
        self.draft.set_children(parent, ids);
        self.draft.check_summaries(parent, None)
    }
    fn insert(
        &mut self,
        spec: &PendingNodeSpec,
        parent: NodeId,
        side: Option<Side>,
        at: Slot,
    ) -> Result<()> {
        let pos = facts(&self.draft, parent)?.pos;
        // Insertion may temporarily split a range until the new sibling is enrolled.
        let mut owners = Vec::new();
        self.draft
            .for_each_branch_summary_child(parent, &mut |id| owners.push(id));
        let mut ranges = Vec::with_capacity(owners.len());
        for owner in owners {
            ranges.push((owner, attached_summary(&self.draft, owner)?.clone()));
            self.set_summary(owner, None)?;
        }
        if let Slot::Between(before, after) = at
            && self.branches.splits(Some(parent))
            && let Some(anchor) = before.or(after)
            && facts(&self.draft, anchor)?.branch_side == Side::Auto
            && let Some(wing) = self.branches.side_of(anchor)
        {
            self.set_side(anchor, wing, false)?;
        }
        self.draft.add(spec, pos)?;
        self.attach(&[spec.id], Some(parent), side, at)?;
        self.enroll_sibling(parent, spec.id, ranges)?;
        self.record_creation(spec.clone())
    }
    fn record_creation(&mut self, spec: PendingNodeSpec) -> Result<()> {
        let id = spec.id;
        let n = facts(&self.draft, id)?;
        self.plan.create_nodes.push(PendingNodePlacement {
            spec,
            pos: n.pos,
            branch_parent: n.branch_parent,
            sibling_order: n.sibling_order,
            branch_side: n.branch_side,
            branch_side_locked: n.branch_side_locked,
            branch_connector: n.branch_connector,
            branch_summary: n.branch_summary.cloned(),
        });
        self.plan.next_selection = Some(vec![id]);
        self.plan.edit_target = Some(id);
        Ok(())
    }
    fn set_summary(&mut self, node: NodeId, summary: Option<BranchSummary>) -> Result<()> {
        self.draft.set_summary(node, summary.clone())?;
        self.plan
            .changes
            .push(Change::SetBranchSummary { node, summary });
        Ok(())
    }
    fn enroll_sibling(
        &mut self,
        parent: NodeId,
        node: NodeId,
        ranges: Vec<(NodeId, BranchSummary)>,
    ) -> Result<()> {
        // Insertion normalizes orders across both wings, including hidden siblings.
        let inserted = facts(&self.draft, node)?;
        let (order, side) = (inserted.sibling_order, inserted.branch_side);
        for (owner, mut range) in ranges {
            let mut targets = Vec::with_capacity(range.targets.len() + 1);
            let mut wing = Side::Auto;
            for &id in &range.targets {
                let n = facts(&self.draft, id)?;
                if n.branch_side != Side::Auto {
                    wing = n.branch_side;
                }
                targets.push((n.sibling_order, id));
            }
            // Unpersisted ranges still occupy a visible wing. A sibling on
            // the opposite wing can share their document interval.
            if wing == Side::Auto
                && self.branches.splits(Some(parent))
                && let Some(&target) = range.targets.first()
            {
                wing = self.branches.side_of(target).unwrap_or(Side::Auto);
            }
            if (wing == Side::Auto || side == Side::Auto || wing == side)
                && targets.iter().any(|&(key, _)| key < order)
                && targets.iter().any(|&(key, _)| key > order)
            {
                targets.push((order, node));
                targets.sort_unstable();
                range.targets = targets.into_iter().map(|(_, id)| id).collect();
            }
            self.set_summary(owner, Some(range))?;
        }
        Ok(())
    }
    fn reparent(
        &mut self,
        node: NodeId,
        parent: Option<NodeId>,
        sibling_order: i64,
        side: Side,
        locked: bool,
    ) -> Result<()> {
        self.draft.reparent(node, parent, sibling_order, side)?;
        self.plan.changes.push(Change::ReparentBranch {
            node,
            parent,
            sibling_order,
            side: Some(side),
        });
        self.set_side(node, side, locked)?;
        self.offset(node, CanvasPoint::default())?;
        if parent.is_none() {
            self.plan.affected_roots.push(node);
        }
        Ok(())
    }
    fn attach(
        &mut self,
        ids: &[NodeId],
        parent: Option<NodeId>,
        side: Option<Side>,
        at: Slot,
    ) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let moving: FxHashSet<_> = ids.iter().copied().collect();
        if let Some(p) = parent {
            self.touch(p)?;
        }
        let (before, after) = match at {
            Slot::Between(before, after) => (before, after),
            _ => (None, None),
        };
        let split = self.branches.splits(parent);
        let explicit = side.filter(|s| *s != Side::Auto);
        let wing = if split {
            explicit.or_else(|| before.or(after).and_then(|id| self.branches.side_of(id)))
        } else {
            None
        };
        let mut list = children(&self.draft, parent);
        list.retain(|id| !moving.contains(id));
        let index = match at {
            Slot::First => 0,
            Slot::AutoSibling(anchor, position) => {
                list.iter()
                    .position(|&id| id == anchor)
                    .ok_or(Error::Invalid("missing sibling slot"))?
                    + usize::from(position == SiblingPosition::After)
            }
            _ => slot(&self.branches, &list, wing, before, after),
        };
        for (i, &node) in ids.iter().enumerate() {
            let n = facts(&self.draft, node)?;
            let same = n.branch_parent == parent;
            let target = if parent.is_none() {
                Side::Auto
            } else {
                wing.or(explicit)
                    .unwrap_or(if same { n.branch_side } else { Side::Auto })
            };
            let locked = parent.is_some()
                && ((same && n.branch_side_locked)
                    || (split && explicit.is_some() && (!same || n.branch_side != target)));
            if !same && n.branch_parent.is_some() {
                self.touch(node)?;
            }
            let sibling_order = (index + i) as i64 * 10;
            self.reparent(node, parent, sibling_order, target, locked)?;
        }
        list.splice(index..index, ids.iter().copied());
        self.reorder(parent, list)
    }
    fn visible(&self, id: NodeId) -> bool {
        self.draft.node(id).is_some_and(|n| !n.hidden)
            && self
                .geometry
                .visible_nodes
                .as_ref()
                .is_none_or(|v| v.contains(&id))
    }
    fn swap(&mut self, node: NodeId, direction: SiblingDirection) -> Result<()> {
        let parent = facts(&self.draft, node)?.branch_parent;
        let split = self.branches.splits(parent);
        let wing = self.branches.side_of(node);
        let mut list = children(&self.draft, parent);
        let peers: Vec<_> = list
            .iter()
            .copied()
            .filter(|&id| self.visible(id) && (!split || self.branches.side_of(id) == wing))
            .collect();
        let Some(i) = peers.iter().position(|&id| id == node) else {
            return Ok(());
        };
        let index = match direction {
            SiblingDirection::Prev => i.wrapping_sub(1),
            SiblingDirection::Next => i + 1,
        };
        if let Some(&other) = peers.get(index) {
            let a = slot(&self.branches, &list, None, None, Some(node));
            let b = slot(&self.branches, &list, None, None, Some(other));
            list.swap(a, b);
            self.reorder(parent, list)?;
            self.touch(node)?;
        }
        Ok(())
    }
    fn change_depth(&mut self, nodes: &[NodeId], indent: bool) -> Result<()> {
        let ids = selected_roots(&self.draft, nodes)?;
        let selected: FxHashSet<_> = ids.iter().copied().collect();
        let mut groups = std::collections::BTreeMap::<NodeId, Vec<NodeId>>::new();
        if indent {
            // Each visible peer list needs only its last unselected predecessor.
            let mut visited = FxHashSet::default();
            for id in ids {
                let parent = facts(&self.draft, id)?.branch_parent;
                if !visited.insert(parent) {
                    continue;
                }
                let split = self.branches.splits(parent);
                let mut previous = FxHashMap::default();
                for peer in children(&self.draft, parent) {
                    if !self.visible(peer) {
                        continue;
                    }
                    let wing = if split {
                        self.branches.side_of(peer)
                    } else {
                        None
                    };
                    if !selected.contains(&peer) {
                        previous.insert(wing, peer);
                    } else if let Some(&anchor) = previous.get(&wing) {
                        groups.entry(anchor).or_default().push(peer);
                    }
                }
            }
        } else {
            for id in ids {
                if let Some(p) = facts(&self.draft, id)?.branch_parent {
                    groups.entry(p).or_default().push(id);
                }
            }
        }
        for (p, ids) in groups {
            if indent {
                self.attach(&ids, Some(p), None, Slot::Append)?;
            } else {
                let grandparent = facts(&self.draft, p)?.branch_parent;
                self.attach(&ids, grandparent, None, Slot::Between(Some(p), None))?;
            }
        }
        Ok(())
    }

    fn translate(&mut self, node: NodeId, delta: CanvasPoint) -> Result<()> {
        let n = self.draft.edit(node)?;
        n.pos = n.pos + delta;
        self.plan
            .changes
            .push(Change::MoveNodes(vec![(node, n.pos)]));
        Ok(())
    }
    fn detach(&mut self, ids: &[NodeId], delta: CanvasPoint) -> Result<()> {
        let mut branches = vec![];
        for &id in ids {
            if facts(&self.draft, id)?.branch_parent.is_some() {
                branches.push(id);
            } else {
                self.touch(id)?;
                self.offset(id, CanvasPoint::default())?;
            }
            if delta != CanvasPoint::default() {
                self.translate(id, delta)?;
            }
        }
        self.attach(&branches, None, None, Slot::Append)
    }
    fn set_container(&mut self, node: NodeId, container: Option<NodeId>) -> Result<()> {
        if facts(&self.draft, node)?.container == container {
            return Ok(());
        }
        if let Some(container) = container {
            let mut next = Some(container);
            let mut seen = FxHashSet::default();
            while let Some(c) = next {
                if c == node || !seen.insert(c) {
                    return Err(StoreError::ContainerCycle { node, container }.into());
                }
                next = facts(&self.draft, c)?.container;
            }
        }
        self.draft.edit(node)?.container = container;
        self.plan
            .changes
            .push(Change::SetContainer { node, container });
        Ok(())
    }

    fn apply_drop_geometry(&mut self, request: &DropRequest, ids: &[NodeId]) -> Result<()> {
        let mut branch_nodes = None;
        for change in &request.default_batch.changes {
            match change {
                Change::SetContainer { node, container } => {
                    self.set_container(*node, *container)?
                }
                Change::ResizeNode { node, sizing } if facts(&self.draft, *node)?.is_container => {
                    if !sizing.is_valid() {
                        return Err(StoreError::InvalidGeometry.into());
                    }
                    self.draft.edit(*node)?.sizing = *sizing;
                    self.plan.changes.push(change.clone());
                }
                Change::MoveNodes(moves) => {
                    let branch = branch_nodes
                        .get_or_insert_with(|| FxHashSet::from_iter(descendants(&self.draft, ids)));
                    let mut carried = Vec::new();
                    for &(node, pos) in moves {
                        if branch.contains(&node) {
                            continue;
                        }
                        if !pos.is_finite() {
                            return Err(StoreError::InvalidGeometry.into());
                        }
                        self.draft.edit(node)?.pos = pos;
                        carried.push((node, pos));
                    }
                    if !carried.is_empty() {
                        self.plan.changes.push(Change::MoveNodes(carried));
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn drop_nodes(&mut self, r: &DropRequest, scratch: &mut LayoutScratch) -> Result<()> {
        let ids = selected_roots(&self.draft, &r.drag_roots)?;
        if ids.is_empty() {
            return Err(Error::Invalid(
                "drop requires branch roots or an external node",
            ));
        }
        let parent = match r.preview.intent {
            DropIntent::AsChild { parent, .. } => Some(parent),
            DropIntent::InsertSibling { parent, .. } => parent,
            _ => None,
        };
        if let Some(parent) = parent {
            let moving: FxHashSet<_> = ids.iter().copied().collect();
            if let Some(node) = ancestry(&self.draft, parent)?
                .into_iter()
                .find(|id| moving.contains(id))
            {
                return Err(StoreError::BranchCycle { node, parent }.into());
            }
        }
        self.apply_drop_geometry(r, &ids)?;
        self.plan.next_selection = Some(ids.clone());
        match r.preview.intent {
            DropIntent::AsChild { parent, side } => {
                self.attach(&ids, Some(parent), Some(side), Slot::Append)
            }
            DropIntent::InsertSibling {
                parent,
                side,
                before_node,
                after_node,
                ..
            } => self.attach(&ids, parent, side, Slot::Between(before_node, after_node)),
            DropIntent::DetachBranch { .. } => self.detach(&ids, r.drag_delta),
            DropIntent::Canvas { .. }
                if self.policy.blank_drag == BlankDragBehavior::DetachToRoot =>
            {
                self.detach(&ids, r.drag_delta)
            }
            DropIntent::InsideContainer { container } if r.external_payload_id.is_some() => {
                for node in ids {
                    self.set_container(node, Some(container))?;
                }
                Ok(())
            }
            DropIntent::Canvas { .. } | DropIntent::InsideContainer { .. } => {
                let mut offsets = vec![];
                for &node in &ids {
                    self.touch(node)?;
                    if let DropIntent::InsideContainer { container } = r.preview.intent {
                        self.set_container(node, Some(container))?;
                    }
                    let n = facts(&self.draft, node)?;
                    if n.branch_parent.is_none() {
                        self.translate(node, r.drag_delta)?;
                    } else {
                        offsets.push((node, n.pos + r.drag_delta));
                        // Retain ancestor offsets when measuring the branch's own tidy origin.
                        self.offset(node, CanvasPoint::default())?;
                    }
                }
                if !offsets.is_empty() {
                    self.plan.affected_roots.sort_unstable();
                    self.plan.affected_roots.dedup();
                    let tidy = solve(
                        &self.draft,
                        self.policy,
                        document_sizes(self.geometry),
                        &self.plan.affected_roots,
                        None,
                        scratch,
                    )?;
                    let positions: rustc_hash::FxHashMap<_, _> =
                        tidy.nodes.iter().map(|n| (n.node, n.pos)).collect();
                    for (id, pos) in offsets {
                        let origin = *positions
                            .get(&id)
                            .ok_or(Error::Invalid("missing branch origin"))?;
                        self.offset(id, pos - origin)?;
                    }
                }
                Ok(())
            }
            _ => Err(Error::Invalid("drop requires a host handler")),
        }
    }
    fn promote(&mut self, parent: Option<NodeId>, deleted: &FxHashSet<NodeId>) -> Result<()> {
        // Flatten deleted slots in document order, stopping at each first survivor.
        let mut stack = Vec::new();
        let mut list = Vec::new();
        let split = self.branches.splits(parent);
        for child in children(&self.draft, parent) {
            if !deleted.contains(&child) {
                list.push(child);
                continue;
            }
            let n = facts(&self.draft, child)?;
            let (side, locked) = if parent.is_none() {
                (Side::Auto, false)
            } else if n.branch_side != Side::Auto {
                (n.branch_side, n.branch_side_locked)
            } else if split {
                (self.branches.side_of(child).unwrap_or(Side::Auto), false)
            } else {
                (Side::Auto, false)
            };
            stack.push(child);
            while let Some(node) = stack.pop() {
                if deleted.contains(&node) {
                    stack.extend(children(&self.draft, Some(node)).into_iter().rev());
                    continue;
                }
                let sibling_order = list.len() as i64 * 10;
                self.reparent(node, parent, sibling_order, side, locked)?;
                list.push(node);
            }
        }
        self.reorder(parent, list)
    }

    fn delete(
        &mut self,
        source: &dyn GraphSource,
        nodes: &[NodeId],
        mode: BranchDeleteMode,
    ) -> Result<()> {
        let mut removed = Vec::new();
        let mut deleted = FxHashSet::default();
        for &id in nodes {
            self.touch(id)?;
        }
        let candidates = match mode {
            BranchDeleteMode::DeleteSubtree => branch_subtree(&self.draft, nodes),
            BranchDeleteMode::PromoteChildren => nodes.to_vec(),
        };
        for id in candidates {
            if deleted.insert(id) {
                if !source.policy().node_deletable(&facts(source, id)?) {
                    return Err(StoreError::NotDeletable(id).into());
                }
                removed.push(id);
            }
        }
        if mode == BranchDeleteMode::PromoteChildren {
            let mut visited = FxHashSet::default();
            for &id in &removed {
                let parent = facts(source, id)?.branch_parent;
                if parent.is_none_or(|p| !deleted.contains(&p)) && visited.insert(parent) {
                    self.promote(parent, &deleted)?;
                }
            }
        }
        self.draft.remove(deleted)?;
        self.plan.changes.push(Change::Delete {
            nodes: removed,
            edges: vec![],
        });
        self.plan.next_selection = Some(vec![]);
        Ok(())
    }
}

// Window-local visibility and measured port contacts have no role in a branch tree.
pub(crate) fn document_sizes(geometry: &LayoutGeometry) -> LayoutGeometry {
    LayoutGeometry::default().with_node_sizes(geometry.node_sizes.clone())
}

/// Both the draft and the indexed transaction use this exact placement pass.
pub(crate) fn finish(
    source: &dyn GraphSource,
    policy: &MindmapPolicy,
    sizes: LayoutGeometry,
    scratch: &mut LayoutScratch,
    command: &Command,
    plan: &mut MindmapPlan,
) -> Result<()> {
    if let Command::Drop(request) = command
        && request.external_payload_id.is_some()
        && let DropIntent::InsideContainer { container } = request.preview.intent
    {
        let geometry = ContainerFitGeometry::from_sizes(source, &sizes.node_sizes)
            .with_default_node_size(policy.default_card_size)
            .with_affected_nodes(source, [container]);
        let fit = policy.container_fit.clone().unwrap_or_else(|| {
            ContainerFitOptions::new(ContainerFitMode::ExpandOnly, Default::default())
        });
        plan.changes.extend(fit_containers(source, &geometry, &fit));
        for &id in &request.drag_roots {
            plan.preview_positions.insert(id, facts(source, id)?.pos);
        }
    } else if plan.affected_roots.is_empty() {
        return Ok(());
    } else {
        finish_layout(source, policy, sizes, scratch, command, plan)?;
    }
    finalize_placements(plan);
    Ok(())
}

fn finish_layout(
    source: &dyn GraphSource,
    policy: &MindmapPolicy,
    mut sizes: LayoutGeometry,
    scratch: &mut LayoutScratch,
    command: &Command,
    plan: &mut MindmapPlan,
) -> Result<()> {
    let anchor = match command {
        Command::ReflowOnSizeChange { anchor, .. } => *anchor,
        _ => None,
    };
    for p in &plan.create_nodes {
        sizes.node_sizes.insert(p.spec.id, p.spec.size_hint);
    }
    let result = solve(source, policy, sizes, &plan.affected_roots, anchor, scratch)?;
    let rebalance = matches!(
        command,
        Command::TidyAllForest {
            rebalance_wings: true,
            ..
        } | Command::TidySubtree {
            rebalance_wings: true,
            ..
        }
    );
    let persist = policy.balance_on_first_attach || rebalance;
    if persist {
        for (&node, &side) in &result.resolved_sides {
            let n = facts(source, node)?;
            if n.branch_side != side && n.branch_side_locked {
                plan.changes.push(Change::SetBranchSideLocked {
                    node,
                    locked: false,
                });
            }
        }
    }
    plan.preview_positions.extend(
        result
            .nodes
            .iter()
            .filter_map(|p| source.node(p.node).map(|n| (n.id, n.pos))),
    );
    let options = LayoutApplyOptions::geometry()
        .with_edge_routes(policy.compute_edge_routes)
        .with_persist_resolved_sides(persist);
    for p in &mut plan.create_nodes {
        if persist && let Some(&side) = result.resolved_sides.get(&p.spec.id) {
            p.branch_side = side;
        }
    }
    let changes = result.into_changes(source, &options);
    plan.changes.extend(changes);
    Ok(())
}

fn finalize_placements(plan: &mut MindmapPlan) {
    // The last placement wins, including fitted frames outside the branch tree.
    let mut placed = FxHashSet::default();
    for change in plan.changes.iter_mut().rev() {
        if let Change::MoveNodes(moves) = change {
            moves.retain(|(node, _)| placed.insert(*node));
        }
    }
    plan.changes
        .retain(|change| !matches!(change, Change::MoveNodes(moves) if moves.is_empty()));
    for change in &plan.changes {
        if let Change::MoveNodes(moves) = change {
            plan.preview_positions.extend(moves.iter().copied());
        }
    }
    for p in &mut plan.create_nodes {
        if let Some(&pos) = plan.preview_positions.get(&p.spec.id) {
            p.pos = pos;
        }
    }
}
