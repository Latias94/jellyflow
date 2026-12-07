//! Retained GPUI canvas view (`FlowCanvas<S>`) implementing Jellyflow's same-frame two-phase
//! rendering pipeline, custom virtualized viewport `Element`, native pointer capture, port
//! measurement flush, edge label rendering, and zero-idle animation pump.

use std::cell::{Cell, Ref, RefCell, RefMut};
use std::rc::Rc;
use std::time::Instant;

use gpui_kit::base::{TextSelection, TextSelectionLayer};
use gpui_kit::{
    AnyElement, App, AvailableSpace, Bounds, ClipboardItem, ContentMask, Context, CursorStyle,
    DragMoveEvent, Element, ElementId, Entity, EventEmitter, FocusHandle, Focusable,
    GlobalElementId, Hsla, InspectorElementId, InteractiveElement as _, IntoElement, KeyDownEvent,
    KeyUpEvent, LayoutId, Modifiers, MouseButton, MouseDownEvent, MouseExitEvent, MouseMoveEvent,
    MouseUpEvent, ParentElement as _, PinchEvent, Pixels, Point, Render, ScrollEvent, SharedString,
    Size, Stateful, StatefulInteractiveElement as _, Style, Styled as _, Subscription, WeakEntity,
    Window, div, point, prelude::FluentBuilder as _, px, relative, size,
};
use jellyflow::{
    AxisSize, CanvasEngine, CanvasEvent, CanvasHitTarget, CanvasInputSession, CanvasKeyAction,
    CanvasPoint, CanvasRect, CanvasSize, CanvasView, ChangeApplyReport, ChangeBatch, ChangeOrigin,
    ConnectionEndpoint, ConnectionValidator, ContextMenuRequest, CursorHint, DropIntent,
    EdgeAnchor, EdgeId, EdgeKind, EdgePaintPlan, EmphasisMode, GraphChange, GraphPolicy,
    InputBindings, InputPreset, InteractionConfig, InteractionPresentation, MeasuredPort,
    MeasurementKind, MiniMapProjection, ModifiersState, NodeEmphasis, NodeId, NodeLayoutItem,
    PointerButton, PointerCaptureEffect, PortId, RenderLayoutOptions, RenderLayoutPlan,
    SessionEffects, ToolMode, ViewDelta, ViewPoint, ViewRect, ViewSize, ViewportTransform,
    ViewportTransition, WireDrop, fit_viewport, zoom_viewport,
};
use rustc_hash::FxHashMap;

use crate::node::{
    EdgeHoverActionContext, EdgeHoverActionRenderer, EdgeLabelRenderContext, EdgeLabelRenderer,
    EdgeSpliceResolver, EdgeStyle, EdgeStyleResolver, EdgeStyleTarget, ExternalDragPayload,
    MiniMapNodeStyle, MiniMapNodeTarget, MiniMapStyleResolver, NodeHoverChromeContext,
    NodeHoverChromeRenderer, NodeRenderContext, NodeRenderer, PortRecorder,
    SelectionOverlayContext, SelectionOverlayRenderer,
};
use crate::paint::{minimap_panel_rect, paint_background_and_grid, paint_edges, paint_overlays};
use crate::source::{CanvasAppearance, CanvasDataSource, CanvasTheme, GridStyle, MiniMapPlacement};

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

    #[must_use]
    pub fn viewport(&self) -> ViewportTransform {
        self.engine.borrow().view.viewport
    }

    #[must_use]
    pub fn viewport_size(&self) -> ViewSize {
        let b = self.viewport_bounds.get();
        ViewSize::new(b.size.width.as_f32(), b.size.height.as_f32())
    }

    /// Programmatically replaces the canvas selection with `node` (or clears selection when `None`),
    /// emitting [`CanvasEvent::SelectionChanged`] with [`ChangeOrigin::Programmatic`] when changed.
    pub fn select_node(&mut self, node: Option<NodeId>, cx: &mut Context<Self>) -> bool {
        let changed = {
            let mut engine = self.engine.borrow_mut();
            let src = self.source.read(cx);
            engine.sync(src);
            if let Some(id) = node
                && src.node(id).is_none()
            {
                return false;
            }
            let prev = engine.view.selection.clone();
            engine.view.selection.nodes.clear();
            engine.view.selection.edges.clear();
            if let Some(id) = node {
                engine.view.selection.nodes.insert(id);
            }
            if engine.view.selection != prev {
                Some(engine.view.selection.clone())
            } else {
                None
            }
        };
        if let Some(selection) = changed {
            cx.emit(FlowCanvasEvent::Engine(CanvasEvent::SelectionChanged {
                selection,
                origin: ChangeOrigin::Programmatic,
            }));
            cx.notify();
            true
        } else {
            false
        }
    }

    /// Returns a snapshot of the current node and edge selection.
    #[must_use]
    pub fn selection(&self) -> jellyflow::Selection {
        self.engine.borrow().view.selection.clone()
    }

    /// Replaces the selection with an arbitrary set of existing visible nodes, emitting
    /// [`CanvasEvent::SelectionChanged`] if selection changed.
    pub fn select_nodes(
        &mut self,
        nodes: impl IntoIterator<Item = NodeId>,
        cx: &mut Context<Self>,
    ) -> bool {
        let changed = {
            let mut engine = self.engine.borrow_mut();
            let src = self.source.read(cx);
            engine.sync(src);
            let prev = engine.view.selection.clone();
            engine.view.selection.nodes.clear();
            engine.view.selection.edges.clear();
            for id in nodes {
                if src.node(id).is_some() && engine.view.is_node_effectively_visible(id) {
                    engine.view.selection.nodes.insert(id);
                }
            }
            (engine.view.selection != prev).then(|| engine.view.selection.clone())
        };
        if let Some(selection) = changed {
            cx.emit(FlowCanvasEvent::Engine(CanvasEvent::SelectionChanged {
                selection,
                origin: ChangeOrigin::Programmatic,
            }));
            cx.notify();
            true
        } else {
            false
        }
    }

    /// Selects a single edge (or clears selection when `None`), emitting
    /// [`CanvasEvent::SelectionChanged`] when selection changes.
    pub fn select_edge(&mut self, edge: Option<EdgeId>, cx: &mut Context<Self>) -> bool {
        let changed = {
            let mut engine = self.engine.borrow_mut();
            let src = self.source.read(cx);
            engine.sync(src);
            let prev = engine.view.selection.clone();
            engine.view.selection.nodes.clear();
            engine.view.selection.edges.clear();
            if let Some(eid) = edge
                && src.edge(eid).is_some()
            {
                engine.view.selection.edges.insert(eid);
            }
            (engine.view.selection != prev).then(|| engine.view.selection.clone())
        };
        if let Some(selection) = changed {
            cx.emit(FlowCanvasEvent::Engine(CanvasEvent::SelectionChanged {
                selection,
                origin: ChangeOrigin::Programmatic,
            }));
            cx.notify();
            true
        } else {
            false
        }
    }

    /// Clears node and edge selection, emitting [`CanvasEvent::SelectionChanged`] if non-empty.
    pub fn clear_selection(&mut self, cx: &mut Context<Self>) -> bool {
        self.select_node(None, cx)
    }

    /// Steps backward in the data source's undo history, synchronizing view & emitting events.
    pub fn undo(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.perform_history_step(false, window, cx)
    }

    /// Steps forward in the data source's redo history, synchronizing view & emitting events.
    pub fn redo(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.perform_history_step(true, window, cx)
    }

    /// Copies the current node selection to the data source's graph clipboard.
    pub fn copy_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let selected: Vec<NodeId> = self
            .engine
            .borrow()
            .view
            .selection
            .nodes
            .iter()
            .copied()
            .collect();
        if selected.is_empty() {
            return false;
        }
        let copied = self
            .source
            .update(cx, |src, _| src.copy_selection(&selected));
        if copied {
            cx.emit(FlowCanvasEvent::ClipboardCopied);
        }
        copied
    }

    /// Pastes the data source's graph clipboard offset by `step_offset`, selecting pasted visible nodes.
    pub fn paste_clipboard(
        &mut self,
        step_offset: CanvasPoint,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let pasted = self.source.update(cx, |src, src_cx| {
            let res = src.paste_clipboard(step_offset);
            if res
                .as_ref()
                .is_some_and(|(n, e)| !n.is_empty() || !e.is_empty())
            {
                src_cx.notify();
            }
            res
        });
        if let Some((nodes, edges)) = pasted
            && (!nodes.is_empty() || !edges.is_empty())
        {
            if self.captured_button.is_some() {
                self.cancel_all_gestures(window, cx);
            }
            self.finish_clipboard_paste(nodes, edges, cx);
            return true;
        }
        false
    }

    /// Duplicates the current node selection offset by `step_offset` in a single atomic Undo step.
    pub fn duplicate_selection(
        &mut self,
        step_offset: CanvasPoint,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let selected: Vec<NodeId> = self
            .engine
            .borrow()
            .view
            .selection
            .nodes
            .iter()
            .copied()
            .collect();
        if selected.is_empty() {
            return false;
        }
        let dup = self.source.update(cx, |src, src_cx| {
            let res = src.duplicate_selection(&selected, step_offset);
            if res
                .as_ref()
                .is_some_and(|(n, e)| !n.is_empty() || !e.is_empty())
            {
                src_cx.notify();
            }
            res
        });
        if let Some((nodes, edges)) = dup
            && (!nodes.is_empty() || !edges.is_empty())
        {
            if self.captured_button.is_some() {
                self.cancel_all_gestures(window, cx);
            }
            self.finish_clipboard_paste(nodes, edges, cx);
            return true;
        }
        false
    }

    /// Returns the node currently being edited inline, if any.
    #[must_use]
    pub fn editing_node(&self) -> Option<NodeId> {
        self.editing_node
    }

    /// Marks a visible node for inline editing. The host supplies and focuses the editor.
    pub fn begin_edit(&mut self, node: NodeId, cx: &mut Context<Self>) {
        let mut engine = self.engine.borrow_mut();
        if self.editing_node != Some(node) && engine.view.is_node_effectively_visible(node) {
            self.editing_node = Some(node);
            engine.session.on_space_key_up();
            cx.notify();
        }
    }

    /// Ends inline editing and returns keyboard focus to the canvas.
    pub fn end_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing_node.take().is_some() {
            cx.notify();
        }
        window.focus(&self.focus_handle, cx);
    }

    /// Deletes the current node/edge selection honoring `GraphPolicy::default_deletable`.
    pub fn delete_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dispatch_key_action(CanvasKeyAction::DeleteSelection, window, cx);
    }

    /// Returns whether an earlier camera stop is available.
    #[must_use]
    pub fn can_navigate_back(&self) -> bool {
        self.engine
            .borrow()
            .session
            .viewport_history()
            .can_go_back()
    }

    /// Returns whether a later camera stop is available.
    #[must_use]
    pub fn can_navigate_forward(&self) -> bool {
        self.engine
            .borrow()
            .session
            .viewport_history()
            .can_go_forward()
    }

    /// Restores the previous camera stop.
    pub fn navigate_back(
        &mut self,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.navigate_viewport_history(false, transition, window, cx);
    }

    /// Restores the next camera stop.
    pub fn navigate_forward(
        &mut self,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.navigate_viewport_history(true, transition, window, cx);
    }

    /// Saves the current camera and focus root under `name`.
    pub fn save_bookmark(&mut self, name: impl Into<String>, cx: &mut Context<Self>) {
        self.engine.borrow_mut().view.save_bookmark(name);
        cx.notify();
    }

    /// Removes a saved bookmark and returns whether it existed.
    pub fn remove_bookmark(&mut self, name: &str, cx: &mut Context<Self>) -> bool {
        let removed = self.engine.borrow_mut().view.remove_bookmark(name);
        if removed {
            cx.notify();
        }
        removed
    }

    /// Restores a named camera and its focus root, clearing focus if the saved node is gone.
    pub fn goto_bookmark(
        &mut self,
        name: &str,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let saved = self
            .engine
            .borrow()
            .view
            .bookmark(name)
            .map(|bookmark| (bookmark.viewport, bookmark.focus_root));
        let Some((target, focus_root)) = saved.filter(|(target, _)| target.is_valid()) else {
            return false;
        };
        let focus_root = focus_root.filter(|&root| self.source.read(cx).node(root).is_some());
        self.set_focus_root(focus_root, false, window, cx);
        self.navigate_to_viewport(target, transition, window, cx);
        true
    }

    /// Fits all visible nodes in the current viewport, optionally animating smoothly.
    pub fn fit_view(
        &mut self,
        padding_px: f32,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let vp_size = self.viewport_size();
        if !vp_size.is_positive_finite() {
            return;
        }
        let target = {
            let mut engine = self.engine.borrow_mut();
            let src = self.source.read(cx);
            engine.sync(src);
            let config = engine.session.controller().config;
            let (lo, hi) = normalize_zoom_bounds(config.min_zoom, config.max_zoom);
            engine
                .view
                .content_bounds(src, false)
                .and_then(|bounds| fit_viewport(bounds, vp_size, padding_px, lo, hi))
        };
        if let Some(target) = target {
            self.navigate_to_viewport(target, transition, window, cx);
        }
    }

    /// Fits an explicit slice of `nodes` cleanly into the current viewport.
    pub fn fit_nodes(
        &mut self,
        nodes: &[NodeId],
        padding_px: f32,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let vp_size = self.viewport_size();
        if !vp_size.is_positive_finite() || nodes.is_empty() {
            return;
        }
        let target = {
            let mut engine = self.engine.borrow_mut();
            let src = self.source.read(cx);
            engine.sync(src);
            let config = engine.session.controller().config;
            let (lo, hi) = normalize_zoom_bounds(config.min_zoom, config.max_zoom);
            let mut combined: Option<CanvasRect> = None;
            for &id in nodes {
                if let Some(rect) = engine.view.node_rect(src, id) {
                    combined = Some(match combined {
                        None => rect,
                        Some(acc) => acc.union(rect).unwrap_or(acc),
                    });
                }
            }
            combined.and_then(|bounds| fit_viewport(bounds, vp_size, padding_px, lo, hi))
        };
        if let Some(target) = target {
            self.navigate_to_viewport(target, transition, window, cx);
        }
    }

    /// Fits the current node selection (or falls back to [`Self::fit_view`] if none is selected).
    pub fn fit_selection(
        &mut self,
        padding_px: f32,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let selected: Vec<NodeId> = self
            .engine
            .borrow()
            .view
            .selection
            .nodes
            .iter()
            .copied()
            .collect();
        if selected.is_empty() {
            self.fit_view(padding_px, transition, window, cx);
        } else {
            self.fit_nodes(&selected, padding_px, transition, window, cx);
        }
    }

    /// Sets the viewport zoom to an exact factor around the center of the viewport, clamping to
    /// configured `[min_zoom, max_zoom]` and emitting [`CanvasEvent::ViewportChanged`].
    pub fn set_zoom(
        &mut self,
        zoom: f32,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !zoom.is_finite() || zoom <= 0.0 {
            return;
        }
        let vp_size = self.viewport_size();
        let center = if vp_size.is_positive_finite() {
            ViewPoint::new(vp_size.width * 0.5, vp_size.height * 0.5)
        } else {
            ViewPoint::default()
        };
        let target = {
            let engine = self.engine.borrow();
            let base = engine
                .session
                .viewport_animator()
                .target()
                .unwrap_or(engine.view.viewport);
            let controller = engine.session.controller();
            let config = controller.config;
            zoom_viewport(
                base,
                center,
                zoom,
                config.min_zoom,
                config.max_zoom,
                controller.constraints,
            )
        };
        if let Some(target) = target {
            self.set_or_animate_viewport(target, transition, window, cx);
        }
    }

    /// Resets viewport zoom to 100% (`1.0`) around the center of the viewport.
    pub fn reset_zoom(
        &mut self,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_zoom(1.0, transition, window, cx);
    }

    /// Pans/zooms to center `node` in the viewport (and optionally selects it).
    ///
    /// If `node` is hidden inside a collapsed ancestor branch, this unfolds those view-local
    /// ancestors so the target card is revealed before framing it.
    pub fn focus_node(
        &mut self,
        node: NodeId,
        select: bool,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let vp_size = self.viewport_size();
        let (unfolded, selection_changed, target) = {
            let mut engine = self.engine.borrow_mut();
            let src = self.source.read(cx);
            engine.sync(src);
            if src.node(node).is_none() {
                return;
            }

            // Reveal `node` if any branch ancestor is collapsed.
            let mut unfolded = Vec::new();
            let mut cursor = src.node(node).and_then(|f| f.branch_parent);
            let mut guard = 0_usize;
            while let Some(anc) = cursor {
                guard += 1;
                if guard > 512 {
                    break;
                }
                if engine.view.is_collapsed(anc) {
                    engine.view.set_view_collapsed(src, anc, Some(false));
                    unfolded.push(anc);
                }
                cursor = src.node(anc).and_then(|f| f.branch_parent);
            }
            if !unfolded.is_empty() {
                engine.sync(src);
            }

            let selection_changed = if select {
                let prev = engine.view.selection.clone();
                engine.view.selection.nodes.clear();
                engine.view.selection.edges.clear();
                engine.view.selection.nodes.insert(node);
                (engine.view.selection != prev).then(|| engine.view.selection.clone())
            } else {
                None
            };

            let target = if !vp_size.is_positive_finite() {
                None
            } else {
                let frame_node = if engine.view.is_node_effectively_visible(node) {
                    node
                } else {
                    engine.view.visible_endpoint_or_proxy(node).unwrap_or(node)
                };
                engine.view.node_rect(src, frame_node).and_then(|rect| {
                    let center = rect.center()?;
                    let config = engine.session.controller().config;
                    let (lo, hi) = normalize_zoom_bounds(config.min_zoom, config.max_zoom);
                    let zoom = engine.view.viewport.zoom.max(0.65).clamp(lo, hi);
                    let pan = CanvasPoint::new(
                        vp_size.width * 0.5 / zoom - center.x,
                        vp_size.height * 0.5 / zoom - center.y,
                    );
                    ViewportTransform::new(pan, zoom)
                })
            };
            (unfolded, selection_changed, target)
        };

        if !unfolded.is_empty() || selection_changed.is_some() {
            cx.notify();
        }
        for anc in unfolded {
            cx.emit(FlowCanvasEvent::Engine(CanvasEvent::NodeFoldToggled {
                node: anc,
                collapsed: false,
                view_local: true,
            }));
        }
        if let Some(selection) = selection_changed {
            cx.emit(FlowCanvasEvent::Engine(CanvasEvent::SelectionChanged {
                selection,
                origin: ChangeOrigin::Programmatic,
            }));
        }
        if let Some(target) = target {
            self.navigate_to_viewport(target, transition, window, cx);
        } else {
            cx.notify();
        }
    }

    /// Zooms smoothly around the center of the canvas viewport by `factor`, accumulating cleanly
    /// across rapid consecutive clicks and honoring `ViewportConstraints` and inverted bounds.
    pub fn zoom_by(
        &mut self,
        factor: f32,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let vp_size = self.viewport_size();
        let center = if vp_size.is_positive_finite() {
            ViewPoint::new(vp_size.width * 0.5, vp_size.height * 0.5)
        } else {
            ViewPoint::default()
        };
        let target = {
            let engine = self.engine.borrow();
            let base = engine
                .session
                .viewport_animator()
                .target()
                .unwrap_or(engine.view.viewport);
            let controller = engine.session.controller();
            let config = controller.config;
            let desired_zoom = base.zoom * factor;
            zoom_viewport(
                base,
                center,
                desired_zoom,
                config.min_zoom,
                config.max_zoom,
                controller.constraints,
            )
        };
        if let Some(target) = target {
            self.set_or_animate_viewport(target, transition, window, cx);
        }
    }

    /// Toggles the view-local collapse override for `node` and emits
    /// [`CanvasEvent::NodeFoldToggled`].
    pub fn toggle_collapse(&mut self, node: NodeId, window: &mut Window, cx: &mut Context<Self>) {
        let (collapsed, started) = {
            let mut engine = self.engine.borrow_mut();
            let src = self.source.read(cx);
            let Some(parent) = src.node(node) else {
                return;
            };
            engine.sync(src);
            let CanvasEngine { view, session } = &mut *engine;
            let expanding = view.is_collapsed(node);
            let reduce_motion = cx.reduce_motion();
            let mut descendants = if (expanding && !reduce_motion)
                || (!expanding && session.layout_animator().is_active())
            {
                view.descendants(node)
            } else {
                Vec::new()
            };
            if expanding {
                descendants.retain(|&id| !view.is_node_effectively_visible(id));
            }
            if !view.set_view_collapsed(src, node, Some(!expanding)) {
                return;
            }
            session.controller_mut().prune_hover(src, view);

            let animator = session.layout_animator_mut();
            animator.reduce_motion = reduce_motion;
            let started = if expanding {
                let anchor = animator.visual_pos(node, parent.pos);
                let revealed = descendants
                    .into_iter()
                    .filter(|&id| view.is_node_effectively_visible(id))
                    .filter_map(|id| src.node(id).map(|node| (id, node.pos)));
                animator.animate_spawn_from(anchor, revealed)
            } else {
                for id in descendants {
                    if !view.is_node_effectively_visible(id) {
                        animator.cancel_node(id);
                    }
                }
                false
            };
            (!expanding, started)
        };
        self.prune_editing_node();
        if started {
            self.ensure_tick_scheduled(window, cx);
        }
        cx.emit(FlowCanvasEvent::Engine(CanvasEvent::NodeFoldToggled {
            node,
            collapsed,
            view_local: true,
        }));
        cx.notify();
    }

    /// Sets or clears the view-local focus-hoist root (subtree focus mode), emitting
    /// [`CanvasEvent::FocusRootChanged`] when the focus root changes.
    pub fn set_focus_root(
        &mut self,
        root: Option<NodeId>,
        fit_after: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let changed = {
            let mut engine = self.engine.borrow_mut();
            let src = self.source.read(cx);
            if let Some(id) = root
                && src.node(id).is_none()
            {
                return;
            }
            let prev = engine.view.focus_root();
            engine.view.set_focus_root(src, root);
            engine.sync(src);
            prev != engine.view.focus_root()
        };
        self.prune_editing_node();
        if changed {
            cx.emit(FlowCanvasEvent::Engine(CanvasEvent::FocusRootChanged {
                root,
                origin: ChangeOrigin::Programmatic,
            }));
        }
        if fit_after {
            let padding = self.engine.borrow().session.bindings().fit_view_padding_px;
            self.fit_view(padding, Some(ViewportTransition::FAST), window, cx);
        } else {
            cx.notify();
        }
    }

    /// Runs a layout solver closure, applies the resulting `GraphChange`s atomically to `source`,
    /// returns the authoritative [`ChangeApplyReport`], and animates moved cards smoothly when
    /// applied.
    pub fn apply_layout_animated_report<E>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        compute: impl FnOnce(&S, &CanvasView) -> Result<Vec<GraphChange>, E>,
    ) -> Result<Option<ChangeApplyReport>, E> {
        let (before, changes) = {
            let mut engine = self.engine.borrow_mut();
            let src = self.source.read(cx);
            engine.sync(src);
            let before = engine.capture_layout_snapshot(src);
            let changes = compute(src, &engine.view)?;
            (before, changes)
        };
        if changes.is_empty() {
            return Ok(None);
        }
        let batch = ChangeBatch::new(changes, None);
        let report = self.source.update(cx, |src, src_cx| {
            let report = src.apply_change_batch(&batch);
            if report.applied {
                src_cx.notify();
            }
            report
        });
        if !report.applied {
            {
                let mut engine = self.engine.borrow_mut();
                let src = self.source.read(cx);
                engine.sync(src);
            }
            cx.emit(FlowCanvasEvent::MutationRejected(report.clone()));
            cx.notify();
            return Ok(Some(report));
        }

        let started = {
            let mut engine = self.engine.borrow_mut();
            engine.session.layout_animator_mut().reduce_motion = cx.reduce_motion();
            let src = self.source.read(cx);
            engine.sync(src);
            engine.animate_layout_from(&before, src)
        };
        cx.emit(FlowCanvasEvent::GraphMutated);
        if started {
            self.ensure_tick_scheduled(window, cx);
        }
        cx.notify();
        Ok(Some(report))
    }

    /// Convenience wrapper around [`Self::apply_layout_animated_report`] returning `Ok(true)` iff a
    /// non-empty layout batch was actually applied to `source`.
    pub fn apply_layout_animated<E>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        compute: impl FnOnce(&S, &CanvasView) -> Result<Vec<GraphChange>, E>,
    ) -> Result<bool, E> {
        Ok(self
            .apply_layout_animated_report(window, cx, compute)?
            .is_some_and(|report| report.applied))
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

    fn cancel_all_gestures(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut needs_notify = self.minimap_drag.take().is_some();
        self.captured_button = None;

        if self.active_external_drag.take().is_some() {
            let ext_effects = self.engine.borrow_mut().session.on_external_drag_cancel();
            self.apply_session_effects(ext_effects, window, cx);
            needs_notify = true;
        }
        let effects = self.engine.borrow_mut().session.on_cancel();
        if effects.needs_redraw || effects.capture == PointerCaptureEffect::Release {
            self.apply_session_effects(effects, window, cx);
        } else if needs_notify {
            self.cursor = {
                let engine = self.engine.borrow();
                resolve_cursor(&engine.session, engine.session.controller().cursor_hint())
            };
            cx.notify();
        }
    }

    fn cancel_external_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_external_drag.take().is_some() {
            let effects = self.engine.borrow_mut().session.on_external_drag_cancel();
            self.apply_session_effects(effects, window, cx);
        }
    }

    fn set_or_animate_viewport(
        &mut self,
        target: ViewportTransform,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let effects = {
            let mut engine = self.engine.borrow_mut();
            let reduce = cx.reduce_motion();
            let CanvasEngine { view, session } = &mut *engine;
            match transition {
                Some(tr) if !reduce => session.animate_viewport_to(view, target, tr),
                _ => session.set_viewport(view, target),
            }
        };
        self.apply_session_effects(effects, window, cx);
    }

    fn navigate_to_viewport(
        &mut self,
        target: ViewportTransform,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let transition = transition.filter(|_| !cx.reduce_motion());
        let effects = {
            let mut engine = self.engine.borrow_mut();
            let CanvasEngine { view, session } = &mut *engine;
            session.navigate_to(view, target, transition)
        };
        self.apply_session_effects(effects, window, cx);
    }

    fn navigate_viewport_history(
        &mut self,
        forward: bool,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let transition = transition.filter(|_| !cx.reduce_motion());
        let effects = {
            let mut engine = self.engine.borrow_mut();
            let CanvasEngine { view, session } = &mut *engine;
            if forward {
                session.navigate_forward(view, transition)
            } else {
                session.navigate_back(view, transition)
            }
        };
        self.apply_session_effects(effects, window, cx);
    }

    fn local_point(&self, window_pos: Point<Pixels>) -> ViewPoint {
        let origin = self.viewport_bounds.get().origin;
        ViewPoint::new(
            (window_pos.x - origin.x).as_f32(),
            (window_pos.y - origin.y).as_f32(),
        )
    }

    fn apply_session_effects(
        &mut self,
        effects: SessionEffects,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match effects.capture {
            PointerCaptureEffect::Capture(button) => self.captured_button = Some(button),
            PointerCaptureEffect::Release => self.captured_button = None,
            PointerCaptureEffect::NoChange => {}
        }
        self.cursor = {
            let engine = self.engine.borrow();
            resolve_cursor(&engine.session, effects.cursor)
        };

        let mut batch = effects.batch.clone();
        // If a single dragged node was dropped onto an edge (`DropIntent::SpliceEdge`) and a
        // host `EdgeSpliceResolver` is installed, append `GraphChange::SpliceNodeOntoEdge` into
        // the exact same `ChangeBatch` so node movement + edge splice execute in ONE atomic Undo!
        if let Some(resolver) = self.edge_splice_resolver.clone() {
            for ev in &effects.events {
                if let CanvasEvent::DropCommitted {
                    preview,
                    dragged_nodes,
                    external_payload_id: None,
                } = ev
                    && let DropIntent::SpliceEdge { edge, .. } = preview.intent
                    && dragged_nodes.len() == 1
                    && let Some((in_anchor, out_anchor)) =
                        resolver(&self.source, edge, dragged_nodes[0], cx)
                {
                    batch.changes.push(GraphChange::SpliceNodeOntoEdge {
                        edge,
                        node: dragged_nodes[0],
                        in_anchor,
                        out_anchor,
                    });
                }
            }
        }

        let mut mutation_applied = true;
        let mut pruned_selection = None;
        if !batch.is_empty() {
            let report = self.source.update(cx, |src, src_cx| {
                let report = src.apply_change_batch(&batch);
                if report.applied {
                    src_cx.notify();
                }
                report
            });
            {
                let mut engine = self.engine.borrow_mut();
                let src = self.source.read(cx);
                let prev = engine.view.selection.clone();
                engine.sync(src);
                if engine.view.selection != prev {
                    pruned_selection = Some(engine.view.selection.clone());
                }
            }
            mutation_applied = report.applied;
            if report.applied {
                cx.emit(FlowCanvasEvent::GraphMutated);
            } else {
                cx.emit(FlowCanvasEvent::MutationRejected(report));
            }
        }

        self.prune_editing_node();
        let mut emitted_selection = false;
        for ev in effects.events {
            if !mutation_applied
                && matches!(
                    ev,
                    CanvasEvent::DropCommitted {
                        external_payload_id: None,
                        ..
                    } | CanvasEvent::EdgesCut { .. }
                )
            {
                continue;
            }
            if matches!(ev, CanvasEvent::SelectionChanged { .. }) {
                emitted_selection = true;
            }
            cx.emit(FlowCanvasEvent::Engine(ev));
        }
        if !emitted_selection && let Some(selection) = pruned_selection {
            cx.emit(FlowCanvasEvent::Engine(CanvasEvent::SelectionChanged {
                selection,
                origin: ChangeOrigin::User,
            }));
        }
        if let Some(wire) = effects.dropped_wire {
            cx.emit(FlowCanvasEvent::WireDropped(wire));
        }
        if let Some(menu) = effects.context_menu {
            cx.emit(FlowCanvasEvent::ContextMenu(menu));
        }
        if effects.needs_tick {
            self.ensure_tick_scheduled(window, cx);
        }
        if effects.needs_redraw || !batch.is_empty() {
            cx.notify();
        }
    }

    fn ensure_tick_scheduled(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tick_scheduled.get() || !self.engine.borrow().session.needs_tick() {
            return;
        }
        self.tick_scheduled.set(true);
        if self.last_tick_at.is_none() {
            self.last_tick_at = Some(Instant::now());
        }
        let weak = cx.entity().downgrade();
        let flag = self.tick_scheduled.clone();
        window.on_next_frame(move |window, cx| {
            flag.set(false);
            let _ = weak.update(cx, |this, cx| {
                this.on_animation_frame(window, cx);
            });
        });
    }

    fn on_animation_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_external_drag.is_some() && !cx.has_active_drag() {
            self.cancel_external_drag(window, cx);
            if !self.engine.borrow().session.needs_tick() {
                self.last_tick_at = None;
                return;
            }
        }

        let now = Instant::now();
        let dt_secs = self
            .last_tick_at
            .map_or(1.0 / 60.0, |prev| {
                now.saturating_duration_since(prev).as_secs_f32()
            })
            .clamp(0.001, 0.05);
        self.last_tick_at = Some(now);

        let vp_size = self.viewport_size();
        let effects = {
            let mut engine = self.engine.borrow_mut();
            let src = self.source.read(cx);
            let policy = self.effective_policy(src);
            let validate = |from: ConnectionEndpoint, to: ConnectionEndpoint, kind: EdgeKind| {
                src.validate_custom_connection(from, to, kind)
            };
            let validator: Option<ConnectionValidator<'_>> = Some(&validate);
            let CanvasEngine { view, session } = &mut *engine;
            session.on_tick(src, view, dt_secs, vp_size, &policy, validator)
        };
        if !effects.needs_tick {
            self.last_tick_at = None;
        }
        self.apply_session_effects(effects, window, cx);
    }

    fn hit_test_layer(
        &self,
        src: &S,
        view: &mut CanvasView,
        config: InteractionConfig,
        pos: ViewPoint,
    ) -> CanvasHitTarget {
        let port_radius = config.connection_acquire_radius_px * 0.7;
        let edge_radius = config.edge_pick_radius_px;

        let pres = self.last_presentation.borrow();
        if pres.node_visual_overrides.is_empty() {
            return view.pick_layer(src, pos, port_radius, edge_radius);
        }

        // During active layout animation, test moving nodes against their live painted frame
        // rectangles and mask out their stale canonical index entries.
        let plan = self.last_layout_plan.borrow();
        if let Some(pid) = view.pick_port(src, pos, port_radius, |port| {
            !pres.node_visual_overrides.contains_key(&port.node)
        }) {
            return CanvasHitTarget::Port(pid);
        }
        for item in plan.foreground_nodes.iter().rev() {
            if pres.node_visual_overrides.contains_key(&item.id)
                && rect_contains_view_point(item.screen_rect(), pos)
            {
                return CanvasHitTarget::ForegroundNode(item.id);
            }
        }
        let static_hit = view.pick_layer(src, pos, port_radius, edge_radius);
        match static_hit {
            CanvasHitTarget::ForegroundNode(nid) | CanvasHitTarget::BackdropNode(nid)
                if pres.node_visual_overrides.contains_key(&nid) =>
            {
                // The node visually moved elsewhere; fall through to edge, animated backdrop, or
                // background.
                if let Some(eid) = view.pick_edge(src, pos, edge_radius) {
                    return CanvasHitTarget::Edge(eid);
                }
                for item in plan.backdrop_nodes.iter().rev() {
                    if pres.node_visual_overrides.contains_key(&item.id)
                        && rect_contains_view_point(item.screen_rect(), pos)
                    {
                        return CanvasHitTarget::BackdropNode(item.id);
                    }
                }
                CanvasHitTarget::Background
            }
            other => {
                if other == CanvasHitTarget::Background {
                    for item in plan.backdrop_nodes.iter().rev() {
                        if pres.node_visual_overrides.contains_key(&item.id)
                            && rect_contains_view_point(item.screen_rect(), pos)
                        {
                            return CanvasHitTarget::BackdropNode(item.id);
                        }
                    }
                }
                other
            }
        }
    }

    fn handle_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prev_focus = self.focus_before_press.borrow_mut().take();
        let now_focus = window.focused(cx);
        if now_focus.is_some()
            && now_focus != prev_focus
            && now_focus.as_ref() != Some(&self.focus_handle)
            && self.focus_handle.contains_focused(window, cx)
        {
            // An embedded focusable child inside a card claimed focus on this press.
            return;
        }
        if self.tool_mode() == ToolMode::Passthrough {
            return;
        }

        window.focus(&self.focus_handle, cx);
        let pos = self.local_point(event.position);
        let modifiers = convert_modifiers(event.modifiers, cx);
        let button = convert_mouse_button(event.button);

        // 1. MiniMap click / drag takes priority on left button.
        if button == PointerButton::Left {
            let vp_size = self.viewport_size();
            if let Some(panel_rect) = minimap_panel_rect(vp_size, &self.appearance)
                && rect_contains_view_point(panel_rect, pos)
            {
                let proj_opt = {
                    let engine = self.engine.borrow();
                    let src = self.source.read(cx);
                    let pres = self.last_presentation.borrow();
                    MiniMapProjection::world_bounds(src, &engine.view, &pres, vp_size)
                        .and_then(|world| MiniMapProjection::build(world, panel_rect, 8.0))
                };
                if let Some(proj) = proj_opt {
                    self.minimap_drag = Some(proj);
                    self.pan_viewport_from_minimap(proj, pos, vp_size, window, cx);
                    cx.notify();
                    return;
                }
            }
        }

        // 2. Hit-test post-flush resize handles, bend handles, and reconnect knobs on left click.
        if button == PointerButton::Left {
            let plan = self.last_layout_plan.borrow().clone();
            if self.appearance.show_resize_handles
                && let Some(handle) = plan
                    .resize_handles
                    .iter()
                    .find(|h| h.screen_pos.distance_to(pos) <= 9.0)
            {
                let effects = {
                    let mut engine = self.engine.borrow_mut();
                    let src = self.source.read(cx);
                    let policy = self.effective_policy(src);
                    let CanvasEngine { view, session } = &mut *engine;
                    session.on_resize_handle_down(
                        src,
                        view,
                        handle.node,
                        handle.handle,
                        pos,
                        &policy,
                    )
                };
                self.apply_session_effects(effects, window, cx);
                return;
            }
            if self.appearance.show_bend_handles
                && let Some(bend) = plan
                    .bend_handles
                    .iter()
                    .find(|b| b.screen_pos.distance_to(pos) <= 9.0)
            {
                // Double-clicking a customized orthogonal/smooth-step bend handle resets it to auto.
                if event.click_count >= 2 && bend.has_custom_center {
                    let reset_route =
                        self.source
                            .read(cx)
                            .edge(bend.edge)
                            .and_then(|e| match e.route {
                                jellyflow::EdgeRoute::Orthogonal {
                                    offset,
                                    step_position,
                                    ..
                                } => Some(jellyflow::EdgeRoute::Orthogonal {
                                    offset,
                                    step_position,
                                    center: None,
                                }),
                                jellyflow::EdgeRoute::SmoothStep {
                                    offset,
                                    border_radius,
                                    step_position,
                                    ..
                                } => Some(jellyflow::EdgeRoute::SmoothStep {
                                    offset,
                                    border_radius,
                                    step_position,
                                    center: None,
                                }),
                                _ => None,
                            });
                    if let Some(route) = reset_route {
                        let batch = ChangeBatch::new(
                            vec![GraphChange::SetEdgeRoute {
                                edge: bend.edge,
                                route,
                                waypoints: None,
                            }],
                            None,
                        );
                        let report = self.source.update(cx, |src, src_cx| {
                            let r = src.apply_change_batch(&batch);
                            if r.applied {
                                src_cx.notify();
                            }
                            r
                        });
                        self.sync_now(cx);
                        if report.applied {
                            cx.emit(FlowCanvasEvent::GraphMutated);
                        } else {
                            cx.emit(FlowCanvasEvent::MutationRejected(report));
                        }
                        return;
                    }
                }
                let effects = {
                    let mut engine = self.engine.borrow_mut();
                    let src = self.source.read(cx);
                    let policy = self.effective_policy(src);
                    let CanvasEngine { view, session } = &mut *engine;
                    session.on_edge_bend_down(src, view, bend.edge, pos, &policy)
                };
                self.apply_session_effects(effects, window, cx);
                return;
            }
            if self.appearance.show_reconnect_knobs
                && let Some(knob) = plan
                    .reconnect_knobs
                    .iter()
                    .find(|k| k.screen_pos.distance_to(pos) <= 9.0)
            {
                let effects = {
                    let mut engine = self.engine.borrow_mut();
                    let src = self.source.read(cx);
                    let policy = self.effective_policy(src);
                    let CanvasEngine { view, session } = &mut *engine;
                    session.on_edge_reconnect_down(
                        src,
                        view,
                        knob.edge,
                        knob.endpoint,
                        pos,
                        &policy,
                    )
                };
                self.apply_session_effects(effects, window, cx);
                return;
            }
        }

        // 2.5. Yield left-button gestures over selectable card text (from `ctx.selectable_text`)
        // to GPUI's window text selection unless a canvas-wide pan/lasso/cut tool is active.
        let intercept = if button == PointerButton::Left {
            let eng = self.engine.borrow();
            eng.session.should_intercept_canvas_left_down()
                || matches!(eng.session.tool_mode(), ToolMode::Lasso | ToolMode::Cut)
        } else {
            false
        };
        if button == PointerButton::Left {
            if intercept {
                TextSelection::end(window, cx);
            } else if TextSelection::is_selectable_at(event.position, window, cx) {
                return;
            }
        }

        // 3. Double-click event.
        if button == PointerButton::Left && event.click_count >= 2 {
            let effects = {
                let mut engine = self.engine.borrow_mut();
                let src = self.source.read(cx);
                let CanvasEngine { view, session } = &mut *engine;
                session.on_double_click(src, view, pos)
            };
            self.apply_session_effects(effects, window, cx);
            return;
        }

        // 4. Unified layered hit testing (Port -> ForegroundNode -> Edge -> BackdropNode -> Background).
        if button == PointerButton::Left && !intercept {
            let hit = {
                let mut engine = self.engine.borrow_mut();
                let src = self.source.read(cx);
                let config = engine.session.controller().config;
                self.hit_test_layer(src, &mut engine.view, config, pos)
            };
            match hit {
                CanvasHitTarget::Port(port_id) => {
                    let effects = {
                        let mut engine = self.engine.borrow_mut();
                        let src = self.source.read(cx);
                        let policy = self.effective_policy(src);
                        let validate =
                            |from: ConnectionEndpoint, to: ConnectionEndpoint, kind: EdgeKind| {
                                src.validate_custom_connection(from, to, kind)
                            };
                        let validator: Option<ConnectionValidator<'_>> = Some(&validate);
                        let CanvasEngine { view, session } = &mut *engine;
                        session.on_port_pointer_down(src, view, port_id, pos, &policy, validator)
                    };
                    self.apply_session_effects(effects, window, cx);
                    return;
                }
                CanvasHitTarget::ForegroundNode(node_id)
                | CanvasHitTarget::BackdropNode(node_id) => {
                    let effects = {
                        let mut engine = self.engine.borrow_mut();
                        let src = self.source.read(cx);
                        let policy = self.effective_policy(src);
                        let CanvasEngine { view, session } = &mut *engine;
                        if session.tool_mode() == ToolMode::Connect {
                            let kind = session.controller().config.default_node_edge_kind;
                            let validate =
                                |from: ConnectionEndpoint, to: ConnectionEndpoint, k: EdgeKind| {
                                    src.validate_custom_connection(from, to, k)
                                };
                            let validator: Option<ConnectionValidator<'_>> = Some(&validate);
                            session.on_node_connect_down(
                                src,
                                view,
                                node_id,
                                EdgeAnchor::default(),
                                kind,
                                pos,
                                &policy,
                                validator,
                            )
                        } else {
                            session.on_node_drag_down(src, view, node_id, pos, modifiers, &policy)
                        }
                    };
                    self.apply_session_effects(effects, window, cx);
                    return;
                }
                CanvasHitTarget::Edge(_) | CanvasHitTarget::Background => {}
            }
        }

        // 5. Fallback to canvas background / edge hit.
        let effects = {
            let mut engine = self.engine.borrow_mut();
            let src = self.source.read(cx);
            let policy = self.effective_policy(src);
            let CanvasEngine { view, session } = &mut *engine;
            session.on_canvas_pointer_down(src, view, button, pos, modifiers, &policy)
        };
        self.apply_session_effects(effects, window, cx);
    }

    fn handle_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pos = self.local_point(event.position);
        let vp_size = self.viewport_size();
        if let Some(proj) = self.minimap_drag {
            if event.pressed_button != Some(MouseButton::Left) {
                self.minimap_drag = None;
                cx.notify();
                return;
            }
            self.pan_viewport_from_minimap(proj, pos, vp_size, window, cx);
            return;
        }
        if let Some(captured) = self.captured_button {
            let expected = pointer_to_mouse_button(captured);
            if event.pressed_button != Some(expected) {
                // Button was released outside OS delivery; finish gesture cleanly.
                let effects = {
                    let mut engine = self.engine.borrow_mut();
                    let src = self.source.read(cx);
                    let policy = self.effective_policy(src);
                    let validate =
                        |from: ConnectionEndpoint, to: ConnectionEndpoint, kind: EdgeKind| {
                            src.validate_custom_connection(from, to, kind)
                        };
                    let validator: Option<ConnectionValidator<'_>> = Some(&validate);
                    let CanvasEngine { view, session } = &mut *engine;
                    session.on_pointer_up(src, view, Some(captured), pos, &policy, validator)
                };
                self.apply_session_effects(effects, window, cx);
                return;
            }
        }
        let modifiers = convert_modifiers(event.modifiers, cx);
        let effects = {
            let mut engine = self.engine.borrow_mut();
            let src = self.source.read(cx);
            let policy = self.effective_policy(src);
            let validate = |from: ConnectionEndpoint, to: ConnectionEndpoint, kind: EdgeKind| {
                src.validate_custom_connection(from, to, kind)
            };
            let validator: Option<ConnectionValidator<'_>> = Some(&validate);
            let CanvasEngine { view, session } = &mut *engine;
            session.on_pointer_move_with_modifiers(
                src, view, pos, vp_size, modifiers, &policy, validator,
            )
        };
        self.apply_session_effects(effects, window, cx);

        // Provide immediate hover cursor affordances over interactive chrome (minimap, resize
        // handles, edge bend handles, and reconnect knobs) when no gesture is captured.
        if self.captured_button.is_none() && self.minimap_drag.is_none() {
            let chrome_cursor = self.hover_chrome_cursor(pos, vp_size);
            if let Some(hint) = chrome_cursor
                && self.cursor != hint
            {
                self.cursor = hint;
                cx.notify();
            }
        }
    }

    fn hover_chrome_cursor(&self, pos: ViewPoint, vp_size: ViewSize) -> Option<CursorHint> {
        if let Some(panel_rect) = minimap_panel_rect(vp_size, &self.appearance)
            && rect_contains_view_point(panel_rect, pos)
        {
            return Some(CursorHint::Grab);
        }
        let plan = self.last_layout_plan.borrow();
        if self.appearance.show_resize_handles
            && let Some(handle) = plan
                .resize_handles
                .iter()
                .find(|h| h.screen_pos.distance_to(pos) <= 9.0)
        {
            return Some(handle.handle.cursor_hint());
        }
        if self.appearance.show_bend_handles
            && plan
                .bend_handles
                .iter()
                .any(|b| b.screen_pos.distance_to(pos) <= 9.0)
        {
            return Some(CursorHint::Move);
        }
        if self.appearance.show_reconnect_knobs
            && plan
                .reconnect_knobs
                .iter()
                .any(|k| k.screen_pos.distance_to(pos) <= 9.0)
        {
            return Some(CursorHint::Crosshair);
        }
        None
    }

    fn handle_mouse_up(
        &mut self,
        event: &MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let button = convert_mouse_button(event.button);
        if button == PointerButton::Left && self.minimap_drag.take().is_some() {
            cx.notify();
            return;
        }
        let pos = self.local_point(event.position);
        let effects = {
            let mut engine = self.engine.borrow_mut();
            let src = self.source.read(cx);
            let policy = self.effective_policy(src);
            let validate = |from: ConnectionEndpoint, to: ConnectionEndpoint, kind: EdgeKind| {
                src.validate_custom_connection(from, to, kind)
            };
            let validator: Option<ConnectionValidator<'_>> = Some(&validate);
            let CanvasEngine { view, session } = &mut *engine;
            session.on_pointer_up(src, view, Some(button), pos, &policy, validator)
        };
        self.apply_session_effects(effects, window, cx);
    }

    fn handle_mouse_up_out(
        &mut self,
        event: &MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cancel_external_drag(window, cx);
        self.handle_mouse_up(event, window, cx);
    }

    fn handle_hover(&mut self, hovered: &bool, window: &mut Window, cx: &mut Context<Self>) {
        if !*hovered {
            let effects = self.engine.borrow_mut().session.on_pointer_leave();
            self.apply_session_effects(effects, window, cx);
        }
    }

    fn handle_scroll(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let pos = self.local_point(event.position);
        let delta_px = event.delta.pixel_delta(window.line_height());
        let modifiers = convert_modifiers(event.modifiers, cx);
        let effects = {
            let mut engine = self.engine.borrow_mut();
            let CanvasEngine { view, session } = &mut *engine;
            session.on_wheel(
                view,
                ViewDelta::new(delta_px.x.as_f32(), delta_px.y.as_f32()),
                pos,
                modifiers,
            )
        };
        self.apply_session_effects(effects, window, cx);
    }

    fn handle_pinch(&mut self, event: &PinchEvent, window: &mut Window, cx: &mut Context<Self>) {
        let scale = 1.0 + event.delta;
        if !scale.is_finite() || scale <= 0.0 {
            return;
        }
        let pos = self.local_point(event.position);
        let effects = {
            let mut engine = self.engine.borrow_mut();
            let CanvasEngine { view, session } = &mut *engine;
            session.on_pinch(view, scale, pos)
        };
        self.apply_session_effects(effects, window, cx);
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Host editors can enter inline edit mode before the embedded input takes keyboard focus.
        if self.editing_node.is_some() || !self.focus_handle.is_focused(window) {
            return;
        }
        let mods = convert_modifiers(event.keystroke.modifiers, cx);
        let key = event.keystroke.key.as_str();

        if key == "space" {
            let armed = self.engine.borrow_mut().session.on_space_key_down(mods);
            if armed {
                self.cursor = CursorHint::Grab;
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }

        if mods.secondary && !mods.alt {
            match key {
                "a" if !mods.shift => {
                    cx.stop_propagation();
                    self.dispatch_key_action(CanvasKeyAction::SelectAll, window, cx);
                    return;
                }
                "c" if !mods.shift => {
                    if TextSelection::has_selection(window, cx) {
                        let text = TextSelection::selected_text(window, cx);
                        if !text.is_empty() {
                            cx.write_to_clipboard(ClipboardItem::new_string(text));
                            cx.stop_propagation();
                            return;
                        }
                    }
                    let selected: Vec<NodeId> = self
                        .engine
                        .borrow()
                        .view
                        .selection
                        .nodes
                        .iter()
                        .copied()
                        .collect();
                    if !selected.is_empty() {
                        let copied = self
                            .source
                            .update(cx, |src, _| src.copy_selection(&selected));
                        if copied {
                            cx.stop_propagation();
                            cx.emit(FlowCanvasEvent::ClipboardCopied);
                        }
                    }
                    return;
                }
                "v" if !mods.shift => {
                    let pasted = self.source.update(cx, |src, src_cx| {
                        let res = src.paste_clipboard(CanvasPoint::new(36.0, 36.0));
                        if res
                            .as_ref()
                            .is_some_and(|(n, e)| !n.is_empty() || !e.is_empty())
                        {
                            src_cx.notify();
                        }
                        res
                    });
                    if let Some((nodes, edges)) = pasted
                        && (!nodes.is_empty() || !edges.is_empty())
                    {
                        cx.stop_propagation();
                        if self.captured_button.is_some() {
                            self.cancel_all_gestures(window, cx);
                        }
                        self.finish_clipboard_paste(nodes, edges, cx);
                    }
                    return;
                }
                "d" if !mods.shift => {
                    let selected: Vec<NodeId> = self
                        .engine
                        .borrow()
                        .view
                        .selection
                        .nodes
                        .iter()
                        .copied()
                        .collect();
                    if !selected.is_empty() {
                        let dup = self.source.update(cx, |src, src_cx| {
                            let res =
                                src.duplicate_selection(&selected, CanvasPoint::new(36.0, 36.0));
                            if res
                                .as_ref()
                                .is_some_and(|(n, e)| !n.is_empty() || !e.is_empty())
                            {
                                src_cx.notify();
                            }
                            res
                        });
                        if let Some((nodes, edges)) = dup
                            && (!nodes.is_empty() || !edges.is_empty())
                        {
                            cx.stop_propagation();
                            if self.captured_button.is_some() {
                                self.cancel_all_gestures(window, cx);
                            }
                            self.finish_clipboard_paste(nodes, edges, cx);
                        }
                    }
                    return;
                }
                "z" => {
                    if self.perform_history_step(mods.shift, window, cx) {
                        cx.stop_propagation();
                    }
                    return;
                }
                "y" if !mods.shift => {
                    if self.perform_history_step(true, window, cx) {
                        cx.stop_propagation();
                    }
                    return;
                }
                "0" if !mods.shift => {
                    cx.stop_propagation();
                    let padding = self.engine.borrow().session.bindings().fit_view_padding_px;
                    self.fit_view(padding, Some(ViewportTransition::FAST), window, cx);
                    return;
                }
                "1" if !mods.shift => {
                    cx.stop_propagation();
                    self.reset_zoom(Some(ViewportTransition::FAST), window, cx);
                    return;
                }
                "2" if !mods.shift => {
                    cx.stop_propagation();
                    let padding = self.engine.borrow().session.bindings().fit_view_padding_px;
                    self.fit_selection(padding, Some(ViewportTransition::FAST), window, cx);
                    return;
                }
                "=" | "+" => {
                    cx.stop_propagation();
                    self.zoom_by(1.18, Some(ViewportTransition::FAST), window, cx);
                    return;
                }
                "-" if !mods.shift => {
                    cx.stop_propagation();
                    self.zoom_by(1.0 / 1.18, Some(ViewportTransition::FAST), window, cx);
                    return;
                }
                _ => {}
            }
        }

        let branch_shortcuts = self.engine.borrow().session.bindings().branch_shortcuts;
        let action = match key {
            "escape" => Some(CanvasKeyAction::Escape),
            "f2" if !mods.any() => Some(CanvasKeyAction::EditSelection),
            "delete" | "backspace" => Some(CanvasKeyAction::DeleteSelection),
            "tab" if !mods.control && !mods.meta && !mods.alt => Some(CanvasKeyAction::FocusNext {
                reverse: mods.shift,
            }),
            "left" if mods.alt && !mods.shift && !mods.control && !mods.meta => {
                Some(CanvasKeyAction::NavigateBack)
            }
            "right" if mods.alt && !mods.shift && !mods.control && !mods.meta => {
                Some(CanvasKeyAction::NavigateForward)
            }
            "left" if mods.alt => Some(CanvasKeyAction::Nudge {
                dx: -1,
                dy: 0,
                fast: mods.shift,
            }),
            "right" if mods.alt => Some(CanvasKeyAction::Nudge {
                dx: 1,
                dy: 0,
                fast: mods.shift,
            }),
            "up" if mods.alt => Some(CanvasKeyAction::Nudge {
                dx: 0,
                dy: -1,
                fast: mods.shift,
            }),
            "down" if mods.alt => Some(CanvasKeyAction::Nudge {
                dx: 0,
                dy: 1,
                fast: mods.shift,
            }),
            "left" => Some(CanvasKeyAction::NavigateParent),
            "right" => Some(CanvasKeyAction::NavigateFirstChild),
            "up" => Some(CanvasKeyAction::NavigatePrevSibling),
            "down" => Some(CanvasKeyAction::NavigateNextSibling),
            "f" if branch_shortcuts && !mods.any() => Some(CanvasKeyAction::ToggleCollapse),
            "enter" if branch_shortcuts && mods.shift => Some(CanvasKeyAction::ExitFocus),
            "enter" if branch_shortcuts && !mods.any() => Some(CanvasKeyAction::FocusSubtree),
            _ => None,
        };
        if let Some(action) = action {
            cx.stop_propagation();
            if action == CanvasKeyAction::Escape && TextSelection::has_selection(window, cx) {
                TextSelection::clear(window, cx);
                cx.notify();
                return;
            }
            if action == CanvasKeyAction::Escape && self.active_external_drag.is_some() {
                self.cancel_external_drag(window, cx);
            }
            self.dispatch_key_action(action, window, cx);
        }
    }

    fn handle_key_up(&mut self, event: &KeyUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "space" {
            let mut engine = self.engine.borrow_mut();
            if engine.session.space_held() {
                engine.session.on_space_key_up();
                self.cursor =
                    resolve_cursor(&engine.session, engine.session.controller().cursor_hint());
                cx.notify();
            }
        }
    }

    fn dispatch_key_action(
        &mut self,
        action: CanvasKeyAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            CanvasKeyAction::NavigateBack => {
                return self.navigate_back(Some(ViewportTransition::FAST), window, cx);
            }
            CanvasKeyAction::NavigateForward => {
                return self.navigate_forward(Some(ViewportTransition::FAST), window, cx);
            }
            CanvasKeyAction::ToggleCollapse => {
                let selected = self.engine.borrow().view.selection.nodes.first().copied();
                if let Some(node) = selected {
                    self.toggle_collapse(node, window, cx);
                }
                return;
            }
            _ => {}
        }
        let effects = {
            let mut engine = self.engine.borrow_mut();
            let src = self.source.read(cx);
            let policy = self.effective_policy(src);
            let CanvasEngine { view, session } = &mut *engine;
            session.on_key_action(src, view, action, &policy)
        };
        self.apply_session_effects(effects, window, cx);
    }

    fn finish_clipboard_paste(
        &mut self,
        nodes: Vec<NodeId>,
        edges: Vec<EdgeId>,
        cx: &mut Context<Self>,
    ) {
        let sel_changed = {
            let mut engine = self.engine.borrow_mut();
            let src = self.source.read(cx);
            let policy = self.effective_policy(src);
            engine.sync(src);
            let prev = engine.view.selection.clone();
            let visible_selectable: Vec<NodeId> = nodes
                .iter()
                .copied()
                .filter(|&id| {
                    engine.view.is_node_effectively_visible(id)
                        && src.node(id).is_some_and(|n| policy.node_selectable(&n))
                })
                .collect();
            if !visible_selectable.is_empty() {
                engine.view.selection.nodes.clear();
                engine.view.selection.edges.clear();
                engine.view.selection.nodes.extend(visible_selectable);
            }
            (engine.view.selection != prev).then(|| engine.view.selection.clone())
        };
        cx.emit(FlowCanvasEvent::GraphMutated);
        cx.emit(FlowCanvasEvent::ClipboardPasted { nodes, edges });
        if let Some(selection) = sel_changed {
            cx.emit(FlowCanvasEvent::Engine(CanvasEvent::SelectionChanged {
                selection,
                origin: ChangeOrigin::User,
            }));
        }
        cx.notify();
    }

    fn perform_history_step(
        &mut self,
        redo: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let changed = self.source.update(cx, |src, src_cx| {
            let ok = if redo { src.redo() } else { src.undo() };
            if ok {
                src_cx.notify();
            }
            ok
        });
        if changed {
            if self.captured_button.is_some() {
                self.cancel_all_gestures(window, cx);
            }
            let sel_changed = {
                let mut engine = self.engine.borrow_mut();
                let src = self.source.read(cx);
                let prev = engine.view.selection.clone();
                engine.sync(src);
                (engine.view.selection != prev).then(|| engine.view.selection.clone())
            };
            cx.emit(FlowCanvasEvent::GraphMutated);
            if let Some(selection) = sel_changed {
                cx.emit(FlowCanvasEvent::Engine(CanvasEvent::SelectionChanged {
                    selection,
                    origin: ChangeOrigin::User,
                }));
            }
            cx.notify();
        }
        changed
    }

    fn handle_external_drag_move(
        &mut self,
        event: &DragMoveEvent<ExternalDragPayload>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // GPUI delivers `DragMoveEvent` in capture phase even while the pointer is still inside a
        // sibling pane (e.g. Document Reader). Gate strictly on `event.bounds`.
        if !event.bounds.contains(&event.event.position) {
            self.cancel_external_drag(window, cx);
            return;
        }

        let payload = event.drag(cx).clone();
        let pos = ViewPoint::new(
            (event.event.position.x - event.bounds.origin.x).as_f32(),
            (event.event.position.y - event.bounds.origin.y).as_f32(),
        );
        let vp_size = ViewSize::new(
            event.bounds.size.width.as_f32(),
            event.bounds.size.height.as_f32(),
        );
        let entering = self
            .active_external_drag
            .as_ref()
            .is_none_or(|prev| prev.id != payload.id);
        self.active_external_drag = Some(payload.clone());

        let effects = {
            let mut engine = self.engine.borrow_mut();
            let src = self.source.read(cx);
            let CanvasEngine { view, session } = &mut *engine;
            if entering {
                let _ = session.on_external_drag_enter(src, view, pos, Some(payload.id));
            }
            session.on_external_drag_move(src, view, pos, vp_size)
        };
        self.apply_session_effects(effects, window, cx);
    }

    fn handle_external_drop(
        &mut self,
        payload: &ExternalDragPayload,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mouse_pos = window.mouse_position();
        let bounds = self.viewport_bounds.get();
        if !bounds.contains(&mouse_pos) {
            self.cancel_external_drag(window, cx);
            return;
        }

        let pos = self.local_point(mouse_pos);
        let had_active = self
            .active_external_drag
            .as_ref()
            .is_some_and(|p| p.id == payload.id);
        self.active_external_drag = None;

        let (effects, canvas_pos) = {
            let mut engine = self.engine.borrow_mut();
            let src = self.source.read(cx);
            let CanvasEngine { view, session } = &mut *engine;
            if !had_active {
                let _ = session.on_external_drag_enter(src, view, pos, Some(payload.id.clone()));
            }
            let canvas_pos = pos.to_canvas_point(view.viewport).unwrap_or_default();
            (session.on_external_drag_drop(src, view, pos), canvas_pos)
        };

        // Derive `ExternalDrop` strictly from the authoritative `DropCommitted` emitted by
        // `on_external_drag_drop` at the actual release coordinates.
        let committed = effects.events.iter().find_map(|ev| match ev {
            CanvasEvent::DropCommitted {
                preview,
                external_payload_id: Some(_),
                ..
            } => Some(*preview),
            _ => None,
        });

        self.apply_session_effects(effects, window, cx);
        if let Some(preview) = committed {
            let final_canvas_pos = match preview.intent {
                DropIntent::Canvas { pos: p } => p,
                _ => canvas_pos,
            };
            cx.emit(FlowCanvasEvent::ExternalDrop {
                payload: payload.clone(),
                intent: preview.intent,
                canvas_pos: final_canvas_pos,
            });
        }
    }

    fn pan_viewport_from_minimap(
        &mut self,
        proj: MiniMapProjection,
        pos: ViewPoint,
        vp_size: ViewSize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let canvas_center = proj.minimap_to_canvas(pos);
        let target = {
            let engine = self.engine.borrow();
            let pan = proj.viewport_pan_for_center(canvas_center, engine.view.viewport, vp_size);
            ViewportTransform::new(pan, engine.view.viewport.zoom)
        };
        if let Some(target) = target {
            self.set_or_animate_viewport(target, None, window, cx);
        }
    }
}

impl<S: CanvasDataSource> Render for FlowCanvas<S> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.window_subscriptions.is_empty() {
            let focus = self.focus_handle.clone();
            self.window_subscriptions
                .push(cx.on_blur(&focus, window, |this, window, cx| {
                    this.cancel_all_gestures(window, cx);
                }));
            self.window_subscriptions.push(cx.observe_window_activation(
                window,
                |this, window, cx| {
                    if !window.is_window_active() {
                        this.cancel_all_gestures(window, cx);
                    }
                },
            ));
        }

        // Refresh cursor & tick pump without invoking host `NodeRenderer` during `FlowCanvas`
        // entity lease — rendering happens inside `FlowCanvasViewport::prepaint`.
        let needs_tick = {
            let mut engine = self.engine.borrow_mut();
            engine.session.layout_animator_mut().reduce_motion = cx.reduce_motion();
            let base_cursor = engine.session.controller().cursor_hint();
            self.cursor = resolve_cursor(&engine.session, base_cursor);
            engine.session.needs_tick()
        };
        if needs_tick {
            self.ensure_tick_scheduled(window, cx);
        }

        let viewport_element = FlowCanvasViewport {
            canvas: cx.entity().downgrade(),
            source: self.source.clone(),
            engine: self.engine.clone(),
            policy_override: self.policy_override,
            appearance: self.appearance,
            render_options: self.render_options,
            renderer: self.renderer.clone(),
            edge_label_renderer: self.edge_label_renderer.clone(),
            selection_overlay_renderer: self.selection_overlay_renderer.clone(),
            node_hover_chrome_renderer: self.node_hover_chrome_renderer.clone(),
            edge_hover_action_renderer: self.edge_hover_action_renderer.clone(),
            editing_node: self.editing_node,
            edge_style_resolver: self.edge_style_resolver.clone(),
            minimap_style_resolver: self.minimap_style_resolver.clone(),
            viewport_bounds: self.viewport_bounds.clone(),
            last_layout_plan: self.last_layout_plan.clone(),
            last_presentation: self.last_presentation.clone(),
            edge_anim_scheduled: self.edge_anim_scheduled.clone(),
            edge_anim_phase: self.edge_anim_phase.clone(),
            last_edge_anim_at: self.last_edge_anim_at.clone(),
            focus_before_press: self.focus_before_press.clone(),
            captured_button: self.captured_button,
            minimap_drag: self.minimap_drag,
            has_external_drag: self.active_external_drag.is_some(),
        };

        div()
            .id(self.id.clone())
            .relative()
            .size_full()
            .overflow_hidden()
            .track_focus(&self.focus_handle)
            .cursor(convert_cursor_hint(self.cursor))
            .on_hover(cx.listener(Self::handle_hover))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::handle_mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::handle_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::handle_mouse_down))
            .on_mouse_move(cx.listener(Self::handle_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::handle_mouse_up))
            .on_mouse_up(MouseButton::Middle, cx.listener(Self::handle_mouse_up))
            .on_mouse_up(MouseButton::Right, cx.listener(Self::handle_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::handle_mouse_up_out))
            .on_mouse_up_out(MouseButton::Middle, cx.listener(Self::handle_mouse_up_out))
            .on_mouse_up_out(MouseButton::Right, cx.listener(Self::handle_mouse_up_out))
            .on_scroll(cx.listener(Self::handle_scroll))
            .on_pinch(cx.listener(Self::handle_pinch))
            .on_key_down(cx.listener(Self::handle_key_down))
            .on_key_up(cx.listener(Self::handle_key_up))
            .on_drag_move(cx.listener(Self::handle_external_drag_move))
            .on_drop(cx.listener(Self::handle_external_drop))
            .child(TextSelectionLayer)
            .child(viewport_element)
    }
}

// ---------------------------------------------------------------------------
// Custom Same-Frame Two-Phase GPUI Element
// ---------------------------------------------------------------------------

struct FlowCanvasViewport<S: CanvasDataSource> {
    canvas: WeakEntity<FlowCanvas<S>>,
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
    minimap_style_resolver: Option<MiniMapStyleResolver<S>>,
    viewport_bounds: Rc<Cell<Bounds<Pixels>>>,
    last_layout_plan: Rc<RefCell<RenderLayoutPlan>>,
    last_presentation: Rc<RefCell<InteractionPresentation>>,
    edge_anim_scheduled: Rc<Cell<bool>>,
    edge_anim_phase: Rc<Cell<f32>>,
    last_edge_anim_at: Rc<Cell<Option<Instant>>>,
    focus_before_press: Rc<RefCell<Option<FocusHandle>>>,
    captured_button: Option<PointerButton>,
    minimap_drag: Option<MiniMapProjection>,
    has_external_drag: bool,
}

struct ViewportPrepaintState {
    backdrop_elements: Vec<AnyElement>,
    foreground_elements: Vec<AnyElement>,
    edge_label_elements: Vec<AnyElement>,
    chrome_elements: Vec<AnyElement>,
    edge_plan: EdgePaintPlan,
    layout_plan: RenderLayoutPlan,
    presentation: InteractionPresentation,
}

impl<S: CanvasDataSource> Element for FlowCanvasViewport<S> {
    type RequestLayoutState = ();
    type PrepaintState = ViewportPrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.0).into();
        style.size.height = relative(1.0).into();
        (window.request_layout(style, None, cx), ())
    }

    fn prepaint(
        &mut self,
        _global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.viewport_bounds.set(bounds);
        let vp_size = ViewSize::new(bounds.size.width.as_f32(), bounds.size.height.as_f32());
        if !vp_size.is_positive_finite() {
            return ViewportPrepaintState {
                backdrop_elements: Vec::new(),
                foreground_elements: Vec::new(),
                edge_label_elements: Vec::new(),
                chrome_elements: Vec::new(),
                edge_plan: EdgePaintPlan::default(),
                layout_plan: RenderLayoutPlan::default(),
                presentation: InteractionPresentation::default(),
            };
        }

        // Phase A: sync and plan visible nodes using THIS frame's exact viewport bounds.
        let mut options = self.render_options;
        options.viewport_size = vp_size;
        let (policy, mut presentation, mut layout_plan, selected_count, canvas_claims_primary_drag) = {
            let mut engine = self.engine.borrow_mut();
            let src = self.source.read(cx);
            let policy = self.policy_override.unwrap_or_else(|| src.policy());
            let (pres, plan) = engine.plan_frame(src, &policy, options);
            let sel_count = engine.view.selection.nodes.len();
            let claims_drag = engine.session.should_intercept_canvas_left_down()
                || matches!(engine.session.tool_mode(), ToolMode::Lasso | ToolMode::Cut);
            (policy, pres, plan, sel_count, claims_drag)
        };
        let accent = self.appearance.theme.edge_selected;
        let selection_highlight = Hsla { a: 0.28, ..accent };

        let viewport = layout_plan.viewport;
        let zoom = viewport.zoom;
        let mut measurement_changed = false;
        let mut live_resize_adjusted = false;
        let mut backdrop_elements = Vec::with_capacity(layout_plan.backdrop_nodes.len());
        let mut foreground_elements = Vec::with_capacity(layout_plan.foreground_nodes.len());

        let content_mask = ContentMask { bounds };

        // Evaluate O(1) port compatibility for all ports on visible mounted nodes while a
        // connection wire is active, BEFORE invoking host `NodeRenderer` (zero extra work at rest).
        let port_compat: Rc<FxHashMap<PortId, bool>> = if presentation.connection_preview.is_some()
        {
            let mut map = FxHashMap::default();
            let engine = self.engine.borrow();
            let src = self.source.read(cx);
            let validate = |from: ConnectionEndpoint, to: ConnectionEndpoint, kind: EdgeKind| {
                src.validate_custom_connection(from, to, kind)
            };
            let validator: Option<ConnectionValidator<'_>> = Some(&validate);
            for item in layout_plan
                .backdrop_nodes
                .iter()
                .chain(layout_plan.foreground_nodes.iter())
            {
                src.for_each_node_port(item.id, &mut |port| {
                    if let Some(valid) = engine
                        .session
                        .controller()
                        .port_compatibility(src, port.id, &policy, validator)
                    {
                        map.insert(port.id, valid);
                    }
                });
            }
            Rc::new(map)
        } else {
            Rc::new(FxHashMap::default())
        };
        let active_connection = presentation.connection_preview.clone();

        // Measure and prepaint every mounted node completely independently of screen offset so
        // panning can never alter Auto-width wrapping or canonical sizes, and non-zero node
        // origins align with edges on the exact same frame.
        let mut process_node =
            |item: &mut NodeLayoutItem,
             is_measure_only: bool,
             out_elements: Option<&mut Vec<AnyElement>>,
             presentation: &mut InteractionPresentation| {
                let drop_intent = presentation
                    .drop_preview
                    .filter(|p| p.target_node == Some(item.id))
                    .map(|p| p.intent);
                let port_recorder = PortRecorder::new();
                let render_ctx = NodeRenderContext::new(
                    *item,
                    viewport,
                    selected_count,
                    presentation.dragging_nodes.contains(&item.id),
                    drop_intent,
                    active_connection.clone(),
                    port_compat.clone(),
                    port_recorder.clone(),
                    selection_highlight,
                    canvas_claims_primary_drag,
                    self.editing_node == Some(item.id),
                );

                // Invoke host `NodeRenderer` while neither `FlowCanvas` nor `engine` is borrowed!
                let content = (self.renderer)(&self.source, &render_ctx, window, cx);
                let mut wrapper =
                    apply_node_sizing_for_layout(div().id(node_element_id(item.id)), *item, zoom)
                        .child(content)
                        .into_any_element();

                let avail = node_available_space(*item, zoom);
                let measured_px = wrapper.layout_as_root(avail, window, cx);
                let measured_canvas = if zoom.is_finite() && zoom > 0.0 {
                    CanvasSize::new(
                        measured_px.width.as_f32() / zoom,
                        measured_px.height.as_f32() / zoom,
                    )
                } else {
                    CanvasSize::default()
                };

                let effective_canvas_size = if measured_canvas.is_positive_finite()
                    && (item.accepts_canonical_measurement() || item.resizing)
                {
                    item.sizing.resolve(Some(measured_canvas), item.known_size)
                } else {
                    item.known_size
                };

                let actual_top_left = viewport
                    .screen_point_for_canvas(CanvasPoint::new(
                        item.pos.x - effective_canvas_size.width * item.origin.0,
                        item.pos.y - effective_canvas_size.height * item.origin.1,
                    ))
                    .unwrap_or(item.screen_top_left);

                item.screen_top_left = actual_top_left;
                item.screen_size = ViewSize::new(
                    effective_canvas_size.width * zoom,
                    effective_canvas_size.height * zoom,
                );
                if item.resizing
                    && effective_canvas_size.is_positive_finite()
                    && let Some(ref mut resize_prev) = presentation.resizing_node
                    && resize_prev.node == item.id
                {
                    let new_origin = CanvasPoint::new(
                        item.pos.x - effective_canvas_size.width * item.origin.0,
                        item.pos.y - effective_canvas_size.height * item.origin.1,
                    );
                    let new_rect = CanvasRect::new(new_origin, effective_canvas_size);
                    if new_rect != resize_prev.rect {
                        resize_prev.rect = new_rect;
                        live_resize_adjusted = true;
                    }
                }

                let node_origin_px = point(
                    bounds.origin.x + px(actual_top_left.x),
                    bounds.origin.y + px(actual_top_left.y),
                );
                window.with_content_mask(Some(content_mask), |window| {
                    wrapper.prepaint_at(node_origin_px, window, cx);
                });

                // Flush post-layout canonical size + any tracked port bounds before Phase B!
                if zoom.is_finite() && zoom > 0.0 && measured_canvas.is_positive_finite() {
                    let recorded_ports = port_recorder.take();
                    let measured_ports: Vec<MeasuredPort> = recorded_ports
                        .into_iter()
                        .filter_map(|(pid, side, pb)| {
                            let lx = (pb.origin.x - node_origin_px.x).as_f32() / zoom;
                            let ly = (pb.origin.y - node_origin_px.y).as_f32() / zoom;
                            let lw = (pb.size.width.as_f32() / zoom).max(1.0);
                            let lh = (pb.size.height.as_f32() / zoom).max(1.0);
                            let rect_in_node =
                                CanvasRect::new(CanvasPoint::new(lx, ly), CanvasSize::new(lw, lh));
                            rect_in_node.is_positive_finite().then_some(MeasuredPort {
                                id: pid,
                                side,
                                rect_in_node,
                            })
                        })
                        .collect();
                    let ports_arg =
                        (!measured_ports.is_empty()).then_some(measured_ports.as_slice());
                    let kind = if item.accepts_canonical_measurement() {
                        MeasurementKind::Canonical
                    } else {
                        MeasurementKind::PresentationOnly
                    };
                    let mut engine = self.engine.borrow_mut();
                    let src = self.source.read(cx);
                    if engine.view.set_node_geometry(
                        src,
                        item.id,
                        CanvasRect::new(item.canonical_pos, measured_canvas),
                        ports_arg,
                        kind,
                    ) {
                        measurement_changed = true;
                    }
                }

                if !is_measure_only && let Some(out) = out_elements {
                    out.push(wrapper);
                }
            };

        for item in &mut layout_plan.backdrop_nodes {
            process_node(item, false, Some(&mut backdrop_elements), &mut presentation);
        }
        for item in &mut layout_plan.foreground_nodes {
            process_node(
                item,
                false,
                Some(&mut foreground_elements),
                &mut presentation,
            );
        }
        for item in &mut layout_plan.measure_only_nodes {
            process_node(item, true, None, &mut presentation);
        }

        // Phase B: build post-flush edge routes, handles, connection preview, drop preview, and
        // edge label positions so overlays and hit-testing match this frame's measurements exactly.
        let (post_presentation, post_layout_plan, edge_plan) = {
            let mut engine = self.engine.borrow_mut();
            let src = self.source.read(cx);
            let mut post_pres = if measurement_changed {
                engine.session.presentation(src, &engine.view)
            } else {
                presentation.clone()
            };
            if live_resize_adjusted {
                post_pres.resizing_node = presentation.resizing_node;
            }
            let post_plan = if measurement_changed || live_resize_adjusted {
                engine
                    .view
                    .build_render_layout_plan(src, &post_pres, &policy, options)
            } else {
                layout_plan
            };
            let edge_plan = engine.plan_edges_from_layout(src, vp_size, &post_pres, &post_plan);
            (post_pres, post_plan, edge_plan)
        };

        // Mount & prepaint visible edge label pills centered on post-flush label anchors.
        let mut edge_label_elements = Vec::with_capacity(post_layout_plan.edge_labels.len());
        for label_item in &post_layout_plan.edge_labels {
            let label_text = self
                .source
                .read(cx)
                .edge(label_item.edge)
                .and_then(|e| e.label.map(|c| c.into_owned()));

            let mut label_el = if let Some(custom) = &self.edge_label_renderer {
                let ctx = EdgeLabelRenderContext {
                    item: *label_item,
                    label: label_text,
                    zoom,
                };
                custom(&self.source, &ctx, window, cx)
            } else if (post_layout_plan.lod != jellyflow::NodeLod::Overview
                || label_item.selected
                || label_item.hovered)
                && let Some(text) = label_text.filter(|t| !t.is_empty())
            {
                render_default_edge_label(text, *label_item, &self.appearance, zoom)
            } else {
                continue;
            };

            let measured_label = label_el.layout_as_root(
                size(AvailableSpace::MaxContent, AvailableSpace::MaxContent),
                window,
                cx,
            );
            let label_origin = point(
                bounds.origin.x + px(label_item.screen_pos.x) - measured_label.width * 0.5,
                bounds.origin.y + px(label_item.screen_pos.y) - measured_label.height * 0.5,
            );
            window.with_content_mask(Some(content_mask), |window| {
                label_el.prepaint_at(label_origin, window, cx);
            });
            edge_label_elements.push(label_el);
        }

        let chrome_elements = self.prepaint_screen_chrome(
            &post_layout_plan,
            &post_presentation,
            content_mask,
            window,
            cx,
        );
        *self.last_layout_plan.borrow_mut() = post_layout_plan.clone();
        *self.last_presentation.borrow_mut() = post_presentation.clone();

        if measurement_changed {
            let weak = self.canvas.clone();
            window.on_next_frame(move |_, cx| {
                let _ = weak.update(cx, |_, cx| {
                    cx.emit(FlowCanvasEvent::GeometryMeasured);
                    cx.notify();
                });
            });
        }

        ViewportPrepaintState {
            backdrop_elements,
            foreground_elements,
            edge_label_elements,
            chrome_elements,
            edge_plan,
            layout_plan: post_layout_plan,
            presentation: post_presentation,
        }
    }

    fn paint(
        &mut self,
        _global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        state: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        // Pre-resolve custom per-edge and live-wire styles BEFORE taking any `self.engine` borrow
        // so host `EdgeStyleResolver` callbacks can freely inspect the canvas without `RefCell`
        // re-entrancy panics.
        let mut resolved_edge_styles: FxHashMap<EdgeId, EdgeStyle> = FxHashMap::default();
        let mut resolved_preview_style: Option<EdgeStyle> = None;
        if let Some(resolver) = &self.edge_style_resolver {
            for item in state
                .edge_plan
                .resting_edges
                .iter()
                .chain(state.edge_plan.elevated_edges.iter())
            {
                let marked_for_cut = state.presentation.cut_edges.contains(&item.edge);
                let splice_target = state
                    .presentation
                    .drop_preview
                    .is_some_and(|p| p.target_edge == Some(item.edge));
                let style = resolver(
                    &self.source,
                    &EdgeStyleTarget::Edge {
                        edge: item.edge,
                        kind: item.kind,
                        selected: item.selected,
                        hovered: item.hovered,
                        proxied: item.proxied,
                        marked_for_cut,
                        splice_target,
                        emphasis: item.emphasis,
                    },
                    cx,
                );
                resolved_edge_styles.insert(item.edge, style);
            }
            if let Some(conn) = &state.presentation.connection_preview {
                resolved_preview_style = Some(resolver(
                    &self.source,
                    &EdgeStyleTarget::ConnectionPreview(conn.clone()),
                    cx,
                ));
            }
        }

        // Pre-resolve optional semantic minimap node colors BEFORE taking any paint-phase borrow
        // on `self.engine`, guaranteeing zero re-entrancy panics.
        let mut resolved_minimap_styles: FxHashMap<NodeId, MiniMapNodeStyle> = FxHashMap::default();
        if let Some(resolver) = &self.minimap_style_resolver
            && self.appearance.minimap != MiniMapPlacement::Hidden
        {
            let minimap_targets: Vec<MiniMapNodeTarget> = {
                let engine = self.engine.borrow();
                let src = self.source.read(cx);
                let emphasis_reach = engine.view.resolve_emphasis(src);
                engine
                    .view
                    .draw_order
                    .iter()
                    .copied()
                    .filter(|&id| engine.view.is_node_effectively_visible(id))
                    .filter_map(|id| {
                        let node = src.node(id)?;
                        Some(MiniMapNodeTarget {
                            node: id,
                            selected: engine.view.selection.nodes.contains(&id),
                            is_container: node.z_index < 0 || node.is_container,
                            emphasis: emphasis_reach
                                .as_ref()
                                .map_or(NodeEmphasis::Normal, |r| r.node_emphasis(id)),
                        })
                    })
                    .collect()
            };
            for target in &minimap_targets {
                let style = resolver(&self.source, target, cx);
                resolved_minimap_styles.insert(target.node, style);
            }
        }

        // Render stack clipped to the canvas viewport: 0A Grid -> 0B Backdrop containers
        // -> 0C Phase B Edges -> 1 Foreground cards -> 2A Edge labels -> 2B Overlays & MiniMap
        // -> 2C Screen-space chrome.
        let content_mask = ContentMask { bounds };
        let mut any_visible_animated = false;
        window.with_content_mask(Some(content_mask), |window| {
            // Layer 0A: Background & Grid.
            {
                let engine = self.engine.borrow();
                paint_background_and_grid(bounds, engine.view.viewport, &self.appearance, window);
            }

            // Layer 0B: Backdrop containers (z_index < 0).
            for el in &mut state.backdrop_elements {
                el.paint(window, cx);
            }

            // Layer 0C: Phase B Edges (above containers, beneath foreground cards).
            let edges_animated = {
                let engine = self.engine.borrow();
                paint_edges(
                    bounds,
                    &engine.view,
                    &state.edge_plan,
                    &state.presentation,
                    &self.appearance,
                    &resolved_edge_styles,
                    self.edge_anim_phase.get(),
                    window,
                )
            };
            any_visible_animated |= edges_animated;

            // Layer 1: Foreground cards (z_index >= 0).
            for el in &mut state.foreground_elements {
                el.paint(window, cx);
            }

            // Layer 2A: Post-flush edge label pills.
            for el in &mut state.edge_label_elements {
                el.paint(window, cx);
            }

            // Layer 2B: Interactive chrome, drop previews, handles, and minimap.
            let preview_animated = {
                let engine = self.engine.borrow();
                let src = self.source.read(cx);
                paint_overlays(
                    bounds,
                    src,
                    &engine.view,
                    &state.layout_plan,
                    &state.presentation,
                    &self.appearance,
                    resolved_preview_style,
                    &resolved_minimap_styles,
                    self.edge_anim_phase.get(),
                    self.minimap_drag,
                    window,
                )
            };
            any_visible_animated |= preview_animated;

            // Layer 2C: Host chrome using the post-flush screen-space anchors.
            for el in &mut state.chrome_elements {
                el.paint(window, cx);
            }
        });

        // Paint-driven single-shot decorative flow animation pump:
        // Only schedules ONE next-frame redraw when an animated edge or preview actually intersected
        // the painted viewport AND OS `reduce_motion` is off. If the canvas is detached/hidden (e.g.
        // inactive tab), `paint` stops running and zero frames are scheduled!
        if any_visible_animated && !cx.reduce_motion() {
            if !self.edge_anim_scheduled.replace(true) {
                if self.last_edge_anim_at.get().is_none() {
                    self.last_edge_anim_at.set(Some(Instant::now()));
                }
                let weak = self.canvas.clone();
                let scheduled = self.edge_anim_scheduled.clone();
                let phase = self.edge_anim_phase.clone();
                let last_at = self.last_edge_anim_at.clone();
                window.on_next_frame(move |_window, cx| {
                    scheduled.set(false);
                    if cx.reduce_motion() {
                        last_at.set(None);
                        return;
                    }
                    let now = Instant::now();
                    let dt = last_at
                        .get()
                        .map_or(1.0 / 60.0, |prev| {
                            now.saturating_duration_since(prev).as_secs_f32()
                        })
                        .clamp(0.001, 0.05);
                    last_at.set(Some(now));
                    phase.set((phase.get() + dt).rem_euclid(10_000.0));
                    let _ = weak.update(cx, |_, cx| cx.notify());
                });
            }
        } else {
            self.last_edge_anim_at.set(None);
        }

        // Capture-phase focus snapshot so embedded focusable children inside cards are never
        // hijacked by parent mouse-down focus calls.
        let focus_before_press = self.focus_before_press.clone();
        window.on_mouse_event(move |_ev: &MouseDownEvent, phase, window, cx| {
            if phase.capture() {
                *focus_before_press.borrow_mut() = window.focused(cx);
            }
        });

        // True pointer capture across sibling panes for active button gestures and minimap drags.
        if self.captured_button.is_some() || self.minimap_drag.is_some() {
            let captured = self.captured_button.or(Some(PointerButton::Left));
            let weak_move = self.canvas.clone();
            window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                if phase.capture() && !bounds.contains(&ev.position) {
                    let _ = weak_move.update(cx, |this, cx| {
                        this.handle_mouse_move(ev, window, cx);
                    });
                }
            });

            let weak_up = self.canvas.clone();
            window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, cx| {
                if phase.capture()
                    && !bounds.contains(&ev.position)
                    && captured == Some(convert_mouse_button(ev.button))
                {
                    let _ = weak_up.update(cx, |this, cx| {
                        this.handle_mouse_up(ev, window, cx);
                    });
                }
            });
        }

        // External drag safety net: if the user releases in a sibling pane or exits the window,
        // clear the preview and stop edge auto-pan immediately.
        if self.has_external_drag {
            if !cx.has_active_drag() {
                let weak = self.canvas.clone();
                window.on_next_frame(move |window, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.cancel_external_drag(window, cx);
                    });
                });
            } else {
                let weak_up = self.canvas.clone();
                window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, cx| {
                    if phase.capture() && !bounds.contains(&ev.position) {
                        let _ = weak_up.update(cx, |this, cx| {
                            this.cancel_external_drag(window, cx);
                        });
                    }
                });
                let weak_exit = self.canvas.clone();
                window.on_mouse_event(move |_ev: &MouseExitEvent, phase, window, cx| {
                    if phase.capture() {
                        let _ = weak_exit.update(cx, |this, cx| {
                            this.cancel_external_drag(window, cx);
                        });
                    }
                });
            }
        }
    }
}

impl<S: CanvasDataSource> FlowCanvasViewport<S> {
    fn prepaint_screen_chrome(
        &self,
        plan: &RenderLayoutPlan,
        presentation: &InteractionPresentation,
        mask: ContentMask<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<AnyElement> {
        let mut elements = Vec::new();
        if self.minimap_drag.is_some() || presentation.has_active_gesture() {
            return elements;
        }
        let zoom = plan.viewport.zoom;
        let view_rect = ViewRect::new(ViewPoint::default(), plan.viewport_size);
        if let Some(render) = &self.node_hover_chrome_renderer
            && let Some(item) = plan
                .foreground_nodes
                .iter()
                .chain(&plan.backdrop_nodes)
                .find(|item| item.hovered && item.screen_rect().intersects(view_rect))
        {
            let context = NodeHoverChromeContext { item: *item, zoom };
            let rect = item.screen_rect();
            elements.push(prepaint_chrome(
                render(&self.source, &context, window, cx),
                mask,
                |size| {
                    point(
                        px(rect.origin.x + rect.size.width) - size.width,
                        px(rect.origin.y),
                    )
                },
                window,
                cx,
            ));
        }
        if let Some(render) = &self.edge_hover_action_renderer
            && let Some((edge, screen_pos)) = plan.hovered_edge_midpoint
        {
            let context = EdgeHoverActionContext {
                edge,
                screen_pos,
                zoom,
            };
            elements.push(prepaint_chrome(
                render(&self.source, &context, window, cx),
                mask,
                |size| {
                    point(
                        px(screen_pos.x) - size.width * 0.5,
                        px(screen_pos.y) - size.height * 0.5,
                    )
                },
                window,
                cx,
            ));
        }
        if let Some(render) = &self.selection_overlay_renderer
            && let Some(bounds) = plan.selection_screen_bounds
        {
            let selected_nodes = self
                .engine
                .borrow()
                .view
                .selection
                .nodes
                .iter()
                .copied()
                .collect();
            let context = SelectionOverlayContext {
                bounds,
                selected_nodes,
                zoom,
            };
            elements.push(prepaint_chrome(
                render(&self.source, &context, window, cx),
                mask,
                |size| {
                    point(
                        px(bounds.origin.x + bounds.size.width * 0.5) - size.width * 0.5,
                        px(bounds.origin.y) - size.height,
                    )
                },
                window,
                cx,
            ));
        }
        elements
    }
}

fn prepaint_chrome(
    content: AnyElement,
    mask: ContentMask<Pixels>,
    placement: impl FnOnce(Size<Pixels>) -> Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let bounds = mask.bounds;
    let mut element = div()
        .max_w(bounds.size.width)
        .max_h(bounds.size.height)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_move(|event, _, cx| {
            // Keep the hover target alive while an idle pointer is inside its chrome.
            if event.pressed_button.is_none() {
                cx.stop_propagation();
            }
        })
        .child(content)
        .into_any_element();
    let measured = element.layout_as_root(
        size(AvailableSpace::MaxContent, AvailableSpace::MaxContent),
        window,
        cx,
    );
    let desired = placement(measured);
    let clamp =
        |offset: Pixels, extent: Pixels, element: Pixels| offset.min(extent - element).max(px(0.0));
    let origin = point(
        bounds.origin.x + clamp(desired.x, bounds.size.width, measured.width),
        bounds.origin.y + clamp(desired.y, bounds.size.height, measured.height),
    );
    window.with_content_mask(Some(mask), |window| element.prepaint_at(origin, window, cx));
    element
}

fn render_default_edge_label(
    text: String,
    item: jellyflow::EdgeLabelItem,
    appearance: &CanvasAppearance,
    zoom: f32,
) -> AnyElement {
    let theme = &appearance.theme;
    let border = if item.selected {
        theme.edge_selected
    } else if item.hovered {
        theme.edge_hover
    } else if item.proxied {
        theme.edge_proxied
    } else {
        theme.edge_label_border
    };
    let font_px = (10.5 * zoom.clamp(0.65, 1.35)).max(8.0);
    let pad_x = (6.5 * zoom.clamp(0.65, 1.35)).max(4.0);
    let pad_y = (2.0 * zoom.clamp(0.65, 1.35)).max(1.5);

    div()
        .px(px(pad_x))
        .py(px(pad_y))
        .rounded(px(99.0))
        .bg(theme.edge_label_bg)
        .border_1()
        .border_color(border)
        .opacity(
            if item.emphasis == NodeEmphasis::Dimmed && !item.selected && !item.hovered {
                0.28
            } else {
                1.0
            },
        )
        .text_size(px(font_px))
        .text_color(theme.edge_label_text)
        .whitespace_nowrap()
        .child(text)
        .into_any_element()
}

fn node_element_id(id: NodeId) -> ElementId {
    ElementId::Name(SharedString::from(format!("jf-node-{id}")))
}

fn node_available_space(item: NodeLayoutItem, zoom: f32) -> Size<AvailableSpace> {
    let axis_space = |axis: AxisSize| match axis {
        AxisSize::Fixed { value } => AvailableSpace::Definite(px((value * zoom).max(1.0))),
        AxisSize::Range { .. } | AxisSize::Auto => AvailableSpace::MaxContent,
    };
    if item.resizing {
        size(
            axis_space(item.sizing.width),
            axis_space(item.sizing.height),
        )
    } else if let Some(explicit) = item.explicit_size {
        size(
            AvailableSpace::Definite(px((explicit.width * zoom).max(1.0))),
            AvailableSpace::Definite(px((explicit.height * zoom).max(1.0))),
        )
    } else {
        size(
            axis_space(item.sizing.width),
            axis_space(item.sizing.height),
        )
    }
}

fn apply_node_sizing_for_layout(
    el: Stateful<gpui_kit::Div>,
    item: NodeLayoutItem,
    zoom: f32,
) -> Stateful<gpui_kit::Div> {
    if !item.resizing
        && let Some(explicit) = item.explicit_size
    {
        return el
            .w(px((explicit.width * zoom).max(1.0)))
            .h(px((explicit.height * zoom).max(1.0)));
    }
    let el = match item.sizing.width {
        AxisSize::Fixed { value } => el.w(px((value * zoom).max(1.0))),
        AxisSize::Range { min, max } => el
            .when_some(min, |d, v| d.min_w(px((v * zoom).max(1.0))))
            .when_some(max, |d, v| d.max_w(px((v * zoom).max(1.0)))),
        AxisSize::Auto => el,
    };
    match item.sizing.height {
        AxisSize::Fixed { value } => el.h(px((value * zoom).max(1.0))),
        AxisSize::Range { min, max } => el
            .when_some(min, |d, v| d.min_h(px((v * zoom).max(1.0))))
            .when_some(max, |d, v| d.max_h(px((v * zoom).max(1.0)))),
        AxisSize::Auto => el,
    }
}

fn normalize_zoom_bounds(min_zoom: f32, max_zoom: f32) -> (f32, f32) {
    let a = if min_zoom.is_finite() && min_zoom > 0.0 {
        min_zoom
    } else {
        0.1
    };
    let b = if max_zoom.is_finite() && max_zoom > 0.0 {
        max_zoom
    } else {
        4.0
    };
    if a <= b { (a, b) } else { (b, a) }
}

fn resolve_cursor(session: &CanvasInputSession, base: CursorHint) -> CursorHint {
    if session.captured_button().is_none() && base == CursorHint::Default {
        if session.should_intercept_canvas_left_down() {
            return CursorHint::Grab;
        }
        if matches!(session.tool_mode(), ToolMode::Cut | ToolMode::Lasso) {
            return CursorHint::Crosshair;
        }
    }
    base
}

fn rect_contains_view_point(rect: jellyflow::ViewRect, pt: ViewPoint) -> bool {
    pt.x >= rect.origin.x
        && pt.x <= rect.origin.x + rect.size.width
        && pt.y >= rect.origin.y
        && pt.y <= rect.origin.y + rect.size.height
}

fn convert_mouse_button(button: MouseButton) -> PointerButton {
    match button {
        MouseButton::Left => PointerButton::Left,
        MouseButton::Middle => PointerButton::Middle,
        MouseButton::Right | MouseButton::Navigate(_) => PointerButton::Right,
    }
}

fn pointer_to_mouse_button(button: PointerButton) -> MouseButton {
    match button {
        PointerButton::Left => MouseButton::Left,
        PointerButton::Middle => MouseButton::Middle,
        PointerButton::Right => MouseButton::Right,
    }
}

fn convert_modifiers(m: Modifiers, cx: &App) -> ModifiersState {
    ModifiersState {
        shift: m.shift,
        alt: m.alt,
        control: m.control,
        meta: m.platform,
        secondary: m.secondary(cx),
    }
}

fn convert_cursor_hint(hint: CursorHint) -> CursorStyle {
    match hint {
        CursorHint::Default => CursorStyle::Arrow,
        CursorHint::Pointer => CursorStyle::PointingHand,
        CursorHint::Grab => CursorStyle::OpenHand,
        CursorHint::Grabbing => CursorStyle::ClosedHand,
        CursorHint::Move => CursorStyle::ClosedHand,
        CursorHint::Crosshair => CursorStyle::Crosshair,
        CursorHint::ResizeNs => CursorStyle::ResizeUpDown,
        CursorHint::ResizeEw => CursorStyle::ResizeLeftRight,
        CursorHint::ResizeNwse => CursorStyle::ResizeUpLeftDownRight,
        CursorHint::ResizeNesw => CursorStyle::ResizeUpRightDownLeft,
        CursorHint::NotAllowed => CursorStyle::OperationNotAllowed,
    }
}
