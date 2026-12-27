use super::{Change, Editor, Error, Result, Slot, finite, placement::document_sizes};
use crate::{BlankDragBehavior, MindmapPlan, ordering::*, queries::solve};
use jellyflow::{
    CanvasPoint, DropIntent, DropRequest, EdgeLabelPlacement, GraphSource, NodeId, StoreError,
};
use jellyflow_layout::{BilateralBalancePolicy, LayoutScratch};
use rustc_hash::{FxHashMap, FxHashSet};

pub(super) fn preserve_routes<S: GraphSource + ?Sized>(
    source: &S,
    request: &DropRequest,
    geometry: &jellyflow_layout::LayoutGeometry,
    plan: &mut MindmapPlan,
) -> Result<()> {
    let delta = |id| {
        if geometry.is_coordinate_locked(id) {
            return None;
        }
        let from = source.node(id)?.pos;
        Some((from, *plan.preview_positions.get(&id)? - from))
    };
    let mut routes = Vec::new();
    for change in &request.default_batch.changes {
        let (Change::SetEdgeRoute { edge, .. }
        | Change::SetEdgeLabelPlacement { edge, .. }
        | Change::TranslateEdgeExtraLabels { edge, .. }) = change
        else {
            continue;
        };
        let Some(e) = source.edge(*edge) else {
            continue;
        };
        let (Some((a, shift)), Some((b, other))) = (delta(e.source), delta(e.target)) else {
            continue;
        };
        // Subtracting the old position loses precision at large coordinates.
        let same = |a: f32, b: f32, x: f32, y: f32| {
            let scale = a.abs().max(b.abs()).max(x.abs()).max(y.abs()).max(1.0);
            (x - y).abs() <= 2.0 * f32::EPSILON * scale
        };
        // Prefer the requested translation when both rounded destinations confirm it.
        // A layout operation may instead have moved the whole branch by another delta.
        let shift = if a + request.drag_delta == plan.preview_positions[&e.source]
            && b + request.drag_delta == plan.preview_positions[&e.target]
        {
            request.drag_delta
        } else if same(a.x, b.x, shift.x, other.x) && same(a.y, b.y, shift.y, other.y) {
            shift
        } else {
            continue;
        };
        if shift == CanvasPoint::default() {
            continue;
        }
        if matches!(change, Change::TranslateEdgeExtraLabels { .. }) {
            routes.push(Change::TranslateEdgeExtraLabels {
                edge: *edge,
                delta: shift,
            });
            continue;
        }
        if matches!(change, Change::SetEdgeLabelPlacement { .. }) {
            if let EdgeLabelPlacement::CanvasPoint(point) = e.label_placement {
                routes.push(Change::SetEdgeLabelPlacement {
                    edge: *edge,
                    placement: EdgeLabelPlacement::CanvasPoint(finite(point + shift)?),
                });
            }
            continue;
        }
        let route = match e.route.center() {
            Some(center) => e.route.with_center(Some(finite(center + shift)?)),
            None => e.route,
        };
        let waypoints = e
            .waypoints
            .iter()
            .map(|&p| finite(p + shift))
            .collect::<Result<Vec<_>>>()?;
        routes.push(Change::SetEdgeRoute {
            edge: *edge,
            route,
            waypoints: (!waypoints.is_empty()).then_some(waypoints),
        });
    }
    plan.changes.extend(routes);
    Ok(())
}

/// Separate solver outputs only after fitting and deduplicating placements. This also
/// covers frames outside the edited branch and members carried by collapsed headers.
pub(super) fn split_projected_changes<S: GraphSource + ?Sized>(
    source: &S,
    geometry: &jellyflow_layout::LayoutGeometry,
    policy: &crate::MindmapPolicy,
    command: &super::Command,
    plan: &mut MindmapPlan,
    preserved_pos: Option<CanvasPoint>,
) -> Result<()> {
    let blank = matches!(command, super::Command::Drop(r) if r.external_payload_id.is_none() && matches!(r.preview.intent, DropIntent::Canvas { .. }));
    let mut sizes = FxHashMap::default();
    plan.changes.retain_mut(|change| match change {
        Change::MoveNodes(moves) => {
            moves.retain(|(id, _)| !geometry.is_coordinate_locked(*id));
            !moves.is_empty()
        }
        Change::ResizeNode { node, sizing } if geometry.is_coordinate_locked(*node) => {
            sizes.insert(*node, *sizing);
            false
        }
        Change::SetEdgeRoute { edge, .. }
        | Change::SetEdgeLabelPlacement { edge, .. }
        | Change::TranslateEdgeExtraLabels { edge, .. } => source.edge(*edge).is_none_or(|e| {
            !geometry.is_coordinate_locked(e.source) && !geometry.is_coordinate_locked(e.target)
        }),
        _ => true,
    });
    if blank {
        plan.preview_positions
            .retain(|&id, _| !geometry.is_coordinate_locked(id));
        return Ok(());
    }
    for (&id, &pos) in &plan.preview_positions {
        if geometry.is_coordinate_locked(id)
            && geometry
                .node_position(source, id)
                .is_some_and(|before| pos != before)
        {
            plan.projected_positions.insert(id, pos);
        }
    }
    // The draft and extent checks used pane coordinates. Translate only the authored record.
    if let super::Command::Drop(request) = command
        && request.external_payload_id.is_some()
        && let DropIntent::InsideContainer { container } = request.preview.intent
        && geometry.is_coordinate_locked(container)
    {
        let frame = facts(source, container)?;
        let resting = geometry
            .node_position(source, container)
            .ok_or(StoreError::InvalidGeometry)?;
        for pending in &mut plan.create_nodes {
            let id = pending.spec.id;
            plan.projected_positions.insert(id, pending.pos);
            pending.pos = match preserved_pos {
                Some(anchor) => anchor,
                None => finite(frame.pos + (pending.pos - resting))?,
            };
            let spec = &pending.spec;
            let card = spec.resolved_size();
            let extent = match spec.extent {
                jellyflow::NodeExtent::Unbounded => None,
                jellyflow::NodeExtent::Rect(bounds) => Some(bounds),
                jellyflow::NodeExtent::Container => {
                    // The authored frame can be smaller than the projected preview.
                    let size = frame.sizing.resolve(
                        geometry.node_sizes.get(&container).copied(),
                        policy.default_card_size,
                    );
                    let bounds = jellyflow::node_bounds_checked(frame.pos, size, frame.origin)
                        .ok_or(StoreError::InvalidGeometry)?;
                    if preserved_pos.is_none() {
                        pending.pos = crate::execute::clamped_drop_position(
                            bounds,
                            card,
                            spec.origin,
                            Some(pending.pos),
                        );
                    }
                    Some(bounds)
                }
            };
            if let Some(bounds) = extent {
                let placed = jellyflow::node_bounds_checked(pending.pos, card, spec.origin)
                    .ok_or(StoreError::InvalidGeometry)?;
                if !bounds.contains_rect(placed) {
                    return Err(Error::Invalid("layout exceeds node extent"));
                }
            }
            // The creation record already carries the final document anchor.
            for change in &mut plan.changes {
                if let Change::MoveNodes(moves) = change {
                    moves.retain(|(node, _)| *node != id);
                }
            }
        }
        plan.changes
            .retain(|change| !matches!(change, Change::MoveNodes(moves) if moves.is_empty()));
    }
    for &id in sizes.keys().chain(plan.projected_positions.keys()) {
        let Some(node) = source.node(id).filter(|n| n.is_container) else {
            continue;
        };
        let pos = plan
            .projected_positions
            .get(&id)
            .copied()
            .or_else(|| geometry.node_position(source, id))
            .ok_or(StoreError::InvalidGeometry)?;
        let size = if let Some(sizing) = sizes.get(&id) {
            sizing.resolve(
                geometry.node_sizes.get(&id).copied(),
                geometry.default_node_size,
            )
        } else if let Some(rect) = geometry.view_container_rects.get(&id) {
            rect.size
        } else {
            continue;
        };
        let rect = jellyflow::node_bounds_checked(pos, size, node.origin)
            .ok_or(StoreError::InvalidGeometry)?;
        plan.projected_container_rects.insert(id, rect);
    }
    Ok(())
}

impl<S: GraphSource + ?Sized> Editor<'_, '_, S> {
    fn translate(&mut self, node: NodeId, delta: CanvasPoint) -> Result<()> {
        let n = self.draft.edit(node)?;
        n.pos = finite(n.pos + delta)?;
        self.plan
            .changes
            .push(Change::MoveNodes(vec![(node, n.pos)]));
        Ok(())
    }
    pub(super) fn detach(&mut self, ids: &[NodeId], delta: CanvasPoint) -> Result<()> {
        let mut branches = vec![];
        for &id in ids {
            let n = facts(&self.draft, id)?;
            if n.branch_summary.is_some() {
                self.touch(id)?;
                self.set_summary(id, None)?;
                self.offset(id, CanvasPoint::default())?;
                self.plan.affected_roots.push(id);
            } else if n.hierarchy_parent().is_some() {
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
        let old = facts(&self.draft, node)?.container;
        if old == container {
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
            self.draft.affected_containers.extend(seen);
        }
        self.draft.affect_container_chain(old);
        self.draft.edit(node)?.container = container;
        self.plan
            .changes
            .push(Change::SetContainer { node, container });
        Ok(())
    }

    fn apply_drop_geometry(
        &mut self,
        request: &DropRequest,
        ids: &[NodeId],
        nested: &FxHashSet<NodeId>,
    ) -> Result<()> {
        let pinned = |id: &NodeId| {
            self.policy
                .container_fit
                .as_ref()
                .is_some_and(|fit| fit.pinned_containers.contains(id))
        };
        let mut branch_nodes = None;
        for change in &request.default_batch.changes {
            match change {
                Change::SetContainer { node, .. }
                    if matches!(request.preview.intent, DropIntent::Canvas { .. })
                        && self.geometry.is_coordinate_locked(*node) =>
                {
                    continue;
                }
                Change::SetContainer { node, container } if !nested.contains(node) => {
                    self.set_container(*node, *container)?
                }
                Change::ResizeNode { node, sizing } if !pinned(node) => {
                    let frame = facts(&self.draft, *node)?;
                    if !frame.is_container || self.geometry.is_container_collapsed(&frame) {
                        continue;
                    }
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
                        if branch.contains(&node) || pinned(&node) {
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

    pub(super) fn drop_nodes(
        &mut self,
        r: &DropRequest,
        scratch: &mut LayoutScratch,
    ) -> Result<()> {
        let blank = matches!(r.preview.intent, DropIntent::Canvas { .. })
            && r.external_payload_id.is_none();
        let ids = if blank
            && r.drag_roots
                .iter()
                .any(|&id| self.geometry.is_coordinate_locked(id))
        {
            let writable: Vec<_> = r
                .drag_roots
                .iter()
                .chain(&r.dragging_nodes)
                .copied()
                .filter(|&id| !self.geometry.is_coordinate_locked(id))
                .collect();
            if writable.is_empty() {
                return Ok(());
            }
            selected_roots(&self.draft, &writable)?
        } else {
            selected_roots(&self.draft, &r.drag_roots)?
        };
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
        let mut moving: FxHashSet<_> = ids.iter().copied().collect();
        if let Some(parent) = parent
            && let Some(node) = ancestry(&self.draft, parent)?
                .into_iter()
                .find(|id| moving.contains(id))
        {
            return Err(StoreError::BranchCycle { node, parent }.into());
        }
        moving.extend(r.dragging_nodes.iter().copied());
        let nested = moving
            .iter()
            .copied()
            .filter(|&id| {
                self.draft
                    .node(id)
                    .and_then(|n| n.container)
                    .is_some_and(|c| moving.contains(&c))
            })
            .collect();
        self.apply_drop_geometry(r, &ids, &nested)?;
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
            } => {
                self.attach(&ids, parent, side, Slot::Between(before_node, after_node))?;
                if let Some(parent) = parent
                    && r.external_payload_id.is_some()
                {
                    for node in ids {
                        self.enroll_sibling(parent, node)?;
                    }
                }
                Ok(())
            }
            DropIntent::DetachBranch { .. } => self.detach(&ids, r.drag_delta),
            DropIntent::Canvas { .. }
                if self.policy.blank_drag == BlankDragBehavior::DetachToRoot =>
            {
                self.detach(&ids, r.drag_delta)
            }
            DropIntent::InsideContainer { container } if r.external_payload_id.is_some() => {
                for node in ids.into_iter().filter(|id| !nested.contains(id)) {
                    self.set_container(node, Some(container))?;
                    self.plan
                        .preview_positions
                        .insert(node, facts(&self.draft, node)?.pos);
                }
                Ok(())
            }
            DropIntent::Canvas { .. } | DropIntent::InsideContainer { .. } => {
                let mut offsets = vec![];
                for &node in &ids {
                    self.touch(node)?;
                    if let DropIntent::InsideContainer { container } = r.preview.intent
                        && !nested.contains(&node)
                    {
                        self.set_container(node, Some(container))?;
                    }
                    let n = facts(&self.draft, node)?;
                    if n.hierarchy_parent().is_none() {
                        self.translate(node, r.drag_delta)?;
                    } else {
                        offsets.push((node, finite(n.pos + r.drag_delta)?));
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
                        &mut document_sizes(self.geometry),
                        &self.plan.affected_roots,
                        None,
                        BilateralBalancePolicy::KeepExistingSide,
                        scratch,
                    )?;
                    let positions: FxHashMap<_, _> =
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
}
