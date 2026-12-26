mod a11y;
mod camera;
mod cards;
mod commands;
mod frame;
mod overlays;
mod settings;

use std::{cell::RefCell, time::Duration};

use egui::{
    Color32, FontId, Id, Order, Pos2, Rect, Response, Role, Sense, Shape, Stroke, StrokeKind, Ui,
    UiBuilder, Vec2, WidgetInfo, vec2,
};
use jellyflow::{
    AxisSize, CanvasEngine, CanvasEvent, CanvasPaintLayer, CanvasPart, CanvasPoint, CanvasProfile,
    CanvasRect, CanvasSize, ContextMenuRequest, CustomPointerEvent,
    DEFAULT_VIEWPORT_SETTLE_DELAY_SECS, DerivedEdgeRoute, DocumentKey, DropIntent, DropPreview,
    EdgeId, EmphasisMode, FramePlan, GraphCommandTarget, GraphRevisions, GraphSource, HitDetail,
    HitTarget, HostPartId, InputBindings, InputPreset, InteractionPresentation,
    LayoutPositionSource, LayoutSnapshot, NodeId, NodeLayoutItem, NodeLod, NodeMeasurement,
    OverlayId, PortMeasurement, RevealOptions, RevealOutcome, RevealPlan, RevealRestore,
    RevealTarget, ToolMode, ViewDelta, ViewInsets, ViewPoint, ViewRect, ViewSize, ViewportBookmark,
    ViewportMetrics, ViewportSettled, ViewportTransform, ViewportTransition, WireDrop,
};
use rustc_hash::FxHashMap;

use crate::ExternalDragPayload;
use crate::input::{self, NativeInput, WidgetRegions};
use crate::node::{
    CanvasCallbacks, CanvasPaintContext, EdgeHoverActionContext, EdgeLabelContext,
    FlowCanvasCallbacks, NodeAdornmentContext, NodeAdornments, NodeHoverChromeContext,
    NodeRenderContext, ScreenOverlay, SelectionOverlayContext,
};
use crate::paint::{self, EdgePainter, Projection};
use crate::theme::CanvasAppearance;

/// A request to place an external drag payload. The host owns the payload’s graph mutation.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct ExternalDrop {
    pub payload: ExternalDragPayload,
    pub preview: DropPreview,
    pub intent: DropIntent,
    pub canvas_pos: CanvasPoint,
}

impl ExternalDrop {
    pub fn new(
        payload: ExternalDragPayload,
        preview: DropPreview,
        release_pos: CanvasPoint,
    ) -> Self {
        Self {
            payload,
            preview,
            intent: preview.intent,
            canvas_pos: preview.intent.canvas_position(release_pos),
        }
    }
}

/// Result emitted by [`FlowCanvasState::show`] for one immediate-mode frame.
#[derive(Debug)]
#[non_exhaustive]
pub struct FlowCanvasResponse {
    pub stats: jellyflow::FrameStats,
    pub response: Response,
    pub events: Vec<CanvasEvent>,
    pub changed: bool,
    /// Applied local commands in commit order, including commands issued between frames.
    pub committed_receipts: Vec<jellyflow::ChangeReceipt>,
    /// Canonical changes from both sizing and visible passes.
    pub measurement_delta: jellyflow::MeasurementDelta,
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
    /// Host tool samples in delivery order, including cancellation of a stroke on a previous document.
    pub fn custom_pointer_events(&self) -> impl Iterator<Item = CustomPointerEvent> + '_ {
        self.events.iter().filter_map(|event| match event {
            CanvasEvent::CustomPointer(pointer) => Some(*pointer),
            _ => None,
        })
    }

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
            } if id == &payload.id => {
                Some(ExternalDrop::new(payload.clone(), *preview, *release_pos))
            }
            _ => None,
        })
    }
}

/// Override individual shortcuts before looking up the pane keymap.
pub type KeyResolver = dyn Fn(jellyflow::KeySample) -> jellyflow::KeyBindingOverride;

/// Persistent state for one egui Jellyflow canvas.
pub struct FlowCanvasState {
    pub engine: CanvasEngine,
    pub appearance: CanvasAppearance,
    /// System preference, combined with the independent host motion setting.
    pub reduce_motion: bool,
    input: NativeInput,
    frame_buffers: Option<Box<FrameBuffers>>,
    minimap_scene: jellyflow::MiniMapScene,
    id_salt: Option<Id>,
    a11y_formatter: Option<std::rc::Rc<dyn jellyflow::CanvasA11yFormatter>>,
    key_resolver: Option<std::rc::Rc<KeyResolver>>,
    pending_receipts: Vec<(DocumentKey, jellyflow::ChangeReceipt)>,
    pending_motion_events: Vec<(Option<DocumentKey>, CanvasEvent)>,
    last_rendered: Option<RenderedFrame>,
    last_viewport_rect: Option<Rect>,
    canvas_id: Option<Id>,
    visible_node_ids: Vec<NodeId>,
    repaint_target: Option<RepaintTarget>,
    queued_redraw: bool,
    hovered_part: Option<CanvasPart>,
    minimap_bounds: Option<ViewRect>,
    // Preserve the exact Duration supplied to the public const getter.
    settle_delay: Duration,
    viewport_settle_deadline: Option<(u64, f64)>,
    debug_overlay: jellyflow::DebugOverlayOptions,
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

#[derive(Default)]
struct FrameBuffers {
    mount: jellyflow::MountPlan,
    frame: FramePlan,
    measurements: Vec<NodeMeasurement>,
    hits: RefCell<jellyflow::FrameHits>,
    hull_scratch: RefCell<paint::HullScratch>,
    galleys: overlays::LabelGalleys,
    labels: jellyflow::paint::EdgeLabelPass,
    label_scratch: jellyflow::paint::EdgeLabelPassScratch,
    edges: paint::EdgeBatch,
    interaction: jellyflow::paint::InteractionOverlayScene,
    drop_preview: jellyflow::paint::DropPreviewScene,
    crossings: Vec<f32>,
    indicator_buffers: paint::IndicatorBuffers,
    placement: jellyflow::PlacementScratch,
    memory: jellyflow::OverlayPlacementMemory,
}
struct RepaintTarget {
    ctx: egui::Context,
    viewport: egui::ViewportId,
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
            frame_buffers: Default::default(),
            minimap_scene: Default::default(),
            id_salt: None,
            a11y_formatter: None,
            key_resolver: None,
            pending_receipts: Vec::new(),
            pending_motion_events: Vec::new(),
            last_rendered: None,
            last_viewport_rect: None,
            canvas_id: None,
            visible_node_ids: Vec::new(),
            repaint_target: None,
            queued_redraw: false,
            hovered_part: None,
            minimap_bounds: None,
            settle_delay: Duration::from_millis(
                (DEFAULT_VIEWPORT_SETTLE_DELAY_SECS * 1000.).round() as u64,
            ),
            debug_overlay: jellyflow::DebugOverlayOptions::Off,
            viewport_settle_deadline: None,
        }
    }

    #[must_use]
    pub fn with_appearance(mut self, appearance: CanvasAppearance) -> Self {
        self.engine
            .sync_drop_preview_style(&appearance.drop_preview);
        self.appearance = appearance;
        self
    }

    #[must_use]
    pub fn with_profile(mut self, profile: CanvasProfile) -> Self {
        self.set_profile(profile);
        self
    }

    pub fn set_profile(&mut self, profile: CanvasProfile) {
        if *self.engine.profile() != profile {
            self.mutate_engine(|state| {
                let effects = state.engine.set_profile(profile);
                state.queue_effects(effects);
                state.input.reset_after_gesture_cancel();
                state.sync_scene_settings_if_known();
            });
        }
    }

    /// Use a unique salt per pane to keep canvas and child widget IDs stable.
    #[must_use]
    pub fn with_id_salt(mut self, salt: impl std::hash::Hash) -> Self {
        self.id_salt = Some(Id::unique(("jellyflow-canvas", egui::util::hash(salt))));
        self
    }

    #[must_use]
    pub fn with_a11y_formatter(
        mut self,
        formatter: impl jellyflow::CanvasA11yFormatter + 'static,
    ) -> Self {
        self.a11y_formatter = Some(std::rc::Rc::new(formatter));
        self
    }

    pub fn set_a11y_formatter(
        &mut self,
        formatter: Option<std::rc::Rc<dyn jellyflow::CanvasA11yFormatter>>,
    ) {
        self.a11y_formatter = formatter;
        self.wake_focused_canvas();
    }

    #[must_use]
    pub fn with_preset(self, preset: InputPreset) -> Self {
        self.with_input_preset(preset)
    }

    #[must_use]
    pub fn with_input_preset(mut self, preset: InputPreset) -> Self {
        self.set_input_preset(preset);
        self
    }

    #[must_use]
    pub fn with_context_menu(mut self, enabled: bool) -> Self {
        self.set_context_menu_enabled(enabled);
        self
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

    #[must_use]
    pub fn with_projected_mindmap_preset(self) -> Self {
        self.with_profile(CanvasProfile::projected_mindmap())
    }

    #[must_use]
    pub fn with_projected_outline_preset(self) -> Self {
        self.with_profile(CanvasProfile::projected_outline())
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
        self.mutate_engine(|state| state.engine.set_node_lod_override(node, lod))
    }

    pub fn clear_node_lod_overrides(&mut self) {
        self.mutate_engine(|state| state.engine.clear_node_lod_overrides());
    }

    /// After syncing the document, set a view-local hull or remove it with `None`.
    pub fn set_container_hull(
        &mut self,
        node: NodeId,
        options: Option<jellyflow::HullOptions>,
    ) -> bool {
        self.mutate_engine(|state| state.engine.set_container_hull(node, options))
    }

    /// Whether this canvas owns the current egui label selection.
    #[must_use]
    pub fn has_text_selection(&self, ctx: &egui::Context) -> bool {
        self.input.has_text_selection(ctx)
    }

    pub fn set_tool_mode(&mut self, mode: ToolMode) {
        self.mutate_engine(|state| {
            if state.tool_mode() != mode {
                let effects = state.engine.set_tool_mode(mode);
                state.queue_effects(effects);
                state.input.reset_after_gesture_cancel();
            }
        });
    }

    #[must_use]
    pub fn tool_mode(&self) -> ToolMode {
        self.engine.tool_mode()
    }

    pub fn set_emphasis_mode(&mut self, mode: EmphasisMode) -> bool {
        self.mutate_engine(|state| state.engine.set_emphasis_mode(mode))
    }

    #[must_use]
    pub fn editing_node(&self) -> Option<NodeId> {
        self.engine.editing_node()
    }

    /// Native focus ID of the canvas widget on its most recent frame.
    pub const fn canvas_id(&self) -> Option<Id> {
        self.canvas_id
    }

    pub fn has_focus(&self, ctx: &egui::Context) -> bool {
        self.canvas_id
            .is_some_and(|id| ctx.memory(|memory| memory.has_focus(id)))
    }

    pub fn request_focus(&self, ctx: &egui::Context) {
        if let Some(id) = self.canvas_id {
            ctx.memory_mut(|memory| memory.request_focus(id));
        }
    }

    pub fn begin_edit(&mut self, node: NodeId) {
        self.set_editing_node(Some(node));
    }

    pub fn end_edit(&mut self, ctx: &egui::Context) {
        self.end_edit_with_policy(ctx, jellyflow::EndEditFocusPolicy::RestoreIfOwned);
    }

    /// End the current edit. Only the owning editor may reset viewport IME state.
    /// Use RestoreIfOwned for asynchronous completion and Preserve for inspector handoff.
    pub fn end_edit_with_policy(
        &mut self,
        ctx: &egui::Context,
        policy: jellyflow::EndEditFocusPolicy,
    ) {
        if self.editing_node().is_none() {
            return;
        }
        let owned = self.input.owns_editor_focus(ctx);
        self.mutate_engine(|state| {
            let effects = state
                .engine
                .end_edit(jellyflow::EditEndReason::Host, policy, owned);
            if effects.focus == jellyflow::FocusEffect::RequestCanvas {
                state.request_focus(ctx);
            }
            state.queue_effects(effects);
        });
    }

    /// Sets the node whose editor the host is mounting, or clears edit mode when it closes.
    pub fn set_editing_node(&mut self, node: Option<NodeId>) {
        let previous = self.editing_node();
        self.mutate_engine(|state| state.engine.set_editing_node(node));
        if self.editing_node().is_some() {
            self.input.cancel_pending_paste();
            if previous != self.editing_node()
                && let Some(target) = &self.repaint_target
                && let Some(id) = self.canvas_id
                && target.viewport == target.ctx.viewport_id()
            {
                self.input.claim_editor(&target.ctx, id);
            }
        }
    }

    /// Gives a host text editor ownership of keyboard and clipboard input.
    pub fn set_external_text_editing(&mut self, active: bool) {
        if active {
            self.input.cancel_pending_paste();
        }
        self.mutate_engine(|state| {
            let effects = state.engine.set_external_text_editing(active);
            state.queue_effects(effects);
        });
    }

    #[must_use]
    pub const fn is_external_text_editing(&self) -> bool {
        self.engine.is_external_text_editing()
    }

    #[must_use]
    pub const fn is_text_editing(&self) -> bool {
        self.engine.is_text_editing()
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

    /// Change motion defaults without resetting the document or selection.
    pub fn set_motion_profile(&mut self, motion: jellyflow::MotionProfile) {
        self.mutate_engine(|state| {
            if state.engine.profile().motion != motion {
                let effects = state.engine.set_motion_profile_with_effects(motion);
                state.queue_effects(effects);
            }
        });
    }

    /// Reconcile a remote change and return its effects to the host.
    pub fn sync_remote_receipt<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        receipt: &jellyflow::ChangeReceipt,
    ) -> jellyflow::CanvasEffects {
        self.sync_reduce_motion();
        let was_visual = self.engine.wake_demand().needs_visual_frame();
        let was_minimap_dragging = self.engine.is_minimap_dragging();
        let effects = self.engine.sync_remote_receipt(source, receipt);
        self.remote_effects(was_visual, was_minimap_dragging, effects)
    }

    /// Reconcile a remote change, animating moves outside the active gesture.
    pub fn sync_remote_receipt_animated<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        receipt: &jellyflow::ChangeReceipt,
    ) -> jellyflow::CanvasEffects {
        self.sync_reduce_motion();
        let was_visual = self.engine.wake_demand().needs_visual_frame();
        let was_minimap_dragging = self.engine.is_minimap_dragging();
        let effects = self.engine.sync_remote_receipt_animated(source, receipt);
        self.remote_effects(was_visual, was_minimap_dragging, effects)
    }

    fn remote_effects(
        &mut self,
        was_visual: bool,
        was_minimap_dragging: bool,
        mut effects: jellyflow::CanvasEffects,
    ) -> jellyflow::CanvasEffects {
        let minimap_drag_ended = was_minimap_dragging && !self.engine.is_minimap_dragging();
        if minimap_drag_ended && self.sync_scene_settings_if_known() {
            effects.redraw = true;
        }
        if effects.capture == jellyflow::PointerCaptureEffect::Release {
            self.input.reset_after_gesture_cancel();
        }
        let redraw = std::mem::take(&mut self.queued_redraw) || effects.redraw;
        self.wake_for_motion(was_visual, redraw || !self.wake_demand().is_idle());
        effects
    }

    /// Toggle non-interactive diagnostics on the canvas.
    pub fn set_debug_overlay(&mut self, overlay: jellyflow::DebugOverlayOptions) {
        if self.debug_overlay != overlay {
            self.debug_overlay = overlay;
            self.wake_focused_canvas();
        }
    }

    #[must_use]
    pub const fn debug_overlay(&self) -> jellyflow::DebugOverlayOptions {
        self.debug_overlay
    }

    #[must_use]
    pub fn diagnostics(&self) -> jellyflow::CanvasDiagnostics {
        self.engine.diagnostics()
    }

    /// Replace the interaction profile and rebuild transient geometry on the next frame.
    pub fn reset_profile_preserving_view(&mut self, profile: CanvasProfile) {
        self.mutate_engine(|state| {
            state.input.reset_after_gesture_cancel();
            state.engine.reset_profile_preserving_view(profile);
            state
                .engine
                .set_viewport_settle_delay_secs(state.settle_delay.as_secs_f32());
            state.viewport_settle_deadline = None;
            state.sync_scene_settings_if_known();
        });
    }

    fn queue_events(&mut self, events: Vec<CanvasEvent>) {
        let document = self.engine.document_key();
        self.pending_motion_events
            .extend(events.into_iter().map(|event| {
                // A custom stroke carries its own document and must terminate even after a switch.
                let owner = if matches!(event, CanvasEvent::CustomPointer(_)) {
                    None
                } else {
                    document
                };
                (owner, event)
            }));
    }

    fn drain_engine_events(&mut self) {
        let effects = self.engine.take_pending_effects();
        self.queue_effects(effects);
    }

    /// Precise part under the pointer at the end of the last frame.
    #[must_use]
    pub const fn hovered_part(&self) -> Option<CanvasPart> {
        self.hovered_part
    }

    /// Pick at an egui screen position using the displayed graph. Bounds are canvas-local.
    #[must_use]
    pub fn pick_detail<S: GraphSource + ?Sized>(&self, source: &S, pos: Pos2) -> Option<HitDetail> {
        let projection = self.projection()?;
        if !projection.rect.contains(pos) {
            return None;
        }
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
        self.view_rect_to_screen(self.minimap_bounds?)
    }

    fn projection(&self) -> Option<Projection> {
        Some(Projection {
            rect: self.last_viewport_rect?,
            viewport: self.engine.viewport(),
        })
    }

    /// Projects a world point to egui screen coordinates using the last shown canvas bounds.
    pub fn canvas_to_screen(&self, point: CanvasPoint) -> Option<Pos2> {
        self.projection()?
            .canvas(point)
            .filter(|pos| pos.is_finite())
    }

    /// Unprojects an egui screen point into canvas space.
    pub fn screen_to_canvas(&self, point: Pos2) -> Option<CanvasPoint> {
        self.screen_to_view(point)?
            .to_canvas_point(self.engine.viewport())
    }

    /// Translates a point relative to the canvas widget into egui screen coordinates.
    pub fn view_to_screen(&self, point: ViewPoint) -> Option<Pos2> {
        let pos = self.projection()?.screen(point);
        pos.is_finite().then_some(pos)
    }

    /// Translates an egui screen point into coordinates relative to the canvas widget.
    pub fn screen_to_view(&self, point: Pos2) -> Option<ViewPoint> {
        let pos = self.projection()?.local(point);
        pos.is_finite().then_some(pos)
    }

    pub fn canvas_rect_to_screen(&self, rect: CanvasRect) -> Option<Rect> {
        self.view_rect_to_screen(rect.to_view_rect(self.engine.viewport())?)
    }

    pub fn view_rect_to_screen(&self, rect: ViewRect) -> Option<Rect> {
        let screen = self.projection()?.screen_rect(rect);
        (rect.is_positive_finite() && screen.is_finite()).then_some(screen)
    }

    /// Updates the safe area in place and wakes the focused canvas if auto-pan starts.
    pub fn set_safe_insets(&mut self, insets: ViewInsets) {
        self.mutate_engine(|state| state.engine.set_safe_insets(insets));
    }

    fn wake_for_motion(&mut self, was_visual: bool, redraw: bool) {
        let started = !was_visual && self.engine.wake_demand().needs_visual_frame();
        if started && self.engine.captured_button().is_none() {
            self.input.clear_timebase();
        }
        if started || redraw {
            self.wake_focused_canvas();
        }
    }

    fn wake_focused_canvas(&self) {
        if let Some(target) = &self.repaint_target
            && target.ctx.input_for(target.viewport, |input| {
                input.focused && input::window_focused(&input.raw)
            })
        {
            target.ctx.request_repaint_of(target.viewport);
        }
    }

    pub const fn safe_insets(&self) -> ViewInsets {
        self.engine.profile().camera.safe_insets
    }

    pub fn set_input_bindings(&mut self, bindings: InputBindings) -> bool {
        self.mutate_engine(|state| state.engine.set_input_bindings(bindings))
    }

    pub fn set_input_preset(&mut self, preset: InputPreset) -> bool {
        self.set_input_bindings(InputBindings::for_preset(preset))
    }

    pub fn set_context_menu_enabled(&mut self, enabled: bool) -> bool {
        self.mutate_engine(|state| state.engine.set_context_menu_enabled(enabled))
    }

    pub fn set_grid_snap(&mut self, snap: Option<CanvasSize>) -> bool {
        self.mutate_engine(|state| state.engine.set_grid_snap(snap))
    }

    pub fn set_alignment_snap(&mut self, tolerance_px: Option<f32>) -> bool {
        self.mutate_engine(|state| state.engine.set_alignment_snap(tolerance_px))
    }

    pub fn set_show_bend_handles(&mut self, show: bool) -> bool {
        self.mutate_engine(|state| state.engine.set_show_bend_handles(show))
    }

    /// Sets bounds for host-painted world content in the currently synced document.
    pub fn set_extra_content_bounds(&mut self, bounds: Option<CanvasRect>) -> bool {
        self.mutate_engine(|state| state.engine.set_extra_content_bounds(bounds))
    }

    #[must_use]
    pub const fn extra_content_bounds(&self) -> Option<CanvasRect> {
        self.engine.extra_content_bounds()
    }

    /// Reserves canvas-local HUD rectangles for host input.
    pub fn set_occluders(&mut self, rects: &[ViewRect]) -> bool {
        self.mutate_engine(|state| state.engine.set_occluders(rects))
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
        self.set_view_collapsed_with_animation(source, node, collapsed, true)
    }

    pub fn set_view_collapsed_with_animation<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        node: NodeId,
        collapsed: Option<bool>,
        animate: bool,
    ) -> bool {
        self.mutate_document(source, |state| {
            state
                .engine
                .set_view_collapsed_with_animation(source, node, collapsed, animate)
        })
    }

    pub fn toggle_view_collapsed<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        node: NodeId,
    ) -> bool {
        self.mutate_document(source, |state| {
            state.engine.toggle_view_collapsed(source, node)
        })
    }

    pub fn set_view_container_collapsed_with_animation<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        container: NodeId,
        collapsed: Option<bool>,
        animate: bool,
    ) -> bool {
        self.mutate_document(source, |state| {
            state
                .engine
                .set_view_container_collapsed_with_animation(source, container, collapsed, animate)
        })
    }

    pub fn toggle_view_container_collapsed<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        container: NodeId,
        animate: bool,
    ) -> bool {
        self.mutate_document(source, |state| {
            let collapsed = state.engine.view().is_container_collapsed(container);
            let can_toggle = collapsed
                || source.node(container).is_some_and(|node| node.is_container)
                || !state.engine.view().container_children(container).is_empty();
            can_toggle
                && state.engine.set_view_container_collapsed_with_animation(
                    source,
                    container,
                    Some(!collapsed),
                    animate,
                )
        })
    }

    pub fn set_view_hidden_nodes<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        hidden: impl IntoIterator<Item = NodeId>,
    ) -> bool {
        self.mutate_document(source, |state| {
            state.engine.set_view_hidden_nodes(source, hidden)
        })
    }

    pub fn clear_view_hidden_nodes<S: GraphSource + ?Sized>(&mut self, source: &S) -> bool {
        self.mutate_document(source, |state| state.engine.clear_view_hidden_nodes(source))
    }

    /// Overrides the folded header size for one container in this view.
    /// Pass `None` to fall back to `SceneSettings::collapsed_container_sizing`.
    pub fn set_collapsed_container_size<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        container: NodeId,
        size: Option<jellyflow::CanvasSize>,
    ) -> bool {
        self.mutate_document(source, |state| {
            state
                .engine
                .set_collapsed_container_size(source, container, size)
        })
    }

    pub fn set_derived_edge_routes<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        routes: impl IntoIterator<Item = DerivedEdgeRoute>,
    ) -> bool {
        self.mutate_document(source, |state| {
            state.engine.set_derived_edge_routes(source, routes)
        })
    }

    pub fn clear_derived_edge_routes<S: GraphSource + ?Sized>(&mut self, source: &S) -> bool {
        self.mutate_document(source, |state| {
            state.engine.clear_derived_edge_routes(source)
        })
    }

    pub fn set_focus_root<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        root: Option<NodeId>,
    ) -> bool {
        let changed =
            self.mutate_document(source, |state| state.engine.set_focus_root(source, root));
        if changed {
            self.input.reset_after_gesture_cancel();
        }
        changed
    }

    /// IDs mounted on the last frame, including overscan.
    pub fn visible_node_ids(&self) -> Vec<NodeId> {
        self.visible_node_ids.clone()
    }

    pub fn set_branch_layout_mode(&mut self, mode: jellyflow::BranchLayoutMode) {
        self.mutate_engine(|state| state.engine.set_branch_layout_mode(mode));
    }

    /// Synchronizes the document and reduced motion before a custom engine update.
    pub fn with_engine_mut<S: GraphSource + ?Sized, R>(
        &mut self,
        source: &S,
        update: impl FnOnce(&mut CanvasEngine, &S) -> R,
    ) -> R {
        self.mutate_document(source, |state| update(&mut state.engine, source))
    }

    /// Mutates the core `CanvasEngine` and queues the returned `CanvasEffects` so
    /// committed receipts, events, minimap reconciliation, and repaint wakes publish cleanly.
    pub fn with_engine_effects<R>(
        &mut self,
        update: impl FnOnce(&mut CanvasEngine) -> (R, jellyflow::CanvasEffects),
    ) -> R {
        self.mutate_engine(|state| {
            let (result, effects) = update(&mut state.engine);
            state.queue_effects(effects);
            result
        })
    }

    /// Runs a host layout edit and animates from the live pre-edit rectangles.
    pub fn apply_layout_animated<T: GraphCommandTarget + ?Sized, R>(
        &mut self,
        target: &mut T,
        update: impl FnOnce(&mut T) -> R,
    ) -> R {
        self.mutate_engine(|state| {
            state.engine.sync(target);
            let before = state.engine.capture_layout_rect_snapshot(target);
            let result = update(target);
            state
                .engine
                .animate_layout_from_rect_snapshot(&before, target);
            result
        })
    }

    #[must_use]
    pub fn capture_layout_snapshot<S: GraphSource + ?Sized>(&self, source: &S) -> LayoutSnapshot {
        self.engine.capture_layout_snapshot(source)
    }

    #[must_use]
    pub fn capture_layout_rect_snapshot<S: GraphSource + ?Sized>(
        &self,
        source: &S,
    ) -> LayoutSnapshot {
        self.engine.capture_layout_rect_snapshot(source)
    }

    pub fn animate_layout_from<S: GraphSource + ?Sized, B: LayoutPositionSource + ?Sized>(
        &mut self,
        before: &B,
        source: &S,
    ) -> bool {
        self.mutate_document(source, |state| {
            state.engine.animate_layout_from(before, source)
        })
    }

    pub fn animate_layout_from_rect_snapshot<S: GraphSource + ?Sized>(
        &mut self,
        before: &LayoutSnapshot,
        source: &S,
    ) -> bool {
        self.mutate_document(source, |state| {
            state
                .engine
                .animate_layout_from_rect_snapshot(before, source)
        })
    }

    pub fn spawn_layout_from<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        anchor_node: NodeId,
        revealed: impl IntoIterator<Item = NodeId>,
    ) {
        self.mutate_document(source, |state| {
            state
                .engine
                .spawn_layout_from(source, anchor_node, revealed)
        });
    }

    /// Render with a stable identity independent of sibling widget allocation order.
    pub fn show_with_id<'a, T: GraphCommandTarget + ?Sized + 'a>(
        &mut self,
        ui: &mut Ui,
        salt: impl std::hash::Hash,
        target: &mut T,
        callbacks: &mut impl CanvasCallbacks<'a, T>,
    ) -> FlowCanvasResponse {
        let id = Id::unique(("jellyflow-canvas", egui::util::hash(salt)));
        self.show_inner(ui, Some(id), target, callbacks)
    }

    /// Advances input and renders the canvas. Card renderers may be called in a sizing pass for
    /// offscreen measurement or to resolve auto sizing around a non-zero node origin.
    pub fn show<'a, T: GraphCommandTarget + ?Sized + 'a>(
        &mut self,
        ui: &mut Ui,
        target: &mut T,
        callbacks: &mut impl CanvasCallbacks<'a, T>,
    ) -> FlowCanvasResponse {
        self.show_inner(ui, self.id_salt, target, callbacks)
    }

    fn show_inner<'a, T: GraphCommandTarget + ?Sized + 'a>(
        &mut self,
        ui: &mut Ui,
        id: Option<Id>,
        target: &mut T,
        callbacks: &mut impl CanvasCallbacks<'a, T>,
    ) -> FlowCanvasResponse {
        self.drain_engine_events();
        self.queued_redraw = false;
        let (callbacks, minimap_overlay) = callbacks.parts();
        let response = self.show_frame(ui, id, target, callbacks, minimap_overlay);
        self.repaint_target = Some(RepaintTarget {
            ctx: ui.ctx().clone(),
            viewport: ui.ctx().viewport_id(),
        });
        response
    }
}
