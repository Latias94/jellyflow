use rustc_hash::{FxHashMap, FxHashSet};

use crate::geometry::include_canvas_rect;
use crate::{
    CanvasEffects, CanvasEvent, CanvasPoint, CanvasRect, ChangeOrigin, FocusOptions, GesturePhase,
    GraphSource, NodeId, PinchSample, RevealOptions, RevealOutcome, RevealPlan, RevealRestore,
    RevealTarget, RevealZoomPolicy, ViewDelta, ViewInsets, ViewPoint, ViewRect, ViewSize,
    ViewportAnchor, ViewportBookmark, ViewportConstraints, ViewportMetrics, ViewportTransform,
    ViewportTransition, WheelAction, WheelSample, WheelSource, fit_viewport_with_insets,
    pan_viewport, reveal_delta, zoom_viewport,
};

use super::CanvasEngine;

/// Which node geometry a content fit should include during motion.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum FitGeometry {
    /// Include current drag, resize and animation previews.
    #[default]
    Presented,
    /// Use the synchronized layout destinations, including pane projections.
    Resting,
}

use crate::{PlacementScratch, geometry::contains_rect};

/// Count clipped pixels, ignoring subpixel round-off from the camera round trip.
fn remaining_clip(screen: ViewRect, area: ViewRect) -> ViewSize {
    fn axis(start: f32, len: f32, origin: f32, size: f32) -> f32 {
        let overflow = (origin - start).max(0.) + (start + len - (origin + size)).max(0.);
        if overflow <= 4. * f32::EPSILON * size && overflow < len {
            0.
        } else {
            overflow.min(len)
        }
    }
    ViewSize::new(
        axis(
            screen.origin.x,
            screen.size.width,
            area.origin.x,
            area.size.width,
        ),
        axis(
            screen.origin.y,
            screen.size.height,
            area.origin.y,
            area.size.height,
        ),
    )
}

struct RevealCandidate {
    viewport: ViewportTransform,
    requested: ViewPoint,
    applied: ViewPoint,
    clip: ViewSize,
    oversized: bool,
    visible: bool,
}

impl RevealCandidate {
    fn compare(&self, other: &Self, current_zoom: f32) -> std::cmp::Ordering {
        let zoom_change = |c: &Self| (c.viewport.zoom - current_zoom).abs();
        let distance = |c: &Self| c.applied.x.hypot(c.applied.y);
        let total_clip = |c: &Self| c.clip.width + c.clip.height;
        (!self.visible)
            .cmp(&!other.visible)
            .then_with(|| {
                (self.clip != ViewSize::default()).cmp(&(other.clip != ViewSize::default()))
            })
            .then_with(|| total_clip(self).total_cmp(&total_clip(other)))
            .then_with(|| zoom_change(self).total_cmp(&zoom_change(other)))
            .then_with(|| distance(self).total_cmp(&distance(other)))
            .then_with(|| {
                self.requested
                    .x
                    .hypot(self.requested.y)
                    .total_cmp(&other.requested.x.hypot(other.requested.y))
            })
    }
}

impl CanvasEngine {
    pub(super) fn camera_settings(&self, size: ViewSize) -> crate::CameraSettings {
        let mut camera = self.profile().camera;
        camera.constraints = camera.constraints.for_viewport(size);
        camera
    }

    #[must_use]
    pub const fn viewport(&self) -> ViewportTransform {
        self.view.viewport
    }

    #[must_use]
    pub fn viewport_destination(&self) -> ViewportTransform {
        self.animator.target().unwrap_or(self.view.viewport)
    }

    /// Applies a view-pixel pan relative to the current camera destination.
    pub fn pan_by(
        &mut self,
        delta: ViewDelta,
        transition: Option<ViewportTransition>,
    ) -> CanvasEffects {
        let Some(target) = pan_viewport(
            self.viewport_destination(),
            delta,
            self.camera_settings(self.viewport_size).constraints,
        ) else {
            return CanvasEffects::default();
        };
        let effects = self.move_viewport(target, transition, ChangeOrigin::Programmatic);
        self.finish_effects(effects)
    }

    /// Computes a safe-area centered camera without changing view or animation state.
    #[must_use]
    pub fn viewport_centered_on(
        &self,
        viewport_size: ViewSize,
        world: CanvasPoint,
        zoom: f32,
    ) -> Option<ViewportTransform> {
        self.viewport_anchored_on(viewport_size, world, ViewportAnchor::CENTER, zoom)
    }

    /// Compute the constrained camera that maps a world point to a safe-area anchor.
    #[must_use]
    pub fn viewport_anchored_on(
        &self,
        viewport_size: ViewSize,
        world: CanvasPoint,
        anchor: ViewportAnchor,
        zoom: f32,
    ) -> Option<ViewportTransform> {
        let screen = anchor.resolve_in(self.safe_viewport_rect(viewport_size))?;
        self.viewport_at_screen(viewport_size, world, screen, zoom)
    }

    fn viewport_at_screen(
        &self,
        viewport_size: ViewSize,
        world: CanvasPoint,
        center: ViewPoint,
        zoom: f32,
    ) -> Option<ViewportTransform> {
        if !world.is_finite() || !zoom.is_finite() || zoom <= 0.0 {
            return None;
        }
        let camera = self.camera_settings(viewport_size);
        let zoom = camera.zoom_range.clamp(zoom);
        let pan = CanvasPoint::new(center.x / zoom - world.x, center.y / zoom - world.y);
        camera.constrain(ViewportTransform::new(pan, zoom)?)
    }

    /// Reports full containment within the effective safe area of the current camera.
    #[must_use]
    pub fn is_rect_in_safe_viewport(&self, rect: CanvasRect, viewport_size: ViewSize) -> bool {
        let metrics = self.viewport_metrics(viewport_size);
        metrics
            .effective_safe_view_rect()
            .zip(metrics.canvas_rect_to_view(rect))
            .is_some_and(|(safe, rect)| contains_rect(safe, rect))
    }

    /// Plan against the destination of any current flight, without changing the view.
    #[must_use]
    pub fn plan_reveal<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        target: RevealTarget,
        viewport_size: ViewSize,
        options: RevealOptions,
    ) -> Option<RevealPlan> {
        if !matches!(target, RevealTarget::CanvasRect(_)) && !self.reveal_geometry_current(source) {
            return None;
        }
        let camera = self.camera_settings(viewport_size);
        let safe = options
            .insets
            .unwrap_or(camera.safe_insets)
            .expanded(options.margin_px)
            .inset_rect(viewport_size)?;
        let current = self.viewport_destination();
        let mut restore = RevealRestore {
            source_instance_id: source.instance_id(),
            previous_selection: options.restore_selection.then(|| {
                if self.document == Some(source.document_key()) {
                    self.view.selection().clone()
                } else {
                    crate::Selection::default()
                }
            }),
            ..RevealRestore::new(source.source_id(), current)
        };
        let mut live_targets = Vec::new();
        let rect = self.reveal_rect(source, target, options, &mut restore, &mut live_targets)?;
        if !rect.is_positive_finite() {
            return None;
        }
        let panels = self
            .occluders
            .iter()
            .copied()
            .chain(self.resolve_minimap_panel(viewport_size, None))
            .filter(|_| options.respect_occluders);
        let mut areas = Vec::new();
        crate::maximal_free_rects_into(
            safe,
            &panels.collect::<Vec<_>>(),
            0.,
            &mut Vec::new(),
            &mut areas,
        );
        let range = camera.zoom_range;
        let anchor = safe.center()?;
        // Even a completely covered canvas has a useful fallback destination.
        let candidates = if areas.is_empty() {
            std::slice::from_ref(&safe)
        } else {
            &areas
        };
        let best = candidates
            .iter()
            .filter_map(|&area| {
                let zoom = match options.zoom_policy {
                    RevealZoomPolicy::Preserve => current.zoom,
                    RevealZoomPolicy::MinZoom(min) => current.zoom.max(min),
                    RevealZoomPolicy::FitIfOversized => current
                        .zoom
                        .min(area.size.width / rect.size.width)
                        .min(area.size.height / rect.size.height),
                };
                let zoomed = zoom_viewport(
                    current,
                    anchor,
                    range.clamp(zoom),
                    range.min(),
                    range.max(),
                    ViewportConstraints::unconstrained(),
                )?;
                let projected = crate::scene::project_rect(zoomed, rect)?;
                let requested = if let Some(anchor) = options.viewport_anchor {
                    let to = anchor.resolve_in(area)?;
                    let from = projected.center()?;
                    ViewPoint::new(to.x - from.x, to.y - from.y)
                } else {
                    reveal_delta(projected, area)?
                };
                let viewport = pan_viewport(
                    zoomed,
                    ViewDelta::new(requested.x, requested.y),
                    camera.constraints,
                )?;
                let applied = ViewPoint::new(
                    (viewport.pan.x - zoomed.pan.x) * viewport.zoom,
                    (viewport.pan.y - zoomed.pan.y) * viewport.zoom,
                );
                let screen = crate::scene::project_rect(viewport, rect)?;
                let clip = if areas.is_empty() {
                    screen.size
                } else {
                    remaining_clip(screen, area)
                };
                Some(RevealCandidate {
                    viewport,
                    requested,
                    applied,
                    clip,
                    oversized: screen.size.width > area.size.width
                        || screen.size.height > area.size.height,
                    visible: areas.iter().any(|free| free.intersects(screen)),
                })
            })
            .min_by(|a, b| a.compare(b, current.zoom))?;
        let moved = best.viewport != current;
        let exit_focus_root = restore.previous_focus_root.is_some();
        let outcome = if best.clip == ViewSize::default() {
            if moved
                || exit_focus_root
                || !restore.unfolded_ancestors.is_empty()
                || !restore.unfolded_containers.is_empty()
            {
                RevealOutcome::Revealed
            } else {
                RevealOutcome::Unchanged
            }
        } else if best.visible {
            RevealOutcome::Partial
        } else {
            RevealOutcome::Blocked
        };
        Some(RevealPlan {
            source_id: source.source_id(),
            source_instance_id: source.instance_id(),
            revisions: source.revisions(),
            scene_rev: self.view.reveal_revision(),
            occluder_rev: self.occluder_rev,
            engine_size: self.viewport_size,
            planned_size: viewport_size,
            minimap: self.resolve_minimap_panel(viewport_size, None),
            constraints: camera.constraints,
            zoom_range: range,
            safe_insets: options.insets.is_none().then_some(camera.safe_insets),
            layout_generation: self.layout_generation,
            // A reduced-motion snapshot can plan at rest for an animating canvas.
            // Both share a generation until the next layout sample.
            live_targets,
            start_viewport: current,
            target_viewport: best.viewport,
            requested_delta_view: best.requested,
            applied_delta_view: best.applied,
            remaining_clip_px: best.clip,
            outcome,
            moved,
            oversized: best.oversized,
            unfolded_ancestors: restore.unfolded_ancestors.clone(),
            unfolded_containers: restore.unfolded_containers.clone(),
            exit_focus_root,
            restore,
        })
    }

    fn reveal_rect<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        target: RevealTarget,
        options: RevealOptions,
        restore: &mut RevealRestore,
        live_targets: &mut Vec<(NodeId, CanvasRect)>,
    ) -> Option<CanvasRect> {
        let id = match target {
            RevealTarget::BranchSubtree { root, .. } => root,
            RevealTarget::CanvasRect(rect) => return Some(rect),
            RevealTarget::Node(id) | RevealTarget::NodeSubRect { node: id, .. } => id,
        };
        let node = source.node(id).filter(|node| !node.hidden)?;
        let same_document = self.document == Some(source.document_key());
        if same_document && self.view.is_view_hidden(id) {
            return None;
        }
        let focus = self.view.focus_root().filter(|_| same_document);
        let mut visited = FxHashSet::default();
        let mut container_targets = vec![id];
        let mut current = node;
        loop {
            if !visited.insert(current.id) {
                return None;
            }
            if current.id != id && !current.hidden {
                let prior = self
                    .view
                    .fold_override(current.id)
                    .filter(|_| same_document);
                if prior.unwrap_or(current.collapsed) {
                    if !options.allow_unfold {
                        return None;
                    }
                    restore.unfolded_ancestors.push(current.id);
                    restore.previous_fold_overrides.push((current.id, prior));
                }
            }
            if focus == Some(current.id) {
                break;
            }
            if let Some(summary) = current.branch_summary
                && (!same_document || !self.view.is_node_effectively_visible(current.id))
            {
                let targets: Vec<_> = summary
                    .targets
                    .iter()
                    .copied()
                    .filter(|&target| {
                        source.node(target).is_some_and(|node| !node.hidden)
                            && (!same_document || !self.view.is_view_hidden(target))
                    })
                    .collect();
                if targets.is_empty() {
                    return None;
                }
                container_targets.extend(targets);
            }
            let Some(parent) = current.hierarchy_parent() else {
                if focus.is_some() {
                    if !options.allow_exit_focus_root {
                        return None;
                    }
                    restore.previous_focus_root = Some(focus);
                }
                break;
            };
            current = source.node(parent)?;
        }
        restore.unfolded_ancestors.reverse();
        restore.previous_fold_overrides.reverse();
        let remaining_focus = focus.filter(|_| restore.previous_focus_root.is_none());
        for target in container_targets {
            let mut seen = FxHashSet::default();
            let mut owner = source.node(target).and_then(|node| node.container);
            seen.insert(target);
            while let Some(container) = owner {
                if !seen.insert(container) {
                    break;
                }
                let node = source.node(container)?;
                let in_scope = remaining_focus.is_none_or(|root| {
                    container == root || self.view.ancestors(container).contains(&root)
                });
                let prior = self
                    .view
                    .container_fold_override(container)
                    .filter(|_| same_document);
                if in_scope
                    && prior.unwrap_or(node.container_collapsed)
                    && !restore.unfolded_containers.contains(&container)
                {
                    if !options.allow_unfold {
                        return None;
                    }
                    restore.unfolded_containers.push(container);
                    restore
                        .previous_container_fold_overrides
                        .push((container, prior));
                }
                owner = node.container;
            }
        }
        if same_document
            && (!self.view.is_node_effectively_visible(id)
                || !restore.unfolded_ancestors.is_empty()
                || !restore.unfolded_containers.is_empty()
                || restore.previous_focus_root.is_some())
            && !self.view.is_node_visible_under_overrides(
                source,
                id,
                &restore.unfolded_ancestors,
                &restore.unfolded_containers,
                restore.previous_focus_root.is_some(),
            )
        {
            return None;
        }
        if restore.previous_focus_root.is_some() && !self.view.is_projected_view() {
            restore.layout_focus = focus;
            restore.previous_layout = Some(self.view.explicit_layouts().clone());
            restore.previous_compaction = self.view.fold_compaction_overrides().clone();
        }
        let projected = restore.previous_focus_root.is_some()
            || !restore.unfolded_ancestors.is_empty()
            || !restore.unfolded_containers.is_empty();
        let mut geometry = |node| {
            if !same_document {
                return Some(self.view.authored_node_rect(&source.node(node)?));
            }
            let rect = self.view.node_rect(source, node)?;
            if restore.previous_focus_root.is_some() && !self.view.is_projected_view() {
                let facts = source.node(node)?;
                let expanded = crate::node_bounds_checked(
                    facts.pos,
                    self.view.expanded_node_rect(node)?.size,
                    facts.origin,
                )?;
                return Some(CanvasRect::new(expanded.origin, rect.size));
            }
            if options.geometry_source == crate::RevealGeometrySource::Presented
                && self.view.is_node_effectively_visible(node)
            {
                let live = self.live_node_rect(node)?;
                live_targets.push((node, live));
                return Some(live);
            }
            Some(rect)
        };
        let mut rect = geometry(id)?;
        if let RevealTarget::BranchSubtree { max_depth, .. } = target {
            // A cold plan must never consult another document's hierarchy or fold overrides.
            let cold;
            let view = if same_document {
                &self.view
            } else {
                cold = {
                    let mut view = crate::CanvasView::new();
                    view.sync_graph(source);
                    view
                };
                &cold
            };
            let mut stack = vec![(id, 0)];
            let mut seen = FxHashSet::default();
            seen.insert(id);
            while let Some((parent, depth)) = stack.pop() {
                if max_depth.is_some_and(|max| depth >= max) {
                    continue;
                }
                for &child in view.branch_children(Some(parent)) {
                    if !seen.insert(child) {
                        continue;
                    }
                    stack.push((child, depth + 1));
                    let visible = if projected {
                        view.is_node_visible_under_overrides(
                            source,
                            child,
                            &restore.unfolded_ancestors,
                            &restore.unfolded_containers,
                            restore.previous_focus_root.is_some(),
                        )
                    } else {
                        view.is_node_effectively_visible(child)
                    };
                    if visible {
                        rect = rect.union(geometry(child)?)?;
                    }
                }
            }
        }
        if let RevealTarget::NodeSubRect { local_rect, .. } = target {
            if !local_rect.is_positive_finite() {
                return None;
            }
            return local_rect.translated(rect.origin);
        }
        Some(rect)
    }

    /// Apply only the temporary visibility changes and camera movement in this plan.
    pub fn apply_reveal<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        plan: &RevealPlan,
        transition: Option<ViewportTransition>,
    ) -> CanvasEffects {
        self.apply_reveal_checked(source, plan, transition).1
    }

    fn reveal_geometry_current<S: GraphSource + ?Sized>(&self, source: &S) -> bool {
        if self.document != Some(source.document_key()) {
            return true;
        }
        if source.revisions().is_some() {
            return self.spatial_stamp == Some(super::DocumentStamp::of(source).spatial_key());
        }
        // Unversioned sources require the same full spatial diff as sync, without mutating the view.
        self.view.spatial_state_matches(source)
    }

    /// The starting camera is the flight destination, so advancing a flight is safe.
    #[must_use]
    pub fn is_reveal_plan_fresh<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        plan: &RevealPlan,
    ) -> bool {
        source.document_key() == plan.document_key()
            && source.revisions() == plan.revisions
            && self.view.reveal_revision() == plan.scene_rev
            && self.occluder_rev == plan.occluder_rev
            && self.layout_generation == plan.layout_generation
            && self.viewport_size == plan.engine_size
            && self.resolve_minimap_panel(plan.planned_size, None) == plan.minimap
            && self.camera_settings(plan.planned_size).constraints == plan.constraints
            && self.profile().camera.zoom_range == plan.zoom_range
            && plan
                .safe_insets
                .is_none_or(|v| v == self.profile().camera.safe_insets)
            && plan
                .live_targets
                .iter()
                .all(|&(id, rect)| self.live_node_rect(id) == Some(rect))
            && (plan.revisions.is_some() || self.reveal_geometry_current(source))
            && self.viewport_destination() == plan.start_viewport
    }

    /// Reject stale plans before syncing, unfolding or changing the camera.
    pub fn apply_reveal_checked<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        plan: &RevealPlan,
        transition: Option<ViewportTransition>,
    ) -> (RevealOutcome, CanvasEffects) {
        let (result, effects) = self.apply_reveal_checked_inner(source, plan, transition);
        if result == RevealOutcome::Stale {
            return (result, effects);
        }
        (result, self.finish_effects(effects))
    }
    pub(super) fn apply_reveal_checked_inner<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        plan: &RevealPlan,
        transition: Option<ViewportTransition>,
    ) -> (RevealOutcome, CanvasEffects) {
        if plan.outcome == RevealOutcome::Stale || !self.is_reveal_plan_fresh(source, plan) {
            return (RevealOutcome::Stale, CanvasEffects::default());
        }
        self.sync(source);
        let mut fold_events = Vec::new();
        let changed = self.set_reveal_folds(
            source,
            plan.unfolded_ancestors.iter().map(|&id| (id, Some(false))),
            plan.unfolded_containers.iter().map(|&id| (id, Some(false))),
            &mut fold_events,
        );
        let focus_changed = plan.exit_focus_root && self.project_focus_root(source, None);
        let mut effects = if plan.moved {
            self.move_viewport(plan.target_viewport, transition, ChangeOrigin::Programmatic)
        } else {
            CanvasEffects::default()
        };
        effects.events.extend(fold_events);
        if focus_changed {
            effects.events.push(CanvasEvent::FocusRootChanged {
                root: self.view.focus_root(),
                origin: ChangeOrigin::Programmatic,
            });
        }
        effects.redraw |= changed || focus_changed || plan.moved;
        (plan.outcome, effects)
    }

    /// Temporarily reveal a target without recording camera history. Chained peeks share
    /// the original return point and the first selection saved by the caller's options.
    pub fn begin_peek_reveal<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        target: RevealTarget,
        options: RevealOptions,
        transition: Option<ViewportTransition>,
    ) -> Option<(RevealPlan, CanvasEffects)> {
        self.sync(source);
        if self.is_camera_preview_active() {
            return None;
        }
        let mut plan = self.plan_reveal(source, target, self.viewport_size, options)?;
        if !self.view.is_projected_view()
            && self.peek_restore.is_none()
            && plan.restore.previous_layout.is_none()
        {
            plan.restore.layout_focus = self.view.focus_root();
            plan.restore.previous_layout = Some(self.view.explicit_layouts().clone());
            plan.restore.previous_compaction = self.view.fold_compaction_overrides().clone();
        }
        let (outcome, effects) = self.apply_reveal_checked(source, &plan, transition);
        if outcome == RevealOutcome::Stale {
            return None;
        }
        if let Some(existing) = &mut self.peek_restore {
            existing.merge(&plan.restore);
        } else {
            self.peek_restore = Some(plan.restore.clone());
        }
        Some((plan, effects))
    }

    /// Return from the whole peek sequence, preserving both camera history stacks.
    pub fn end_peek_reveal<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        transition: Option<ViewportTransition>,
    ) -> Option<CanvasEffects> {
        self.end_peek_reveal_inner(source, transition)
            .map(|e| self.finish_effects(e))
    }
    pub(super) fn end_peek_reveal_inner<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        transition: Option<ViewportTransition>,
    ) -> Option<CanvasEffects> {
        if self.peek_restore.as_ref()?.document_key() != source.document_key() {
            return None;
        }
        let restore = self.peek_restore.take()?;
        Some(self.restore_reveal_inner(source, &restore, transition))
    }

    /// Stay at the peek destination and hand the return point to the host's reveal stack.
    pub fn commit_peek_reveal(&mut self) -> Option<RevealRestore> {
        self.peek_restore.take()
    }

    /// Whether a peek can still be restored or committed, even after its flight settles.
    #[must_use]
    pub const fn is_peek_reveal_active(&self) -> bool {
        self.peek_restore.is_some()
    }

    /// Plan and apply a reveal for a single node in one step.
    pub fn reveal_node<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        node: NodeId,
        options: RevealOptions,
        transition: Option<ViewportTransition>,
    ) -> Option<(RevealPlan, CanvasEffects)> {
        self.sync(source);
        let plan = self.plan_reveal(
            source,
            RevealTarget::Node(node),
            self.viewport_size,
            options,
        )?;
        let effects = self.apply_reveal(source, &plan, transition);
        Some((plan, effects))
    }

    /// Restore the camera and the precise fold and focus changes recorded by a reveal.
    pub fn restore_reveal<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        restore: &RevealRestore,
        transition: Option<ViewportTransition>,
    ) -> CanvasEffects {
        let effects = self.restore_reveal_inner(source, restore, transition);
        self.finish_effects(effects)
    }
    pub(super) fn restore_reveal_inner<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        restore: &RevealRestore,
        transition: Option<ViewportTransition>,
    ) -> CanvasEffects {
        if source.document_key() != restore.document_key() {
            return CanvasEffects::default();
        }
        // Hosts can accumulate subsequent reveals by appending ancestor IDs. Missing
        // entries inherit the document. For repeats the earliest override wins.
        let prior: FxHashMap<_, _> = restore
            .previous_fold_overrides
            .iter()
            .rev()
            .copied()
            .collect();
        let folds = restore
            .unfolded_ancestors
            .iter()
            .map(|&id| (id, prior.get(&id).copied().flatten()));
        let selection_before = restore
            .previous_selection
            .as_ref()
            .map(|_| self.view.selection().clone());
        self.sync(source);
        let prior: FxHashMap<_, _> = restore
            .previous_container_fold_overrides
            .iter()
            .rev()
            .copied()
            .collect();
        let mut fold_events = Vec::new();
        let mut changed = self.set_reveal_folds(
            source,
            folds,
            restore
                .unfolded_containers
                .iter()
                .map(|&id| (id, prior.get(&id).copied().flatten())),
            &mut fold_events,
        );
        let focus_changed = if let Some(Some(previous)) = restore.previous_focus_root
            && self.view.focus_root().is_none()
            && source.node(previous).is_some()
        {
            self.project_focus_root(source, Some(previous))
        } else {
            false
        };
        if !self.view.is_projected_view()
            && let Some(layout) = &restore.previous_layout
            && self.view.focus_root() == restore.layout_focus
        {
            if layout != self.view.explicit_layouts() {
                changed |= self.replace_all_resting_overrides(layout.clone(), false);
            }
            if &restore.previous_compaction != self.view.fold_compaction_overrides() {
                changed |= self
                    .replace_fold_compaction_overrides(restore.previous_compaction.clone(), false);
            }
        }
        let mut effects =
            self.move_viewport(restore.viewport, transition, ChangeOrigin::Programmatic);
        effects.events.extend(fold_events);
        if focus_changed {
            effects.events.push(CanvasEvent::FocusRootChanged {
                root: self.view.focus_root(),
                origin: ChangeOrigin::Programmatic,
            });
        }
        if let Some(selection) = restore.pruned_previous_selection(source) {
            *self.view.selection_mut() = selection;
            self.view.prune_structural_selection();
        }
        if selection_before
            .as_ref()
            .is_some_and(|before| before != self.view.selection())
        {
            changed = true;
            effects.events.push(CanvasEvent::SelectionChanged {
                selection: self.view.selection().clone(),
                origin: ChangeOrigin::Programmatic,
            });
        }
        effects.redraw |= changed || focus_changed;
        effects
    }

    fn set_reveal_folds<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        ancestors: impl IntoIterator<Item = (NodeId, Option<bool>)>,
        containers: impl IntoIterator<Item = (NodeId, Option<bool>)>,
        events: &mut Vec<CanvasEvent>,
    ) -> bool {
        let ancestors: Vec<_> = ancestors
            .into_iter()
            .map(|(id, value)| (id, value, self.view.is_collapsed(id)))
            .collect();
        let containers: Vec<_> = containers
            .into_iter()
            .map(|(id, value)| {
                (
                    id,
                    value,
                    self.view.is_container_collapsed(id),
                    self.live_node_rect(id),
                )
            })
            .collect();
        let changed = self.view.set_combined_fold_overrides(
            source,
            ancestors.iter().map(|&(id, value, _)| (id, value)),
            containers.iter().map(|&(id, value, ..)| (id, value)),
        );
        if changed {
            let mut seen_branches = FxHashSet::default();
            for (id, _, before) in ancestors {
                if seen_branches.insert(id) {
                    let after = self.view.is_collapsed(id);
                    if before != after {
                        events.push(CanvasEvent::NodeFoldToggled {
                            node: id,
                            collapsed: after,
                            view_local: true,
                        });
                    }
                }
            }
            let mut seen_containers = FxHashSet::default();
            for (id, _, before, display) in containers {
                if seen_containers.insert(id) {
                    let after = self.view.is_container_collapsed(id);
                    if before != after {
                        events.push(CanvasEvent::ContainerFoldChanged {
                            node: id,
                            collapsed: after,
                        });
                        if let (Some(from), Some(to)) = (display, self.view.node_rect(source, id)) {
                            self.layout_animator.animate_fold_size(
                                id,
                                from.size,
                                to.size,
                                self.effective_motion().container_fold,
                            );
                        }
                    }
                }
            }
            self.finish_projection(source, Default::default());
            self.prune_transients(source);
            self.drop_probe_dirty = true;
        }
        changed
    }

    /// Cancel camera motion and offset a world-space layout shift at the rendered zoom.
    pub fn compensate_world_shift(&mut self, world_delta: CanvasPoint) -> CanvasEffects {
        if !world_delta.is_finite() || world_delta == CanvasPoint::default() {
            return CanvasEffects::default();
        }
        let mut viewport = self.viewport();
        viewport.pan = viewport.pan - world_delta;
        self.set_viewport(viewport)
    }

    /// Start a scrub from the currently displayed camera, interrupting any flight.
    pub fn begin_camera_preview(&mut self) -> bool {
        if self.is_camera_preview_active() || self.is_peek_reveal_active() {
            return false;
        }
        let redraw = self.snap_overscroll_to_constraints() | self.animator.cancel();
        self.camera_preview_start = Some(self.viewport());
        self.reconcile_without_effects(CanvasEffects {
            redraw,
            ..Default::default()
        });
        true
    }

    #[must_use]
    pub const fn is_camera_preview_active(&self) -> bool {
        self.camera_preview_start.is_some()
    }

    /// Update an active scrub without touching either history stack.
    pub fn preview_viewport(&mut self, target: ViewportTransform) -> CanvasEffects {
        if !self.is_camera_preview_active() {
            return CanvasEffects::default();
        }
        self.set_viewport(target)
    }

    /// Record a single navigation. An explicit transition replays the scrub from its start.
    pub fn commit_camera_preview(
        &mut self,
        transition: Option<ViewportTransition>,
    ) -> CanvasEffects {
        let Some(start) = self.camera_preview_start.take() else {
            return CanvasEffects::default();
        };
        let end = self.viewport();
        if !start.nearly_equals(end) {
            if transition.is_some() && !self.is_motion_disabled() {
                let origin = ChangeOrigin::Programmatic;
                let rewind = self.move_viewport(start, None, origin);
                let mut effects = self.navigate(end, transition, origin);
                if self.animator.is_active() {
                    effects.events.extend(rewind.events);
                }
                return self.finish_effects(effects);
            }
            self.viewport_history.push(start);
        }
        self.finish_effects(CanvasEffects::default())
    }

    pub fn cancel_camera_preview(
        &mut self,
        transition: Option<ViewportTransition>,
    ) -> CanvasEffects {
        let effects = self.cancel_camera_preview_inner(transition);
        self.finish_effects(effects)
    }
    pub(super) fn cancel_camera_preview_inner(
        &mut self,
        transition: Option<ViewportTransition>,
    ) -> CanvasEffects {
        let Some(start) = self.camera_preview_start.take() else {
            return CanvasEffects::default();
        };
        self.move_viewport(start, transition, ChangeOrigin::Programmatic)
    }

    pub fn set_viewport(&mut self, target: ViewportTransform) -> CanvasEffects {
        let mut out = CanvasEffects::default();
        self.set_viewport_into(target, &mut out);
        out
    }

    /// Set the camera immediately, retaining the host's event storage.
    pub fn set_viewport_into(&mut self, target: ViewportTransform, out: &mut CanvasEffects) {
        out.clear();
        self.move_anchored_into(target, None, None, ChangeOrigin::Programmatic, out);
        *out = self.finish_effects(std::mem::take(out));
    }

    pub fn animate_viewport_to(
        &mut self,
        target: ViewportTransform,
        transition: ViewportTransition,
    ) -> CanvasEffects {
        let effects = self.move_viewport(target, Some(transition), ChangeOrigin::Programmatic);
        self.finish_effects(effects)
    }

    pub(super) fn move_viewport(
        &mut self,
        target: ViewportTransform,
        transition: Option<ViewportTransition>,
        origin: ChangeOrigin,
    ) -> CanvasEffects {
        self.move_anchored(target, None, transition, origin)
    }

    pub(super) fn move_anchored(
        &mut self,
        target: ViewportTransform,
        anchor: Option<ViewPoint>,
        transition: Option<ViewportTransition>,
        origin: ChangeOrigin,
    ) -> CanvasEffects {
        let mut out = CanvasEffects::default();
        self.move_anchored_into(target, anchor, transition, origin, &mut out);
        out
    }
    fn move_anchored_into(
        &mut self,
        target: ViewportTransform,
        anchor: Option<ViewPoint>,
        transition: Option<ViewportTransition>,
        origin: ChangeOrigin,
        effects: &mut CanvasEffects,
    ) {
        self.overscroll_return = false;
        if origin == ChangeOrigin::Programmatic {
            self.zoom_detent_accum = 0.;
        }
        let camera = self.camera_settings(self.viewport_size);
        let Some(target) = camera.constrain(target) else {
            return;
        };
        let before = self.view.viewport;
        let target = match transition.filter(|_| !self.is_motion_disabled()) {
            Some(transition) => {
                self.motion_origin = origin;
                let from = camera.constrain(before).unwrap_or(target);
                self.animator
                    .start_with_zoom_range(
                        from,
                        target,
                        anchor,
                        transition,
                        camera.constraints,
                        camera.zoom_range,
                    )
                    .unwrap_or(target)
            }
            None => {
                self.animator.cancel();
                target
            }
        };
        self.update_viewport_into(target, origin, effects);
        effects.redraw |= self.animator.is_active();
    }

    pub(super) fn move_viewport_events(
        &mut self,
        target: ViewportTransform,
        origin: ChangeOrigin,
        events: &mut Vec<CanvasEvent>,
    ) -> bool {
        let Some(target) = self.camera_settings(self.viewport_size).constrain(target) else {
            return false;
        };
        self.animator.cancel();
        self.update_viewport_events(target, origin, events)
    }

    pub(super) fn update_viewport(
        &mut self,
        target: ViewportTransform,
        origin: ChangeOrigin,
    ) -> CanvasEffects {
        let mut out = CanvasEffects::default();
        self.update_viewport_into(target, origin, &mut out);
        out
    }
    pub(super) fn update_viewport_events(
        &mut self,
        target: ViewportTransform,
        origin: ChangeOrigin,
        events: &mut Vec<CanvasEvent>,
    ) -> bool {
        let Some(target) = self.camera_settings(self.viewport_size).constrain(target) else {
            return false;
        };
        self.publish_viewport(target, origin, events)
    }

    fn apply_displayed_viewport(&mut self, target: ViewportTransform) {
        self.text_surface = None;
        self.view.viewport = target;
        self.pending_hover_refresh |=
            self.last_sample.is_some() && self.controller.is_idle() && self.pointer.is_none();
        self.pending_gesture_camera_sync =
            self.controller.follows_camera() || self.dragging_branch();
        self.view.advance_camera();
        self.drop_probe_dirty = true;
        self.invalidate_frame();
    }

    pub(super) fn publish_viewport(
        &mut self,
        target: ViewportTransform,
        origin: ChangeOrigin,
        events: &mut Vec<CanvasEvent>,
    ) -> bool {
        if target == self.view.viewport {
            return false;
        }
        self.apply_displayed_viewport(target);
        events.push(CanvasEvent::ViewportChanged {
            viewport: target,
            origin,
        });
        true
    }
    pub(super) fn update_viewport_into(
        &mut self,
        target: ViewportTransform,
        origin: ChangeOrigin,
        out: &mut CanvasEffects,
    ) {
        out.redraw |= self.update_viewport_events(target, origin, &mut out.events);
    }

    #[must_use]
    pub fn can_navigate_back(&self) -> bool {
        self.viewport_history.can_go_back()
    }

    #[must_use]
    pub fn can_navigate_forward(&self) -> bool {
        self.viewport_history.can_go_forward()
    }

    pub fn navigate_to(
        &mut self,
        target: ViewportTransform,
        transition: Option<ViewportTransition>,
    ) -> CanvasEffects {
        let effects = self.navigate(target, transition, ChangeOrigin::Programmatic);
        self.finish_effects(effects)
    }

    pub(super) fn navigate(
        &mut self,
        target: ViewportTransform,
        transition: Option<ViewportTransition>,
        origin: ChangeOrigin,
    ) -> CanvasEffects {
        self.navigate_anchored(target, None, transition, origin)
    }

    pub(super) fn navigate_anchored(
        &mut self,
        target: ViewportTransform,
        anchor: Option<ViewPoint>,
        transition: Option<ViewportTransition>,
        origin: ChangeOrigin,
    ) -> CanvasEffects {
        let previous = self.viewport_destination();
        let effects = self.move_anchored(target, anchor, transition, origin);
        if !previous.nearly_equals(self.viewport_destination()) {
            self.viewport_history.push(previous);
        }
        effects
    }

    pub fn navigate_back(&mut self, transition: Option<ViewportTransition>) -> CanvasEffects {
        let effects = self.navigate_history(true, transition, ChangeOrigin::Programmatic);
        self.finish_effects(effects)
    }

    pub fn navigate_forward(&mut self, transition: Option<ViewportTransition>) -> CanvasEffects {
        let effects = self.navigate_history(false, transition, ChangeOrigin::Programmatic);
        self.finish_effects(effects)
    }

    pub(super) fn navigate_history(
        &mut self,
        back: bool,
        transition: Option<ViewportTransition>,
        origin: ChangeOrigin,
    ) -> CanvasEffects {
        let current = self.viewport_destination();
        let target = if back {
            self.viewport_history.go_back(current)
        } else {
            self.viewport_history.go_forward(current)
        };
        target.map_or_else(CanvasEffects::default, |target| {
            self.move_viewport(target, transition, origin)
        })
    }

    #[must_use]
    pub fn capture_bookmark(&self, name: impl Into<String>) -> ViewportBookmark {
        ViewportBookmark::new(name, self.view.viewport).with_focus_root(self.view.focus_root())
    }

    pub fn save_bookmark(&mut self, name: impl Into<String>) {
        self.view.save_bookmark(name);
    }

    pub fn remove_bookmark(&mut self, name: &str) -> bool {
        self.view.remove_bookmark(name)
    }

    #[must_use]
    pub fn bookmark(&self, name: &str) -> Option<&ViewportBookmark> {
        self.view.bookmark(name)
    }

    #[must_use]
    pub fn bookmarks(&self) -> &[ViewportBookmark] {
        self.view.bookmarks()
    }

    pub fn goto_bookmark<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        name: &str,
        transition: Option<ViewportTransition>,
    ) -> Option<CanvasEffects> {
        self.sync(source);
        let bookmark = self.bookmark(name)?.clone();
        Some(self.restore_bookmark(source, &bookmark, transition))
    }

    pub fn restore_bookmark<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        bookmark: &ViewportBookmark,
        transition: Option<ViewportTransition>,
    ) -> CanvasEffects {
        if self
            .camera_settings(self.viewport_size)
            .constrain(bookmark.viewport)
            .is_none()
            || bookmark
                .focus_root
                .is_some_and(|id| source.node(id).is_none())
        {
            return CanvasEffects::default();
        }
        let changed = self.project_focus_root(source, bookmark.focus_root);
        let mut effects = self.navigate(bookmark.viewport, transition, ChangeOrigin::Programmatic);
        if changed {
            effects.redraw = true;
            effects.events.push(CanvasEvent::FocusRootChanged {
                root: self.view.focus_root(),
                origin: ChangeOrigin::Programmatic,
            });
        }
        self.finish_effects(effects)
    }

    /// Returns the current transform and safe-area geometry for the supplied viewport size.
    #[must_use]
    pub fn viewport_metrics(&self, viewport_size: ViewSize) -> ViewportMetrics {
        ViewportMetrics::new(
            self.viewport(),
            viewport_size,
            self.profile().camera.safe_insets,
        )
    }

    /// Returns the visible safe area, falling back to the full viewport if exhausted.
    #[must_use]
    pub fn safe_viewport_rect(&self, viewport_size: ViewSize) -> ViewRect {
        self.viewport_metrics(viewport_size)
            .effective_safe_view_rect()
            .unwrap_or(ViewRect::new(ViewPoint::default(), viewport_size))
    }

    /// Clamp inside the safe area, clearing HUD panels and the minimap where possible.
    /// Return the input position unchanged for an invalid viewport or safe area.
    #[must_use]
    pub fn clamp_overlay_pos(
        &self,
        viewport_size: ViewSize,
        pos: ViewPoint,
        size: ViewSize,
        margin_px: f32,
    ) -> ViewPoint {
        self.clamp_overlay_pos_with_scratch(
            viewport_size,
            pos,
            size,
            margin_px,
            &mut PlacementScratch::default(),
        )
    }

    /// Reuse pane-local buffers for repeated placement.
    #[allow(clippy::too_many_arguments)]
    pub fn clamp_overlay_pos_with_scratch(
        &self,
        viewport_size: ViewSize,
        pos: ViewPoint,
        size: ViewSize,
        margin_px: f32,
        scratch: &mut PlacementScratch,
    ) -> ViewPoint {
        self.place_overlay(viewport_size, size, margin_px, scratch, |safe| {
            safe.clamp_child(ViewRect::new(pos, size), 0.)
        })
        .map_or_else(
            || {
                self.safe_viewport_rect(viewport_size)
                    .clamp_child(ViewRect::new(pos, size), margin_px)
                    .origin
            },
            |rect| rect.origin,
        )
    }

    /// Places a popover beside a visible node's live screen rectangle inside the unobstructed
    /// safe area, avoiding HUD panels and the minimap. Returns `None` if the document mismatches
    /// or the node is not effectively visible.
    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub fn place_popover_for_node<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        node: NodeId,
        viewport_size: ViewSize,
        size: ViewSize,
        placement: crate::PopoverPlacement,
        gap_px: f32,
        margin_px: f32,
    ) -> Option<ViewRect> {
        self.place_popover_for_node_with_scratch(
            source,
            node,
            viewport_size,
            size,
            placement,
            gap_px,
            margin_px,
            &mut PlacementScratch::default(),
        )
    }

    /// Reuse pane-local buffers for repeated placement.
    #[allow(clippy::too_many_arguments)]
    pub fn place_popover_for_node_with_scratch<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        node: NodeId,
        viewport_size: ViewSize,
        size: ViewSize,
        placement: crate::PopoverPlacement,
        gap_px: f32,
        margin_px: f32,
        scratch: &mut PlacementScratch,
    ) -> Option<ViewRect> {
        if self.document != Some(source.document_key())
            || !self.view.is_node_effectively_visible(node)
        {
            return None;
        }
        self.populate_presentation_into(source, &mut scratch.presentation);
        let anchor = self
            .view
            .effective_node_rect(node, &scratch.presentation)?
            .to_view_rect(self.viewport())?;
        self.place_popover(
            viewport_size,
            anchor,
            size,
            placement,
            gap_px,
            margin_px,
            scratch,
        )
    }

    /// Places a popover around a canvas-local logical pixel point inside the unobstructed safe
    /// area, flipping sides if needed and avoiding HUD panels and the minimap.
    #[must_use]
    pub fn place_popover_at_point(
        &self,
        viewport_size: ViewSize,
        point: ViewPoint,
        size: ViewSize,
        placement: crate::PopoverPlacement,
        gap_px: f32,
        margin_px: f32,
    ) -> Option<ViewRect> {
        self.place_popover_at_point_with_scratch(
            viewport_size,
            point,
            size,
            placement,
            gap_px,
            margin_px,
            &mut PlacementScratch::default(),
        )
    }

    /// Reuse pane-local buffers for repeated placement.
    #[allow(clippy::too_many_arguments)]
    pub fn place_popover_at_point_with_scratch(
        &self,
        viewport_size: ViewSize,
        point: ViewPoint,
        size: ViewSize,
        placement: crate::PopoverPlacement,
        gap_px: f32,
        margin_px: f32,
        scratch: &mut PlacementScratch,
    ) -> Option<ViewRect> {
        self.place_popover(
            viewport_size,
            ViewRect::new(point, ViewSize::default()),
            size,
            placement,
            gap_px,
            margin_px,
            scratch,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn place_popover(
        &self,
        viewport_size: ViewSize,
        anchor: ViewRect,
        size: ViewSize,
        placement: crate::PopoverPlacement,
        gap_px: f32,
        margin_px: f32,
        scratch: &mut PlacementScratch,
    ) -> Option<ViewRect> {
        self.place_overlay(viewport_size, size, margin_px, scratch, |area| {
            crate::place_popover_in_safe_area(anchor, size, area, placement, gap_px, 0.)
        })
    }

    fn place_overlay(
        &self,
        viewport_size: ViewSize,
        size: ViewSize,
        margin: f32,
        scratch: &mut PlacementScratch,
        place: impl Fn(ViewRect) -> ViewRect,
    ) -> Option<ViewRect> {
        let safe = self
            .profile()
            .camera
            .safe_insets
            .inset_rect(viewport_size)?;
        if !size.is_positive_finite() || !margin.is_finite() {
            return None;
        }
        let margin = margin.max(0.);
        // Inset the viewport once and expand the panels by the same amount.
        // The preferred fast path and the free-area search then agree.
        let safe = safe.shrink(margin)?;
        scratch.panels.clear();
        scratch.panels.extend_from_slice(&self.occluders);
        scratch
            .panels
            .extend(self.resolve_minimap_panel(viewport_size, None));
        crate::geometry::best_free_placement(
            safe,
            size,
            &scratch.panels,
            margin,
            &mut scratch.next,
            &mut scratch.areas,
            |area| Some(place(area)),
        )
    }

    pub(super) fn padded_insets(&self, padding_px: f32) -> Option<ViewInsets> {
        (padding_px.is_finite() && padding_px >= 0.0)
            .then(|| self.profile().camera.safe_insets.expanded(padding_px))
    }

    pub fn fit_bounds(
        &mut self,
        bounds: CanvasRect,
        viewport_size: ViewSize,
        padding_px: f32,
        transition: Option<ViewportTransition>,
    ) -> bool {
        self.padded_insets(padding_px).is_some_and(|insets| {
            self.fit_bounds_with_insets(bounds, viewport_size, insets, transition)
        })
    }

    /// Fit around an optional panel in viewport coordinates, using the active camera profile.
    pub fn fit_bounds_avoiding_panel(
        &mut self,
        bounds: CanvasRect,
        viewport_size: ViewSize,
        panel: Option<ViewRect>,
        padding_px: f32,
        transition: Option<ViewportTransition>,
    ) -> bool {
        self.set_viewport_size(viewport_size);
        let camera = self.camera_settings(viewport_size);
        let panels: Vec<_> = self
            .occluders
            .iter()
            .copied()
            .chain(panel)
            .chain(self.resolve_minimap_panel(viewport_size, None))
            .collect();
        let Some(target) = crate::fit_viewport_avoiding_panels(
            bounds,
            viewport_size,
            camera.safe_insets,
            &panels,
            padding_px,
            camera.zoom_range.min(),
            camera.zoom_range.max(),
            camera.constraints,
        ) else {
            return false;
        };
        let anchor = bounds
            .center()
            .and_then(|p| target.screen_point_for_canvas(p));
        let effects =
            self.navigate_anchored(target, anchor, transition, ChangeOrigin::Programmatic);
        self.reconcile_without_effects(effects);
        true
    }

    /// Fits visible content into the safe area beside an optional viewport panel.
    pub fn fit_content_avoiding_panel<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        viewport_size: ViewSize,
        panel: Option<ViewRect>,
        padding_px: f32,
        transition: Option<ViewportTransition>,
    ) -> bool {
        self.fit_content_avoiding_panel_with_geometry(
            source,
            viewport_size,
            panel,
            padding_px,
            transition,
            FitGeometry::Presented,
        )
    }

    /// Fit either current presentation or resting layout beside an optional panel.
    pub fn fit_content_avoiding_panel_with_geometry<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        viewport_size: ViewSize,
        panel: Option<ViewRect>,
        padding_px: f32,
        transition: Option<ViewportTransition>,
        geometry: FitGeometry,
    ) -> bool {
        self.sync(source);
        self.content_bounds_for(source, geometry)
            .is_some_and(|bounds| {
                self.fit_bounds_avoiding_panel(bounds, viewport_size, panel, padding_px, transition)
            })
    }

    /// Explicit insets include any desired padding and override the profile for this move.
    pub fn fit_bounds_with_insets(
        &mut self,
        bounds: CanvasRect,
        viewport_size: ViewSize,
        insets: ViewInsets,
        transition: Option<ViewportTransition>,
    ) -> bool {
        self.set_viewport_size(viewport_size);
        let Some((target, anchor)) = self.fit_target(bounds, viewport_size, insets) else {
            return false;
        };
        let effects =
            self.navigate_anchored(target, Some(anchor), transition, ChangeOrigin::Programmatic);
        self.reconcile_without_effects(effects);
        true
    }

    pub fn fit_view<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        viewport_size: ViewSize,
        padding_px: f32,
        transition: Option<ViewportTransition>,
    ) -> bool {
        self.padded_insets(padding_px).is_some_and(|insets| {
            self.fit_view_with_insets(source, viewport_size, insets, transition)
        })
    }

    pub fn fit_view_with_insets<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        viewport_size: ViewSize,
        insets: ViewInsets,
        transition: Option<ViewportTransition>,
    ) -> bool {
        self.sync(source);
        self.set_viewport_size(viewport_size);
        self.content_bounds(source).is_some_and(|bounds| {
            self.fit_bounds_with_insets(bounds, viewport_size, insets, transition)
        })
    }

    pub fn fit_nodes<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        nodes: &[NodeId],
        viewport_size: ViewSize,
        padding_px: f32,
        transition: Option<ViewportTransition>,
    ) -> bool {
        self.padded_insets(padding_px).is_some_and(|insets| {
            self.fit_nodes_with_insets(source, nodes, viewport_size, insets, transition)
        })
    }

    pub fn fit_nodes_with_insets<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        nodes: &[NodeId],
        viewport_size: ViewSize,
        insets: ViewInsets,
        transition: Option<ViewportTransition>,
    ) -> bool {
        self.sync(source);
        self.set_viewport_size(viewport_size);
        let bounds = self.live_bounds(source, nodes);
        bounds.is_some_and(|bounds| {
            self.fit_bounds_with_insets(bounds, viewport_size, insets, transition)
        })
    }

    /// Frames the currently selected nodes, or falls back to the full view when no nodes are
    /// selected.
    pub fn fit_selection<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        viewport_size: ViewSize,
        padding_px: f32,
        transition: Option<ViewportTransition>,
    ) -> bool {
        self.padded_insets(padding_px).is_some_and(|insets| {
            self.fit_selection_with_insets(source, viewport_size, insets, transition)
        })
    }

    /// Frames the currently selected nodes using explicit insets, or falls back to the full view
    /// when no nodes are selected.
    pub fn fit_selection_with_insets<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        viewport_size: ViewSize,
        insets: ViewInsets,
        transition: Option<ViewportTransition>,
    ) -> bool {
        self.sync(source);
        if self.view.selection().nodes.is_empty() {
            self.fit_view_with_insets(source, viewport_size, insets, transition)
        } else {
            let selected: Vec<_> = self.view.selection().nodes.iter().copied().collect();
            self.fit_nodes_with_insets(source, &selected, viewport_size, insets, transition)
        }
    }

    /// Expand collapsed hierarchy parents, nearest first. The cached ancestor
    /// walk follows summary parents and visits each node at most once.
    pub fn unfold_ancestors<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        target: NodeId,
    ) -> Vec<NodeId> {
        self.sync(source);
        self.expand_collapsed(source, self.view.ancestors(target))
    }

    fn expand_collapsed<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        mut ancestors: Vec<NodeId>,
    ) -> Vec<NodeId> {
        ancestors.retain(|&id| self.view.is_collapsed(id));
        if !ancestors.is_empty() {
            let mut events = Vec::new();
            self.set_reveal_folds(
                source,
                ancestors.iter().map(|&id| (id, Some(false))),
                [],
                &mut events,
            );
            self.pending_events.extend(events);
            self.invalidate_frame();
        }
        ancestors
    }

    /// Reveal and center a node in the most recently supplied viewport.
    pub fn focus_node<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        node: NodeId,
        min_zoom: f32,
        transition: Option<ViewportTransition>,
    ) -> CanvasEffects {
        self.focus_node_with(
            source,
            node,
            FocusOptions::default()
                .with_min_zoom((min_zoom.is_finite() && min_zoom > 0.0).then_some(min_zoom))
                .with_transition(transition),
        )
    }

    /// Resolve visibility before changing any folds, so a denied reveal is atomic.
    fn prepare_framing<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        target: RevealTarget,
        options: RevealOptions,
    ) -> Option<(CanvasRect, CanvasEffects)> {
        self.sync(source);
        let mut restore = RevealRestore::new(source.source_id(), self.viewport());
        let rect = self.reveal_rect(source, target, options, &mut restore, &mut Vec::new())?;
        let mut effects = CanvasEffects::default();
        if restore.previous_focus_root.is_some() && self.project_focus_root(source, None) {
            effects.events.push(CanvasEvent::FocusRootChanged {
                root: None,
                origin: ChangeOrigin::Programmatic,
            });
        }
        let folds_changed = self.set_reveal_folds(
            source,
            restore
                .unfolded_ancestors
                .iter()
                .map(|&id| (id, Some(false))),
            restore
                .unfolded_containers
                .iter()
                .map(|&id| (id, Some(false))),
            &mut effects.events,
        );
        effects.redraw = folds_changed || !effects.events.is_empty();
        Some((rect, effects))
    }

    /// Frame a node at a relative position in the most recently supplied viewport.
    pub fn focus_node_with<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        node: NodeId,
        options: FocusOptions,
    ) -> CanvasEffects {
        let effects = self.focus_node_with_inner(source, node, options);
        self.finish_effects(effects)
    }
    pub(super) fn focus_node_with_inner<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        node: NodeId,
        options: FocusOptions,
    ) -> CanvasEffects {
        let reveal = RevealOptions::default()
            .with_allow_unfold(options.allow_unfold)
            .with_allow_exit_focus_root(options.allow_exit_focus_root);
        let Some((rect, mut effects)) =
            self.prepare_framing(source, RevealTarget::Node(node), reveal)
        else {
            return CanvasEffects::default();
        };
        let camera = self.profile().camera;
        let current_zoom = self.viewport().zoom;
        let min = options.min_zoom.or(camera.default_focus_min_zoom);
        let zoom = min
            .filter(|z| z.is_finite() && *z > 0.0)
            .map_or(current_zoom, |m| current_zoom.max(m));
        if let Some(world) = rect.center()
            && let Some(safe) = options
                .insets
                .unwrap_or(camera.safe_insets)
                .inset_rect(self.viewport_size)
            && let Some(screen) = options.viewport_anchor.resolve_in(safe)
            && let Some(target) = self.viewport_at_screen(self.viewport_size, world, screen, zoom)
        {
            effects.merge(self.navigate_anchored(
                target,
                Some(screen),
                options.transition,
                ChangeOrigin::Programmatic,
            ));
        }
        if options.select
            && self.view.is_node_effectively_visible(node)
            && source
                .node(node)
                .is_some_and(|n| source.policy().node_selectable(&n))
        {
            let mut selection = crate::Selection::default();
            selection.select_node(node, crate::SelectionMode::Replace);
            if self.replace_selection(source, selection) {
                self.report_programmatic_selection(&mut effects);
            }
        }
        effects
    }

    /// Fit the visible branch subtree inside the padded safe area, opening the path to its root.
    pub fn fit_subtree<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        root: NodeId,
        max_depth: Option<usize>,
        min_zoom: Option<f32>,
        transition: Option<ViewportTransition>,
    ) -> CanvasEffects {
        let Some((bounds, mut effects)) = self.prepare_framing(
            source,
            RevealTarget::BranchSubtree { root, max_depth },
            RevealOptions::default().with_allow_exit_focus_root(true),
        ) else {
            return CanvasEffects::default();
        };
        let size = self.viewport_size;
        let camera = self.camera_settings(size);
        let range = camera.zoom_range;
        let floor = min_zoom
            .filter(|v| v.is_finite())
            .map_or(range.min(), |z| range.clamp(z));
        if let Some(insets) = self.padded_insets(camera.fit_view_padding_px)
            && let Some(center) = insets.inset_rect(size).and_then(ViewRect::center)
            && let Some(target) = fit_viewport_with_insets(bounds, size, insets, floor, range.max())
        {
            effects.merge(self.navigate_anchored(
                target,
                Some(center),
                transition,
                ChangeOrigin::Programmatic,
            ));
        }
        self.finish_effects(effects)
    }

    /// Place a world point at a relative safe-area anchor and record camera history.
    pub fn center_on_anchored(
        &mut self,
        viewport_size: ViewSize,
        world: CanvasPoint,
        anchor: ViewportAnchor,
        zoom: f32,
        transition: Option<ViewportTransition>,
    ) -> bool {
        let Some(screen) = anchor.resolve_in(self.safe_viewport_rect(viewport_size)) else {
            return false;
        };
        self.center_at_screen(viewport_size, world, screen, zoom, transition)
    }

    pub fn center_on(
        &mut self,
        viewport_size: ViewSize,
        world: CanvasPoint,
        zoom: f32,
        transition: Option<ViewportTransition>,
    ) -> bool {
        self.center_on_with_insets(
            viewport_size,
            world,
            zoom,
            self.profile().camera.safe_insets,
            transition,
        )
    }

    pub fn center_on_with_insets(
        &mut self,
        viewport_size: ViewSize,
        world: CanvasPoint,
        zoom: f32,
        insets: ViewInsets,
        transition: Option<ViewportTransition>,
    ) -> bool {
        let Some(screen) = insets.inset_rect(viewport_size).and_then(ViewRect::center) else {
            return false;
        };
        self.center_at_screen(viewport_size, world, screen, zoom, transition)
    }

    fn center_at_screen(
        &mut self,
        viewport_size: ViewSize,
        world: CanvasPoint,
        screen: ViewPoint,
        zoom: f32,
        transition: Option<ViewportTransition>,
    ) -> bool {
        let Some(target) = self.viewport_at_screen(viewport_size, world, screen, zoom) else {
            return false;
        };
        self.set_viewport_size(viewport_size);
        let effects =
            self.navigate_anchored(target, Some(screen), transition, ChangeOrigin::Programmatic);
        self.reconcile_without_effects(effects);
        true
    }

    /// Sets the target zoom anchored on the center of the safe viewport area.
    /// Accumulates from [`Self::viewport_destination`] so mid-flight calls remain exact.
    pub fn set_zoom(
        &mut self,
        viewport_size: ViewSize,
        zoom: f32,
        transition: Option<ViewportTransition>,
    ) -> bool {
        let Some(center) = self.safe_viewport_rect(viewport_size).center() else {
            return false;
        };
        self.zoom_at(viewport_size, center, zoom, transition)
    }

    /// Zoom about a point in logical view pixels, relative to the current destination.
    pub fn zoom_at(
        &mut self,
        viewport_size: ViewSize,
        anchor: ViewPoint,
        zoom: f32,
        transition: Option<ViewportTransition>,
    ) -> bool {
        if !viewport_size.is_positive_finite()
            || !anchor.is_finite()
            || !zoom.is_finite()
            || zoom <= 0.0
        {
            return false;
        }
        self.set_viewport_size(viewport_size);
        let base = self.viewport_destination();
        let Some(target) = self.anchored_zoom_from(base, anchor, zoom) else {
            return false;
        };
        let effects =
            self.move_anchored(target, Some(anchor), transition, ChangeOrigin::Programmatic);
        self.reconcile_without_effects(effects);
        true
    }

    pub fn zoom_by(
        &mut self,
        viewport_size: ViewSize,
        factor: f32,
        transition: Option<ViewportTransition>,
    ) -> bool {
        if !viewport_size.is_positive_finite() || !factor.is_finite() || factor <= 0.0 {
            return false;
        }
        let base = self.viewport_destination();
        let zoom = (f64::from(base.zoom) * f64::from(factor)).clamp(
            f64::from(self.profile().camera.zoom_range.min()),
            f64::from(self.profile().camera.zoom_range.max()),
        ) as f32;
        self.set_zoom(viewport_size, zoom, transition)
    }

    pub(super) fn fit_target(
        &self,
        bounds: CanvasRect,
        size: ViewSize,
        insets: ViewInsets,
    ) -> Option<(ViewportTransform, ViewPoint)> {
        let camera = self.camera_settings(size);
        let target = camera.constrain(fit_viewport_with_insets(
            bounds,
            size,
            insets,
            camera.zoom_range.min(),
            camera.zoom_range.max(),
        )?)?;
        Some((target, insets.inset_rect(size)?.center()?))
    }

    pub(super) fn anchored_zoom_from(
        &self,
        base: ViewportTransform,
        anchor: ViewPoint,
        zoom: f32,
    ) -> Option<ViewportTransform> {
        let camera = self.camera_settings(self.viewport_size);
        camera.constrain(zoom_viewport(
            base,
            anchor,
            zoom,
            camera.zoom_range.min(),
            camera.zoom_range.max(),
            ViewportConstraints::unconstrained(),
        )?)
    }

    pub(super) fn direct_pan(&mut self, delta: ViewDelta, events: &mut Vec<CanvasEvent>) -> bool {
        let constraints = self.camera_settings(self.viewport_size).constraints;
        let Some(next) = crate::viewport::direct_pan_viewport(
            self.viewport(),
            delta,
            constraints,
            self.profile().motion.overscroll_resistance,
        ) else {
            return false;
        };
        self.animator.cancel();
        self.overscroll_return = false;
        self.publish_viewport(next, ChangeOrigin::User, events)
    }

    pub(super) fn snap_overscroll_to_constraints(&mut self) -> bool {
        if std::mem::take(&mut self.overscroll_return) {
            self.animator.cancel();
        }
        let Some(target) = self
            .camera_settings(self.viewport_size)
            .constrain(self.viewport())
            .filter(|v| *v != self.viewport())
        else {
            return false;
        };
        // The enclosing dispatch or preview reconciles settlement after takeover.
        let mut events = std::mem::take(&mut self.pending_events);
        let changed = self.publish_viewport(target, ChangeOrigin::User, &mut events);
        self.pending_events = events;
        changed
    }

    pub(super) fn return_overscroll(&mut self, effects: &mut CanvasEffects) -> bool {
        let camera = self.camera_settings(self.viewport_size);
        // Resistance may have been disabled between the last drag sample and release.
        if camera.constraints.translate_extent.is_none() {
            return false;
        }
        let Some(target) = camera
            .constrain(self.viewport())
            .filter(|v| *v != self.viewport())
        else {
            return false;
        };
        self.animator.cancel();
        self.motion_origin = ChangeOrigin::User;
        // Only this return flight may start outside the wall. Its destination is constrained.
        self.overscroll_return = !self.is_motion_disabled()
            && self
                .animator
                .start_with_zoom_range(
                    self.viewport(),
                    target,
                    None,
                    ViewportTransition::FAST,
                    ViewportConstraints::unconstrained(),
                    camera.zoom_range,
                )
                .is_some()
            && self.animator.is_active();
        if !self.overscroll_return {
            self.update_viewport_into(target, ChangeOrigin::User, effects);
        }
        effects.redraw = true;
        true
    }

    pub(super) fn on_wheel(&mut self, sample: WheelSample, effects: &mut CanvasEffects) {
        if !sample.delta_px.is_finite() || sample.delta_px.is_zero() || !sample.view_pos.is_finite()
        {
            return;
        }
        self.set_viewport_size(sample.viewport_size);
        let bindings = self.profile().bindings;
        let action = bindings.wheel_mode.resolve(sample.source);
        let zoom = match action {
            WheelAction::Zoom => !sample.modifiers.shift && sample.delta_px.y != 0.0,
            WheelAction::Pan => sample.modifiers.secondary || sample.modifiers.control,
        };
        if zoom {
            if !bindings.wheel_zoom_sensitivity.is_finite() || sample.delta_px.y == 0.0 {
                return;
            }
            let exponent =
                f64::from(sample.delta_px.y) * f64::from(bindings.wheel_zoom_sensitivity);
            let transition = if sample.pre_smoothed
                || matches!(sample.source, WheelSource::Precision | WheelSource::Touch)
                || sample.phase == GesturePhase::Momentum
            {
                None
            } else {
                self.effective_motion().wheel_zoom_smoothing
            };
            return self.zoom_from_input(
                sample.view_pos,
                exponent.clamp(-4.0, 4.0).exp(),
                transition.and_then(|_| self.animator.wheel_smoothing_target()),
                ViewDelta::default(),
                transition,
                effects,
            );
        }
        let delta =
            if sample.modifiers.shift && sample.delta_px.x.abs() < sample.delta_px.y.abs() * 0.15 {
                ViewDelta::new(sample.delta_px.y, 0.0)
            } else {
                sample.delta_px
            };
        if matches!(sample.source, WheelSource::Precision | WheelSource::Touch)
            && matches!(
                sample.phase,
                GesturePhase::Start | GesturePhase::Update | GesturePhase::End
            )
        {
            effects.redraw |= self.direct_pan(delta, &mut effects.events);
        } else {
            let Some(target) = pan_viewport(
                self.view.viewport,
                delta,
                self.camera_settings(self.viewport_size).constraints,
            ) else {
                return;
            };
            self.move_anchored_into(target, None, None, ChangeOrigin::User, effects);
        }
        effects.consumed = true;
    }

    pub(super) fn on_pinch(&mut self, sample: PinchSample, effects: &mut CanvasEffects) {
        if !sample.view_pos.is_finite()
            || !sample.scale_factor.is_finite()
            || sample.scale_factor <= 0.0
            || !sample.pan_delta.is_finite()
        {
            return;
        }
        self.set_viewport_size(sample.viewport_size);
        self.zoom_from_input(
            sample.view_pos,
            f64::from(sample.scale_factor.clamp(0.25, 4.0)),
            None,
            sample.pan_delta,
            None,
            effects,
        )
    }

    fn detented_zoom(&mut self, current: f32, factor: f64) -> f32 {
        let camera = self.profile().camera;
        let range = camera.zoom_range;
        let clamp = |z: f64| z.clamp(f64::from(range.min()), f64::from(range.max())) as f32;
        let requested = clamp(f64::from(current) * factor);
        let Some(d) = camera.zoom_detent.filter(|d| {
            d.target_zoom.is_finite()
                && d.target_zoom > 0.
                && d.half_band.is_finite()
                && d.half_band >= 0.
                && d.breakout_delta.is_finite()
                && d.breakout_delta >= 0.
        }) else {
            return requested;
        };
        let stop = range.clamp(d.target_zoom);
        if current == stop {
            let delta = factor.ln();
            if self.zoom_detent_accum * delta < 0. {
                self.zoom_detent_accum = 0.;
            }
            self.zoom_detent_accum += delta;
            let excess = self.zoom_detent_accum.abs() - f64::from(d.breakout_delta);
            if excess <= 0. {
                return stop;
            }
            let next = clamp(f64::from(stop) * (excess.copysign(self.zoom_detent_accum)).exp());
            if next != stop {
                self.zoom_detent_accum = 0.;
            }
            return next;
        }
        self.zoom_detent_accum = 0.;
        let low = stop * (1. - d.half_band);
        let high = stop * (1. + d.half_band);
        if (current < stop && requested >= stop)
            || (current > stop && requested <= stop)
            || (current < low && requested >= low)
            || (current > high && requested <= high)
        {
            stop
        } else {
            requested
        }
    }

    fn zoom_from_input(
        &mut self,
        anchor: ViewPoint,
        factor: f64,
        wheel_target: Option<ViewportTransform>,
        pan_delta: ViewDelta,
        transition: Option<ViewportTransition>,
        effects: &mut CanvasEffects,
    ) {
        if factor == 1.0 && pan_delta.is_zero() {
            return;
        }
        let range = self.profile().camera.zoom_range;
        let mut base = self.viewport();
        if let Some(transition) = transition
            && let Some(carry) = self.animator.active_pan_carry(base, transition)
        {
            base.pan.x += carry.x;
            base.pan.y += carry.y;
        }
        let current = wheel_target.unwrap_or(base).zoom;
        let previous = self.zoom_detent_accum;
        let zoom = self.detented_zoom(current, factor);
        // Constrain the composed transform once. Clamping the intermediate zoom
        // would lose part of the pan when pinching at a translate extent.
        let Some(target) = zoom_viewport(
            base,
            anchor,
            zoom,
            range.min(),
            range.max(),
            ViewportConstraints::unconstrained(),
        )
        .and_then(|zoomed| pan_viewport(zoomed, pan_delta, ViewportConstraints::unconstrained())) else {
            self.zoom_detent_accum = previous;
            return;
        };
        self.move_anchored_into(
            target,
            Some(anchor),
            transition,
            ChangeOrigin::User,
            effects,
        );
        if transition.is_some() {
            self.animator.mark_wheel_smoothing();
        }
        effects.consumed = true;
    }

    /// Sets the world-space bounds of host-painted content in this view.
    pub fn set_extra_content_bounds(&mut self, bounds: Option<CanvasRect>) -> bool {
        if !self.view.set_extra_content_bounds(bounds) {
            return false;
        }
        self.invalidate_frame();
        true
    }

    #[must_use]
    pub const fn extra_content_bounds(&self) -> Option<CanvasRect> {
        self.view.extra_content_bounds()
    }

    /// Returns the bounds of visible content, including current gesture geometry.
    #[must_use]
    pub fn content_bounds<S: GraphSource + ?Sized>(&self, source: &S) -> Option<CanvasRect> {
        self.content_bounds_for(source, FitGeometry::Presented)
    }

    #[must_use]
    pub fn content_bounds_for<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        geometry: FitGeometry,
    ) -> Option<CanvasRect> {
        if geometry == FitGeometry::Resting || !self.has_live_gesture_geometry() {
            return self.view.content_bounds(source, false);
        }
        let mut bounds = self.extra_content_bounds();
        if let Some(live) = self.live_bounds(source, self.view.draw_order()) {
            include_canvas_rect(&mut bounds, live);
        }
        bounds
    }

    fn has_live_gesture_geometry(&self) -> bool {
        self.is_layout_animating()
            || !self.view.drag_preview_overrides.is_empty()
            || self.controller.has_live_node_geometry()
    }

    fn live_bounds<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        nodes: &[NodeId],
    ) -> Option<CanvasRect> {
        let hulls = self.view.has_container_hulls().then(|| {
            let live = self.view.live_node_overrides(&self.presentation(source));
            self.view.frame_hulls(&live)
        });
        let mut bounds = None;
        for &node in nodes {
            if let Some(rect) = self.live_node_rect(node) {
                include_canvas_rect(
                    &mut bounds,
                    self.view.active_bounds(node, hulls.as_ref(), rect),
                );
            }
        }
        bounds
    }

    /// World bounds of the full viewport at the rendered camera position.
    #[must_use]
    pub fn visible_canvas_rect(&self, viewport_size: ViewSize) -> Option<CanvasRect> {
        self.viewport_metrics(viewport_size).full_canvas_rect()
    }

    /// World bounds after applying the camera's safe insets.
    #[must_use]
    pub fn safe_canvas_rect(&self, viewport_size: ViewSize) -> Option<CanvasRect> {
        self.viewport_metrics(viewport_size).safe_canvas_rect()
    }

    /// Live bounds of a visible node, including gestures, preview layout and animated size.
    /// Synchronize the source before querying a changed document.
    #[must_use]
    pub fn presented_rect<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        node: NodeId,
    ) -> Option<CanvasRect> {
        if self.document != Some(source.document_key())
            || (source.revisions().is_some() && !self.is_spatially_synced_with(source))
        {
            return None;
        }
        self.live_node_rect(node)
    }

    pub(super) fn live_node_rect(&self, id: NodeId) -> Option<CanvasRect> {
        let (position, _, rect) = self.view.visible_node_geometry(id)?;
        let size = self.layout_animator.visual_size(id, rect.size);
        let rect_at = |pos| {
            self.view
                .visual_rect_at(id, pos, size, self.layout_animator.folding(id))
        };
        let rect = self
            .controller
            .visual_rect(id, rect_at(position)?)
            .or_else(|| rect_at(self.presented_pos(id).unwrap_or(position)))?;
        rect.is_positive_finite().then_some(rect)
    }

    #[must_use]
    pub fn has_visible_nodes(&self, viewport_size: ViewSize) -> bool {
        self.has_visible_nodes_at(self.view.viewport, self.safe_viewport_rect(viewport_size))
    }

    fn has_visible_nodes_at(&self, viewport: ViewportTransform, screen: ViewRect) -> bool {
        if self.view.has_container_hulls() && self.has_live_gesture_geometry() {
            let nodes = self
                .controller
                .visual_node_ids()
                .chain(self.layout_animator.visual_node_ids())
                .chain(self.preview_animator.visual_node_ids())
                .chain(self.view.drag_preview_overrides.keys().copied())
                .map(|id| (id, self.live_node_rect(id)));
            return self.view.live_rects_visible(screen, viewport, nodes);
        }
        self.view.has_visible_nodes_where(screen, viewport, |node| {
            !self.controller.has_visual_override(node)
                && !self.layout_animator.has_node_override(node)
                && !self.preview_animator.has_node_override(node)
                && !self.view.drag_preview_overrides.contains_key(&node)
        }) || screen.to_canvas_rect(viewport).is_some_and(|world| {
            self.controller
                .visual_node_ids()
                .chain(self.layout_animator.visual_node_ids())
                .chain(self.preview_animator.visual_node_ids())
                .chain(self.view.drag_preview_overrides.keys().copied())
                .any(|id| {
                    self.live_node_rect(id).is_some_and(|rect| {
                        rect.left() < world.right()
                            && world.left() < rect.right()
                            && rect.top() < world.bottom()
                            && world.top() < rect.bottom()
                    })
                })
        })
    }

    fn has_visible_content_at(&self, viewport: ViewportTransform, screen: ViewRect) -> bool {
        self.has_visible_nodes_at(viewport, screen)
            || self.extra_content_bounds().is_some_and(|rect| {
                screen
                    .to_canvas_rect(viewport)
                    .is_some_and(|world| rect.intersection(world).is_some())
            })
    }

    #[must_use]
    pub fn is_content_offscreen(&self, viewport_size: ViewSize) -> bool {
        (self.view.has_effectively_visible_nodes() || self.extra_content_bounds().is_some())
            && !self
                .has_visible_content_at(self.view.viewport, self.safe_viewport_rect(viewport_size))
    }

    /// Fits visible content, falling back to the nearest visible card if the fit lands in a gap.
    pub fn back_to_content<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        viewport_size: ViewSize,
        padding_px: f32,
        transition: Option<ViewportTransition>,
    ) -> bool {
        let Some(insets) = self.padded_insets(padding_px) else {
            return false;
        };
        self.back_to_area(
            source,
            viewport_size,
            insets,
            self.safe_viewport_rect(viewport_size),
            transition,
        )
    }

    pub fn back_to_content_with_insets<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        viewport_size: ViewSize,
        insets: ViewInsets,
        transition: Option<ViewportTransition>,
    ) -> bool {
        let Some(area) = insets.inset_rect(viewport_size) else {
            return false;
        };
        self.back_to_area(source, viewport_size, insets, area, transition)
    }

    fn back_to_area<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        viewport_size: ViewSize,
        insets: ViewInsets,
        area: ViewRect,
        transition: Option<ViewportTransition>,
    ) -> bool {
        self.sync(source);
        let Some((mut target, screen_center)) = self
            .content_bounds(source)
            .and_then(|bounds| self.fit_target(bounds, viewport_size, insets))
        else {
            return false;
        };
        if !self.has_visible_content_at(target, area) {
            let Some(center) = screen_center.to_canvas_point(self.viewport_destination()) else {
                return false;
            };
            let nearest = self
                .view
                .draw_order()
                .iter()
                .filter_map(|&node| {
                    let rect = self.live_node_rect(node)?;
                    let distance = center.distance_to(rect.center()?);
                    Some((distance, Some(node), rect))
                })
                .chain(
                    self.extra_content_bounds()
                        .and_then(|rect| Some((center.distance_to(rect.center()?), None, rect))),
                )
                .min_by(|left, right| left.0.total_cmp(&right.0).then(left.1.cmp(&right.1)));
            let Some((_, _, rect)) = nearest else {
                return false;
            };
            let Some((fallback, _)) = self.fit_target(rect, viewport_size, insets) else {
                return false;
            };
            target = fallback;
        }
        self.set_viewport_size(viewport_size);
        let effects = self.navigate_anchored(
            target,
            Some(screen_center),
            transition,
            ChangeOrigin::Programmatic,
        );
        self.reconcile_without_effects(effects);
        true
    }
}
