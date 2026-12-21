mod a11y;
mod camera;
mod cards;
mod frame;
mod overlays;

use std::{cell::RefCell, time::Duration};

use egui::{
    Color32, FontId, Id, Order, Pos2, Rect, Response, Role, Sense, Shape, Stroke, StrokeKind, Ui,
    UiBuilder, Vec2, WidgetInfo, vec2,
};
use jellyflow::{
    AxisSize, CanvasEngine, CanvasEvent, CanvasPaintLayer, CanvasPart, CanvasPoint, CanvasProfile,
    CanvasRect, CanvasSize, ContextMenuRequest, DEFAULT_VIEWPORT_SETTLE_DELAY_SECS, DocumentKey,
    DropIntent, DropPreview, EdgeId, EmphasisMode, FramePlan, GraphCommandTarget, GraphRevisions,
    GraphSource, HitDetail, HitTarget, HostPartId, InputBindings, InputPreset,
    InteractionPresentation, NodeId, NodeLayoutItem, NodeLod, NodeMeasurement, OverlayId,
    PortMeasurement, RevealOptions, RevealOutcome, RevealPlan, RevealRestore, RevealTarget,
    SceneSettings, ToolMode, ViewInsets, ViewRect, ViewSize, ViewportBookmark,
    ViewportSettleAction, ViewportSettleTracker, ViewportSettled, ViewportTransform,
    ViewportTransition, WireDrop, build_minimap_scene, resolve_minimap_panel_rect,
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
    last_rendered: Option<RenderedFrame>,
    last_viewport_rect: Option<Rect>,
    hovered_part: Option<CanvasPart>,
    minimap_bounds: Option<ViewRect>,
    edge_action: Option<(EdgeId, Rect)>,
    // Preserve the exact Duration supplied to the public const getter.
    settle_delay: Duration,
    settle: ViewportSettleTracker,
    viewport_settle_deadline: Option<f64>,
}

#[derive(Clone, Copy)]
struct RenderedFrame {
    frame_nr: u64,
    pass_nr: u64,
    viewport_id: egui::ViewportId,
    document: DocumentKey,
    revisions: Option<GraphRevisions>,
    scene_rev: u64,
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
            last_rendered: None,
            last_viewport_rect: None,
            hovered_part: None,
            minimap_bounds: None,
            edge_action: None,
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

    fn with_profile(mut self, profile: CanvasProfile) -> Self {
        self.engine.set_profile(profile);
        self.input.reset_after_gesture_cancel();
        self
    }

    #[must_use]
    pub fn with_preset(self, preset: InputPreset) -> Self {
        let mut profile = *self.engine.profile();
        profile.bindings = InputBindings::for_preset(preset);
        self.with_profile(profile)
    }

    #[must_use]
    pub fn with_context_menu(self, enabled: bool) -> Self {
        let mut profile = *self.engine.profile();
        profile.bindings.context_menu = enabled;
        self.with_profile(profile)
    }

    #[must_use]
    pub fn with_tool_mode(mut self, mode: ToolMode) -> Self {
        self.set_tool_mode(mode);
        self
    }

    #[must_use]
    pub fn with_spatial_preset(self) -> Self {
        self.with_profile(CanvasProfile::spatial_hypertext())
    }

    #[must_use]
    pub fn with_mindmap_preset(self) -> Self {
        self.with_profile(CanvasProfile::mindmap())
    }

    #[must_use]
    pub fn with_workflow_preset(self) -> Self {
        self.with_profile(CanvasProfile::workflow())
    }

    #[must_use]
    pub fn with_shader_graph_preset(self) -> Self {
        self.with_profile(CanvasProfile::shader_graph())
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
        if self.tool_mode() != mode {
            self.engine.set_tool_mode(mode);
            self.input.reset_after_gesture_cancel();
        }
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

    /// Replace the interaction profile and rebuild transient geometry on the next frame.
    pub fn reset_profile_preserving_view(&mut self, profile: CanvasProfile) {
        self.input.reset_after_gesture_cancel();
        self.engine.reset_profile_preserving_view(profile);
        self.sync_reduce_motion();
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
            self.input.reset_after_gesture_cancel();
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
        let changed = self.engine.set_focus_root(source, root);
        if changed {
            self.input.reset_after_gesture_cancel();
        }
        changed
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

    /// Advances input and renders the canvas. Card renderers may be called in a sizing pass for
    /// offscreen measurement or to resolve auto sizing around a non-zero node origin.
    pub fn show<T: GraphCommandTarget + ?Sized>(
        &mut self,
        ui: &mut Ui,
        target: &mut T,
        callbacks: &mut FlowCanvasCallbacks<'_, T>,
    ) -> FlowCanvasResponse {
        self.show_frame(ui, target, callbacks)
    }
}
