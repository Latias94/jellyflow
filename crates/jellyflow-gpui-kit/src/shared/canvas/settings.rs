use super::*;

impl<S: GraphCommandTarget + 'static> FlowCanvas<S> {
    #[must_use]
    pub fn minimap_focus_handle(&self) -> &FocusHandle {
        &self.minimap_focus_handle
    }

    #[must_use]
    pub fn with_a11y_formatter(
        mut self,
        formatter: impl jellyflow::CanvasA11yFormatter + 'static,
    ) -> Self {
        self.a11y_formatter = Some(Rc::new(formatter));
        self
    }

    pub fn set_a11y_formatter(
        &mut self,
        formatter: Option<Rc<dyn jellyflow::CanvasA11yFormatter>>,
        cx: &mut Context<Self>,
    ) {
        self.a11y_formatter = formatter;
        cx.notify();
    }

    #[must_use]
    pub fn with_host_reduce_motion(self, value: bool) -> Self {
        self.engine_mut().set_host_reduce_motion_with_effects(value);
        self
    }

    pub fn set_host_reduce_motion(&mut self, value: bool, cx: &mut Context<Self>) {
        self.update_effects(None, cx, |engine, _| {
            engine.set_host_reduce_motion_with_effects(value)
        });
        cx.notify();
    }

    #[must_use]
    pub fn with_key_interceptor(
        mut self,
        interceptor: impl Fn(&mut Self, &Keystroke, &mut Window, &mut Context<Self>) -> bool + 'static,
    ) -> Self {
        self.key_interceptor = Some(Rc::new(interceptor));
        self
    }

    pub fn set_text_selection_host(
        &mut self,
        host: impl TextSelectionHost,
        cx: &mut Context<Self>,
    ) {
        self.text_selection_host = Rc::new(host);
        cx.notify();
    }

    #[must_use]
    pub fn with_node_renderer(mut self, renderer: NodeRenderer<S>) -> Self {
        self.renderer = renderer;
        self
    }
    pub fn set_node_renderer(&mut self, renderer: NodeRenderer<S>, cx: &mut Context<Self>) {
        self.renderer = renderer;
        cx.notify();
    }

    #[must_use]
    pub fn is_zooming(&self) -> bool {
        self.engine().is_zooming()
    }
    #[must_use]
    pub fn is_camera_active(&self) -> bool {
        self.engine().is_camera_active()
    }

    #[must_use]
    pub fn is_raster_frozen(&self) -> bool {
        self.engine().is_raster_frozen()
    }

    #[must_use]
    pub fn is_viewport_settling(&self) -> bool {
        self.engine().is_viewport_settling()
    }

    #[must_use]
    pub fn is_layout_transition_active(&self) -> bool {
        self.engine().is_layout_transition_active()
    }

    #[must_use]
    pub fn is_drag_preview_animating(&self) -> bool {
        self.engine().is_drag_preview_animating()
    }

    #[must_use]
    pub fn is_motion_disabled(&self) -> bool {
        self.engine().is_motion_disabled()
    }

    #[must_use]
    pub fn host_reduce_motion(&self) -> bool {
        self.engine().host_reduce_motion()
    }

    #[must_use]
    pub fn with_scene_settings(self, value: jellyflow::SceneSettings) -> Self {
        self.engine_mut().set_scene_settings(value);
        self
    }

    pub fn set_scene_settings(&mut self, value: jellyflow::SceneSettings, cx: &mut Context<Self>) {
        self.with_engine_mut(cx, |engine, _| {
            engine.set_scene_settings(value);
        });
        self.sync_minimap();
    }

    #[must_use]
    pub fn with_zoom_range(self, value: jellyflow::ZoomRange) -> Self {
        self.engine_mut().set_zoom_range(value);
        self
    }

    pub fn set_zoom_range(&mut self, value: jellyflow::ZoomRange, cx: &mut Context<Self>) {
        self.with_engine_mut(cx, |engine, _| {
            engine.set_zoom_range(value);
        });
    }

    #[must_use]
    pub fn with_camera_constraints(self, value: jellyflow::ViewportConstraints) -> Self {
        self.engine_mut().set_camera_constraints(value);
        self
    }

    pub fn set_camera_constraints(
        &mut self,
        value: jellyflow::ViewportConstraints,
        cx: &mut Context<Self>,
    ) {
        self.with_engine_mut(cx, |engine, _| {
            engine.set_camera_constraints(value);
        });
    }

    #[must_use]
    pub fn with_arrow_key_mode(self, value: jellyflow::ArrowKeyMode) -> Self {
        self.engine_mut().set_arrow_key_mode(value);
        self
    }

    pub fn set_arrow_key_mode(&mut self, value: jellyflow::ArrowKeyMode, cx: &mut Context<Self>) {
        self.with_engine_mut(cx, |engine, _| {
            engine.set_arrow_key_mode(value);
        });
    }

    #[must_use]
    pub fn with_tab_navigation_policy(self, value: jellyflow::TabNavigationPolicy) -> Self {
        self.engine_mut().set_tab_navigation_policy(value);
        self
    }

    pub fn set_tab_navigation_policy(
        &mut self,
        value: jellyflow::TabNavigationPolicy,
        cx: &mut Context<Self>,
    ) {
        self.with_engine_mut(cx, |engine, _| {
            engine.set_tab_navigation_policy(value);
        });
    }

    #[must_use]
    pub fn with_edge_crossing_policy(self, value: jellyflow::EdgeCrossingPolicy) -> Self {
        self.engine_mut().set_edge_crossing_policy(value);
        self
    }

    pub fn set_edge_crossing_policy(
        &mut self,
        value: jellyflow::EdgeCrossingPolicy,
        cx: &mut Context<Self>,
    ) {
        self.with_engine_mut(cx, |engine, _| {
            engine.set_edge_crossing_policy(value);
        });
    }

    #[must_use]
    pub fn with_side_anchor_fan_out(self, value: jellyflow::SideAnchorFanOutPolicy) -> Self {
        self.engine_mut().set_side_anchor_fan_out(value);
        self
    }

    pub fn set_side_anchor_fan_out(
        &mut self,
        value: jellyflow::SideAnchorFanOutPolicy,
        cx: &mut Context<Self>,
    ) {
        self.with_engine_mut(cx, |engine, _| {
            engine.set_side_anchor_fan_out(value);
        });
    }

    #[must_use]
    pub fn with_offscreen_indicator_policy(
        self,
        value: jellyflow::OffscreenIndicatorPolicy,
    ) -> Self {
        self.engine_mut().set_offscreen_indicator_policy(value);
        self
    }

    pub fn set_offscreen_indicator_policy(
        &mut self,
        value: jellyflow::OffscreenIndicatorPolicy,
        cx: &mut Context<Self>,
    ) {
        self.with_engine_mut(cx, |engine, _| {
            engine.set_offscreen_indicator_policy(value);
        });
    }

    #[must_use]
    pub fn with_edge_lod_policy(self, value: jellyflow::EdgeLodPolicy) -> Self {
        self.engine_mut().set_edge_lod_policy(value);
        self
    }

    pub fn set_edge_lod_policy(&mut self, value: jellyflow::EdgeLodPolicy, cx: &mut Context<Self>) {
        self.with_engine_mut(cx, |engine, _| {
            engine.set_edge_lod_policy(value);
        });
    }

    pub fn set_node_adornment_renderer(
        &mut self,
        callback: Option<crate::NodeAdornmentRenderer<S>>,
        cx: &mut Context<Self>,
    ) {
        self.node_adornment_renderer = callback;
        cx.notify();
    }

    pub fn set_edge_label_renderer(
        &mut self,
        callback: Option<EdgeLabelRenderer<S>>,
        cx: &mut Context<Self>,
    ) {
        self.edge_label_renderer = callback;
        cx.notify();
    }

    pub fn set_selection_overlay_renderer(
        &mut self,
        callback: Option<SelectionOverlayRenderer<S>>,
        cx: &mut Context<Self>,
    ) {
        self.selection_overlay_renderer = callback;
        cx.notify();
    }

    pub fn set_node_hover_chrome_renderer(
        &mut self,
        callback: Option<NodeHoverChromeRenderer<S>>,
        cx: &mut Context<Self>,
    ) {
        self.node_hover_chrome_renderer = callback;
        cx.notify();
    }

    pub fn set_edge_hover_action_renderer(
        &mut self,
        callback: Option<EdgeHoverActionRenderer<S>>,
        cx: &mut Context<Self>,
    ) {
        self.edge_hover_action_renderer = callback;
        cx.notify();
    }

    pub fn set_minimap_style_resolver(
        &mut self,
        callback: Option<MiniMapStyleResolver<S>>,
        cx: &mut Context<Self>,
    ) {
        self.minimap_style_resolver = callback;
        cx.notify();
    }

    pub fn set_minimap_overlay_painter(
        &mut self,
        callback: Option<Rc<MiniMapOverlayPainter<S>>>,
        cx: &mut Context<Self>,
    ) {
        self.minimap_overlay_painter = callback;
        cx.notify();
    }

    pub fn set_drop_handler(
        &mut self,
        callback: Option<Box<DropHandler<S>>>,
        cx: &mut Context<Self>,
    ) {
        self.drop_handler = callback;
        cx.notify();
    }

    pub fn set_edge_splice_resolver(
        &mut self,
        callback: Option<Box<EdgeSpliceResolver<S>>>,
        cx: &mut Context<Self>,
    ) {
        self.edge_splice_resolver = callback;
        cx.notify();
    }

    pub fn set_drag_preview(
        &mut self,
        callback: Option<Box<DragPreviewHandler<S>>>,
        cx: &mut Context<Self>,
    ) {
        self.drag_preview = callback;
        cx.notify();
    }

    pub fn set_key_interceptor(
        &mut self,
        callback: Option<Rc<KeyInterceptor<S>>>,
        cx: &mut Context<Self>,
    ) {
        self.key_interceptor = callback;
        cx.notify();
    }
}

impl<S: jellyflow::GraphCommandTarget + 'static> super::FlowCanvas<S> {
    #[must_use]
    pub fn with_keymap_overrides(self, overrides: jellyflow::KeymapOverrides) -> Self {
        self.engine_mut().set_keymap_overrides(overrides);
        self
    }

    pub fn set_keymap_overrides(
        &mut self,
        overrides: jellyflow::KeymapOverrides,
        cx: &mut Context<Self>,
    ) {
        self.with_engine_mut(cx, |engine, _| engine.set_keymap_overrides(overrides));
    }

    #[must_use]
    pub fn keymap_overrides(&self) -> std::cell::Ref<'_, jellyflow::KeymapOverrides> {
        std::cell::Ref::map(self.engine(), |engine| engine.keymap_overrides())
    }

    pub fn set_key_resolver(&mut self, resolver: Option<Rc<super::KeyResolver>>) {
        self.key_resolver = resolver;
    }

    pub fn clear_key_resolver(&mut self) {
        self.key_resolver = None;
    }

    #[must_use]
    pub fn with_key_resolver(
        mut self,
        resolver: impl Fn(jellyflow::KeySample) -> jellyflow::KeyBindingOverride + 'static,
    ) -> Self {
        self.set_key_resolver(Some(Rc::new(resolver)));
        self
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
            .resolve_with(self.profile().bindings, sample, decision)
    }

    pub fn dispatch_key_binding(
        &mut self,
        binding: jellyflow::KeyBinding,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut context = jellyflow::InputContext::default();
        context.has_keyboard_focus = self.focus_handle.is_focused(window);
        context.has_text_selection = self.has_text_selection(window, cx);
        if context.has_keyboard_focus {
            match jellyflow::resolve_clipboard_shortcut(
                Some(binding),
                context.has_text_selection,
                self.is_text_editing(),
                self.tool_mode(),
            ) {
                jellyflow::ClipboardShortcutAction::NativeTextSelection => {
                    if binding == jellyflow::KeyBinding::Shortcut(jellyflow::HostShortcut::Copy) {
                        self.copy_owned_text_to_clipboard(window, cx);
                        return true;
                    }
                    return false;
                }
                jellyflow::ClipboardShortcutAction::CanvasPaste => {
                    return self.paste_native(window, cx);
                }
                _ => {}
            }
        }
        self.forward(
            jellyflow::CanvasInput::KeyBinding(binding),
            context,
            window,
            cx,
        )
    }

    #[must_use]
    pub fn with_suppress_hover_during_camera_motion(self, suppress: bool) -> Self {
        self.engine_mut()
            .set_suppress_hover_during_camera_motion(suppress);
        self
    }

    pub fn set_suppress_hover_during_camera_motion(
        &mut self,
        suppress: bool,
        cx: &mut Context<Self>,
    ) {
        self.with_engine_mut(cx, |engine, _| {
            engine.set_suppress_hover_during_camera_motion(suppress)
        });
    }

    #[must_use]
    pub fn with_zoom_detent(self, detent: Option<jellyflow::ZoomDetent>) -> Self {
        self.engine_mut().set_zoom_detent(detent);
        self
    }

    pub fn set_zoom_detent(
        &mut self,
        detent: Option<jellyflow::ZoomDetent>,
        cx: &mut Context<Self>,
    ) {
        self.with_engine_mut(cx, |engine, _| engine.set_zoom_detent(detent));
    }

    #[must_use]
    pub fn with_marquee_selection_mode(self, mode: jellyflow::MarqueeSelectionMode) -> Self {
        self.engine_mut().set_marquee_selection_mode(mode);
        self
    }

    pub fn set_marquee_selection_mode(
        &mut self,
        mode: jellyflow::MarqueeSelectionMode,
        cx: &mut Context<Self>,
    ) {
        self.with_engine_mut(cx, |engine, _| engine.set_marquee_selection_mode(mode));
    }

    #[must_use]
    pub fn with_marquee_select_edges(self, enabled: bool) -> Self {
        self.engine_mut().set_marquee_select_edges(enabled);
        self
    }

    pub fn set_marquee_select_edges(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.with_engine_mut(cx, |engine, _| engine.set_marquee_select_edges(enabled));
    }

    #[must_use]
    pub fn with_resize_handle_style(self, style: jellyflow::ResizeHandleStyle) -> Self {
        self.engine_mut().set_resize_handle_style(style);
        self
    }

    pub fn set_resize_handle_style(
        &mut self,
        style: jellyflow::ResizeHandleStyle,
        cx: &mut Context<Self>,
    ) {
        self.with_engine_mut(cx, |engine, _| engine.set_resize_handle_style(style));
    }

    #[must_use]
    pub fn with_connect_trigger_mode(self, mode: jellyflow::ConnectTriggerMode) -> Self {
        self.engine_mut().set_connect_trigger_mode(mode);
        self
    }

    pub fn set_connect_trigger_mode(
        &mut self,
        mode: jellyflow::ConnectTriggerMode,
        cx: &mut Context<Self>,
    ) {
        self.with_engine_mut(cx, |engine, _| engine.set_connect_trigger_mode(mode));
    }

    #[must_use]
    pub fn with_show_node_connect_handles(self, show: bool) -> Self {
        self.engine_mut().set_show_node_connect_handles(show);
        self
    }

    pub fn set_show_node_connect_handles(&mut self, show: bool, cx: &mut Context<Self>) -> bool {
        self.with_engine_mut(cx, |engine, _| engine.set_show_node_connect_handles(show))
    }

    #[must_use]
    pub fn with_node_connect_handle_visibility(
        self,
        visibility: jellyflow::NodeConnectHandleVisibility,
    ) -> Self {
        self.engine_mut()
            .set_node_connect_handle_visibility(visibility);
        self
    }

    pub fn set_node_connect_handle_visibility(
        &mut self,
        visibility: jellyflow::NodeConnectHandleVisibility,
        cx: &mut Context<Self>,
    ) -> bool {
        self.with_engine_mut(cx, |engine, _| {
            engine.set_node_connect_handle_visibility(visibility)
        })
    }

    #[must_use]
    pub fn with_node_body_connect_modifier(
        self,
        modifier: jellyflow::NodeBodyConnectModifier,
    ) -> Self {
        self.engine_mut().set_node_body_connect_modifier(modifier);
        self
    }

    pub fn set_node_body_connect_modifier(
        &mut self,
        modifier: jellyflow::NodeBodyConnectModifier,
        cx: &mut Context<Self>,
    ) -> bool {
        self.with_engine_mut(cx, |engine, _| {
            engine.set_node_body_connect_modifier(modifier)
        })
    }

    #[must_use]
    pub fn is_connecting(&self) -> bool {
        self.engine().is_connecting()
    }

    /// Starts an interactive click-connect wire from `node`, optionally anchored to `side`.
    ///
    /// Focuses the canvas when armed so `Escape` cancels immediately, and works even when
    /// `show_node_connect_handles` is `false`.
    pub fn begin_connect_from_node(
        &mut self,
        node: NodeId,
        side: Option<jellyflow::HandlePosition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.mutate_engine(Some(window), cx, |canvas, engine, cx| {
            let mut effects = engine.begin_connect_from_node(canvas.source.read(cx), node, side);
            let armed = engine.is_connecting();
            if armed {
                effects.focus = jellyflow::FocusEffect::RequestCanvas;
            }
            (armed, Some(effects))
        })
    }

    /// Starts an interactive click-connect wire from `port`.
    pub fn begin_connect_from_port(
        &mut self,
        port: jellyflow::PortId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.mutate_engine(Some(window), cx, |canvas, engine, cx| {
            let mut effects = engine.begin_connect_from_port(canvas.source.read(cx), port);
            let armed = engine.is_connecting();
            if armed {
                effects.focus = jellyflow::FocusEffect::RequestCanvas;
            }
            (armed, Some(effects))
        })
    }

    #[must_use]
    pub fn with_layout_coordinate_policy(self, policy: jellyflow::LayoutCoordinatePolicy) -> Self {
        self.engine_mut().set_layout_coordinate_policy(policy);
        self
    }

    pub fn set_layout_coordinate_policy(
        &mut self,
        policy: jellyflow::LayoutCoordinatePolicy,
        cx: &mut Context<Self>,
    ) {
        self.with_engine_mut(cx, |engine, _| engine.set_layout_coordinate_policy(policy));
    }

    #[must_use]
    pub fn with_offscreen_indicator_click_policy(
        self,
        policy: jellyflow::OffscreenIndicatorClickPolicy,
    ) -> Self {
        self.engine_mut()
            .set_offscreen_indicator_click_policy(policy);
        self
    }

    pub fn set_offscreen_indicator_click_policy(
        &mut self,
        policy: jellyflow::OffscreenIndicatorClickPolicy,
        cx: &mut Context<Self>,
    ) {
        self.with_engine_mut(cx, |engine, _| {
            engine.set_offscreen_indicator_click_policy(policy)
        });
    }

    #[must_use]
    pub fn frame_protocol_counters(&self) -> jellyflow::FrameProtocolCounters {
        self.engine().frame_protocol_counters()
    }

    #[must_use]
    pub fn frame_protocol_status(&self) -> jellyflow::FrameProtocolStatus {
        self.engine().frame_protocol_status()
    }

    pub fn reset_frame_protocol_counters(&mut self) {
        self.engine_mut().reset_frame_protocol_counters();
    }

    #[must_use]
    pub fn with_frame_budget_policy(self, policy: jellyflow::FrameBudgetPolicy) -> Self {
        self.engine_mut().set_frame_budget_policy(policy);
        self
    }

    pub fn set_frame_budget_policy(
        &mut self,
        policy: jellyflow::FrameBudgetPolicy,
        cx: &mut Context<Self>,
    ) -> bool {
        self.with_engine_mut(cx, |engine, _| engine.set_frame_budget_policy(policy))
    }

    pub fn set_custom_drop_regions(
        &mut self,
        regions: &[jellyflow::CustomDropRegion],
        cx: &mut Context<Self>,
    ) -> bool {
        self.with_engine_mut(cx, |engine, _| engine.set_custom_drop_regions(regions))
    }

    #[must_use]
    pub fn view_container_rect_overrides(
        &self,
    ) -> std::cell::Ref<'_, FxHashMap<NodeId, jellyflow::CanvasRect>> {
        std::cell::Ref::map(self.engine(), |engine| {
            engine.view().view_container_rect_overrides()
        })
    }

    pub fn set_view_container_rect_overrides(
        &mut self,
        rects: impl IntoIterator<Item = (jellyflow::NodeId, jellyflow::CanvasRect)>,
        cx: &mut Context<Self>,
    ) -> bool {
        self.with_engine_mut(cx, |engine, _| {
            engine.set_view_container_rect_overrides(rects)
        })
    }

    pub fn clear_view_container_rect_overrides(&mut self, cx: &mut Context<Self>) -> bool {
        self.set_view_container_rect_overrides([], cx)
    }

    pub fn auto_fit_projected_containers(&mut self, padding: f32, cx: &mut Context<Self>) -> bool {
        self.with_engine_mut(cx, |engine, source| {
            engine.auto_fit_projected_containers(source, padding)
        })
    }

    #[must_use]
    pub fn wake_demand(&self) -> jellyflow::CanvasWake {
        self.engine().wake_demand()
    }
}
