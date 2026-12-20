use crate::{
    MindmapCommand, MindmapError, MindmapLayoutStrategy, MindmapPolicy, PendingNodeSpec,
    draft::Draft,
    ordering::{BranchIndex, Measurements, descendants, facts, root},
    planner::{finish, prepare},
};
use jellyflow::{
    BranchLayoutMode as Mode, CanvasPoint, CanvasView, ChangeBatch, DropIntent, DropPreview,
    DropRequest, GraphSource, NodeId,
};
use jellyflow_layout::{
    BilateralBalancePolicy, LayoutAlgorithm, LayoutGeometry, LayoutRequest, LayoutResult,
    LayoutScope, LayoutScratch, TreeForestPolicy, TreeMode, TreeOptions, layout_with_scratch,
};
use rustc_hash::FxHashMap;

pub(crate) fn solve(
    source: &dyn GraphSource,
    policy: &MindmapPolicy,
    geometry: LayoutGeometry,
    roots: &[NodeId],
    anchor: Option<NodeId>,
    balance: BilateralBalancePolicy,
    scratch: &mut LayoutScratch,
) -> Result<LayoutResult, MindmapError> {
    let algorithm = match policy.layout_strategy {
        MindmapLayoutStrategy::Tree => {
            LayoutAlgorithm::Tree(tree_options(policy).with_balance_policy(balance))
        }
        MindmapLayoutStrategy::Radial(options) => LayoutAlgorithm::Radial(options),
    };
    let mut request = LayoutRequest::new(algorithm)
        .with_scope(LayoutScope::Branches(roots.to_vec()))
        .with_geometry(geometry.with_default_node_size(policy.default_card_size))
        .with_edge_routes(policy.compute_edge_routes);
    request.constraints.anchor_node = anchor;
    request
        .constraints
        .container_fit
        .clone_from(&policy.container_fit);
    Ok(layout_with_scratch(source, &request, scratch)?)
}

fn tree_options(policy: &MindmapPolicy) -> TreeOptions {
    let mode = match policy.default_layout {
        Mode::Bilateral => TreeMode::Bilateral,
        Mode::Left => TreeMode::Left,
        Mode::TopDown => TreeMode::TopDown,
        Mode::BottomUp => TreeMode::BottomUp,
        Mode::IndentOutline => TreeMode::IndentOutline,
        _ => TreeMode::Right,
    };
    TreeOptions::new(mode)
        .with_forest_policy(TreeForestPolicy::PreserveRootPositions)
        .with_gaps(policy.spacing.nodesep, policy.spacing.ranksep)
}

/// Preview only the destination component. The pointer continues to probe resting geometry.
pub fn plan_ghost_slot(
    source: &dyn GraphSource,
    view: &CanvasView,
    policy: &MindmapPolicy,
    preview: &DropPreview,
    drag_roots: &[NodeId],
    scratch: &mut LayoutScratch,
) -> Option<FxHashMap<NodeId, CanvasPoint>> {
    let target = match preview.intent {
        DropIntent::AsChild { parent, .. }
        | DropIntent::InsertSibling {
            parent: Some(parent),
            ..
        } => parent,
        // Independent roots retain their positions, so no sibling gap opens there.
        _ => return None,
    };
    if !view.is_node_effectively_visible(target) {
        return None;
    }
    let hovered = view.focus_root().or_else(|| root(source, target).ok())?;
    let mut roots = vec![hovered];
    roots.extend_from_slice(drag_roots);
    let mut geometry = visible_geometry(source, view, &roots);
    let mut staged;
    let mut moving = drag_roots.to_vec();
    let external = moving.is_empty();
    let source: &dyn GraphSource = if external {
        let id = (0..=u128::MAX)
            .rev()
            .map(NodeId::from_u128)
            .find(|&id| source.node(id).is_none())?;
        staged = Draft::new(source);
        staged
            .add(
                &PendingNodeSpec::new(id, policy.default_card_size),
                source.node(target)?.pos,
            )
            .ok()?;
        moving.push(id);
        geometry.visible_nodes.as_mut()?.insert(id);
        &staged
    } else {
        source
    };
    let command = MindmapCommand::Drop(DropRequest::new(
        *preview,
        moving.clone(),
        vec![],
        CanvasPoint::default(),
        CanvasPoint::default(),
        external.then(|| "preview".into()),
        ChangeBatch::default(),
    ));
    let (draft, mut plan) = prepare(source, policy, &geometry, scratch, &command).ok()?;
    // The destination is visible, so only its own fold can hide newly attached children.
    if view.is_collapsed(target) {
        let visible = geometry.visible_nodes.as_mut()?;
        for id in descendants(&draft, &moving) {
            visible.remove(&id);
        }
    }
    plan.affected_roots = vec![hovered];
    let mut local = policy.clone();
    local.default_layout = BranchIndex::new(source, policy, Measurements::View(view))
        .get(hovered)
        .ok()?
        .mode;
    finish(&draft, &local, geometry, scratch, &command, &mut plan).ok()?;
    if external {
        plan.preview_positions.remove(&moving[0]);
    }
    Some(plan.preview_positions)
}

/// Compact a synchronized view's visible subtree without changing any document coordinates.
pub fn compact_view_for_fold(
    source: &dyn GraphSource,
    view: &CanvasView,
    policy: &MindmapPolicy,
    root: NodeId,
    scratch: &mut LayoutScratch,
) -> Result<FxHashMap<NodeId, CanvasPoint>, MindmapError> {
    facts(source, root)?;
    let geometry = visible_geometry(source, view, &[root]);
    let mut local = policy.clone();
    local.default_layout = BranchIndex::new(source, policy, Measurements::View(view))
        .get(root)?
        .mode;
    let result = solve(
        source,
        &local,
        geometry,
        &[root],
        None,
        BilateralBalancePolicy::KeepExistingSide,
        scratch,
    )?;
    let mut positions: FxHashMap<_, _> = result
        .nodes
        .iter()
        .filter_map(|p| source.node(p.node).map(|n| (p.node, n.pos)))
        .collect();
    for change in result.into_changes(source, &jellyflow_layout::LayoutApplyOptions::geometry()) {
        if let jellyflow::GraphChange::MoveNodes(moves) = change {
            for (id, pos) in moves {
                if let Some(placement) = positions.get_mut(&id) {
                    *placement = pos;
                }
            }
        }
    }
    Ok(positions)
}

fn visible_geometry(
    source: &dyn GraphSource,
    view: &CanvasView,
    roots: &[NodeId],
) -> LayoutGeometry {
    let visible = descendants(source, roots)
        .into_iter()
        .filter(|&id| view.is_node_effectively_visible(id));
    let mut geometry = LayoutGeometry::default().with_visible_nodes(visible);
    for &id in geometry.visible_nodes.as_ref().unwrap() {
        if let Some(size) = view.node_size(id) {
            geometry.node_sizes.insert(id, size);
        }
    }
    geometry
}
