use super::{Change, Command, Draft, Error, Result, wrap};
use crate::{
    EditAnchorMode, MindmapPlan, MindmapPolicy, ReflowAnchorPolicy, ReflowScopePolicy,
    ordering::facts, queries::solve,
};
use jellyflow::{
    BranchAxis, CanvasPoint, CanvasRect, DropIntent, GraphSource, NodeExtent, NodeId, StoreError,
    node_bounds_checked,
};
use jellyflow_layout::{
    BilateralBalancePolicy, ContainerFitGeometry, ContainerFitMode, ContainerFitOptions,
    LayoutApplyOptions, LayoutGeometry, LayoutNodePosition, LayoutScratch, fit_containers,
};
use rustc_hash::{FxHashMap, FxHashSet};

// Window-local visibility and measured port contacts have no role in a branch tree.
pub(super) fn document_sizes(geometry: &LayoutGeometry) -> LayoutGeometry {
    LayoutGeometry::default().with_node_sizes(geometry.node_sizes.clone())
}

/// Convert the speculative edit into a complete, replayable transaction.
pub(super) fn finish(
    source: &mut Draft<'_>,
    policy: &MindmapPolicy,
    sizes: &LayoutGeometry,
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
        if let Some(fit) = &policy.container_fit
            && !source.affected_containers.is_empty()
        {
            let geometry = ContainerFitGeometry::from_sizes(source, &sizes.node_sizes)
                .with_default_node_size(policy.default_card_size)
                .with_affected_nodes(source, source.affected_containers.iter().copied());
            plan.changes.extend(fit_containers(source, &geometry, fit));
        }
    } else {
        if let Command::WrapSelection { parent, .. } = command {
            let result = wrap::solve_at_selection(
                source,
                policy,
                sizes,
                &plan.affected_roots,
                parent,
                scratch,
            )?;
            apply_layout(source, policy, plan, result, policy.balance_on_first_attach)?;
        } else {
            finish_layout(
                source,
                policy,
                document_sizes(sizes),
                scratch,
                command,
                plan,
            )?;
        }
        return validate_extents(source, policy, sizes, plan);
    }
    finalize_placements(plan);
    Ok(())
}

pub(crate) fn finish_layout(
    source: &mut Draft<'_>,
    policy: &MindmapPolicy,
    mut sizes: LayoutGeometry,
    scratch: &mut LayoutScratch,
    command: &Command,
    plan: &mut MindmapPlan,
) -> Result<()> {
    for p in &plan.create_nodes {
        sizes.node_sizes.insert(p.spec.id, p.spec.size_hint);
    }
    let local = if policy.reflow_anchor == ReflowAnchorPolicy::LocalSlackFirst
        && policy.reflow_scope == ReflowScopePolicy::Auto
        && let [root] = plan.affected_roots.as_slice()
        && let Some(anchor) = plan.anchor_node
    {
        crate::local_reflow::placements(source, policy, &sizes, *root, anchor, command)
    } else {
        None
    };
    let anchor = match policy.reflow_anchor {
        ReflowAnchorPolicy::Auto => match command {
            Command::ReflowOnSizeChange { anchor, .. } => match policy.edit_anchor_mode {
                EditAnchorMode::KeepRootFixed => *anchor,
                EditAnchorMode::KeepEditedNodeFixed => plan.anchor_node,
            },
            _ => None,
        },
        ReflowAnchorPolicy::KeepRoot => None,
        ReflowAnchorPolicy::KeepEditedNode | ReflowAnchorPolicy::LocalSlackFirst => {
            plan.anchor_node
        }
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
    let mut result = if let Some(positions) = local {
        plan.used_local_slack = true;
        jellyflow_layout::LayoutResult::default().with_nodes(positions)
    } else {
        solve(
            source,
            policy,
            &mut sizes,
            &plan.affected_roots,
            anchor,
            balance,
            scratch,
        )?
    };
    if policy.reflow_anchor == ReflowAnchorPolicy::LocalSlackFirst
        && let Command::InsertChild { new_node, .. } | Command::InsertSibling { new_node, .. } =
            command
    {
        clear_insertion(
            source,
            policy,
            &sizes,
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
        plan,
        result,
        policy.balance_on_first_attach || rebalance,
    )
}

fn apply_layout(
    source: &Draft<'_>,
    policy: &MindmapPolicy,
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
    let options = LayoutApplyOptions::geometry()
        .with_edge_routes(policy.compute_edge_routes)
        .with_persist_resolved_sides(persist);
    for p in &mut plan.create_nodes {
        if persist && let Some(&side) = result.resolved_sides.get(&p.spec.id) {
            p.branch_side = side;
        }
    }
    // Include frames that lost members even if no surviving branch visits them.
    if policy.container_fit.is_some() {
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
    }
    let changes = result.into_changes(source, &options);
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
fn clear_insertion(
    source: &Draft<'_>,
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

    // Include independent cards at their measured resting bounds.
    let solved: FxHashMap<_, _> = result.nodes.iter().map(|p| (p.node, p)).collect();
    let mut rects = FxHashMap::default();
    let mut valid = true;
    source.for_each_node(&mut |other| {
        if other.id != id && (other.is_container || other.hidden) {
            return;
        }
        let (pos, size) = match solved.get(&other.id) {
            Some(p) => (p.pos, p.size),
            None => (
                other.pos,
                other.sizing.resolve(
                    sizes.node_sizes.get(&other.id).copied(),
                    policy.default_card_size,
                ),
            ),
        };
        if let Some(rect) = node_bounds_checked(pos, size, other.origin) {
            rects.insert(other.id, rect);
        } else {
            valid = false;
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
    let mut peers = match policy.layout_strategy {
        crate::MindmapLayoutStrategy::Tree => children(source, Some(parent)),
        crate::MindmapLayoutStrategy::Radial(_) => vec![id],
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
            p.pos = p.pos + translation(if p.node == id { shift } else { shift + extra });
            let r = node_bounds_checked(p.pos, p.size, facts(source, p.node)?.origin)
                .ok_or(StoreError::InvalidGeometry)?;
            p.center = r.center().ok_or(StoreError::InvalidGeometry)?;
            if p.node == id {
                placed = r;
            }
            rects.insert(p.node, r);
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
// LayoutResult::into_changes. A stale measurement cannot override a fixed fit.
fn validate_extents(
    source: &Draft<'_>,
    policy: &MindmapPolicy,
    geometry: &LayoutGeometry,
    plan: &MindmapPlan,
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
            _ => {}
        }
    }
    moved.extend(plan.create_nodes.iter().map(|p| p.spec.id));
    let bounds = |id| -> Result<CanvasRect> {
        let n = facts(source, id)?;
        let pos = plan.preview_positions.get(&id).copied().unwrap_or(n.pos);
        let measured = plan
            .create_nodes
            .iter()
            .find(|p| p.spec.id == id)
            .map(|p| p.spec.size_hint)
            .or_else(|| geometry.node_sizes.get(&id).copied());
        let size = resized
            .get(&id)
            .unwrap_or(&n.sizing)
            .resolve(measured, policy.default_card_size);
        node_bounds_checked(pos, size, n.origin).ok_or(StoreError::InvalidGeometry.into())
    };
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
