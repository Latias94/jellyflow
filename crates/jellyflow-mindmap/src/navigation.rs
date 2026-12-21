use crate::{
    CompactionOptions, MindmapError, MindmapPolicy,
    ordering::{BranchIndex, Measurements},
    queries::{RestingLayouts, plan_fold_compaction},
    sync_fold_compaction_with_options,
};
use jellyflow::{
    BranchLayoutMode as Mode, BranchSide, CanvasEffects, CanvasEngine, CanvasView, DocumentKey,
    GraphSource, HandlePosition, NodeId, RevealOptions, RevealPlan, RevealRestore, RevealTarget,
    ViewportTransition,
};
use jellyflow_layout::LayoutScratch;
use std::collections::VecDeque;

fn reveal_target_is_visible<S: GraphSource + ?Sized>(
    source: &S,
    engine: &mut CanvasEngine,
    target: RevealTarget,
) -> bool {
    if engine.document_key() != Some(source.document_key()) {
        return false;
    }
    engine.sync(source);
    match target {
        RevealTarget::Node(node) | RevealTarget::NodeSubRect { node, .. } => {
            engine.view().is_node_effectively_visible(node)
        }
        RevealTarget::CanvasRect(_) => true,
        _ => false,
    }
}

fn same_resting_layouts(
    engine: &CanvasEngine,
    planned: &Option<Result<RestingLayouts, MindmapError>>,
) -> bool {
    matches!(planned, Some(Ok(layouts)) if layouts == engine.view().view_layout_overrides())
}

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
    let visible = reveal_target_is_visible(source, engine, RevealTarget::Node(node));
    if visible && !compaction.preserve_measured_roots {
        return Ok(engine.reveal_node(source, node, options, transition));
    }
    let planned =
        visible.then(|| plan_fold_compaction(source, engine.view(), policy, scratch, compaction));
    if same_resting_layouts(engine, &planned) {
        return Ok(engine.reveal_node(source, node, options, transition));
    }
    // Focus changes can clear both resting positions and in-flight animations.
    // Stage the entire operation so even an unavailable second reveal is atomic.
    let mut staged = engine.clone();
    let Some((first, mut effects)) = staged.reveal_node(source, node, options, transition) else {
        return Ok(None);
    };
    let visibility_changed = !first.unfolded_ancestors.is_empty()
        || !first.unfolded_containers.is_empty()
        || first.exit_focus_root;
    let layout_changed = if !visibility_changed && let Some(layouts) = planned {
        staged.replace_all_resting_overrides(layouts?, compaction.animate);
        true
    } else {
        (visibility_changed || compaction.preserve_measured_roots)
            && sync_fold_compaction_with_options(source, &mut staged, policy, scratch, compaction)?
    };
    if !visibility_changed && !layout_changed {
        // A pending mount token belongs to the live engine.
        return Ok(engine.reveal_node(source, node, options, transition));
    }
    effects.redraw |= layout_changed;
    // Plan with resting sizes and positions while preserving layout motion.
    let second = if staged.is_layout_animating() {
        let mut settled = staged.clone();
        settled.set_reduce_motion(true);
        settled
            .reveal_node(source, node, options, transition)
            .map(|(next, _)| {
                let effects = staged.apply_reveal(source, &next, transition);
                (next, effects)
            })
    } else {
        staged.reveal_node(source, node, options, transition)
    };
    let Some((last, more)) = second else {
        return Ok(None);
    };
    effects.redraw |= more.redraw;
    effects.needs_tick = staged.needs_tick();
    effects.events.extend(more.events);
    *engine = staged;
    Ok(Some((RevealPlan::compose_two_phase(first, last), effects)))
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
    let planned = reveal_target_is_visible(source, engine, target)
        .then(|| plan_fold_compaction(source, engine.view(), policy, scratch, compaction));
    if same_resting_layouts(engine, &planned) {
        return Ok(engine.begin_peek_reveal(source, target, options, transition));
    }
    let mut staged = engine.clone();
    let Some((first, mut effects)) = staged.begin_peek_reveal(source, target, options, transition)
    else {
        return Ok(None);
    };
    let visibility_changed = !first.unfolded_ancestors.is_empty()
        || !first.unfolded_containers.is_empty()
        || first.exit_focus_root;
    let layout_changed = if !visibility_changed && let Some(layouts) = planned {
        staged.replace_all_resting_overrides(layouts?, false);
        true
    } else {
        sync_fold_compaction_with_options(source, &mut staged, policy, scratch, compaction)?
    };
    if !visibility_changed && !layout_changed {
        return Ok(engine.begin_peek_reveal(source, target, options, transition));
    }
    effects.redraw |= layout_changed;
    // The resting rectangle also avoids any spring outside the compacted roots.
    let target = match target {
        RevealTarget::Node(id) => staged
            .view()
            .node_rect(source, id)
            .map(RevealTarget::CanvasRect),
        RevealTarget::NodeSubRect { node, local_rect } => staged
            .view()
            .node_rect(source, node)
            .and_then(|rect| local_rect.translated(rect.origin))
            .map(RevealTarget::CanvasRect),
        _ => Some(target),
    };
    let Some((last, more)) =
        target.and_then(|target| staged.begin_peek_reveal(source, target, options, transition))
    else {
        return Ok(None);
    };
    effects.redraw |= more.redraw;
    effects.needs_tick = staged.needs_tick();
    effects.events.extend(more.events);
    *engine = staged;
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
    if !engine.is_peek_reveal_active() {
        return Ok(None);
    }
    let mut staged = engine.clone();
    let Some(mut effects) = staged.end_peek_reveal(source, transition) else {
        return Ok(None);
    };
    effects.redraw |=
        sync_fold_compaction_with_options(source, &mut staged, policy, scratch, compaction)?;
    effects.needs_tick = staged.needs_tick();
    *engine = staged;
    Ok(Some(effects))
}

/// Return points for one document instance, retaining the latest 64 stops.
/// Use [Self::push] for nested navigation or [Self::push_merged] for a series
/// of reveals that should be undone together.
#[derive(Default, Clone, Debug)]
pub struct RevealReturnStack {
    entries: VecDeque<RevealRestore>,
}

impl RevealReturnStack {
    pub const MAX_LEN: usize = 64;

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Discard old stops when switching documents or reloading the same graph.
    pub fn sync_document(&mut self, key: DocumentKey) {
        if self
            .entries
            .back()
            .is_some_and(|top| top.document_key() != key)
        {
            self.clear();
        }
    }

    pub fn push(&mut self, restore: RevealRestore) {
        self.sync_document(restore.document_key());
        if self.len() == Self::MAX_LEN {
            self.entries.pop_front();
        }
        self.entries.push_back(restore);
    }

    /// Extend the latest stop, keeping its original viewport and first observed state.
    pub fn push_merged(&mut self, restore: RevealRestore) {
        if !self
            .entries
            .back_mut()
            .is_some_and(|top| top.merge(&restore))
        {
            self.push(restore);
        }
    }

    /// Restore a matching stop and recompact any restored folds or focus scope.
    /// On layout failure the view has already returned. Keep the stop for retry.
    pub fn pop_and_restore<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        engine: &mut CanvasEngine,
        policy: &MindmapPolicy,
        scratch: &mut LayoutScratch,
        transition: Option<ViewportTransition>,
    ) -> Result<Option<CanvasEffects>, MindmapError> {
        self.pop_and_restore_with_options(
            source,
            engine,
            policy,
            scratch,
            CompactionOptions::new(transition.is_some()),
            transition,
        )
    }

    /// Restore a stop and recompute its resting layout with the requested compaction options.
    pub fn pop_and_restore_with_options<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        engine: &mut CanvasEngine,
        policy: &MindmapPolicy,
        scratch: &mut LayoutScratch,
        compaction: CompactionOptions,
        transition: Option<ViewportTransition>,
    ) -> Result<Option<CanvasEffects>, MindmapError> {
        self.sync_document(source.document_key());
        let Some(restore) = self.entries.back() else {
            return Ok(None);
        };
        let mut effects = engine.restore_reveal(source, restore, transition);
        if !restore.unfolded_ancestors.is_empty()
            || !restore.unfolded_containers.is_empty()
            || restore.previous_focus_root.is_some()
            || compaction.preserve_measured_roots
        {
            effects.redraw |=
                sync_fold_compaction_with_options(source, engine, policy, scratch, compaction)?;
            effects.needs_tick = engine.needs_tick();
        }
        self.entries.pop_back();
        Ok(Some(effects))
    }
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
pub fn navigate_branch(
    source: &dyn GraphSource,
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
