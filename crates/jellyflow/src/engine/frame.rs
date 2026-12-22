use crate::{
    CanvasPart, EdgeId, FrameHits, FramePlan, GraphSource, HitPlan, InputContext,
    MiniMapProjection, MountPlan, NodeId, NodeMeasurement, OverlayId, ViewPoint, ViewRect,
    ViewSize,
};
use std::sync::Arc;

use super::{CanvasEngine, HeldPointer};

#[derive(Debug, Clone, Copy)]
pub(super) struct OverlayRegistration {
    id: OverlayId,
    bounds: ViewRect,
    owner: Option<(NodeId, ViewRect)>,
}

impl CanvasEngine {
    /// Plans the nodes to mount and measure for the current document and viewport.
    pub fn begin_frame<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        viewport_size: ViewSize,
    ) -> MountPlan {
        self.sync(source);
        self.set_viewport_size(viewport_size);
        self.frame_rev = self.frame_rev.wrapping_add(1);
        self.last_frame_rev = None;
        self.refresh_emphasis(source);
        let mut mount = self.mount(source, viewport_size);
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
                &source.policy(),
                self.profile(),
                &layout,
                &mount.presentation,
            );
            self.optical.set_handles(handles.first().map(|h| h.node));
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
        self.pending_frame.0 = Some(mount.token.clone());
        mount
    }

    fn mount<S: GraphSource + ?Sized>(&mut self, source: &S, viewport_size: ViewSize) -> MountPlan {
        let options = self.layout_options(viewport_size);
        let presentation = self.presentation(source);
        let mut plan = self.view.mount_plan(
            source,
            &source.policy(),
            options,
            self.frame_rev,
            presentation,
        );
        plan.presentation_rev = self.presentation_rev;
        plan.pointer_sample = self.last_sample.map(|(sample, _)| sample);
        self.last_lod = Some(plan.lod);
        plan
    }

    /// Completes the scene after the host has measured the mount plan. Measurements from a
    /// superseded mount are discarded, and the returned plan reflects the current view.
    pub fn finish_frame<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        mount: MountPlan,
        measurements: impl IntoIterator<Item = NodeMeasurement>,
    ) -> FramePlan {
        // A late completion must not sync an older source into the published scene.
        if !self
            .pending_frame
            .0
            .as_ref()
            .is_some_and(|token| Arc::ptr_eq(token, &mount.token))
            || mount.document != source.document_key()
            || self.document != Some(mount.document)
            || mount.revisions() != source.revisions()
        {
            let mut detached = self.clone();
            detached.sync(source);
            let mount = detached.mount(source, detached.viewport_size);
            return detached.assemble_frame(source, mount);
        }
        self.sync(source);
        let current = self.pending_frame.0.is_some();
        let mut geometry_measured = false;
        let mut measurement_delta = crate::MeasurementDelta::default();
        let mount = if current {
            self.pending_frame.0 = None;
            (geometry_measured, measurement_delta) =
                self.view.flush_measurements(source, &mount, measurements);
            if geometry_measured {
                self.text_surface = None;
                self.refresh_drop_preview(source);
            }
            mount
        } else {
            self.mount(source, self.viewport_size)
        };
        if geometry_measured || !measurement_delta.is_empty() {
            self.presentation_rev = self.presentation_rev.wrapping_add(1);
        }
        let mut frame = self.assemble_frame(source, mount);
        frame.measurement_delta = measurement_delta;
        frame.geometry_measured = geometry_measured;
        if !current {
            return frame;
        }
        self.paint_visuals(&mut frame);
        self.overlays.clear();
        self.last_frame_rev = Some(frame.frame_rev);
        self.hit_stamp = Some(self.frame_hit_stamp());
        self.saved_hits = Arc::default();
        self.view.clear_drop_labels();
        self.awaiting_drop_label_publish = self.awaiting_drop_label(source);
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
            self.hit_plan = Some(frame.hit_plan.clone());
        }
        frame
    }

    fn assemble_frame<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        mut mount: MountPlan,
    ) -> FramePlan {
        let reuse = mount.presentation_rev == self.presentation_rev
            && mount.scene_rev() == self.view.scene_rev()
            && mount.presentation.hovered_part == self.hovered_part()
            && mount.pointer_sample == self.last_sample.map(|(sample, _)| sample)
            && (mount.revisions.is_some() || (self.controller.is_idle() && self.pointer.is_none()));
        if !reuse {
            mount.presentation = self.presentation(source);
        }
        let profile = *self.profile();
        let minimap = self.minimap_projection(source, &mount.presentation, None);
        let mut frame =
            self.view
                .complete_frame(source, &source.policy(), &profile, mount, reuse, minimap);
        frame.keyboard_focus_visible = self.keyboard_focus_visible;
        frame.hit_plan.frame_rev = frame.frame_rev;
        frame
            .hit_plan
            .set_brackets(&mut self.view, &frame.edge_plan.summary_brackets);
        frame.hit_plan.occluders.clone_from(&self.occluders);
        frame
    }

    pub(super) fn awaiting_drop_label<S: GraphSource + ?Sized>(&self, source: &S) -> bool {
        self.awaiting_drop_label_publish
            || self.view.drop_label_hits(source).is_none()
                && self.controller.active_drop().is_some_and(|(p, _)| {
                    matches!(
                        p.intent,
                        crate::DropIntent::AttachToEdge {
                            label_slot: Some(_),
                            ..
                        }
                    )
                })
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
                    layout: layout.as_ref(),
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
    pub fn set_occluders(&mut self, rects: Vec<ViewRect>) {
        if self.occluders == rects {
            return;
        }
        self.occluder_rev = self.occluder_rev.wrapping_add(1);
        self.occluders = rects;
        if let Some(plan) = &mut self.hit_plan {
            plan.occluders.clone_from(&self.occluders);
        }
        self.refresh_occlusion();
    }

    pub(super) fn refresh_occlusion(&mut self) {
        self.presentation_rev = self.presentation_rev.wrapping_add(1);
        if self.last_sample.is_some_and(|(sample, panel)| {
            self.pointer_occluded(sample.view_pos, sample.viewport_size, panel)
        }) {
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
        let panel = panel.map(|p| p.filter(|r| r.is_positive_finite()));
        let padding = inner_padding_px
            .filter(|p| p.is_finite())
            .unwrap_or(8.0)
            .max(0.0);
        if (self.minimap_override, self.minimap_padding_px) == (panel, padding) {
            return;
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
        self.overlays.retain(|overlay| overlay.id != id);
        if bounds.is_positive_finite() {
            self.overlays
                .push(OverlayRegistration { id, bounds, owner });
        }
        if let Some(plan) = &mut self.hit_plan {
            plan.register_overlay(id, bounds, owner);
        }
        if self.controller.has_drop_preview()
            || self.controller.hovered_structural_branch().is_some()
        {
            self.refresh_occlusion();
        }
    }

    fn frame_hit_stamp(&self) -> super::FrameHitStamp {
        super::FrameHitStamp {
            document: self.document,
            revisions: self.synced_revisions,
            scene: self.view.scene_rev(),
            viewport: self.view.viewport(),
            size: self.viewport_size,
            editing_node: self.editing_node(),
            presentation_active: (!self.controller.is_idle()
                && !self.controller.is_pending_edge_label())
                || self.is_layout_animating(),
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
        hits.validate_owners(frame);
        let lost_press = match self.pointer {
            Some(HeldPointer::Adornment { node, slot, .. }) => !hits.has_adornment(node, slot),
            Some(HeldPointer::Click { part, start, .. }) => {
                !self.controller.is_dragging_edge_label() && !hits.retains_part(part, start)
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
            if self.publication_plan(frame).is_none() {
                return false;
            }
            // Cancelling a preview can invalidate the frame. Recheck before publishing.
            self.cancel_gesture();
        }
        let Some(plan) = self.publication_plan(frame) else {
            return false;
        };
        plan.hits = Arc::new(hits);
        frame.hit_plan = plan.clone();
        self.view.set_drop_labels(
            &frame.hit_plan.hits,
            self.synced_revisions,
            self.profile().scene.include_unlabeled_edge_labels,
        );
        self.awaiting_drop_label_publish = false;
        if lost_hover {
            self.controller.on_pointer_leave();
            self.refresh_optical();
            frame.presentation.hovered_part = None;
            frame.presentation.hovered_target = crate::HitTarget::Background;
            frame.presentation.hovered_node = None;
            frame.presentation.hovered_edge = None;
            frame.presentation.hovered_adornment = None;
            frame.hovered_node_rect = None;
            frame.hovered_edge_midpoint = None;
        }
        true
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

    pub(super) fn ensure_hit_plan<S: GraphSource + ?Sized>(&mut self, source: &S) {
        if self.hit_plan.is_none() {
            let profile = *self.profile();
            let presentation = self.presentation(source);
            let minimap = self.minimap_panel_rect();
            let mut plan = self.view.rebuild_hit_plan(
                source,
                &source.policy(),
                &profile,
                self.layout_options(self.viewport_size),
                &presentation,
                minimap,
            );
            plan.frame_rev = self.frame_rev;
            if let Some(nodes) = plan.live_node_overrides(source.document_key()) {
                let area = ViewRect::new(ViewPoint::default(), self.viewport_size)
                    .to_canvas_rect(self.viewport());
                let brackets = self.view.summary_brackets(nodes, area);
                plan.set_brackets(&mut self.view, &brackets);
            }
            plan.occluders.clone_from(&self.occluders);
            if self.hit_stamp == Some(self.frame_hit_stamp()) {
                plan.hits = std::mem::take(&mut self.saved_hits);
                plan.revalidate_adornments(&self.view);
            } else {
                self.saved_hits = Arc::default();
                self.hit_stamp = None;
            }
            for overlay in &self.overlays {
                let owner = overlay
                    .owner
                    .filter(|(node, _)| self.view.is_node_effectively_visible(*node));
                if overlay.owner.is_none() || owner.is_some() {
                    plan.register_overlay(overlay.id, overlay.bounds, owner);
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
    ) -> (CanvasPart, Option<NodeId>) {
        self.ensure_hit_plan(source);
        let Some(plan) = &self.hit_plan else {
            return (CanvasPart::Canvas, None);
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
            plan.pick_with_minimap(&self.view, source, pos, false).part
        };
        (part, plan.hover_owner(source, pos, part.target()))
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
