use crate::{
    CompactionOptions, MindmapError, MindmapPolicy, RevealReturnStack,
    ordering::{BranchIndex, Measurements},
    projection::{Overrides, SpeculativeView, camera_at, fresh_projection},
    queries::{RestingLayouts, commit_layouts, layout_effects, plan_fold_compaction},
};
use jellyflow::{
    BranchLayoutMode as Mode, BranchSide, CanvasEffects, CanvasEngine, CanvasView, GraphSource,
    HandlePosition, NodeId, RevealGeometrySource, RevealOptions, RevealOutcome, RevealPlan,
    RevealTarget, ViewportTransition,
};
use jellyflow_layout::LayoutScratch;

/// Reveal a card, then reframe it after any change to the visible hierarchy.
/// The returned plan describes both passes and restores the original camera,
/// focus, folds and optional selection. A failed solve rolls back the reveal.
pub fn reveal_node_compacted<S: GraphSource + ?Sized>(
    source: &S,
    engine: &mut CanvasEngine,
    policy: &MindmapPolicy,
    scratch: &mut LayoutScratch,
    node: NodeId,
    options: RevealOptions,
    transition: Option<ViewportTransition>,
) -> Result<Option<(RevealPlan, CanvasEffects)>, MindmapError> {
    reveal_node_compacted_with_options(
        source,
        engine,
        policy,
        scratch,
        node,
        options,
        CompactionOptions::new(transition.is_some()),
        transition,
    )
}

/// Reveal a node using explicit resting layout options.
#[allow(clippy::too_many_arguments)]
pub fn reveal_node_compacted_with_options<S: GraphSource + ?Sized>(
    source: &S,
    engine: &mut CanvasEngine,
    policy: &MindmapPolicy,
    scratch: &mut LayoutScratch,
    node: NodeId,
    options: RevealOptions,
    compaction: CompactionOptions,
    transition: Option<ViewportTransition>,
) -> Result<Option<(RevealPlan, CanvasEffects)>, MindmapError> {
    compact_reveal(
        source,
        engine,
        policy,
        scratch,
        RevealAction::Node(node),
        options,
        compaction,
        transition,
    )
}

/// Begin or extend a temporary reveal, then frame the target at its compacted position.
/// The original return point is retained across both passes and any chained peeks.
#[allow(clippy::too_many_arguments)]
pub fn begin_peek_reveal_compacted<S: GraphSource + ?Sized>(
    source: &S,
    engine: &mut CanvasEngine,
    policy: &MindmapPolicy,
    scratch: &mut LayoutScratch,
    target: RevealTarget,
    options: RevealOptions,
    compaction: CompactionOptions,
    transition: Option<ViewportTransition>,
) -> Result<Option<(RevealPlan, CanvasEffects)>, MindmapError> {
    let compaction = CompactionOptions {
        animate: false,
        ..compaction
    };
    compact_reveal(
        source,
        engine,
        policy,
        scratch,
        RevealAction::Peek(target),
        options,
        compaction,
        transition,
    )
}

enum RevealAction {
    Node(NodeId),
    Peek(RevealTarget),
}

fn preserve_projected_layouts(view: &CanvasView, layouts: &mut RestingLayouts) {
    if !view.is_projected_view() {
        return;
    }
    layouts.retain(|_, map| {
        map.retain(|&id, _| !view.is_node_projected(id));
        !map.is_empty()
    });
    for (&root, positions) in view.view_layout_overrides() {
        layouts.entry(root).or_default().extend(positions);
    }
}

#[allow(clippy::too_many_arguments)]
fn compact_reveal<S: GraphSource + ?Sized>(
    source: &S,
    engine: &mut CanvasEngine,
    policy: &MindmapPolicy,
    scratch: &mut LayoutScratch,
    action: RevealAction,
    options: RevealOptions,
    compaction: CompactionOptions,
    transition: Option<ViewportTransition>,
) -> Result<Option<(RevealPlan, CanvasEffects)>, MindmapError> {
    let fresh = fresh_projection(source, engine);
    let current = fresh.as_deref().unwrap_or(engine);
    let target = match action {
        RevealAction::Node(node) => RevealTarget::Node(node),
        RevealAction::Peek(_)
            if engine.document_key() == Some(source.document_key())
                && engine.is_camera_preview_active() =>
        {
            return Ok(None);
        }
        RevealAction::Peek(target) => target,
    };
    let size = engine.viewport_size();
    let Some(first) = current.plan_reveal(source, target, size, options) else {
        return Ok(None);
    };
    let changes = Overrides::reveal(&first);
    let changed = !changes.is_empty();
    let mut reframe = None;
    if changed || matches!(action, RevealAction::Peek(_)) || compaction.preserve_measured_roots {
        let view = SpeculativeView::project(source, current.view(), changes)
            .with_collapsed_container_sizing(current.profile().scene.collapsed_container_sizing);
        let mut layouts = plan_fold_compaction(source, &view, policy, scratch, compaction)?;
        preserve_projected_layouts(current.view(), &mut layouts);
        if changed || &layouts != current.view().view_layout_overrides() {
            let Some(rect) = view.resting_target(source, &layouts, target) else {
                return Ok(None);
            };
            // The second move starts at the first destination, even during a flight.
            let camera = first
                .moved
                .then(|| camera_at(current, first.target_viewport));
            let Some(last) = camera.as_deref().unwrap_or(current).plan_reveal(
                source,
                RevealTarget::CanvasRect(rect),
                size,
                options
                    .with_geometry_source(RevealGeometrySource::Resting)
                    .with_restore_selection(false),
            ) else {
                return Ok(None);
            };
            reframe = Some((layouts, last));
        }
    }

    // All geometry and both camera destinations are valid. The core owns the
    // original peek return point, including its private resting-layout snapshot.
    let applied = match action {
        RevealAction::Peek(target) => engine.begin_peek_reveal(source, target, options, transition),
        RevealAction::Node(node) if fresh.is_some() => {
            engine.reveal_node(source, node, options, transition)
        }
        RevealAction::Node(_) => {
            let (outcome, effects) = engine.apply_reveal_checked(source, &first, transition);
            (outcome != RevealOutcome::Stale).then_some((first, effects))
        }
    };
    let Some((first, mut effects)) = applied else {
        return Ok(None);
    };
    let Some((layouts, last)) = reframe else {
        return Ok(Some((first, effects)));
    };
    let changed = commit_layouts(engine, layouts, compaction);
    effects.merge(layout_effects(engine, changed));
    if last.moved {
        let more = match transition {
            Some(motion) => engine.animate_viewport_to(last.target_viewport, motion),
            None => engine.set_viewport(last.target_viewport),
        };
        effects.merge(more);
    }
    Ok(Some((RevealPlan::compose_two_phase(first, last), effects)))
}

/// End the temporary reveal and rebuild the returned view's resting positions from current sizes.
pub fn end_peek_reveal_compacted<S: GraphSource + ?Sized>(
    source: &S,
    engine: &mut CanvasEngine,
    policy: &MindmapPolicy,
    scratch: &mut LayoutScratch,
    compaction: CompactionOptions,
    transition: Option<ViewportTransition>,
) -> Result<Option<CanvasEffects>, MindmapError> {
    let Some(restore) = engine
        .peek_restore()
        .filter(|r| r.document_key() == source.document_key())
    else {
        return Ok(None);
    };
    let fresh = fresh_projection(source, engine);
    let current = fresh.as_deref().unwrap_or(engine);
    let base = current.view();
    let changes = Overrides::restore(source, base, restore);
    let view = SpeculativeView::project(source, base, changes)
        .with_collapsed_container_sizing(current.profile().scene.collapsed_container_sizing);
    let mut layouts = plan_fold_compaction(source, &view, policy, scratch, compaction)?;
    let Some(mut effects) = engine.end_peek_reveal(source, transition) else {
        return Ok(None);
    };
    preserve_projected_layouts(engine.view(), &mut layouts);
    let changed = commit_layouts(engine, layouts, compaction);
    effects.merge(layout_effects(engine, changed));
    Ok(Some(effects))
}

/// Restore the latest return point and recompact its folds or focus scope.
/// Returns the entry's payload. A document switch clears stale history. On
/// layout failure the view and the entry remain unchanged.
pub fn pop_reveal_return_compacted<S: GraphSource + ?Sized, T>(
    stack: &mut RevealReturnStack<T>,
    source: &S,
    engine: &mut CanvasEngine,
    policy: &MindmapPolicy,
    scratch: &mut LayoutScratch,
    compaction: CompactionOptions,
    transition: Option<ViewportTransition>,
) -> Result<Option<(CanvasEffects, T)>, MindmapError> {
    let Some((restore, _)) = stack.peek() else {
        return Ok(None);
    };
    if source.document_key() != restore.document_key() {
        stack.clear();
        return Ok(None);
    }
    let layouts = if !restore.unfolded_ancestors.is_empty()
        || !restore.unfolded_containers.is_empty()
        || restore.previous_focus_root.is_some()
        || compaction.preserve_measured_roots
    {
        let fresh = fresh_projection(source, engine);
        let current = fresh.as_deref().unwrap_or(engine);
        let base = current.view();
        let view =
            SpeculativeView::project(source, base, Overrides::restore(source, base, restore))
                .with_collapsed_container_sizing(
                    current.profile().scene.collapsed_container_sizing,
                );
        Some(plan_fold_compaction(
            source, &view, policy, scratch, compaction,
        )?)
    } else {
        None
    };
    let mut effects = engine.restore_reveal(source, restore, transition);
    if let Some(mut layouts) = layouts {
        preserve_projected_layouts(engine.view(), &mut layouts);
        let changed = commit_layouts(engine, layouts, compaction);
        effects.merge(layout_effects(engine, changed));
    }
    Ok(stack.pop().map(|(_, payload)| (effects, payload)))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ArrowDirection {
    Left,
    Right,
    Up,
    Down,
}

/// Follow the effective growth axis and skip folded, hidden and out-of-focus nodes.
pub fn navigate_branch<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    policy: &MindmapPolicy,
    current: NodeId,
    dir: ArrowDirection,
) -> Option<NodeId> {
    use ArrowDirection::*;
    if !view.is_node_effectively_visible(current) {
        return None;
    }
    let parent = source.node(current)?.hierarchy_parent();
    let mut index = BranchIndex::new(source, policy, Measurements::View(view));
    let outgoing = index.get(current).ok()?;
    let zone = match parent {
        Some(p) => index.get(p).ok()?,
        None => outgoing,
    };
    if policy.layout.is_radial() || zone.mode.is_radial() || outgoing.mode.is_radial() {
        let center = view.node_rect(source, current)?.center()?;
        let siblings = parent.map_or_else(
            || view.branch_children(None).to_vec(),
            |p| view.outline_children(p),
        );
        return parent
            .into_iter()
            .chain(view.outline_children(current))
            .chain(siblings)
            .filter(|&id| id != current && view.is_node_effectively_visible(id))
            .filter_map(|id| {
                let candidate = view.node_rect(source, id)?.center()?;
                let x = f64::from(candidate.x) - f64::from(center.x);
                let y = f64::from(candidate.y) - f64::from(center.y);
                let (forward, cross) = match dir {
                    Left => (-x, y),
                    Right => (x, y),
                    Up => (-y, x),
                    Down => (y, x),
                };
                (forward > 0. && cross.abs() <= forward).then_some((id, x * x + y * y))
            })
            .min_by(|(a, da), (b, db)| da.total_cmp(db).then_with(|| a.cmp(b)))
            .map(|(id, _)| id);
    }
    let split = parent.is_some() && zone.splits();
    let wing = if split {
        index.side_of(current)
    } else {
        zone.wing
    };
    let incoming = zone.mode.resolve_axes(wing);
    let growth = outgoing.mode.resolve_axes(outgoing.wing).growth_handle;
    let handle = match dir {
        Up => HandlePosition::Top,
        Down => HandlePosition::Bottom,
        Left => HandlePosition::Left,
        Right => HandlePosition::Right,
    };
    let adjacent = |ids: Vec<NodeId>, prev: bool| {
        let index = ids.iter().position(|&id| id == current)?;
        ids.get(if prev {
            index.checked_sub(1)?
        } else {
            index + 1
        })
        .copied()
    };
    if zone.mode == Mode::IndentOutline
        && outgoing.mode == Mode::IndentOutline
        && matches!(dir, Up | Down)
    {
        return adjacent(
            view.build_outline_projection()
                .into_iter()
                .map(|r| r.node)
                .collect(),
            dir == Up,
        );
    }
    let mut children = view
        .outline_children(current)
        .into_iter()
        .filter(|&id| view.is_node_effectively_visible(id));
    // A new zone may grow along the incoming or sibling axis. Prefer an
    // actual child on that axis, then fall back to the parent zone.
    if outgoing.splits() && matches!(dir, Left | Right) {
        let side = if dir == Left {
            BranchSide::Left
        } else {
            BranchSide::Right
        };
        if let Some(child) = children.find(|&id| index.side_of(id) == Some(side)) {
            return Some(child);
        }
    } else if handle == growth
        && let Some(child) = children.next()
    {
        return Some(child);
    }
    if handle == incoming.incoming_handle {
        return parent.filter(|&id| view.is_node_effectively_visible(id));
    }
    if handle == incoming.growth_handle {
        return None;
    }
    let siblings = parent.map_or_else(
        || view.branch_children(None).to_vec(),
        |id| view.outline_children(id),
    );
    adjacent(
        siblings
            .into_iter()
            .filter(|&id| {
                view.is_node_effectively_visible(id) && (!split || index.side_of(id) == wing)
            })
            .collect(),
        matches!(dir, Up | Left),
    )
}
