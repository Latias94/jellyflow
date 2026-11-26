use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::time::Instant;

use jellyflow::{
    AlignmentAxis, CanvasController, CanvasKeyAction, CanvasPoint, CanvasPressAction, CanvasSize,
    CanvasView, EdgeEndpoint, EdgeId, EdgePathAnchor, GraphChange, GraphPolicy, GraphSource,
    GraphStore, HandlePosition, InteractionConfig, InteractionPresentation, NodeId, PortId,
    ResizeHandle, Selection, ViewDelta, ViewPoint, ViewRect, ViewportTransform, WireDrop,
    constrain_viewport, model::normalized_origin,
};
use open_gpui::{
    AnyElement, AnyView, App, Bounds, Context, CursorStyle, DispatchPhase, Element, ElementId,
    Entity, FocusHandle, Focusable, GlobalElementId, HitboxBehavior, Hsla, InspectorElementId,
    InteractiveElement, IntoElement, KeyDownEvent, KeyUpEvent, LayoutId, Modifiers, MouseButton,
    MouseMoveEvent, MouseUpEvent, ParentElement, Path, PinchEvent, Pixels, Point,
    PointerCancelEvent, PointerCaptureHandle, Render, ScrollDelta, ScrollWheelIntent, Size, Styled,
    Subscription, SubtreeClipExt, SubtreeTransform, SubtreeTransformExt, SubtreeTransformOrigin,
    TargetedEvent, Window, canvas, div, fill, outline, point, px, size,
};

use crate::controls::{CanvasControlsConfig, render_controls_overlay};
use crate::edge::{
    EdgeMarker, EdgePathCache, EdgeStrokePattern, EdgeVisualStyle, GridPathCache,
    build_edge_stroke, build_target_marker, project_point, scaled_marker_size,
};
use crate::layout_cache::SceneGeometryBridge;
use crate::minimap::{MiniMapConfig, render_minimap_overlay};
use crate::node::{NodeContext, NodeFrameElement, NodeRegistry, NodeSelectHandler};
use crate::port::PortVisualState;
use crate::theme::{GraphTheme, InputBindings, InputPreset, ThemeProvider, WheelMode};

/// Minimal, strongly typed data-source trait implemented by [`GraphStore<N, E, P>`] (uncontrolled
/// mode) OR directly by any external application domain model (controlled mode).
pub trait CanvasDataSource: GraphSource {
    fn policy(&self) -> GraphPolicy;

    /// Optional custom domain connection validator (evaluated AFTER structural policy and cycle
    /// checks). Return `Ok(())` to allow or `Err(reason)` to reject.
    fn validate_custom_connection(&self, _from: PortId, _to: PortId) -> Result<(), String> {
        Ok(())
    }

    fn apply_changes(&mut self, changes: &[GraphChange]);

    fn undo(&mut self) -> bool {
        false
    }

    fn redo(&mut self) -> bool {
        false
    }

    /// Optional hook for `Cmd/Ctrl+C` subgraph copy.
    fn copy_selection(&mut self, _nodes: &[NodeId]) -> bool {
        false
    }

    /// Optional hook for `Cmd/Ctrl+V` subgraph paste, returning `(new_nodes, new_edges)`.
    fn paste_clipboard(&mut self, _offset: CanvasPoint) -> Option<(Vec<NodeId>, Vec<EdgeId>)> {
        None
    }

    /// Optional hook for `Cmd/Ctrl+D` subgraph duplication, returning `(new_nodes, new_edges)`.
    fn duplicate_selection(
        &mut self,
        _nodes: &[NodeId],
        _offset: CanvasPoint,
    ) -> Option<(Vec<NodeId>, Vec<EdgeId>)> {
        None
    }
}

impl<N: Clone, E: Clone + Default, P: Clone> CanvasDataSource for GraphStore<N, E, P> {
    fn policy(&self) -> GraphPolicy {
        GraphStore::policy(self)
    }

    fn validate_custom_connection(&self, from: PortId, to: PortId) -> Result<(), String> {
        GraphStore::validate_custom_connection(self, from, to)
    }

    fn apply_changes(&mut self, changes: &[GraphChange]) {
        let _ = GraphStore::apply_changes(self, changes);
    }

    fn undo(&mut self) -> bool {
        GraphStore::undo(self)
    }

    fn redo(&mut self) -> bool {
        GraphStore::redo(self)
    }

    fn copy_selection(&mut self, nodes: &[NodeId]) -> bool {
        GraphStore::copy_to_clipboard(self, nodes.iter().copied())
    }

    fn paste_clipboard(&mut self, offset: CanvasPoint) -> Option<(Vec<NodeId>, Vec<EdgeId>)> {
        GraphStore::paste_from_clipboard(self, offset).ok()
    }

    fn duplicate_selection(
        &mut self,
        nodes: &[NodeId],
        offset: CanvasPoint,
    ) -> Option<(Vec<NodeId>, Vec<EdgeId>)> {
        GraphStore::duplicate_nodes(self, nodes.iter().copied(), offset).ok()
    }
}

/// Target hit by a canvas context-menu invocation (right-click).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextMenuTarget {
    Background,
    Node(NodeId),
    Edge(EdgeId),
    Port(PortId),
}

/// Rich context-menu payload emitted on canvas right-click.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CanvasContextMenuEvent {
    pub target: ContextMenuTarget,
    pub canvas_pos: CanvasPoint,
    pub view_pos: ViewPoint,
}

pub type WireDropCallback = Rc<dyn Fn(WireDrop, &mut Window, &mut App)>;
pub type ContextMenuCallback = Rc<dyn Fn(CanvasContextMenuEvent, &mut Window, &mut App)>;
pub type EdgeStyleResolver<S> = Rc<dyn Fn(EdgeId, &S, bool, bool) -> EdgeVisualStyle>;

#[derive(Default)]
struct FrameSceneState {
    presentation: InteractionPresentation,
    elevated_edges: Vec<(Path, Option<Path>, Hsla)>,
}

/// Post-nodes prepaint barrier element that flushes measured node/port bounds into `CanvasView`
/// during `prepaint` (right after all nodes finish prepainting and BEFORE `paint` begins).
///
/// This completely eliminates `entity.update` inside `paint`, avoids mid-paint `flush_effects()`,
/// and guarantees both `underlay` and `overlay` paint from the exact same post-flush geometry.
struct GeometryFlushElement<S: CanvasDataSource + 'static> {
    source: Entity<S>,
    view: Rc<RefCell<CanvasView>>,
    controller: Rc<RefCell<CanvasController>>,
    bridge: SceneGeometryBridge,
    frame_scene: Rc<RefCell<FrameSceneState>>,
    fit_on_first_frame: Rc<Cell<bool>>,
    canvas_weak: open_gpui::WeakEntity<GraphCanvas<S>>,
}

impl<S: CanvasDataSource + 'static> Element for GeometryFlushElement<S> {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        (
            window.request_layout(open_gpui::Style::default(), [], cx),
            (),
        )
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _state: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let src = self.source.read(cx);
        let mut view = self.view.borrow_mut();
        let (flushed, origin_size_changed) = self.bridge.flush_into_view(src, &mut view);
        let pres = self.controller.borrow().presentation(src, &view);
        {
            let mut scene = self.frame_scene.borrow_mut();
            scene.presentation = pres;
            scene.elevated_edges.clear();
        }
        drop(view);

        if self.fit_on_first_frame.get() && flushed {
            self.fit_on_first_frame.set(false);
            let weak = self.canvas_weak.clone();
            window.on_next_frame(move |_, cx| {
                if let Some(e) = weak.upgrade() {
                    e.update(cx, |this, cx| {
                        this.fit_view(false, cx);
                    });
                }
            });
        } else if origin_size_changed {
            // A node with non-zero origin changed measured size on this frame; schedule one
            // follow-up frame so its top-left offset aligns to the exact measured dimensions.
            let weak = self.canvas_weak.clone();
            window.on_next_frame(move |_, cx| {
                if let Some(e) = weak.upgrade() {
                    e.update(cx, |_, cx| cx.notify());
                }
            });
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        _window: &mut Window,
        _cx: &mut App,
    ) {
    }
}

/// Idiomatic retained Open GPUI node-graph canvas view parameterized directly on data source `S`.
///
/// Works with zero JSON overhead over `GraphStore<N, E, P>` (uncontrolled) OR any custom external
/// domain `Entity<S>` implementing [`CanvasDataSource`] (controlled).
pub struct GraphCanvas<S: CanvasDataSource + 'static = GraphStore> {
    source: Entity<S>,
    view: Rc<RefCell<CanvasView>>,
    controller: Rc<RefCell<CanvasController>>,
    registry: Rc<NodeRegistry<S>>,
    theme_provider: ThemeProvider,
    resolved_theme: GraphTheme,
    input: InputBindings,
    mounted_nodes: HashMap<NodeId, (String, AnyView)>,
    last_synced_revision: Option<u64>,
    geometry: SceneGeometryBridge,
    frame_scene: Rc<RefCell<FrameSceneState>>,
    focus_handle: FocusHandle,
    blur_subscription: Option<Subscription>,
    pointer_capture: Option<PointerCaptureHandle>,
    space_held: bool,
    auto_pan_active: bool,
    last_tick: Option<Instant>,
    fit_on_first_frame: Rc<Cell<bool>>,
    overview_zoom_threshold: Option<f32>,
    minimap: Option<MiniMapConfig>,
    minimap_dragging: Rc<Cell<bool>>,
    controls: Option<CanvasControlsConfig>,
    edge_cache: Rc<RefCell<EdgePathCache>>,
    grid_cache: Rc<RefCell<GridPathCache>>,
    on_wire_drop: Option<WireDropCallback>,
    on_context_menu: Option<ContextMenuCallback>,
    edge_style: Option<EdgeStyleResolver<S>>,
}

impl<S: CanvasDataSource + 'static> Focusable for GraphCanvas<S> {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl<S: CanvasDataSource + 'static> GraphCanvas<S> {
    /// Creates a canvas backed directly by `Entity<S>`.
    #[must_use]
    pub fn new(source: Entity<S>, registry: NodeRegistry<S>, cx: &mut Context<Self>) -> Self {
        cx.observe(&source, |this, _, cx| {
            this.sync_from_source(cx);
            cx.notify();
        })
        .detach();

        let mut view = CanvasView::new();
        let src_ref = source.read(cx);
        view.sync_graph(src_ref);
        let initial_rev = src_ref.revision();

        let input = InputBindings::default();
        let config = InteractionConfig {
            connect_on_click: input.connect_on_click,
            ..InteractionConfig::default()
        };

        Self {
            source,
            view: Rc::new(RefCell::new(view)),
            controller: Rc::new(RefCell::new(CanvasController::new(config))),
            registry: Rc::new(registry),
            theme_provider: ThemeProvider::default(),
            resolved_theme: GraphTheme::default(),
            input,
            mounted_nodes: HashMap::new(),
            last_synced_revision: initial_rev,
            geometry: SceneGeometryBridge::default(),
            frame_scene: Rc::new(RefCell::new(FrameSceneState::default())),
            focus_handle: cx.focus_handle(),
            blur_subscription: None,
            pointer_capture: None,
            space_held: false,
            auto_pan_active: false,
            last_tick: None,
            fit_on_first_frame: Rc::new(Cell::new(false)),
            overview_zoom_threshold: None,
            minimap: None,
            minimap_dragging: Rc::new(Cell::new(false)),
            controls: None,
            edge_cache: Rc::new(RefCell::new(EdgePathCache::default())),
            grid_cache: Rc::new(RefCell::new(GridPathCache::default())),
            on_wire_drop: None,
            on_context_menu: None,
            edge_style: None,
        }
    }

    #[must_use]
    pub fn with_theme(mut self, theme: GraphTheme) -> Self {
        self.theme_provider = ThemeProvider::fixed(theme);
        self.resolved_theme = theme;
        self
    }

    #[must_use]
    pub fn with_theme_provider(mut self, provider: ThemeProvider) -> Self {
        self.theme_provider = provider;
        self
    }

    #[must_use]
    pub fn with_input_preset(mut self, preset: InputPreset) -> Self {
        self.input = InputBindings::for_preset(preset);
        self.controller.borrow_mut().config.connect_on_click = self.input.connect_on_click;
        self
    }

    #[must_use]
    pub fn with_interaction_config(self, config: InteractionConfig) -> Self {
        self.controller.borrow_mut().config = config;
        self
    }

    #[must_use]
    pub fn with_fit_on_first_frame(self, fit: bool) -> Self {
        self.fit_on_first_frame.set(fit);
        self
    }

    /// Optional zoom threshold below which nodes render as compact overview cards.
    #[must_use]
    pub fn with_overview_zoom_threshold(mut self, threshold: Option<f32>) -> Self {
        self.overview_zoom_threshold = threshold;
        self
    }

    /// Enables the built-in interactive floating [`crate::MiniMap`] HUD overlay.
    #[must_use]
    pub fn with_minimap(mut self, config: MiniMapConfig) -> Self {
        self.minimap = Some(config);
        self
    }

    /// Enables the built-in floating [`crate::CanvasControls`] zoom/reset/fit HUD overlay.
    #[must_use]
    pub fn with_controls(mut self, config: CanvasControlsConfig) -> Self {
        self.controls = Some(config);
        self
    }

    #[must_use]
    pub fn with_on_wire_drop(
        mut self,
        callback: impl Fn(WireDrop, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_wire_drop = Some(Rc::new(callback));
        self
    }

    #[must_use]
    pub fn with_on_context_menu(
        mut self,
        callback: impl Fn(CanvasContextMenuEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_context_menu = Some(Rc::new(callback));
        self
    }

    #[must_use]
    pub fn with_edge_style_resolver(
        mut self,
        resolver: impl Fn(EdgeId, &S, bool, bool) -> EdgeVisualStyle + 'static,
    ) -> Self {
        self.edge_style = Some(Rc::new(resolver));
        self
    }

    #[must_use]
    pub fn source(&self) -> &Entity<S> {
        &self.source
    }

    #[must_use]
    pub fn theme(&self) -> GraphTheme {
        self.resolved_theme
    }

    #[must_use]
    pub fn registry(&self) -> &NodeRegistry<S> {
        &self.registry
    }

    /// Borrows the ephemeral [`CanvasView`] synchronously.
    pub fn with_view<R>(&self, f: impl FnOnce(&CanvasView) -> R) -> R {
        f(&self.view.borrow())
    }

    #[must_use]
    pub fn selection(&self) -> Selection {
        self.view.borrow().selection.clone()
    }

    #[must_use]
    pub fn is_node_selected(&self, node: NodeId) -> bool {
        self.view.borrow().selection.nodes.contains(&node)
    }

    #[must_use]
    pub fn viewport(&self) -> ViewportTransform {
        self.view.borrow().viewport
    }

    #[must_use]
    pub fn measured_node_sizes(&self) -> BTreeMap<NodeId, CanvasSize> {
        self.view.borrow().measured_node_sizes()
    }

    #[must_use]
    pub fn mounted_node_count(&self) -> usize {
        self.mounted_nodes.len()
    }

    pub fn set_viewport(&mut self, viewport: ViewportTransform, cx: &mut Context<Self>) {
        if viewport.is_valid() {
            self.view.borrow_mut().viewport = viewport;
            cx.notify();
        }
    }

    /// Fits all visible nodes (or selected nodes if `only_selected`) into the canvas viewport.
    pub fn fit_view(&mut self, only_selected: bool, cx: &mut Context<Self>) -> bool {
        let size = self.geometry.viewport_size();
        if !size.is_positive_finite() {
            return false;
        }
        let padding = self.input.fit_view_padding_px;
        let (min_zoom, max_zoom) = {
            let c = self.controller.borrow();
            (c.config.min_zoom, c.config.max_zoom)
        };
        let fitted = self.view.borrow_mut().fit_view(
            self.source.read(cx),
            size,
            padding,
            min_zoom,
            max_zoom,
            only_selected,
        );
        if fitted {
            cx.notify();
        }
        fitted
    }

    pub fn zoom_by(&mut self, factor: f32, cx: &mut Context<Self>) {
        let size = self.geometry.viewport_size();
        let center = if size.is_positive_finite() {
            ViewPoint::new(size.width * 0.5, size.height * 0.5)
        } else {
            ViewPoint::default()
        };
        let mut view = self.view.borrow_mut();
        let target = view.viewport.zoom * factor;
        let out = self
            .controller
            .borrow()
            .on_wheel_zoom(&mut view, center, target);
        drop(view);
        if out.needs_redraw {
            cx.notify();
        }
    }

    /// Resets zoom to `1.0` while keeping the canvas viewport center pinned.
    pub fn reset_zoom(&mut self, cx: &mut Context<Self>) {
        let size = self.geometry.viewport_size();
        let center = if size.is_positive_finite() {
            ViewPoint::new(size.width * 0.5, size.height * 0.5)
        } else {
            ViewPoint::default()
        };
        let mut view = self.view.borrow_mut();
        let out = self
            .controller
            .borrow()
            .on_wheel_zoom(&mut view, center, 1.0);
        drop(view);
        if out.needs_redraw {
            cx.notify();
        }
    }

    /// Pans the viewport so `canvas_point` sits at the center of the canvas viewport.
    pub fn center_on_canvas_point(&mut self, canvas_point: CanvasPoint, cx: &mut Context<Self>) {
        if !canvas_point.is_finite() {
            return;
        }
        let size = self.geometry.viewport_size();
        if !size.is_positive_finite() {
            return;
        }
        let constraints = self.controller.borrow().constraints;
        let mut view = self.view.borrow_mut();
        let zoom = view.viewport.zoom;
        let Some(candidate) = ViewportTransform::new(
            CanvasPoint::new(
                size.width * 0.5 / zoom - canvas_point.x,
                size.height * 0.5 / zoom - canvas_point.y,
            ),
            zoom,
        ) else {
            return;
        };
        if let Some(next) = constrain_viewport(candidate, constraints)
            && next != view.viewport
        {
            view.viewport = next;
            drop(view);
            cx.notify();
        }
    }

    /// Copies the currently selected nodes (and internal edges) via `CanvasDataSource`.
    pub fn copy_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let nodes: Vec<NodeId> = self.view.borrow().selection.nodes.iter().copied().collect();
        if nodes.is_empty() {
            return false;
        }
        self.source.update(cx, |src, _| src.copy_selection(&nodes))
    }

    /// Pastes the clipboard subgraph shifted by `offset` and selects the newly inserted elements.
    pub fn paste(&mut self, cx: &mut Context<Self>) -> bool {
        let created = self.source.update(cx, |src, cx| {
            let res = src.paste_clipboard(CanvasPoint::new(36.0, 36.0));
            if res.as_ref().is_some_and(|(n, _)| !n.is_empty()) {
                cx.notify();
            }
            res
        });
        self.select_created_subgraph(created, cx)
    }

    /// Duplicates the currently selected nodes (and internal edges) and selects the new copies.
    pub fn duplicate_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let nodes: Vec<NodeId> = self.view.borrow().selection.nodes.iter().copied().collect();
        if nodes.is_empty() {
            return false;
        }
        let created = self.source.update(cx, |src, cx| {
            let res = src.duplicate_selection(&nodes, CanvasPoint::new(36.0, 36.0));
            if res.as_ref().is_some_and(|(n, _)| !n.is_empty()) {
                cx.notify();
            }
            res
        });
        self.select_created_subgraph(created, cx)
    }

    fn select_created_subgraph(
        &mut self,
        created: Option<(Vec<NodeId>, Vec<EdgeId>)>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((new_nodes, new_edges)) = created else {
            return false;
        };
        if new_nodes.is_empty() {
            return false;
        }
        self.sync_from_source(cx);
        {
            let mut view = self.view.borrow_mut();
            view.selection.clear();
            view.selection.nodes.extend(new_nodes);
            view.selection.edges.extend(new_edges);
        }
        cx.notify();
        true
    }

    pub fn undo(&mut self, cx: &mut Context<Self>) -> bool {
        let changed = self.source.update(cx, |src, cx| {
            let ok = src.undo();
            if ok {
                cx.notify();
            }
            ok
        });
        if changed {
            self.sync_from_source(cx);
            cx.notify();
        }
        changed
    }

    pub fn redo(&mut self, cx: &mut Context<Self>) -> bool {
        let changed = self.source.update(cx, |src, cx| {
            let ok = src.redo();
            if ok {
                cx.notify();
            }
            ok
        });
        if changed {
            self.sync_from_source(cx);
            cx.notify();
        }
        changed
    }

    pub fn apply_changes(&mut self, changes: &[GraphChange], cx: &mut Context<Self>) {
        if changes.is_empty() {
            return;
        }
        self.source.update(cx, |src, cx| {
            src.apply_changes(changes);
            cx.notify();
        });
        self.sync_from_source(cx);
        cx.notify();
    }

    // -----------------------------------------------------------------------
    // Internal helpers exposed to NodeContext & PortHandle
    // -----------------------------------------------------------------------

    pub(crate) fn geometry_bridge(&self) -> SceneGeometryBridge {
        self.geometry.clone()
    }

    pub(crate) fn shared_view(&self) -> Rc<RefCell<CanvasView>> {
        Rc::clone(&self.view)
    }

    pub(crate) fn active_node_size(&self, node: NodeId, cx: &App) -> Option<CanvasSize> {
        if let Some(preview) = self.controller.borrow().resizing_node()
            && preview.node == node
        {
            return Some(preview.size);
        }
        self.source.read(cx).node(node).and_then(|n| n.size)
    }

    pub(crate) fn port_visual_state(&self, port_id: PortId, cx: &App) -> PortVisualState {
        let connected = self.source.read(cx).is_port_connected(port_id);
        let ctrl = self.controller.borrow();
        let hovered = ctrl.hovered_port() == Some(port_id);
        let candidate_valid = ctrl
            .connection_preview_target()
            .and_then(|(pid, valid)| (pid == port_id).then_some(valid));
        PortVisualState {
            connected,
            hovered,
            candidate_valid,
        }
    }

    // -----------------------------------------------------------------------
    // Pointer, wheel, pinch & keyboard handlers
    // -----------------------------------------------------------------------

    /// Selects and raises a node when clicking its body/content without stealing focus from inner
    /// inputs and without initiating a card drag.
    pub(crate) fn handle_node_select_only(
        &mut self,
        node_id: NodeId,
        modifiers: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mode = self.input.selection_mode(modifiers, cx);
        let src = self.source.read(cx);
        let policy = src.policy();
        let out = self.controller.borrow_mut().select_node_only(
            src,
            &mut self.view.borrow_mut(),
            node_id,
            mode,
            &policy,
        );
        self.finish_interaction_output(out, window, cx);
    }

    /// Selects, raises, focuses the canvas, and arms node dragging when pressing a `drag_handle`.
    pub(crate) fn handle_node_drag_mouse_down(
        &mut self,
        node_id: NodeId,
        window_pos: Point<Pixels>,
        modifiers: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_handle.focus(window, cx);
        let pos = self.geometry.to_view_point(window_pos);
        let mode = self.input.selection_mode(modifiers, cx);

        let src = self.source.read(cx);
        let policy = src.policy();
        let out = self.controller.borrow_mut().on_node_pointer_down(
            src,
            &mut self.view.borrow_mut(),
            node_id,
            pos,
            mode,
            &policy,
        );
        if self.controller.borrow().is_pointer_captured()
            && let Some(handle) = &self.pointer_capture
        {
            let _ = window.capture_pointer(handle, MouseButton::Left);
        }
        self.finish_interaction_output(out, window, cx);
    }

    pub(crate) fn handle_port_mouse_down(
        &mut self,
        port_id: PortId,
        window_pos: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_handle.focus(window, cx);
        let pos = self.geometry.to_view_point(window_pos);

        let src = self.source.read(cx);
        let policy = src.policy();
        let validator = |a: PortId, b: PortId| src.validate_custom_connection(a, b);
        let out = self.controller.borrow_mut().on_port_pointer_down(
            src,
            &mut self.view.borrow_mut(),
            port_id,
            pos,
            &policy,
            Some(&validator),
        );
        if self.controller.borrow().is_pointer_captured()
            && let Some(handle) = &self.pointer_capture
        {
            let _ = window.capture_pointer(handle, MouseButton::Left);
        }
        self.finish_interaction_output(out, window, cx);
    }

    fn handle_canvas_mouse_down(
        &mut self,
        button: MouseButton,
        window_pos: Point<Pixels>,
        modifiers: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_handle.focus(window, cx);
        let pos = self.geometry.to_view_point(window_pos);

        let action = match button {
            MouseButton::Middle if self.input.middle_button_pan => Some(CanvasPressAction::Pan),
            MouseButton::Right if self.input.right_button_pan => Some(CanvasPressAction::Pan),
            MouseButton::Right => {
                if let Some(cb) = self.on_context_menu.clone() {
                    let (target, canvas_pos) = {
                        let src = self.source.read(cx);
                        let mut view = self.view.borrow_mut();
                        let cfg = self.controller.borrow().config;
                        let target = if let Some(pid) = view.pick_port(
                            src,
                            pos,
                            cfg.connection_acquire_radius_px * 0.75,
                            |_| true,
                        ) {
                            ContextMenuTarget::Port(pid)
                        } else if let Some(nid) = view.pick_node(src, pos) {
                            ContextMenuTarget::Node(nid)
                        } else if let Some(eid) = view.pick_edge(src, pos, cfg.edge_pick_radius_px)
                        {
                            ContextMenuTarget::Edge(eid)
                        } else {
                            ContextMenuTarget::Background
                        };
                        (target, pos.to_canvas_point(view.viewport))
                    };
                    if let Some(canvas_pos) = canvas_pos {
                        cb(
                            CanvasContextMenuEvent {
                                target,
                                canvas_pos,
                                view_pos: pos,
                            },
                            window,
                            cx,
                        );
                    }
                }
                return;
            }
            MouseButton::Left if self.space_held && self.input.space_left_pan => {
                Some(CanvasPressAction::Pan)
            }
            MouseButton::Left => Some(CanvasPressAction::SelectOrMarquee),
            _ => None,
        };
        let Some(action) = action else {
            return;
        };

        let mode = self.input.selection_mode(modifiers, cx);
        let src = self.source.read(cx);
        let policy = src.policy();
        let out = self.controller.borrow_mut().on_canvas_pointer_down(
            src,
            &mut self.view.borrow_mut(),
            pos,
            action,
            mode,
            &policy,
        );
        if self.controller.borrow().is_pointer_captured()
            && let Some(handle) = &self.pointer_capture
        {
            let _ = window.capture_pointer(handle, button);
        }
        self.finish_interaction_output(out, window, cx);
    }

    fn handle_pointer_move(
        &mut self,
        window_pos: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pos = self.geometry.to_view_point(window_pos);
        let vp_size = self.geometry.viewport_size();
        let src = self.source.read(cx);
        let policy = src.policy();
        let validator = |a: PortId, b: PortId| src.validate_custom_connection(a, b);
        let out = self.controller.borrow_mut().on_pointer_move(
            src,
            &mut self.view.borrow_mut(),
            pos,
            vp_size,
            &policy,
            Some(&validator),
        );
        self.finish_interaction_output(out, window, cx);
    }

    fn handle_pointer_up(
        &mut self,
        window_pos: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(handle) = &self.pointer_capture {
            let _ = window.release_pointer(handle);
        }
        self.auto_pan_active = false;
        self.last_tick = None;

        if self.controller.borrow().is_idle() {
            return;
        }
        let pos = self.geometry.to_view_point(window_pos);
        let src = self.source.read(cx);
        let policy = src.policy();
        let validator = |a: PortId, b: PortId| src.validate_custom_connection(a, b);
        let out = self.controller.borrow_mut().on_pointer_up(
            src,
            &mut self.view.borrow_mut(),
            pos,
            &policy,
            Some(&validator),
        );
        self.finish_interaction_output(out, window, cx);
    }

    fn handle_resize_handle_mouse_down(
        &mut self,
        node_id: NodeId,
        handle: ResizeHandle,
        window_pos: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_handle.focus(window, cx);
        let pos = self.geometry.to_view_point(window_pos);
        let src = self.source.read(cx);
        let policy = src.policy();
        let out = self.controller.borrow_mut().on_resize_handle_pointer_down(
            src,
            &mut self.view.borrow_mut(),
            node_id,
            handle,
            pos,
            &policy,
        );
        if self.controller.borrow().is_pointer_captured()
            && let Some(capture) = &self.pointer_capture
        {
            let _ = window.capture_pointer(capture, MouseButton::Left);
        }
        self.finish_interaction_output(out, window, cx);
    }

    fn handle_edge_reconnect_mouse_down(
        &mut self,
        edge_id: EdgeId,
        endpoint: EdgeEndpoint,
        window_pos: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_handle.focus(window, cx);
        let pos = self.geometry.to_view_point(window_pos);
        let src = self.source.read(cx);
        let policy = src.policy();
        let out = self.controller.borrow_mut().begin_edge_reconnect(
            src,
            &self.view.borrow(),
            edge_id,
            endpoint,
            pos,
            &policy,
        );
        if self.controller.borrow().is_pointer_captured()
            && let Some(capture) = &self.pointer_capture
        {
            let _ = window.capture_pointer(capture, MouseButton::Left);
        }
        self.finish_interaction_output(out, window, cx);
    }

    fn handle_pointer_cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(handle) = &self.pointer_capture {
            let _ = window.release_pointer(handle);
        }
        self.space_held = false;
        self.auto_pan_active = false;
        self.last_tick = None;
        let out = self.controller.borrow_mut().cancel();
        if out.needs_redraw {
            cx.notify();
        }
    }

    fn handle_scroll(
        &mut self,
        delta: ScrollDelta,
        position: Point<Pixels>,
        modifiers: Modifiers,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> ScrollWheelIntent {
        // Respect inner scroll containers (e.g. ScrollArea inside a node calls window.prevent_default()).
        if window.default_prevented() {
            return ScrollWheelIntent::allow_default();
        }
        let px_delta = delta.pixel_delta(px(20.0));
        let should_zoom = match self.input.wheel {
            WheelMode::Zoom => !modifiers.shift,
            WheelMode::Pan => modifiers.secondary(cx) || modifiers.control,
        };
        let mut view = self.view.borrow_mut();
        let out = if should_zoom {
            let anchor = self.geometry.to_view_point(position);
            // Positive delta.y = wheel UP = zoom IN; negative delta.y = wheel DOWN = zoom OUT.
            let factor = (px_delta.y.as_f32() * self.input.wheel_zoom_sensitivity).exp();
            let target = view.viewport.zoom * factor;
            self.controller
                .borrow()
                .on_wheel_zoom(&mut view, anchor, target)
        } else {
            let dx = if modifiers.shift && px_delta.x.as_f32().abs() < 0.01 {
                px_delta.y.as_f32()
            } else {
                px_delta.x.as_f32()
            };
            let dy = if modifiers.shift && px_delta.x.as_f32().abs() < 0.01 {
                0.0
            } else {
                px_delta.y.as_f32()
            };
            self.controller
                .borrow()
                .on_wheel_pan(&mut view, ViewDelta::new(dx, dy))
        };
        drop(view);
        if out.needs_redraw {
            cx.notify();
        }
        ScrollWheelIntent::handled().stop_propagation()
    }

    fn handle_pinch(&mut self, event: &TargetedEvent<PinchEvent>, cx: &mut Context<Self>) {
        let win_ev = event.window_event();
        if !win_ev.delta.is_finite() || win_ev.delta.abs() <= f32::EPSILON {
            return;
        }
        let anchor = self.geometry.to_view_point(win_ev.position);
        let factor = (1.0 + win_ev.delta).clamp(0.25, 4.0);
        let mut view = self.view.borrow_mut();
        let target = view.viewport.zoom * factor;
        let out = self
            .controller
            .borrow()
            .on_wheel_zoom(&mut view, anchor, target);
        drop(view);
        if out.needs_redraw {
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Only handle canvas shortcuts when the canvas itself (not an inner TextInput) has focus.
        if !self.focus_handle.is_focused(window) {
            return;
        }
        let key = event.keystroke.key.as_str();
        let mods = event.keystroke.modifiers;
        if key == "space" {
            self.space_held = true;
            return;
        }
        if mods.secondary(cx) && key == "z" {
            if mods.shift {
                self.redo(cx);
            } else {
                self.undo(cx);
            }
            cx.stop_propagation();
            return;
        }
        if mods.secondary(cx) && key == "y" {
            self.redo(cx);
            cx.stop_propagation();
            return;
        }
        if mods.secondary(cx) && key == "c" {
            if self.copy_selection(cx) {
                cx.stop_propagation();
            }
            return;
        }
        if mods.secondary(cx) && key == "v" {
            if self.paste(cx) {
                cx.stop_propagation();
            }
            return;
        }
        if mods.secondary(cx) && key == "d" {
            if self.duplicate_selection(cx) {
                cx.stop_propagation();
            }
            return;
        }
        let action = match key {
            "escape" => Some(CanvasKeyAction::Escape),
            "backspace" | "delete" => Some(CanvasKeyAction::DeleteSelection),
            "a" if mods.secondary(cx) => Some(CanvasKeyAction::SelectAll),
            "left" => Some(CanvasKeyAction::Nudge {
                dx: -1,
                dy: 0,
                fast: mods.shift,
            }),
            "right" => Some(CanvasKeyAction::Nudge {
                dx: 1,
                dy: 0,
                fast: mods.shift,
            }),
            "up" => Some(CanvasKeyAction::Nudge {
                dx: 0,
                dy: -1,
                fast: mods.shift,
            }),
            "down" => Some(CanvasKeyAction::Nudge {
                dx: 0,
                dy: 1,
                fast: mods.shift,
            }),
            _ => None,
        };
        let Some(action) = action else {
            return;
        };

        let src = self.source.read(cx);
        let policy = src.policy();
        let out =
            self.controller
                .borrow_mut()
                .on_key(src, &mut self.view.borrow_mut(), action, &policy);
        cx.stop_propagation();
        self.finish_interaction_output(out, window, cx);
    }

    fn handle_key_up(&mut self, event: &KeyUpEvent) {
        if event.keystroke.key == "space" {
            self.space_held = false;
        }
    }

    fn finish_interaction_output(
        &mut self,
        out: jellyflow::InteractionOutput,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !out.changes.is_empty() {
            self.source.update(cx, |src, cx| {
                src.apply_changes(&out.changes);
                cx.notify();
            });
            self.sync_from_source(cx);
        }
        if let Some(drop) = out.dropped_wire
            && let Some(cb) = self.on_wire_drop.clone()
        {
            cb(drop, window, cx);
        }
        if out.needs_tick && !self.auto_pan_active {
            self.auto_pan_active = true;
            self.last_tick = Some(Instant::now());
            cx.on_next_frame(window, Self::advance_auto_pan);
        } else if !out.needs_tick {
            self.auto_pan_active = false;
            self.last_tick = None;
        }
        if out.needs_redraw || !out.changes.is_empty() {
            cx.notify();
        }
    }

    fn advance_auto_pan(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.auto_pan_active || !self.controller.borrow().is_pointer_captured() {
            self.auto_pan_active = false;
            self.last_tick = None;
            return;
        }
        let now = Instant::now();
        let dt = self
            .last_tick
            .map_or(1.0 / 60.0, |prev| now.duration_since(prev).as_secs_f32())
            .clamp(0.001, 0.05);
        self.last_tick = Some(now);
        let vp_size = self.geometry.viewport_size();
        let src = self.source.read(cx);
        let policy = src.policy();
        let validator = |a: PortId, b: PortId| src.validate_custom_connection(a, b);
        let out = self.controller.borrow_mut().on_tick(
            src,
            &mut self.view.borrow_mut(),
            dt,
            vp_size,
            &policy,
            Some(&validator),
        );
        if out.needs_tick {
            cx.on_next_frame(window, Self::advance_auto_pan);
        } else {
            self.auto_pan_active = false;
            self.last_tick = None;
        }
        if out.needs_redraw {
            cx.notify();
        }
    }

    fn sync_from_source(&mut self, cx: &App) {
        let src = self.source.read(cx);
        let rev = src.revision();
        if rev.is_some() && self.last_synced_revision == rev {
            return;
        }
        self.last_synced_revision = rev;
        self.view.borrow_mut().sync_graph(src);

        let mut live_nodes: HashMap<NodeId, String> = HashMap::new();
        src.for_each_node(&mut |node| {
            live_nodes.insert(node.id, node.kind.into_owned());
        });
        self.mounted_nodes
            .retain(|id, (kind, _)| live_nodes.get(id).is_some_and(|k| k == kind));
    }

    fn ensure_mounted_node(
        &mut self,
        node_id: NodeId,
        kind: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyView> {
        if let Some((existing_kind, view)) = self.mounted_nodes.get(&node_id)
            && existing_kind == kind
        {
            return Some(view.clone());
        }
        let def = self.registry.get(kind)?;
        let node_ctx = NodeContext::new(
            node_id,
            kind.to_owned(),
            self.source.clone(),
            cx.weak_entity(),
        );
        let view = def.create_view(node_ctx, window, cx);
        self.mounted_nodes
            .insert(node_id, (kind.to_owned(), view.clone()));
        Some(view)
    }
}

impl<S: CanvasDataSource + 'static> Render for GraphCanvas<S> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.pointer_capture.is_none() {
            self.pointer_capture = Some(window.new_pointer_capture_handle());
        }
        if self.blur_subscription.is_none() {
            let focus = self.focus_handle.clone();
            self.blur_subscription = Some(cx.on_blur(&focus, window, |this, _, _| {
                this.space_held = false;
            }));
        }

        // Resolve theme dynamically (supports Fixed, SystemAppearance, and UI ThemeResolver).
        let theme = self.theme_provider.resolve(window, cx);
        self.resolved_theme = theme;

        self.sync_from_source(cx);

        let viewport = self.view.borrow().viewport;
        self.geometry.begin_frame(viewport);

        let vp_size = self.geometry.viewport_size();
        let has_bounds = vp_size.is_positive_finite();

        // Snapshot visible node specs, edge labels, and selected-edge reconnect handles synchronously.
        let mut visible_node_specs = Vec::new();
        let mut edge_labels: Vec<(String, jellyflow::ViewPoint, bool)> = Vec::new();
        let mut reconnect_knobs: Vec<(EdgeId, EdgeEndpoint, jellyflow::ViewPoint)> = Vec::new();
        let drag_presentation = {
            let src = self.source.read(cx);
            let policy = src.policy();
            let mut view = self.view.borrow_mut();
            let pres = self.controller.borrow().presentation(src, &view);
            let visible_ids: Vec<NodeId> = if has_bounds {
                view.visible_nodes(src, ViewRect::new(ViewPoint::default(), vp_size), 128.0)
            } else {
                view.draw_order.clone()
            };
            for id in visible_ids {
                if let Some(node) = src.node(id)
                    && !node.hidden
                {
                    let known_size = node
                        .size
                        .or_else(|| view.node_size(id))
                        .unwrap_or(view.default_node_size);
                    let resizable = policy.node_resizable(&node);
                    visible_node_specs.push((
                        id,
                        node.kind.into_owned(),
                        node.pos,
                        node.origin,
                        node.size,
                        known_size,
                        resizable,
                    ));
                }
            }

            let hidden_reconnecting = pres
                .connection_preview
                .as_ref()
                .and_then(|p| p.reconnecting_edge);

            // Collect labeled visible edges and floating reconnect knobs for selected edges.
            if has_bounds {
                let dragging_opt =
                    (!pres.dragging_nodes.is_empty()).then_some(&pres.dragging_nodes);
                let edge_ids = view.visible_edge_ids(
                    src,
                    ViewRect::new(ViewPoint::default(), vp_size),
                    dragging_opt,
                );
                for eid in edge_ids {
                    if Some(eid) == hidden_reconnecting {
                        continue;
                    }
                    let Some(facts) = src.edge(eid) else {
                        continue;
                    };
                    let selected = view.selection.edges.contains(&eid);
                    let has_label = facts.label.as_deref().is_some_and(|s| !s.is_empty());
                    if !has_label && !selected {
                        continue;
                    }
                    let dynamic_route = if !pres.dragging_nodes.is_empty() {
                        view.resolve_edge_with_offset(src, &facts, |nid| {
                            if pres.dragging_nodes.contains(&nid) {
                                pres.drag_delta
                            } else {
                                CanvasPoint::default()
                            }
                        })
                    } else {
                        None
                    };
                    let Some(route) = dynamic_route.as_ref().or_else(|| view.edge_route(eid))
                    else {
                        continue;
                    };

                    if let Some(label) = facts.label.as_deref().filter(|s| !s.is_empty())
                        && let Some(screen) =
                            viewport.screen_point_for_canvas(route.path.label.point)
                    {
                        edge_labels.push((label.to_owned(), screen, selected));
                    }

                    if selected
                        && let (Some(src_screen), Some(dst_screen)) = (
                            viewport.screen_point_for_canvas(route.endpoints.source.point),
                            viewport.screen_point_for_canvas(route.endpoints.target.point),
                        )
                    {
                        let inset = if src_screen.distance_to(dst_screen) > 48.0 {
                            14.0
                        } else {
                            0.0
                        };
                        if policy.edge_reconnectable(&facts, EdgeEndpoint::Source)
                            && let Ok(sample) = route.path.sample(EdgePathAnchor::Source)
                        {
                            let knob_pos = ViewPoint::new(
                                src_screen.x + sample.tangent.x * inset,
                                src_screen.y + sample.tangent.y * inset,
                            );
                            reconnect_knobs.push((eid, EdgeEndpoint::Source, knob_pos));
                        }
                        if policy.edge_reconnectable(&facts, EdgeEndpoint::Target)
                            && let Ok(sample) = route.path.sample(EdgePathAnchor::Target)
                        {
                            let knob_pos = ViewPoint::new(
                                dst_screen.x - sample.tangent.x * inset,
                                dst_screen.y - sample.tangent.y * inset,
                            );
                            reconnect_knobs.push((eid, EdgeEndpoint::Target, knob_pos));
                        }
                    }
                }
            }
            pres
        };

        let overview_mode = self
            .overview_zoom_threshold
            .is_some_and(|threshold| viewport.zoom < threshold);

        // NodeFrameElement callback: select & raise WITHOUT stealing focus or starting drag.
        let select_weak = cx.weak_entity();
        let on_node_select: NodeSelectHandler = Rc::new(move |node_id, _pos, mods, window, cx| {
            if let Some(canvas) = select_weak.upgrade() {
                canvas.update(cx, |this, cx| {
                    this.handle_node_select_only(node_id, mods, window, cx);
                });
            }
        });

        let mut node_elements: Vec<AnyElement> = Vec::with_capacity(visible_node_specs.len());
        for (node_id, kind, pos, origin, explicit_size, known_size, resizable) in visible_node_specs
        {
            let live_resize = drag_presentation
                .resizing_node
                .filter(|r| r.node == node_id);
            let drag_offset = if drag_presentation.dragging_nodes.contains(&node_id) {
                drag_presentation.drag_delta
            } else {
                CanvasPoint::default()
            };
            let display_pos = live_resize.map_or_else(|| pos.offset(drag_offset), |r| r.pos);
            let effective_explicit_size = live_resize.map(|r| r.size).or(explicit_size);
            let effective_known_size = live_resize.map_or(known_size, |r| r.size);
            let canonical_frame_pos = live_resize.map_or(pos, |r| r.pos);
            let orig = normalized_origin(origin);
            // Offset visual top-left by `-size * origin` so `Node::origin != (0, 0)` aligns
            // identically with CanvasView rects, ports, wires, and guides.
            let top_left = CanvasPoint::new(
                display_pos.x - effective_known_size.width * orig.0,
                display_pos.y - effective_known_size.height * orig.1,
            );
            let screen = viewport
                .screen_point_for_canvas(top_left)
                .unwrap_or_default();
            let selected = self.is_node_selected(node_id);

            let inner: AnyElement = if overview_mode {
                let title = self
                    .registry
                    .get(&kind)
                    .map_or(kind.as_str(), |d| d.title.as_str());
                let drag_weak = cx.weak_entity();
                div()
                    .w(px(effective_known_size.width))
                    .h(px(effective_known_size.height))
                    .rounded(px(theme.node_radius))
                    .bg(theme.node_header_bg)
                    .border_2()
                    .border_color(if selected {
                        theme.node_selected_border
                    } else {
                        theme.node_border
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_grab()
                    .text_sm()
                    .text_color(theme.node_title)
                    .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                        let win_ev = ev.window_event();
                        if let Some(canvas) = drag_weak.upgrade() {
                            cx.stop_propagation();
                            canvas.update(cx, |c, cx| {
                                c.handle_node_drag_mouse_down(
                                    node_id,
                                    win_ev.position,
                                    win_ev.modifiers,
                                    window,
                                    cx,
                                );
                            });
                        }
                    })
                    .child(title.to_owned())
                    .into_any_element()
            } else if let Some(view) = self.ensure_mounted_node(node_id, &kind, window, cx) {
                view.into_any_element()
            } else {
                div()
                    .p(px(10.0))
                    .rounded(px(theme.node_radius))
                    .bg(theme.node_bg)
                    .border_1()
                    .border_color(theme.edge_preview_invalid)
                    .text_xs()
                    .text_color(theme.node_title)
                    .child(format!("Unregistered node: {kind}"))
                    .into_any_element()
            };

            let mut framed = div().relative().child(NodeFrameElement::new(
                node_id,
                canonical_frame_pos,
                origin,
                overview_mode,
                self.geometry.clone(),
                Rc::clone(&on_node_select),
                inner,
            ));
            if let Some(sz) = effective_explicit_size {
                framed = framed.w(px(sz.width)).h(px(sz.height));
            }
            if selected && resizable && !overview_mode {
                for handle in [
                    ResizeHandle::TopLeft,
                    ResizeHandle::TopRight,
                    ResizeHandle::BottomLeft,
                    ResizeHandle::BottomRight,
                ] {
                    framed = framed.child(render_resize_handle(
                        node_id,
                        handle,
                        theme,
                        cx.weak_entity(),
                    ));
                }
            }

            let positioned = if (viewport.zoom - 1.0).abs() > 1e-4 {
                if let Ok(transform) = SubtreeTransform::try_new(
                    Size::new(viewport.zoom, viewport.zoom),
                    Point::default(),
                    SubtreeTransformOrigin::TOP_LEFT,
                ) {
                    div()
                        .absolute()
                        .left(px(screen.x))
                        .top(px(screen.y))
                        .child(framed.with_subtree_transform(transform))
                        .into_any_element()
                } else {
                    div()
                        .absolute()
                        .left(px(screen.x))
                        .top(px(screen.y))
                        .child(framed)
                        .into_any_element()
                }
            } else {
                div()
                    .absolute()
                    .left(px(screen.x))
                    .top(px(screen.y))
                    .child(framed)
                    .into_any_element()
            };
            node_elements.push(positioned);
        }

        // Edge label pills rendered above resting edges and nodes.
        let label_elements: Vec<AnyElement> = edge_labels
            .into_iter()
            .map(|(text, screen, selected)| {
                div()
                    .absolute()
                    .left(px(screen.x))
                    .top(px(screen.y - 10.0))
                    .px(px(6.0))
                    .py(px(1.5))
                    .rounded(px(999.0))
                    .bg(theme.edge_label_bg)
                    .border_1()
                    .border_color(if selected {
                        theme.edge_selected
                    } else {
                        theme.edge_label_border
                    })
                    .text_xs()
                    .text_color(theme.edge_label_text)
                    .child(text)
                    .into_any_element()
            })
            .collect();

        // 1. Underlay canvas: records ElementGeometry in prepaint; paints cached grid + resting
        // edges in paint (ZERO entity.update in paint!). Selected/hovered edges are elevated into
        // `frame_scene.elevated_edges` so `overlay` draws them cleanly above nodes (`EdgeAboveNodes`).
        let underlay_source = self.source.clone();
        let underlay_view = Rc::clone(&self.view);
        let underlay_scene = Rc::clone(&self.frame_scene);
        let bridge_pre = self.geometry.clone();
        let edge_cache = Rc::clone(&self.edge_cache);
        let grid_cache = Rc::clone(&self.grid_cache);
        let edge_style_resolver = self.edge_style.clone();

        let underlay = canvas(
            move |bounds, window, _cx| {
                let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
                bridge_pre.set_scene_geometry(bounds, hitbox.geometry());
                bounds
            },
            move |bounds, _, window, cx| {
                let vp_transform = underlay_view.borrow().viewport;

                // 1a. Cached background grid
                if let Some(grid) = theme.grid_size {
                    let vp =
                        CanvasSize::new(bounds.size.width.as_f32(), bounds.size.height.as_f32());
                    let (minor, major) =
                        grid_cache
                            .borrow_mut()
                            .get_or_build(vp, grid, vp_transform, bounds.origin);
                    if let Some(path) = minor {
                        window.paint_path(path, theme.grid_minor);
                    }
                    if let Some(path) = major {
                        window.paint_path(path, theme.grid_major);
                    }
                }

                // 1b. Paint resting edges and collect selected/hovered edges for EdgeAboveNodes
                let src = underlay_source.read(cx);
                let mut view = underlay_view.borrow_mut();
                let mut scene = underlay_scene.borrow_mut();
                scene.elevated_edges.clear();
                let pres = scene.presentation.clone();

                let view_rect = ViewRect::new(
                    ViewPoint::default(),
                    jellyflow::ViewSize::new(
                        bounds.size.width.as_f32(),
                        bounds.size.height.as_f32(),
                    ),
                );
                let dragging_active = !pres.dragging_nodes.is_empty();
                let dragging_opt = dragging_active.then_some(&pres.dragging_nodes);
                let hidden_reconnecting = pres
                    .connection_preview
                    .as_ref()
                    .and_then(|p| p.reconnecting_edge);

                let edge_ids = view.visible_edge_ids(src, view_rect, dragging_opt);
                let mut cache = edge_cache.borrow_mut();
                let mut resting_to_paint = Vec::with_capacity(edge_ids.len());

                for edge_id in edge_ids {
                    if Some(edge_id) == hidden_reconnecting {
                        continue;
                    }
                    let Some(edge_facts) = src.edge(edge_id) else {
                        continue;
                    };
                    let dynamic_route = if dragging_active {
                        view.resolve_edge_with_offset(src, &edge_facts, |nid| {
                            if pres.dragging_nodes.contains(&nid) {
                                pres.drag_delta
                            } else {
                                CanvasPoint::default()
                            }
                        })
                    } else {
                        None
                    };
                    let Some(route) = dynamic_route.as_ref().or_else(|| view.edge_route(edge_id))
                    else {
                        continue;
                    };

                    let selected = view.selection.edges.contains(&edge_id);
                    let hovered = pres.hovered_edge == Some(edge_id);
                    let elevate = selected || hovered;

                    let style = if let Some(resolve) = &edge_style_resolver {
                        resolve(edge_id, src, selected, hovered)
                    } else {
                        let color = if selected {
                            theme.edge_selected
                        } else if hovered {
                            theme.edge_hover
                        } else {
                            theme.edge_default
                        };
                        let width = if elevate {
                            theme.edge_width + 0.75
                        } else {
                            theme.edge_width
                        };
                        EdgeVisualStyle::solid(color, width).with_target_marker(EdgeMarker::Arrow)
                    };

                    // For resting edges painted behind opaque node cards, back the arrowhead off
                    // to the outer node border when the port sits inside card padding so arrows
                    // are never occluded by the card background.
                    let backoff_px = if elevate {
                        0.0
                    } else {
                        target_border_backoff_px(src, &view, edge_facts.to, vp_transform.zoom)
                    };

                    let built = if dragging_active {
                        build_edge_stroke(&route.path, style, vp_transform, bounds.origin).map(
                            |stroke| {
                                let marker = build_target_marker(
                                    &route.path,
                                    style.target_marker,
                                    scaled_marker_size(style.width, vp_transform.zoom),
                                    backoff_px,
                                    vp_transform,
                                    bounds.origin,
                                );
                                (stroke, marker)
                            },
                        )
                    } else {
                        cache.get_or_build(
                            edge_id,
                            &route.path,
                            style,
                            backoff_px,
                            vp_transform,
                            bounds.origin,
                        )
                    };

                    if let Some((stroke_path, marker_path)) = built {
                        if elevate {
                            scene
                                .elevated_edges
                                .push((stroke_path, marker_path, style.color));
                        } else {
                            resting_to_paint.push((stroke_path, marker_path, style.color));
                        }
                    }
                }
                drop(cache);
                drop(scene);
                drop(view);

                for (stroke_path, marker_path, color) in resting_to_paint {
                    window.paint_path(stroke_path, color);
                    if let Some(marker) = marker_path {
                        window.paint_path(marker, color);
                    }
                }
            },
        )
        .size_full()
        .absolute()
        .inset_0();

        // 2. Post-nodes prepaint barrier: flushes all measured node/port rects into CanvasView and
        // computes fresh post-flush presentation BEFORE paint begins.
        let flush_barrier = GeometryFlushElement {
            source: self.source.clone(),
            view: Rc::clone(&self.view),
            controller: Rc::clone(&self.controller),
            bridge: self.geometry.clone(),
            frame_scene: Rc::clone(&self.frame_scene),
            fit_on_first_frame: Rc::clone(&self.fit_on_first_frame),
            canvas_weak: cx.weak_entity(),
        };

        // 3. Overlay canvas: paints EdgeAboveNodes (selected/hovered edges), post-flush alignment
        // guides, marquee rect, and connection preview wire, AND registers Capture-phase active
        // drag + hitbox-gated Bubble hover + PointerCancel listeners.
        let overlay_entity = cx.weak_entity();
        let overlay_controller = Rc::clone(&self.controller);
        let overlay_scene = Rc::clone(&self.frame_scene);
        let overlay_view = Rc::clone(&self.view);

        let overlay = canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hitbox, window, _cx| {
                // Capture-phase active drag/connect + hitbox-gated Bubble hover (never bleeds
                // hover events through open Select/menu popups!).
                let move_entity = overlay_entity.clone();
                let move_ctrl = Rc::clone(&overlay_controller);
                let move_hitbox = hitbox.clone();
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                    let is_active = !move_ctrl.borrow().is_idle();
                    let should_handle = if is_active {
                        phase == DispatchPhase::Capture
                    } else {
                        phase == DispatchPhase::Bubble && move_hitbox.is_mouse_event_target(window)
                    };
                    if should_handle && let Some(entity) = move_entity.upgrade() {
                        if is_active && move_ctrl.borrow().is_pointer_captured() {
                            cx.stop_propagation();
                        }
                        entity.update(cx, |this, cx| {
                            this.handle_pointer_move(ev.position, window, cx);
                        });
                    }
                });

                let up_entity = overlay_entity.clone();
                let up_ctrl = Rc::clone(&overlay_controller);
                window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, cx| {
                    let captured = up_ctrl.borrow().is_pointer_captured();
                    if captured
                        && phase == DispatchPhase::Capture
                        && let Some(entity) = up_entity.upgrade()
                    {
                        cx.stop_propagation();
                        entity.update(cx, |this, cx| {
                            this.handle_pointer_up(ev.position, window, cx);
                        });
                    }
                });

                let cancel_entity = overlay_entity.clone();
                window.on_pointer_cancel(move |_ev: &PointerCancelEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture
                        && let Some(entity) = cancel_entity.upgrade()
                    {
                        entity.update(cx, |this, cx| {
                            this.handle_pointer_cancel(window, cx);
                        });
                    }
                });

                let vp = overlay_view.borrow().viewport;
                let scene = overlay_scene.borrow();

                // EdgeAboveNodes: selected & hovered edges cleanly above nodes
                for (stroke_path, marker_path, color) in &scene.elevated_edges {
                    window.paint_path(stroke_path.clone(), *color);
                    if let Some(marker) = marker_path {
                        window.paint_path(marker.clone(), *color);
                    }
                }

                // Post-flush alignment guides (zero 1-frame lag)
                for guide in &scene.presentation.alignment_guides {
                    match guide.axis {
                        AlignmentAxis::Vertical => {
                            if let Some(pt) = project_point(
                                CanvasPoint::new(guide.coordinate, 0.0),
                                vp,
                                bounds.origin,
                            ) {
                                window.paint_quad(fill(
                                    Bounds::new(
                                        point(pt.x, bounds.origin.y),
                                        size(px(1.0), bounds.size.height),
                                    ),
                                    theme.guide_line,
                                ));
                            }
                        }
                        AlignmentAxis::Horizontal => {
                            if let Some(pt) = project_point(
                                CanvasPoint::new(0.0, guide.coordinate),
                                vp,
                                bounds.origin,
                            ) {
                                window.paint_quad(fill(
                                    Bounds::new(
                                        point(bounds.origin.x, pt.y),
                                        size(bounds.size.width, px(1.0)),
                                    ),
                                    theme.guide_line,
                                ));
                            }
                        }
                    }
                }

                // Marquee selection box
                if let Some(rect) = scene.presentation.marquee_rect
                    && let Some(max) = rect.checked_max()
                    && let (Some(tl), Some(br)) = (
                        project_point(rect.origin, vp, bounds.origin),
                        project_point(max, vp, bounds.origin),
                    )
                {
                    let marquee_bounds = Bounds::from_corners(tl, br);
                    window.paint_quad(fill(marquee_bounds, theme.marquee_fill));
                    window.paint_quad(outline(
                        marquee_bounds,
                        theme.marquee_border,
                        open_gpui::BorderStyle::Solid,
                    ));
                }

                // Active connection preview wire (post-flush anchors, zero 1-frame lag)
                if let Some(preview) = &scene.presentation.connection_preview
                    && let Some(path) = &preview.path
                {
                    let (color, pattern) = match preview.valid {
                        Some(true) => (theme.edge_preview_valid, EdgeStrokePattern::Solid),
                        Some(false) => (theme.edge_preview_invalid, EdgeStrokePattern::Dashed),
                        None => (theme.edge_preview_neutral, EdgeStrokePattern::Dashed),
                    };
                    let style =
                        EdgeVisualStyle::solid(color, theme.edge_width + 0.5).with_pattern(pattern);
                    if let Some(stroke) = build_edge_stroke(path, style, vp, bounds.origin) {
                        window.paint_path(stroke, color);
                    }
                }
            },
        )
        .size_full()
        .absolute()
        .inset_0();

        // Floating reconnect grab knobs on selected edges (enables Source & Multi-port reconnect).
        let reconnect_knob_elements: Vec<AnyElement> = reconnect_knobs
            .into_iter()
            .map(|(edge_id, endpoint, screen)| {
                let knob_weak = cx.weak_entity();
                div()
                    .absolute()
                    .left(px(screen.x - 8.0))
                    .top(px(screen.y - 8.0))
                    .size(px(16.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor(CursorStyle::OpenHand)
                    .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                        let win_ev = ev.window_event();
                        cx.stop_propagation();
                        if let Some(canvas) = knob_weak.upgrade() {
                            canvas.update(cx, |this, cx| {
                                this.handle_edge_reconnect_mouse_down(
                                    edge_id,
                                    endpoint,
                                    win_ev.position,
                                    window,
                                    cx,
                                );
                            });
                        }
                    })
                    .child(
                        div()
                            .size(px(10.0))
                            .rounded(px(999.0))
                            .bg(theme.node_bg)
                            .border_2()
                            .border_color(theme.edge_selected),
                    )
                    .into_any_element()
            })
            .collect();

        let scroll_weak = cx.weak_entity();
        let mut root = div()
            .id("jellyflow-canvas")
            .relative()
            .size_full()
            .bg(theme.background)
            .track_focus(&self.focus_handle)
            .on_any_mouse_down(cx.listener(
                |this, ev: &TargetedEvent<open_gpui::MouseDownEvent>, window, cx| {
                    let win_ev = ev.window_event();
                    this.handle_canvas_mouse_down(
                        win_ev.button,
                        win_ev.position,
                        win_ev.modifiers,
                        window,
                        cx,
                    );
                },
            ))
            .on_scroll(move |ev, window, cx| {
                let win_ev = ev.window_event();
                if let Some(canvas) = scroll_weak.upgrade() {
                    canvas.update(cx, |this, cx| {
                        this.handle_scroll(
                            win_ev.delta,
                            win_ev.position,
                            win_ev.modifiers,
                            window,
                            cx,
                        )
                    })
                } else {
                    ScrollWheelIntent::allow_default()
                }
            })
            .on_pinch(
                cx.listener(|this, ev: &TargetedEvent<PinchEvent>, _window, cx| {
                    this.handle_pinch(ev, cx);
                }),
            )
            .on_key_down(cx.listener(Self::handle_key_down))
            .on_key_up(cx.listener(|this, ev, _, _| this.handle_key_up(ev)))
            .child(underlay)
            .children(node_elements)
            .children(label_elements)
            .child(flush_barrier)
            .child(overlay)
            .children(reconnect_knob_elements);

        if let Some(minimap_cfg) = self.minimap {
            root = root.child(render_minimap_overlay(
                self.source.clone(),
                Rc::clone(&self.view),
                self.geometry.clone(),
                cx.weak_entity(),
                theme,
                minimap_cfg,
                Rc::clone(&self.minimap_dragging),
            ));
        }

        if let Some(controls_cfg) = self.controls {
            root = root.child(render_controls_overlay(
                cx.weak_entity(),
                viewport.zoom,
                theme,
                controls_cfg,
            ));
        }

        if let Some(handle) = &self.pointer_capture {
            root = root.track_pointer_capture(handle);
        }

        root.clip_to_border_box()
    }
}

fn render_resize_handle<S: CanvasDataSource + 'static>(
    node_id: NodeId,
    handle: ResizeHandle,
    theme: GraphTheme,
    canvas_weak: open_gpui::WeakEntity<GraphCanvas<S>>,
) -> AnyElement {
    let cursor = match handle {
        ResizeHandle::TopLeft | ResizeHandle::BottomRight => CursorStyle::ResizeUpRightDownLeft,
        ResizeHandle::TopRight | ResizeHandle::BottomLeft => CursorStyle::ResizeUpLeftDownRight,
        ResizeHandle::Right => CursorStyle::ResizeLeftRight,
        ResizeHandle::Bottom => CursorStyle::ResizeUpDown,
    };
    let mut hit = div()
        .absolute()
        .size(px(14.0))
        .flex()
        .items_center()
        .justify_center()
        .cursor(cursor)
        .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
            let win_ev = ev.window_event();
            cx.stop_propagation();
            if let Some(canvas) = canvas_weak.upgrade() {
                canvas.update(cx, |this, cx| {
                    this.handle_resize_handle_mouse_down(
                        node_id,
                        handle,
                        win_ev.position,
                        window,
                        cx,
                    );
                });
            }
        })
        .child(
            div()
                .size(px(8.0))
                .rounded(px(2.0))
                .bg(theme.node_bg)
                .border_2()
                .border_color(theme.node_selected_border),
        );

    hit = match handle {
        ResizeHandle::TopLeft => hit.left(px(-6.0)).top(px(-6.0)),
        ResizeHandle::TopRight => hit.right(px(-6.0)).top(px(-6.0)),
        ResizeHandle::BottomLeft => hit.left(px(-6.0)).bottom(px(-6.0)),
        ResizeHandle::BottomRight => hit.right(px(-6.0)).bottom(px(-6.0)),
        ResizeHandle::Right => hit.right(px(-6.0)).top(px(0.0)),
        ResizeHandle::Bottom => hit.bottom(px(-6.0)).left(px(0.0)),
    };
    hit.into_any_element()
}

/// Computes how many screen pixels an incoming target marker should back off along the edge
/// tangent so it clears the opaque border of a node card when the port handle sits inset inside
/// card padding. Returns `0.0` for border-docked or overhanging ports.
fn target_border_backoff_px<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    target_port: PortId,
    zoom: f32,
) -> f32 {
    let Some(geom) = view.port_geometry(target_port) else {
        return 0.0;
    };
    let Some(node_rect) = view.node_rect(source, geom.node) else {
        return 0.0;
    };
    let r = geom.rect_in_node;
    let inset_canvas = match geom.anchor.position {
        HandlePosition::Left => r.origin.x.max(0.0),
        HandlePosition::Right => (node_rect.size.width - (r.origin.x + r.size.width)).max(0.0),
        HandlePosition::Top => r.origin.y.max(0.0),
        HandlePosition::Bottom => (node_rect.size.height - (r.origin.y + r.size.height)).max(0.0),
    };
    // Add 1.5px so the arrowhead tip touches the crisp outer border cleanly.
    if inset_canvas > 0.5 {
        inset_canvas * zoom + 1.5
    } else {
        0.0
    }
}
