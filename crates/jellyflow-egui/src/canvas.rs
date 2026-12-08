use egui::{
    Align2, Area, Color32, Event, FontId, Id, Key, Order, PointerButton as EguiPointerButton, Pos2,
    Rect, Response, Role, Sense, Shape, Stroke, StrokeKind, Ui, UiBuilder, Vec2, WidgetInfo, pos2,
    vec2,
};
use jellyflow::{
    AxisSize, CanvasEngine, CanvasEvent, CanvasHitTarget, CanvasPoint, CanvasRect, CanvasSize,
    ChangeBatch, ConnectionEndpoint, ContextMenuRequest, CursorHint, DropIntent, EdgeId, EdgeKind,
    EmphasisMode, GraphChange, GraphCommandTarget, GraphSource, InputPreset, InteractionConfig,
    MeasurementKind, MiniMapProjection, NodeId, NodeLayoutItem, PointerButton,
    PointerCaptureEffect, PortId, RenderLayoutOptions, RenderLayoutPlan, SelectionMode,
    SessionEffects, ToolMode, ViewDelta, ViewPoint, ViewSize, ViewportBookmark, ViewportTransform,
    ViewportTransition, WireDrop,
};
use rustc_hash::FxHashMap;

use crate::input::{self, CanvasKeyInput, HostShortcut};
use crate::node::{
    EdgeHoverActionContext, EdgeLabelContext, FlowCanvasCallbacks, NodeHoverChromeContext,
    NodeRenderContext, ScreenOverlay, SelectionOverlayContext,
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

/// Authoritative semantic drop emitted when an external drag payload is released over the canvas.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct ExternalDrop {
    pub payload: ExternalDragPayload,
    pub intent: DropIntent,
    pub canvas_pos: CanvasPoint,
}

/// Result emitted by [`FlowCanvasState::show`] for one immediate-mode frame.
#[derive(Debug)]
#[non_exhaustive]
pub struct FlowCanvasResponse {
    pub response: Response,
    pub events: Vec<CanvasEvent>,
    pub context_menu: Option<ContextMenuRequest>,
    pub dropped_wire: Option<WireDrop>,
    pub external_drop: Option<ExternalDrop>,
    pub changed: bool,
    pub animated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum ActiveCapture {
    Canvas(PointerButton),
    /// Frozen minimap world-to-panel projection captured at drag start so dragging near world
    /// edges never jitters or drifts.
    MiniMap(MiniMapProjection),
}

/// Persistent view, interaction, and animation state for an egui Jellyflow canvas.
pub struct FlowCanvasState {
    pub engine: CanvasEngine,
    pub appearance: CanvasAppearance,
    pub render_options: RenderLayoutOptions,
    pub reduce_motion: bool,
    editing_node: Option<NodeId>,
    active_external_drag: Option<ExternalDragPayload>,
    capture: Option<ActiveCapture>,
    last_layout_plan: RenderLayoutPlan,
    last_nodrag_rects: Vec<Rect>,
    last_nodrag_ids: Vec<Id>,
    last_measured_doc: Option<(jellyflow::GraphId, u64, u64)>,
    last_viewport_rect: Option<Rect>,
    last_time: Option<f64>,
    last_click: Option<(f64, Pos2)>,
    pending_double_click: Option<Pos2>,
    cursor: CursorHint,
    focused: bool,
    multi_touch_active: bool,
    paste_count: u32,
}

impl Default for FlowCanvasState {
    fn default() -> Self {
        Self::new(InteractionConfig::default())
    }
}

impl FlowCanvasState {
    #[must_use]
    pub fn new(config: InteractionConfig) -> Self {
        Self {
            engine: CanvasEngine::new(config),
            appearance: CanvasAppearance::default(),
            render_options: RenderLayoutOptions::default(),
            reduce_motion: false,
            editing_node: None,
            active_external_drag: None,
            capture: None,
            last_layout_plan: RenderLayoutPlan::default(),
            last_nodrag_rects: Vec::new(),
            last_nodrag_ids: Vec::new(),
            last_measured_doc: None,
            last_viewport_rect: None,
            last_time: None,
            last_click: None,
            pending_double_click: None,
            cursor: CursorHint::Default,
            focused: false,
            multi_touch_active: false,
            paste_count: 0,
        }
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
    pub fn with_preset(mut self, preset: InputPreset) -> Self {
        self.engine.session.set_preset(preset);
        self
    }

    #[must_use]
    pub fn with_interaction_config(mut self, config: InteractionConfig) -> Self {
        self.engine.session.set_interaction_config(config);
        self
    }

    #[must_use]
    pub fn with_context_menu(mut self, enabled: bool) -> Self {
        self.engine.session.set_context_menu_enabled(enabled);
        self
    }

    #[must_use]
    pub fn with_tool_mode(mut self, mode: ToolMode) -> Self {
        self.engine.session.set_tool_mode(mode);
        self
    }

    /// Configures a mindmap / spatial knowledge studio preset (`Dify` pan/zoom, semantic LOD,
    /// context menus, branch shortcuts).
    #[must_use]
    pub fn with_mindmap_preset(mut self) -> Self {
        self.engine.session.set_preset(InputPreset::Dify);
        self.engine
            .session
            .set_interaction_config(InteractionConfig::mindmap());
        self.engine.session.set_context_menu_enabled(true);
        self.render_options =
            RenderLayoutOptions::default().with_lod_thresholds(Some(0.45), Some(0.24));
        self
    }

    /// Configures a shader-graph / node-editor preset (`Blueprint` right-pan, wheel zoom, knife
    /// cut, semantic LOD, context menus, branch shortcuts disabled).
    #[must_use]
    pub fn with_shader_graph_preset(mut self) -> Self {
        self.engine.session.set_preset(InputPreset::Blueprint);
        self.engine
            .session
            .set_interaction_config(InteractionConfig::shader_graph());
        self.engine.session.set_context_menu_enabled(true);
        self.render_options =
            RenderLayoutOptions::default().with_lod_thresholds(Some(0.48), Some(0.24));
        self
    }

    /// Configures a workflow / automation editor preset (`Dify` trackpad pan, semantic LOD).
    #[must_use]
    pub fn with_workflow_preset(mut self) -> Self {
        self.engine.session.set_preset(InputPreset::Dify);
        self.engine
            .session
            .set_interaction_config(InteractionConfig::workflow());
        self.engine.session.set_context_menu_enabled(true);
        self.render_options =
            RenderLayoutOptions::default().with_lod_thresholds(Some(0.45), Some(0.22));
        self
    }

    pub fn set_tool_mode(&mut self, mode: ToolMode) {
        self.engine.session.set_tool_mode(mode);
    }

    #[must_use]
    pub fn tool_mode(&self) -> ToolMode {
        self.engine.session.tool_mode()
    }

    pub fn set_emphasis_mode(&mut self, mode: EmphasisMode) -> bool {
        self.engine.view.set_emphasis_mode(mode)
    }

    #[must_use]
    pub fn editing_node(&self) -> Option<NodeId> {
        self.editing_node
    }

    /// Enters inline edit mode on `node`, pausing canvas single-key shortcuts until [`Self::end_edit`].
    pub fn begin_edit(&mut self, node: NodeId) {
        self.editing_node = Some(node);
    }

    /// Exits inline edit mode and restores canvas keyboard shortcut handling.
    pub fn end_edit(&mut self) {
        self.editing_node = None;
    }

    /// Starts an external drag-and-drop operation (e.g. dragging an item from a side palette or
    /// toolbar onto the canvas). While active, the canvas displays live drop-zone & edge-splice
    /// previews and emits [`FlowCanvasResponse::external_drop`] upon primary button release.
    pub fn begin_external_drag(&mut self, payload: ExternalDragPayload) {
        self.editing_node = None;
        self.active_external_drag = Some(payload);
    }

    /// Cancels any active external drag operation without emitting a drop.
    pub fn cancel_external_drag(&mut self) {
        if self.active_external_drag.take().is_some() {
            let _ = self.engine.session.on_external_drag_cancel();
        }
    }

    #[must_use]
    pub fn active_external_drag(&self) -> Option<&ExternalDragPayload> {
        self.active_external_drag.as_ref()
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
        self.engine.set_reduce_motion(self.reduce_motion);
        let _ = self.engine.navigate_to(target, transition);
    }

    pub fn navigate_back(&mut self, transition: Option<ViewportTransition>) -> bool {
        self.engine.set_reduce_motion(self.reduce_motion);
        self.engine.navigate_back(transition)
    }

    pub fn navigate_forward(&mut self, transition: Option<ViewportTransition>) -> bool {
        self.engine.set_reduce_motion(self.reduce_motion);
        self.engine.navigate_forward(transition)
    }

    #[must_use]
    pub fn capture_bookmark(&self, name: impl Into<String>) -> ViewportBookmark {
        self.engine.capture_bookmark(name)
    }

    pub fn restore_bookmark<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        bookmark: &ViewportBookmark,
        transition: Option<ViewportTransition>,
    ) {
        self.engine.set_reduce_motion(self.reduce_motion);
        self.engine.restore_bookmark(source, bookmark, transition);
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
        self.engine.set_reduce_motion(self.reduce_motion);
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
        self.engine.set_reduce_motion(self.reduce_motion);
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
        self.engine.set_reduce_motion(self.reduce_motion);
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
        self.engine.set_reduce_motion(self.reduce_motion);
        let changed = self.engine.set_view_collapsed(source, node, collapsed);
        if changed {
            self.prune_editing_node(source);
        }
        changed
    }

    pub fn toggle_view_collapsed<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        node: NodeId,
    ) -> bool {
        self.engine.set_reduce_motion(self.reduce_motion);
        let changed = self.engine.toggle_view_collapsed(source, node);
        if changed {
            self.prune_editing_node(source);
        }
        changed
    }

    pub fn set_focus_root<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        root: Option<NodeId>,
    ) -> bool {
        let changed = self.engine.set_focus_root(source, root);
        if changed {
            self.prune_editing_node(source);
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
        self.engine.set_reduce_motion(self.reduce_motion);
        self.engine.animate_layout_from(before, source)
    }

    pub fn animate_layout_from_rect_snapshot<S: GraphSource + ?Sized>(
        &mut self,
        before: &jellyflow::LayoutSnapshot,
        source: &S,
    ) -> bool {
        self.engine.set_reduce_motion(self.reduce_motion);
        self.engine
            .animate_layout_from_rect_snapshot(before, source)
    }

    fn is_nodrag_widget_active(&self, ctx: &egui::Context) -> bool {
        !self.last_nodrag_ids.is_empty()
            && ctx.interaction_snapshot(|snap| {
                self.last_nodrag_ids.iter().any(|id| {
                    snap.clicked == Some(*id)
                        || snap.drag_started == Some(*id)
                        || snap.dragged == Some(*id)
                        || snap.drag_stopped == Some(*id)
                        || snap.hovered.contains(id)
                        || snap.contains_pointer.contains(id)
                })
            })
    }

    fn prune_editing_node<S: GraphSource + ?Sized>(&mut self, source: &S) {
        if let Some(id) = self.editing_node
            && (source.node(id).is_none() || !self.engine.view.is_node_effectively_visible(id))
        {
            self.editing_node = None;
        }
    }

    /// Executes the full two-phase same-frame Jellyflow pipeline inside `ui`.
    pub fn show<T: GraphCommandTarget + ?Sized>(
        &mut self,
        ui: &mut Ui,
        target: &mut T,
        callbacks: &mut FlowCanvasCallbacks<'_, T>,
    ) -> FlowCanvasResponse {
        let available = ui.available_size().max(Vec2::splat(1.0));
        let (rect, response) = ui.allocate_exact_size(available, Sense::hover());
        self.last_viewport_rect = Some(rect);

        let now = ui.ctx().input(|i| i.time);
        let dt = self
            .last_time
            .map_or(0.0, |prev| ((now - prev) as f32).clamp(0.0, 0.1));
        self.last_time = Some(now);

        self.engine.sync(target);
        self.prune_editing_node(target);

        let mut events = Vec::new();
        let mut context_menu = None;
        let mut dropped_wire = None;
        let mut external_drop = None;
        let mut changed = false;

        // 1. Advance active camera / layout / auto-pan animations before planning the frame.
        if self.engine.session.needs_tick() && dt > 0.0 {
            let policy = target.policy();
            let effects = {
                let CanvasEngine { view, session } = &mut self.engine;
                let validate =
                    |from: ConnectionEndpoint, to: ConnectionEndpoint, kind: EdgeKind| {
                        target.validate_custom_connection(from, to, kind)
                    };
                session.on_tick(
                    target,
                    view,
                    dt,
                    ViewSize::new(rect.width(), rect.height()),
                    &policy,
                    Some(&validate),
                )
            };
            self.apply_session_effects(
                target,
                callbacks,
                effects,
                &mut events,
                &mut context_menu,
                &mut dropped_wire,
                &mut changed,
            );
        }

        // 2. Process pointer, wheel, pinch, and keyboard input.
        let projection = Projection {
            rect,
            viewport: self.engine.view.viewport,
        };
        self.handle_input(
            ui,
            &response,
            projection,
            now,
            target,
            callbacks,
            &mut events,
            &mut context_menu,
            &mut dropped_wire,
            &mut external_drop,
            &mut changed,
        );

        // 3. Phase A: plan visible backdrops, foreground cards, chrome, and offscreen measurements.
        let policy = target.policy();
        let mut options = self.render_options;
        options.viewport_size = ViewSize::new(rect.width(), rect.height());
        let (presentation, plan) = self.engine.plan_frame(target, &policy, options);
        let projection = Projection {
            rect,
            viewport: plan.viewport,
        };

        let painter = ui.painter_at(rect);
        paint::background(&painter, projection, self.appearance);

        // Paint backdrop nodes (containers / frames) behind edges.
        let mut measured_nodes = Vec::new();
        let mut nodrag_rects = Vec::new();
        let mut nodrag_ids = Vec::new();
        for item in &plan.backdrop_nodes {
            if let Some(m) = self.render_node_item(
                ui,
                rect,
                projection,
                target,
                &policy,
                item,
                callbacks,
                &mut nodrag_rects,
                &mut nodrag_ids,
            ) {
                measured_nodes.push(m);
            }
        }

        // Reserve the exact z-order slot between backdrops and foreground nodes for Phase B edges.
        let edge_slot = painter.add(Shape::Noop);

        // Paint foreground nodes above edges while collecting same-frame measurements & ports.
        for item in &plan.foreground_nodes {
            if let Some(m) = self.render_node_item(
                ui,
                rect,
                projection,
                target,
                &policy,
                item,
                callbacks,
                &mut nodrag_rects,
                &mut nodrag_ids,
            ) {
                measured_nodes.push(m);
            }
        }

        // Measure-only offscreen nodes (if enabled) without painting into the visible viewport.
        for item in &plan.measure_only_nodes {
            if let Some(m) =
                self.measure_offscreen_node(ui, rect, projection, target, &policy, item, callbacks)
            {
                measured_nodes.push(m);
            }
        }

        // Flush canonical Full-LOD resting measurements and port sockets BEFORE Phase B edge routing.
        // When document `(source_id, topology_rev, content_rev)` is unchanged and a node already
        // has canonical measurements, ignore sub-2.5px zoom-quantization jitter from egui font
        // pixel snapping so mouse-wheel zooming never destabilizes canonical sizes or layout passes.
        let doc_key = target
            .revisions()
            .map(|r| (target.source_id(), r.topology, r.content));
        let content_stable = doc_key.is_some() && self.last_measured_doc == doc_key;
        for (node_id, bounds, ports) in measured_nodes {
            if content_stable
                && let Some(existing) = self.engine.view.node_size(node_id)
                && (bounds.size.width - existing.width).abs() <= 2.5
                && (bounds.size.height - existing.height).abs() <= 2.5
                && ports
                    .iter()
                    .all(|p| self.engine.view.port_geometry(p.id).is_some())
            {
                continue;
            }
            let ports_slice = if ports.is_empty() {
                None
            } else {
                Some(ports.as_slice())
            };
            let _ = self.engine.view.set_node_geometry(
                target,
                node_id,
                bounds,
                ports_slice,
                MeasurementKind::Canonical,
            );
        }
        self.last_measured_doc = doc_key;

        // 4. Phase B: route and paint edges into the reserved mid-layer slot on the VERY SAME frame.
        let edge_plan =
            self.engine
                .plan_edges_from_layout(target, projection.size(), &presentation, &plan);
        let edge_painter = EdgePainter {
            projection,
            clip: rect,
            appearance: self.appearance,
            time: now,
        };
        let (edge_shapes, animated) = edge_painter.edges(
            target,
            &self.engine.view,
            &edge_plan,
            &presentation,
            callbacks,
        );
        painter.set(edge_slot, Shape::Vec(edge_shapes));

        // 5. Paint live wire previews, alignment guides, marquee/lasso/knife, drop previews, handles.
        edge_painter.wire(&painter, target, &presentation, callbacks);
        paint::interaction(&painter, projection, self.appearance, &presentation, &plan);

        // 6. Layer 2C unzoomed screen-space chrome (edge labels, selection bar, hover chrome, edge action).
        self.render_screen_overlays(
            ui,
            rect,
            projection,
            target,
            &plan,
            &presentation,
            callbacks,
            &mut nodrag_rects,
        );

        // 7. Paint semantic minimap on top.
        paint::minimap(
            &painter,
            target,
            &self.engine.view,
            projection,
            &presentation,
            self.appearance,
            callbacks,
        );

        // 8. Paint floating ghost chip at cursor while an external drag payload is in flight.
        if let Some(payload) = &self.active_external_drag
            && let Some(pos) = ui
                .ctx()
                .input(|i| i.pointer.hover_pos().or_else(|| i.pointer.interact_pos()))
        {
            let ghost_painter = ui.ctx().layer_painter(egui::LayerId::new(
                Order::Tooltip,
                ui.make_persistent_id("jellyflow-external-drag-ghost"),
            ));
            let font = FontId::proportional(11.5);
            let galley = ghost_painter.layout_no_wrap(payload.label.clone(), font, Color32::WHITE);
            let pill_size = galley.size() + vec2(18.0, 10.0);
            let pill_rect = Rect::from_min_size(pos + vec2(14.0, 14.0), pill_size);
            ghost_painter.rect(
                pill_rect,
                6,
                Color32::from_rgba_unmultiplied(30, 42, 66, 232),
                Stroke::new(1.2, self.appearance.theme.accent),
                StrokeKind::Inside,
            );
            ghost_painter.galley(pill_rect.min + vec2(9.0, 5.0), galley, Color32::WHITE);
        }

        // Expose semantic AccessKit / ARIA region info for the canvas viewport.
        let visible_nodes = plan.backdrop_nodes.len() + plan.foreground_nodes.len();
        let selected_nodes = self.engine.view.selection.nodes.len();
        response.widget_info(|| {
            WidgetInfo::labeled(
                Role::Region,
                true,
                format!(
                    "Jellyflow canvas, {visible_nodes} visible nodes, {selected_nodes} selected"
                ),
            )
        });

        self.last_layout_plan = plan;
        self.last_nodrag_rects = nodrag_rects;
        self.last_nodrag_ids = nodrag_ids;

        let canvas_claims_primary = self.engine.session.should_intercept_canvas_left_down()
            || matches!(
                self.engine.session.tool_mode(),
                ToolMode::Lasso | ToolMode::Cut
            );
        let pointer_over_nodrag = !canvas_claims_primary
            && (self.is_nodrag_widget_active(ui.ctx())
                || ui
                    .ctx()
                    .input(|i| i.pointer.hover_pos())
                    .is_some_and(|p| self.last_nodrag_rects.iter().any(|r| r.contains(p))));
        let egui_owns_drag = ui.ctx().dragged_id().is_some();
        if self.capture.is_some()
            || self.active_external_drag.is_some()
            || ((response.hovered() || response.contains_pointer())
                && !pointer_over_nodrag
                && !egui_owns_drag)
        {
            ui.ctx().set_cursor_icon(input::cursor_icon(self.cursor));
        }

        // Strict zero-idle repaint: request next frame ONLY while animations or animated wires run.
        if self.engine.session.needs_tick() || animated {
            ui.ctx().request_repaint();
        }

        FlowCanvasResponse {
            response,
            events,
            context_menu,
            dropped_wire,
            external_drop,
            changed,
            animated,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_node_item<T: GraphCommandTarget + ?Sized>(
        &self,
        ui: &mut Ui,
        canvas_rect: Rect,
        projection: Projection,
        source: &T,
        policy: &jellyflow::GraphPolicy,
        item: &NodeLayoutItem,
        callbacks: &mut FlowCanvasCallbacks<'_, T>,
        nodrag_rects: &mut Vec<Rect>,
        nodrag_ids: &mut Vec<Id>,
    ) -> Option<(NodeId, CanvasRect, Vec<jellyflow::MeasuredPort>)> {
        let origin = projection.screen(item.screen_top_left);
        let init_size = vec2(
            item.screen_size.width.max(1.0),
            item.screen_size.height.max(1.0),
        );
        let node_rect = Rect::from_min_size(origin, init_size);
        let zoom = projection.viewport.zoom.max(0.001);

        let validate = |from: ConnectionEndpoint, to: ConnectionEndpoint, kind: EdgeKind| {
            source.validate_custom_connection(from, to, kind)
        };
        let compat_fn = |port: PortId| {
            self.engine.session.controller().port_compatibility(
                source,
                port,
                policy,
                Some(&validate),
            )
        };
        let mut ctx = NodeRenderContext {
            item: *item,
            zoom,
            viewport: projection.viewport,
            rect: node_rect,
            editing: self.editing_node == Some(item.id),
            ports: Vec::new(),
            nodrag_rects: Vec::new(),
            nodrag_ids: Vec::new(),
            accessible_label: None,
            compatibility: &compat_fn,
        };

        let fixed_w = matches!(item.sizing.width, AxisSize::Fixed { .. });
        let fixed_h = matches!(item.sizing.height, AxisSize::Fixed { .. });
        let canonical = item.accepts_canonical_measurement();
        let child_rect = Rect::from_min_size(
            origin,
            vec2(
                if fixed_w || !canonical {
                    init_size.x
                } else {
                    canvas_rect.width().max(init_size.x)
                },
                if fixed_h || !canonical {
                    init_size.y
                } else {
                    canvas_rect.height().max(init_size.y)
                },
            ),
        );

        let mut child_ui = ui.new_child(
            UiBuilder::new()
                .id_salt(("jellyflow-node", item.id))
                .max_rect(child_rect),
        );
        // Scale egui layout spacing with canvas zoom so canonical Full-LOD measurements
        // (`used / zoom`) stay zoom-invariant instead of inflating at sub-100% zoom.
        {
            let sp = child_ui.spacing_mut();
            sp.item_spacing *= zoom;
            sp.button_padding *= zoom;
            sp.interact_size *= zoom;
            sp.indent *= zoom;
        }
        let clip_rect = canvas_rect.intersect(ui.clip_rect());
        child_ui.set_clip_rect(clip_rect);
        (callbacks.node)(&mut child_ui, source, &mut ctx);
        let used = child_ui.min_rect();
        let child_id = child_ui.unique_id();
        drop(child_ui);

        if let Some(node_resp) = ui.ctx().read_response(child_id) {
            let base_label = ctx
                .accessible_label
                .as_deref()
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| format!("Node {}", item.id));
            let label = format_node_accessible_label(&base_label, item);
            node_resp.widget_info(|| {
                WidgetInfo::selected(Role::Group, !item.locked, item.selected, label.clone())
            });
        }

        for rect in ctx.nodrag_rects {
            let clipped = rect.intersect(clip_rect);
            if clipped.is_positive() {
                nodrag_rects.push(clipped);
            }
        }
        nodrag_ids.extend(ctx.nodrag_ids);

        // Canonical measurement protection: only Full-LOD resting nodes update canonical sizes & ports.
        if item.accepts_canonical_measurement() {
            let width = match item.sizing.width {
                AxisSize::Fixed { value } => value,
                _ => (used.width() / zoom).max(1.0),
            };
            let height = match item.sizing.height {
                AxisSize::Fixed { value } => value,
                _ => (used.height() / zoom).max(1.0),
            };
            let measured = CanvasSize::new(width, height);
            let bounds = CanvasRect::new(item.canonical_pos, measured);
            if bounds.is_positive_finite() {
                return Some((item.id, bounds, ctx.ports));
            }
        }
        None
    }

    #[allow(clippy::too_many_arguments)]
    fn measure_offscreen_node<T: GraphCommandTarget + ?Sized>(
        &self,
        ui: &mut Ui,
        canvas_rect: Rect,
        projection: Projection,
        source: &T,
        policy: &jellyflow::GraphPolicy,
        item: &NodeLayoutItem,
        callbacks: &mut FlowCanvasCallbacks<'_, T>,
    ) -> Option<(NodeId, CanvasRect, Vec<jellyflow::MeasuredPort>)> {
        if !item.accepts_canonical_measurement() {
            return None;
        }
        let origin = pos2(canvas_rect.right() + 64.0, canvas_rect.bottom() + 64.0);
        let init_size = vec2(
            item.screen_size.width.max(1.0),
            item.screen_size.height.max(1.0),
        );
        let node_rect = Rect::from_min_size(origin, init_size);
        let zoom = projection.viewport.zoom.max(0.001);
        let validate = |from: ConnectionEndpoint, to: ConnectionEndpoint, kind: EdgeKind| {
            source.validate_custom_connection(from, to, kind)
        };
        let compat_fn = |port: PortId| {
            self.engine.session.controller().port_compatibility(
                source,
                port,
                policy,
                Some(&validate),
            )
        };
        let mut ctx = NodeRenderContext {
            item: *item,
            zoom,
            viewport: projection.viewport,
            rect: node_rect,
            editing: false,
            ports: Vec::new(),
            nodrag_rects: Vec::new(),
            nodrag_ids: Vec::new(),
            accessible_label: None,
            compatibility: &compat_fn,
        };
        let mut child_ui = ui.new_child(
            UiBuilder::new()
                .id_salt(("jellyflow-measure", item.id))
                .max_rect(Rect::from_min_size(
                    origin,
                    vec2(init_size.x.max(400.0), 400.0),
                ))
                .sizing_pass()
                .invisible(),
        );
        {
            let sp = child_ui.spacing_mut();
            sp.item_spacing *= zoom;
            sp.button_padding *= zoom;
            sp.interact_size *= zoom;
            sp.indent *= zoom;
        }
        child_ui.set_clip_rect(Rect::NOTHING);
        (callbacks.node)(&mut child_ui, source, &mut ctx);
        let used = child_ui.min_rect();
        let width = match item.sizing.width {
            AxisSize::Fixed { value } => value,
            _ => (used.width() / zoom).max(1.0),
        };
        let height = match item.sizing.height {
            AxisSize::Fixed { value } => value,
            _ => (used.height() / zoom).max(1.0),
        };
        let measured = CanvasSize::new(width, height);
        let bounds = CanvasRect::new(item.canonical_pos, measured);
        bounds
            .is_positive_finite()
            .then_some((item.id, bounds, ctx.ports))
    }

    #[allow(clippy::too_many_arguments)]
    fn render_screen_overlays<T: GraphSource + ?Sized>(
        &self,
        ui: &mut Ui,
        canvas_rect: Rect,
        projection: Projection,
        source: &T,
        plan: &RenderLayoutPlan,
        presentation: &jellyflow::InteractionPresentation,
        callbacks: &mut FlowCanvasCallbacks<'_, T>,
        nodrag_rects: &mut Vec<Rect>,
    ) {
        let zoom = plan.viewport.zoom;
        let base_id = ui.scope_id();

        // Edge labels (positioned at label midpoint).
        if let Some(overlay) = callbacks.edge_label.as_mut() {
            for item in &plan.edge_labels {
                let center = projection.screen(item.screen_pos);
                let rect = clamp_overlay(
                    Rect::from_center_size(center, overlay.size),
                    canvas_rect,
                    4.0,
                );
                nodrag_rects.push(rect);
                paint_overlay(
                    ui,
                    canvas_rect,
                    base_id.with(("jellyflow-edge-label", item.edge)),
                    rect,
                    source,
                    overlay,
                    EdgeLabelContext {
                        item: *item,
                        rect,
                        zoom,
                    },
                );
            }
        }

        if presentation.has_active_gesture() {
            return;
        }

        // Layer 2C: Selection floating toolbar above selected nodes.
        if let (Some(overlay), Some(sel_bounds)) = (
            callbacks.selection_overlay.as_mut(),
            plan.selection_screen_bounds,
        ) {
            let selected_nodes: Vec<NodeId> =
                self.engine.view.selection.nodes.iter().copied().collect();
            if !selected_nodes.is_empty() {
                let bounds = projection.screen_rect(sel_bounds);
                let desired = Rect::from_min_size(
                    pos2(
                        bounds.center().x - overlay.size.x * 0.5,
                        bounds.top() - overlay.size.y - 8.0,
                    ),
                    overlay.size,
                );
                let rect = clamp_overlay(desired, canvas_rect, 6.0);
                nodrag_rects.push(rect);
                paint_overlay(
                    ui,
                    canvas_rect,
                    base_id.with("jellyflow-selection-overlay"),
                    rect,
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

        // Layer 2C: Node hover chrome at top-right of hovered node.
        if let Some(overlay) = callbacks.node_hover_chrome.as_mut()
            && let Some(hovered_item) = plan
                .foreground_nodes
                .iter()
                .chain(&plan.backdrop_nodes)
                .find(|item| item.hovered)
        {
            let node_rect = Rect::from_min_size(
                projection.screen(hovered_item.screen_top_left),
                vec2(
                    hovered_item.screen_size.width,
                    hovered_item.screen_size.height,
                ),
            );
            let desired = Rect::from_min_size(
                pos2(
                    node_rect.right() - overlay.size.x,
                    node_rect.top() - overlay.size.y - 4.0,
                ),
                overlay.size,
            );
            let rect = clamp_overlay(desired, canvas_rect, 6.0);
            nodrag_rects.push(rect);
            paint_overlay(
                ui,
                canvas_rect,
                base_id.with(("jellyflow-node-hover-chrome", hovered_item.id)),
                rect,
                source,
                overlay,
                NodeHoverChromeContext {
                    item: *hovered_item,
                    rect,
                    zoom,
                },
            );
        }

        // Layer 2C: Edge hover action button at hovered edge midpoint.
        if let (Some(overlay), Some((edge, midpoint))) = (
            callbacks.edge_hover_action.as_mut(),
            plan.hovered_edge_midpoint,
        ) {
            let screen_pos = projection.screen(midpoint);
            let desired = Rect::from_center_size(screen_pos, overlay.size);
            let rect = clamp_overlay(desired, canvas_rect, 6.0);
            nodrag_rects.push(rect);
            paint_overlay(
                ui,
                canvas_rect,
                base_id.with(("jellyflow-edge-hover-action", edge)),
                rect,
                source,
                overlay,
                EdgeHoverActionContext {
                    edge,
                    screen_pos,
                    rect,
                    zoom,
                },
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_input<T: GraphCommandTarget + ?Sized>(
        &mut self,
        ui: &mut Ui,
        response: &Response,
        projection: Projection,
        now: f64,
        target: &mut T,
        callbacks: &mut FlowCanvasCallbacks<'_, T>,
        events: &mut Vec<CanvasEvent>,
        context_menu: &mut Option<ContextMenuRequest>,
        dropped_wire: &mut Option<WireDrop>,
        external_drop: &mut Option<ExternalDrop>,
        changed: &mut bool,
    ) {
        let ctx = ui.ctx().clone();
        let (
            input_events,
            pointer_pos,
            primary_down,
            egui_mods,
            scroll_delta,
            zoom_delta,
            multi_touch,
            any_touches,
        ) = ctx.input(|i| {
            (
                i.events.clone(),
                i.pointer.hover_pos().or_else(|| i.pointer.interact_pos()),
                i.pointer.primary_down(),
                i.modifiers,
                i.smooth_scroll_delta,
                i.zoom_delta(),
                i.multi_touch(),
                i.any_touches(),
            )
        });
        let mods = input::modifiers(egui_mods);
        let policy = target.policy();
        let viewport_size = projection.size();
        let over_canvas = pointer_pos.is_some_and(|p| projection.rect.contains(p))
            && (response.hovered() || response.contains_pointer() || self.capture.is_some());

        // Multi-touch (two-finger pan + pinch-zoom) takes priority over single-pointer drags and
        // stays latched until all fingers lift so staggered finger lift never starts a stray drag.
        if let Some(mt) = multi_touch {
            let mt_in_canvas = self.multi_touch_active
                || self.capture.is_some()
                || projection.rect.contains(mt.center_pos)
                || projection.rect.contains(mt.start_pos);
            if mt_in_canvas {
                self.multi_touch_active = true;
                self.focused = true;
                self.pending_double_click = None;
                self.last_click = None;
                if self.active_external_drag.is_some() {
                    self.cancel_external_drag();
                }
                if self.capture.is_some() || self.engine.session.controller().is_pointer_captured()
                {
                    self.capture = None;
                    let cancel_effects = self.engine.session.on_cancel();
                    self.apply_session_effects(
                        target,
                        callbacks,
                        cancel_effects,
                        events,
                        context_menu,
                        dropped_wire,
                        changed,
                    );
                }
                if mt.translation_delta.length_sq() > 1e-4 {
                    let effects = {
                        let CanvasEngine { view, session } = &mut self.engine;
                        session.on_pan(
                            view,
                            ViewDelta::new(mt.translation_delta.x, mt.translation_delta.y),
                        )
                    };
                    self.apply_session_effects(
                        target,
                        callbacks,
                        effects,
                        events,
                        context_menu,
                        dropped_wire,
                        changed,
                    );
                }
                if (mt.zoom_delta - 1.0).abs() > 1e-4 {
                    let anchor = projection.local(mt.center_pos);
                    let effects = {
                        let CanvasEngine { view, session } = &mut self.engine;
                        session.on_pinch(view, mt.zoom_delta, anchor)
                    };
                    self.apply_session_effects(
                        target,
                        callbacks,
                        effects,
                        events,
                        context_menu,
                        dropped_wire,
                        changed,
                    );
                }
                return;
            }
        } else if self.multi_touch_active {
            if any_touches {
                return;
            }
            self.multi_touch_active = false;
        }

        // Handle active external drag-and-drop (e.g. palette -> canvas wire splice / container drop).
        if self.active_external_drag.is_some() {
            if input_events.iter().any(|ev| {
                matches!(
                    ev,
                    Event::Key {
                        key: Key::Escape,
                        pressed: true,
                        ..
                    }
                )
            }) {
                self.cancel_external_drag();
                return;
            }
            let release_pos = input_events.iter().find_map(|ev| match *ev {
                Event::PointerButton {
                    pos,
                    button: EguiPointerButton::Primary,
                    pressed: false,
                    ..
                } => Some(pos),
                _ => None,
            });
            if release_pos.is_some() || !primary_down {
                let payload = self.active_external_drag.take();
                let drop_pos = release_pos.or(pointer_pos);
                if let (Some(payload), Some(pos)) = (payload, drop_pos)
                    && projection.rect.contains(pos)
                {
                    let view_pos = projection.local(pos);
                    let canvas_pos = self
                        .engine
                        .view
                        .viewport
                        .canvas_point_at_screen(view_pos)
                        .unwrap_or_default();
                    let effects = {
                        let CanvasEngine { view, session } = &mut self.engine;
                        if !session.controller().is_external_dragging() {
                            let _ = session.on_external_drag_enter(
                                target,
                                view,
                                view_pos,
                                Some(payload.id.clone()),
                            );
                        }
                        session.on_external_drag_drop_with_modifiers(target, view, view_pos, mods)
                    };
                    let committed = effects.events.iter().find_map(|ev| match ev {
                        CanvasEvent::DropCommitted {
                            preview,
                            external_payload_id: Some(_),
                            ..
                        } => Some(*preview),
                        _ => None,
                    });
                    self.apply_session_effects(
                        target,
                        callbacks,
                        effects,
                        events,
                        context_menu,
                        dropped_wire,
                        changed,
                    );
                    if let Some(preview) = committed {
                        let final_canvas_pos = match preview.intent {
                            DropIntent::Canvas { pos: p } => p,
                            _ => canvas_pos,
                        };
                        *external_drop = Some(ExternalDrop {
                            payload,
                            intent: preview.intent,
                            canvas_pos: final_canvas_pos,
                        });
                    }
                } else {
                    let effects = self.engine.session.on_external_drag_cancel();
                    self.apply_session_effects(
                        target,
                        callbacks,
                        effects,
                        events,
                        context_menu,
                        dropped_wire,
                        changed,
                    );
                }
                return;
            }
            if let Some(pos) = pointer_pos {
                if projection.rect.contains(pos) {
                    let view_pos = projection.local(pos);
                    let payload_id = self.active_external_drag.as_ref().map(|p| p.id.clone());
                    let effects = {
                        let CanvasEngine { view, session } = &mut self.engine;
                        if !session.controller().is_external_dragging() {
                            let _ =
                                session.on_external_drag_enter(target, view, view_pos, payload_id);
                        }
                        session.on_external_drag_move_with_modifiers(
                            target,
                            view,
                            view_pos,
                            viewport_size,
                            mods,
                        )
                    };
                    self.apply_session_effects(
                        target,
                        callbacks,
                        effects,
                        events,
                        context_menu,
                        dropped_wire,
                        changed,
                    );
                } else if self.engine.session.controller().is_external_dragging() {
                    let effects = self.engine.session.on_external_drag_cancel();
                    self.apply_session_effects(
                        target,
                        callbacks,
                        effects,
                        events,
                        context_menu,
                        dropped_wire,
                        changed,
                    );
                }
            }
            return;
        }

        // Release focus when clicking outside the canvas viewport.
        if ctx.input(|i| i.pointer.any_pressed())
            && pointer_pos.is_some_and(|p| !projection.rect.contains(p))
        {
            self.focused = false;
        }

        // Update Space temporary pan modifier while not typing in a text widget.
        let typing_elsewhere = self.editing_node.is_some() || ctx.egui_wants_keyboard_input();
        if !typing_elsewhere {
            if ctx.input(|i| i.key_pressed(Key::Space)) {
                let _ = self.engine.session.on_space_key_down(mods);
            }
            if ctx.input(|i| i.key_released(Key::Space)) {
                self.engine.session.on_space_key_up();
            }
        } else {
            self.engine.session.on_space_key_up();
        }

        // Pointer events (down / up / move).
        let canvas_claims_primary = self.engine.session.should_intercept_canvas_left_down()
            || matches!(
                self.engine.session.tool_mode(),
                ToolMode::Lasso | ToolMode::Cut
            );
        let nodrag_widget_active = self.is_nodrag_widget_active(&ctx);
        let mut saw_pointer_move = false;
        for ev in &input_events {
            match *ev {
                Event::PointerButton {
                    pos,
                    button,
                    pressed: true,
                    modifiers: ev_mods,
                } => {
                    self.pending_double_click = None;
                    if !projection.rect.contains(pos) {
                        continue;
                    }
                    self.focused = true;
                    // Minimap click/drag freezes projection for the duration of the gesture.
                    if button == EguiPointerButton::Primary
                        && let Some(mm_rect) = paint::minimap_rect(projection.rect, self.appearance)
                        && mm_rect.contains(pos)
                    {
                        let presentation =
                            self.engine.session.presentation(target, &self.engine.view);
                        if let Some(map) = paint::minimap_projection(
                            target,
                            &self.engine.view,
                            &presentation,
                            projection,
                            mm_rect,
                        ) {
                            self.capture = Some(ActiveCapture::MiniMap(map));
                            self.pan_via_minimap_projection(map, projection, pos);
                        }
                        continue;
                    }
                    // Avoid intercepting clicks meant for floating foreground widgets / popups.
                    if !response.hovered() && !response.contains_pointer() && self.capture.is_none()
                    {
                        continue;
                    }
                    // Yield primary clicks/drags over explicit interactive child widgets
                    // (`nodrag` buttons, tags, inline editors, selectable text) — matching both
                    // geometric bounds and egui's `interact_radius` fuzzy hit test — unless a
                    // canvas tool mode (Space-pan, Hand, Lasso, Cut) explicitly claims primary drag.
                    let over_nodrag = nodrag_widget_active
                        || self.last_nodrag_rects.iter().any(|r| r.contains(pos));
                    if button == EguiPointerButton::Primary {
                        if !canvas_claims_primary && over_nodrag {
                            continue;
                        }
                        self.editing_node = None;
                        ctx.plugin::<egui::text_selection::LabelSelectionState>()
                            .lock()
                            .clear_selection();
                    }
                    let Some(btn) = input::pointer_button(button) else {
                        continue;
                    };
                    let view_pos = projection.local(pos);
                    let ev_mods = input::modifiers(ev_mods);

                    // Arm deferred double-click so it fires on button release ONLY after
                    // confirming the gesture did not turn into a drag.
                    self.pending_double_click = None;
                    if btn == PointerButton::Left && !canvas_claims_primary && !ev_mods.any() {
                        let is_double = self
                            .last_click
                            .is_some_and(|(t, p)| (now - t) <= 0.35 && p.distance(pos) <= 6.0);
                        if is_double {
                            self.last_click = None;
                            self.pending_double_click = Some(pos);
                        } else {
                            self.last_click = Some((now, pos));
                        }
                    }

                    let effects = self
                        .dispatch_pointer_down(target, projection, btn, view_pos, ev_mods, &policy);
                    self.apply_session_effects(
                        target,
                        callbacks,
                        effects,
                        events,
                        context_menu,
                        dropped_wire,
                        changed,
                    );
                }
                Event::PointerButton {
                    pos,
                    button,
                    pressed: false,
                    ..
                } => {
                    if matches!(self.capture, Some(ActiveCapture::MiniMap(_)))
                        && button == EguiPointerButton::Primary
                    {
                        self.capture = None;
                        self.pending_double_click = None;
                        continue;
                    }
                    let Some(btn) = input::pointer_button(button) else {
                        continue;
                    };
                    let pending_dbl = if btn == PointerButton::Left {
                        self.pending_double_click.take()
                    } else {
                        None
                    };
                    if self.capture != Some(ActiveCapture::Canvas(btn))
                        && (!projection.rect.contains(pos)
                            || (btn == PointerButton::Left
                                && (nodrag_widget_active
                                    || self.last_nodrag_rects.iter().any(|r| r.contains(pos)))))
                    {
                        continue;
                    }
                    let view_pos = projection.local(pos);
                    let (effects, fire_dbl) = {
                        let CanvasEngine { view, session } = &mut self.engine;
                        let validate =
                            |from: ConnectionEndpoint, to: ConnectionEndpoint, kind: EdgeKind| {
                                target.validate_custom_connection(from, to, kind)
                            };
                        let threshold = session.controller().config.node_drag_threshold_px.max(4.0);
                        let was_click = session.controller().is_pending_click_or_idle();
                        let effects = session.on_pointer_up(
                            target,
                            view,
                            Some(btn),
                            view_pos,
                            &policy,
                            Some(&validate),
                        );
                        let fire_dbl = was_click
                            && effects.batch.is_empty()
                            && pending_dbl.is_some_and(|down| down.distance(pos) < threshold);
                        (effects, fire_dbl)
                    };
                    self.apply_session_effects(
                        target,
                        callbacks,
                        effects,
                        events,
                        context_menu,
                        dropped_wire,
                        changed,
                    );
                    if fire_dbl {
                        let dbl_effects = {
                            let CanvasEngine { view, session } = &mut self.engine;
                            session.on_double_click(target, view, view_pos)
                        };
                        self.apply_session_effects(
                            target,
                            callbacks,
                            dbl_effects,
                            events,
                            context_menu,
                            dropped_wire,
                            changed,
                        );
                    }
                }
                Event::PointerMoved(pos) => {
                    saw_pointer_move = true;
                    if let Some(ActiveCapture::MiniMap(frozen)) = self.capture {
                        self.pan_via_minimap_projection(frozen, projection, pos);
                        continue;
                    }
                    if self.capture.is_none() && !projection.rect.contains(pos) {
                        continue;
                    }
                    let view_pos = projection.local(pos);
                    let effects = {
                        let CanvasEngine { view, session } = &mut self.engine;
                        let validate =
                            |from: ConnectionEndpoint, to: ConnectionEndpoint, kind: EdgeKind| {
                                target.validate_custom_connection(from, to, kind)
                            };
                        let eff = session.on_pointer_move_with_modifiers(
                            target,
                            view,
                            view_pos,
                            viewport_size,
                            mods,
                            &policy,
                            Some(&validate),
                        );
                        if let Some(down_pos) = self.pending_double_click {
                            let threshold =
                                session.controller().config.node_drag_threshold_px.max(4.0);
                            if down_pos.distance(pos) >= threshold
                                || !session.controller().is_pending_click_or_idle()
                            {
                                self.pending_double_click = None;
                            }
                        }
                        eff
                    };
                    self.apply_session_effects(
                        target,
                        callbacks,
                        effects,
                        events,
                        context_menu,
                        dropped_wire,
                        changed,
                    );
                }
                Event::PointerGone if self.capture.is_none() => {
                    self.pending_double_click = None;
                    let effects = self.engine.session.on_pointer_leave();
                    self.cursor = effects.cursor;
                }
                _ => {}
            }
        }

        // Update gesture preview even on modifier transitions without pointer motion.
        if !saw_pointer_move
            && over_canvas
            && let Some(pos) = pointer_pos
            && self.capture.is_some()
        {
            let view_pos = projection.local(pos);
            let effects = {
                let CanvasEngine { view, session } = &mut self.engine;
                let validate =
                    |from: ConnectionEndpoint, to: ConnectionEndpoint, kind: EdgeKind| {
                        target.validate_custom_connection(from, to, kind)
                    };
                session.on_pointer_move_with_modifiers(
                    target,
                    view,
                    view_pos,
                    viewport_size,
                    mods,
                    &policy,
                    Some(&validate),
                )
            };
            self.apply_session_effects(
                target,
                callbacks,
                effects,
                events,
                context_menu,
                dropped_wire,
                changed,
            );
        }

        // Wheel pan / zoom & trackpad pinch zoom.
        if over_canvas && let Some(pos) = pointer_pos {
            let anchor = projection.local(pos);
            if (zoom_delta - 1.0).abs() > 1e-4 {
                let effects = {
                    let CanvasEngine { view, session } = &mut self.engine;
                    session.on_pinch(view, zoom_delta, anchor)
                };
                self.apply_session_effects(
                    target,
                    callbacks,
                    effects,
                    events,
                    context_menu,
                    dropped_wire,
                    changed,
                );
            } else if scroll_delta.length_sq() > 1e-4 {
                let effects = {
                    let CanvasEngine { view, session } = &mut self.engine;
                    session.on_wheel(
                        view,
                        ViewDelta::new(scroll_delta.x, scroll_delta.y),
                        anchor,
                        mods,
                    )
                };
                self.apply_session_effects(
                    target,
                    callbacks,
                    effects,
                    events,
                    context_menu,
                    dropped_wire,
                    changed,
                );
            }
        }

        // Keyboard shortcuts (paused during inline edit or when another text input owns keyboard).
        if self.editing_node.is_some() {
            if input_events.iter().any(|ev| {
                matches!(
                    ev,
                    Event::Key {
                        key: Key::Escape,
                        pressed: true,
                        ..
                    }
                )
            }) {
                self.editing_node = None;
            }
            return;
        }

        if !ctx.egui_wants_keyboard_input() && (self.focused || over_canvas) {
            let branch_shortcuts = self.engine.session.bindings().branch_shortcuts;
            for ev in &input_events {
                let Some(key_input) = input::translate_key_event(ev, branch_shortcuts) else {
                    continue;
                };
                match key_input {
                    CanvasKeyInput::Shortcut(HostShortcut::Undo) => {
                        if target.undo() {
                            self.engine.sync(target);
                            *changed = true;
                        }
                    }
                    CanvasKeyInput::Shortcut(HostShortcut::Redo) => {
                        if target.redo() {
                            self.engine.sync(target);
                            *changed = true;
                        }
                    }
                    CanvasKeyInput::Shortcut(HostShortcut::Copy) => {
                        if ctx
                            .plugin::<egui::text_selection::LabelSelectionState>()
                            .lock()
                            .has_selection()
                        {
                            continue;
                        }
                        let nodes: Vec<NodeId> =
                            self.engine.view.selection.nodes.iter().copied().collect();
                        if !nodes.is_empty() && target.copy_selection(&nodes) {
                            self.paste_count = 0;
                        }
                    }
                    CanvasKeyInput::Shortcut(HostShortcut::Paste) => {
                        self.paste_count = self.paste_count.saturating_add(1);
                        let offset = 24.0 * self.paste_count as f32;
                        if let Some((nodes, edges)) =
                            target.paste_clipboard(CanvasPoint::new(offset, offset))
                        {
                            self.engine.sync(target);
                            self.engine.view.selection.clear();
                            for id in nodes {
                                self.engine
                                    .view
                                    .selection
                                    .select_node(id, SelectionMode::Add);
                            }
                            for eid in edges {
                                self.engine
                                    .view
                                    .selection
                                    .select_edge(eid, SelectionMode::Add);
                            }
                            *changed = true;
                        }
                    }
                    CanvasKeyInput::Shortcut(HostShortcut::Duplicate) => {
                        let nodes: Vec<NodeId> =
                            self.engine.view.selection.nodes.iter().copied().collect();
                        if !nodes.is_empty()
                            && let Some((created_nodes, created_edges)) =
                                target.duplicate_selection(&nodes, CanvasPoint::new(28.0, 28.0))
                        {
                            self.engine.sync(target);
                            self.engine.view.selection.clear();
                            for id in created_nodes {
                                self.engine
                                    .view
                                    .selection
                                    .select_node(id, SelectionMode::Add);
                            }
                            for eid in created_edges {
                                self.engine
                                    .view
                                    .selection
                                    .select_edge(eid, SelectionMode::Add);
                            }
                            *changed = true;
                        }
                    }
                    CanvasKeyInput::Action(action) => {
                        if action == jellyflow::CanvasKeyAction::Escape {
                            self.pending_double_click = None;
                            let label_sel =
                                ctx.plugin::<egui::text_selection::LabelSelectionState>();
                            let mut guard = label_sel.lock();
                            if guard.has_selection() {
                                guard.clear_selection();
                                continue;
                            }
                        }
                        let effects = {
                            let CanvasEngine { view, session } = &mut self.engine;
                            session.on_key_action(target, view, action, &policy)
                        };
                        self.apply_session_effects(
                            target,
                            callbacks,
                            effects,
                            events,
                            context_menu,
                            dropped_wire,
                            changed,
                        );
                    }
                }
            }
        }
    }

    fn dispatch_pointer_down<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &T,
        projection: Projection,
        button: PointerButton,
        view_pos: ViewPoint,
        mods: jellyflow::ModifiersState,
        policy: &jellyflow::GraphPolicy,
    ) -> SessionEffects {
        let screen_pos = projection.screen(view_pos);

        if button == PointerButton::Left && self.engine.session.tool_mode() == ToolMode::Select {
            // Check resize handles first.
            if self.appearance.show_resize_handles
                && let Some(h) = self
                    .last_layout_plan
                    .resize_handles
                    .iter()
                    .find(|h| projection.screen(h.screen_pos).distance(screen_pos) <= 7.0)
            {
                let (node, handle) = (h.node, h.handle);
                let CanvasEngine { view, session } = &mut self.engine;
                return session.on_resize_handle_down(target, view, node, handle, view_pos, policy);
            }
            // Check edge reconnect knobs.
            if self.appearance.show_reconnect_knobs
                && let Some(k) = self
                    .last_layout_plan
                    .reconnect_knobs
                    .iter()
                    .find(|k| projection.screen(k.screen_pos).distance(screen_pos) <= 8.0)
            {
                let (edge, endpoint) = (k.edge, k.endpoint);
                let CanvasEngine { view, session } = &mut self.engine;
                return session
                    .on_edge_reconnect_down(target, view, edge, endpoint, view_pos, policy);
            }
            // Check edge bend handles.
            if self.appearance.show_bend_handles
                && let Some(b) = self
                    .last_layout_plan
                    .bend_handles
                    .iter()
                    .find(|b| projection.screen(b.screen_pos).distance(screen_pos) <= 8.0)
            {
                let edge = b.edge;
                let CanvasEngine { view, session } = &mut self.engine;
                return session.on_edge_bend_down(target, view, edge, view_pos, policy);
            }
        }

        // Spatial hit arbitration via core `CanvasView::pick_layer`.
        let cfg = self.engine.session.controller().config;
        let hit = self.engine.view.pick_layer(
            target,
            view_pos,
            cfg.connection_acquire_radius_px,
            cfg.edge_pick_radius_px,
        );
        let CanvasEngine { view, session } = &mut self.engine;
        let validate = |from: ConnectionEndpoint, to: ConnectionEndpoint, kind: EdgeKind| {
            target.validate_custom_connection(from, to, kind)
        };
        if button == PointerButton::Left {
            match hit {
                CanvasHitTarget::Port(port_id) => {
                    return session.on_port_pointer_down(
                        target,
                        view,
                        port_id,
                        view_pos,
                        policy,
                        Some(&validate),
                    );
                }
                CanvasHitTarget::ForegroundNode(node_id)
                | CanvasHitTarget::BackdropNode(node_id) => {
                    return session
                        .on_node_drag_down(target, view, node_id, view_pos, mods, policy);
                }
                _ => {}
            }
        }

        session.on_canvas_pointer_down(target, view, button, view_pos, mods, policy)
    }

    fn pan_via_minimap_projection(
        &mut self,
        map: MiniMapProjection,
        projection: Projection,
        pos: Pos2,
    ) {
        let local = projection.local(pos);
        let world = map.minimap_to_canvas(local);
        let pan = map.viewport_pan_for_center(world, self.engine.view.viewport, projection.size());
        if let Some(vp) = ViewportTransform::new(pan, self.engine.view.viewport.zoom) {
            let _ = self.engine.session.set_viewport(&mut self.engine.view, vp);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_session_effects<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &mut T,
        callbacks: &mut FlowCanvasCallbacks<'_, T>,
        effects: SessionEffects,
        events: &mut Vec<CanvasEvent>,
        context_menu: &mut Option<ContextMenuRequest>,
        dropped_wire: &mut Option<WireDrop>,
        changed: &mut bool,
    ) {
        match effects.capture {
            PointerCaptureEffect::Capture(btn) => {
                self.capture = Some(ActiveCapture::Canvas(btn));
            }
            PointerCaptureEffect::Release => {
                if matches!(self.capture, Some(ActiveCapture::Canvas(_))) {
                    self.capture = None;
                }
            }
            PointerCaptureEffect::NoChange => {}
        }
        self.cursor = effects.cursor;

        // Atomic drop-on-edge splicing in the exact same ChangeBatch / Undo step via `CanvasEngine`.
        let report = match callbacks.edge_splice.as_mut() {
            Some(resolver) => self.engine.apply_effects_with_splice(
                target,
                &effects,
                Some(|t: &T, e, n| resolver(t, e, n)),
            ),
            None => self.engine.apply_effects(target, &effects),
        };
        if report.is_some_and(|r| r.applied) {
            *changed = true;
        }

        for ev in effects.events {
            if let CanvasEvent::EditRequested(node) = ev {
                self.editing_node = Some(node);
            }
            events.push(ev);
        }
        if let Some(menu) = effects.context_menu {
            *context_menu = Some(menu);
        }
        if let Some(wire) = effects.dropped_wire {
            *dropped_wire = Some(wire);
        }
    }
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

fn clamp_overlay(desired: Rect, canvas_rect: Rect, margin: f32) -> Rect {
    let size = desired.size();
    let min_x = canvas_rect.left() + margin;
    let max_x = (canvas_rect.right() - margin - size.x).max(min_x);
    let min_y = canvas_rect.top() + margin;
    let max_y = (canvas_rect.bottom() - margin - size.y).max(min_y);
    let x = desired.left().clamp(min_x, max_x);
    let y = desired.top().clamp(min_y, max_y);
    Rect::from_min_size(pos2(x, y), size)
}

fn paint_overlay<S: GraphSource + ?Sized, C>(
    ui: &Ui,
    canvas_rect: Rect,
    id: Id,
    rect: Rect,
    source: &S,
    overlay: &mut ScreenOverlay<'_, S, C>,
    ctx: C,
) {
    Area::new(id)
        .order(Order::Foreground)
        .fixed_pos(rect.min)
        .constrain_to(canvas_rect)
        .pivot(Align2::LEFT_TOP)
        .show(ui.ctx(), |area_ui| {
            area_ui.set_min_size(rect.size());
            area_ui.set_max_size(rect.size());
            (overlay.render)(area_ui, source, ctx);
        });
}

/// Convenience helper for dissolving a single node via `GraphCommandTarget`.
pub fn dissolve_node_in_target<T: GraphCommandTarget + ?Sized>(
    target: &mut T,
    node: NodeId,
) -> bool {
    let batch = ChangeBatch::new(vec![GraphChange::DissolveNode { node }], None);
    target.apply_change_batch(&batch).applied
}

/// Convenience helper for muting/bypassing nodes in a single atomic Undo batch.
pub fn set_nodes_muted_in_target<T: GraphCommandTarget + ?Sized>(
    target: &mut T,
    nodes: Vec<NodeId>,
    muted: bool,
) -> bool {
    let batch = ChangeBatch::new(vec![GraphChange::SetNodesMuted { nodes, muted }], None);
    target.apply_change_batch(&batch).applied
}

/// Convenience helper for locking/unlocking nodes in a single atomic Undo batch.
pub fn set_nodes_locked_in_target<T: GraphCommandTarget + ?Sized>(
    target: &mut T,
    nodes: Vec<NodeId>,
    locked: bool,
) -> bool {
    let batch = ChangeBatch::new(vec![GraphChange::SetNodesLocked { nodes, locked }], None);
    target.apply_change_batch(&batch).applied
}

/// Convenience helper for checking if a hovered edge is eligible for action rendering.
#[must_use]
pub fn hovered_edge_in_plan(plan: &RenderLayoutPlan) -> Option<(EdgeId, ViewPoint)> {
    plan.hovered_edge_midpoint
}
