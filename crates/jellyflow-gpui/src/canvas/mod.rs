//! Retained GPUI canvas view (`FlowCanvas<S>`) implementing Jellyflow's same-frame two-phase
//! rendering pipeline, custom virtualized viewport `Element`, native pointer capture, port
//! measurement flush, edge label rendering, and zero-idle animation pump.

mod actions;
mod element;
mod input;
mod viewport;

use std::cell::{Cell, Ref, RefCell, RefMut};
use std::rc::Rc;
use std::time::Instant;

use gpui_kit::{
    App, Bounds, Context, ElementId, Entity, EventEmitter, FocusHandle, Focusable, Pixels,
    Subscription,
};
use jellyflow::{
    CanvasEngine, CanvasEvent, CanvasPoint, CanvasSize, ChangeApplyReport, ChangeOrigin,
    ContextMenuRequest, CursorHint, DropIntent, EdgeId, EmphasisMode, GraphPolicy, InputBindings,
    InputPreset, InteractionConfig, InteractionPresentation, MiniMapProjection, NodeId,
    PointerButton, RenderLayoutOptions, RenderLayoutPlan, ToolMode, ViewPoint, ViewSize, WireDrop,
};

use crate::node::{
    EdgeHoverActionRenderer, EdgeLabelRenderer, EdgeSpliceResolver, EdgeStyleResolver,
    ExternalDragPayload, MiniMapStyleResolver, NodeHoverChromeRenderer, NodeRenderer,
    SelectionOverlayRenderer,
};
use crate::source::{CanvasAppearance, CanvasDataSource, CanvasTheme, GridStyle, MiniMapPlacement};

use self::input::resolve_cursor;

/// Semantic events emitted by [`FlowCanvas`] to its host GPUI application.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum FlowCanvasEvent {
    /// Forwarded headless [`jellyflow::CanvasEvent`] (selection, viewport, double-click, drop,
    /// merge, focus root, collapse, knife cut).
    Engine(CanvasEvent),
    /// An [`ExternalDragPayload`] dragged from a sibling GPUI pane was dropped onto the canvas.
    ExternalDrop {
        payload: ExternalDragPayload,
        intent: DropIntent,
        canvas_pos: CanvasPoint,
    },
    /// A connection wire was released over empty canvas space.
    WireDropped(WireDrop),
    /// Secondary-click context menu requested by the input session.
    ContextMenu(ContextMenuRequest),
    /// One or more cards reported updated post-layout measurements during `prepaint`.
    GeometryMeasured,
    /// A non-empty `ChangeBatch` or undo/redo/clipboard mutation was applied to `CanvasDataSource`.
    GraphMutated,
    /// A non-empty `ChangeBatch` was rejected by the controlled `CanvasDataSource`.
    MutationRejected(ChangeApplyReport),
    /// Selected nodes were copied to the underlying store's clipboard (`Cmd/Ctrl+C`).
    ClipboardCopied,
    /// Nodes and internal edges were pasted (`Cmd/Ctrl+V`) or duplicated (`Cmd/Ctrl+D`).
    ClipboardPasted {
        nodes: Vec<NodeId>,
        edges: Vec<EdgeId>,
    },
}

/// Unstyled, retained GPUI spatial-canvas and mindmap view wrapping [`jellyflow::CanvasEngine`].
pub struct FlowCanvas<S: CanvasDataSource> {
    id: ElementId,
    source: Entity<S>,
    engine: Rc<RefCell<CanvasEngine>>,
    policy_override: Option<GraphPolicy>,
    appearance: CanvasAppearance,
    render_options: RenderLayoutOptions,
    renderer: NodeRenderer<S>,
    edge_label_renderer: Option<EdgeLabelRenderer<S>>,
    selection_overlay_renderer: Option<SelectionOverlayRenderer<S>>,
    node_hover_chrome_renderer: Option<NodeHoverChromeRenderer<S>>,
    edge_hover_action_renderer: Option<EdgeHoverActionRenderer<S>>,
    editing_node: Option<NodeId>,
    edge_style_resolver: Option<EdgeStyleResolver<S>>,
    edge_splice_resolver: Option<EdgeSpliceResolver<S>>,
    minimap_style_resolver: Option<MiniMapStyleResolver<S>>,
    focus_handle: FocusHandle,
    focus_before_press: Rc<RefCell<Option<FocusHandle>>>,
    viewport_bounds: Rc<Cell<Bounds<Pixels>>>,
    last_layout_plan: Rc<RefCell<RenderLayoutPlan>>,
    last_presentation: Rc<RefCell<InteractionPresentation>>,
    tick_scheduled: Rc<Cell<bool>>,
    edge_anim_scheduled: Rc<Cell<bool>>,
    edge_anim_phase: Rc<Cell<f32>>,
    last_edge_anim_at: Rc<Cell<Option<Instant>>>,
    last_tick_at: Option<Instant>,
    captured_button: Option<PointerButton>,
    pending_double_click: Option<ViewPoint>,
    minimap_drag: Option<MiniMapProjection>,
    active_external_drag: Option<ExternalDragPayload>,
    cursor: CursorHint,
    _source_subscription: Subscription,
    window_subscriptions: Vec<Subscription>,
}

impl<S: CanvasDataSource> EventEmitter<FlowCanvasEvent> for FlowCanvas<S> {}

impl<S: CanvasDataSource> Focusable for FlowCanvas<S> {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl<S: CanvasDataSource> FlowCanvas<S> {
    /// Creates a new GPUI canvas bound to `source` and rendered with `renderer`.
    #[must_use]
    pub fn new(
        id: impl Into<ElementId>,
        source: Entity<S>,
        renderer: NodeRenderer<S>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut engine = CanvasEngine::new(InteractionConfig::default());
        engine.session.set_preset(InputPreset::Dify);
        {
            let src = source.read(cx);
            engine.sync(src);
        }
        let source_subscription = cx.observe(&source, |this, _, cx| {
            this.sync_now(cx);
        });
        Self {
            id: id.into(),
            source,
            engine: Rc::new(RefCell::new(engine)),
            policy_override: None,
            appearance: CanvasAppearance::default(),
            render_options: RenderLayoutOptions::default(),
            renderer,
            edge_label_renderer: None,
            selection_overlay_renderer: None,
            node_hover_chrome_renderer: None,
            edge_hover_action_renderer: None,
            editing_node: None,
            edge_style_resolver: None,
            edge_splice_resolver: None,
            minimap_style_resolver: None,
            focus_handle: cx.focus_handle(),
            focus_before_press: Rc::new(RefCell::new(None)),
            viewport_bounds: Rc::new(Cell::new(Bounds::default())),
            last_layout_plan: Rc::new(RefCell::new(RenderLayoutPlan::default())),
            last_presentation: Rc::new(RefCell::new(InteractionPresentation::default())),
            tick_scheduled: Rc::new(Cell::new(false)),
            edge_anim_scheduled: Rc::new(Cell::new(false)),
            edge_anim_phase: Rc::new(Cell::new(0.0)),
            last_edge_anim_at: Rc::new(Cell::new(None)),
            last_tick_at: None,
            captured_button: None,
            pending_double_click: None,
            minimap_drag: None,
            active_external_drag: None,
            cursor: CursorHint::Default,
            _source_subscription: source_subscription,
            window_subscriptions: Vec::new(),
        }
    }

    /// Overrides the policy reported by `GraphCommandTarget::policy()`.
    #[must_use]
    pub fn with_policy(mut self, policy: GraphPolicy) -> Self {
        self.policy_override = Some(policy);
        self
    }

    /// Clears any explicit policy override so `GraphCommandTarget::policy()` is used dynamically.
    pub fn clear_policy_override(&mut self, cx: &mut Context<Self>) {
        self.policy_override = None;
        cx.notify();
    }

    #[must_use]
    pub fn with_appearance(mut self, appearance: CanvasAppearance) -> Self {
        self.appearance = appearance;
        self
    }

    #[must_use]
    pub fn with_render_options(mut self, options: RenderLayoutOptions) -> Self {
        self.render_options = options;
        self
    }

    #[must_use]
    pub fn with_input_preset(self, preset: InputPreset) -> Self {
        self.engine.borrow_mut().session.set_preset(preset);
        self
    }

    /// Supplies a custom renderer for visible [`jellyflow::EdgeLabelItem`] anchors.
    #[must_use]
    pub fn with_edge_label_renderer(mut self, renderer: EdgeLabelRenderer<S>) -> Self {
        self.edge_label_renderer = Some(renderer);
        self
    }

    /// Supplies a screen-space renderer for a floating selection toolbar.
    #[must_use]
    pub fn with_selection_overlay_renderer(
        mut self,
        renderer: SelectionOverlayRenderer<S>,
    ) -> Self {
        self.selection_overlay_renderer = Some(renderer);
        self
    }

    /// Supplies a screen-space renderer for chrome at the hovered card's top-right corner.
    #[must_use]
    pub fn with_node_hover_chrome_renderer(mut self, renderer: NodeHoverChromeRenderer<S>) -> Self {
        self.node_hover_chrome_renderer = Some(renderer);
        self
    }

    /// Supplies a screen-space renderer for an action at the hovered edge's midpoint.
    #[must_use]
    pub fn with_edge_hover_action_renderer(mut self, renderer: EdgeHoverActionRenderer<S>) -> Self {
        self.edge_hover_action_renderer = Some(renderer);
        self
    }

    /// Supplies a borrow-safe per-node style resolver for the interactive minimap (e.g., color
    /// coding mindmap branches or Shader Graph node categories).
    #[must_use]
    pub fn with_minimap_style_resolver(mut self, resolver: MiniMapStyleResolver<S>) -> Self {
        self.minimap_style_resolver = Some(resolver);
        self
    }

    /// Configures view-scoped [`EmphasisMode`] (neighborhood focus, upstream/downstream lineage,
    /// search hits, or tag filter) without mutating document Undo history.
    #[must_use]
    pub fn with_emphasis_mode(self, mode: EmphasisMode) -> Self {
        self.engine.borrow_mut().view.set_emphasis_mode(mode);
        self
    }

    /// Updates view-scoped [`EmphasisMode`] at runtime and schedules a repaint if changed.
    pub fn set_emphasis_mode(&mut self, mode: EmphasisMode, cx: &mut Context<Self>) {
        if self.engine.borrow_mut().view.set_emphasis_mode(mode) {
            cx.notify();
        }
    }

    /// Returns the active view-scoped [`EmphasisMode`].
    #[must_use]
    pub fn emphasis_mode(&self) -> EmphasisMode {
        self.engine.borrow().view.emphasis_mode.clone()
    }

    /// Applies a headless [`InteractionConfig`] (such as [`InteractionConfig::mindmap`],
    /// [`InteractionConfig::shader_graph`], or [`InteractionConfig::workflow`]) while keeping the
    /// active [`InputBindings`] synchronized (such as `connect_on_click` on Blueprint).
    #[must_use]
    pub fn with_interaction_config(self, config: InteractionConfig) -> Self {
        self.engine
            .borrow_mut()
            .session
            .set_interaction_config(config);
        self
    }

    /// Replaces the active [`InteractionConfig`] at runtime while keeping input bindings synced.
    pub fn set_interaction_config(&mut self, config: InteractionConfig, cx: &mut Context<Self>) {
        self.engine
            .borrow_mut()
            .session
            .set_interaction_config(config);
        cx.notify();
    }

    /// Enables or disables right-click [`FlowCanvasEvent::ContextMenu`] emission.
    #[must_use]
    pub fn with_context_menu(self, enabled: bool) -> Self {
        self.engine
            .borrow_mut()
            .session
            .set_context_menu_enabled(enabled);
        self
    }

    /// Toggles right-click [`FlowCanvasEvent::ContextMenu`] emission at runtime.
    pub fn set_context_menu_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.engine
            .borrow_mut()
            .session
            .set_context_menu_enabled(enabled);
        cx.notify();
    }

    /// Configures optional drag grid snapping in canvas units at runtime.
    pub fn set_grid_snap(&mut self, snap: Option<CanvasSize>, cx: &mut Context<Self>) {
        self.engine
            .borrow_mut()
            .session
            .controller_mut()
            .config
            .grid_snap = snap;
        cx.notify();
    }

    /// Configures optional magnetic alignment snapping tolerance (in screen pixels) at runtime.
    pub fn set_alignment_snap(&mut self, tolerance_px: Option<f32>, cx: &mut Context<Self>) {
        self.engine
            .borrow_mut()
            .session
            .controller_mut()
            .config
            .alignment_snap_px = tolerance_px;
        cx.notify();
    }

    /// Mutates [`CanvasAppearance`] in place and triggers a repaint.
    pub fn update_appearance(
        &mut self,
        f: impl FnOnce(&mut CanvasAppearance),
        cx: &mut Context<Self>,
    ) {
        f(&mut self.appearance);
        cx.notify();
    }

    /// Returns the IDs of all nodes mounted on the most recent frame (useful for protecting
    /// visible nodes when calling [`crate::NodeViewCache::evict_unprotected`]).
    #[must_use]
    pub fn visible_node_ids(&self) -> Vec<NodeId> {
        let plan = self.last_layout_plan.borrow();
        plan.backdrop_nodes
            .iter()
            .chain(plan.foreground_nodes.iter())
            .map(|item| item.id)
            .collect()
    }

    /// Clamps a floating overlay's top-left viewport coordinates (`view_pos`) inside the current
    /// canvas viewport bounds with `margin_px` breathing room.
    #[must_use]
    pub fn clamp_overlay_pos(
        &self,
        view_pos: ViewPoint,
        overlay_size: ViewSize,
        margin_px: f32,
    ) -> ViewPoint {
        let vp = self.viewport_size();
        let max_x = (vp.width - overlay_size.width - margin_px).max(margin_px);
        let max_y = (vp.height - overlay_size.height - margin_px).max(margin_px);
        ViewPoint::new(
            view_pos.x.clamp(margin_px, max_x),
            view_pos.y.clamp(margin_px, max_y),
        )
    }

    /// Ergonomic 1-line preset for mindmap & spatial study canvases (`InputPreset::Dify`,
    /// `InteractionConfig::mindmap()`, semantic LOD `(0.50, 0.28)`).
    #[must_use]
    pub fn with_mindmap_preset(self) -> Self {
        self.with_input_preset(InputPreset::Dify)
            .with_interaction_config(InteractionConfig::mindmap())
            .with_render_options(
                RenderLayoutOptions::default().with_lod_thresholds(Some(0.50), Some(0.28)),
            )
    }

    /// Ergonomic 1-line preset for Shader Graph / Blueprint canvases (`InputPreset::Blueprint`,
    /// `InteractionConfig::shader_graph()`, dark studio theme, `30px` minimum reroute hit box,
    /// semantic LOD `(0.48, 0.24)`).
    #[must_use]
    pub fn with_shader_graph_preset(self) -> Self {
        let appearance = CanvasAppearance::default()
            .with_theme(CanvasTheme::dark())
            .with_grid(GridStyle::Dots)
            .with_grid_spacing(24.0)
            .with_edge_stroke_width(2.3);
        self.with_appearance(appearance)
            .with_input_preset(InputPreset::Blueprint)
            .with_interaction_config(InteractionConfig::shader_graph())
            .with_min_node_hit_size(Some(30.0))
            .with_render_options(
                RenderLayoutOptions::default().with_lod_thresholds(Some(0.48), Some(0.24)),
            )
    }

    /// Ergonomic 1-line preset for AI workflow & automation pipelines (`InputPreset::Dify` with
    /// branch shortcuts disabled, `InteractionConfig::workflow()`, semantic LOD `(0.48, 0.24)`).
    #[must_use]
    pub fn with_workflow_preset(self) -> Self {
        let bindings = InputBindings::for_preset(InputPreset::Dify).with_branch_shortcuts(false);
        self.engine.borrow_mut().session.set_bindings(bindings);
        self.with_interaction_config(InteractionConfig::workflow())
            .with_render_options(
                RenderLayoutOptions::default().with_lod_thresholds(Some(0.48), Some(0.24)),
            )
    }

    /// Supplies a custom per-edge and live-wire style resolver (for typed port colors,
    /// source→target gradients, custom widths/dashes, and marching-dash flow animation).
    #[must_use]
    pub fn with_edge_style_resolver(mut self, resolver: EdgeStyleResolver<S>) -> Self {
        self.edge_style_resolver = Some(resolver);
        self
    }

    /// Replaces or clears the per-edge style resolver at runtime.
    pub fn set_edge_style_resolver(
        &mut self,
        resolver: Option<EdgeStyleResolver<S>>,
        cx: &mut Context<Self>,
    ) {
        self.edge_style_resolver = resolver;
        if self.edge_style_resolver.is_none() {
            self.last_edge_anim_at.set(None);
        }
        cx.notify();
    }

    /// Supplies a callback resolving `(in_anchor, out_anchor)` for single-Undo atomic drag-onto-edge
    /// splicing (`DropIntent::SpliceEdge`).
    #[must_use]
    pub fn with_edge_splice_resolver(mut self, resolver: EdgeSpliceResolver<S>) -> Self {
        self.edge_splice_resolver = Some(resolver);
        self
    }

    /// Replaces or clears the atomic drag-onto-edge splice resolver at runtime.
    pub fn set_edge_splice_resolver(
        &mut self,
        resolver: Option<EdgeSpliceResolver<S>>,
        cx: &mut Context<Self>,
    ) {
        self.edge_splice_resolver = resolver;
        cx.notify();
    }

    /// Sets a minimum screen-space hit-box size for tiny nodes such as Shader Graph reroute knots.
    #[must_use]
    pub fn with_min_node_hit_size(self, min_size_px: Option<f32>) -> Self {
        self.engine
            .borrow_mut()
            .view
            .set_min_node_hit_size(min_size_px);
        self
    }

    /// Updates the minimum screen-space hit-box size for tiny nodes at runtime.
    pub fn set_min_node_hit_size(&mut self, min_size_px: Option<f32>, cx: &mut Context<Self>) {
        self.engine
            .borrow_mut()
            .view
            .set_min_node_hit_size(min_size_px);
        cx.notify();
    }

    #[must_use]
    pub fn source(&self) -> &Entity<S> {
        &self.source
    }

    #[must_use]
    pub fn engine(&self) -> Ref<'_, CanvasEngine> {
        self.engine.borrow()
    }

    #[must_use]
    pub fn engine_mut(&self) -> RefMut<'_, CanvasEngine> {
        self.engine.borrow_mut()
    }

    #[must_use]
    pub fn appearance(&self) -> &CanvasAppearance {
        &self.appearance
    }

    #[must_use]
    pub fn render_options(&self) -> RenderLayoutOptions {
        self.render_options
    }

    pub fn set_appearance(&mut self, appearance: CanvasAppearance, cx: &mut Context<Self>) {
        self.appearance = appearance;
        cx.notify();
    }

    pub fn set_grid_style(&mut self, grid: GridStyle, cx: &mut Context<Self>) {
        self.appearance.grid = grid;
        cx.notify();
    }

    pub fn set_minimap_placement(&mut self, placement: MiniMapPlacement, cx: &mut Context<Self>) {
        self.appearance.minimap = placement;
        cx.notify();
    }

    pub fn set_tool_mode(&mut self, mode: ToolMode, cx: &mut Context<Self>) {
        {
            let mut engine = self.engine.borrow_mut();
            engine.session.set_tool_mode(mode);
            self.cursor =
                resolve_cursor(&engine.session, engine.session.controller().cursor_hint());
        }
        cx.notify();
    }

    #[must_use]
    pub fn tool_mode(&self) -> ToolMode {
        self.engine.borrow().session.tool_mode()
    }

    pub fn set_input_preset(&mut self, preset: InputPreset, cx: &mut Context<Self>) {
        self.engine.borrow_mut().session.set_preset(preset);
        cx.notify();
    }

    pub fn set_input_bindings(&mut self, bindings: InputBindings, cx: &mut Context<Self>) {
        self.engine.borrow_mut().session.set_bindings(bindings);
        cx.notify();
    }

    /// Synchronizes `CanvasView` with `source` (constant-time no-op when revisions match),
    /// emitting [`CanvasEvent::SelectionChanged`] if deleted/hidden items were pruned.
    pub fn sync_now(&mut self, cx: &mut Context<Self>) {
        let sel_changed = {
            let mut engine = self.engine.borrow_mut();
            let src = self.source.read(cx);
            let prev = engine.view.selection.clone();
            engine.sync(src);
            (engine.view.selection != prev).then(|| engine.view.selection.clone())
        };
        self.prune_editing_node();
        if let Some(selection) = sel_changed {
            cx.emit(FlowCanvasEvent::Engine(CanvasEvent::SelectionChanged {
                selection,
                origin: ChangeOrigin::Programmatic,
            }));
        }
        cx.notify();
    }

    fn prune_editing_node(&mut self) {
        if self
            .editing_node
            .is_some_and(|node| !self.engine.borrow().view.is_node_effectively_visible(node))
        {
            self.editing_node = None;
        }
    }

    fn effective_policy(&self, src: &S) -> GraphPolicy {
        self.policy_override.unwrap_or_else(|| src.policy())
    }
}
