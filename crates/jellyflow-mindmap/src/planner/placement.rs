use super::{Change, Command, Draft, Error, Result, wrap};
use crate::{
    MindmapPlan, MindmapPolicy, ReflowPolicy,
    local_reflow::{LocalReflowOutcome, WorkBudget},
    ordering::facts,
    queries::{obstacle_bounds, solve},
};
use jellyflow::{
    BranchAxis, CanvasPoint, CanvasRect, DropIntent, GraphSource, NodeExtent, NodeId, StoreError,
    node_bounds_checked,
};
use jellyflow_layout::{
    BilateralBalancePolicy, ContainerFitGeometry, ContainerFitMode, ContainerFitOptions,
    LayoutApplyOptions, LayoutError, LayoutGeometry, LayoutNodePosition, LayoutScratch,
    fit_containers,
};
use rustc_hash::{FxHashMap, FxHashSet};

// Window-local visibility and measured port contacts have no role in a branch tree.
pub(super) fn document_sizes(geometry: &LayoutGeometry) -> LayoutGeometry {
    LayoutGeometry::default().with_node_sizes(geometry.node_sizes.clone())
}

fn frame_geometry(geometry: &LayoutGeometry, policy: &MindmapPolicy) -> LayoutGeometry {
    // Fit the draft's membership, which may have changed since the view was captured.
    document_sizes(geometry)
        .with_collapsed_containers(
            geometry
                .collapsed_containers
                .iter()
                .map(|(&id, &size)| (id, size)),
        )
        .with_default_node_size(policy.default_card_size)
}

fn apply_size_hints(geometry: &mut LayoutGeometry, plan: &MindmapPlan) {
    for pending in &plan.create_nodes {
        geometry
            .node_sizes
            .insert(pending.spec.id, pending.spec.resolved_size());
    }
}

/// Convert the speculative edit into a complete, replayable transaction.
pub(super) fn finish<S: GraphSource + ?Sized>(
    source: &mut Draft<'_, S>,
    policy: &MindmapPolicy,
    sizes: &LayoutGeometry,
    scratch: &mut LayoutScratch,
    command: &Command,
    plan: &mut MindmapPlan,
) -> Result<()> {
    let destination = match command {
        Command::Drop(request) if request.external_payload_id.is_some() => {
            match request.preview.intent {
                DropIntent::InsideContainer { container } => Some(container),
                _ => None,
            }
        }
        _ => None,
    };
    if destination.is_none() && !plan.affected_roots.is_empty() {
        if let Command::WrapSelection { parent, .. } = command {
            let result = wrap::solve_at_selection(
                source,
                policy,
                sizes,
                &plan.affected_roots,
                parent,
                scratch,
            )?;
            apply_layout(
                source,
                policy,
                sizes,
                plan,
                result,
                policy.balance_on_first_attach,
            )?;
        } else {
            finish_layout(source, policy, sizes, scratch, command, plan, false)?;
        }
    } else {
        let default_fit = destination.map(|_| {
            ContainerFitOptions::new(
                ContainerFitMode::ExpandOnly,
                jellyflow_layout::GroupPadding::default(),
            )
        });
        if let Some(fit) = policy.container_fit.as_ref().or(default_fit.as_ref())
            && (destination.is_some() || !source.affected_containers.is_empty())
        {
            let mut frames = frame_geometry(sizes, policy);
            apply_size_hints(&mut frames, plan);
            let geometry = ContainerFitGeometry::from_geometry(&frames).with_affected_nodes(
                source,
                source
                    .affected_containers
                    .iter()
                    .copied()
                    .chain(destination),
            );
            plan.changes.extend(fit_containers(source, &geometry, fit));
        }
        finalize_placements(plan);
    }
    validate_extents(source, policy, sizes, plan, command, destination)
}

pub(crate) fn finish_layout<S: GraphSource + ?Sized>(
    source: &mut Draft<'_, S>,
    policy: &MindmapPolicy,
    geometry: &LayoutGeometry,
    scratch: &mut LayoutScratch,
    command: &Command,
    plan: &mut MindmapPlan,
    view_layout: bool,
) -> Result<()> {
    let mut sizes = if view_layout {
        geometry.clone()
    } else {
        document_sizes(geometry)
    };
    apply_size_hints(&mut sizes, plan);
    let mut work = WorkBudget::new(policy.budget);
    let local = if let [root] = plan.affected_roots.as_slice()
        && let Some(anchor) = plan.anchor_node
    {
        crate::local_reflow::placements(source, policy, &sizes, *root, anchor, command, &mut work)
    } else {
        LocalReflowOutcome::NotApplicable
    };
    let anchor = match policy.reflow {
        ReflowPolicy::KeepRoot => match command {
            Command::ReflowOnSizeChange { anchor, .. } => *anchor,
            _ => None,
        },
        ReflowPolicy::KeepEditedNode | ReflowPolicy::LocalSlackFirst => plan.anchor_node,
    };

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
    let balance = if rebalance {
        BilateralBalancePolicy::RebalanceUnlocked
    } else {
        BilateralBalancePolicy::KeepExistingSide
    };
    let mut result = match local {
        LocalReflowOutcome::Applied(positions) => {
            plan.used_local_slack = true;
            jellyflow_layout::LayoutResult::default().with_nodes(positions)
        }
        LocalReflowOutcome::NotApplicable => {
            let mut fallback = policy.clone();
            fallback.budget = work.remaining();
            solve(
                source,
                &fallback,
                &mut sizes,
                &plan.affected_roots,
                anchor,
                balance,
                scratch,
            )?
        }
        LocalReflowOutcome::InvalidGeometry => return Err(LayoutError::InvalidGeometry.into()),
        LocalReflowOutcome::BudgetExceeded => return Err(LayoutError::WorkBudgetExceeded.into()),
    };
    if policy.reflow == ReflowPolicy::LocalSlackFirst
        && let Command::InsertChild { new_node, .. } | Command::InsertSibling { new_node, .. } =
            command
    {
        clear_insertion(
            source,
            policy,
            geometry,
            &mut result,
            new_node.id,
            matches!(
                command,
                Command::InsertSibling {
                    position: crate::SiblingPosition::Before,
                    ..
                }
            ),
        )?;
    }
    apply_layout(
        source,
        policy,
        geometry,
        plan,
        result,
        policy.balance_on_first_attach || rebalance,
    )
}

fn apply_layout<S: GraphSource + ?Sized>(
    source: &Draft<'_, S>,
    policy: &MindmapPolicy,
    geometry: &LayoutGeometry,
    plan: &mut MindmapPlan,
    mut result: jellyflow_layout::LayoutResult,
    persist: bool,
) -> Result<()> {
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
    for p in &mut plan.create_nodes {
        if persist && let Some(&side) = result.resolved_sides.get(&p.spec.id) {
            p.branch_side = side;
        }
    }
    // Include frames that lost members even if no surviving branch visits them.
    let fitting_base;
    let options = if let Some(fit) = &policy.container_fit {
        for &id in &source.affected_containers {
            if !plan.preview_positions.contains_key(&id)
                && let Some(n) = source.node(id)
            {
                let size = n.sizing.resolve(None, policy.default_card_size);
                result
                    .nodes
                    .push(LayoutNodePosition::new(id, n.pos, n.pos, size));
            }
        }
        fitting_base = frame_geometry(geometry, policy);
        LayoutApplyOptions::fitted(&fitting_base, fit.clone())
    } else {
        LayoutApplyOptions::geometry()
    };
    let options = options
        .with_edge_routes(policy.compute_edge_routes)
        .with_persist_resolved_sides(persist);
    let changes = result.try_into_changes(source, &options)?;
    plan.changes.extend(changes);
    finalize_placements(plan);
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
        // A host creates the record with its final parent, order and wing.
        // Never replay an intermediate attachment over that placement.
        plan.changes.retain(|change| {
            !matches!(change,
            Change::ReparentBranch { node, .. } | Change::SetBranchSideLocked {node, ..}
                if *node == p.spec.id)
        });
        if let Some(&pos) = plan.preview_positions.get(&p.spec.id) {
            p.pos = pos;
        }
    }
}

// Orient the sibling axis in the direction of insertion. A before-insertion
// pushes earlier siblings toward smaller coordinates, keeping the anchor fixed.
fn clear_insertion<S: GraphSource + ?Sized>(
    source: &Draft<'_, S>,
    policy: &MindmapPolicy,
    sizes: &LayoutGeometry,
    result: &mut jellyflow_layout::LayoutResult,
    id: NodeId,
    before: bool,
) -> Result<()> {
    use crate::ordering::{BranchIndex, Measurements, children, descendants};

    let parent = facts(source, id)?
        .branch_parent
        .ok_or(Error::Invalid("missing insertion parent"))?;
    let mut branches = BranchIndex::new(source, policy, Measurements::Layout(sizes));
    let branch = branches.get(parent)?;
    let horizontal = branch.mode.resolve_axes(None).sibling_axis == BranchAxis::Horizontal;
    let project = |r: CanvasRect| {
        let (left, right, start, end) = if horizontal {
            (r.top(), r.bottom(), r.left(), r.right())
        } else {
            (r.left(), r.right(), r.top(), r.bottom())
        };
        if before {
            (left, right, -end, -start)
        } else {
            (left, right, start, end)
        }
    };

    // Include visible independent cards and folded container headers.
    let solved: FxHashMap<_, _> = result.nodes.iter().map(|p| (p.node, p)).collect();
    let mut rects = FxHashMap::default();
    let mut valid = true;
    source.for_each_node(&mut |other| {
        let placement = solved.get(&other.id).copied();
        let bounds = if other.id == id {
            // The new card is absent from the captured visibility set.
            placement
                .and_then(|p| node_bounds_checked(p.pos, p.size, other.origin))
                .map(Some)
                .ok_or(StoreError::InvalidGeometry)
        } else {
            obstacle_bounds(&other, sizes, policy.default_card_size, placement)
        };
        match bounds {
            Ok(Some(rect)) => {
                rects.insert(other.id, rect);
            }
            Ok(None) => {}
            Err(_) => valid = false,
        }
    });
    if !valid {
        return Err(StoreError::InvalidGeometry.into());
    }
    let rect = *rects
        .get(&id)
        .ok_or(Error::Invalid("missing inserted node"))?;
    let gap = policy.spacing.nodesep;
    // Radial siblings are ordered by angle and have no linear order bounds.
    let mut peers = if policy.layout.is_radial() {
        vec![id]
    } else {
        children(source, Some(parent))
    };
    if before {
        peers.reverse();
    }
    if branch.splits() {
        let mut wing = |node| {
            result
                .resolved_sides
                .get(&node)
                .copied()
                .or_else(|| branches.side_of(node))
        };
        let side = wing(id);
        peers.retain(|&peer| wing(peer) == side);
    }
    let slot = peers
        .iter()
        .position(|&peer| peer == id)
        .ok_or(Error::Invalid("missing insertion slot"))?;
    let following = &peers[slot + 1..];
    let previous_end = peers[..slot]
        .iter()
        .filter_map(|peer| rects.get(peer))
        .map(|&r| project(r).3)
        .fold(f32::NEG_INFINITY, f32::max);
    let next_start = following
        .iter()
        .filter_map(|peer| rects.get(peer))
        .map(|&r| project(r).2)
        .fold(f32::INFINITY, f32::min);

    let mut moving = FxHashSet::from_iter([id]);
    let (_, _, start, end) = project(rect);
    let minimum = (previous_end + gap - start).max(0.);
    let translation = |shift: f32| {
        let distance = if before { -shift } else { shift };
        if horizontal {
            CanvasPoint::new(distance, 0.)
        } else {
            CanvasPoint::new(0., distance)
        }
    };
    let clearance = |bounds, moving: &FxHashSet<_>| {
        let (left, right, top, bottom) = project(bounds);
        let mut intervals = Vec::new();
        for (&other, &r) in &rects {
            if !moving.contains(&other) {
                let (a, b, start, end) = project(r);
                if left < b && a < right {
                    intervals.push((start, end));
                }
            }
        }
        let mut shift = minimum;
        if !intervals
            .iter()
            .any(|&(a, b)| top + shift < b + gap && a < bottom + shift + gap)
        {
            return shift;
        }
        intervals.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        for (a, b) in intervals {
            if top + shift < b + gap && a < bottom + shift + gap {
                shift = b - top + gap;
            }
        }
        shift
    };
    let mut shift = clearance(rect, &moving);
    let mut extra = 0.;
    if end + shift + gap > next_start {
        // No in-order slot fits. Translate the downstream subtrees as a block
        // so their descendants retain their offsets and clear fixed cards too.
        extra = (end + gap - next_start).max(0.);
        let mut bounds = rect;
        for peer in descendants(source, following) {
            if let Some(&r) = rects.get(&peer) {
                let r = r
                    .translated(translation(extra))
                    .ok_or(StoreError::InvalidGeometry)?;
                bounds = bounds.union(r).ok_or(StoreError::InvalidGeometry)?;
            }
            moving.insert(peer);
        }
        shift = clearance(bounds, &moving);
    }
    if shift == 0. && extra == 0. {
        return Ok(());
    }
    let mut placed = rect;
    for p in &mut result.nodes {
        if moving.contains(&p.node) {
            let delta = translation(if p.node == id { shift } else { shift + extra });
            p.pos = super::finite(p.pos + delta)?;
            p.center = super::finite(p.center + delta)?;
            if let Some(bounds) = rects.get_mut(&p.node) {
                let node = facts(source, p.node)?;
                *bounds = if p.node == id {
                    let rect = node_bounds_checked(p.pos, p.size, node.origin)
                        .ok_or(StoreError::InvalidGeometry)?;
                    placed = rect;
                    rect
                } else {
                    obstacle_bounds(&node, sizes, policy.default_card_size, Some(p))?
                        .ok_or(StoreError::InvalidGeometry)?
                };
            }
        }
    }
    // Check the actual rounded anchor, including the order of siblings at
    // different depths that would not appear in the same obstacle interval.
    let (_, _, start, end) = project(placed);
    if start < previous_end
        || following
            .iter()
            .filter_map(|peer| rects.get(peer))
            .any(|&r| project(r).2 < end)
        || rects
            .iter()
            .any(|(&other, &r)| other != id && wrap::overlaps(placed, r))
    {
        return Err(Error::Invalid("inserted card overlaps an existing card"));
    }
    Ok(())
}

// Use the final transaction, including frame moves and resizes emitted by
// LayoutResult::try_into_changes. A stale measurement cannot override a fixed fit.
fn validate_extents<S: GraphSource + ?Sized>(
    source: &Draft<'_, S>,
    policy: &MindmapPolicy,
    geometry: &LayoutGeometry,
    plan: &MindmapPlan,
    command: &Command,
    destination: Option<NodeId>,
) -> Result<()> {
    let mut resized = FxHashMap::default();
    let mut moved = FxHashSet::default();
    for change in &plan.changes {
        match change {
            Change::ResizeNode { node, sizing } => {
                resized.insert(*node, *sizing);
                moved.insert(*node);
            }
            Change::MoveNodes(nodes) => moved.extend(nodes.iter().map(|&(id, _)| id)),
            Change::SetContainer { node, .. } => {
                moved.insert(*node);
            }
            _ => {}
        }
    }
    moved.extend(plan.create_nodes.iter().map(|p| p.spec.id));
    // Membership can be the only change to an external card, or already be set.
    let external = match command {
        Command::Drop(request) if request.external_payload_id.is_some() => {
            plan.next_selection.as_deref().unwrap_or_default()
        }
        _ => &[],
    };
    moved.extend(external.iter().copied());
    let bounds = |id| -> Result<CanvasRect> {
        let n = facts(source, id)?;
        let pos = plan.preview_positions.get(&id).copied().unwrap_or(n.pos);
        let measured = plan
            .create_nodes
            .iter()
            .find(|p| p.spec.id == id)
            .map(|p| p.spec.resolved_size())
            .or_else(|| geometry.node_sizes.get(&id).copied());
        let size = resized
            .get(&id)
            .unwrap_or(&n.sizing)
            .resolve(measured, policy.default_card_size);
        node_bounds_checked(pos, size, n.origin).ok_or(StoreError::InvalidGeometry.into())
    };
    if let Some(container) = destination {
        let frame = bounds(container)?;
        for &id in external {
            if !frame.contains_rect(bounds(id)?) {
                return Err(Error::Invalid("layout exceeds node extent"));
            }
        }
    }
    for id in moved {
        let node = facts(source, id)?;
        let extent = match node.extent {
            NodeExtent::Unbounded => continue,
            NodeExtent::Rect(rect) => rect,
            NodeExtent::Container => bounds(
                node.container
                    .ok_or(Error::Invalid("container extent requires a container"))?,
            )?,
        };
        if !extent.contains_rect(bounds(id)?) {
            return Err(Error::Invalid("layout exceeds node extent"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use jellyflow::{CanvasSize, Graph, Node, NodeSizing};
    use jellyflow_layout::GroupPadding;

    #[test]
    fn a_successful_local_reflow_fits_a_vacated_frame_outside_its_tree() {
        let mut graph: Graph = Graph::new();
        let card = |x, y| {
            Node::new("card", CanvasPoint::new(x, y), ())
                .with_fixed_size(CanvasSize::new(100.0, 80.0))
        };
        let root = graph.add_node(card(0.0, 0.0));
        graph.add_node(card(180.0, 0.0).with_branch_parent(root, 0));
        let frame = graph.add_node(Node::container_frame(
            "frame",
            CanvasRect::new(CanvasPoint::new(500.0, 0.0), CanvasSize::new(500.0, 450.0)),
            (),
        ));
        graph.add_node(card(550.0, 100.0).with_container(frame));
        let departing = graph.add_node(card(850.0, 300.0).with_container(frame));
        let mut policy = MindmapPolicy::default()
            .with_layout(crate::MindmapLayout::Right)
            .with_reflow(ReflowPolicy::LocalSlackFirst);
        policy.container_fit = Some(ContainerFitOptions::new(
            ContainerFitMode::Tight,
            GroupPadding::new(0.0, 0.0, 0.0, 0.0),
        ));
        let command = Command::ReflowOnSizeChange {
            changed_nodes: vec![root],
            anchor: Some(root),
        };
        let geometry = LayoutGeometry::default();
        let mut scratch = LayoutScratch::default();
        let (mut draft, mut plan) =
            super::super::prepare(&graph, &policy, &geometry, &mut scratch, &command).unwrap();
        draft.edit(departing).unwrap().container = None;
        draft.affect_container_chain(Some(frame));
        finish_layout(
            &mut draft,
            &policy,
            &geometry,
            &mut scratch,
            &command,
            &mut plan,
            false,
        )
        .unwrap();
        assert!(plan.used_local_slack);
        assert!(plan.changes.contains(&Change::ResizeNode {
            node: frame,
            sizing: NodeSizing::fixed(100.0, 80.0)
        }));
        assert_eq!(
            plan.preview_positions[&frame],
            CanvasPoint::new(550.0, 100.0)
        );
    }
}
