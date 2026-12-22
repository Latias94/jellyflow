use super::*;

impl<S: GraphCommandTarget + 'static> FlowCanvas<S> {
    #[must_use]
    pub fn minimap_focus_handle(&self) -> &FocusHandle {
        &self.minimap_focus_handle
    }

    #[must_use]
    pub fn with_a11y_formatter(
        mut self,
        formatter: Rc<dyn jellyflow::CanvasA11yFormatter>,
    ) -> Self {
        self.a11y_formatter = formatter;
        self
    }

    pub fn set_a11y_formatter(
        &mut self,
        formatter: Rc<dyn jellyflow::CanvasA11yFormatter>,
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
    pub fn is_camera_active(&self) -> bool {
        self.engine().is_camera_active()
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
