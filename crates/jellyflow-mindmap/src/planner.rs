use crate::{
    BlankDragBehavior, BranchDeleteMode, MindmapCommand as Command, MindmapError as Error,
    MindmapPlan, MindmapPolicy, PendingNodePlacement, PendingNodeSpec, SiblingDirection,
    SiblingPosition, draft::Draft, ordering::*, queries::solve,
};
use jellyflow::{
    BranchSide as Side, CanvasPoint, ChangeBatch, DropIntent, DropRequest, GraphChange as Change,
    GraphSource, NodeId, StoreError,
};
use jellyflow_layout::{LayoutApplyOptions, LayoutGeometry, LayoutScratch};
use rustc_hash::FxHashSet;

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
    finish(&draft, policy, geometry, scratch, command, &mut plan)?;
    Ok(plan)
}

struct Editor<'a> {
    draft: Draft<'a>,
    policy: &'a MindmapPolicy,
    geometry: &'a LayoutGeometry,
    plan: MindmapPlan,
}

enum Slot {
    First,
    Append,
    Between(Option<NodeId>, Option<NodeId>),
}

pub(crate) fn prepare<'a>(
    source: &'a dyn GraphSource,
    policy: &'a MindmapPolicy,
    geometry: &'a LayoutGeometry,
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
        } => e.insert(*new_node, *parent, *side, Slot::Append)?,
        Command::InsertSibling {
            anchor,
            position,
            new_node,
            side,
        } => {
            let n = facts(source, *anchor)?;
            if let Some(parent) = n.branch_parent {
                let (before, after) = match position {
                    SiblingPosition::Before => (None, Some(*anchor)),
                    SiblingPosition::After => (Some(*anchor), None),
                };
                e.insert(*new_node, parent, *side, Slot::Between(before, after))?;
            } else {
                // Enter on the document root always opens the first document slot,
                // including when the previous first child is hidden or on another wing.
                e.insert(*new_node, *anchor, *side, Slot::First)?;
            }
        }
        Command::Drop(r) => e.drop_nodes(r, scratch)?,
        Command::Indent { nodes } | Command::Outdent { nodes } => {
            e.change_depth(nodes, matches!(command, Command::Indent { .. }))?
        }
        Command::MoveSibling { node, direction } => e.swap(*node, *direction)?,
        Command::SwitchSide { node, side } => {
            let parent = facts(source, *node)?.branch_parent;
            if !splits(source, policy, parent) || *side == Side::Auto {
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
            let roots = children(source, None);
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
    e.plan
        .affected_roots
        .retain(|&id| e.draft.node(id).is_some_and(|n| n.branch_parent.is_none()));
    e.plan.affected_roots.sort_unstable();
    e.plan.affected_roots.dedup();
    Ok((e.draft, e.plan))
}

impl Editor<'_> {
    fn touch(&mut self, id: NodeId) -> Result<()> {
        self.plan.affected_roots.push(root(&self.draft, id)?);
        Ok(())
    }
    fn set_side(&mut self, node: NodeId, side: Side, locked: bool) -> Result<()> {
        let n = self.draft.edit(node)?;
        if n.branch_side != side {
            n.branch_side = side;
            self.plan.changes.push(Change::ReparentBranch {
                node,
                parent: n.branch_parent,
                sibling_order: n.sibling_order,
                side: Some(side),
            });
        }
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
            if rebalance && splits(&self.draft, self.policy, Some(node)) {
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
                self.draft.place(id, parent, i as i64 * 10)?;
                changed = true;
            }
        }
        if changed {
            self.plan.changes.push(Change::ReorderSiblings {
                parent,
                ordered_nodes: ids,
            });
        }
        Ok(())
    }
    fn insert(
        &mut self,
        spec: PendingNodeSpec,
        parent: NodeId,
        side: Option<Side>,
        at: Slot,
    ) -> Result<()> {
        let pos = facts(&self.draft, parent)?.pos;
        self.draft.add(spec, pos)?;
        self.attach(&[spec.id], Some(parent), side, at)?;
        let n = facts(&self.draft, spec.id)?;
        self.plan.create_nodes.push(PendingNodePlacement {
            spec,
            pos,
            branch_parent: n.branch_parent,
            sibling_order: n.sibling_order,
            branch_side: n.branch_side,
            branch_side_locked: n.branch_side_locked,
        });
        self.plan.next_selection = Some(vec![spec.id]);
        self.plan.edit_target = Some(spec.id);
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
            if let Some(node) = ancestry(&self.draft, p)?
                .into_iter()
                .find(|id| moving.contains(id))
            {
                return Err(StoreError::BranchCycle { node, parent: p }.into());
            }
            self.touch(p)?;
        }
        let (before, after) = match at {
            Slot::Between(before, after) => (before, after),
            _ => (None, None),
        };
        let split = splits(&self.draft, self.policy, parent);
        let explicit = side.filter(|s| *s != Side::Auto);
        let wing = if split {
            explicit.or_else(|| before.or(after).and_then(|id| side_of(&self.draft, id)))
        } else {
            None
        };
        let mut list = children(&self.draft, parent);
        list.retain(|id| !moving.contains(id));
        let index = match at {
            Slot::First => 0,
            _ => slot(&self.draft, &list, wing, before, after),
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
            self.draft.place(node, parent, sibling_order)?;
            self.draft.edit(node)?.branch_side = target;
            self.plan.changes.push(Change::ReparentBranch {
                node,
                parent,
                sibling_order,
                side: Some(target),
            });
            self.set_side(node, target, locked)?;
            self.offset(node, CanvasPoint::default())?;
            if parent.is_none() {
                self.touch(node)?;
            }
        }
        list.splice(index..index, ids.iter().copied());
        self.reorder(parent, list)
    }
    fn peers(&self, id: NodeId) -> Result<Vec<NodeId>> {
        let parent = facts(&self.draft, id)?.branch_parent;
        let split = splits(&self.draft, self.policy, parent);
        let mut list = children(&self.draft, parent);
        list.retain(|&n| {
            self.draft.node(n).is_some_and(|f| !f.hidden)
                && self
                    .geometry
                    .visible_nodes
                    .as_ref()
                    .is_none_or(|v| v.contains(&n))
                && (!split || side_of(&self.draft, n) == side_of(&self.draft, id))
        });
        Ok(list)
    }
    fn swap(&mut self, node: NodeId, direction: SiblingDirection) -> Result<()> {
        let peers = self.peers(node)?;
        let Some(i) = peers.iter().position(|&id| id == node) else {
            return Ok(());
        };
        let index = match direction {
            SiblingDirection::Prev => i.wrapping_sub(1),
            SiblingDirection::Next => i + 1,
        };
        if let Some(&other) = peers.get(index) {
            let parent = facts(&self.draft, node)?.branch_parent;
            let mut list = children(&self.draft, parent);
            let a = slot(&self.draft, &list, None, None, Some(node));
            let b = slot(&self.draft, &list, None, None, Some(other));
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
        for id in ids {
            let anchor = if indent {
                let peers = self.peers(id)?;
                let Some(i) = peers.iter().position(|&n| n == id) else {
                    continue;
                };
                peers[..i]
                    .iter()
                    .rev()
                    .find(|n| !selected.contains(n))
                    .copied()
            } else {
                facts(&self.draft, id)?.branch_parent
            };
            if let Some(p) = anchor {
                groups.entry(p).or_default().push(id);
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
    fn drop_nodes(&mut self, r: &DropRequest, scratch: &mut LayoutScratch) -> Result<()> {
        let ids = selected_roots(&self.draft, &r.drag_roots)?;
        if ids.is_empty() {
            return Err(Error::Invalid(
                "drop requires branch roots or an external node",
            ));
        }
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
            DropIntent::Canvas { .. } | DropIntent::InsideContainer { .. } => {
                let mut offsets = vec![];
                for &node in &ids {
                    self.touch(node)?;
                    if let DropIntent::InsideContainer { container } = r.preview.intent {
                        let mut next = Some(container);
                        let mut seen = FxHashSet::default();
                        while let Some(c) = next {
                            if c == node || !seen.insert(c) {
                                return Err(StoreError::ContainerCycle { node, container }.into());
                            }
                            next = facts(&self.draft, c)?.container;
                        }
                        self.draft.edit(node)?.container = Some(container);
                        self.plan.changes.push(Change::SetContainer {
                            node,
                            container: Some(container),
                        });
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
    fn delete(
        &mut self,
        source: &dyn GraphSource,
        nodes: &[NodeId],
        mode: BranchDeleteMode,
    ) -> Result<()> {
        let top = selected_roots(source, nodes)?;
        for &id in &top {
            self.touch(id)?;
        }
        let mut removed = match mode {
            BranchDeleteMode::DeleteSubtree => descendants(source, &top),
            BranchDeleteMode::PromoteChildren => nodes.to_vec(),
        };
        removed.sort_unstable();
        removed.dedup();
        for &id in &removed {
            if !source.policy().node_deletable(&facts(source, id)?) {
                return Err(StoreError::NotDeletable(id).into());
            }
        }
        if mode == BranchDeleteMode::PromoteChildren {
            // Process nested selected nodes deepest first, preserving each deleted slot.
            let mut depths = vec![];
            for &id in &removed {
                depths.push((ancestry(source, id)?.len(), id));
            }
            depths.sort_unstable();
            for (_, id) in depths.into_iter().rev() {
                let n = facts(&self.draft, id)?;
                let (parent, side, locked) = (n.branch_parent, n.branch_side, n.branch_side_locked);
                let promoted = children(&self.draft, Some(id));
                self.attach(&promoted, parent, None, Slot::Between(None, Some(id)))?;
                if parent.is_some() && side != Side::Auto {
                    for child in promoted {
                        self.set_side(child, side, locked)?;
                    }
                }
                self.draft.remove(id)?;
                self.reorder(parent, children(&self.draft, parent))?;
            }
        } else {
            for &id in &removed {
                self.draft.remove(id)?;
            }
        }
        self.plan.changes.push(Change::Delete {
            nodes: removed,
            edges: vec![],
        });
        self.plan.next_selection = Some(vec![]);
        Ok(())
    }
}

// Window-local visibility and measured port contacts have no role in a branch tree.
fn document_sizes(geometry: &LayoutGeometry) -> LayoutGeometry {
    LayoutGeometry::default().with_node_sizes(geometry.node_sizes.clone())
}

/// Both the draft and the indexed transaction use this exact placement pass.
pub(crate) fn finish(
    source: &dyn GraphSource,
    policy: &MindmapPolicy,
    geometry: &LayoutGeometry,
    scratch: &mut LayoutScratch,
    command: &Command,
    plan: &mut MindmapPlan,
) -> Result<()> {
    if plan.affected_roots.is_empty() {
        return Ok(());
    }
    let anchor = match command {
        Command::ReflowOnSizeChange { anchor, .. } => *anchor,
        _ => None,
    };
    let mut sizes = document_sizes(geometry);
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
    if policy.balance_on_first_attach || rebalance {
        for (&node, &side) in &result.resolved_sides {
            let n = facts(source, node)?;
            if n.branch_side != side {
                plan.changes.push(Change::ReparentBranch {
                    node,
                    parent: n.branch_parent,
                    sibling_order: n.sibling_order,
                    side: Some(side),
                });
                if n.branch_side_locked {
                    plan.changes.push(Change::SetBranchSideLocked {
                        node,
                        locked: false,
                    });
                }
            }
        }
    }
    plan.preview_positions
        .extend(result.nodes.iter().map(|p| (p.node, p.pos)));
    let options = LayoutApplyOptions::geometry().with_edge_routes(policy.compute_edge_routes);
    for p in &mut plan.create_nodes {
        if (policy.balance_on_first_attach || rebalance)
            && let Some(&side) = result.resolved_sides.get(&p.spec.id)
        {
            p.branch_side = side;
        }
    }
    let changes = result.into_changes(source, &options);
    for change in &changes {
        if let Change::MoveNodes(moves) = change {
            plan.preview_positions.extend(moves.iter().copied());
        }
    }
    for p in &mut plan.create_nodes {
        if let Some(&pos) = plan.preview_positions.get(&p.spec.id) {
            p.pos = pos;
        }
    }
    plan.changes.extend(changes);
    Ok(())
}
