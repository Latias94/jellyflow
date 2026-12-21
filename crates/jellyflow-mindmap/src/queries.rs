use crate::{
    MindmapCommand, MindmapError, MindmapLayoutStrategy, MindmapPolicy, PendingNodeSpec,
    draft::Draft,
    ordering::{BranchIndex, Measurements, descendants, facts, root},
    planner::{finish_layout, prepare},
};
use jellyflow::{
    BranchLayoutMode as Mode, CanvasEngine, CanvasPoint, CanvasRect, CanvasSize, CanvasView,
    ChangeBatch, DropIntent, DropPreview, DropRequest, GraphSource, LayoutSnapshot, NodeId,
};
use jellyflow_layout::{
    BilateralBalancePolicy, LayoutAlgorithm, LayoutGeometry, LayoutRequest, LayoutResult,
    LayoutScope, LayoutScratch, TreeForestPolicy, TreeMode, TreeOptions, layout_with_scratch,
};
use rustc_hash::FxHashMap;
use std::collections::{BTreeMap, BTreeSet};

pub(crate) fn solve<S: GraphSource + ?Sized>(
    source: &S,
    policy: &MindmapPolicy,
    geometry: &mut LayoutGeometry,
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
        // Reuse the measurement table for placement checks and any retry.
        .with_geometry(std::mem::take(geometry).with_default_node_size(policy.default_card_size))
        .with_edge_routes(policy.compute_edge_routes);
    request.constraints.anchor_node = anchor;
    request
        .constraints
        .container_fit
        .clone_from(&policy.container_fit);
    let result = layout_with_scratch(source, &request, scratch);
    *geometry = request.geometry;
    Ok(result?)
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
    let (mut draft, mut plan) = prepare(source, policy, &geometry, scratch, &command).ok()?;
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
    finish_layout(&mut draft, &local, geometry, scratch, &command, &mut plan).ok()?;
    if external {
        plan.preview_positions.remove(&moving[0]);
    }
    Some(plan.preview_positions)
}

/// Controls how view-local resting layouts are synchronized.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct CompactionOptions {
    pub animate: bool,
    /// Keep reflowed positions in visible trees, including after the last fold opens.
    pub preserve_measured_roots: bool,
}

impl Default for CompactionOptions {
    fn default() -> Self {
        Self::new(true)
    }
}

impl CompactionOptions {
    pub const fn new(animate: bool) -> Self {
        Self {
            animate,
            preserve_measured_roots: false,
        }
    }

    #[must_use]
    pub const fn with_preserve_measured_roots(mut self, preserve: bool) -> Self {
        self.preserve_measured_roots = preserve;
        self
    }
}

/// Synchronize the view's resting layouts with the currently visible folds.
pub fn sync_fold_compaction<S: GraphSource + ?Sized>(
    source: &S,
    engine: &mut CanvasEngine,
    policy: &MindmapPolicy,
    scratch: &mut LayoutScratch,
    animate: bool,
) -> Result<bool, MindmapError> {
    sync_fold_compaction_with_options(
        source,
        engine,
        policy,
        scratch,
        CompactionOptions::new(animate),
    )
}

/// Solve all affected roots before atomically replacing the view's resting layouts.
/// Returns whether the override maps changed.
pub fn sync_fold_compaction_with_options<S: GraphSource + ?Sized>(
    source: &S,
    engine: &mut CanvasEngine,
    policy: &MindmapPolicy,
    scratch: &mut LayoutScratch,
    options: CompactionOptions,
) -> Result<bool, MindmapError> {
    let old_count = engine.view().view_layout_overrides().len();
    engine.sync(source);
    let view = engine.view();
    let mut roots = BTreeSet::new();
    source.for_each_node(&mut |node| {
        let id = node.id;
        if view.is_node_effectively_visible(id)
            && view.is_collapsed(id)
            && view.has_branch_children(id)
        {
            // Outline depth skips hidden parents. A hoist alone changes the layout root.
            roots.insert(
                view.focus_root()
                    .or_else(|| view.ancestors(id).last().copied())
                    .unwrap_or(id),
            );
        }
    });
    if options.preserve_measured_roots {
        // A visible root can need reflow even if its measurements match the
        // baseline. Compare all solved positions with the authored positions below.
        let focus = view.focus_root();
        let candidates = focus
            .as_ref()
            .map_or_else(|| view.branch_children(None), std::slice::from_ref);
        roots.extend(
            candidates
                .iter()
                .copied()
                .filter(|&id| view.is_node_effectively_visible(id)),
        );
    }
    // Draft builds missing branch and summary indexes once, and delegates
    // indexed lookups to the source without copying its node records.
    let mut layouts = BTreeMap::new();
    let mut local = policy.clone();
    local.container_fit = None;
    if !roots.is_empty() {
        let hierarchy = Draft::new(source);
        for root in roots {
            let map = compact_view_for_fold(&hierarchy, view, &local, root, scratch)?;
            if !map.is_empty()
                && (!options.preserve_measured_roots
                    || map
                        .iter()
                        .any(|(&id, &pos)| hierarchy.node(id).is_some_and(|node| node.pos != pos)))
            {
                layouts.insert(root, map);
            }
        }
    }
    let changed = old_count != layouts.len() || view.view_layout_overrides() != &layouts;
    if changed || (!options.animate && engine.is_layout_animating()) {
        engine.replace_all_resting_overrides(layouts, options.animate);
    }
    Ok(changed)
}

/// Toggle a view-local fold and animate revealed cards to the solved resting layout.
/// A failed solve leaves the fold and the previous animation intact.
pub fn toggle_fold_compacted<S: GraphSource + ?Sized>(
    source: &S,
    engine: &mut CanvasEngine,
    policy: &MindmapPolicy,
    scratch: &mut LayoutScratch,
    node: NodeId,
    options: CompactionOptions,
) -> Result<bool, MindmapError> {
    engine.sync(source);
    let expanding = engine.view().is_collapsed(node);
    if !expanding && !engine.view().has_branch_children(node) {
        return Ok(false);
    }
    let mut revealed = Vec::new();
    if expanding && options.animate {
        revealed = engine.view().descendants(node);
        revealed.retain(|&id| !engine.view().is_node_effectively_visible(id));
    }
    let mut staged = engine.clone();
    if !staged.toggle_view_collapsed_with_animation(source, node, false) {
        return Ok(false);
    }
    sync_fold_compaction_with_options(source, &mut staged, policy, scratch, options)?;
    if !revealed.is_empty() {
        staged.spawn_layout_from(source, node, revealed);
    }
    *engine = staged;
    Ok(true)
}

/// Recompute resting positions before animating from pre-edit visual rectangles.
pub fn sync_and_animate_from_snapshot<S: GraphSource + ?Sized>(
    source: &S,
    engine: &mut CanvasEngine,
    policy: &MindmapPolicy,
    scratch: &mut LayoutScratch,
    before: &FxHashMap<NodeId, CanvasRect>,
    preserve_measured_roots: bool,
) -> Result<bool, MindmapError> {
    sync_fold_compaction_with_options(
        source,
        engine,
        policy,
        scratch,
        CompactionOptions::new(false).with_preserve_measured_roots(preserve_measured_roots),
    )?;
    let mut snapshot = LayoutSnapshot::default();
    for (&id, &rect) in before {
        if rect.is_positive_finite()
            && engine.view().is_node_effectively_visible(id)
            && let Some(node) = source.node(id)
        {
            // The core snapshot stores anchors, while a rectangle stores its top-left.
            let x = f64::from(rect.left()) + f64::from(node.origin.0) * f64::from(rect.size.width);
            let y = f64::from(rect.top()) + f64::from(node.origin.1) * f64::from(rect.size.height);
            snapshot
                .positions
                .insert(id, CanvasPoint::new(x as f32, y as f32));
            snapshot.sizes.insert(id, rect.size);
        }
    }
    Ok(engine.animate_layout_from_rect_snapshot(&snapshot, source))
}

/// Compact a synchronized view's visible subtree without changing any document coordinates.
pub fn compact_view_for_fold<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    policy: &MindmapPolicy,
    root: NodeId,
    scratch: &mut LayoutScratch,
) -> Result<FxHashMap<NodeId, CanvasPoint>, MindmapError> {
    facts(source, root)?;
    let mut geometry = visible_geometry(source, view, &[root]);
    let mut local = policy.clone();
    local.default_layout = BranchIndex::new(source, policy, Measurements::View(view))
        .get(root)?
        .mode;
    let result = solve(
        source,
        &local,
        &mut geometry,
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

fn visible_geometry<S: GraphSource + ?Sized>(
    source: &S,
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

/// Walk occupied intervals outward from the insertion band on the sibling axis.
pub fn root_drop_position<S: GraphSource + ?Sized>(
    source: &S,
    preview: &DropPreview,
    geometry: &LayoutGeometry,
    fallback: CanvasSize,
    size: CanvasSize,
    gap: f32,
) -> Option<CanvasPoint> {
    let DropIntent::InsertSibling {
        parent: None,
        after_node,
        indicator_start,
        indicator_end,
        ..
    } = preview.intent
    else {
        return None;
    };
    if !indicator_start.is_finite()
        || !indicator_end.is_finite()
        || !size.is_positive_finite()
        || !fallback.is_positive_finite()
        || !gap.is_finite()
        || gap < 0.
    {
        return None;
    }
    let horizontal = indicator_start.x == indicator_end.x && indicator_start.y != indicator_end.y;
    let axes = |x: f32, y: f32| {
        let (a, b) = if horizontal { (y, x) } else { (x, y) };
        (f64::from(a), f64::from(b))
    };
    let (cross, line) = axes(indicator_start.x, indicator_start.y);
    let (width, height) = axes(size.width, size.height);
    let gap = f64::from(gap);
    let before = after_node.is_some()
        && (preview.target_node.is_none() || preview.target_node == after_node);
    let mut intervals = Vec::new();
    let mut valid = true;
    source.for_each_node(&mut |node| {
        if node.hidden {
            return;
        }
        let size = node
            .sizing
            .resolve(geometry.node_sizes.get(&node.id).copied(), fallback);
        let Some(bounds) = jellyflow::node_bounds_checked(node.pos, size, node.origin) else {
            valid = false;
            return;
        };
        let (left, top) = axes(bounds.left(), bounds.top());
        let (right, bottom) = axes(bounds.right(), bounds.bottom());
        if left < cross + width + gap && right + gap > cross {
            intervals.push((top, bottom));
        }
    });
    if !valid {
        return None;
    }
    intervals.sort_by(|a, b| {
        if before {
            b.1.total_cmp(&a.1)
        } else {
            a.0.total_cmp(&b.0)
        }
    });
    let mut pos = if before {
        line - height - gap
    } else {
        line + gap
    };
    for (start, end) in intervals {
        if pos < end + gap && pos + height + gap > start {
            pos = if before {
                start - gap - height
            } else {
                end + gap
            };
        }
    }
    // Round away from the occupied interval so narrowing never consumes clearance.
    let rounded = pos as f32;
    let pos = if before && f64::from(rounded) > pos {
        rounded.next_down()
    } else if !before && f64::from(rounded) < pos {
        rounded.next_up()
    } else {
        rounded
    };
    let candidate = if horizontal {
        CanvasPoint::new(pos, cross as f32)
    } else {
        CanvasPoint::new(cross as f32, pos)
    };
    let rect = jellyflow::node_bounds_checked(candidate, size, (0., 0.))?;
    (rect.right() > rect.left() && rect.bottom() > rect.top()).then_some(candidate)
}
