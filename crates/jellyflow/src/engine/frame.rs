use crate::{
    CanvasPart, EdgeId, FrameHits, FramePlan, GraphSource, HitPlan, InputContext, MiniMapPlacement,
    MiniMapProjection, MountPlan, NodeId, NodeMeasurement, OverlayId, OverlayOwner, ViewPoint,
    ViewRect, ViewSize,
};
use std::sync::Arc;

use super::{CanvasEngine, FinishFrameStatus, HeldPointer, PublishHitsOutcome};

#[derive(Debug, Clone, Copy)]
pub(super) struct OverlayRegistration {
    id: OverlayId,
    pub(super) bounds: ViewRect,
    pub(super) owner: OverlayOwner,
}

impl CanvasEngine {
    /// Plans the nodes to mount and measure for the current document and viewport.
    pub fn begin_frame<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        viewport_size: ViewSize,
    ) -> MountPlan {
        let mut out = MountPlan::default();
        self.begin_frame_into(source, viewport_size, &mut out);
        out
    }
    /// Refill a mount buffer. Only the newest token issued by this pane is valid.
    pub fn begin_frame_into<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        viewport_size: ViewSize,
        mount: &mut MountPlan,
    ) {
        if std::mem::take(&mut self.awaiting_hit_publish) {
            self.protocol.unpublished_hit_frames =
                self.protocol.unpublished_hit_frames.saturating_add(1);
            if self.awaiting_drop_label_publish {
                self.protocol.missed_drop_label_publishes =
                    self.protocol.missed_drop_label_publishes.saturating_add(1);
            }
        }
        mount.clear_geometry();
        self.sync(source);
        self.set_viewport_size(viewport_size);
        self.flush_camera_sync(source, None);
        self.frame_rev = self.frame_rev.wrapping_add(1);
        self.last_frame_rev = None;
        self.refresh_emphasis(source);
        let mut options = self.layout_options(viewport_size);
        let budget = self.profile().frame_budget;
        mount.route_budget.remaining = budget.max_dirty_routes_per_frame;
        let defer = match budget.crossing_budget {
            crate::CrossingBudgetPolicy::Always => false,
            crate::CrossingBudgetPolicy::DeferDuringCameraMotion => self.is_camera_active(),
            crate::CrossingBudgetPolicy::MinZoom(min) => self.viewport().zoom < min,
        };
        if defer {
            options.edge_crossings = crate::EdgeCrossingPolicy::Off;
        }
        self.populate_presentation_into(source, &mut mount.presentation);
        self.view
            .mount_plan(source, &source.policy(), options, self.frame_rev, mount);
        mount.presentation_rev = self.presentation_rev;
        mount.pointer_sample = self.last_sample.map(|(sample, _)| sample);
        mount.redraw = self.dirty_redraw;
        self.last_lod = Some(mount.lod);
        // Phase A needs the same handle owner as Phase B, even when only the
        // nearest side changed. No layout vectors are needed for this query.
        if mount.presentation.hovered_node.is_some() || self.view.selection.nodes.len() == 1 {
            let layout = crate::RenderLayoutPlan {
                viewport: mount.viewport,
                viewport_size,
                lod: mount.lod,
                ..Default::default()
            };
            let handles = crate::scene::connect_handles(
                &self.view,
                source,
                &mount.live,
                self.profile(),
                &layout,
                &mount.presentation,
                crate::scene::HandleClip::new(
                    viewport_size,
                    &self.occluders,
                    self.minimap_panel_rect(),
                ),
            );
            mount.handles = handles;
            self.optical
                .set_handles(handles.visible().next().map(|h| h.node));
        } else if mount.presentation.connection_preview.is_none() {
            self.optical.set_handles(None);
        }
        for node in mount
            .foreground_nodes
            .iter_mut()
            .chain(&mut mount.backdrop_nodes)
        {
            self.optical.paint_node(node);
        }
        mount.token = self.view.pending_frame.begin();
    }
    /// Completes the scene after the host has measured the mount plan. Measurements from a
    /// superseded mount are discarded, and the returned plan reflects the current view.
    pub fn finish_frame<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        mut mount: MountPlan,
        measurements: impl IntoIterator<Item = NodeMeasurement>,
    ) -> FramePlan {
        let mut out = FramePlan::default();
        let status = self.finish_core(source, &mut mount, measurements, &mut out);
        if status != FinishFrameStatus::Accepted {
            // Rebuild independently, even when a late completion names an older document.
            let mut detached = self.spatial_projection(source);
            if self.document == Some(source.document_key()) {
                detached.set_selection(source, self.view.selection.clone());
            }
            detached.set_viewport(self.viewport());
            detached.frame_rev = self.frame_rev.wrapping_sub(1);
            detached.set_viewport_size(self.viewport_size);
            detached.begin_frame_into(source, self.viewport_size, &mut mount);
            detached.finish_frame_into(source, &mut mount, &[], &mut out);
            out.frame_rev = self.frame_rev;
            out.mount_accepted = false;
            detached.exiting = Default::default();
            out.edge_plan.detach(detached.view());
        }
        out
    }
    /// Consume a current mount and refill the frame. On rejection the output is
    /// marked unaccepted and its previous buffers remain available for reuse.
    pub fn finish_frame_into<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        mount: &mut MountPlan,
        measurements: &[crate::NodeMeasurementRef<'_>],
        out: &mut FramePlan,
    ) -> FinishFrameStatus {
        self.finish_core(source, mount, measurements.iter().copied(), out)
    }
    /// Consume a current mount with owned [`NodeMeasurement`] entries and refill the frame
    /// with zero steady-state allocations. On rejection the output is marked unaccepted and its
    /// previous buffers remain available for reuse.
    pub fn finish_frame_measurements_into<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        mount: &mut MountPlan,
        measurements: &[NodeMeasurement],
        out: &mut FramePlan,
    ) -> FinishFrameStatus {
        self.finish_core(
            source,
            mount,
            measurements.iter().map(NodeMeasurement::as_ref),
            out,
        )
    }
    fn reject_mount(&mut self, status: FinishFrameStatus) -> FinishFrameStatus {
        self.protocol.stale_mounts_discarded =
            self.protocol.stale_mounts_discarded.saturating_add(1);
        status
    }
    fn finish_core<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        mount: &mut MountPlan,
        measurements: impl IntoIterator<Item = impl crate::scene::Measurement>,
        frame: &mut FramePlan,
    ) -> FinishFrameStatus {
        frame.mount_accepted = false;
        if self.view.pending_frame.0 != Some(mount.token) {
            return self.reject_mount(FinishFrameStatus::Superseded);
        }
        if mount.document != source.document_key()
            || self.document != Some(mount.document)
            || mount.revisions() != source.revisions()
        {
            return self.reject_mount(FinishFrameStatus::StaleSource);
        }
        self.sync(source);
        if self.view.pending_frame.0 != Some(mount.token)
            || mount.document != source.document_key()
            || mount.revisions() != source.revisions()
        {
            return self.reject_mount(FinishFrameStatus::InvalidatedDuringSync);
        }
        self.view.pending_frame.0 = None;
        // Native adornments are host-owned. A previous publication is the only
        // evidence that the pane actually supplies them.
        let had_adornments = self
            .hit_plan
            .as_ref()
            .map_or(&self.saved_hits, |p| &p.hits)
            .adornment_debug_rects()
            .next()
            .is_some();
        if self.hit_plan.as_ref().is_some_and(HitPlan::is_deferred) {
            self.recycle_input_plan();
        }
        if let Some(old) = self.hit_plan.take() {
            if !Arc::ptr_eq(&old.geometry, &frame.hit_plan.geometry)
                && self.buffers.geometry.len() < 2
            {
                self.buffers.geometry.push(old.geometry)
            }
            if !Arc::ptr_eq(&old.hits, &frame.hit_plan.hits) {
                self.recycle_hits(old.hits)
            }
        }
        let geometry = &mut frame.hit_plan.geometry;
        self.buffers.geometry.retain(|g| !Arc::ptr_eq(g, geometry));
        if Arc::get_mut(geometry).is_none() {
            self.buffers.retained_snapshot_fallbacks += 1;
            let pool = &mut self.buffers.geometry;
            let next = if let Some(i) = pool.iter_mut().position(|g| Arc::get_mut(g).is_some()) {
                pool.swap_remove(i)
            } else {
                self.buffers.geometry_pool_misses += 1;
                Arc::default()
            };
            let old = std::mem::replace(geometry, next);
            if pool.len() < 2 {
                pool.push(old)
            }
        } else {
            self.buffers.geometry_reuse_hits += 1
        }
        let old = std::mem::replace(&mut frame.hit_plan.hits, self.buffers.empty.clone());
        self.recycle_hits(old);
        let saved = std::mem::replace(&mut self.saved_hits, self.buffers.empty.clone());
        self.recycle_hits(saved);
        frame.measurement_delta.nodes.clear();
        frame.measurement_delta.ports.clear();
        frame.geometry_measured =
            self.view
                .flush_measurements(source, mount, measurements, &mut frame.measurement_delta);
        if frame.geometry_measured {
            self.text_surface = None;
            self.refresh_drop_preview(source)
        }
        if frame.geometry_measured || !frame.measurement_delta.is_empty() {
            self.presentation_rev = self.presentation_rev.wrapping_add(1)
        }
        self.exiting.rotate(&mut frame.edge_plan);
        let before = frame.edge_plan.arena_capacity();
        self.assemble_frame(source, mount, frame);
        self.buffers.arena_growths += u64::from(frame.edge_plan.arena_capacity() > before);
        self.paint_visuals(frame);
        self.overlays.clear();
        self.last_frame_rev = Some(frame.frame_rev);
        self.hit_stamp = Some(self.frame_hit_stamp());
        self.disarm_pointer_fallback();

        self.view.clear_drop_labels();
        self.awaiting_drop_label_publish = self.has_label_attach_drop();
        // An explicitly supplied tick may acknowledge a new backlog once. It must
        // never schedule itself when the host has disabled route work.
        self.deferred_notice = mount.route_budget.deferred && !self.deferred_routes;
        self.deferred_routes = mount.route_budget.deferred;
        self.awaiting_hit_publish = self.awaiting_drop_label_publish
            || !frame.edge_labels().is_empty()
            || !frame.offscreen_indicators().is_empty()
            || (had_adornments
                && frame
                    .foreground_nodes
                    .iter()
                    .chain(&frame.backdrop_nodes)
                    .any(|n| n.accepts_adornments()));
        if self.awaiting_drop_label_publish {
            // Clearing the previous hits must not invalidate this frame on the
            // next input. Publication advances the generation again.
            self.probed_labels = self.view.label_generation;
        }
        if let Some(HeldPointer::Adornment { node, .. }) = self.pointer
            && !frame
                .foreground_nodes
                .iter()
                .chain(&frame.backdrop_nodes)
                .any(|item| item.id == node && item.accepts_adornments())
        {
            self.cancel_gesture();
        }
        if self.last_frame_rev == Some(frame.frame_rev) {
            self.last_stats = Some(frame.stats);
            frame.hit_plan.native_indicators = self.native_indicators;
            self.hit_plan = Some(frame.hit_plan.clone());
        }
        frame.mount_accepted = true;
        self.presented_redraw = mount.redraw;
        FinishFrameStatus::Accepted
    }
    fn assemble_frame<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        mount: &mut MountPlan,
        frame: &mut FramePlan,
    ) {
        let reuse = mount.presentation_rev == self.presentation_rev
            && mount.scene_rev() == self.view.scene_rev()
            && mount.presentation.hovered_part == self.hovered_part()
            && mount.pointer_sample == self.last_sample.map(|(sample, _)| sample)
            && (mount.revisions.is_some() || (self.controller.is_idle() && self.pointer.is_none()));
        if !reuse {
            self.populate_presentation_into(source, &mut mount.presentation);
        }
        let profile = *self.profile();
        let minimap = self.minimap_projection(source, &mount.presentation, None);
        self.view.complete_frame(
            source,
            &source.policy(),
            &profile,
            mount,
            frame,
            reuse,
            minimap,
            &self.occluders,
        );
        frame.keyboard_focus_visible = self.keyboard_focus_visible;
        frame.hit_plan.frame_rev = frame.frame_rev;
        frame
            .hit_plan
            .set_brackets(&mut self.view, &frame.edge_plan);
    }

    pub(super) fn has_label_attach_drop(&self) -> bool {
        self.controller.active_drop().is_some_and(|(p, _)| {
            matches!(
                p.intent,
                crate::DropIntent::AttachToEdge {
                    label_slot: Some(_),
                    ..
                }
            )
        })
    }

    pub(super) fn awaiting_drop_label<S: GraphSource + ?Sized>(&self, source: &S) -> bool {
        self.awaiting_drop_label_publish
            || (self.view.drop_label_hits(source).is_none() && self.has_label_attach_drop())
    }

    pub(super) fn refresh_drop_preview<S: GraphSource + ?Sized>(&mut self, source: &S) {
        self.probed_labels = self.view.label_generation;
        let probe_dirty = std::mem::take(&mut self.drop_probe_dirty);
        // Measuring or advancing layout can change the slot with a stationary pointer.
        // Probe the layout animation only, even when a preview spring is in flight.
        if let Some((sample, panel)) = self
            .last_sample
            .filter(|_| self.controller.has_drop_preview())
        {
            let pointer_occluded =
                self.pointer_occluded(sample.view_pos, sample.viewport_size, panel);
            if pointer_occluded && self.controller.is_external_dragging() {
                self.refresh_occlusion();
                return;
            }
            // Keep a measured attachment pending while the next native publication
            // is outstanding. A release in this gap is rejected by dispatch.
            if !pointer_occluded && self.awaiting_drop_label(source) {
                return;
            }
            let layout = self.animated_hit_geometry(source);
            self.controller.on_pointer_move(
                source,
                &mut self.view,
                sample,
                &source.policy(),
                None,
                crate::interaction::GestureHits {
                    pointer_occluded,
                    layout: layout.as_deref(),
                    ..Default::default()
                },
            );
            if let Some(slot) = self.preview_slot
                && self.controller.active_drop().is_none_or(|(preview, _)| {
                    !slot.same_slot(preview)
                        || (probe_dirty && slot.target_rect != preview.target_rect)
                })
            {
                self.preview_slot = None;
                self.clear_drag_preview_overrides(true);
            }
        }
    }

    /// Replaces persistent host HUD bounds, which survive frame and document changes.
    pub fn set_occluders(&mut self, rects: &[ViewRect]) -> bool {
        if self.occluders.as_ref() == rects {
            return false;
        }
        self.occluder_rev = self.occluder_rev.wrapping_add(1);
        self.occluders = rects.into();
        if let Some(plan) = &mut self.hit_plan {
            plan.occluders.clone_from(&self.occluders);
            plan.clip_changed = true;
        }
        self.refresh_occlusion();
        true
    }

    pub(super) fn refresh_occlusion(&mut self) {
        self.mark_redraw();
        self.presentation_rev = self.presentation_rev.wrapping_add(1);
        if self.last_sample.is_some_and(|(sample, panel)| {
            self.pointer_occluded(sample.view_pos, sample.viewport_size, panel)
        }) {
            self.awaiting_drop_label_publish = false;
            self.controller.on_pointer_leave();
            self.controller.clear_occluded_targets();
            self.preview_slot = None;
            self.clear_drag_preview_overrides(true);
            if self.controller.is_external_dragging() {
                self.last_sample = None;
                self.controller.pause_external_drag(None);
            }
            self.refresh_optical();
        }
    }

    #[must_use]
    pub fn occluders(&self) -> &[ViewRect] {
        &self.occluders
    }

    pub(super) fn occluded(&self, point: ViewPoint) -> bool {
        self.occluders.iter().any(|rect| rect.contains_point(point))
    }

    /// Overrides the minimap without changing scene settings. Pass `Some(Some(rect))` to
    /// force a panel, `Some(None)` to hide it, or `None` to restore scene placement.
    /// Inner padding defaults to 8 logical pixels. The override persists until replaced.
    pub fn set_minimap_override(
        &mut self,
        panel: Option<Option<ViewRect>>,
        inner_padding_px: Option<f32>,
    ) {
        let _ = self.apply_minimap_override(panel, inner_padding_px);
    }

    fn apply_minimap_override(
        &mut self,
        panel: Option<Option<ViewRect>>,
        inner_padding_px: Option<f32>,
    ) -> bool {
        let panel = panel.map(|p| p.filter(|r| r.is_positive_finite()));
        let padding = inner_padding_px
            .filter(|p| p.is_finite())
            .unwrap_or(8.0)
            .max(0.0);
        if (self.minimap_override, self.minimap_padding_px) == (panel, padding) {
            return false;
        }
        self.occluder_rev = self.occluder_rev.wrapping_add(1);
        self.minimap_override = panel;
        self.minimap_padding_px = padding;
        // A changed panel invalidates a captured projection, but not pending node measurements.
        if self.frozen_minimap().is_some() {
            self.cancel_gesture();
        }
        if let Some(plan) = self.hit_plan.take() {
            self.saved_hits = plan.hits;
        }
        self.last_frame_rev = None;
        self.refresh_occlusion();
        true
    }

    /// Forces the minimap panel hidden via override without changing scene settings.
    /// Returns `true` when the override changed.
    pub fn hide_minimap_override(&mut self) -> bool {
        self.apply_minimap_override(Some(None), None)
    }

    /// Clears any minimap panel override and restores scene-driven minimap placement.
    /// Returns `true` when the override changed.
    pub fn clear_minimap_override(&mut self) -> bool {
        self.apply_minimap_override(None, None)
    }

    /// Resolves and applies the minimap panel override for `viewport`, `placement`, and `style`.
    ///
    /// Unset size, minimum viewport, and insets fall back to [`crate::SceneSettings`]. Replacing
    /// the override cancels a captured minimap projection, so visible-to-visible panel changes are
    /// deferred while a minimap drag is in progress, while hiding or collapsing the panel is always
    /// honored immediately.
    pub fn sync_minimap_override<C>(
        &mut self,
        viewport: ViewSize,
        placement: MiniMapPlacement,
        style: &crate::paint::MiniMapStyle<C>,
    ) {
        let scene = self.profile().scene;
        let insets = style.insets.or(scene.minimap_insets).or_else(|| {
            scene
                .minimap_margin_px
                .is_finite()
                .then(|| crate::ViewInsets::all(scene.minimap_margin_px))
        });
        let panel = insets.and_then(|insets| {
            crate::resolve_minimap_panel_rect(
                viewport,
                placement,
                style.size.unwrap_or(scene.minimap_size),
                style.min_viewport.unwrap_or(scene.minimap_min_viewport),
                insets,
            )
        });
        if panel.is_some() && self.minimap_panel_rect().is_some() && self.is_minimap_dragging() {
            return;
        }
        self.set_minimap_override(Some(panel), Some(style.inner_padding_px));
    }

    #[must_use]
    pub fn minimap_panel_rect(&self) -> Option<ViewRect> {
        self.resolve_minimap_panel(self.viewport_size, None)
    }

    pub(super) fn resolve_minimap_panel(
        &self,
        size: ViewSize,
        legacy_panel: Option<ViewRect>,
    ) -> Option<ViewRect> {
        self.minimap_override.unwrap_or_else(|| {
            self.frozen_minimap()
                .map(|p| p.panel_rect)
                .or_else(|| legacy_panel.filter(|r| r.is_positive_finite()))
                .or_else(|| crate::scene::minimap_panel(size, self.profile().scene))
        })
    }

    pub(super) fn pointer_occluded(
        &self,
        pos: ViewPoint,
        size: ViewSize,
        panel: Option<ViewRect>,
    ) -> bool {
        self.occluded(pos)
            || self.over_occluder
            || self.over_overlay
            || self
                .overlays
                .iter()
                .any(|overlay| overlay.bounds.contains_point(pos))
            || self
                .hit_plan
                .as_ref()
                .is_some_and(|plan| plan.overlay_at(pos).is_some())
            || self
                .resolve_minimap_panel(size, panel)
                .is_some_and(|r| r.contains_point(pos))
    }

    /// Registers a native overlay for canvas hit testing until the next completed frame. Use the
    /// current frame's node bounds as the owner to bridge the gap from a card to its toolbar.
    pub fn register_overlay(
        &mut self,
        id: OverlayId,
        bounds: ViewRect,
        owner: Option<(NodeId, ViewRect)>,
    ) {
        self.register_overlay_with_owner(id, bounds, OverlayOwner::from(owner));
    }

    /// Registers a native overlay owned by an authored edge until the next completed frame,
    /// retaining `hovered_edge` and `hovered_edge_midpoint` while the pointer hovers the overlay.
    pub fn register_edge_overlay(&mut self, id: OverlayId, bounds: ViewRect, edge: EdgeId) {
        self.register_overlay_with_owner(id, bounds, OverlayOwner::Edge(edge));
    }

    /// Registers a native overlay with an explicit [`OverlayOwner`] until the next completed frame.
    pub fn register_overlay_with_owner(
        &mut self,
        id: OverlayId,
        bounds: ViewRect,
        owner: OverlayOwner,
    ) {
        self.overlays.retain(|overlay| overlay.id != id);
        if bounds.is_positive_finite() {
            self.overlays
                .push(OverlayRegistration { id, bounds, owner });
        }
        if let Some(plan) = &mut self.hit_plan {
            plan.register_overlay_with_owner(id, bounds, owner);
        }
        if self.controller.has_drop_preview()
            || self.controller.hovered_structural_branch().is_some()
        {
            self.refresh_occlusion();
        }
    }

    pub(super) fn frame_hit_stamp(&self) -> super::FrameHitStamp {
        super::FrameHitStamp {
            pane: self.pane_id(),
            document: self.document,
            revisions: self.synced_revisions,
            scene: self.view.scene_rev(),
            layout_generation: self.layout_generation,
            viewport: self.view.viewport(),
            size: self.viewport_size,
            safe_insets: self.controller.profile.camera.safe_insets.sanitized(),
            editing_node: self.editing_node(),
            presentation_active: !self.controller.is_idle()
                && !self.controller.is_pending_edge_label(),
        }
    }

    fn publication_plan(&mut self, frame: &FramePlan) -> Option<&mut HitPlan> {
        if self.last_frame_rev != Some(frame.frame_rev)
            || self.hit_stamp != Some(self.frame_hit_stamp())
        {
            return None;
        }
        self.hit_plan
            .as_mut()
            .filter(|plan| plan.same_frame(&frame.hit_plan))
    }

    /// Atomically replace the native hit regions of the most recent completed frame.
    pub fn publish_frame_hits(&mut self, frame: &mut FramePlan, mut hits: FrameHits) -> bool {
        self.publish_frame_hits_reusing(frame, &mut hits) == PublishHitsOutcome::Published
    }
    fn recycle_hits(&mut self, hits: Arc<FrameHits>) {
        if !Arc::ptr_eq(&hits, &self.buffers.empty)
            && !self.buffers.native.iter().any(|h| Arc::ptr_eq(h, &hits))
        {
            let pool = &mut self.buffers.native;
            if pool.len() < 2 {
                pool.push(hits)
            } else if let Some(pinned) = pool.iter_mut().find(|h| Arc::strong_count(h) > 1) {
                *pinned = hits;
            }
        }
    }
    pub fn take_frame_hits_scratch(&mut self) -> FrameHits {
        let mut scratch = FrameHits::default();
        if let Some(h) = self.buffers.native.iter_mut().find_map(Arc::get_mut) {
            std::mem::swap(h, &mut scratch)
        }
        scratch.clear();
        scratch
    }
    /// Publish native regions and return an empty reusable buffer through `hits`.
    /// Rejection never consumes the caller’s buffers.
    pub fn publish_frame_hits_reusing(
        &mut self,
        frame: &mut FramePlan,
        hits: &mut FrameHits,
    ) -> PublishHitsOutcome {
        if !frame.mount_accepted || self.last_frame_rev != Some(frame.frame_rev) {
            return PublishHitsOutcome::RejectedSuperseded;
        }
        if self.publication_plan(frame).is_none() {
            return PublishHitsOutcome::RejectedStaleFrame;
        }
        if self.native_indicators || hits.has_indicator_overrides() {
            hits.use_native_indicators();
        }
        hits.validate_owners(frame);
        let lost_press = match self.pointer {
            Some(HeldPointer::Adornment { node, slot, .. }) => !hits.has_adornment(node, slot),
            Some(HeldPointer::Click { part, start, .. }) => {
                !self.controller.is_dragging_edge_label() && !hits.retains_part(part, start)
            }
            Some(HeldPointer::RightClickOrPan { part, start, .. }) => {
                !hits.retains_part(part, start.view_pos)
            }
            _ => false,
        };
        let lost_hover = self.last_sample.is_some_and(|(sample, _)| {
            frame
                .presentation
                .hovered_part
                .is_some_and(|part| !hits.retains_part(part, sample.view_pos))
        });
        if lost_press {
            self.cancel_gesture();
            self.mark_redraw();
        }
        if self.publication_plan(frame).is_none() {
            return PublishHitsOutcome::RejectedSuperseded;
        }
        let pool = &mut self.buffers.native;
        let mut next = if let Some(i) = pool.iter_mut().position(|v| Arc::get_mut(v).is_some()) {
            pool.swap_remove(i)
        } else {
            self.buffers.native_hits_pool_misses += 1;
            Arc::default()
        };
        let Some(slot) = Arc::get_mut(&mut next) else {
            return PublishHitsOutcome::BuffersBusy;
        };
        if lost_hover {
            hits.remove_hover_overlays(frame);
        }
        self.native_indicators |= hits.has_indicator_overrides();
        std::mem::swap(slot, hits);
        hits.clear();
        let plan = self.hit_plan.as_mut().expect("checked publication");
        plan.native_indicators = self.native_indicators;
        let old = std::mem::replace(&mut plan.hits, next);
        frame.hit_plan.clone_from(plan);
        self.recycle_hits(old);
        self.view.set_drop_labels(
            &frame.hit_plan.hits,
            self.synced_revisions,
            self.profile().scene.include_unlabeled_edge_labels,
        );
        self.awaiting_hit_publish = false;
        self.awaiting_drop_label_publish = false;
        if lost_hover {
            self.mark_redraw();
            self.controller.on_pointer_leave();
            self.refresh_optical();
            frame.presentation.hovered_part = None;
            frame.presentation.hovered_target = crate::HitTarget::Background;
            frame.presentation.hovered_node = None;
            frame.presentation.hovered_edge = None;
            frame.presentation.hovered_adornment = None;
            frame.hovered_node_rect = None;
            frame.hovered_edge_midpoint = None;
            frame.hovered_edge_tangent = None;
        }
        PublishHitsOutcome::Published
    }
    pub fn register_edge_label_bounds(&mut self, edge: EdgeId, bounds: ViewRect) {
        self.register_edge_label_bounds_at(edge, 0, bounds);
    }

    pub fn register_edge_label_bounds_at(&mut self, edge: EdgeId, index: usize, bounds: ViewRect) {
        self.record_label_hit(edge, index, Some(bounds));
    }

    pub fn suppress_edge_label_hit(&mut self, edge: EdgeId) {
        self.suppress_edge_label_hit_at(edge, 0);
    }

    pub fn suppress_edge_label_hit_at(&mut self, edge: EdgeId, index: usize) {
        self.record_label_hit(edge, index, None);
    }

    #[must_use]
    pub fn edge_label_bounds(&self, edge: EdgeId) -> Option<ViewRect> {
        self.edge_label_bounds_at(edge, 0)
    }

    #[must_use]
    pub fn edge_label_bounds_at(&self, edge: EdgeId, index: usize) -> Option<ViewRect> {
        if self.hit_stamp != Some(self.frame_hit_stamp()) {
            return None;
        }
        self.hit_plan
            .as_ref()
            .map_or(&self.saved_hits, |p| &p.hits)
            .bounds(edge, index)
    }

    fn record_label_hit(&mut self, edge: EdgeId, index: usize, bounds: Option<ViewRect>) {
        let include_empty = self.profile().scene.include_unlabeled_edge_labels;
        let stamp = self.frame_hit_stamp();
        if self
            .hit_plan
            .as_ref()
            .filter(|_| self.hit_stamp == Some(stamp))
            .map_or_else(
                || !self.view.has_label_slot(edge, index, include_empty),
                |plan| !plan.has_label_slot(edge, index),
            )
        {
            return;
        }
        self.view.clear_drop_labels();
        let hits = self
            .hit_plan
            .as_mut()
            .map_or(&mut self.saved_hits, |plan| &mut plan.hits);
        if self.hit_stamp != Some(stamp) {
            *hits = Arc::default();
            self.hit_stamp = Some(stamp);
        }
        Arc::make_mut(hits).push_label(edge, index, bounds);
        self.view
            .set_drop_labels(hits, self.synced_revisions, include_empty);
        self.awaiting_drop_label_publish = false;
    }

    /// The latest hit plan, if the scene has not been invalidated since it was built.
    #[must_use]
    pub fn hit_plan(&self) -> Option<&HitPlan> {
        self.hit_plan.as_ref()
    }

    pub(super) fn recycle_input_plan(&mut self) {
        if let Some(mut plan) = self.hit_plan.take() {
            self.saved_hits = self.buffers.empty.clone();
            std::mem::swap(&mut self.saved_hits, &mut plan.hits);
            if plan.is_deferred() {
                self.buffers.input_plan = Some(plan);
            }
        }
    }

    pub(super) fn ensure_hit_plan<S: GraphSource + ?Sized>(&mut self, source: &S) {
        if self.hit_plan.as_ref().is_some_and(|p| p.clip_changed) {
            self.recycle_input_plan();
        }
        if self.hit_plan.is_none() {
            let profile = *self.profile();
            let mut plan = self.buffers.input_plan.take().unwrap_or_default();
            let mut presentation = plan.take_presentation();
            self.populate_presentation_into(source, &mut presentation);
            let minimap = self.minimap_panel_rect();
            self.view.rebuild_hit_plan_into(
                source,
                &profile,
                self.layout_options(self.viewport_size),
                presentation,
                minimap,
                &self.occluders,
                &mut plan,
                self.buffers.input_geometry.get_or_insert_with(Box::default),
            );
            plan.native_indicators = self.native_indicators;
            plan.frame_rev = self.frame_rev;
            if let Some(nodes) = plan.live_node_overrides(source.document_key()) {
                let area = ViewRect::new(ViewPoint::default(), self.viewport_size)
                    .to_canvas_rect(self.viewport());
                let brackets = self.buffers.brackets.get_or_insert_with(Box::default);
                brackets.clear();
                self.view.summary_brackets(nodes, area, brackets);
                plan.set_brackets(&mut self.view, brackets);
            }

            if self.hit_stamp == Some(self.frame_hit_stamp()) {
                plan.hits = std::mem::replace(&mut self.saved_hits, self.buffers.empty.clone());
                plan.revalidate_adornments(&self.view);
            } else {
                self.saved_hits = self.buffers.empty.clone();
                self.hit_stamp = None;
            }
            for overlay in &self.overlays {
                let valid = match overlay.owner {
                    OverlayOwner::None => true,
                    OverlayOwner::Node(node, _) => self.view.is_node_effectively_visible(node),
                    OverlayOwner::Edge(edge) => source.edge(edge).is_some_and(|e| {
                        !e.hidden && self.view.resolve_effective_edge_endpoints(&e).is_some()
                    }),
                };
                if valid {
                    plan.register_overlay_with_owner(overlay.id, overlay.bounds, overlay.owner);
                }
            }
            self.hit_plan = Some(plan);
        }
    }

    pub(super) fn input_hit<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        pos: ViewPoint,
        ctx: InputContext,
    ) -> (CanvasPart, Option<NodeId>, Option<EdgeId>) {
        self.ensure_hit_plan(source);
        let Some(plan) = &self.hit_plan else {
            return (CanvasPart::Canvas, None, None);
        };
        let minimap = self.resolve_minimap_panel(self.viewport_size, ctx.minimap_rect);
        let part = if ctx.over_occluder || self.occluded(pos) {
            CanvasPart::Occluder
        } else if let Some(overlay) = ctx
            .over_overlay
            .or_else(|| plan.overlay_at(pos).map(|(id, _)| id))
        {
            CanvasPart::Overlay(overlay)
        } else if minimap.is_some_and(|rect| rect.contains_point(pos)) {
            CanvasPart::MiniMap
        } else {
            plan.pick_with_minimap(&self.view, source, pos, false, &mut self.buffers.chrome)
                .part
        };
        let target = part.target();
        (
            part,
            plan.hover_owner(source, pos, target),
            plan.hover_edge_owner(&self.view, source, pos, target),
        )
    }

    fn frozen_minimap(&self) -> Option<MiniMapProjection> {
        if let Some(HeldPointer::MiniMap(projection)) = self.pointer {
            Some(projection)
        } else {
            None
        }
    }

    pub(super) fn minimap_projection<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        presentation: &crate::InteractionPresentation,
        panel: Option<ViewRect>,
    ) -> Option<MiniMapProjection> {
        if let Some(frozen) = self.frozen_minimap() {
            return Some(frozen);
        }
        let rect = self.resolve_minimap_panel(self.viewport_size, panel)?;
        self.view.project_minimap(
            source,
            self.viewport_size,
            presentation,
            rect,
            self.minimap_padding_px,
        )
    }
}

#[test]
fn gesture_snapshot_tracks_layout_samples() {
    let mut g: crate::Graph = crate::Graph::new();
    let a = g.add_node(crate::Node::new("root", crate::CanvasPoint::default(), ()));
    let mut s = crate::GraphStore::new(g);
    let mut e = crate::CanvasEngine::default();
    e.sync(&s);
    let before = e.capture_layout_snapshot(&s);
    e.command(
        &mut s,
        vec![crate::GraphChange::MoveNodes(vec![(
            a,
            crate::CanvasPoint::new(120., 200.),
        )])],
    );
    assert!(e.animate_layout_from(&before, &s));
    let first = e.animated_hit_geometry(&s).unwrap();
    assert!(std::sync::Arc::ptr_eq(
        &first,
        &e.animated_hit_geometry(&s).unwrap()
    ));
    e.tick(&s, 0.01);
    let next = e.animated_hit_geometry(&s).unwrap();
    assert_ne!(first.nodes, next.nodes);
}
