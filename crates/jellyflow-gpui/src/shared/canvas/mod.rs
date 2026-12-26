//! Retained native view of a Jellyflow canvas engine.

mod actions;
mod element;
mod input;
mod picking;
mod settings;
#[cfg(test)]
mod tests;
mod viewport;

pub use actions::key_sample_from_keystroke;

use std::cell::{Cell, Ref, RefCell, RefMut};
use std::rc::Rc;
use std::time::{Duration, Instant};

use jellyflow::{
    BranchLayoutMode, CanvasEngine, CanvasEvent, CanvasPoint, CanvasProfile, CanvasSize,
    CanvasView, ChangeOrigin, CommitError, ContextMenuRequest, CursorHint, CustomPointerEvent,
    DocumentKey, DropCommitOutcome, DropIntent, DropPreview, DropRequest, EdgeId, EmphasisMode,
    GraphCommandTarget, HostPartId, InputBindings, InputPreset, InteractionPresentation,
    ModifiersState, NodeId, NodeLod, RenderLayoutOptions, ToolMode, ViewPoint, ViewSize,
    ViewportSettleWake, ViewportTransform, WireDrop,
};
use rustc_hash::FxHashMap;

use crate::backend::*;
use crate::shared::node::MiniMapOverlayPainter;
use crate::{
    CanvasAppearance, CanvasLayerPainter, DropPreviewRenderer, EdgeHoverActionRenderer,
    EdgeLabelRenderer, EdgeStyleResolver, ExternalDragPayload, MiniMapPaintContext,
    MiniMapPlacement, MiniMapStyleResolver, NodeHoverChromeRenderer, NodeRenderer,
    SelectionOverlayRenderer,
};

/// Native selectable text integration. Each instance serves one canvas.
/// All positions and bounds are in window-local logical pixels.
pub trait TextSelectionHost: 'static {
    fn standalone_layer(&self, _window: &Window) -> Option<AnyElement> {
        None
    }

    /// Install any window-wide press tracking needed to distinguish neighboring canvases.
    fn paint(&self, _bounds: Bounds<Pixels>, _window: &mut Window) {}
    fn paint_with_hitbox(&self, bounds: Bounds<Pixels>, _hitbox: &Hitbox, window: &mut Window) {
        self.paint(bounds, window);
    }
    fn is_selectable_at(&self, _position: Point<Pixels>, _window: &Window, _cx: &mut App) -> bool {
        false
    }

    /// Only return true for selections anchored in this canvas, including whitespace.
    fn has_owned_text_selection(
        &self,
        _bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> bool {
        false
    }
    fn selected_text(&self, _window: &mut Window, _cx: &mut App) -> String {
        String::new()
    }
    fn suppress(&self, _window: &mut Window, _cx: &mut App) {}
    fn clear(&self, _window: &mut Window, _cx: &mut App) {}
}

/// Commits a validated drop synchronously. Only Unhandled permits fallback.
pub type DropHandler<S> = dyn Fn(&mut S, &CanvasView, DropRequest) -> DropCommitOutcome;

/// Checks domain compatibility between an output port and an input port during an atomic splice.
pub type EdgeSpliceResolver<S> = dyn Fn(&S, jellyflow::PortId, jellyflow::PortId) -> bool;

/// Computes a ghost slot from the dispatch's borrowed view, before speculative motion.
pub type DragPreviewHandler<S> =
    dyn Fn(&S, &CanvasView, &DropPreview, &[NodeId]) -> Option<FxHashMap<NodeId, CanvasPoint>>;

/// Override individual shortcuts before looking up the pane keymap.
pub type KeyResolver = dyn Fn(jellyflow::KeySample) -> jellyflow::KeyBindingOverride;

/// Return true to consume a key before canvas bindings run.
pub type KeyInterceptor<S> =
    dyn Fn(&mut FlowCanvas<S>, &Keystroke, &mut Window, &mut Context<FlowCanvas<S>>) -> bool;

/// Events emitted by [`FlowCanvas`] to its host GPUI application.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum FlowCanvasEvent {
    /// An engine event, including selection, viewport, edit requests, and internal semantic drops.
    Engine(CanvasEvent),
    /// Host fallback for an external request left unhandled by the drop handler.
    ExternalDrop {
        payload: ExternalDragPayload,
        preview: DropPreview,
        intent: DropIntent,
        canvas_pos: CanvasPoint,
    },
    /// A connection wire was released over empty canvas space.
    WireDropped(WireDrop),
    /// A context menu request at the current hit target.
    ContextMenu(ContextMenuRequest),
    /// A primary-pointer sample owned by the host's custom tool.
    CustomPointer(CustomPointerEvent),
    EdgeLabelClicked {
        edge: EdgeId,
        slot: usize,
        canvas_pos: CanvasPoint,
        modifiers: ModifiersState,
    },
    EdgeLabelDoubleClicked {
        edge: EdgeId,
        slot: usize,
        canvas_pos: CanvasPoint,
        modifiers: ModifiersState,
    },
    HostPartClicked {
        part: HostPartId,
        canvas_pos: CanvasPoint,
        modifiers: ModifiersState,
    },
    HostPartDoubleClicked {
        part: HostPartId,
        canvas_pos: CanvasPoint,
        modifiers: ModifiersState,
    },
    /// A Full LOD frame reported updated canonical node or port geometry.
    GeometryMeasured,
    MeasurementDelta(jellyflow::MeasurementDelta),
    DocumentCommitted {
        document: DocumentKey,
        receipt: jellyflow::ChangeReceipt,
        origin: ChangeOrigin,
    },
    /// The command target applied an undoable change.
    GraphMutated,
    /// The command target rejected a change.
    MutationRejected(CommitError),
    /// Selected nodes were copied to the command target's clipboard.
    ClipboardCopied,
    /// Native data superseded the graph clipboard, or the graph clipboard is empty.
    PasteRequested(jellyflow::PasteRequest),
    /// Emitted once the camera and viewport size settle after pan/minimap drags, camera
    /// animations, immediate programmatic camera moves, wheel/pinch bursts, or split-pane resizes.
    ViewportSettled {
        viewport: ViewportTransform,
        viewport_size: ViewSize,
        lod: NodeLod,
    },
}

// Native release runs after GPUI's drop callback. Imperative release can precede blur.
#[derive(Default)]
enum DragHost {
    #[default]
    Idle,
    Native,
    NativeCancelled,
    Imperative {
        id: String,
        started_focused: bool,
    },
    ImperativeCancelled(String),
}

impl DragHost {
    fn native(&self) -> bool {
        matches!(self, Self::Native | Self::NativeCancelled)
    }
}

/// A late callback cannot consume its replacement, even at the same clock instant.
#[derive(Clone, Default)]
struct NextFrameLatch {
    pending: Rc<Cell<Option<(WindowId, Instant, u64)>>>,
    generation: Rc<Cell<u64>>,
}
impl NextFrameLatch {
    fn is_scheduled(&self) -> bool {
        self.pending.get().is_some()
    }
    fn clear(&self) {
        if self.pending.take().is_some() {
            self.generation.set(self.generation.get().wrapping_add(1));
        }
    }
    fn schedule(
        &self,
        window: &mut Window,
        cx: &App,
        callback: impl FnOnce(&mut Window, &mut App, Duration) + 'static,
    ) {
        if !window.is_visible() {
            self.clear();
            return;
        }
        let id = window.window_handle().window_id();
        let now = cx.background_executor().now();
        if self.pending.get().is_some_and(|(owner, start, _)| {
            owner != id || now.saturating_duration_since(start) > Duration::from_millis(250)
        }) {
            self.clear();
        }
        if self.is_scheduled() {
            return;
        }
        let ticket = (id, now, self.generation.get());
        self.pending.set(Some(ticket));
        let latch = self.clone();
        window.on_next_frame(move |window, cx| {
            if latch.pending.get() != Some(ticket) {
                return;
            }
            latch.clear();
            if window.is_visible() && window.window_handle().window_id() == id {
                let elapsed = cx
                    .background_executor()
                    .now()
                    .saturating_duration_since(now);
                callback(window, cx, elapsed);
            }
        });
    }
}

/// Unstyled, retained GPUI canvas wrapping [`CanvasEngine`].
pub struct FlowCanvas<S: GraphCommandTarget + 'static> {
    id: ElementId,
    source: Entity<S>,
    engine: Rc<RefCell<CanvasEngine>>,
    edit_token: Cell<u64>,
    observed_edit_identity: Cell<(jellyflow::PaneId, u64)>,
    appearance: Rc<CanvasAppearance>,
    renderer: NodeRenderer<S>,
    node_adornment_renderer: Option<crate::NodeAdornmentRenderer<S>>,
    layer_painter: Option<CanvasLayerPainter<S>>,
    edge_label_renderer: Option<EdgeLabelRenderer<S>>,
    selection_overlay_renderer: Option<SelectionOverlayRenderer<S>>,
    node_hover_chrome_renderer: Option<NodeHoverChromeRenderer<S>>,
    edge_hover_action_renderer: Option<EdgeHoverActionRenderer<S>>,
    drop_preview_renderer: Option<DropPreviewRenderer<S>>,
    edge_style_resolver: Option<EdgeStyleResolver<S>>,
    hull_style_resolver: Option<crate::ContainerHullStyleResolver<S>>,
    minimap_style_resolver: Option<MiniMapStyleResolver<S>>,
    minimap_overlay_painter: Option<Rc<MiniMapOverlayPainter<S>>>,
    drop_handler: Option<Box<DropHandler<S>>>,
    edge_splice_resolver: Option<Box<EdgeSpliceResolver<S>>>,
    drag_preview: Option<Box<DragPreviewHandler<S>>>,
    last_document: Option<DocumentKey>,
    document_generation: u64,
    a11y_formatter: Option<Rc<dyn jellyflow::CanvasA11yFormatter>>,
    minimap_focus_handle: FocusHandle,
    key_resolver: Option<Rc<KeyResolver>>,
    key_interceptor: Option<Rc<KeyInterceptor<S>>>,
    subscribed_window: Option<WindowId>,
    text_selection_host: Rc<dyn TextSelectionHost>,
    last_pointer: Option<(Point<Pixels>, Modifiers)>,
    focus_handle: FocusHandle,
    editor_scope: FocusHandle,
    editor_focus: Option<(NodeId, FocusHandle)>,
    capture_focus: Option<FocusHandle>,
    focus_before_press: Option<FocusHandle>,
    press_over_child: Rc<Cell<bool>>,
    viewport_bounds: Rc<Cell<Bounds<Pixels>>>,
    buffers: Rc<RefCell<element::FrameBuffers>>,
    frame_stats: Rc<Cell<jellyflow::FrameStats>>,
    pick_source: Rc<RefCell<picking::PickSource>>,
    tick_scheduled: NextFrameLatch,
    edge_anim_phase: Rc<Cell<f32>>,
    input_started_at: Instant,
    viewport_settle_task: Option<(ViewportSettleWake, Task<()>)>,
    viewport_settle_delay: Duration,
    last_announced_viewport: ViewportTransform,
    last_announced_viewport_size: ViewSize,
    debug_overlay: jellyflow::DebugOverlayOptions,

    external_drag: jellyflow::ExternalDragSession<String>,
    pinch_active: bool,
    viewport_diverged: bool,
    scroll_streams: rustc_hash::FxHashSet<jellyflow::WheelSource>,
    drag_host: DragHost,
    hovered_payload: Option<String>,
    cursor: CursorHint,
    _source_subscription: Subscription,
    window_subscriptions: Vec<Subscription>,
}

impl<S: GraphCommandTarget + 'static> EventEmitter<FlowCanvasEvent> for FlowCanvas<S> {}

impl<S: GraphCommandTarget + 'static> Focusable for FlowCanvas<S> {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

fn format_label(
    formatter: Option<&dyn jellyflow::CanvasA11yFormatter>,
    element: jellyflow::CanvasA11yElement<'_>,
) -> String {
    formatter.map_or_else(
        || jellyflow::default_a11y_label(element),
        |f| f.format(element),
    )
}

struct CardTitle {
    title: Option<String>,
    item: jellyflow::NodeLayoutItem,
}

impl<S: GraphCommandTarget + 'static> FlowCanvas<S> {
    /// Spoken canvas summary including selection and zoom.
    #[must_use]
    pub fn accessible_summary(&self) -> String {
        let d = self.diagnostics();
        format_label(
            self.a11y_formatter.as_deref(),
            jellyflow::CanvasA11yElement::Canvas {
                total_nodes: d.total_nodes,
                selected_nodes: d.selected_nodes,
                total_edges: d.total_edges,
                zoom: self.viewport().zoom,
            },
        )
    }

    /// Spoken title and state for a card on the last mounted frame.
    #[must_use]
    pub fn accessible_node_label(&self, id: NodeId) -> Option<String> {
        let source = self.pick_source.borrow();
        let card = source.titles.get(&id)?;
        // Selection changes can be announced before the next prepaint.
        let mut item = card.item;
        item.selected = self.engine().view().selection().nodes.contains(&id);
        Some(format_label(
            self.a11y_formatter.as_deref(),
            jellyflow::CanvasA11yElement::Node {
                item: &item,
                title: card.title.as_deref(),
                kind_label: None,
            },
        ))
    }

    /// Text for a host live region when selection changes.
    #[must_use]
    pub fn selection_announcement(&self) -> String {
        let engine = self.engine();
        let selection = engine.view().selection();
        let cards = self.pick_source.borrow();
        let focused_title = selection
            .nodes
            .first()
            .and_then(|id| cards.titles.get(id))
            .and_then(|card| card.title.as_deref());
        format_label(
            self.a11y_formatter.as_deref(),
            jellyflow::CanvasA11yElement::Selection {
                selection,
                focused_title,
            },
        )
    }

    /// Creates a canvas for `source`. The target supplies the graph policy and applies commands.
    #[must_use]
    pub fn new(
        id: impl Into<ElementId>,
        source: Entity<S>,
        renderer: NodeRenderer<S>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut engine = CanvasEngine::default();
        engine.sync(source.read(cx));
        engine.set_reduce_motion(cx.reduce_motion());
        let last_document = source.read(cx).document_key();
        let edit_identity = (engine.pane_id(), engine.edit_generation());
        let source_subscription = cx.observe(&source, |this, _, cx| this.sync_now(cx));
        Self {
            id: id.into(),
            last_document: Some(last_document),
            source,
            engine: Rc::new(RefCell::new(engine)),
            edit_token: Cell::new(0),
            observed_edit_identity: Cell::new(edit_identity),
            appearance: Rc::default(),
            renderer,
            node_adornment_renderer: None,
            layer_painter: None,
            edge_label_renderer: None,
            selection_overlay_renderer: None,
            node_hover_chrome_renderer: None,
            edge_hover_action_renderer: None,
            drop_preview_renderer: None,
            edge_style_resolver: None,
            hull_style_resolver: None,
            minimap_style_resolver: None,
            minimap_overlay_painter: None,
            drop_handler: None,
            edge_splice_resolver: None,
            drag_preview: None,
            document_generation: 0,
            a11y_formatter: None,
            minimap_focus_handle: cx.focus_handle(),
            key_resolver: None,
            key_interceptor: None,
            subscribed_window: None,
            text_selection_host: Rc::new(BackendTextSelection::default()),
            last_pointer: None,
            focus_handle: cx.focus_handle(),
            editor_scope: cx.focus_handle(),
            editor_focus: None,
            capture_focus: None,
            focus_before_press: None,
            press_over_child: Rc::new(Cell::new(false)),
            viewport_bounds: Rc::new(Cell::new(Bounds::default())),
            buffers: Default::default(),
            frame_stats: Rc::new(Cell::new(jellyflow::FrameStats::default())),
            pick_source: Rc::new(RefCell::new(picking::PickSource::new(last_document))),
            tick_scheduled: NextFrameLatch::default(),
            edge_anim_phase: Rc::new(Cell::new(0.0)),
            input_started_at: cx.background_executor().now(),
            viewport_settle_task: None,
            viewport_settle_delay: Self::settle_duration(
                jellyflow::DEFAULT_VIEWPORT_SETTLE_DELAY_SECS,
            ),
            last_announced_viewport: ViewportTransform::default(),
            last_announced_viewport_size: ViewSize::default(),
            debug_overlay: jellyflow::DebugOverlayOptions::Off,
            external_drag: jellyflow::ExternalDragSession::new(),
            pinch_active: false,
            viewport_diverged: false,
            scroll_streams: Default::default(),
            drag_host: DragHost::Idle,
            hovered_payload: None,
            cursor: CursorHint::Default,
            _source_subscription: source_subscription,
            window_subscriptions: Vec::new(),
        }
    }

    #[must_use]
    pub fn with_profile(mut self, profile: CanvasProfile) -> Self {
        self.cursor = self
            .engine
            .borrow_mut()
            .set_profile(profile)
            .cursor
            .unwrap_or(self.cursor);
        self
    }

    #[must_use]
    pub fn profile(&self) -> CanvasProfile {
        *self.engine.borrow().profile()
    }

    pub fn set_profile(&mut self, profile: CanvasProfile, cx: &mut Context<Self>) {
        let changed = self.profile() != profile;
        self.update_effects(None, cx, |engine, _| engine.set_profile(profile));
        if changed {
            self.sync_minimap();
            self.reset_input_streams();
        }
    }

    /// Updates the derived branch orientation while preserving active animations.
    pub fn set_branch_layout_mode(
        &mut self,
        orientation: BranchLayoutMode,
        cx: &mut Context<Self>,
    ) {
        self.with_engine_mut(cx, |engine, _| engine.set_branch_layout_mode(orientation));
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

    #[must_use]
    pub fn with_appearance(mut self, appearance: CanvasAppearance) -> Self {
        self.engine
            .borrow_mut()
            .sync_drop_preview_style(&appearance.drop_preview);
        self.appearance = Rc::new(appearance);
        self
    }

    #[must_use]
    pub fn with_context_menu(self, enabled: bool) -> Self {
        self.engine.borrow_mut().set_context_menu_enabled(enabled);
        self
    }

    pub fn set_context_menu_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.with_engine_mut(cx, |engine, _| engine.set_context_menu_enabled(enabled));
    }

    pub fn set_grid_snap(&mut self, snap: Option<CanvasSize>, cx: &mut Context<Self>) {
        self.with_engine_mut(cx, |engine, _| engine.set_grid_snap(snap));
    }

    pub fn set_alignment_snap(&mut self, tolerance_px: Option<f32>, cx: &mut Context<Self>) {
        self.with_engine_mut(cx, |engine, _| engine.set_alignment_snap(tolerance_px));
    }

    /// Controls bend-handle visibility while preserving active gestures and animations.
    pub fn set_show_bend_handles(&mut self, show: bool, cx: &mut Context<Self>) {
        self.with_engine_mut(cx, |engine, _| engine.set_show_bend_handles(show));
    }

    #[must_use]
    pub fn with_input_preset(self, preset: InputPreset) -> Self {
        self.engine
            .borrow_mut()
            .set_input_bindings(InputBindings::for_preset(preset));
        self
    }

    pub fn set_input_preset(&mut self, preset: InputPreset, cx: &mut Context<Self>) {
        self.set_input_bindings(InputBindings::for_preset(preset), cx);
    }

    pub fn set_input_bindings(&mut self, bindings: InputBindings, cx: &mut Context<Self>) {
        self.with_engine_mut(cx, |engine, _| engine.set_input_bindings(bindings));
    }

    /// Replaces the native text integration for this canvas.
    #[must_use]
    pub fn with_text_selection_host(mut self, host: impl TextSelectionHost) -> Self {
        self.text_selection_host = Rc::new(host);
        self
    }

    #[must_use]
    pub fn has_text_selection(&self, window: &mut Window, cx: &mut App) -> bool {
        self.text_selection_host
            .has_owned_text_selection(self.viewport_bounds.get(), window, cx)
    }

    /// Cursor requested by the current canvas interaction.
    #[must_use]
    pub fn cursor_style(&self) -> CursorStyle {
        input::convert_cursor_hint(self.cursor)
    }

    /// Mount decorations after the body and ports have been measured.
    #[must_use]
    pub fn with_node_adornment_renderer(
        mut self,
        renderer: crate::NodeAdornmentRenderer<S>,
    ) -> Self {
        self.node_adornment_renderer = Some(renderer);
        self
    }

    pub fn set_container_hull(
        &mut self,
        node: NodeId,
        options: Option<jellyflow::HullOptions>,
        cx: &mut Context<Self>,
    ) -> bool {
        self.with_engine_mut(cx, |engine, _| engine.set_container_hull(node, options))
    }

    /// Resting hull. Layer painters can read live geometry from CanvasPaintContext.
    #[must_use]
    pub fn container_hull(&self, node: NodeId) -> Option<jellyflow::RoundedHull> {
        self.engine.borrow().view().container_hull(node).cloned()
    }

    /// Adds custom drawing at each of the three clipped canvas layers.
    #[must_use]
    pub fn with_layer_painter(mut self, painter: CanvasLayerPainter<S>) -> Self {
        self.layer_painter = Some(painter);
        self
    }

    /// Replaces or removes the custom drawing callback.
    pub fn set_layer_painter(
        &mut self,
        painter: Option<CanvasLayerPainter<S>>,
        cx: &mut Context<Self>,
    ) {
        self.layer_painter = painter;
        cx.notify();
    }

    #[must_use]
    pub fn with_edge_label_renderer(mut self, renderer: EdgeLabelRenderer<S>) -> Self {
        self.edge_label_renderer = Some(renderer);
        self
    }

    #[must_use]
    pub fn with_selection_overlay_renderer(
        mut self,
        renderer: SelectionOverlayRenderer<S>,
    ) -> Self {
        self.selection_overlay_renderer = Some(renderer);
        self
    }

    #[must_use]
    pub fn with_node_hover_chrome_renderer(mut self, renderer: NodeHoverChromeRenderer<S>) -> Self {
        self.node_hover_chrome_renderer = Some(renderer);
        self
    }

    #[must_use]
    pub fn with_edge_hover_action_renderer(mut self, renderer: EdgeHoverActionRenderer<S>) -> Self {
        self.edge_hover_action_renderer = Some(renderer);
        self
    }

    /// Augments or replaces the live semantic drop preview overlay during card and external drags.
    #[must_use]
    pub fn with_drop_preview_renderer(mut self, renderer: DropPreviewRenderer<S>) -> Self {
        self.drop_preview_renderer = Some(renderer);
        self
    }

    pub fn set_drop_preview_renderer(
        &mut self,
        renderer: Option<DropPreviewRenderer<S>>,
        cx: &mut Context<Self>,
    ) {
        self.drop_preview_renderer = renderer;
        cx.notify();
    }

    #[must_use]
    pub fn with_minimap_style_resolver(mut self, resolver: MiniMapStyleResolver<S>) -> Self {
        self.minimap_style_resolver = Some(resolver);
        self
    }

    /// Paints host content inside the minimap, below the viewport lens.
    #[must_use]
    pub fn with_minimap_overlay_painter(
        mut self,
        painter: impl Fn(&S, &MiniMapPaintContext, &mut Window) + 'static,
    ) -> Self {
        self.minimap_overlay_painter = Some(Rc::new(painter));
        self
    }

    /// Customize enabled container outlines. Inherit, hide, or replace the global style per hull.
    #[must_use]
    pub fn with_hull_style_resolver(
        mut self,
        resolve: impl Fn(
            &Entity<S>,
            NodeId,
            &crate::backend::App,
        ) -> jellyflow::ContainerHullOverride<crate::backend::Hsla>
        + 'static,
    ) -> Self {
        self.hull_style_resolver = Some(Rc::new(resolve));
        self
    }

    pub fn set_hull_style_resolver(
        &mut self,
        resolver: Option<crate::ContainerHullStyleResolver<S>>,
        cx: &mut Context<Self>,
    ) {
        self.hull_style_resolver = resolver;
        cx.notify();
    }

    /// Install a style resolver that also receives the resolved edge interaction role.
    #[must_use]
    pub fn with_edge_style_resolver(mut self, resolver: EdgeStyleResolver<S>) -> Self {
        self.edge_style_resolver = Some(resolver);
        self
    }

    /// Replace the current resolver, including one installed with [Self::with_edge_style_resolver].
    pub fn set_edge_style_resolver(
        &mut self,
        resolver: Option<EdgeStyleResolver<S>>,
        cx: &mut Context<Self>,
    ) {
        self.edge_style_resolver = resolver;
        cx.notify();
    }

    /// Installs the sole commit callback for internal and external drops.
    pub fn on_drop_handler(
        &mut self,
        handler: impl Fn(&mut S, &CanvasView, DropRequest) -> DropCommitOutcome + 'static,
    ) {
        self.drop_handler = Some(Box::new(handler));
    }

    #[must_use]
    pub fn with_drop_handler(
        mut self,
        handler: impl Fn(&mut S, &CanvasView, DropRequest) -> DropCommitOutcome + 'static,
    ) -> Self {
        self.on_drop_handler(handler);
        self
    }

    /// Installs domain port compatibility for the default atomic splice handler.
    /// A custom drop handler runs first; only `Unhandled` permits this fallback.
    #[must_use]
    pub fn with_edge_splice_resolver(
        mut self,
        compatible: impl Fn(&S, jellyflow::PortId, jellyflow::PortId) -> bool + 'static,
    ) -> Self {
        self.edge_splice_resolver = Some(Box::new(compatible));
        self
    }

    /// Use the supplied view directly. The engine is already borrowed during dispatch.
    pub fn on_drag_preview(
        &mut self,
        handler: impl Fn(
            &S,
            &CanvasView,
            &DropPreview,
            &[NodeId],
        ) -> Option<FxHashMap<NodeId, CanvasPoint>>
        + 'static,
    ) {
        self.drag_preview = Some(Box::new(handler));
    }

    #[must_use]
    pub fn with_drag_preview(
        mut self,
        handler: impl Fn(
            &S,
            &CanvasView,
            &DropPreview,
            &[NodeId],
        ) -> Option<FxHashMap<NodeId, CanvasPoint>>
        + 'static,
    ) -> Self {
        self.on_drag_preview(handler);
        self
    }

    #[must_use]
    pub fn with_emphasis_mode(self, mode: EmphasisMode) -> Self {
        self.engine.borrow_mut().set_emphasis_mode(mode);
        self
    }

    pub fn set_emphasis_mode(&mut self, mode: EmphasisMode, cx: &mut Context<Self>) {
        self.with_engine_mut(cx, |engine, _| engine.set_emphasis_mode(mode));
    }

    #[must_use]
    pub fn emphasis_mode(&self) -> EmphasisMode {
        self.engine.borrow().view().emphasis_mode().clone()
    }

    #[must_use]
    pub fn source(&self) -> &Entity<S> {
        &self.source
    }

    #[must_use]
    pub fn engine(&self) -> Ref<'_, CanvasEngine> {
        self.engine.borrow()
    }

    /// Borrows the engine directly. [`Self::with_engine_mut`] also applies reduced motion.
    #[must_use]
    pub fn engine_mut(&self) -> RefMut<'_, CanvasEngine> {
        self.engine.borrow_mut()
    }

    /// Returns an error when a borrowed bookmark or another engine guard is still live.
    pub fn try_engine_mut(&self) -> Result<RefMut<'_, CanvasEngine>, std::cell::BorrowMutError> {
        self.engine.try_borrow_mut()
    }

    // Release the engine borrow before publishing events or calling native focus handlers.
    fn mutate_engine<R>(
        &mut self,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
        update: impl FnOnce(
            &Self,
            &mut CanvasEngine,
            &mut Context<Self>,
        ) -> (R, Option<jellyflow::CanvasEffects>),
    ) -> R {
        let was_minimap_dragging = self.engine.borrow().is_minimap_dragging();
        self.sync_document(cx);
        self.sync_reduce_motion(cx);
        let (result, effects) = update(self, &mut self.engine.borrow_mut(), cx);
        self.observe_edit_identity();
        let minimap_drag_ended =
            was_minimap_dragging && !self.engine.borrow().is_minimap_dragging();
        if minimap_drag_ended {
            self.sync_minimap();
        }
        let pending = self.engine.borrow_mut().take_pending_effects();
        let mut effects = if let Some(mut effects) = effects {
            effects.merge(pending);
            effects
        } else {
            let mut effects = pending;
            effects.redraw = true;
            effects
        };
        effects.redraw |= minimap_drag_ended;
        if let Some(window) = window {
            self.apply_effects(effects, window, cx);
        } else {
            effects.redraw |= self.engine().wake_demand().needs_visual_frame()
                && !self.tick_scheduled.is_scheduled();
            self.publish_effects(effects, cx);
        }
        result
    }

    fn observe_edit_identity(&self) {
        let identity = {
            let engine = self.engine.borrow();
            (engine.pane_id(), engine.edit_generation())
        };
        if self.observed_edit_identity.replace(identity) != identity {
            self.edit_token.set(self.edit_token.get().wrapping_add(1));
        }
    }

    fn update_effects(
        &mut self,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
        update: impl FnOnce(&mut CanvasEngine, &S) -> jellyflow::CanvasEffects,
    ) {
        self.mutate_engine(window, cx, |canvas, engine, cx| {
            ((), Some(update(engine, canvas.source.read(cx))))
        });
    }

    /// Synchronizes the document and motion preferences and drains queued events.
    pub fn with_engine_mut<R>(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut CanvasEngine, &S) -> R,
    ) -> R {
        self.mutate_engine(None, cx, |canvas, engine, cx| {
            (f(engine, canvas.source.read(cx)), None)
        })
    }

    /// Also schedules the first visual frame in the supplied window.
    pub fn with_engine_mut_and_tick<R>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut CanvasEngine, &S) -> R,
    ) -> R {
        self.mutate_engine(Some(window), cx, |canvas, engine, cx| {
            (f(engine, canvas.source.read(cx)), None)
        })
    }

    /// Runs `update` with mutable access to both the core `CanvasEngine` and the shared
    /// `GraphCommandTarget`, publishing any committed receipts, selection/focus events,
    /// minimap reconciliation, and animation ticks automatically.
    pub fn with_engine_and_source_mut<R>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        update: impl FnOnce(&mut jellyflow::CanvasEngine, &mut S) -> (R, jellyflow::CanvasEffects),
    ) -> R {
        self.mutate_engine(Some(window), cx, |canvas, engine, cx| {
            let (result, mut effects) = canvas.source.update(cx, |source, _| {
                engine.sync(source);
                update(engine, source)
            });
            effects.merge(engine.take_pending_effects());
            let applied = effects.committed_receipts().next().is_some();
            effects.clear_text_selection |= applied;
            canvas.notify_commit(&effects, ChangeOrigin::Programmatic, cx);
            (result, Some(effects))
        })
    }

    pub fn set_motion_profile(&mut self, motion: jellyflow::MotionProfile, cx: &mut Context<Self>) {
        self.update_effects(None, cx, |engine, _| {
            engine.set_motion_profile_with_effects(motion)
        });
        cx.notify();
    }

    /// Reconcile a remote edit before notifying document observers.
    pub fn sync_remote_receipt(
        &mut self,
        receipt: &jellyflow::ChangeReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> jellyflow::CanvasEffects {
        self.mutate_engine(Some(window), cx, |canvas, engine, cx| {
            let effects = engine.sync_remote_receipt(canvas.source.read(cx), receipt);
            (effects.clone(), Some(effects))
        })
    }

    /// Reconcile a remote edit before notifying document observers.
    pub fn sync_remote_receipt_animated(
        &mut self,
        receipt: &jellyflow::ChangeReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> jellyflow::CanvasEffects {
        self.mutate_engine(Some(window), cx, |canvas, engine, cx| {
            let effects = engine.sync_remote_receipt_animated(canvas.source.read(cx), receipt);
            (effects.clone(), Some(effects))
        })
    }

    /// Select paint-only diagnostics layers. Disabled by default.
    pub fn set_debug_overlay(
        &mut self,
        overlay: jellyflow::DebugOverlayOptions,
        cx: &mut Context<Self>,
    ) {
        if self.debug_overlay != overlay {
            self.debug_overlay = overlay;
            cx.notify();
        }
    }

    #[must_use]
    pub const fn debug_overlay(&self) -> jellyflow::DebugOverlayOptions {
        self.debug_overlay
    }

    /// On-demand engine snapshot including the most recently completed frame.
    #[must_use]
    pub fn diagnostics(&self) -> jellyflow::CanvasDiagnostics {
        self.engine().diagnostics()
    }

    /// Clones the current view, including its indexes. Prefer `engine().view()` for short reads.
    #[must_use]
    pub fn view_snapshot(&self) -> CanvasView {
        self.engine.borrow().view().clone()
    }

    /// Projects the current live interaction presentation (including `drag_roots`, `dragging_nodes`,
    /// `drop_preview`, and `external_payload_id`).
    #[must_use]
    pub fn current_presentation(&self, cx: &App) -> InteractionPresentation {
        self.engine.borrow().presentation(self.source.read(cx))
    }

    /// Returns the active semantic drop preview, if a card drag or external drag is hovering.
    #[must_use]
    pub fn drop_preview(&self, cx: &App) -> Option<DropPreview> {
        self.current_presentation(cx).drop_preview
    }

    /// Returns the explicitly dragged root nodes during an active card drag (excludes carried
    /// branch descendants and carried container members).
    #[must_use]
    pub fn drag_roots(&self, cx: &App) -> Vec<NodeId> {
        let mut roots: Vec<_> = self
            .current_presentation(cx)
            .drag_roots
            .into_iter()
            .collect();
        roots.sort_unstable();
        roots
    }

    /// Returns the identifier of the active external drag hovering this canvas, if any.
    #[must_use]
    pub fn active_external_drag_id(&self) -> Option<&str> {
        self.hovered_payload.as_deref()
    }

    #[must_use]
    pub fn appearance(&self) -> &CanvasAppearance {
        &self.appearance
    }

    #[must_use]
    pub fn render_options(&self) -> RenderLayoutOptions {
        self.profile().scene.layout_options(self.viewport_size())
    }

    pub fn set_appearance(&mut self, appearance: CanvasAppearance, cx: &mut Context<Self>) {
        self.update_appearance(|current| *current = appearance, cx);
    }

    pub fn update_appearance(
        &mut self,
        f: impl FnOnce(&mut CanvasAppearance),
        cx: &mut Context<Self>,
    ) {
        f(Rc::make_mut(&mut self.appearance));
        self.engine
            .borrow_mut()
            .sync_drop_preview_style(&self.appearance.drop_preview);
        self.sync_minimap();
        self.reconcile_viewport_settle(cx);
        cx.notify();
    }

    pub fn set_background(&mut self, background: crate::CanvasBackground, cx: &mut Context<Self>) {
        self.update_appearance(|appearance| appearance.background = background, cx);
    }

    #[must_use]
    pub fn with_minimap_placement(self, placement: MiniMapPlacement) -> Self {
        let mut scene = self.profile().scene;
        scene.minimap.placement = placement;
        self.with_scene_settings(scene)
    }

    /// Visible panels keep their captured projection until the drag ends.
    pub fn set_minimap_placement(&mut self, placement: MiniMapPlacement, cx: &mut Context<Self>) {
        let mut scene = self.profile().scene;
        scene.minimap.placement = placement;
        self.set_scene_settings(scene, cx);
    }

    pub fn set_tool_mode(&mut self, mode: ToolMode, cx: &mut Context<Self>) {
        let previous = self.tool_mode();
        self.update_effects(None, cx, |engine, _| engine.set_tool_mode(mode));
        if previous != mode {
            self.reset_input_streams();
        }
    }

    #[must_use]
    pub fn with_tool_mode(mut self, mode: ToolMode) -> Self {
        self.cursor = self
            .engine
            .borrow_mut()
            .set_tool_mode(mode)
            .cursor
            .unwrap_or(self.cursor);
        self
    }

    /// Work represented by the most recently completed frame.
    #[must_use]
    pub fn frame_stats(&self) -> jellyflow::FrameStats {
        self.frame_stats.get()
    }

    #[must_use]
    pub fn tool_mode(&self) -> ToolMode {
        self.engine.borrow().tool_mode()
    }

    /// Gives a host-owned editor keyboard and clipboard input until it closes.
    pub fn set_external_text_editing(&mut self, active: bool, cx: &mut Context<Self>) {
        self.update_effects(None, cx, |engine, _| {
            engine.set_external_text_editing(active)
        });
    }

    #[must_use]
    pub fn is_external_text_editing(&self) -> bool {
        self.engine.borrow().is_external_text_editing()
    }

    #[must_use]
    pub fn is_text_editing(&self) -> bool {
        self.engine.borrow().is_text_editing()
    }

    /// Configures the quiescence delay before emitting [`FlowCanvasEvent::ViewportSettled`]
    /// after stateless wheel, pinch, or viewport-resize streams (default `150ms`).
    ///
    /// Pan drags, minimap drags, camera animations, and immediate programmatic camera moves emit
    /// immediately (`0ms`) on completion regardless of this delay.
    #[must_use]
    pub fn with_viewport_settle_delay(mut self, delay: Duration) -> Self {
        self.set_viewport_settle_delay(delay);
        self
    }

    /// Updates the running timer immediately, including zero-delay settlement.
    pub fn set_viewport_settle_delay_now(&mut self, delay: Duration, cx: &mut Context<Self>) {
        self.set_viewport_settle_delay(delay);
        self.reconcile_viewport_settle(cx);
        cx.notify();
    }

    pub fn set_viewport_settle_delay(&mut self, delay: Duration) {
        let secs = delay.as_secs_f32();
        self.viewport_settle_delay = Self::settle_duration(secs);
        self.engine
            .borrow_mut()
            .set_viewport_settle_delay_secs(secs);
    }

    #[must_use]
    pub const fn viewport_settle_delay(&self) -> Duration {
        self.viewport_settle_delay
    }

    /// Whether the canvas owns a pointer or an active gesture.
    #[must_use]
    pub fn has_active_gesture(&self) -> bool {
        self.engine.borrow().has_active_gesture()
    }

    /// `true` while the camera is actively panning, animating, or inside a wheel/pinch/resize
    /// settle window.
    #[must_use]
    pub fn is_viewport_moving(&self) -> bool {
        let engine = self.engine.borrow();
        engine.is_viewport_moving() || engine.wake_demand().settle.is_some()
    }

    /// `true` while `LayoutAnimator` is interpolating node positions or container sizes.
    #[must_use]
    pub fn is_layout_animating(&self) -> bool {
        self.engine.borrow().is_layout_animating()
    }

    /// Returns the active semantic level-of-detail tier (`Full`, `Compact`, or `Overview`).
    #[must_use]
    pub fn lod(&self) -> NodeLod {
        self.engine.borrow().lod()
    }

    /// IDs of the cards mounted on the most recent frame, including overscan.
    #[must_use]
    pub fn visible_node_ids(&self) -> Vec<NodeId> {
        self.pick_source.borrow().mounted.clone()
    }

    /// Read the last published placement, including dock requests omitted from paint.
    pub fn overlay_placement(
        &self,
        kind: jellyflow::OverlayKind,
        cx: &App,
    ) -> Option<jellyflow::OverlayPlacementOutcome> {
        self.buffers
            .borrow()
            .memory
            .for_focus(self.engine().view().focus_root())
            .outcome(self.source.read(cx).document_key(), kind)
    }

    /// Clamp the overlay inside the safe area around HUD panels and the minimap.
    #[must_use]
    pub fn clamp_overlay_pos(&self, pos: ViewPoint, size: ViewSize, margin_px: f32) -> ViewPoint {
        self.engine()
            .clamp_overlay_pos(self.viewport_size(), pos, size, margin_px)
    }

    // A frame or command can sync the engine before the source observer runs.
    fn sync_document(&mut self, cx: &App) -> DocumentKey {
        let document = self.source.read(cx).document_key();
        if self.last_document.replace(document) != Some(document) {
            // Engine sync cancels the old document's preview, including during prepaint.
            self.scroll_streams.clear();
            self.pinch_active = false;
            self.editor_focus = None;
            self.viewport_diverged = false;
            let _ = self.external_drag.sync_document(document);
            self.hovered_payload = None;
            self.capture_focus = None;
            let was_minimap_dragging = self.engine.borrow().is_minimap_dragging();
            self.engine.borrow_mut().sync(self.source.read(cx));
            if was_minimap_dragging && !self.engine.borrow().is_minimap_dragging() {
                self.sync_minimap();
            }
            self.document_generation = self.document_generation.wrapping_add(1);
            self.tick_scheduled.clear();
            self.viewport_settle_task = None;
            self.last_announced_viewport = self.viewport();
            self.last_announced_viewport_size = self.viewport_size();
            self.pick_source.borrow_mut().titles.clear();
        }
        document
    }

    /// Synchronizes with the source and notifies the host if synchronization pruned the selection.
    pub fn sync_now(&mut self, cx: &mut Context<Self>) {
        let before = self.selection();
        self.with_engine_mut(cx, |engine, source| engine.sync(source));
        let selection = self.selection();
        if selection != before {
            cx.emit(FlowCanvasEvent::Engine(CanvasEvent::SelectionChanged {
                selection,
                origin: ChangeOrigin::Programmatic,
            }));
        }
        cx.notify();
    }
}
