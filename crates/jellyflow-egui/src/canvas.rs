use std::{cell::RefCell, time::Duration};

use egui::{
    Color32, FontId, Id, Order, Pos2, Rect, Response, Role, Sense, Shape, Stroke, StrokeKind, Ui,
    UiBuilder, Vec2, WidgetInfo, vec2,
};
use jellyflow::{
    AxisSize, CanvasEngine, CanvasEvent, CanvasPaintLayer, CanvasPart, CanvasPoint, CanvasProfile,
    CanvasRect, CanvasSize, ContextMenuRequest, DEFAULT_VIEWPORT_SETTLE_DELAY_SECS, DocumentKey,
    DropIntent, DropPreview, EdgeId, EmphasisMode, FramePlan, GraphCommandTarget, GraphSource,
    HitDetail, HitTarget, HostPartId, InputBindings, InputPreset, InteractionPresentation, NodeId,
    NodeLayoutItem, NodeLod, NodeMeasurement, OverlayId, PortMeasurement, RevealOptions,
    RevealOutcome, RevealPlan, RevealRestore, RevealTarget, SceneSettings, ToolMode, ViewInsets,
    ViewRect, ViewSize, ViewportBookmark, ViewportSettleAction, ViewportSettleTracker,
    ViewportSettled, ViewportTransform, ViewportTransition, WireDrop, build_minimap_scene,
    resolve_minimap_panel_rect,
};
use rustc_hash::FxHashMap;

use crate::input::{self, NativeInput, WidgetRegions};
use crate::node::{
    CanvasPaintContext, EdgeHoverActionContext, EdgeLabelContext, FlowCanvasCallbacks,
    NodeAdornmentContext, NodeAdornments, NodeHoverChromeContext, NodeRenderContext, ScreenOverlay,
    SelectionOverlayContext,
};
use crate::paint::{self, EdgePainter, Projection};
use crate::theme::CanvasAppearance;

/// Payload describing an external item dragged from a palette or sidebar into the canvas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalDragPayload {
    pub id: String,
    pub label: String,
}

impl ExternalDragPayload {
    #[must_use]
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
        }
    }
}

/// A request to place an external drag payload. The host owns the payload’s graph mutation.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct ExternalDrop {
    pub payload: ExternalDragPayload,
    pub preview: DropPreview,
    pub intent: DropIntent,
    pub canvas_pos: CanvasPoint,
}

/// Result emitted by [`FlowCanvasState::show`] for one immediate-mode frame.
#[derive(Debug)]
#[non_exhaustive]
pub struct FlowCanvasResponse {
    pub response: Response,
    pub events: Vec<CanvasEvent>,
    pub changed: bool,
    /// External clipboard content for the host to insert at the requested position.
    pub paste_request: Option<jellyflow::PasteRequest>,
    /// Native image data, in the order of requests with has_image set.
    pub paste_images: Vec<std::sync::Arc<egui::ColorImage>>,
    /// Further independent paste events received in this pass, in native order.
    pub additional_paste_requests: Vec<jellyflow::PasteRequest>,
    /// Includes rejected and no-op drops. Neither should be retried by the host.
    pub drop_handled: bool,
    pub animated: bool,
    hovered_part: Option<CanvasPart>,
    viewport_settled: Option<ViewportSettled>,
    external_release: Option<(ExternalDragPayload, CanvasPoint)>,
}

impl FlowCanvasResponse {
    /// Precise part under the pointer in this frame's published geometry.
    #[must_use]
    pub const fn hovered_part(&self) -> Option<CanvasPart> {
        self.hovered_part
    }

    fn part_clicks(&self, double: bool) -> impl Iterator<Item = CanvasPart> {
        self.events
            .iter()
            .rev()
            .filter_map(move |event| match event {
                CanvasEvent::PartClicked { part, .. } if !double => Some(*part),
                CanvasEvent::PartDoubleClicked { part, .. } if double => Some(*part),
                _ => None,
            })
    }

    fn label_click(&self, double: bool) -> Option<(EdgeId, usize)> {
        self.part_clicks(double).find_map(|part| match part {
            CanvasPart::EdgeLabel { edge, slot } => Some((edge, slot)),
            _ => None,
        })
    }

    fn host_click(&self, double: bool) -> Option<HostPartId> {
        self.part_clicks(double).find_map(|part| match part {
            CanvasPart::Host(id) => Some(id),
            _ => None,
        })
    }

    /// The most recently clicked edge and its zero-based label slot.
    #[must_use]
    pub fn clicked_edge_label(&self) -> Option<(EdgeId, usize)> {
        self.label_click(false)
    }

    #[must_use]
    pub fn double_clicked_edge_label(&self) -> Option<(EdgeId, usize)> {
        self.label_click(true)
    }

    #[must_use]
    pub fn clicked_host_part(&self) -> Option<HostPartId> {
        self.host_click(false)
    }

    #[must_use]
    pub fn double_clicked_host_part(&self) -> Option<HostPartId> {
        self.host_click(true)
    }

    #[must_use]
    pub const fn drop_handled(&self) -> bool {
        self.drop_handled
    }

    /// Whether the engine reported semantic completion of a drop this frame.
    #[must_use]
    pub fn drop_committed(&self) -> bool {
        self.events
            .iter()
            .any(|event| matches!(event, CanvasEvent::DropCommitted { .. }))
    }

    /// Returns `Some` on the frame where the camera finishes settling after interactive panning,
    /// camera animations, wheel/pinch bursts, programmatic navigation, or viewport resizes.
    #[must_use]
    pub const fn viewport_settled(&self) -> Option<ViewportSettled> {
        self.viewport_settled
    }
    #[must_use]
    pub fn context_menu(&self) -> Option<ContextMenuRequest> {
        self.events.iter().rev().find_map(|event| match event {
            CanvasEvent::ContextMenuRequested(menu) => Some(*menu),
            _ => None,
        })
    }

    #[must_use]
    pub fn dropped_wire(&self) -> Option<WireDrop> {
        self.events.iter().rev().find_map(|event| match event {
            CanvasEvent::WireDropped(wire) => Some(*wire),
            _ => None,
        })
    }

    /// Host fallback for an unhandled external request on its release frame only.
    #[must_use]
    pub fn external_drop(&self) -> Option<ExternalDrop> {
        let (payload, release_pos) = self.external_release.as_ref()?;
        self.events.iter().rev().find_map(|event| match event {
            CanvasEvent::DropRequested {
                preview,
                external_payload_id: Some(id),
                ..
            } if id == &payload.id => Some(ExternalDrop {
                payload: payload.clone(),
                preview: *preview,
                intent: preview.intent,
                canvas_pos: preview.intent.canvas_position(*release_pos),
            }),
            _ => None,
        })
    }
}

/// Persistent state for one egui Jellyflow canvas.
pub struct FlowCanvasState {
    pub engine: CanvasEngine,
    pub appearance: CanvasAppearance,
    pub reduce_motion: bool,
    input: NativeInput,
    pending_motion_events: Vec<(Option<DocumentKey>, CanvasEvent)>,
    last_document: Option<DocumentKey>,
    last_viewport_rect: Option<Rect>,
    hovered_part: Option<CanvasPart>,
    minimap_bounds: Option<ViewRect>,
    // Preserve the exact Duration supplied to the public const getter.
    settle_delay: Duration,
    settle: ViewportSettleTracker,
    viewport_settle_deadline: Option<f64>,
}

impl Default for FlowCanvasState {
    fn default() -> Self {
        Self::new(CanvasProfile::default())
    }
}

impl FlowCanvasState {
    #[must_use]
    pub fn new(profile: CanvasProfile) -> Self {
        Self {
            engine: CanvasEngine::new(profile),
            appearance: CanvasAppearance::default(),
            reduce_motion: false,
            input: NativeInput::default(),
            pending_motion_events: Vec::new(),
            last_document: None,
            last_viewport_rect: None,
            hovered_part: None,
            minimap_bounds: None,
            settle_delay: Duration::from_millis(
                (DEFAULT_VIEWPORT_SETTLE_DELAY_SECS * 1000.).round() as u64,
            ),
            settle: ViewportSettleTracker::default(),
            viewport_settle_deadline: None,
        }
    }

    #[must_use]
    pub fn with_appearance(mut self, appearance: CanvasAppearance) -> Self {
        self.appearance = appearance;
        self
    }

    #[must_use]
    pub fn with_preset(mut self, preset: InputPreset) -> Self {
        let mut profile = *self.engine.profile();
        profile.bindings = InputBindings::for_preset(preset);
        self.engine.set_profile(profile);
        self
    }

    #[must_use]
    pub fn with_context_menu(mut self, enabled: bool) -> Self {
        let mut profile = *self.engine.profile();
        profile.bindings.context_menu = enabled;
        self.engine.set_profile(profile);
        self
    }

    #[must_use]
    pub fn with_tool_mode(mut self, mode: ToolMode) -> Self {
        self.set_tool_mode(mode);
        self
    }

    #[must_use]
    pub fn with_spatial_preset(mut self) -> Self {
        self.engine.set_profile(CanvasProfile::spatial_hypertext());
        self
    }

    #[must_use]
    pub fn with_mindmap_preset(mut self) -> Self {
        self.engine.set_profile(CanvasProfile::mindmap());
        self
    }

    #[must_use]
    pub fn with_workflow_preset(mut self) -> Self {
        self.engine.set_profile(CanvasProfile::workflow());
        self
    }

    #[must_use]
    pub fn with_shader_graph_preset(mut self) -> Self {
        self.engine.set_profile(CanvasProfile::shader_graph());
        self
    }

    /// Configures the quiescence delay before [`FlowCanvasResponse::viewport_settled`] fires after
    /// wheel, pinch, or viewport-resize bursts. Continuous pan drags, minimap drags, smooth camera
    /// animations, and immediate programmatic camera moves settle at 0ms regardless of this delay.
    /// Defaults to 150ms. Passing `Duration::ZERO` disables debouncing.
    #[must_use]
    pub fn with_viewport_settle_delay(mut self, delay: Duration) -> Self {
        self.set_viewport_settle_delay(delay);
        self
    }

    /// Updates the debounce delay used for wheel, pinch, and viewport-resize settle notifications.
    pub fn set_viewport_settle_delay(&mut self, delay: Duration) {
        self.settle_delay = delay;
        self.settle.set_delay_secs(delay.as_secs_f32());
    }

    /// Returns the debounce delay used for wheel, pinch, and viewport-resize settle notifications.
    #[must_use]
    pub const fn viewport_settle_delay(&self) -> Duration {
        self.settle_delay
    }

    /// `true` while the camera is actively panning, animating, auto-panning, or within the
    /// post-wheel/pinch/resize settle debounce window.
    #[must_use]
    pub fn is_viewport_moving(&self) -> bool {
        self.engine.is_viewport_moving() || self.settle.is_pending()
    }

    /// `true` while a layout transition animation is in flight.
    #[must_use]
    pub fn is_layout_animating(&self) -> bool {
        self.engine.is_layout_animating()
    }

    /// Current semantic level of detail derived from the active zoom and profile thresholds.
    #[must_use]
    pub fn lod(&self) -> NodeLod {
        self.engine.lod()
    }

    /// Override one node's presentation tier, or pass `None` to follow the viewport again.
    pub fn set_node_lod_override(&mut self, node: NodeId, lod: Option<NodeLod>) -> bool {
        self.engine.set_node_lod_override(node, lod)
    }

    pub fn clear_node_lod_overrides(&mut self) {
        self.engine.clear_node_lod_overrides();
    }

    /// After syncing the document, set a view-local hull or remove it with `None`.
    pub fn set_container_hull(
        &mut self,
        node: NodeId,
        options: Option<jellyflow::HullOptions>,
    ) -> bool {
        self.engine.set_container_hull(node, options)
    }

    /// Whether this canvas owns the current egui label selection.
    #[must_use]
    pub fn has_text_selection(&self, ctx: &egui::Context) -> bool {
        self.input.has_text_selection(ctx)
    }

    pub fn set_tool_mode(&mut self, mode: ToolMode) {
        self.engine.set_tool_mode(mode);
    }

    #[must_use]
    pub fn tool_mode(&self) -> ToolMode {
        self.engine.tool_mode()
    }

    pub fn set_emphasis_mode(&mut self, mode: EmphasisMode) -> bool {
        self.engine.set_emphasis_mode(mode)
    }

    #[must_use]
    pub fn editing_node(&self) -> Option<NodeId> {
        self.engine.editing_node()
    }

    /// Sets the node whose editor the host is mounting, or clears edit mode when it closes.
    pub fn set_editing_node(&mut self, node: Option<NodeId>) {
        self.engine.set_editing_node(node);
    }

    /// Starts a palette drag. Only an unhandled release returns the original payload
    /// through [`FlowCanvasResponse::external_drop`].
    pub fn begin_external_drag(&mut self, payload: ExternalDragPayload) {
        self.set_editing_node(None);
        self.input.begin_external_drag(payload);
    }

    /// Cancels the palette drag and clears its preview at the next `show`.
    pub fn cancel_external_drag(&mut self) {
        self.input.cancel_external_drag();
    }

    #[must_use]
    pub fn active_external_drag(&self) -> Option<&ExternalDragPayload> {
        self.input.active_external_drag()
    }

    #[must_use]
    pub fn can_navigate_back(&self) -> bool {
        self.engine.can_navigate_back()
    }

    #[must_use]
    pub fn can_navigate_forward(&self) -> bool {
        self.engine.can_navigate_forward()
    }

    pub fn navigate_to(
        &mut self,
        target: ViewportTransform,
        transition: Option<ViewportTransition>,
    ) {
        self.sync_reduce_motion();
        let effects = self.engine.navigate_to(target, transition);
        self.queue_camera_effects(effects);
    }

    pub fn navigate_back(&mut self, transition: Option<ViewportTransition>) -> bool {
        self.sync_reduce_motion();
        let can_navigate = self.engine.can_navigate_back();
        let effects = self.engine.navigate_back(transition);
        self.queue_camera_effects(effects);
        can_navigate
    }

    pub fn navigate_forward(&mut self, transition: Option<ViewportTransition>) -> bool {
        self.sync_reduce_motion();
        let can_navigate = self.engine.can_navigate_forward();
        let effects = self.engine.navigate_forward(transition);
        self.queue_camera_effects(effects);
        can_navigate
    }

    #[must_use]
    pub fn capture_bookmark(&self, name: impl Into<String>) -> ViewportBookmark {
        self.engine.capture_bookmark(name)
    }

    /// Save or replace a named camera and focus root in the engine's view.
    pub fn save_bookmark(&mut self, name: impl Into<String>) {
        self.engine.save_bookmark(name);
    }

    pub fn remove_bookmark(&mut self, name: &str) -> bool {
        self.engine.remove_bookmark(name)
    }

    #[must_use]
    pub fn bookmark(&self, name: &str) -> Option<&ViewportBookmark> {
        self.engine.bookmark(name)
    }

    #[must_use]
    pub fn bookmarks(&self) -> &[ViewportBookmark] {
        self.engine.bookmarks()
    }

    /// Returns whether the name was found. The next response carries any camera and focus events.
    pub fn goto_bookmark<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        name: &str,
        transition: Option<ViewportTransition>,
    ) -> bool {
        self.sync_reduce_motion();
        let Some(effects) = self.engine.goto_bookmark(source, name, transition) else {
            return false;
        };
        self.queue_camera_effects(effects);
        true
    }

    pub fn restore_bookmark<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        bookmark: &ViewportBookmark,
        transition: Option<ViewportTransition>,
    ) {
        self.sync_reduce_motion();
        let effects = self.engine.restore_bookmark(source, bookmark, transition);
        self.queue_camera_effects(effects);
    }

    /// Unfold ancestors and center a node using the last shown viewport.
    pub fn focus_node<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        node: NodeId,
        min_zoom: f32,
        transition: Option<ViewportTransition>,
    ) {
        self.sync_reduce_motion();
        let effects = self.engine.focus_node(source, node, min_zoom, transition);
        self.queue_camera_effects(effects);
    }

    /// Begin a camera scrub that can be committed as a single navigation.
    pub fn begin_camera_preview(&mut self) -> bool {
        self.sync_reduce_motion();
        self.engine.begin_camera_preview()
    }

    #[must_use]
    pub const fn is_camera_preview_active(&self) -> bool {
        self.engine.is_camera_preview_active()
    }

    pub fn preview_viewport(&mut self, target: ViewportTransform) {
        let effects = self.engine.preview_viewport(target);
        self.queue_camera_effects(effects);
    }

    pub fn commit_camera_preview(&mut self, transition: Option<ViewportTransition>) {
        self.sync_reduce_motion();
        let effects = self.engine.commit_camera_preview(transition);
        self.queue_camera_effects(effects);
    }

    pub fn cancel_camera_preview(&mut self, transition: Option<ViewportTransition>) {
        self.sync_reduce_motion();
        let effects = self.engine.cancel_camera_preview(transition);
        self.queue_camera_effects(effects);
    }

    /// Replace the interaction profile and rebuild transient geometry on the next frame.
    pub fn reset_profile_preserving_view(&mut self, profile: CanvasProfile) {
        self.cancel_external_drag();
        self.engine.reset_profile_preserving_view(profile);
        self.sync_reduce_motion();
    }

    /// Reveal a node using the last shown viewport. Returns `None` before the first frame.
    pub fn reveal_node<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        node: NodeId,
        options: RevealOptions,
        transition: Option<ViewportTransition>,
    ) -> Option<RevealPlan> {
        self.reveal_target(source, RevealTarget::Node(node), options, transition)
    }

    /// Apply a reveal and return the plan, including the camera and visibility state to restore.
    pub fn reveal_target<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        target: RevealTarget,
        options: RevealOptions,
        transition: Option<ViewportTransition>,
    ) -> Option<RevealPlan> {
        let size = self.camera_size()?;
        self.engine.sync(source);
        let plan = self.engine.plan_reveal(source, target, size, options)?;
        let _ = self.apply_reveal_checked(source, &plan, transition);
        Some(plan)
    }

    /// Apply a previously planned reveal and queue its camera events for the next frame.
    #[must_use]
    pub fn apply_reveal_checked<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        plan: &RevealPlan,
        transition: Option<ViewportTransition>,
    ) -> RevealOutcome {
        self.sync_reduce_motion();
        let (outcome, effects) = self.engine.apply_reveal_checked(source, plan, transition);
        self.queue_camera_effects(effects);
        outcome
    }

    /// Undo the temporary fold, focus and camera changes recorded by a reveal.
    pub fn restore_reveal<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        restore: &RevealRestore,
        transition: Option<ViewportTransition>,
    ) {
        self.sync_reduce_motion();
        let effects = self.engine.restore_reveal(source, restore, transition);
        self.queue_camera_effects(effects);
    }

    /// Offset a world-space layout shift so the shifted content stays in place on screen.
    pub fn compensate_world_shift(&mut self, world_delta: CanvasPoint) {
        let effects = self.engine.compensate_world_shift(world_delta);
        self.queue_camera_effects(effects);
    }

    /// Precise part under the pointer at the end of the last frame.
    #[must_use]
    pub const fn hovered_part(&self) -> Option<CanvasPart> {
        self.hovered_part
    }

    /// Pick at an egui screen position using the displayed graph. Bounds are canvas-local.
    #[must_use]
    pub fn pick_detail<S: GraphSource + ?Sized>(&self, source: &S, pos: Pos2) -> Option<HitDetail> {
        let rect = self.last_viewport_rect?;
        if !rect.contains(pos) {
            return None;
        }
        let projection = Projection {
            rect,
            viewport: self.engine.viewport(),
        };
        Some(
            self.engine
                .hit_plan()?
                .pick_detail(self.engine.view(), source, projection.local(pos)),
        )
    }

    /// Bounds of the last painted minimap in canvas-local screen points.
    pub const fn minimap_bounds(&self) -> Option<ViewRect> {
        self.minimap_bounds
    }

    /// Bounds of the last painted minimap in egui screen coordinates.
    pub fn minimap_screen_rect(&self) -> Option<Rect> {
        let projection = Projection {
            rect: self.last_viewport_rect?,
            viewport: self.engine.viewport(),
        };
        Some(projection.screen_rect(self.minimap_bounds?))
    }

    /// Changing the camera profile cancels active gestures and camera motion.
    pub fn set_safe_insets(&mut self, insets: ViewInsets) {
        let mut profile = *self.engine.profile();
        let insets = insets.sanitized();
        if profile.camera.safe_insets != insets {
            profile.camera.safe_insets = insets;
            self.engine.set_profile(profile);
        }
    }

    pub const fn safe_insets(&self) -> ViewInsets {
        self.engine.profile().camera.safe_insets
    }

    /// Reserves canvas-local HUD rectangles for host input.
    pub fn set_occluders(&mut self, rects: Vec<ViewRect>) {
        self.engine.set_occluders(rects);
    }

    pub fn occluders(&self) -> &[ViewRect] {
        self.engine.occluders()
    }

    fn camera_size(&mut self) -> Option<ViewSize> {
        let rect = self.last_viewport_rect?;
        self.sync_reduce_motion();
        Some(ViewSize::new(rect.width(), rect.height()))
    }

    pub fn fit_bounds(
        &mut self,
        bounds: CanvasRect,
        padding_px: f32,
        transition: Option<ViewportTransition>,
    ) -> bool {
        let Some(size) = self.camera_size() else {
            return false;
        };
        self.engine.fit_bounds(bounds, size, padding_px, transition)
    }

    pub fn fit_bounds_with_insets(
        &mut self,
        bounds: CanvasRect,
        insets: ViewInsets,
        transition: Option<ViewportTransition>,
    ) -> bool {
        let Some(size) = self.camera_size() else {
            return false;
        };
        self.engine
            .fit_bounds_with_insets(bounds, size, insets, transition)
    }

    pub fn fit_view_with_insets<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        insets: ViewInsets,
        transition: Option<ViewportTransition>,
    ) -> bool {
        let Some(size) = self.camera_size() else {
            return false;
        };
        self.engine
            .fit_view_with_insets(source, size, insets, transition)
    }

    pub fn fit_nodes_with_insets<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        nodes: &[NodeId],
        insets: ViewInsets,
        transition: Option<ViewportTransition>,
    ) -> bool {
        let Some(size) = self.camera_size() else {
            return false;
        };
        self.engine
            .fit_nodes_with_insets(source, nodes, size, insets, transition)
    }

    pub fn center_on_with_insets(
        &mut self,
        world: CanvasPoint,
        zoom: f32,
        insets: ViewInsets,
        transition: Option<ViewportTransition>,
    ) -> bool {
        let Some(size) = self.camera_size() else {
            return false;
        };
        self.engine
            .center_on_with_insets(size, world, zoom, insets, transition)
    }

    pub fn back_to_content_with_insets<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        insets: ViewInsets,
        transition: Option<ViewportTransition>,
    ) -> bool {
        let Some(size) = self.camera_size() else {
            return false;
        };
        self.engine
            .back_to_content_with_insets(source, size, insets, transition)
    }

    pub fn fit_view<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        padding_px: f32,
        transition: Option<ViewportTransition>,
    ) -> bool {
        let Some(rect) = self.last_viewport_rect else {
            return false;
        };
        self.sync_reduce_motion();
        self.engine.fit_view(
            source,
            ViewSize::new(rect.width(), rect.height()),
            padding_px,
            transition,
        )
    }

    pub fn zoom_by(&mut self, factor: f32, transition: Option<ViewportTransition>) {
        let Some(rect) = self.last_viewport_rect else {
            return;
        };
        self.sync_reduce_motion();
        let _ = self.engine.zoom_by(
            ViewSize::new(rect.width(), rect.height()),
            factor,
            transition,
        );
    }

    /// Centers the camera on `world` at `zoom` (clamped to the active interaction config).
    pub fn center_on(
        &mut self,
        world: CanvasPoint,
        zoom: f32,
        transition: Option<ViewportTransition>,
    ) -> bool {
        let Some(rect) = self.last_viewport_rect else {
            return false;
        };
        self.sync_reduce_motion();
        self.engine.center_on(
            ViewSize::new(rect.width(), rect.height()),
            world,
            zoom,
            transition,
        )
    }

    pub fn set_view_collapsed<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        node: NodeId,
        collapsed: Option<bool>,
    ) -> bool {
        self.sync_reduce_motion();
        self.engine.set_view_collapsed(source, node, collapsed)
    }

    pub fn toggle_view_collapsed<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        node: NodeId,
    ) -> bool {
        self.sync_reduce_motion();
        self.engine.toggle_view_collapsed(source, node)
    }

    pub fn set_focus_root<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        root: Option<NodeId>,
    ) -> bool {
        self.engine.set_focus_root(source, root)
    }

    pub fn select_node<S: GraphSource + ?Sized>(&mut self, source: &S, node: Option<NodeId>) {
        self.engine.select_node(source, node);
    }

    #[must_use]
    pub fn capture_layout_snapshot<S: GraphSource + ?Sized>(
        &self,
        source: &S,
    ) -> FxHashMap<NodeId, CanvasPoint> {
        self.engine.capture_layout_snapshot(source)
    }

    #[must_use]
    pub fn capture_layout_rect_snapshot<S: GraphSource + ?Sized>(
        &self,
        source: &S,
    ) -> jellyflow::LayoutSnapshot {
        self.engine.capture_layout_rect_snapshot(source)
    }

    pub fn animate_layout_from<S: GraphSource + ?Sized>(
        &mut self,
        before: &FxHashMap<NodeId, CanvasPoint>,
        source: &S,
    ) -> bool {
        self.sync_reduce_motion();
        self.engine.animate_layout_from(before, source)
    }

    pub fn animate_layout_from_rect_snapshot<S: GraphSource + ?Sized>(
        &mut self,
        before: &jellyflow::LayoutSnapshot,
        source: &S,
    ) -> bool {
        self.sync_reduce_motion();
        self.engine
            .animate_layout_from_rect_snapshot(before, source)
    }

    /// Tests the last canvas viewport against live node geometry, including animated nodes.
    pub fn has_visible_nodes<S: GraphSource + ?Sized>(&mut self, source: &S) -> bool {
        let Some(rect) = self.last_viewport_rect else {
            return false;
        };
        self.engine.sync(source);
        self.engine
            .has_visible_nodes(ViewSize::new(rect.width(), rect.height()))
    }

    /// Returns true when the document has visible content entirely outside the last viewport.
    pub fn is_content_offscreen<S: GraphSource + ?Sized>(&mut self, source: &S) -> bool {
        let Some(rect) = self.last_viewport_rect else {
            return false;
        };
        self.engine.sync(source);
        self.engine
            .is_content_offscreen(ViewSize::new(rect.width(), rect.height()))
    }

    /// Returns to visible content, with a nearest-card fallback for widely separated clusters.
    pub fn back_to_content<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        padding_px: f32,
        transition: Option<ViewportTransition>,
    ) -> bool {
        let Some(rect) = self.last_viewport_rect else {
            return false;
        };
        self.sync_reduce_motion();
        self.engine.back_to_content(
            source,
            ViewSize::new(rect.width(), rect.height()),
            padding_px,
            transition,
        )
    }

    /// Advances input and renders the canvas. Card renderers may be called in a sizing pass for
    /// offscreen measurement or to resolve auto sizing around a non-zero node origin.
    pub fn show<T: GraphCommandTarget + ?Sized>(
        &mut self,
        ui: &mut Ui,
        target: &mut T,
        callbacks: &mut FlowCanvasCallbacks<'_, T>,
    ) -> FlowCanvasResponse {
        let available = ui.available_size().max(Vec2::splat(1.0));
        let (rect, response) = ui.allocate_exact_size(available, Sense::focusable_noninteractive());
        self.last_viewport_rect = Some(rect);
        let document = target.document_key();
        let canvas_id = response.id.with((ui.ctx().viewport_id(), document));
        self.engine.sync(target);
        let previous = self.last_document.replace(document);
        if previous.is_some_and(|last| last != document) {
            self.input.reset_document(&response);
        }
        self.sync_reduce_motion();
        let projection = Projection {
            rect,
            viewport: self.engine.viewport(),
        };
        if previous != Some(document) {
            self.settle.reset(projection.viewport, projection.size());
            self.viewport_settle_deadline = None;
        }
        self.sync_scene_settings(projection.size());
        let mut input =
            self.input
                .handle(&response, projection, &mut self.engine, target, callbacks);
        let pending = self
            .pending_motion_events
            .drain(..)
            .filter_map(|(key, event)| key.is_none_or(|key| key == document).then_some(event));
        input.events.splice(..0, pending);
        let viewport_settled =
            self.reconcile_viewport_settle(projection.size(), input.now, input.viewport_debounced);
        let viewport_moving = self.is_viewport_moving();

        let mut mount = self.engine.begin_frame(target, projection.size());
        let projection = Projection {
            rect,
            viewport: mount.viewport,
        };
        let card_painter = CardRenderer {
            engine: &self.engine,
            presentation: &mount.presentation,
            projection,
            is_viewport_moving: viewport_moving,
            suppress_text: input.suppress_text,
            canvas_id,
        };
        // Measure intrinsic anchored cards before mounting their widgets at the final top-left.
        // Offscreen measurements can also bring a card into the viewport on this pass.
        let anchored_cards = mount
            .backdrop_nodes
            .iter()
            .chain(&mount.foreground_nodes)
            .filter(|item| {
                item.accepts_canonical_measurement()
                    && item.origin != (0.0, 0.0)
                    && item.explicit_size.is_none()
            });
        let mut preliminary: Vec<_> = anchored_cards
            .filter_map(|item| {
                let measurement = card_painter.render(ui, target, item, callbacks, None)?;
                let size = item.sizing.resolve(Some(measurement.size), item.known_size);
                (size != item.known_size).then_some(measurement)
            })
            .collect();
        preliminary.extend(
            mount
                .measure_only_nodes
                .iter()
                .filter_map(|item| card_painter.render(ui, target, item, callbacks, None)),
        );
        if !preliminary.is_empty() {
            self.engine.finish_frame(target, mount, preliminary);
            mount = self.engine.begin_frame(target, projection.size());
        }
        let card_painter = CardRenderer {
            engine: &self.engine,
            presentation: &mount.presentation,
            projection,
            is_viewport_moving: viewport_moving,
            suppress_text: input.suppress_text,
            canvas_id,
        };
        let mut widgets = WidgetRegions::default();
        let mut measurements = Vec::new();
        let painter = ui.painter_at(rect);
        let lod = mount.lod;
        let hits = RefCell::new(jellyflow::FrameHits::default());
        let paint_layer =
            |callbacks: &mut FlowCanvasCallbacks<'_, T>, layer, frame: Option<&FramePlan>| {
                if let Some(paint) = &mut callbacks.paint_layer {
                    paint(
                        &painter,
                        target,
                        &CanvasPaintContext {
                            layer,
                            frame,
                            hits: &hits,
                            clip: painter.clip_rect(),
                            rect,
                            viewport: projection.viewport,
                            viewport_size: projection.size(),
                            lod,
                            visible_canvas: projection
                                .local_rect(rect)
                                .to_canvas_rect(projection.viewport),
                        },
                    );
                }
            };
        paint::background(&painter, projection, self.appearance);
        paint_layer(callbacks, CanvasPaintLayer::BehindBackdrop, None);
        for item in &mount.backdrop_nodes {
            measurements.extend(card_painter.render(
                ui,
                target,
                item,
                callbacks,
                Some(&mut widgets),
            ));
        }
        let backdrop_art_slot = painter.add(Shape::Noop);
        let edge_slot = painter.add(Shape::Noop);
        for item in &mount.foreground_nodes {
            measurements.extend(card_painter.render(
                ui,
                target,
                item,
                callbacks,
                Some(&mut widgets),
            ));
        }
        let mut frame = self.engine.finish_frame(target, mount, measurements);
        let projection = Projection {
            rect,
            viewport: frame.viewport,
        };
        let edge_painter = EdgePainter {
            projection,
            clip: painter.clip_rect(),
            reduce_motion: self.reduce_motion,
            appearance: self.appearance,
            time: input.now,
        };
        let mut backdrop = Vec::new();
        let mut foreground = Vec::new();
        let first_art = painter
            .ctx()
            .graphics_mut(|g| g.entry(painter.layer_id()).next_idx());
        paint_layer(callbacks, CanvasPaintLayer::AboveBackdrop, Some(&frame));
        if let Some(adorn) = callbacks.node_adornments.as_mut() {
            for &item in frame.backdrop_nodes.iter().chain(&frame.foreground_nodes) {
                let context = NodeAdornmentContext {
                    item,
                    zoom: frame.viewport.zoom,
                    viewport: frame.viewport,
                    node_rect: projection.screen_rect(item.screen_rect()),
                    hovered_slot: frame.hovered_adornment_slot(item.id),
                    hull_top_right: frame
                        .container_hull(item.id)
                        .and_then(|hull| projection.canvas(hull.top_right_anchor())),
                };
                adorn(
                    target,
                    &context,
                    &mut NodeAdornments {
                        item,
                        projection,
                        backdrop: &mut backdrop,
                        foreground: &mut foreground,
                        hits: &mut hits.borrow_mut(),
                    },
                );
            }
        }
        painter.extend(backdrop);
        insert_backdrop_art(&painter, backdrop_art_slot, first_art);
        painter.extend(foreground);
        let mut overlays = OverlayPainter {
            ui,
            canvas_id,
            projection,
            engine: &mut self.engine,
            widgets: &mut widgets,
        };
        let label_bounds =
            overlays.paint_edge_labels(target, &frame, callbacks, &mut hits.borrow_mut());
        paint_layer(callbacks, CanvasPaintLayer::AboveForeground, Some(&frame));
        let published = overlays
            .engine
            .publish_frame_hits(&mut frame, hits.into_inner());
        debug_assert!(published);
        let (edge_shapes, mut animated) = edge_painter.edges(
            target,
            overlays.engine.view(),
            &frame.edge_plan,
            &frame.presentation,
            callbacks,
            &label_bounds,
        );
        painter.set(edge_slot, Shape::Vec(edge_shapes));

        let pick_hover = |engine: &CanvasEngine| {
            input.hover_pos.map(|pos| {
                engine
                    .hit_plan()
                    .unwrap_or(&frame.hit_plan)
                    .pick_detail(engine.view(), target, projection.local(pos))
                    .part
            })
        };
        self.hovered_part = pick_hover(overlays.engine);
        let hovered = self
            .hovered_part
            .map_or(HitTarget::Background, CanvasPart::target);
        animated |= edge_painter.wire(&painter, target, &frame.presentation, callbacks);
        paint::interaction(
            &painter,
            projection,
            self.appearance,
            &frame,
            hovered,
            overlays.engine.profile().connection,
        );
        overlays.paint_chrome(target, &frame, callbacks);
        // Native chrome registers its overlays after interaction paint.
        if callbacks.selection_overlay.is_some() || callbacks.node_hover_chrome.is_some() {
            self.hovered_part = pick_hover(overlays.engine);
        }

        let minimap = frame.minimap_projection;
        self.minimap_bounds = minimap.map(|map| map.panel_rect);
        self.input.finish_frame(widgets);
        if let Some(map) = minimap {
            let mut options = self.appearance.minimap_options;
            if let Some(show) = self.appearance.minimap_style.show_edges {
                options.show_edges = show;
            }
            let scene = build_minimap_scene(
                target,
                self.engine.view(),
                &frame.presentation,
                frame.viewport_size,
                map,
                options,
            );
            paint::minimap(
                &painter,
                target,
                projection,
                map,
                scene,
                self.appearance,
                callbacks,
            );
        }
        if let (Some(payload), Some(pos)) = (self.active_external_drag(), input.hover_pos)
            && self.hovered_part != Some(CanvasPart::Occluder)
        {
            paint_drag_ghost(ui, &response, payload, pos, self.appearance);
        }

        let visible_nodes = frame.backdrop_nodes.len() + frame.foreground_nodes.len();
        let selected_nodes = self.engine.view().selection().nodes.len();
        response.widget_info(|| {
            WidgetInfo::labeled(
                Role::Region,
                true,
                format!(
                    "Jellyflow canvas, {visible_nodes} visible nodes, {selected_nodes} selected"
                ),
            )
        });
        if ui.ctx().has_accesskit_node(response.id) {
            let plan = &frame.edge_plan;
            for item in plan.resting_edges.iter().chain(&plan.elevated_edges) {
                if item.is_derived_structural()
                    && let Some(path) = item.path.path(self.engine.view())
                    && let Some(center) = projection.canvas(path.label.point)
                {
                    let bounds = Rect::from_center_size(center, Vec2::splat(12.0));
                    let branch =
                        ui.interact(bounds, canvas_id.with(item.view_edge), Sense::hover());
                    branch.widget_info(|| {
                        WidgetInfo::labeled(
                            Role::Group,
                            true,
                            format!("Branch from {} to {}", item.source, item.target),
                        )
                    });
                    // egui's WidgetInfo::selected sets toggled, not AccessKit's selection state.
                    ui.ctx()
                        .accesskit_node_builder(branch.id, |node| node.set_selected(item.selected));
                }
            }
        }
        let cursor = if matches!(hovered, HitTarget::Connect(..))
            && !frame.presentation.has_active_gesture()
        {
            jellyflow::CursorHint::Crosshair
        } else {
            input.cursor.unwrap_or(frame.presentation.cursor)
        };
        if self.engine.captured_button().is_some()
            || self.active_external_drag().is_some()
            || (response.contains_pointer()
                && !input.yields_cursor
                && ui.ctx().dragged_id().is_none())
        {
            ui.ctx().set_cursor_icon(input::cursor_icon(cursor));
        }
        if input.focused && (self.engine.needs_tick() || animated) {
            ui.ctx().request_repaint();
        } else if input.focused
            && let Some(deadline) = self.viewport_settle_deadline
        {
            let remaining = (deadline - input.now).max(0.001);
            ui.ctx().request_repaint_after(
                Duration::try_from_secs_f32(remaining as f32).unwrap_or(Duration::MAX),
            );
        }
        let mut paste_requests = input.paste_requests.into_iter();
        FlowCanvasResponse {
            response,
            events: input.events,
            changed: input.changed,
            paste_request: paste_requests.next(),
            paste_images: input.paste_images,
            additional_paste_requests: paste_requests.collect(),
            drop_handled: input.drop_handled,
            animated,
            hovered_part: self.hovered_part,
            viewport_settled,
            external_release: input.external_release,
        }
    }

    fn reconcile_viewport_settle(
        &mut self,
        size: ViewSize,
        now: f64,
        debounce: bool,
    ) -> Option<ViewportSettled> {
        let viewport = self.engine.viewport();
        let lod = self.engine.lod();
        let moving = self.engine.is_viewport_moving();
        match self.settle.reconcile(viewport, size, lod, moving, debounce) {
            ViewportSettleAction::ScheduleAfterSecs(secs) => {
                self.viewport_settle_deadline = Some(now + f64::from(secs));
            }
            ViewportSettleAction::Settled(snapshot) => {
                self.viewport_settle_deadline = None;
                return Some(snapshot);
            }
            _ if !self.settle.is_pending() => self.viewport_settle_deadline = None,
            _ if self
                .viewport_settle_deadline
                .is_some_and(|deadline| now + 1e-4 >= deadline) =>
            {
                self.viewport_settle_deadline = None;
                return self.settle.on_timer_elapsed(viewport, size, lod, moving);
            }
            _ => {}
        }
        None
    }

    // A helper can sync a replacement document before its first show. Deliver only
    // that document's events, including focus changes made before the frame.
    fn queue_camera_effects(&mut self, effects: jellyflow::CanvasEffects) {
        let key = self.engine.document_key();
        self.pending_motion_events
            .extend(effects.events.into_iter().map(|event| (key, event)));
    }

    fn sync_reduce_motion(&mut self) {
        if self.engine.reduce_motion() != self.reduce_motion {
            // Camera helpers may synchronize the preference between two show calls.
            let effects = self
                .engine
                .set_reduce_motion_with_effects(self.reduce_motion);
            self.queue_camera_effects(effects);
        }
    }

    fn sync_scene_settings(&mut self, viewport: ViewSize) {
        let scene = self.engine.profile().scene;
        // Changing the override cancels a frozen core projection. Defer style changes until release.
        if self.input.captured_minimap && self.engine.captured_button().is_some() {
            return;
        }
        let style = self.appearance.minimap_style;
        let size = style.size.unwrap_or(self.appearance.minimap_size);
        let min = style.min_viewport.unwrap_or_else(|| {
            if scene.minimap_min_viewport == SceneSettings::default().minimap_min_viewport {
                self.appearance.minimap_min_viewport
            } else {
                vec2(
                    scene.minimap_min_viewport.width,
                    scene.minimap_min_viewport.height,
                )
            }
        });
        let insets = style.insets.or(scene.minimap_insets).or_else(|| {
            scene
                .minimap_margin_px
                .is_finite()
                .then(|| ViewInsets::all(scene.minimap_margin_px))
        });
        let panel = insets.and_then(|insets| {
            resolve_minimap_panel_rect(
                viewport,
                self.appearance.minimap,
                ViewSize::new(size.x, size.y),
                ViewSize::new(min.x, min.y),
                insets,
            )
        });
        self.engine.set_minimap_override(
            Some(panel),
            Some(self.appearance.minimap_style.inner_padding_px),
        );
    }
}

// Only FullOutput is free of live ShapeIdx references. Move multi-clip art
// there, after egui has finished updating foreground widgets and text ranges.
#[derive(Default)]
struct BackdropOrder;

struct BackdropRange {
    offset: usize,
    count: usize,
}

impl egui::Plugin for BackdropOrder {
    fn debug_name(&self) -> &'static str {
        "Jellyflow backdrop order"
    }

    fn output_hook(&mut self, _: &egui::Context, output: &mut egui::FullOutput) {
        let shapes = &mut output.shapes;
        for i in 0..shapes.len() {
            if let Shape::Callback(marker) = &shapes[i].shape
                && let Some(&BackdropRange { offset, count }) = marker.callback.downcast_ref()
            {
                shapes[i].shape = Shape::Noop;
                shapes[i..i + offset + count].rotate_right(count);
            }
        }
    }
}

fn insert_backdrop_art(
    painter: &egui::Painter,
    slot: egui::layers::ShapeIdx,
    first: egui::layers::ShapeIdx,
) {
    use egui::layers::ShapeIdx;
    let range = painter.ctx().graphics_mut(|graphics| {
        let list = graphics.entry(painter.layer_id());
        let end = list.next_idx().0;
        {
            let mut entries = list.all_entries().skip(first.0);
            let first_entry = entries.next()?;
            if entries.any(|entry| {
                entry.clip_rect != first_entry.clip_rect
                    || entry.transform_after_tessellation
                        != first_entry.transform_after_tessellation
            }) {
                return Some(BackdropRange {
                    offset: first.0 - slot.0,
                    count: end - first.0,
                });
            }
        }
        // A single clip fits in the reserved slot, without a post-pass move.
        let mut art = Vec::with_capacity(end - first.0);
        for i in first.0..end {
            list.mutate_shape(ShapeIdx(i), |entry| {
                art.push(std::mem::replace(&mut entry.shape, Shape::Noop));
            });
        }
        let mut entry = egui::epaint::ClippedShape::new(Rect::NOTHING, Shape::Noop);
        list.mutate_shape(first, |source| std::mem::swap(source, &mut entry));
        entry.shape = if art.len() == 1 {
            art.pop().unwrap()
        } else {
            Shape::Vec(art)
        };
        list.mutate_shape(slot, |reserved| *reserved = entry);
        None
    });
    if let Some(range) = range {
        painter.ctx().plugin_or_default::<BackdropOrder>();
        painter.set(
            slot,
            Shape::Callback(egui::PaintCallback {
                rect: painter.clip_rect(),
                callback: std::sync::Arc::new(range),
            }),
        );
    }
}

impl OverlayPainter<'_> {
    fn paint_edge_labels<T: GraphSource + ?Sized>(
        &mut self,
        source: &T,
        frame: &FramePlan,
        callbacks: &mut FlowCanvasCallbacks<'_, T>,
        hits: &mut jellyflow::FrameHits,
    ) -> paint::LabelBounds {
        let projection = self.projection;
        let zoom = frame.viewport.zoom;
        let mut bounds = paint::LabelBounds::default();
        for &item in &frame.edge_labels {
            let Some(overlay) = callbacks.edge_label.as_mut() else {
                hits.push_label(item.edge, item.label_index, None);
                continue;
            };
            let edge = source.edge(item.edge);
            let text = match edge
                .as_ref()
                .and_then(|edge| edge.label_at(item.label_index))
            {
                Some((text, _)) => text,
                None if item.label_index == 0 && edge.is_some() => "",
                None => {
                    hits.push_label(item.edge, item.label_index, None);
                    continue;
                }
            };
            let center = projection.screen(item.screen_pos);
            let mut context = EdgeLabelContext {
                item,
                zoom,
                rect: Rect::from_center_size(center, Vec2::ZERO),
                text: text.to_owned(),
            };
            let size = overlay
                .size_resolver
                .as_mut()
                .map_or(overlay.size, |resolve| {
                    resolve(self.ui.painter(), source, &context)
                });
            if !size.is_finite() || size.min_elem() <= 0. {
                hits.push_label(item.edge, item.label_index, None);
                continue;
            }
            let rect = projection.clamp_to_canvas(Rect::from_center_size(center, size), 4.0);
            context.rect = rect;
            let id = self
                .canvas_id
                .with(("edge-label", item.edge, item.label_index));
            let Some(mut child) = self.overlay_ui(id, rect) else {
                hits.push_label(item.edge, item.label_index, None);
                continue;
            };
            // An observer alone must not claim the overlay rectangle.
            let layer = child.layer_id();
            child.style_mut().interaction.selectable_labels = false;
            let before = child
                .ctx()
                .graphics(|g| g.get(layer).map_or(0, |list| list.next_idx().0));
            (overlay.render)(&mut child, source, context);
            let painted = child.ctx().graphics(|g| {
                g.get(layer).is_some_and(|list| {
                    list.all_entries().skip(before).any(|entry| {
                        entry
                            .clip_rect
                            .intersects(entry.shape.visual_bounding_rect())
                    })
                })
            });
            let interactive = self.track_label_widgets(&child);
            let raw = (painted || interactive).then(|| projection.local_rect(rect));
            hits.push_label(item.edge, item.label_index, raw);
            if let Some(raw) = raw {
                bounds.entry(item.edge).or_default().push(raw);
            }
        }
        bounds
    }

    // Passive space selects the edge. Only interactive widgets added by the label own clicks.
    fn track_label_widgets(&mut self, child: &Ui) -> bool {
        let clip = child.clip_rect();
        child.ctx().viewport(|viewport| {
            let widgets = &viewport.this_pass.widgets;
            let Some((layer, start)) = widgets.order(child.unique_id()) else {
                return false;
            };
            let Some((_, entries)) = widgets.layers().find(|(id, _)| **id == layer) else {
                return false;
            };
            let mut interactive = false;
            for widget in &entries[start + 1..] {
                let rect = widget.interact_rect.intersect(clip);
                if widget.enabled && widget.sense.interactive() && rect.is_positive() {
                    interactive = true;
                    self.widgets.push(rect, Some(widget.id), None);
                }
            }
            interactive
        })
    }

    fn paint_chrome<T: GraphSource + ?Sized>(
        &mut self,
        source: &T,
        frame: &FramePlan,
        callbacks: &mut FlowCanvasCallbacks<'_, T>,
    ) {
        let projection = self.projection;
        let zoom = frame.viewport.zoom;
        let safe = self.engine.safe_viewport_rect(frame.viewport_size);
        let size = |v: Vec2| ViewSize::new(v.x, v.y);
        if let Some(overlay) = callbacks.selection_overlay.as_mut()
            && let Some(sel_bounds) = frame.selection_screen_bounds
            && let Some(panel) = frame.place_selection_overlay(safe, size(overlay.size), 6.)
        {
            let selected_nodes: Vec<_> = self
                .engine
                .view()
                .selection()
                .nodes
                .iter()
                .copied()
                .collect();
            if !selected_nodes.is_empty() {
                let bounds = projection.screen_rect(sel_bounds);
                let rect = projection.screen_rect(panel);
                self.paint(
                    "selection-overlay",
                    rect,
                    OverlayInput::Canvas(None),
                    source,
                    overlay,
                    SelectionOverlayContext {
                        selected_nodes,
                        bounds,
                        rect,
                        zoom,
                    },
                );
            }
        }
        if let Some(overlay) = callbacks.node_hover_chrome.as_mut()
            && let Some((node, owner_rect, panel)) =
                frame.place_node_hover_chrome(safe, size(overlay.size), 6.)
            && let Some(item) = frame
                .foreground_nodes
                .iter()
                .chain(&frame.backdrop_nodes)
                .find(|item| item.id == node)
        {
            let rect = projection.screen_rect(panel);
            self.paint(
                ("node-hover-chrome", node),
                rect,
                OverlayInput::Canvas(Some((node, owner_rect))),
                source,
                overlay,
                NodeHoverChromeContext {
                    item: *item,
                    rect,
                    zoom,
                },
            );
        }
        if let Some(overlay) = callbacks.edge_hover_action.as_mut()
            && let Some((edge, midpoint, panel)) =
                frame.place_edge_hover_action(safe, size(overlay.size))
        {
            let rect = projection.screen_rect(panel);
            self.paint(
                ("edge-hover-action", edge),
                rect,
                OverlayInput::Child,
                source,
                overlay,
                EdgeHoverActionContext {
                    edge,
                    screen_pos: projection.screen(midpoint),
                    rect,
                    zoom,
                },
            );
        }
    }
}

struct CardRenderer<'a> {
    engine: &'a CanvasEngine,
    presentation: &'a InteractionPresentation,
    projection: Projection,
    is_viewport_moving: bool,
    suppress_text: bool,
    canvas_id: Id,
}

impl CardRenderer<'_> {
    fn render<T: GraphCommandTarget + ?Sized>(
        &self,
        ui: &mut Ui,
        source: &T,
        item: &NodeLayoutItem,
        callbacks: &mut FlowCanvasCallbacks<'_, T>,
        widgets: Option<&mut WidgetRegions>,
    ) -> Option<NodeMeasurement> {
        let sizing_pass = widgets.is_none();
        let projection = self.projection;
        let origin = projection.screen(item.screen_top_left);
        let init_size = vec2(
            item.screen_size.width.max(1.0),
            item.screen_size.height.max(1.0),
        );
        let node_rect = Rect::from_min_size(origin, init_size);
        let zoom = projection.viewport.zoom.max(0.001);
        let compatibility = |port| self.engine.port_compatibility(source, port);
        let mut ctx = NodeRenderContext {
            item: *item,
            zoom,
            viewport: projection.viewport,
            rect: node_rect,
            hovered_connect_side: match self.presentation.hovered_target {
                HitTarget::Connect(node, side) if node == item.id => Some(side),
                _ => None,
            },
            is_connection_target: self
                .presentation
                .connection_preview
                .as_ref()
                .and_then(|wire| wire.target.as_ref())
                .is_some_and(|(end, _)| end.node == item.id),
            editing: self.engine.editing_node() == Some(item.id),
            is_dragged: self.presentation.dragging_nodes.contains(&item.id),
            is_drag_root: self.presentation.drag_roots.contains(&item.id),
            is_viewport_moving: self.is_viewport_moving,
            suppress_text: self.suppress_text,
            ports: PortMeasurement::Empty,
            widgets: WidgetRegions::default(),
            accessible_label: None,
            port_enabled: &|port| {
                item.lod != NodeLod::Overview
                    && !source.policy().is_read_only()
                    && matches!(
                        self.engine.tool_mode(),
                        ToolMode::Select | ToolMode::Connect
                    )
                    && source.port(port).is_some_and(|p| p.node == item.id)
            },
            compatibility: &compatibility,
        };
        let canonical = item.accepts_canonical_measurement();
        let extent = |axis, known: f32, available: f32| {
            if matches!(axis, AxisSize::Fixed { .. }) || !canonical {
                known
            } else {
                available.max(known)
            }
        };
        let child_rect = Rect::from_min_size(
            origin,
            vec2(
                extent(item.sizing.width, init_size.x, projection.rect.width()),
                extent(item.sizing.height, init_size.y, projection.rect.height()),
            ),
        );
        let mut builder = UiBuilder::new()
            .id_salt(self.canvas_id.with(("node", item.id, sizing_pass)))
            .max_rect(child_rect);
        if sizing_pass {
            builder = builder.sizing_pass().invisible();
        }
        let clip_rect = projection.rect.intersect(ui.clip_rect());
        let mut child_ui = ui.new_child(builder);
        let spacing = child_ui.spacing_mut();
        spacing.item_spacing *= zoom;
        spacing.button_padding *= zoom;
        spacing.interact_size *= zoom;
        spacing.indent *= zoom;
        child_ui.set_clip_rect(clip_rect);
        (callbacks.node)(&mut child_ui, source, &mut ctx);
        let used = child_ui.min_rect();
        let child_id = child_ui.unique_id();
        drop(child_ui);

        if let Some(widgets) = widgets {
            widgets.extend_clipped(ctx.widgets, clip_rect);
            if let Some(response) = ui.ctx().read_response(child_id) {
                let base = ctx
                    .accessible_label
                    .filter(|label| !label.is_empty())
                    .unwrap_or_else(|| format!("Node {}", item.id));
                let label = format_node_accessible_label(&base, item);
                response.widget_info(|| WidgetInfo::labeled(Role::Group, true, label.clone()));
                ui.ctx()
                    .accesskit_node_builder(child_id, |node| node.set_selected(item.selected));
            }
        }
        if !canonical {
            return None;
        }
        let measure = |axis: AxisSize, used: f32| {
            axis.fixed_value().unwrap_or_else(|| (used / zoom).max(1.0))
        };
        let size = CanvasSize::new(
            measure(item.sizing.width, used.width()),
            measure(item.sizing.height, used.height()),
        );
        size.is_positive_finite()
            .then_some(NodeMeasurement::new(item.id, size, ctx.ports))
    }
}

struct OverlayPainter<'a> {
    ui: &'a mut Ui,
    canvas_id: Id,
    projection: Projection,
    engine: &'a mut CanvasEngine,
    widgets: &'a mut WidgetRegions,
}

enum OverlayInput {
    Canvas(Option<(NodeId, jellyflow::ViewRect)>),
    /// Edge widgets leave hover ownership with the underlying wire.
    Child,
}

impl OverlayPainter<'_> {
    fn overlay_ui(&mut self, id: Id, rect: Rect) -> Option<Ui> {
        let clip = rect
            .intersect(self.projection.rect)
            .intersect(self.ui.clip_rect());
        if !clip.is_positive() {
            return None;
        }
        let mut child = self
            .ui
            .new_child(UiBuilder::new().id_salt(id).max_rect(rect));
        child.set_clip_rect(clip);
        Some(child)
    }

    fn paint<S: GraphSource + ?Sized, C>(
        &mut self,
        salt: impl egui::AsIdSalt,
        rect: Rect,
        input: OverlayInput,
        source: &S,
        overlay: &mut ScreenOverlay<'_, S, C>,
        context: C,
    ) {
        let id = self.canvas_id.with(salt);
        let Some(mut child) = self.overlay_ui(id, rect) else {
            return;
        };
        let clip = child.clip_rect();
        match input {
            OverlayInput::Canvas(owner) => self.engine.register_overlay(
                OverlayId::new(id.value()),
                self.projection.local_rect(clip),
                owner,
            ),
            OverlayInput::Child => self.widgets.push(clip, None, None),
        }
        (overlay.render)(&mut child, source, context);
    }
}

fn paint_drag_ghost(
    ui: &Ui,
    response: &Response,
    payload: &ExternalDragPayload,
    pos: Pos2,
    appearance: CanvasAppearance,
) {
    let painter = ui.ctx().layer_painter(egui::LayerId::new(
        Order::Tooltip,
        response.id.with("jellyflow-external-drag-ghost"),
    ));
    let galley = painter.layout_no_wrap(
        payload.label.clone(),
        FontId::proportional(11.5),
        Color32::WHITE,
    );
    let origin = pos + vec2(14.0, 14.0);
    let rect = Rect::from_min_size(origin, galley.size() + vec2(18.0, 10.0));
    painter.rect(
        rect,
        6,
        Color32::from_rgba_unmultiplied(30, 42, 66, 232),
        Stroke::new(1.2, appearance.theme.accent),
        StrokeKind::Inside,
    );
    painter.galley(origin + vec2(9.0, 5.0), galley, Color32::WHITE);
}

fn format_node_accessible_label(base: &str, item: &NodeLayoutItem) -> String {
    let mut parts = Vec::new();
    if item.selected {
        parts.push("selected");
    }
    if item.collapsed {
        parts.push("collapsed");
    }
    if item.muted {
        parts.push("muted");
    }
    if item.locked {
        parts.push("locked");
    }
    if parts.is_empty() {
        base.to_owned()
    } else {
        format!("{base} ({})", parts.join(", "))
    }
}
