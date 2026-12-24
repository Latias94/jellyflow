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
                state.queued_redraw = true;
                state.queue_effects(effects);
            }
        });
    }

    #[must_use]
    pub fn is_zooming(&self) -> bool {
        self.engine.is_zooming()
    }

    #[must_use]
    pub fn is_camera_active(&self) -> bool {
        self.engine.is_camera_active()
    }

    #[must_use]
    pub fn is_raster_frozen(&self) -> bool {
        self.engine.is_raster_frozen()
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

    #[must_use]
    pub fn with_scene_settings(mut self, value: jellyflow::SceneSettings) -> Self {
        self.set_scene_settings(value);
        self
    }

    pub fn set_scene_settings(&mut self, value: jellyflow::SceneSettings) {
        self.mutate_engine(|state| {
            let was_minimap_dragging = state.engine.is_minimap_dragging();
            state.engine.set_scene_settings(value);
            state.sync_scene_settings_if_known();
            if was_minimap_dragging && !state.engine.is_minimap_dragging() {
                state.input.reset_after_gesture_cancel();
            }
        });
    }

    #[must_use]
    pub fn with_zoom_range(mut self, value: jellyflow::ZoomRange) -> Self {
        self.set_zoom_range(value);
        self
    }

    pub fn set_zoom_range(&mut self, value: jellyflow::ZoomRange) -> bool {
        self.mutate_engine(|state| state.engine.set_zoom_range(value))
    }

    #[must_use]
    pub fn with_camera_constraints(mut self, value: jellyflow::ViewportConstraints) -> Self {
        self.set_camera_constraints(value);
        self
    }

    pub fn set_camera_constraints(&mut self, value: jellyflow::ViewportConstraints) -> bool {
        self.mutate_engine(|state| state.engine.set_camera_constraints(value))
    }

    #[must_use]
    pub fn with_arrow_key_mode(mut self, value: jellyflow::ArrowKeyMode) -> Self {
        self.set_arrow_key_mode(value);
        self
    }

    pub fn set_arrow_key_mode(&mut self, value: jellyflow::ArrowKeyMode) -> bool {
        self.mutate_engine(|state| state.engine.set_arrow_key_mode(value))
    }

    #[must_use]
    pub fn with_tab_navigation_policy(mut self, value: jellyflow::TabNavigationPolicy) -> Self {
        self.set_tab_navigation_policy(value);
        self
    }

    pub fn set_tab_navigation_policy(&mut self, value: jellyflow::TabNavigationPolicy) -> bool {
        self.mutate_engine(|state| state.engine.set_tab_navigation_policy(value))
    }

    #[must_use]
    pub fn with_edge_crossing_policy(mut self, value: jellyflow::EdgeCrossingPolicy) -> Self {
        self.set_edge_crossing_policy(value);
        self
    }

    pub fn set_edge_crossing_policy(&mut self, value: jellyflow::EdgeCrossingPolicy) -> bool {
        self.mutate_engine(|state| state.engine.set_edge_crossing_policy(value))
    }

    #[must_use]
    pub fn with_side_anchor_fan_out(mut self, value: jellyflow::SideAnchorFanOutPolicy) -> Self {
        self.set_side_anchor_fan_out(value);
        self
    }

    pub fn set_side_anchor_fan_out(&mut self, value: jellyflow::SideAnchorFanOutPolicy) -> bool {
        self.mutate_engine(|state| state.engine.set_side_anchor_fan_out(value))
    }

    #[must_use]
    pub fn with_offscreen_indicator_policy(
        mut self,
        value: jellyflow::OffscreenIndicatorPolicy,
    ) -> Self {
        self.set_offscreen_indicator_policy(value);
        self
    }

    pub fn set_offscreen_indicator_policy(
        &mut self,
        value: jellyflow::OffscreenIndicatorPolicy,
    ) -> bool {
        self.mutate_engine(|state| state.engine.set_offscreen_indicator_policy(value))
    }

    #[must_use]
    pub fn with_edge_lod_policy(mut self, value: jellyflow::EdgeLodPolicy) -> Self {
        self.set_edge_lod_policy(value);
        self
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

impl FlowCanvasState {
    /// Current repaint, continuous motion and independent settle timer demands.
    pub fn wake_demand(&self) -> jellyflow::CanvasWake {
        self.engine.wake_demand()
    }
    pub fn frame_protocol_counters(&self) -> jellyflow::FrameProtocolCounters {
        self.engine.frame_protocol_counters()
    }
    pub fn frame_protocol_status(&self) -> jellyflow::FrameProtocolStatus {
        self.engine.frame_protocol_status()
    }
    pub fn reset_frame_protocol_counters(&mut self) {
        self.engine.reset_frame_protocol_counters()
    }
    pub fn set_keymap_overrides(&mut self, overrides: jellyflow::KeymapOverrides) {
        self.mutate_engine(|s| s.engine.set_keymap_overrides(overrides));
    }
    #[must_use]
    pub fn with_keymap_overrides(mut self, overrides: jellyflow::KeymapOverrides) -> Self {
        self.set_keymap_overrides(overrides);
        self
    }
    pub fn keymap_overrides(&self) -> &jellyflow::KeymapOverrides {
        self.engine.keymap_overrides()
    }
    pub fn set_key_resolver(&mut self, resolver: Option<std::rc::Rc<KeyResolver>>) {
        self.key_resolver = resolver;
    }

    #[must_use]
    pub fn with_key_resolver(
        mut self,
        resolver: impl Fn(jellyflow::KeySample) -> jellyflow::KeyBindingOverride + 'static,
    ) -> Self {
        self.set_key_resolver(Some(std::rc::Rc::new(resolver)));
        self
    }

    pub fn clear_key_resolver(&mut self) {
        self.key_resolver = None;
    }

    #[must_use]
    pub fn resolve_key_binding(
        &self,
        sample: jellyflow::KeySample,
    ) -> Option<jellyflow::KeyBinding> {
        if sample.composing {
            return None;
        }
        let decision = self
            .key_resolver
            .as_ref()
            .map_or(jellyflow::KeyBindingOverride::Inherit, |resolver| {
                resolver(sample)
            });
        self.keymap_overrides()
            .resolve_with(self.engine.profile().bindings, sample, decision)
    }
    /// Dispatch a host-resolved binding and forward ordered effects to the next response.
    pub fn dispatch_key_binding<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &mut T,
        binding: jellyflow::KeyBinding,
        context: jellyflow::InputContext,
    ) -> bool {
        self.mutate_engine(|s| {
            let effects = s.engine.dispatch_key_binding(target, binding, context);
            let consumed = effects.consumed;
            s.queue_effects(effects);
            consumed
        })
    }
    pub fn dispatch_with_key_resolver<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &mut T,
        sample: jellyflow::KeySample,
        context: jellyflow::InputContext,
        resolver: impl FnMut(jellyflow::KeySample) -> jellyflow::KeyBindingOverride,
    ) -> bool {
        self.mutate_engine(|s| {
            let effects = s.engine.dispatch_with_key_resolver(
                target,
                jellyflow::CanvasInput::Key(sample),
                context,
                resolver,
            );
            let consumed = effects.consumed;
            s.queue_effects(effects);
            consumed
        })
    }
    #[must_use]
    pub fn with_suppress_hover_during_camera_motion(mut self, suppress: bool) -> Self {
        self.set_suppress_hover_during_camera_motion(suppress);
        self
    }
    pub fn set_suppress_hover_during_camera_motion(&mut self, suppress: bool) -> bool {
        self.mutate_engine(|s| s.engine.set_suppress_hover_during_camera_motion(suppress))
    }
    #[must_use]
    pub fn with_zoom_detent(mut self, detent: Option<jellyflow::ZoomDetent>) -> Self {
        self.set_zoom_detent(detent);
        self
    }
    pub fn set_zoom_detent(&mut self, detent: Option<jellyflow::ZoomDetent>) -> bool {
        self.mutate_engine(|s| s.engine.set_zoom_detent(detent))
    }
    #[must_use]
    pub fn with_marquee_selection_mode(mut self, mode: jellyflow::MarqueeSelectionMode) -> Self {
        self.set_marquee_selection_mode(mode);
        self
    }
    pub fn set_marquee_selection_mode(&mut self, mode: jellyflow::MarqueeSelectionMode) -> bool {
        self.mutate_engine(|s| s.engine.set_marquee_selection_mode(mode))
    }
    #[must_use]
    pub fn with_marquee_select_edges(mut self, enabled: bool) -> Self {
        self.set_marquee_select_edges(enabled);
        self
    }
    pub fn set_marquee_select_edges(&mut self, enabled: bool) -> bool {
        self.mutate_engine(|s| s.engine.set_marquee_select_edges(enabled))
    }
    #[must_use]
    pub fn with_resize_handle_style(mut self, style: jellyflow::ResizeHandleStyle) -> Self {
        self.set_resize_handle_style(style);
        self
    }
    pub fn set_resize_handle_style(&mut self, style: jellyflow::ResizeHandleStyle) -> bool {
        self.mutate_engine(|s| s.engine.set_resize_handle_style(style))
    }
    #[must_use]
    pub fn with_connect_trigger_mode(mut self, mode: jellyflow::ConnectTriggerMode) -> Self {
        self.set_connect_trigger_mode(mode);
        self
    }
    pub fn set_connect_trigger_mode(&mut self, mode: jellyflow::ConnectTriggerMode) -> bool {
        self.mutate_engine(|s| s.engine.set_connect_trigger_mode(mode))
    }
    #[must_use]
    pub fn with_show_node_connect_handles(mut self, show: bool) -> Self {
        self.set_show_node_connect_handles(show);
        self
    }
    pub fn set_show_node_connect_handles(&mut self, show: bool) -> bool {
        self.mutate_engine(|s| s.engine.set_show_node_connect_handles(show))
    }
    #[must_use]
    pub fn with_node_connect_handle_visibility(
        mut self,
        visibility: jellyflow::NodeConnectHandleVisibility,
    ) -> Self {
        self.set_node_connect_handle_visibility(visibility);
        self
    }
    pub fn set_node_connect_handle_visibility(
        &mut self,
        visibility: jellyflow::NodeConnectHandleVisibility,
    ) -> bool {
        self.mutate_engine(|s| s.engine.set_node_connect_handle_visibility(visibility))
    }
    #[must_use]
    pub fn with_node_body_connect_modifier(
        mut self,
        modifier: jellyflow::NodeBodyConnectModifier,
    ) -> Self {
        self.set_node_body_connect_modifier(modifier);
        self
    }
    pub fn set_node_body_connect_modifier(
        &mut self,
        modifier: jellyflow::NodeBodyConnectModifier,
    ) -> bool {
        self.mutate_engine(|s| s.engine.set_node_body_connect_modifier(modifier))
    }
    #[must_use]
    pub fn is_connecting(&self) -> bool {
        self.engine.is_connecting()
    }
    /// Starts an interactive click-connect wire from `node`, optionally anchored to `side`.
    ///
    /// Restores canvas keyboard focus when armed so `Escape` cancels immediately, and works
    /// even when `show_node_connect_handles` is `false`.
    pub fn begin_connect_from_node<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        node: NodeId,
        side: Option<jellyflow::HandlePosition>,
    ) -> bool {
        self.mutate_document(source, |state| {
            let was_editing = state.engine.editing_node().is_some();
            let owned_editor = was_editing
                && state
                    .repaint_target
                    .as_ref()
                    .is_some_and(|target| state.input.owns_editor_focus(&target.ctx));
            let effects = state.engine.begin_connect_from_node(source, node, side);
            let armed = state.engine.is_connecting();
            if was_editing && state.engine.editing_node().is_none() {
                if let Some(target) = &state.repaint_target {
                    state.input.end_edit(&target.ctx, owned_editor);
                } else {
                    state.input.edit_owner = None;
                    state.input.cancel_pending_paste();
                }
            }
            if armed && let Some(target) = &state.repaint_target {
                state.request_focus(&target.ctx);
            }
            state.queue_effects(effects);
            armed
        })
    }
    /// Starts an interactive click-connect wire from `port`.
    pub fn begin_connect_from_port<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        port: jellyflow::PortId,
    ) -> bool {
        self.mutate_document(source, |state| {
            let was_editing = state.engine.editing_node().is_some();
            let owned_editor = was_editing
                && state
                    .repaint_target
                    .as_ref()
                    .is_some_and(|target| state.input.owns_editor_focus(&target.ctx));
            let effects = state.engine.begin_connect_from_port(source, port);
            let armed = state.engine.is_connecting();
            if was_editing && state.engine.editing_node().is_none() {
                if let Some(target) = &state.repaint_target {
                    state.input.end_edit(&target.ctx, owned_editor);
                } else {
                    state.input.edit_owner = None;
                    state.input.cancel_pending_paste();
                }
            }
            if armed && let Some(target) = &state.repaint_target {
                state.request_focus(&target.ctx);
            }
            state.queue_effects(effects);
            armed
        })
    }
    #[must_use]
    pub fn with_frame_budget_policy(mut self, policy: jellyflow::FrameBudgetPolicy) -> Self {
        self.set_frame_budget_policy(policy);
        self
    }
    pub fn set_frame_budget_policy(&mut self, policy: jellyflow::FrameBudgetPolicy) -> bool {
        self.mutate_engine(|s| s.engine.set_frame_budget_policy(policy))
    }
    pub fn set_custom_drop_regions(&mut self, regions: &[jellyflow::CustomDropRegion]) -> bool {
        self.mutate_engine(|s| s.engine.set_custom_drop_regions(regions))
    }
    #[must_use]
    pub fn with_layout_coordinate_policy(
        mut self,
        policy: jellyflow::LayoutCoordinatePolicy,
    ) -> Self {
        self.set_layout_coordinate_policy(policy);
        self
    }
    pub fn set_layout_coordinate_policy(
        &mut self,
        policy: jellyflow::LayoutCoordinatePolicy,
    ) -> bool {
        self.mutate_engine(|s| s.engine.set_layout_coordinate_policy(policy))
    }
    #[must_use]
    pub fn with_offscreen_indicator_click_policy(
        mut self,
        policy: jellyflow::OffscreenIndicatorClickPolicy,
    ) -> Self {
        self.set_offscreen_indicator_click_policy(policy);
        self
    }
    pub fn set_offscreen_indicator_click_policy(
        &mut self,
        policy: jellyflow::OffscreenIndicatorClickPolicy,
    ) -> bool {
        self.mutate_engine(|s| s.engine.set_offscreen_indicator_click_policy(policy))
    }
    #[must_use]
    pub fn view_container_rect_overrides(&self) -> &FxHashMap<NodeId, CanvasRect> {
        self.engine.view().view_container_rect_overrides()
    }
    pub fn set_view_container_rect_overrides(
        &mut self,
        rects: impl IntoIterator<Item = (NodeId, CanvasRect)>,
    ) -> bool {
        self.mutate_engine(|s| s.engine.set_view_container_rect_overrides(rects))
    }
    pub fn clear_view_container_rect_overrides(&mut self) -> bool {
        self.set_view_container_rect_overrides([])
    }
    pub fn auto_fit_projected_containers<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        padding: f32,
    ) -> bool {
        self.mutate_engine(|s| s.engine.auto_fit_projected_containers(source, padding))
    }
}
