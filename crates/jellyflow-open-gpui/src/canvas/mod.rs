mod camera;
pub(crate) mod chrome;
mod commands;
mod data;
mod focus;
mod input;
mod keyboard;
mod render;
mod slots;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::time::Instant;

use jellyflow::{
    CanvasInputSession, CanvasPoint, CanvasSize, CanvasView, EdgeId, GraphStore, InputBindings,
    InputPreset, InteractionConfig, NodeId, PortId, Selection, ViewPoint, ViewSize,
    ViewportConstraints, ViewportTransform, ViewportTransition, WireDrop,
};
use open_gpui::{
    AnyView, App, Context, Entity, FocusHandle, Focusable, PointerCaptureHandle, Subscription,
    Window,
};

use crate::controls::CanvasControlsConfig;
use crate::edge::{EdgePathCache, EdgeVisualStyle, GridPathCache};
use crate::layout_cache::SceneGeometryBridge;
use crate::minimap::{MiniMapConfig, MiniMapDragState};
use crate::node::NodeRegistry;
use crate::port::PortVisualState;
use crate::scene::FrameSceneState;
use crate::theme::{GraphTheme, ThemeProvider};

pub use data::CanvasDataSource;
use focus::FocusArbiter;
pub use slots::{
    CanvasOverlayContext, CanvasOverlayRenderer, ConnectionStyleResolver, EdgeLabelContext,
    EdgeLabelRenderer, NodeToolbarContext, NodeToolbarRenderer, ToolbarPlacement,
};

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
    session: Rc<RefCell<CanvasInputSession>>,
    registry: Rc<NodeRegistry<S>>,
    theme_provider: ThemeProvider,
    resolved_theme: GraphTheme,
    mounted_nodes: HashMap<NodeId, (String, AnyView)>,
    last_synced_revision: Option<u64>,
    geometry: SceneGeometryBridge,
    frame_scene: Rc<RefCell<FrameSceneState>>,
    focus: FocusArbiter,
    blur_subscription: Option<Subscription>,
    activation_subscription: Option<Subscription>,
    appearance_subscription: Option<Subscription>,
    pointer_capture: Option<PointerCaptureHandle>,
    scheduled_tick: Option<Instant>,
    default_transition: Option<ViewportTransition>,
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
    slots: slots::CanvasSlots<S>,
}

impl<S: CanvasDataSource + 'static> Focusable for GraphCanvas<S> {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.handle().clone()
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

        Self {
            source,
            view: Rc::new(RefCell::new(view)),
            session: Rc::new(RefCell::new(CanvasInputSession::default())),
            registry: Rc::new(registry),
            theme_provider: ThemeProvider::default(),
            resolved_theme: GraphTheme::default(),
            mounted_nodes: HashMap::new(),
            last_synced_revision: initial_rev,
            geometry: SceneGeometryBridge::default(),
            frame_scene: Rc::new(RefCell::new(FrameSceneState::default())),
            focus: FocusArbiter::new(cx.focus_handle()),
            blur_subscription: None,
            activation_subscription: None,
            appearance_subscription: None,
            pointer_capture: None,
            scheduled_tick: None,
            default_transition: None,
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
            slots: slots::CanvasSlots::default(),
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

    /// Configures custom native input bindings and synchronizes click-to-connect behavior.
    #[must_use]
    pub fn with_input_bindings(self, bindings: InputBindings) -> Self {
        self.session.borrow_mut().set_bindings(bindings);
        self
    }

    /// Configures gestures. An explicit preset or binding takes precedence for click-to-connect.
    #[must_use]
    pub fn with_interaction_config(self, config: InteractionConfig) -> Self {
        self.session.borrow_mut().set_interaction_config(config);
        self
    }

    /// Applies a transition to fit, focus, and zoom commands by default.
    #[must_use]
    pub fn with_default_transition(mut self, transition: Option<ViewportTransition>) -> Self {
        self.default_transition = transition;
        self
    }

    /// Configures pan/zoom world bounds enforced on interactive pan, zoom, and camera centering.
    #[must_use]
    pub fn with_viewport_constraints(self, constraints: ViewportConstraints) -> Self {
        self.session.borrow_mut().controller_mut().constraints = constraints;
        self
    }

    /// Configures grid snapping for interactive node drags and resizes.
    #[must_use]
    pub fn with_grid_snap(self, grid: Option<CanvasSize>) -> Self {
        self.session.borrow_mut().controller_mut().config.grid_snap = grid;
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
        self.session.borrow_mut().set_context_menu_enabled(true);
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
        self.apply_background_variant(self.theme_provider.resolve(window, cx))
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
        self.session.borrow().controller().config.grid_snap
    }

    pub fn set_grid_snap(&mut self, grid: Option<CanvasSize>, cx: &mut Context<Self>) {
        self.session.borrow_mut().controller_mut().config.grid_snap = grid;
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
        if let Some(preview) = self.session.borrow().controller().resizing_node()
            && preview.node == node
        {
            return Some(preview.size);
        }
        self.source.read(cx).node(node).and_then(|n| n.size)
    }

    pub fn port_visual_state(&self, port_id: PortId, cx: &App) -> PortVisualState {
        let src = self.source.read(cx);
        let connected = src.is_port_connected(port_id);
        let session = self.session.borrow();
        let ctrl = session.controller();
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
}
