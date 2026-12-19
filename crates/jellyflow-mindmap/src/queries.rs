use crate::{
    MindmapCommand, MindmapError, MindmapLayoutStrategy, MindmapPolicy,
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
    scratch: &mut LayoutScratch,
) -> Result<LayoutResult, MindmapError> {
    let algorithm = match policy.layout_strategy {
        MindmapLayoutStrategy::Tree => LayoutAlgorithm::Tree(tree_options(policy)),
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
        .with_balance_policy(BilateralBalancePolicy::KeepExistingSide)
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
    let command = MindmapCommand::Drop(DropRequest::new(
        *preview,
        drag_roots.to_vec(),
        vec![],
        CanvasPoint::default(),
        CanvasPoint::default(),
        None,
        ChangeBatch::default(),
    ));
    if !view.is_node_effectively_visible(target) {
        return None;
    }
    let hovered = view.focus_root().or_else(|| root(source, target).ok())?;
    let mut roots = vec![hovered];
    roots.extend_from_slice(drag_roots);
    let geometry = visible_geometry(source, view, &roots);
    let (draft, mut plan) = prepare(source, policy, &geometry, scratch, &command).ok()?;
    plan.affected_roots = vec![hovered];
    let mut local = policy.clone();
    local.default_layout = BranchIndex::new(source, policy, Measurements::View(view))
        .get(hovered)
        .ok()?
        .mode;
    finish(&draft, &local, geometry, scratch, &command, &mut plan).ok()?;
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
    let result = solve(source, &local, geometry, &[root], None, scratch)?;
    Ok(result.nodes.into_iter().map(|p| (p.node, p.pos)).collect())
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
