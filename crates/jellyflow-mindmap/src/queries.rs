use crate::{
    MindmapCommand, MindmapError, MindmapLayout, MindmapPolicy, PendingNodeSpec,
    draft::Draft,
    ordering::{BranchIndex, Measurements, descendants, facts, root},
    planner::{finish_layout, prepare},
    projection::{Overrides, SpeculativeView, fresh_projection},
};
use jellyflow::FxHashMap;
use jellyflow::{
    CanvasEffects, CanvasEngine, CanvasEvent, CanvasPoint, CanvasRect, CanvasSize, CanvasView,
    ChangeBatch, DropIntent, DropPreview, DropRequest, GraphSource, LayoutSnapshot, NodeFacts,
    NodeId, StoreError, node_bounds_checked,
};
use jellyflow_layout::{
    BilateralBalancePolicy, LayoutAlgorithm, LayoutGeometry, LayoutNodePosition, LayoutRequest,
    LayoutResult, LayoutScope, LayoutScratch, RadialOptions, TreeForestPolicy, TreeMode,
    TreeOptions, layout_with_scratch,
};
use rustc_hash::FxHashSet;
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
    let mut request = LayoutRequest::new(layout_algorithm(policy, balance))
        .with_scope(LayoutScope::Branches(roots.to_vec()))
        // Reuse the measurement table for placement checks and any retry.
        .with_geometry(std::mem::take(geometry).with_default_node_size(policy.default_card_size))
        .with_budget(policy.budget)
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

fn layout_algorithm(policy: &MindmapPolicy, balance: BilateralBalancePolicy) -> LayoutAlgorithm {
    let mode = match policy.layout {
        MindmapLayout::Bilateral => TreeMode::Bilateral,
        MindmapLayout::Right => TreeMode::Right,
        MindmapLayout::Left => TreeMode::Left,
        MindmapLayout::TopDown => TreeMode::TopDown,
        MindmapLayout::BottomUp => TreeMode::BottomUp,
        MindmapLayout::IndentOutline => TreeMode::IndentOutline,
        MindmapLayout::Radial(options) => {
            let mut radial = RadialOptions::default()
                .with_direction(options.direction)
                .with_source(options.source);
            radial.node_gap = policy.spacing.nodesep;
            radial.rank_gap = policy.spacing.ranksep;
            radial.component_gap = policy.spacing.edgesep;
            radial.margin = options.margin;
            radial.include_containers = options.include_containers;
            return LayoutAlgorithm::Radial(radial);
        }
    };
    LayoutAlgorithm::Tree(
        TreeOptions::new(mode)
            .with_forest_policy(TreeForestPolicy::PreserveRootPositions)
            .with_gaps(policy.spacing.nodesep, policy.spacing.ranksep)
            .with_root_rank_gap(policy.root_rank_gap)
            .with_balance_policy(balance),
    )
}

/// Preview only the destination component. The pointer continues to probe resting geometry.
pub fn plan_ghost_slot<S: GraphSource + ?Sized>(
    source: &S,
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
    let mut geometry = visible_geometry(source, &SpeculativeView::live(view), &roots);
    for &id in geometry.visible_nodes.as_ref()? {
        if let Some(pos) = view.view_resting_pos(id) {
            geometry.view_positions.insert(id, pos);
        }
    }
    let mut moving = drag_roots.to_vec();
    let external = moving.is_empty();
    let staged = if external {
        let id = (0..=u128::MAX)
            .rev()
            .map(NodeId::from_u128)
            .find(|&id| source.node(id).is_none())?;
        let mut staged = Draft::new(source);
        staged
            .add(
                &PendingNodeSpec::new(id, policy.default_card_size),
                source.node(target)?.pos,
            )
            .ok()?;
        moving.push(id);
        geometry.visible_nodes.as_mut()?.insert(id);
        Some(staged)
    } else {
        None
    };
    let command = MindmapCommand::Drop(DropRequest::new(
        *preview,
        moving,
        vec![],
        CanvasPoint::default(),
        CanvasPoint::default(),
        external.then(|| "preview".into()),
        ChangeBatch::default(),
    ));
    if let Some(staged) = staged.as_ref() {
        return ghost_positions(
            staged, view, policy, scratch, geometry, &command, hovered, target,
        );
    }
    ghost_positions(
        source, view, policy, scratch, geometry, &command, hovered, target,
    )
}

#[allow(clippy::too_many_arguments)]
fn ghost_positions<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    policy: &MindmapPolicy,
    scratch: &mut LayoutScratch,
    mut geometry: LayoutGeometry,
    command: &MindmapCommand,
    hovered: NodeId,
    target: NodeId,
) -> Option<FxHashMap<NodeId, CanvasPoint>> {
    let MindmapCommand::Drop(request) = command else {
        return None;
    };
    let moving = &request.drag_roots;
    let external = request.external_payload_id.is_some();
    let (mut draft, mut plan) = prepare(source, policy, &geometry, scratch, command).ok()?;
    // The destination is visible, so only its own fold can hide newly attached children.
    if view.is_collapsed(target) {
        let visible = geometry.visible_nodes.as_mut()?;
        for id in descendants(&draft, moving) {
            visible.remove(&id);
        }
    }
    plan.affected_roots = vec![hovered];
    let local = scoped_policy(source, view, policy, hovered).ok()?;
    finish_layout(
        &mut draft, &local, &geometry, scratch, command, &mut plan, true,
    )
    .ok()?;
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
    let old_count = engine.view().fold_compaction_overrides().len();
    let fresh = fresh_projection(source, engine);
    let layouts = plan_fold_compaction(
        source,
        &SpeculativeView::live(fresh.as_deref().unwrap_or(engine).view()),
        policy,
        scratch,
        options,
    )?;
    engine.sync(source);
    Ok(commit_layouts(engine, layouts, options)
        || old_count != engine.view().fold_compaction_overrides().len())
}

impl From<bool> for CompactionOptions {
    fn from(animate: bool) -> Self {
        Self::new(animate)
    }
}

/// Synchronize resting anchors and forward pending engine events and frame requests.
pub fn sync_fold_compaction_with_effects<S: GraphSource + ?Sized>(
    source: &S,
    engine: &mut CanvasEngine,
    policy: &MindmapPolicy,
    scratch: &mut LayoutScratch,
    options: impl Into<CompactionOptions>,
) -> Result<CanvasEffects, MindmapError> {
    let selection = engine.view().selection().clone();
    let revision = engine.view().scene_rev();
    let changed =
        sync_fold_compaction_with_options(source, engine, policy, scratch, options.into())?;
    Ok(fold_effects(
        engine,
        changed || engine.view().scene_rev() != revision,
        &selection,
    ))
}

/// Toggle a local fold and immediately report the final selection and animation demand.
pub fn toggle_fold_compacted_with_effects<S: GraphSource + ?Sized>(
    source: &S,
    engine: &mut CanvasEngine,
    policy: &MindmapPolicy,
    scratch: &mut LayoutScratch,
    node: NodeId,
    options: CompactionOptions,
) -> Result<CanvasEffects, MindmapError> {
    let selection = engine.view().selection().clone();
    let changed = toggle_fold_compacted(source, engine, policy, scratch, node, options)?;
    Ok(fold_effects(engine, changed, &selection))
}

fn fold_effects(
    engine: &mut CanvasEngine,
    changed: bool,
    before: &jellyflow::Selection,
) -> CanvasEffects {
    let mut effects = layout_effects(engine, changed);
    if before != engine.view().selection() {
        effects.events.push(CanvasEvent::SelectionChanged {
            selection: engine.view().selection().clone(),
            origin: jellyflow::ChangeOrigin::Programmatic,
        });
        effects.redraw = true;
    }
    effects
}

pub(crate) fn layout_effects(engine: &mut CanvasEngine, changed: bool) -> CanvasEffects {
    let mut effects = engine.take_pending_effects();
    effects.redraw |= changed;
    effects
}

pub(crate) fn commit_layouts(
    engine: &mut CanvasEngine,
    layouts: RestingLayouts,
    options: CompactionOptions,
) -> bool {
    let changed = engine.view().fold_compaction_overrides() != &layouts;
    if changed || (!options.animate && engine.is_layout_animating()) {
        engine.replace_fold_compaction_overrides(layouts, options.animate);
    }
    changed
}

pub(crate) type RestingLayouts = BTreeMap<NodeId, FxHashMap<NodeId, CanvasPoint>>;

fn component_root(
    mut node: NodeId,
    memo: &mut FxHashMap<NodeId, Option<NodeId>>,
    path: &mut Vec<NodeId>,
    parent_of: impl Fn(NodeId) -> Option<NodeId>,
) -> NodeId {
    use std::collections::hash_map::Entry;

    let root = loop {
        match memo.entry(node) {
            // An unresolved entry belongs to this path, so a malformed cycle
            // also terminates with one representative for the component.
            Entry::Occupied(entry) => break entry.get().unwrap_or(node),
            Entry::Vacant(entry) => entry.insert(None),
        };
        path.push(node);
        let Some(parent) = parent_of(node) else {
            break node;
        };
        node = parent;
    };
    for node in path.drain(..) {
        memo.insert(node, Some(root));
    }
    root
}

fn fold_compaction_roots<S: GraphSource + ?Sized>(
    source: &S,
    view: &SpeculativeView<'_>,
    options: CompactionOptions,
) -> BTreeSet<NodeId> {
    let mut roots = BTreeSet::new();
    let mut memo = FxHashMap::default();
    let mut path = Vec::new();
    let focus = view.focus_root();
    let parent_of = |id| {
        source
            .node(id)?
            .hierarchy_parent()
            .filter(|&parent| source.node(parent).is_some())
    };
    source.for_each_node(&mut |node| {
        let id = node.id;
        if view.is_node_effectively_visible(id)
            && view.is_collapsed(id)
            && view.base.has_branch_children(id)
        {
            // Authored ancestry includes hidden parents. Focus hoists its subtree.
            roots.insert(
                focus.unwrap_or_else(|| component_root(id, &mut memo, &mut path, parent_of)),
            );
        }
    });
    if options.preserve_measured_roots {
        // A visible root can need reflow even if its measurements match the
        // baseline. Compare all solved positions with the authored positions below.
        let candidates = focus
            .as_ref()
            .map_or_else(|| view.base.branch_children(None), std::slice::from_ref);
        roots.extend(
            candidates
                .iter()
                .copied()
                .filter(|&id| view.is_node_effectively_visible(id)),
        );
    }
    roots
}

pub(crate) fn plan_fold_compaction<S: GraphSource + ?Sized>(
    source: &S,
    view: &SpeculativeView<'_>,
    policy: &MindmapPolicy,
    scratch: &mut LayoutScratch,
    options: CompactionOptions,
) -> Result<RestingLayouts, MindmapError> {
    let roots = fold_compaction_roots(source, view, options);
    // Draft builds missing branch and summary indexes once, and delegates
    // indexed lookups to the source without copying its node records.
    let mut layouts = BTreeMap::new();
    let mut local = policy.clone();
    local.container_fit = None;
    if !roots.is_empty() {
        let hierarchy = Draft::new(source);
        for root in roots {
            let map = compact_projected(&hierarchy, view, &local, root, scratch)?;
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
    Ok(layouts)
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
    if source.node(node).is_none() {
        return Ok(false);
    }
    let fresh = fresh_projection(source, engine);
    let base = fresh.as_deref().unwrap_or(engine).view();
    let expanding = base.is_collapsed(node);
    if !expanding && !base.has_branch_children(node) {
        return Ok(false);
    }
    let view = SpeculativeView::project(source, base, Overrides::toggle(base, node));
    let layouts = plan_fold_compaction(source, &view, policy, scratch, options)?;
    let mut revealed = Vec::new();
    if expanding && options.animate {
        revealed = base.descendants(node);
        revealed.retain(|&id| !base.is_node_effectively_visible(id));
    }
    if !engine.toggle_view_collapsed_with_animation(source, node, false) {
        return Ok(false);
    }
    commit_layouts(engine, layouts, options);
    if !revealed.is_empty() {
        engine.spawn_layout_from(source, node, revealed);
    }
    Ok(true)
}

/// Recompute resting positions before animating from a captured [`LayoutSnapshot`].
pub fn sync_and_animate_from_snapshot<S: GraphSource + ?Sized>(
    source: &S,
    engine: &mut CanvasEngine,
    policy: &MindmapPolicy,
    scratch: &mut LayoutScratch,
    before: &LayoutSnapshot,
    preserve_measured_roots: bool,
) -> Result<bool, MindmapError> {
    sync_fold_compaction_with_options(
        source,
        engine,
        policy,
        scratch,
        CompactionOptions::new(false).with_preserve_measured_roots(preserve_measured_roots),
    )?;
    Ok(engine.animate_layout_from_rect_snapshot(before, source))
}

/// Compact a synchronized view's visible subtree without changing any document coordinates.
pub fn compact_view_for_fold<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    policy: &MindmapPolicy,
    root: NodeId,
    scratch: &mut LayoutScratch,
) -> Result<FxHashMap<NodeId, CanvasPoint>, MindmapError> {
    compact_projected(source, &SpeculativeView::live(view), policy, root, scratch)
}

fn scoped_policy<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    policy: &MindmapPolicy,
    root: NodeId,
) -> Result<MindmapPolicy, MindmapError> {
    let mut local = policy.clone();
    // Focus changes the solve boundary, but only document roots get the first-rank gap.
    if facts(source, root)?.hierarchy_parent().is_some() {
        local.root_rank_gap = None;
    }
    if !local.layout.is_radial() {
        local.layout = MindmapLayout::from_branch_mode(
            BranchIndex::new(source, policy, Measurements::View(view))
                .get(root)?
                .mode,
        );
    }
    Ok(local)
}

fn compact_projected<S: GraphSource + ?Sized>(
    source: &S,
    view: &SpeculativeView<'_>,
    policy: &MindmapPolicy,
    root: NodeId,
    scratch: &mut LayoutScratch,
) -> Result<FxHashMap<NodeId, CanvasPoint>, MindmapError> {
    let local = scoped_policy(source, view.base, policy, root)?;
    let mut geometry = visible_geometry(source, view, &[root]);
    let result = solve(
        source,
        &local,
        &mut geometry,
        &[root],
        None,
        BilateralBalancePolicy::KeepExistingSide,
        scratch,
    )?;
    let mut positions: FxHashMap<_, _> = if local.container_fit.is_none() {
        result.try_to_view_positions(source)?.into_iter().collect()
    } else {
        let mut positions: FxHashMap<_, _> = result
            .nodes
            .iter()
            .filter_map(|p| source.node(p.node).map(|n| (p.node, n.pos)))
            .collect();
        for change in
            result.try_into_changes(source, &jellyflow_layout::LayoutApplyOptions::geometry())?
        {
            if let jellyflow::GraphChange::MoveNodes(moves) = change {
                positions.extend(moves);
            }
        }
        positions
    };
    if view.preserves_container_rects() {
        preserve_pinned_collapsed_members(source, view, &geometry, &mut positions);
    }
    Ok(positions)
}

fn preserve_pinned_collapsed_members<S: GraphSource + ?Sized>(
    source: &S,
    view: &SpeculativeView<'_>,
    geometry: &LayoutGeometry,
    positions: &mut FxHashMap<NodeId, CanvasPoint>,
) {
    if geometry.view_container_rects.is_empty() {
        return;
    }
    let mut pending: Vec<NodeId> = geometry
        .view_container_rects
        .keys()
        .copied()
        .filter(|&id| {
            (view.is_container_collapsed(id) || !view.is_node_effectively_visible(id))
                && (positions.contains_key(&id) || has_container_ancestor_in(source, id, positions))
        })
        .collect();
    if pending.is_empty() {
        return;
    }
    let indexed = source.index_capabilities().container_children;
    let mut children = FxHashMap::<NodeId, Vec<NodeId>>::default();
    if !indexed {
        source.for_each_node(&mut |node| {
            if let Some(parent) = node.container {
                children.entry(parent).or_default().push(node.id);
            }
        });
    }
    let mut visited = FxHashSet::default();
    while let Some(id) = pending.pop() {
        if !visited.insert(id) {
            continue;
        }
        if indexed {
            source.for_each_container_child(id, &mut |child| pending.push(child));
        } else if let Some(members) = children.get(&id) {
            pending.extend(members.iter().copied());
        }
        if view.is_node_effectively_visible(id) {
            continue;
        }
        let Some(node) = source.node(id) else {
            continue;
        };
        if geometry.view_container_rects.contains_key(&id) {
            positions.remove(&id);
        } else if let Some(prev) = view.base.view_resting_pos(id)
            && prev.is_finite()
            && prev != node.pos
        {
            positions.insert(id, prev);
        } else {
            positions.remove(&id);
        }
    }
}

fn has_container_ancestor_in<S: GraphSource + ?Sized>(
    source: &S,
    mut id: NodeId,
    positions: &FxHashMap<NodeId, CanvasPoint>,
) -> bool {
    let mut seen = FxHashSet::from_iter([id]);
    while let Some(parent) = source.node(id).and_then(|node| node.container) {
        if !seen.insert(parent) {
            break;
        }
        if positions.contains_key(&parent) {
            return true;
        }
        id = parent;
    }
    false
}

fn visible_geometry<S: GraphSource + ?Sized>(
    source: &S,
    view: &SpeculativeView<'_>,
    roots: &[NodeId],
) -> LayoutGeometry {
    let mut geometry = LayoutGeometry::default();
    let mut visible = BTreeSet::new();
    if view.preserves_container_rects() {
        for (&id, &rect) in view.base.view_container_rect_overrides() {
            if rect.is_positive_finite() && source.node(id).is_some_and(|node| node.is_container) {
                geometry.view_container_rects.insert(id, rect);
            }
        }
    }
    for id in descendants(source, roots) {
        if view.is_node_effectively_visible(id) {
            visible.insert(id);
            if let Some(size) = view.base.node_size(id) {
                geometry.node_sizes.insert(id, size);
            }
        } else if let Some(proxy) = view.visible_endpoint_or_proxy(id).filter(|&p| p != id) {
            geometry.endpoint_proxies.insert(id, proxy);
        }
        if let Some(size) = view.header_size(source, id) {
            geometry.collapsed_containers.insert(id, size);
        }
    }
    geometry.with_visible_nodes(visible)
}

pub(crate) fn obstacle_bounds(
    node: &NodeFacts<'_>,
    geometry: &LayoutGeometry,
    fallback: CanvasSize,
    placement: Option<&LayoutNodePosition>,
) -> Result<Option<CanvasRect>, StoreError> {
    let collapsed = geometry.is_container_collapsed(node);
    if !geometry.is_visible(node) || (node.is_container && !collapsed) {
        return Ok(None);
    }
    let projected = geometry
        .view_container_rects
        .get(&node.id)
        .filter(|_| node.is_container);
    let pos = placement.map_or_else(
        || {
            geometry
                .view_positions
                .get(&node.id)
                .copied()
                .unwrap_or(node.pos)
        },
        |p| p.pos,
    );
    let size = placement.filter(|_| !collapsed).map_or_else(
        || {
            node.sizing
                .resolve(geometry.node_sizes.get(&node.id).copied(), fallback)
        },
        |p| p.size,
    );
    let expanded = match (placement, projected) {
        (None, Some(rect)) => *rect,
        _ => node_bounds_checked(pos, size, node.origin).ok_or(StoreError::InvalidGeometry)?,
    };
    let size = geometry
        .collapsed_container_size(node, expanded.size)
        .unwrap_or(expanded.size);
    let rect = CanvasRect::new(expanded.origin, size);
    rect.is_positive_finite()
        .then_some(Some(rect))
        .ok_or(StoreError::InvalidGeometry)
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
    geometry.for_each_visible_node(source, |node| {
        let bounds = match obstacle_bounds(&node, geometry, fallback, None) {
            Ok(Some(bounds)) => bounds,
            Ok(None) => return,
            Err(_) => {
                valid = false;
                return;
            }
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
    intervals.sort_unstable_by(|a, b| {
        if before {
            b.1.total_cmp(&a.1).then_with(|| b.0.total_cmp(&a.0))
        } else {
            a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1))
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

#[cfg(test)]
mod tests {
    use super::*;
    use jellyflow::{EdgeFacts, EdgeId, Graph, GraphId, GraphRevisions, Node};
    use std::cell::Cell;

    #[test]
    fn folded_comb_walks_each_ancestor_at_most_once() {
        struct Counted<'a> {
            graph: &'a Graph,
            reads: Cell<usize>,
        }

        impl GraphSource for Counted<'_> {
            fn source_id(&self) -> GraphId {
                self.graph.source_id()
            }
            fn revisions(&self) -> Option<GraphRevisions> {
                None
            }
            fn node(&self, id: NodeId) -> Option<NodeFacts<'_>> {
                self.reads.set(self.reads.get() + 1);
                self.graph.node(id)
            }
            fn for_each_node(&self, f: &mut dyn FnMut(NodeFacts<'_>)) {
                self.graph.for_each_node(f);
            }
            fn edge(&self, _: EdgeId) -> Option<EdgeFacts<'_>> {
                None
            }
            fn for_each_edge(&self, _: &mut dyn FnMut(EdgeFacts<'_>)) {}
        }

        const DEPTH: u64 = 2048;
        let id = NodeId::from_u64;
        let card = |n| Node::new("card", CanvasPoint::default(), ()).with_id(id(n));
        let mut graph = Graph::new();
        graph.add_node(card(1));
        for i in 1..=DEPTH {
            let tooth = DEPTH + i + 1;
            graph.add_node(card(i + 1).with_branch_parent(id(i), 0));
            graph.add_node(
                card(tooth)
                    .with_branch_parent(id(i), 1)
                    .with_collapsed(true),
            );
            graph.add_node(card(tooth + DEPTH).with_branch_parent(id(tooth), 0));
        }
        let mut view = CanvasView::default();
        view.sync_graph(&graph);
        let source = Counted {
            graph: &graph,
            reads: Cell::new(0),
        };
        assert_eq!(
            fold_compaction_roots(
                &source,
                &SpeculativeView::live(&view),
                CompactionOptions::new(false)
            ),
            BTreeSet::from([id(1)]),
        );
        // One lookup per visited node and one existence check per parent link.
        assert_eq!(source.reads.get(), 4 * DEPTH as usize - 1);
    }
}
