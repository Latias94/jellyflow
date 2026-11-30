use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;
use std::time::Instant;

use jellyflow::{
    CanvasController, CanvasKeyAction, CanvasPoint, CanvasPressAction, CanvasSize, CanvasView,
    EdgeEndpoint, EdgeId, EdgePathAnchor, GraphChange, GraphPolicy, GraphSource, GraphStore,
    InteractionConfig, NodeId, PortId, ResizeHandle, Selection, ViewDelta, ViewPoint, ViewRect,
    ViewSize, ViewportConstraints, ViewportTransform, WireDrop, constrain_viewport,
    model::normalized_origin,
};
use open_gpui::{
    AnyElement, AnyView, App, Context, Entity, FocusHandle, Focusable, InteractiveElement,
    IntoElement, KeyDownEvent, KeyUpEvent, Modifiers, MouseButton, MouseDownEvent, ParentElement,
    PinchEvent, Pixels, Point, PointerCaptureHandle, Render, ScrollDelta, ScrollWheelIntent, Size,
    Styled, Subscription, SubtreeClipExt, SubtreePresentation, SubtreePresentationExt,
    SubtreeTransform, SubtreeTransformExt, SubtreeTransformOrigin, TargetedEvent, Window, div, px,
};

use crate::controls::{CanvasControlsConfig, render_controls_overlay};
use crate::edge::{EdgePathCache, EdgeVisualStyle, GridPathCache};
use crate::layout_cache::SceneGeometryBridge;
use crate::minimap::{MiniMapConfig, MiniMapDragState, render_minimap_overlay};
use crate::node::{NodeContext, NodeFrameElement, NodeRegistry, NodeSelectHandler};
use crate::port::{PortVisualState, port_hit_layout_size};
use crate::scene::{
    FrameSceneState, GeometryFlushElement, render_edge_bend_handles, render_edge_labels,
    render_edge_layer, render_grid_layer, render_overlay, render_reconnect_knobs,
    render_rejection_badge, render_resize_handles,
};
use crate::theme::{GraphTheme, InputBindings, InputPreset, ThemeProvider, WheelMode};

/// Minimal, strongly typed data-source trait implemented by [`GraphStore`] (uncontrolled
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
    has_custom_input_bindings: bool,
    mounted_nodes: HashMap<NodeId, (String, AnyView)>,
    last_synced_revision: Option<u64>,
    geometry: SceneGeometryBridge,
    frame_scene: Rc<RefCell<FrameSceneState>>,
    focus_handle: FocusHandle,
    pre_bubble_focus_rev: u64,
    blur_subscription: Option<Subscription>,
    activation_subscription: Option<Subscription>,
    appearance_subscription: Option<Subscription>,
    pointer_capture: Option<PointerCaptureHandle>,
    pending_right_click: Option<ViewPoint>,
    space_held: bool,
    auto_pan_active: bool,
    last_tick: Option<Instant>,
    fit_on_first_frame: Rc<Cell<bool>>,
    overview_zoom_threshold: Option<f32>,
    minimap: Option<MiniMapConfig>,
    minimap_drag: Rc<RefCell<MiniMapDragState>>,
    minimap_capture: Option<PointerCaptureHandle>,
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
            has_custom_input_bindings: false,
            mounted_nodes: HashMap::new(),
            last_synced_revision: initial_rev,
            geometry: SceneGeometryBridge::default(),
            frame_scene: Rc::new(RefCell::new(FrameSceneState::default())),
            focus_handle: cx.focus_handle(),
            pre_bubble_focus_rev: 0,
            blur_subscription: None,
            activation_subscription: None,
            appearance_subscription: None,
            pointer_capture: None,
            pending_right_click: None,
            space_held: false,
            auto_pan_active: false,
            last_tick: None,
            fit_on_first_frame: Rc::new(Cell::new(false)),
            overview_zoom_threshold: None,
            minimap: None,
            minimap_drag: Rc::new(RefCell::new(MiniMapDragState::default())),
            minimap_capture: None,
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
    pub fn with_input_preset(self, preset: InputPreset) -> Self {
        self.with_input_bindings(InputBindings::for_preset(preset))
    }

    /// Configures custom native input bindings directly (synchronizing `connect_on_click`).
    #[must_use]
    pub fn with_input_bindings(mut self, bindings: InputBindings) -> Self {
        self.input = bindings;
        self.has_custom_input_bindings = true;
        self.controller.borrow_mut().config.connect_on_click = self.input.connect_on_click;
        self
    }

    /// Configures canvas gestures. An explicitly chosen input preset or binding takes precedence
    /// for `connect_on_click`, regardless of builder order.
    #[must_use]
    pub fn with_interaction_config(self, mut config: InteractionConfig) -> Self {
        if self.has_custom_input_bindings {
            config.connect_on_click = self.input.connect_on_click;
        }
        self.controller.borrow_mut().config = config;
        self
    }

    /// Configures pan/zoom world bounds enforced on interactive pan, zoom, and camera centering.
    #[must_use]
    pub fn with_viewport_constraints(self, constraints: ViewportConstraints) -> Self {
        self.controller.borrow_mut().constraints = constraints;
        self
    }

    /// Configures grid snapping for interactive node drags and resizes.
    #[must_use]
    pub fn with_grid_snap(self, grid: Option<CanvasSize>) -> Self {
        self.controller.borrow_mut().config.grid_snap = grid;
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

    /// Resolves the live [`GraphTheme`] synchronously for sibling HUDs (`MiniMap`, `CanvasControls`).
    #[must_use]
    pub fn resolve_theme(&self, window: &Window, cx: &App) -> GraphTheme {
        self.theme_provider.resolve(window, cx)
    }

    /// Returns the measured canvas viewport size in logical pixels (`0x0` before Frame 1 prepaint).
    #[must_use]
    pub fn viewport_size(&self) -> ViewSize {
        self.geometry.viewport_size()
    }

    #[must_use]
    pub fn registry(&self) -> &NodeRegistry<S> {
        &self.registry
    }

    #[must_use]
    pub fn grid_snap(&self) -> Option<CanvasSize> {
        self.controller.borrow().config.grid_snap
    }

    pub fn set_grid_snap(&mut self, grid: Option<CanvasSize>, cx: &mut Context<Self>) {
        self.controller.borrow_mut().config.grid_snap = grid;
        cx.notify();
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
        let target = self.view.borrow().viewport.zoom * factor;
        self.zoom_to(target, cx);
    }

    /// Resets zoom to `1.0` while keeping the canvas viewport center pinned.
    pub fn reset_zoom(&mut self, cx: &mut Context<Self>) {
        self.zoom_to(1.0, cx);
    }

    fn zoom_to(&mut self, target_zoom: f32, cx: &mut Context<Self>) {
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
            .on_wheel_zoom(&mut view, center, target_zoom);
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

    /// Fits the viewport onto the specified `nodes` (optionally replacing selection with them).
    pub fn focus_nodes(&mut self, nodes: &[NodeId], select: bool, cx: &mut Context<Self>) -> bool {
        if nodes.is_empty() {
            return false;
        }
        let size = self.geometry.viewport_size();
        let padding = self.input.fit_view_padding_px;
        let (min_zoom, max_zoom) = {
            let c = self.controller.borrow();
            (c.config.min_zoom, c.config.max_zoom)
        };
        let src = self.source.read(cx);
        let policy = src.policy();
        let mut view = self.view.borrow_mut();
        if select {
            view.selection.clear();
            for &id in nodes {
                if src.node(id).is_some_and(|n| policy.node_selectable(&n)) {
                    view.selection.nodes.insert(id);
                    view.bring_to_front(id);
                }
            }
        }
        let fitted = if size.is_positive_finite() {
            view.fit_nodes(src, nodes, size, padding, min_zoom, max_zoom)
        } else {
            false
        };
        drop(view);
        if fitted || select {
            cx.notify();
        }
        fitted
    }

    /// Centers the viewport on a single `node` (raising zoom gently to at least `0.85` if zoomed
    /// far out) and optionally selects and raises it.
    pub fn focus_node(&mut self, node: NodeId, select: bool, cx: &mut Context<Self>) -> bool {
        let (center, min_zoom, max_zoom, constraints) = {
            let src = self.source.read(cx);
            let policy = src.policy();
            let mut view = self.view.borrow_mut();
            let Some(rect) = view.node_rect(src, node) else {
                return false;
            };
            let Some(center) = rect.center() else {
                return false;
            };
            if select && src.node(node).is_some_and(|n| policy.node_selectable(&n)) {
                view.selection
                    .select_node(node, jellyflow::SelectionMode::Replace);
                view.bring_to_front(node);
            }
            let ctrl = self.controller.borrow();
            (
                center,
                ctrl.config.min_zoom,
                ctrl.config.max_zoom,
                ctrl.constraints,
            )
        };
        let size = self.geometry.viewport_size();
        if size.is_positive_finite() {
            let mut view = self.view.borrow_mut();
            let zoom = view.viewport.zoom.max(0.85).clamp(min_zoom, max_zoom);
            if let Some(candidate) = ViewportTransform::new(
                CanvasPoint::new(
                    size.width * 0.5 / zoom - center.x,
                    size.height * 0.5 / zoom - center.y,
                ),
                zoom,
            ) && let Some(next) = constrain_viewport(candidate, constraints)
            {
                view.viewport = next;
            }
        }
        cx.notify();
        true
    }

    /// Resets a custom midpoint bend (`EdgeRoute::center = None`) on `edge_id` as one undo step.
    pub fn reset_edge_bend(&mut self, edge_id: EdgeId, cx: &mut Context<Self>) -> bool {
        let Some(route) = self.source.read(cx).edge(edge_id).map(|e| e.route) else {
            return false;
        };
        if route.center().is_none() {
            return false;
        }
        self.apply_changes(
            &[GraphChange::SetEdgeRoute {
                edge: edge_id,
                route: route.with_center(None),
            }],
            cx,
        );
        true
    }

    /// Copies the currently selected nodes (and internal edges) via `CanvasDataSource`.
    pub fn copy_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let nodes: Vec<NodeId> = self.view.borrow().selection.nodes.iter().copied().collect();
        if nodes.is_empty() {
            return false;
        }
        self.source.update(cx, |src, _| src.copy_selection(&nodes))
    }

    /// Pastes the clipboard subgraph and selects the newly inserted elements.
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
    // Internal helpers exposed to NodeContext, PortHandle, MiniMap & Scene
    // -----------------------------------------------------------------------

    pub(crate) fn geometry_bridge(&self) -> SceneGeometryBridge {
        self.geometry.clone()
    }

    pub(crate) fn shared_view(&self) -> Rc<RefCell<CanvasView>> {
        Rc::clone(&self.view)
    }

    pub(crate) fn shared_frame_scene(&self) -> Rc<RefCell<FrameSceneState>> {
        Rc::clone(&self.frame_scene)
    }

    pub(crate) fn active_node_size(&self, node: NodeId, cx: &App) -> Option<CanvasSize> {
        if let Some(preview) = self.controller.borrow().resizing_node()
            && preview.node == node
        {
            return Some(preview.size);
        }
        self.source.read(cx).node(node).and_then(|n| n.size)
    }

    pub fn port_visual_state(&self, port_id: PortId, cx: &App) -> PortVisualState {
        let src = self.source.read(cx);
        let connected = src.is_port_connected(port_id);
        let ctrl = self.controller.borrow();
        let hovered = ctrl.hovered_port() == Some(port_id);
        let candidate_valid = ctrl
            .connection_preview_target()
            .and_then(|(pid, valid)| (pid == port_id).then_some(valid));
        let compatible = if ctrl.is_connecting() {
            let policy = src.policy();
            let validator = |a: PortId, b: PortId| src.validate_custom_connection(a, b);
            ctrl.port_compatibility(src, port_id, &policy, Some(&validator))
        } else {
            None
        };
        PortVisualState {
            connected,
            hovered,
            candidate_valid,
            compatible,
        }
    }

    // -----------------------------------------------------------------------
    // Pointer, wheel, pinch & keyboard handlers
    // -----------------------------------------------------------------------

    fn capture_pointer(&self, button: MouseButton, window: &mut Window) -> bool {
        self.pointer_capture
            .is_some_and(|handle| window.capture_pointer(&handle, button).is_ok())
    }

    fn release_pointer(&self, window: &mut Window) {
        if let Some(handle) = &self.pointer_capture {
            let _ = window.release_pointer(handle);
        }
    }

    fn has_held_gesture(&self) -> bool {
        self.pending_right_click.is_some() || self.controller.borrow().is_pointer_captured()
    }

    fn cancel_if_capture_lost(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.has_held_gesture() && self.pointer_capture.is_none_or(|h| !h.is_captured(window)) {
            self.handle_pointer_cancel(window, cx);
        }
    }

    fn child_claimed_focus(&self, window: &Window) -> bool {
        window.default_prevented() || window.focus_claim_revision() != self.pre_bubble_focus_rev
    }

    fn prepare_pointer_down(
        &mut self,
        yield_to_child_focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.cancel_if_capture_lost(window, cx);
        if window.captured_pointer().is_some() {
            return false;
        }
        if yield_to_child_focus && self.child_claimed_focus(window) {
            window.prevent_default();
        } else {
            self.focus_handle.focus(window, cx);
        }
        true
    }

    fn emit_context_menu(&self, pos: ViewPoint, window: &mut Window, cx: &mut App) {
        let Some(cb) = self.on_context_menu.clone() else {
            return;
        };
        let (target, canvas_pos) = {
            let src = self.source.read(cx);
            let mut view = self.view.borrow_mut();
            let cfg = self.controller.borrow().config;
            // Match exact visual layer order:
            // Port -> Foreground node (z >= 0) -> Edge -> Backdrop node (z < 0) -> Background.
            let target = if let Some(pid) =
                view.pick_port(src, pos, cfg.connection_acquire_radius_px * 0.75, |_| true)
            {
                ContextMenuTarget::Port(pid)
            } else if let Some(nid) = view.pick_foreground_node(src, pos) {
                ContextMenuTarget::Node(nid)
            } else if let Some(eid) = view.pick_edge(src, pos, cfg.edge_pick_radius_px) {
                ContextMenuTarget::Edge(eid)
            } else if let Some(nid) = view.pick_backdrop_node(src, pos) {
                ContextMenuTarget::Node(nid)
            } else {
                ContextMenuTarget::Background
            };
            (target, pos.to_canvas_point(view.viewport))
        };
        if let Some(canvas_pos) = canvas_pos {
            let event = CanvasContextMenuEvent {
                target,
                canvas_pos,
                view_pos: pos,
            };
            // Defer outside `GraphCanvas`'s entity update lease so user callbacks can safely
            // read or mutate `GraphCanvas` without re-entrant borrow panics.
            window.defer(cx, move |window, cx| {
                cb(event, window, cx);
            });
        }
    }

    pub(crate) fn handle_pointer_leave(&mut self, cx: &mut Context<Self>) {
        let out = self.controller.borrow_mut().on_pointer_leave();
        if out.needs_redraw {
            cx.notify();
        }
    }

    pub(crate) fn handle_node_select_only(
        &mut self,
        node_id: NodeId,
        modifiers: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.prepare_pointer_down(true, window, cx) {
            return;
        }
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

    pub(crate) fn handle_node_drag_mouse_down(
        &mut self,
        node_id: NodeId,
        window_pos: Point<Pixels>,
        modifiers: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.prepare_pointer_down(false, window, cx) {
            return;
        }
        let pos = self.geometry.to_view_point(window_pos);
        let mode = self.input.selection_mode(modifiers, cx);

        let src = self.source.read(cx);
        let policy = src.policy();
        let carry_members = self.controller.borrow().config.group_carry_members && !modifiers.alt;
        let out = self
            .controller
            .borrow_mut()
            .on_node_pointer_down_with_carry(
                src,
                &mut self.view.borrow_mut(),
                node_id,
                pos,
                mode,
                &policy,
                carry_members,
            );
        self.finish_pointer_down(out, MouseButton::Left, window, cx);
    }

    pub(crate) fn handle_port_mouse_down(
        &mut self,
        port_id: PortId,
        window_pos: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.prepare_pointer_down(false, window, cx) {
            return;
        }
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
        self.finish_pointer_down(out, MouseButton::Left, window, cx);
    }

    pub(crate) fn handle_resize_handle_mouse_down(
        &mut self,
        node_id: NodeId,
        handle: ResizeHandle,
        window_pos: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.prepare_pointer_down(false, window, cx) {
            return;
        }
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
        self.finish_pointer_down(out, MouseButton::Left, window, cx);
    }

    pub(crate) fn handle_edge_reconnect_mouse_down(
        &mut self,
        edge_id: EdgeId,
        endpoint: EdgeEndpoint,
        window_pos: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.prepare_pointer_down(false, window, cx) {
            return;
        }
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
        self.finish_pointer_down(out, MouseButton::Left, window, cx);
    }

    pub(crate) fn handle_edge_bend_mouse_down(
        &mut self,
        edge_id: EdgeId,
        window_pos: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.prepare_pointer_down(false, window, cx) {
            return;
        }
        let pos = self.geometry.to_view_point(window_pos);
        let src = self.source.read(cx);
        let policy = src.policy();
        let out = self.controller.borrow_mut().on_edge_bend_pointer_down(
            src,
            &mut self.view.borrow_mut(),
            edge_id,
            pos,
            &policy,
        );
        self.finish_pointer_down(out, MouseButton::Left, window, cx);
    }

    pub(crate) fn handle_pointer_move(
        &mut self,
        window_pos: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cancel_if_capture_lost(window, cx);
        let pos = self.geometry.to_view_point(window_pos);
        if let Some(start_view) = self.pending_right_click {
            let threshold = self.controller.borrow().config.canvas_drag_threshold_px;
            if start_view.distance_to(pos) < threshold {
                return;
            }
            self.pending_right_click = None;
            let src = self.source.read(cx);
            let policy = src.policy();
            let _ = self.controller.borrow_mut().on_canvas_pointer_down(
                src,
                &mut self.view.borrow_mut(),
                start_view,
                CanvasPressAction::Pan,
                jellyflow::SelectionMode::Replace,
                &policy,
            );
        }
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

    pub(crate) fn handle_pointer_up(
        &mut self,
        window_pos: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.release_pointer(window);
        self.auto_pan_active = false;
        self.last_tick = None;

        if let Some(start_view) = self.pending_right_click.take() {
            self.emit_context_menu(start_view, window, cx);
            return;
        }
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

    pub(crate) fn handle_pointer_cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pending_right_click = None;
        self.space_held = false;
        let out = self.controller.borrow_mut().cancel();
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
        let is_plain_left =
            button == MouseButton::Left && !(self.space_held && self.input.space_left_pan);
        if is_plain_left && self.child_claimed_focus(window) {
            self.cancel_if_capture_lost(window, cx);
            window.prevent_default();
            return;
        }
        if !self.prepare_pointer_down(false, window, cx) {
            return;
        }
        let pos = self.geometry.to_view_point(window_pos);
        if button == MouseButton::Right && !self.controller.borrow().is_idle() {
            let out = self.controller.borrow_mut().cancel();
            self.finish_interaction_output(out, window, cx);
        }

        let action = match button {
            MouseButton::Middle if self.input.middle_button_pan => Some(CanvasPressAction::Pan),
            MouseButton::Right if self.input.right_button_pan => {
                if self.on_context_menu.is_some() {
                    // Blueprint-style right-button pan vs zero-drag right-click context menu:
                    // arm right-click and promote to Pan once cursor exceeds drag threshold.
                    if self.capture_pointer(MouseButton::Right, window) {
                        self.pending_right_click = Some(pos);
                    }
                    return;
                }
                Some(CanvasPressAction::Pan)
            }
            MouseButton::Right => {
                self.emit_context_menu(pos, window, cx);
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
        self.finish_pointer_down(out, button, window, cx);
    }

    fn handle_scroll(
        &mut self,
        delta: ScrollDelta,
        position: Point<Pixels>,
        modifiers: Modifiers,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> ScrollWheelIntent {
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
        if !self.focus_handle.is_focused(window) {
            return;
        }
        let key = event.keystroke.key.as_str();
        let mods = event.keystroke.modifiers;
        if key == "space" {
            if self.input.space_left_pan && !mods.modified() && !event.is_held {
                self.space_held = true;
            }
            return;
        }
        if key == "escape" && self.has_held_gesture() {
            self.handle_pointer_cancel(window, cx);
            cx.stop_propagation();
            return;
        }
        if mods.secondary(cx) {
            match key {
                "z" => {
                    if mods.shift {
                        self.redo(cx);
                    } else {
                        self.undo(cx);
                    }
                    cx.stop_propagation();
                    return;
                }
                "y" => {
                    self.redo(cx);
                    cx.stop_propagation();
                    return;
                }
                "c" => {
                    if self.copy_selection(cx) {
                        cx.stop_propagation();
                    }
                    return;
                }
                "v" => {
                    if self.paste(cx) {
                        cx.stop_propagation();
                    }
                    return;
                }
                "d" => {
                    if self.duplicate_selection(cx) {
                        cx.stop_propagation();
                    }
                    return;
                }
                "0" => {
                    self.reset_zoom(cx);
                    cx.stop_propagation();
                    return;
                }
                "=" | "+" => {
                    self.zoom_by(1.2, cx);
                    cx.stop_propagation();
                    return;
                }
                "-" => {
                    self.zoom_by(1.0 / 1.2, cx);
                    cx.stop_propagation();
                    return;
                }
                _ => {}
            }
        }
        let no_cmd_mods = !mods.secondary(cx) && !mods.control && !mods.alt;
        let action = match key {
            "escape" => Some(CanvasKeyAction::Escape),
            "backspace" | "delete" if no_cmd_mods => Some(CanvasKeyAction::DeleteSelection),
            "a" if mods.secondary(cx) => Some(CanvasKeyAction::SelectAll),
            "left" if no_cmd_mods => Some(CanvasKeyAction::Nudge {
                dx: -1,
                dy: 0,
                fast: mods.shift,
            }),
            "right" if no_cmd_mods => Some(CanvasKeyAction::Nudge {
                dx: 1,
                dy: 0,
                fast: mods.shift,
            }),
            "up" if no_cmd_mods => Some(CanvasKeyAction::Nudge {
                dx: 0,
                dy: -1,
                fast: mods.shift,
            }),
            "down" if no_cmd_mods => Some(CanvasKeyAction::Nudge {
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
        if out.needs_redraw || !out.changes.is_empty() {
            cx.stop_propagation();
        }
        self.finish_interaction_output(out, window, cx);
    }

    fn handle_key_up(&mut self, event: &KeyUpEvent) {
        if event.keystroke.key == "space" {
            self.space_held = false;
        }
    }

    fn finish_pointer_down(
        &mut self,
        mut out: jellyflow::InteractionOutput,
        button: MouseButton,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let wants_capture = self.controller.borrow().is_pointer_captured();
        if wants_capture && !self.capture_pointer(button, window) {
            out.needs_redraw |= self.controller.borrow_mut().cancel().needs_redraw;
        }
        self.finish_interaction_output(out, window, cx);
    }

    fn finish_interaction_output(
        &mut self,
        out: jellyflow::InteractionOutput,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.controller.borrow().is_pointer_captured() && self.pending_right_click.is_none() {
            self.release_pointer(window);
        }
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
            // Defer outside `GraphCanvas`'s entity update lease so user callbacks can safely
            // read or mutate `GraphCanvas` without re-entrant borrow panics.
            window.defer(cx, move |window, cx| {
                cb(drop, window, cx);
            });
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
        self.cancel_if_capture_lost(window, cx);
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

        self.mounted_nodes.retain(|&id, (kind, _)| {
            src.node(id)
                .is_some_and(|n| n.kind.as_ref() == kind.as_str())
        });
        self.edge_cache
            .borrow_mut()
            .retain_edges(|id| src.edge(*id).is_some());
    }

    fn node_view(
        &mut self,
        node_id: NodeId,
        kind: &str,
        retain: bool,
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
        if retain {
            self.mounted_nodes
                .insert(node_id, (kind.to_owned(), view.clone()));
        }
        Some(view)
    }
}

impl<S: CanvasDataSource + 'static> Render for GraphCanvas<S> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pointer_capture = *self
            .pointer_capture
            .get_or_insert_with(|| window.new_pointer_capture_handle());
        if self.minimap.is_some() && self.minimap_capture.is_none() {
            self.minimap_capture = Some(window.new_pointer_capture_handle());
        }
        if self.blur_subscription.is_none() {
            let focus = self.focus_handle.clone();
            self.blur_subscription = Some(cx.on_blur(&focus, window, Self::handle_pointer_cancel));
        }
        if self.activation_subscription.is_none() {
            self.activation_subscription =
                Some(cx.observe_window_activation(window, |this, window, cx| {
                    if !window.is_window_active() {
                        this.handle_pointer_cancel(window, cx);
                    }
                }));
        }
        if self.appearance_subscription.is_none() {
            self.appearance_subscription =
                Some(cx.observe_window_appearance(window, |_, _, cx| cx.notify()));
        }

        let theme = self.theme_provider.resolve_in_render(window, cx);
        self.resolved_theme = theme;

        self.sync_from_source(cx);

        let viewport = {
            let mut view = self.view.borrow_mut();
            let viewport = view.viewport;
            view.set_min_measured_port_hit_size(Some(port_hit_layout_size(
                theme.port_hit_diameter,
                viewport.zoom,
            )));
            viewport
        };
        let measured_vp_size = self.geometry.begin_frame(viewport);
        let cull_vp_size = if measured_vp_size.is_positive_finite() {
            measured_vp_size
        } else {
            let win_sz = window.viewport_size();
            ViewSize::new(win_sz.width.as_f32(), win_sz.height.as_f32())
        };
        let can_cull = cull_vp_size.is_positive_finite();
        // The startup fit needs real auto-sized bounds, including for initially offscreen nodes.
        let measuring_for_fit = self.fit_on_first_frame.get();

        let mut visible_node_specs = Vec::new();
        let mut edge_labels: Vec<(String, ViewPoint, bool, bool)> = Vec::new();
        let mut reconnect_knobs: Vec<(EdgeId, EdgeEndpoint, ViewPoint)> = Vec::new();
        let mut bend_handles: Vec<(EdgeId, ViewPoint, bool)> = Vec::new();
        let drag_presentation = {
            let src = self.source.read(cx);
            let policy = src.policy();
            let mut view = self.view.borrow_mut();
            let pres = self.controller.borrow().presentation(src, &view);
            let mut node_ids = if can_cull {
                view.visible_nodes(
                    src,
                    ViewRect::new(ViewPoint::default(), cull_vp_size),
                    128.0,
                )
            } else {
                view.draw_order.clone()
            };
            let visible_count = node_ids.len();
            if measuring_for_fit && can_cull {
                let visible: HashSet<_> = node_ids.iter().copied().collect();
                node_ids.extend(
                    view.draw_order
                        .iter()
                        .copied()
                        .filter(|id| !visible.contains(id) && view.node_size(*id).is_none()),
                );
            }
            for (index, id) in node_ids.into_iter().enumerate() {
                let measure_only = index >= visible_count;
                if let Some(node) = src.node(id)
                    && !node.hidden
                    && (!measure_only || node.size.is_none())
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
                        node.z_index,
                        measure_only,
                    ));
                }
            }

            let hidden_reconnecting = pres
                .connection_preview
                .as_ref()
                .and_then(|p| p.reconnecting_edge);

            if can_cull {
                let dragging_opt =
                    (!pres.dragging_nodes.is_empty()).then_some(&pres.dragging_nodes);
                let edge_ids = view.visible_edge_ids(
                    src,
                    ViewRect::new(ViewPoint::default(), cull_vp_size),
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
                    let active_bend = pres.bending_edge.filter(|b| b.edge == eid);
                    let dynamic_route = if let Some(bend) = active_bend {
                        view.resolve_edge_with_route(src, &facts, bend.route)
                    } else {
                        view.resolve_edge_if_moved(
                            src,
                            &facts,
                            &pres.dragging_nodes,
                            pres.drag_delta,
                        )
                    };
                    let Some(route) = dynamic_route.as_ref().or_else(|| view.edge_route(eid))
                    else {
                        continue;
                    };
                    let effective_route = active_bend.map_or(facts.route, |b| b.route);
                    let has_bend_handle = selected && effective_route.supports_bend_handle();

                    if let Some(label) = facts.label.as_deref().filter(|s| !s.is_empty())
                        && let Some(screen) =
                            viewport.screen_point_for_canvas(route.path.label.point)
                    {
                        edge_labels.push((label.to_owned(), screen, selected, has_bend_handle));
                    }

                    if has_bend_handle
                        && let Some(screen) =
                            viewport.screen_point_for_canvas(route.path.label.point)
                    {
                        bend_handles.push((eid, screen, effective_route.center().is_some()));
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

        let overview_mode = !measuring_for_fit
            && self
                .overview_zoom_threshold
                .is_some_and(|threshold| viewport.zoom < threshold);

        let select_weak = cx.weak_entity();
        let on_node_select: NodeSelectHandler = Rc::new(move |node_id, _pos, mods, window, cx| {
            if let Some(canvas) = select_weak.upgrade() {
                canvas.update(cx, |this, cx| {
                    this.handle_node_select_only(node_id, mods, window, cx);
                });
            }
        });

        let mut backdrop_node_elements: Vec<AnyElement> = Vec::new();
        let mut foreground_node_elements: Vec<AnyElement> =
            Vec::with_capacity(visible_node_specs.len());
        let mut resize_handle_specs: Vec<(NodeId, ResizeHandle, ViewPoint)> = Vec::new();
        for (
            node_id,
            kind,
            pos,
            origin,
            explicit_size,
            known_size,
            resizable,
            z_index,
            measure_only,
        ) in visible_node_specs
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
                let on_drag = cx.listener(
                    move |this, ev: &TargetedEvent<MouseDownEvent>, window, cx| {
                        let ev = ev.window_event();
                        cx.stop_propagation();
                        this.handle_node_drag_mouse_down(
                            node_id,
                            ev.position,
                            ev.modifiers,
                            window,
                            cx,
                        );
                    },
                );
                let card = div()
                    .w(px(effective_known_size.width))
                    .h(px(effective_known_size.height))
                    .rounded(px(theme.node_radius))
                    .border_2()
                    .border_color(if selected {
                        theme.node_selected_border
                    } else {
                        theme.node_border
                    })
                    .flex()
                    .text_sm()
                    .text_color(theme.node_title);
                if z_index < 0 {
                    card.flex_col()
                        .bg(theme.node_header_bg.opacity(0.35))
                        .child(
                            div()
                                .px(px(10.0))
                                .py(px(6.0))
                                .cursor_grab()
                                .on_mouse_down(MouseButton::Left, on_drag)
                                .child(title.to_owned()),
                        )
                } else {
                    card.bg(theme.node_header_bg)
                        .items_center()
                        .justify_center()
                        .cursor_grab()
                        .on_mouse_down(MouseButton::Left, on_drag)
                        .child(title.to_owned())
                }
                .into_any_element()
            } else if let Some(view) = self.node_view(node_id, &kind, !measure_only, window, cx) {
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

            let inner = if measure_only {
                inner
                    .with_subtree_presentation(SubtreePresentation::Hidden)
                    .into_any_element()
            } else {
                inner
            };
            let mut framed = div().relative().child(NodeFrameElement::new(
                node_id,
                canonical_frame_pos,
                origin,
                overview_mode || measure_only,
                z_index < 0 || measure_only,
                self.geometry.clone(),
                Rc::clone(&on_node_select),
                inner,
            ));
            if let Some(sz) = effective_explicit_size {
                framed = framed.w(px(sz.width)).h(px(sz.height));
            }
            if measure_only {
                foreground_node_elements.push(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .child(framed)
                        .into_any_element(),
                );
                continue;
            }

            // Collect zoom-invariant screen-space corner handles for selected resizable nodes
            // when the projected card is large enough that handles don't collide over the node.
            if selected && resizable && !overview_mode {
                let sw = effective_known_size.width * viewport.zoom;
                let sh = effective_known_size.height * viewport.zoom;
                if sw >= 28.0 && sh >= 28.0 {
                    resize_handle_specs.push((node_id, ResizeHandle::TopLeft, screen));
                    resize_handle_specs.push((
                        node_id,
                        ResizeHandle::TopRight,
                        ViewPoint::new(screen.x + sw, screen.y),
                    ));
                    resize_handle_specs.push((
                        node_id,
                        ResizeHandle::BottomLeft,
                        ViewPoint::new(screen.x, screen.y + sh),
                    ));
                    resize_handle_specs.push((
                        node_id,
                        ResizeHandle::BottomRight,
                        ViewPoint::new(screen.x + sw, screen.y + sh),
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
            if z_index < 0 {
                backdrop_node_elements.push(positioned);
            } else {
                foreground_node_elements.push(positioned);
            }
        }

        let grid_layer = render_grid_layer(
            Rc::clone(&self.view),
            self.geometry.clone(),
            Rc::clone(&self.grid_cache),
            theme,
        );
        let edge_layer = render_edge_layer(
            self.source.clone(),
            Rc::clone(&self.view),
            Rc::clone(&self.frame_scene),
            Rc::clone(&self.edge_cache),
            self.edge_style.clone(),
            theme,
        );
        let has_edge_chrome =
            !edge_labels.is_empty() || !reconnect_knobs.is_empty() || !bend_handles.is_empty();
        let flush_barrier = GeometryFlushElement {
            source: self.source.clone(),
            view: Rc::clone(&self.view),
            controller: Rc::clone(&self.controller),
            bridge: self.geometry.clone(),
            frame_scene: Rc::clone(&self.frame_scene),
            fit_on_first_frame: Rc::clone(&self.fit_on_first_frame),
            has_edge_chrome,
            canvas_weak: cx.weak_entity(),
        };
        let overlay = render_overlay(
            cx.weak_entity(),
            Rc::clone(&self.controller),
            pointer_capture,
            Rc::clone(&self.frame_scene),
            Rc::clone(&self.view),
            theme,
        );
        let label_elements = render_edge_labels(edge_labels, theme);
        let resize_handle_elements =
            render_resize_handles(resize_handle_specs, theme, cx.weak_entity());
        let reconnect_knob_elements =
            render_reconnect_knobs(reconnect_knobs, theme, cx.weak_entity());
        let bend_handle_elements = render_edge_bend_handles(bend_handles, theme, cx.weak_entity());
        let rejection_badge = render_rejection_badge(&drag_presentation, viewport, theme);

        let scroll_weak = cx.weak_entity();
        let mut root = div()
            .id("jellyflow-canvas")
            .relative()
            .size_full()
            .bg(theme.background)
            .track_focus(&self.focus_handle)
            .track_pointer_capture(&pointer_capture)
            .capture_any_mouse_down(cx.listener(
                |this, ev: &TargetedEvent<MouseDownEvent>, window, cx| {
                    let win_ev = ev.window_event();
                    this.pre_bubble_focus_rev = window.focus_claim_revision();
                    this.cancel_if_capture_lost(window, cx);
                    if window.captured_pointer().is_some() {
                        cx.stop_propagation();
                    } else if win_ev.button == MouseButton::Left
                        && this.space_held
                        && this.input.space_left_pan
                    {
                        cx.stop_propagation();
                        this.handle_canvas_mouse_down(
                            win_ev.button,
                            win_ev.position,
                            win_ev.modifiers,
                            window,
                            cx,
                        );
                    }
                },
            ))
            .on_any_mouse_down(cx.listener(
                |this, ev: &TargetedEvent<MouseDownEvent>, window, cx| {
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
            .child(grid_layer)
            .children(backdrop_node_elements)
            .child(edge_layer)
            .children(foreground_node_elements)
            .children(label_elements)
            .child(flush_barrier)
            .child(overlay)
            .children(resize_handle_elements)
            .children(reconnect_knob_elements)
            .children(bend_handle_elements);

        if let Some(badge) = rejection_badge {
            root = root.child(badge);
        }

        if let Some(minimap_cfg) = self.minimap {
            root = root.child(render_minimap_overlay(
                self.source.clone(),
                Rc::clone(&self.view),
                Rc::clone(&self.frame_scene),
                self.geometry.clone(),
                cx.weak_entity(),
                theme,
                minimap_cfg,
                Rc::clone(&self.minimap_drag),
                self.minimap_capture,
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

        root.clip_to_border_box()
    }
}
