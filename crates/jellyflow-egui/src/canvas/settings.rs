use super::*;
use jellyflow::{SvgExportCallbacks, SvgExportOptions};

impl FlowCanvasState {
    #[must_use]
    pub fn with_host_reduce_motion(mut self, value: bool) -> Self {
        self.set_host_reduce_motion(value);
        self
    }

    pub fn set_host_reduce_motion(&mut self, value: bool) {
        self.mutate_engine(|state| {
            if state.engine.host_reduce_motion() != value {
                let effects = state.engine.set_host_reduce_motion_with_effects(value);
                state.queue_effects(effects);
            }
        });
    }

    #[must_use]
    pub fn is_camera_active(&self) -> bool {
        self.engine.is_camera_active()
    }

    #[must_use]
    pub fn is_viewport_settling(&self) -> bool {
        self.engine.is_viewport_settling()
    }

    #[must_use]
    pub fn is_layout_transition_active(&self) -> bool {
        self.engine.is_layout_transition_active()
    }

    #[must_use]
    pub fn is_drag_preview_animating(&self) -> bool {
        self.engine.is_drag_preview_animating()
    }

    #[must_use]
    pub fn is_motion_disabled(&self) -> bool {
        self.engine.is_motion_disabled()
    }

    #[must_use]
    pub fn host_reduce_motion(&self) -> bool {
        self.engine.host_reduce_motion()
    }

    pub fn set_scene_settings(&mut self, value: jellyflow::SceneSettings) {
        self.mutate_engine(|state| state.engine.set_scene_settings(value))
    }

    pub fn set_zoom_range(&mut self, value: jellyflow::ZoomRange) -> bool {
        self.mutate_engine(|state| state.engine.set_zoom_range(value))
    }

    pub fn set_camera_constraints(&mut self, value: jellyflow::ViewportConstraints) -> bool {
        self.mutate_engine(|state| state.engine.set_camera_constraints(value))
    }

    pub fn set_arrow_key_mode(&mut self, value: jellyflow::ArrowKeyMode) -> bool {
        self.mutate_engine(|state| state.engine.set_arrow_key_mode(value))
    }

    pub fn set_tab_navigation_policy(&mut self, value: jellyflow::TabNavigationPolicy) -> bool {
        self.mutate_engine(|state| state.engine.set_tab_navigation_policy(value))
    }

    pub fn set_edge_crossing_policy(&mut self, value: jellyflow::EdgeCrossingPolicy) -> bool {
        self.mutate_engine(|state| state.engine.set_edge_crossing_policy(value))
    }

    pub fn set_side_anchor_fan_out(&mut self, value: jellyflow::SideAnchorFanOutPolicy) -> bool {
        self.mutate_engine(|state| state.engine.set_side_anchor_fan_out(value))
    }

    pub fn set_offscreen_indicator_policy(
        &mut self,
        value: jellyflow::OffscreenIndicatorPolicy,
    ) -> bool {
        self.mutate_engine(|state| state.engine.set_offscreen_indicator_policy(value))
    }

    pub fn set_edge_lod_policy(&mut self, value: jellyflow::EdgeLodPolicy) -> bool {
        self.mutate_engine(|state| state.engine.set_edge_lod_policy(value))
    }

    pub fn save_view_state(&self) -> jellyflow::ViewState {
        self.engine.save_view_state()
    }

    pub fn try_restore_view_state<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &jellyflow::ViewState,
    ) -> Result<(), jellyflow::ViewStateMismatch> {
        self.mutate_engine(|state| {
            let effects = state.engine.try_restore_view_state(source, view)?;
            state.queue_effects(effects);
            Ok(())
        })
    }

    pub fn set_view_layout_overrides(
        &mut self,
        root: NodeId,
        map: impl IntoIterator<Item = (NodeId, CanvasPoint)>,
        animate: bool,
    ) -> bool {
        self.mutate_engine(|state| state.engine.set_view_layout_overrides(root, map, animate))
    }

    pub fn clear_view_layout_overrides(&mut self, root: Option<NodeId>, animate: bool) -> bool {
        self.mutate_engine(|state| state.engine.clear_view_layout_overrides(root, animate))
    }

    pub fn set_drag_preview_overrides(
        &mut self,
        map: impl IntoIterator<Item = (NodeId, CanvasPoint)>,
        animate: bool,
    ) -> bool {
        self.mutate_engine(|state| state.engine.set_drag_preview_overrides(map, animate))
    }

    pub fn clear_drag_preview_overrides(&mut self, animate: bool) -> bool {
        self.mutate_engine(|state| state.engine.clear_drag_preview_overrides(animate))
    }

    pub fn plan_reveal<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        target: RevealTarget,
        options: RevealOptions,
    ) -> Option<RevealPlan> {
        self.engine
            .plan_reveal(source, target, self.camera_size()?, options)
    }

    pub fn zoom_at(
        &mut self,
        anchor: Pos2,
        zoom: f32,
        transition: Option<ViewportTransition>,
    ) -> bool {
        let (Some(size), Some(anchor)) = (self.camera_size(), self.screen_to_view(anchor)) else {
            return false;
        };
        self.mutate_engine(|state| state.engine.zoom_at(size, anchor, zoom, transition))
    }

    pub fn fit_bounds_avoiding_panel(
        &mut self,
        bounds: CanvasRect,
        panel: Option<ViewRect>,
        padding: f32,
        transition: Option<ViewportTransition>,
    ) -> bool {
        let Some(size) = self.camera_size() else {
            return false;
        };
        self.mutate_engine(|state| {
            state
                .engine
                .fit_bounds_avoiding_panel(bounds, size, panel, padding, transition)
        })
    }

    pub fn visible_canvas_rect(&self) -> Option<CanvasRect> {
        self.engine.visible_canvas_rect(self.camera_size()?)
    }

    pub fn safe_canvas_rect(&self) -> Option<CanvasRect> {
        self.engine.safe_canvas_rect(self.camera_size()?)
    }

    pub fn node_screen_bounds<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        node: NodeId,
    ) -> Option<Rect> {
        self.canvas_rect_to_screen(self.engine.presented_rect(source, node)?)
    }

    pub fn export_svg<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        options: &SvgExportOptions,
    ) -> String {
        jellyflow::export_svg(source, self.engine.view(), options)
    }

    pub fn export_svg_with<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        options: &SvgExportOptions,
        callbacks: &SvgExportCallbacks<'_>,
    ) -> String {
        jellyflow::export_svg_with(source, self.engine.view(), options, callbacks)
    }

    /// Measure labels using the current egui fonts after the first UI pass has begun.
    pub fn export_svg_with_fonts<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        options: &SvgExportOptions,
        ctx: &egui::Context,
    ) -> String {
        let measure = |text: &str, size: f32| {
            ctx.fonts_mut(|fonts| {
                fonts
                    .layout_no_wrap(text.to_owned(), FontId::proportional(size), Color32::WHITE)
                    .size()
                    .x
            })
        };
        self.export_svg_with(
            source,
            options,
            &SvgExportCallbacks::new().with_measure_text(&measure),
        )
    }
}
