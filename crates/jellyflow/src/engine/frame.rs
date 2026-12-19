use crate::{
    FramePlan, GraphSource, HitPlan, HitTarget, InputContext, MiniMapProjection, MountPlan, NodeId,
    NodeMeasurement, OverlayId, ViewPoint, ViewRect, ViewSize,
};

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
        self.pending_frame = Some(self.frame_rev);
        self.mount(source, viewport_size)
    }

    fn mount<S: GraphSource + ?Sized>(&mut self, source: &S, viewport_size: ViewSize) -> MountPlan {
        let options = self.profile().scene.layout_options(viewport_size);
        let presentation = self.presentation(source);
        self.view.mount_plan(
            source,
            &source.policy(),
            options,
            self.frame_rev,
            presentation,
        )
    }

    /// Completes the scene after the host has measured the mount plan. Measurements from a
    /// superseded mount are discarded, and the returned plan reflects the current view.
    pub fn finish_frame<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        mount: MountPlan,
        measurements: impl IntoIterator<Item = NodeMeasurement>,
    ) -> FramePlan {
        self.sync(source);
        let mount = if self.pending_frame == Some(mount.frame_rev())
            && mount.document() == source.source_id()
            && mount.revisions() == source.revisions()
        {
            self.pending_frame = None;
            if self.view.flush_measurements(source, &mount, measurements) {
                self.refresh_drop_preview(source);
            }
            mount
        } else {
            self.mount(source, self.viewport_size)
        };
        let presentation = self.presentation(source);
        let profile = *self.profile();
        let frozen = self.frozen_minimap();
        let mut frame = self.view.complete_frame(
            source,
            &source.policy(),
            &profile,
            mount,
            presentation,
            frozen,
        );
        frame.hit_plan.occluders.clone_from(&self.occluders);
        self.overlays.clear();
        self.hit_plan = Some(frame.hit_plan.clone());
        frame
    }

    pub(super) fn refresh_drop_preview<S: GraphSource + ?Sized>(&mut self, source: &S) {
        if let Some(sample) = self
            .last_sample
            .filter(|_| self.controller.has_drop_preview())
        {
            let layout = self.animated_hit_geometry(source);
            self.controller.on_pointer_move(
                source,
                &mut self.view,
                sample,
                &source.policy(),
                None,
                crate::interaction::GestureHits {
                    layout: layout.as_ref(),
                    ..Default::default()
                },
            );
        }
    }

    /// Replaces persistent host HUD bounds, which survive frame and document changes.
    pub fn set_occluders(&mut self, rects: Vec<ViewRect>) {
        if self.occluders == rects {
            return;
        }
        self.occluders = rects;
        if let Some(plan) = &mut self.hit_plan {
            plan.occluders.clone_from(&self.occluders);
        }
        if self
            .last_sample
            .is_some_and(|sample| self.occluded(sample.view_pos))
        {
            self.controller.on_pointer_leave();
            if self.controller.is_external_dragging() {
                self.last_sample = None;
                self.controller.pause_external_drag(None);
            }
        }
    }

    #[must_use]
    pub fn occluders(&self) -> &[ViewRect] {
        &self.occluders
    }

    pub(super) fn occluded(&self, point: ViewPoint) -> bool {
        self.occluders.iter().any(|rect| rect.contains_point(point))
    }

    #[must_use]
    pub fn minimap_panel_rect(&self) -> Option<ViewRect> {
        self.frozen_minimap()
            .map(|p| p.panel_rect)
            .or_else(|| self.hit_plan.as_ref().and_then(HitPlan::minimap_panel_rect))
            .or_else(|| crate::scene::minimap_panel(self.viewport_size, self.profile().scene))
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
            let frozen = self.frozen_minimap();
            let mut plan = self.view.rebuild_hit_plan(
                source,
                &source.policy(),
                &profile,
                self.viewport_size,
                &presentation,
                frozen,
            );
            plan.occluders.clone_from(&self.occluders);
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
    ) -> (HitTarget, Option<NodeId>) {
        self.ensure_hit_plan(source);
        let Some(plan) = &self.hit_plan else {
            return (HitTarget::Background, None);
        };
        let minimap = ctx.minimap_rect.filter(|rect| rect.is_positive_finite());
        let hit = if self.occluded(pos) {
            HitTarget::Overlay(OverlayId::OCCLUDER)
        } else if minimap.is_some_and(|rect| rect.contains_point(pos)) {
            HitTarget::MiniMap
        } else if let Some(overlay) = ctx.over_overlay {
            HitTarget::Overlay(overlay)
        } else {
            plan.pick_with_minimap(&self.view, source, pos, minimap.is_none())
        };
        (hit, plan.hover_owner(source, pos, hit))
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
        viewport_size: ViewSize,
        panel: Option<ViewRect>,
    ) -> Option<MiniMapProjection> {
        let scene = self.profile().scene;
        let rect = panel.or_else(|| crate::scene::minimap_panel(viewport_size, scene))?;
        let presentation = self.presentation(source);
        self.view
            .project_minimap(source, viewport_size, &presentation, rect)
    }
}
