use rustc_hash::{FxHashMap, FxHashSet};

use crate::geometry::include_canvas_rect;
use crate::{
    CanvasEffects, CanvasEvent, CanvasPoint, CanvasRect, ChangeOrigin, GesturePhase, GraphSource,
    NodeId, PinchSample, RevealOptions, RevealOutcome, RevealPlan, RevealRestore, RevealTarget,
    RevealZoomPolicy, ViewDelta, ViewInsets, ViewPoint, ViewRect, ViewSize, ViewportBookmark,
    ViewportConstraints, ViewportMetrics, ViewportTransform, ViewportTransition, WheelAction,
    WheelSample, WheelSource, fit_viewport_with_insets, pan_viewport, reveal_delta, zoom_viewport,
};

use super::CanvasEngine;

fn contains_rect(outer: ViewRect, inner: ViewRect) -> bool {
    outer.contains_point(inner.origin)
        && outer.contains_point(ViewPoint::new(
            inner.origin.x + inner.size.width,
            inner.origin.y + inner.size.height,
        ))
}

/// Split around each panel, discarding duplicates and contained strips after every split.
fn reveal_areas(safe: ViewRect, panels: impl Iterator<Item = ViewRect>) -> Vec<ViewRect> {
    let mut areas = vec![safe];
    for panel in panels.filter(|panel| panel.intersects(safe)) {
        let mut next = Vec::new();
        let mut insert = |rect: ViewRect| {
            if rect.is_positive_finite() && !next.iter().any(|&other| contains_rect(other, rect)) {
                next.retain(|&other| !contains_rect(rect, other));
                next.push(rect);
            }
        };
        for area in areas {
            if !area.intersects(panel) {
                insert(area);
                continue;
            }
            for strip in crate::viewport::panel_strips(area, panel) {
                insert(strip);
            }
        }
        areas = next;
    }
    areas
}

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
        let center = self
            .viewport_metrics(viewport_size)
            .effective_safe_view_rect()?
            .center()?;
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
            source_id: source.source_id(),
            source_instance_id: source.instance_id(),
            layout_focus: None,
            previous_layout: None,
            previous_fold_overrides: Vec::new(),
            previous_container_fold_overrides: Vec::new(),
            viewport: current,
            unfolded_ancestors: Vec::new(),
            unfolded_containers: Vec::new(),
            previous_focus_root: None,
            previous_selection: options.restore_selection.then(|| {
                if self.document == Some(source.document_key()) {
                    self.view.selection().clone()
                } else {
                    crate::Selection::default()
                }
            }),
        };
        let rect = self.reveal_rect(source, target, options, &mut restore)?;
        if !rect.is_positive_finite() {
            return None;
        }
        let panels = self
            .occluders
            .iter()
            .copied()
            .chain(self.resolve_minimap_panel(viewport_size, None))
            .filter(|_| options.respect_occluders);
        let areas = reveal_areas(safe, panels);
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
                let requested = reveal_delta(crate::scene::project_rect(zoomed, rect)?, area)?;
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
            live_target: match target {
                RevealTarget::Node(id) | RevealTarget::NodeSubRect { node: id, .. }
                    if self.document == Some(source.document_key())
                        && options.geometry_source == crate::RevealGeometrySource::Presented =>
                {
                    self.live_node_rect(id).map(|r| (id, r))
                }
                _ => None,
            },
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
    ) -> Option<CanvasRect> {
        let id = match target {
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
        let authored = (!same_document).then(|| self.view.authored_node_rect(&node));
        let (doc_pos, origin) = (node.pos, node.origin);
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
        let rect = if let Some(rect) = authored {
            // A new document can reuse an ID that is still mounted in the old view.
            rect
        } else if restore.previous_focus_root.is_some() {
            restore.layout_focus = focus;
            restore.previous_layout = Some(self.view.view_layout_overrides().clone());
            let expanded = crate::node_bounds_checked(
                doc_pos,
                self.view.expanded_node_rect(id)?.size,
                origin,
            )?;
            CanvasRect::new(expanded.origin, self.view.node_rect(source, id)?.size)
        } else if restore.unfolded_ancestors.is_empty() && self.view.is_node_effectively_visible(id)
        {
            match options.geometry_source {
                crate::RevealGeometrySource::Resting => self.view.node_rect(source, id)?,
                crate::RevealGeometrySource::Presented => self.live_node_rect(id)?,
            }
        } else {
            self.view.node_rect(source, id)?
        };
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
                .live_target
                .is_none_or(|(id, rect)| self.live_node_rect(id) == Some(rect))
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
        if plan.outcome == RevealOutcome::Stale || !self.is_reveal_plan_fresh(source, plan) {
            return (RevealOutcome::Stale, CanvasEffects::default());
        }
        self.sync(source);
        let changed = self.set_reveal_folds(
            source,
            plan.unfolded_ancestors.iter().map(|&id| (id, Some(false))),
            plan.unfolded_containers.iter().map(|&id| (id, Some(false))),
        );
        let focus_changed = plan.exit_focus_root && self.project_focus_root(source, None);
        let mut effects = if plan.moved {
            self.move_viewport(plan.target_viewport, transition, ChangeOrigin::Programmatic)
        } else {
            CanvasEffects::default()
        };
        if focus_changed {
            effects.events.push(CanvasEvent::FocusRootChanged {
                root: self.view.focus_root(),
                origin: ChangeOrigin::Programmatic,
            });
        }
        effects.redraw |= changed || focus_changed || plan.moved;
        (plan.outcome, self.finish_effects(effects))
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
        if self.peek_restore.is_none() && plan.restore.previous_layout.is_none() {
            plan.restore.layout_focus = self.view.focus_root();
            plan.restore.previous_layout = Some(self.view.view_layout_overrides().clone());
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
        if self.peek_restore.as_ref()?.document_key() != source.document_key() {
            return None;
        }
        let restore = self.peek_restore.take()?;
        Some(self.restore_reveal(source, &restore, transition))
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
        let mut changed = self.set_reveal_folds(
            source,
            folds,
            restore
                .unfolded_containers
                .iter()
                .map(|&id| (id, prior.get(&id).copied().flatten())),
        );
        let focus_changed = if let Some(Some(previous)) = restore.previous_focus_root
            && self.view.focus_root().is_none()
            && source.node(previous).is_some()
        {
            self.project_focus_root(source, Some(previous))
        } else {
            false
        };
        if let Some(layout) = &restore.previous_layout
            && self.view.focus_root() == restore.layout_focus
            && layout != self.view.view_layout_overrides()
        {
            changed |= self.replace_all_resting_overrides(layout.clone(), false);
        }
        let mut effects =
            self.move_viewport(restore.viewport, transition, ChangeOrigin::Programmatic);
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
        self.finish_effects(effects)
    }

    fn set_reveal_folds<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        ancestors: impl IntoIterator<Item = (NodeId, Option<bool>)>,
        containers: impl IntoIterator<Item = (NodeId, Option<bool>)>,
    ) -> bool {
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
        let mut changed = self.view.set_fold_overrides_batch(source, ancestors);
        changed |= self.view.set_container_fold_overrides_batch(
            source,
            containers.iter().map(|&(id, value, ..)| (id, value)),
        );
        if changed {
            for (id, _, before, display) in containers {
                if before != self.view.is_container_collapsed(id)
                    && let (Some(from), Some(to)) = (display, self.view.node_rect(source, id))
                {
                    self.layout_animator.animate_fold_size(
                        id,
                        from.size,
                        to.size,
                        self.effective_motion().container_fold,
                    );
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
        self.animator.cancel();
        self.camera_preview_start = Some(self.viewport());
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
            if transition.is_some() && !self.motion_disabled() {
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
        let Some(start) = self.camera_preview_start.take() else {
            return CanvasEffects::default();
        };
        let effects = self.move_viewport(start, transition, ChangeOrigin::Programmatic);
        self.finish_effects(effects)
    }

    pub fn set_viewport(&mut self, target: ViewportTransform) -> CanvasEffects {
        let effects = self.move_viewport(target, None, ChangeOrigin::Programmatic);
        self.finish_effects(effects)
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
        let camera = self.camera_settings(self.viewport_size);
        let Some(target) = camera.constrain(target) else {
            return CanvasEffects::default();
        };
        let before = self.view.viewport;
        let target = match transition.filter(|_| !self.motion_disabled()) {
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
        let mut effects = self.update_viewport(target, origin);
        effects.redraw |= self.animator.is_active();
        effects
    }

    pub(super) fn update_viewport(
        &mut self,
        target: ViewportTransform,
        origin: ChangeOrigin,
    ) -> CanvasEffects {
        let Some(target) = self.camera_settings(self.viewport_size).constrain(target) else {
            return CanvasEffects::default();
        };
        if target == self.view.viewport {
            return CanvasEffects::default();
        }
        self.text_surface = None;
        self.view.viewport = target;
        self.view.advance_camera();
        self.drop_probe_dirty = true;
        self.invalidate_frame();
        CanvasEffects {
            events: vec![CanvasEvent::ViewportChanged {
                viewport: target,
                origin,
            }],
            redraw: true,
            ..CanvasEffects::default()
        }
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
        let mut effects = self.navigate_to(bookmark.viewport, transition);
        if changed {
            effects.redraw = true;
            effects.events.push(CanvasEvent::FocusRootChanged {
                root: self.view.focus_root(),
                origin: ChangeOrigin::Programmatic,
            });
        }
        effects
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
        let Some(target) = crate::fit_viewport_avoiding_panel(
            bounds,
            viewport_size,
            camera.safe_insets,
            panel,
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
        self.sync(source);
        self.content_bounds(source).is_some_and(|bounds| {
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
            self.set_reveal_folds(source, ancestors.iter().map(|&id| (id, Some(false))), []);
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
        self.sync(source);
        if source.node(node).is_none_or(|facts| facts.hidden) || self.view.is_view_hidden(node) {
            return CanvasEffects::default();
        }
        let ancestors = self.view.ancestors(node);
        let exit_focus = self
            .view
            .focus_root()
            .is_some_and(|root| root != node && !ancestors.contains(&root))
            && self.project_focus_root(source, None);
        let unfolded = self.expand_collapsed(source, ancestors);
        let mut effects = self
            .view
            .visible_endpoint_or_proxy(node)
            .and_then(|visible| self.view.node_rect(source, visible))
            .and_then(|rect| rect.center())
            .and_then(|world| {
                self.center_effects(
                    self.viewport_size,
                    world,
                    self.viewport_destination().zoom.max(min_zoom),
                    self.profile().camera.safe_insets,
                    transition,
                )
            })
            .unwrap_or_default();
        if exit_focus {
            effects.events.push(CanvasEvent::FocusRootChanged {
                root: self.view.focus_root(),
                origin: ChangeOrigin::Programmatic,
            });
        }
        effects.redraw |= exit_focus || !unfolded.is_empty();
        effects.events.extend(
            unfolded
                .into_iter()
                .map(|node| CanvasEvent::NodeFoldToggled {
                    node,
                    collapsed: false,
                    view_local: true,
                }),
        );
        self.finish_effects(effects)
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
        let Some(effects) = self.center_effects(viewport_size, world, zoom, insets, transition)
        else {
            return false;
        };
        self.reconcile_without_effects(effects);
        true
    }

    fn center_effects(
        &mut self,
        viewport_size: ViewSize,
        world: CanvasPoint,
        zoom: f32,
        insets: ViewInsets,
        transition: Option<ViewportTransition>,
    ) -> Option<CanvasEffects> {
        let center = insets.inset_rect(viewport_size)?.center()?;
        if !world.is_finite() || !zoom.is_finite() || zoom <= 0.0 {
            return None;
        }
        let zoom = self.profile().camera.zoom_range.clamp(zoom);
        let pan = CanvasPoint::new(center.x / zoom - world.x, center.y / zoom - world.y);
        let target = self
            .camera_settings(viewport_size)
            .constrain(ViewportTransform::new(pan, zoom)?)?;
        self.set_viewport_size(viewport_size);
        Some(self.navigate_anchored(target, Some(center), transition, ChangeOrigin::Programmatic))
    }

    /// Sets the target zoom anchored on the center of the safe viewport area.
    /// Accumulates from [`Self::viewport_destination`] so mid-flight calls remain exact.
    pub fn set_zoom(
        &mut self,
        viewport_size: ViewSize,
        zoom: f32,
        transition: Option<ViewportTransition>,
    ) -> bool {
        if !viewport_size.is_positive_finite() || !zoom.is_finite() || zoom <= 0.0 {
            return false;
        }
        self.set_viewport_size(viewport_size);
        let Some(center) = self.safe_viewport_rect(viewport_size).center() else {
            return false;
        };
        let base = self.viewport_destination();
        let zoom = self.profile().camera.zoom_range.clamp(zoom);
        let Some(target) = self.anchored_zoom_from(base, center, zoom) else {
            return false;
        };
        let effects =
            self.move_anchored(target, Some(center), transition, ChangeOrigin::Programmatic);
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

    pub(super) fn on_wheel(&mut self, sample: WheelSample) -> CanvasEffects {
        if !sample.delta_px.is_finite() || sample.delta_px.is_zero() || !sample.view_pos.is_finite()
        {
            return CanvasEffects::default();
        }
        self.set_viewport_size(sample.viewport_size);
        let bindings = self.profile().bindings;
        let action = bindings.wheel_mode.resolve(sample.source);
        let zoom = match action {
            WheelAction::Zoom => !sample.modifiers.shift,
            WheelAction::Pan => sample.modifiers.secondary || sample.modifiers.control,
        };
        if zoom {
            if !bindings.wheel_zoom_sensitivity.is_finite() || sample.delta_px.y == 0.0 {
                return CanvasEffects::default();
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
            );
        }
        let delta = if sample.modifiers.shift && sample.delta_px.x.abs() < 0.01 {
            ViewDelta::new(sample.delta_px.y, 0.0)
        } else {
            sample.delta_px
        };
        let Some(target) = pan_viewport(
            self.view.viewport,
            delta,
            self.camera_settings(self.viewport_size).constraints,
        ) else {
            return CanvasEffects::default();
        };
        let mut effects = self.move_viewport(target, None, ChangeOrigin::User);
        effects.consumed = true;
        effects
    }

    pub(super) fn on_pinch(&mut self, sample: PinchSample) -> CanvasEffects {
        if !sample.scale_factor.is_finite()
            || sample.scale_factor <= 0.0
            || !sample.pan_delta.is_finite()
        {
            return CanvasEffects::default();
        }
        self.set_viewport_size(sample.viewport_size);
        self.zoom_from_input(
            sample.view_pos,
            f64::from(sample.scale_factor.clamp(0.25, 4.0)),
            None,
            sample.pan_delta,
            None,
        )
    }

    fn zoom_from_input(
        &mut self,
        anchor: ViewPoint,
        factor: f64,
        wheel_target: Option<ViewportTransform>,
        pan_delta: ViewDelta,
        transition: Option<ViewportTransition>,
    ) -> CanvasEffects {
        if factor == 1.0 && pan_delta.is_zero() {
            return CanvasEffects::default();
        }
        let range = self.profile().camera.zoom_range;
        let base = wheel_target.unwrap_or(self.viewport());
        let zoom = (f64::from(base.zoom) * factor)
            .clamp(f64::from(range.min()), f64::from(range.max())) as f32;
        // Constrain the composed transform once. Clamping the intermediate zoom
        // would lose part of the pan when pinching at a translate extent.
        let Some(target) = zoom_viewport(
            self.viewport(),
            anchor,
            zoom,
            range.min(),
            range.max(),
            ViewportConstraints::unconstrained(),
        )
        .and_then(|zoomed| pan_viewport(zoomed, pan_delta, ViewportConstraints::unconstrained())) else {
            return CanvasEffects::default();
        };
        // Validate the anchor before interrupting an unrelated transition.
        if transition.is_some() && wheel_target.is_none() {
            self.animator.cancel();
        }
        let mut effects = self.move_anchored(target, Some(anchor), transition, ChangeOrigin::User);
        if transition.is_some() {
            self.animator.mark_wheel_smoothing();
        }
        effects.consumed = true;
        effects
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
        if !self.has_live_gesture_geometry() {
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
