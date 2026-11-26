use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::time::Instant;

use jellyflow::{
    AlignmentAxis, CanvasController, CanvasKeyAction, CanvasPoint, CanvasPressAction, CanvasSize,
    CanvasView, EdgeId, GraphChange, GraphPolicy, GraphSource, GraphStore, HandlePosition,
    InteractionConfig, NodeId, Port, PortDirection, PortId, Selection, ViewDelta, ViewPoint,
    ViewRect, ViewportTransform, WireDrop,
};
use open_gpui::{
    AnyElement, AnyView, App, Bounds, Context, Entity, FocusHandle, Focusable, InteractiveElement,
    IntoElement, KeyDownEvent, KeyUpEvent, Modifiers, MouseButton, MouseMoveEvent, MouseUpEvent,
    ParentElement, Pixels, Point, PointerCaptureHandle, Render, ScrollDelta, ScrollWheelIntent,
    Size, Styled, SubtreeClipExt, SubtreeTransform, SubtreeTransformExt, SubtreeTransformOrigin,
    Window, canvas, div, fill, outline, point, px, size,
};
use serde_json::Value;

use crate::edge::{
    EdgeMarker, EdgePathCache, EdgeStrokePattern, EdgeVisualStyle, build_edge_stroke,
    build_grid_paths, build_target_marker, project_point,
};
use crate::layout_cache::SceneGeometryBridge;
use crate::node::{NodeContext, NodeFrameElement, NodeRegistry, NodeSelectHandler};
use crate::port::PortVisualState;
use crate::theme::{GraphTheme, InputBindings, InputPreset, WheelMode};

/// Unified data-source trait implemented by [`GraphStore`] (uncontrolled mode) OR directly by an
/// application's external domain model (controlled mode).
pub trait CanvasDataSource: GraphSource {
    fn node_data(&self, id: NodeId) -> Option<&Value>;
    fn policy(&self) -> GraphPolicy;
    fn validate_connection(&self, from: PortId, to: PortId) -> Result<(), String>;
    fn apply_changes(&mut self, changes: &[GraphChange]);
    fn update_node_data(
        &mut self,
        node: NodeId,
        coalesce_key: Option<&str>,
        f: &mut dyn FnMut(&mut Value),
    );
    fn add_port(&mut self, port: Port);
    fn remove_port(&mut self, port: PortId);
    fn undo(&mut self) -> bool {
        false
    }
    fn redo(&mut self) -> bool {
        false
    }
}

impl CanvasDataSource for GraphStore<Value, Value> {
    fn node_data(&self, id: NodeId) -> Option<&Value> {
        self.graph().nodes.get(&id).map(|n| &n.data)
    }

    fn policy(&self) -> GraphPolicy {
        GraphStore::policy(self)
    }

    fn validate_connection(&self, from: PortId, to: PortId) -> Result<(), String> {
        match self.evaluate_connection(from, to, None) {
            jellyflow::ConnectionDecision::Allowed { .. } => Ok(()),
            jellyflow::ConnectionDecision::Rejected(reason) => Err(reason.to_string()),
        }
    }

    fn apply_changes(&mut self, changes: &[GraphChange]) {
        let _ = GraphStore::apply_changes(self, changes);
    }

    fn update_node_data(
        &mut self,
        node: NodeId,
        coalesce_key: Option<&str>,
        f: &mut dyn FnMut(&mut Value),
    ) {
        if let Some(key) = coalesce_key {
            let _ = self.update_node_data_coalesced(node, key, f);
        } else {
            let _ = GraphStore::update_node_data(self, node, f);
        }
    }

    fn add_port(&mut self, port: Port) {
        let _ = GraphStore::add_port(self, port);
    }

    fn remove_port(&mut self, port: PortId) {
        let _ = GraphStore::remove_port(self, port);
    }

    fn undo(&mut self) -> bool {
        GraphStore::undo(self)
    }

    fn redo(&mut self) -> bool {
        GraphStore::redo(self)
    }
}

trait ErasedBackend {
    fn read_with(&self, cx: &App, f: &mut dyn FnMut(&dyn CanvasDataSource));
    fn update_with(&self, cx: &mut App, f: &mut dyn FnMut(&mut dyn CanvasDataSource));
}

struct EntityBackend<T: CanvasDataSource + 'static> {
    entity: Entity<T>,
}

impl<T: CanvasDataSource + 'static> ErasedBackend for EntityBackend<T> {
    fn read_with(&self, cx: &App, f: &mut dyn FnMut(&dyn CanvasDataSource)) {
        let guard = self.entity.read(cx);
        f(guard);
    }

    fn update_with(&self, cx: &mut App, f: &mut dyn FnMut(&mut dyn CanvasDataSource)) {
        self.entity.update(cx, |data, cx| {
            f(data);
            cx.notify();
        });
    }
}

pub type WireDropCallback = Rc<dyn Fn(WireDrop, &mut Window, &mut App)>;
pub type ContextMenuCallback = Rc<dyn Fn(CanvasPoint, ViewPoint, &mut Window, &mut App)>;
pub type EdgeStyleResolver = Rc<dyn Fn(EdgeId, &dyn GraphSource, bool, bool) -> EdgeVisualStyle>;

/// Idiomatic retained Open GPUI node-graph canvas view.
///
/// Works identically over an owned [`GraphStore`] (uncontrolled) or any external domain `Entity<T>`
/// implementing [`CanvasDataSource`] (controlled).
pub struct GraphCanvas {
    backend: Box<dyn ErasedBackend>,
    view: CanvasView,
    controller: CanvasController,
    registry: Rc<NodeRegistry>,
    theme: GraphTheme,
    input: InputBindings,
    mounted_nodes: HashMap<NodeId, (String, AnyView)>,
    geometry: SceneGeometryBridge,
    focus_handle: FocusHandle,
    pointer_capture: Option<PointerCaptureHandle>,
    space_held: bool,
    auto_pan_active: bool,
    last_tick: Option<Instant>,
    fit_on_first_frame: bool,
    overview_zoom_threshold: Option<f32>,
    edge_cache: Rc<std::cell::RefCell<EdgePathCache>>,
    on_wire_drop: Option<WireDropCallback>,
    on_context_menu: Option<ContextMenuCallback>,
    edge_style: Option<EdgeStyleResolver>,
}

impl Focusable for GraphCanvas {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl GraphCanvas {
    /// Creates a canvas backed by any `Entity<T: CanvasDataSource>` (such as `Entity<GraphStore>`).
    #[must_use]
    pub fn new<T: CanvasDataSource + 'static>(
        source: Entity<T>,
        registry: NodeRegistry,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&source, |this, _, cx| {
            this.sync_from_source(cx);
            cx.notify();
        })
        .detach();

        let mut view = CanvasView::new();
        view.sync_graph(source.read(cx));

        let input = InputBindings::default();
        let config = InteractionConfig {
            connect_on_click: input.connect_on_click,
            ..InteractionConfig::default()
        };

        Self {
            backend: Box::new(EntityBackend { entity: source }),
            view,
            controller: CanvasController::new(config),
            registry: Rc::new(registry),
            theme: GraphTheme::default(),
            input,
            mounted_nodes: HashMap::new(),
            geometry: SceneGeometryBridge::default(),
            focus_handle: cx.focus_handle(),
            pointer_capture: None,
            space_held: false,
            auto_pan_active: false,
            last_tick: None,
            fit_on_first_frame: false,
            overview_zoom_threshold: None,
            edge_cache: Rc::new(std::cell::RefCell::new(EdgePathCache::default())),
            on_wire_drop: None,
            on_context_menu: None,
            edge_style: None,
        }
    }

    #[must_use]
    pub fn with_theme(mut self, theme: GraphTheme) -> Self {
        self.theme = theme;
        self
    }

    #[must_use]
    pub fn with_input_preset(mut self, preset: InputPreset) -> Self {
        self.input = InputBindings::for_preset(preset);
        self.controller.config.connect_on_click = self.input.connect_on_click;
        self
    }

    #[must_use]
    pub fn with_interaction_config(mut self, config: InteractionConfig) -> Self {
        self.controller.config = config;
        self
    }

    #[must_use]
    pub fn with_fit_on_first_frame(mut self, fit: bool) -> Self {
        self.fit_on_first_frame = fit;
        self
    }

    /// Optional zoom threshold below which nodes render as compact overview cards.
    #[must_use]
    pub fn with_overview_zoom_threshold(mut self, threshold: Option<f32>) -> Self {
        self.overview_zoom_threshold = threshold;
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
        callback: impl Fn(CanvasPoint, ViewPoint, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_context_menu = Some(Rc::new(callback));
        self
    }

    #[must_use]
    pub fn with_edge_style_resolver(
        mut self,
        resolver: impl Fn(EdgeId, &dyn GraphSource, bool, bool) -> EdgeVisualStyle + 'static,
    ) -> Self {
        self.edge_style = Some(Rc::new(resolver));
        self
    }

    #[must_use]
    pub fn theme(&self) -> &GraphTheme {
        &self.theme
    }

    #[must_use]
    pub fn registry(&self) -> &NodeRegistry {
        &self.registry
    }

    #[must_use]
    pub fn view(&self) -> &CanvasView {
        &self.view
    }

    #[must_use]
    pub fn selection(&self) -> &Selection {
        &self.view.selection
    }

    #[must_use]
    pub fn viewport(&self) -> ViewportTransform {
        self.view.viewport
    }

    #[must_use]
    pub fn measured_node_sizes(&self) -> BTreeMap<NodeId, CanvasSize> {
        self.view.measured_node_sizes()
    }

    #[must_use]
    pub fn mounted_node_count(&self) -> usize {
        self.mounted_nodes.len()
    }

    pub fn set_viewport(&mut self, viewport: ViewportTransform, cx: &mut Context<Self>) {
        if viewport.is_valid() {
            self.view.viewport = viewport;
            cx.notify();
        }
    }

    /// Fits all visible nodes (or selected nodes if `only_selected`) into the canvas viewport.
    pub fn fit_view(&mut self, only_selected: bool, cx: &mut Context<Self>) -> bool {
        let size = self.geometry.viewport_size();
        if !size.is_positive_finite() {
            return false;
        }
        let mut fitted = false;
        let view = &mut self.view;
        let padding = self.input.fit_view_padding_px;
        let min_zoom = self.controller.config.min_zoom;
        let max_zoom = self.controller.config.max_zoom;
        self.backend.read_with(cx, &mut |src| {
            fitted = view.fit_view(src, size, padding, min_zoom, max_zoom, only_selected);
        });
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
        let target = self.view.viewport.zoom * factor;
        let out = self
            .controller
            .on_wheel_zoom(&mut self.view, center, target);
        if out.needs_redraw {
            cx.notify();
        }
    }

    pub fn undo(&mut self, cx: &mut Context<Self>) -> bool {
        let mut changed = false;
        self.backend.update_with(cx, &mut |src| {
            changed = src.undo();
        });
        if changed {
            self.sync_from_source(cx);
            cx.notify();
        }
        changed
    }

    pub fn redo(&mut self, cx: &mut Context<Self>) -> bool {
        let mut changed = false;
        self.backend.update_with(cx, &mut |src| {
            changed = src.redo();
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
        self.backend.update_with(cx, &mut |src| {
            src.apply_changes(changes);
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

    pub(crate) fn read_node_data_cloned(&self, id: NodeId, cx: &App) -> Option<Value> {
        let mut out = None;
        self.backend.read_with(cx, &mut |src| {
            out = src.node_data(id).cloned();
        });
        out
    }

    pub(crate) fn update_node_data(
        &mut self,
        node: NodeId,
        coalesce_key: Option<&str>,
        cx: &mut Context<Self>,
        f: &mut dyn FnMut(&mut Value),
    ) {
        self.backend.update_with(cx, &mut |src| {
            src.update_node_data(node, coalesce_key, f);
        });
        self.sync_from_source(cx);
        cx.notify();
    }

    pub(crate) fn add_port(&mut self, port: Port, cx: &mut Context<Self>) {
        self.backend.update_with(cx, &mut |src| {
            src.add_port(port.clone());
        });
        self.sync_from_source(cx);
        cx.notify();
    }

    pub(crate) fn remove_port(&mut self, port: PortId, cx: &mut Context<Self>) {
        self.backend.update_with(cx, &mut |src| {
            src.remove_port(port);
        });
        self.sync_from_source(cx);
        cx.notify();
    }

    pub(crate) fn is_port_key_connected(&self, node: NodeId, key: &str, cx: &App) -> bool {
        let mut connected = false;
        self.backend.read_with(cx, &mut |src| {
            let mut found = None;
            src.for_each_node_port(node, &mut |p| {
                if p.key == key {
                    found = Some(p.id);
                }
            });
            if let Some(pid) = found {
                connected = src.is_port_connected(pid);
            }
        });
        connected
    }

    pub(crate) fn find_port(
        &self,
        node: NodeId,
        key: &str,
        cx: &App,
    ) -> Option<(PortId, PortDirection, HandlePosition)> {
        let mut found = None;
        self.backend.read_with(cx, &mut |src| {
            src.for_each_node_port(node, &mut |p| {
                if p.key == key {
                    found = Some((p.id, p.direction, p.resolved_side()));
                }
            });
        });
        found
    }

    pub(crate) fn node_ports_summary(
        &self,
        node: NodeId,
        cx: &App,
    ) -> Vec<(PortId, String, PortDirection)> {
        let mut out = Vec::new();
        self.backend.read_with(cx, &mut |src| {
            src.for_each_node_port(node, &mut |p| {
                out.push((p.id, p.key.to_owned(), p.direction));
            });
        });
        out
    }

    pub(crate) fn port_visual_state(&self, port_id: PortId, cx: &App) -> PortVisualState {
        let mut connected = false;
        let mut candidate_valid = None;
        let mut hovered = false;
        self.backend.read_with(cx, &mut |src| {
            connected = src.is_port_connected(port_id);
            let pres = self.controller.presentation(src, &self.view);
            hovered = pres.hovered_port == Some(port_id);
            if let Some(preview) = pres.connection_preview
                && preview.target_port == Some(port_id)
            {
                candidate_valid = preview.valid;
            }
        });
        PortVisualState {
            connected,
            hovered,
            candidate_valid,
        }
    }

    // -----------------------------------------------------------------------
    // Pointer, wheel & keyboard handlers
    // -----------------------------------------------------------------------

    pub(crate) fn handle_node_mouse_down(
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

        let mut out = None;
        let view = &mut self.view;
        let controller = &mut self.controller;
        self.backend.read_with(cx, &mut |src| {
            let policy = src.policy();
            out = Some(controller.on_node_pointer_down(src, view, node_id, pos, mode, &policy));
        });
        if let Some(handle) = &self.pointer_capture {
            let _ = window.capture_pointer(handle, MouseButton::Left);
        }
        if let Some(out) = out {
            self.finish_interaction_output(out, window, cx);
        }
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

        let mut out = None;
        let view = &mut self.view;
        let controller = &mut self.controller;
        self.backend.read_with(cx, &mut |src| {
            let policy = src.policy();
            let validator = |a: PortId, b: PortId| src.validate_connection(a, b);
            out = Some(controller.on_port_pointer_down(
                src,
                view,
                port_id,
                pos,
                &policy,
                Some(&validator),
            ));
        });
        if let Some(handle) = &self.pointer_capture {
            let _ = window.capture_pointer(handle, MouseButton::Left);
        }
        if let Some(out) = out {
            self.finish_interaction_output(out, window, cx);
        }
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
                if let Some(cb) = self.on_context_menu.clone()
                    && let Some(canvas_pos) = pos.to_canvas_point(self.view.viewport)
                {
                    cb(canvas_pos, pos, window, cx);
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
        let mut out = None;
        let view = &mut self.view;
        let controller = &mut self.controller;
        self.backend.read_with(cx, &mut |src| {
            let policy = src.policy();
            out = Some(controller.on_canvas_pointer_down(src, view, pos, action, mode, &policy));
        });
        if let Some(handle) = &self.pointer_capture {
            let _ = window.capture_pointer(handle, button);
        }
        if let Some(out) = out {
            self.finish_interaction_output(out, window, cx);
        }
    }

    fn handle_pointer_move(
        &mut self,
        window_pos: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pos = self.geometry.to_view_point(window_pos);
        let vp_size = self.geometry.viewport_size();
        let mut out = None;
        let view = &mut self.view;
        let controller = &mut self.controller;
        self.backend.read_with(cx, &mut |src| {
            let policy = src.policy();
            let validator = |a: PortId, b: PortId| src.validate_connection(a, b);
            out = Some(controller.on_pointer_move(
                src,
                view,
                pos,
                vp_size,
                &policy,
                Some(&validator),
            ));
        });
        if let Some(out) = out {
            self.finish_interaction_output(out, window, cx);
        }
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

        if self.controller.is_idle() {
            return;
        }
        let pos = self.geometry.to_view_point(window_pos);
        let mut out = None;
        let view = &mut self.view;
        let controller = &mut self.controller;
        self.backend.read_with(cx, &mut |src| {
            let policy = src.policy();
            let validator = |a: PortId, b: PortId| src.validate_connection(a, b);
            out = Some(controller.on_pointer_up(src, view, pos, &policy, Some(&validator)));
        });
        if let Some(out) = out {
            self.finish_interaction_output(out, window, cx);
        }
    }

    fn handle_scroll(
        &mut self,
        delta: ScrollDelta,
        position: Point<Pixels>,
        modifiers: Modifiers,
        cx: &mut Context<Self>,
    ) -> ScrollWheelIntent {
        let px_delta = delta.pixel_delta(px(20.0));
        let should_zoom = match self.input.wheel {
            WheelMode::Zoom => !modifiers.shift,
            WheelMode::Pan => modifiers.secondary(cx) || modifiers.control,
        };
        let out = if should_zoom {
            let anchor = self.geometry.to_view_point(position);
            let factor = (-px_delta.y.as_f32() * self.input.wheel_zoom_sensitivity).exp();
            let target = self.view.viewport.zoom * factor;
            self.controller
                .on_wheel_zoom(&mut self.view, anchor, target)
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
                .on_wheel_pan(&mut self.view, ViewDelta::new(dx, dy))
        };
        if out.needs_redraw {
            cx.notify();
        }
        ScrollWheelIntent::handled().stop_propagation()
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

        let mut out = None;
        let view = &mut self.view;
        let controller = &mut self.controller;
        self.backend.read_with(cx, &mut |src| {
            let policy = src.policy();
            out = Some(controller.on_key(src, view, action, &policy));
        });
        if let Some(out) = out {
            cx.stop_propagation();
            self.finish_interaction_output(out, window, cx);
        }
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
            self.backend.update_with(cx, &mut |src| {
                src.apply_changes(&out.changes);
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
        if !self.auto_pan_active || self.controller.is_idle() {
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
        let mut out = None;
        let view = &mut self.view;
        let controller = &mut self.controller;
        self.backend.read_with(cx, &mut |src| {
            let policy = src.policy();
            let validator = |a: PortId, b: PortId| src.validate_connection(a, b);
            out = Some(controller.on_tick(src, view, dt, vp_size, &policy, Some(&validator)));
        });
        if let Some(out) = out {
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
    }

    fn sync_from_source(&mut self, cx: &App) {
        let view = &mut self.view;
        let mut live_nodes: HashMap<NodeId, String> = HashMap::new();
        self.backend.read_with(cx, &mut |src| {
            view.sync_graph(src);
            src.for_each_node(&mut |node| {
                live_nodes.insert(node.id, node.kind.to_owned());
            });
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
        let node_ctx = NodeContext::new(node_id, kind.to_owned(), cx.weak_entity());
        let view = def.create_view(node_ctx, window, cx);
        self.mounted_nodes
            .insert(node_id, (kind.to_owned(), view.clone()));
        Some(view)
    }
}

impl Render for GraphCanvas {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.pointer_capture.is_none() {
            self.pointer_capture = Some(window.new_pointer_capture_handle());
        }
        self.sync_from_source(cx);

        let viewport = self.view.viewport;
        self.geometry.begin_frame(viewport);

        // Snapshot render facts synchronously from backend
        let mut visible_node_specs = Vec::new();
        let mut presentation = Default::default();
        let vp_size = self.geometry.viewport_size();
        let has_bounds = vp_size.is_positive_finite();

        self.backend.read_with(cx, &mut |src| {
            presentation = self.controller.presentation(src, &self.view);
            let visible_ids: Vec<NodeId> = if has_bounds {
                self.view
                    .visible_nodes(src, ViewRect::new(ViewPoint::default(), vp_size), 128.0)
            } else {
                self.view.draw_order.clone()
            };
            for id in visible_ids {
                if let Some(node) = src.node(id)
                    && !node.hidden
                {
                    visible_node_specs.push((
                        id,
                        node.kind.to_owned(),
                        node.pos,
                        node.origin,
                        node.size,
                    ));
                }
            }
        });

        let overview_mode = self
            .overview_zoom_threshold
            .is_some_and(|threshold| viewport.zoom < threshold);

        // Build mounted node elements
        let select_weak = cx.weak_entity();
        let on_node_select: NodeSelectHandler = Rc::new(move |node_id, pos, mods, window, cx| {
            if let Some(canvas) = select_weak.upgrade() {
                canvas.update(cx, |this, cx| {
                    this.handle_node_mouse_down(node_id, pos, mods, window, cx);
                });
            }
        });

        let mut node_elements: Vec<AnyElement> = Vec::with_capacity(visible_node_specs.len());
        for (node_id, kind, pos, origin, explicit_size) in visible_node_specs {
            let drag_offset = if presentation.dragging_nodes.contains(&node_id) {
                presentation.drag_delta
            } else {
                CanvasPoint::default()
            };
            let display_pos = pos.offset(drag_offset);
            let screen = viewport
                .screen_point_for_canvas(display_pos)
                .unwrap_or_default();

            let inner: AnyElement = if overview_mode {
                let title = self
                    .registry
                    .get(&kind)
                    .map_or(kind.as_str(), |d| d.title.as_str());
                let selected = self.view.selection.nodes.contains(&node_id);
                let sz = explicit_size
                    .or_else(|| self.view.measured_node_sizes().get(&node_id).copied())
                    .unwrap_or(self.view.default_node_size);
                div()
                    .w(px(sz.width))
                    .h(px(sz.height))
                    .rounded(px(self.theme.node_radius))
                    .bg(self.theme.node_header_bg)
                    .border_2()
                    .border_color(if selected {
                        self.theme.node_selected_border
                    } else {
                        self.theme.node_border
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_sm()
                    .text_color(self.theme.node_title)
                    .child(title.to_owned())
                    .into_any_element()
            } else if let Some(view) = self.ensure_mounted_node(node_id, &kind, window, cx) {
                view.into_any_element()
            } else {
                div()
                    .p(px(10.0))
                    .rounded(px(self.theme.node_radius))
                    .bg(self.theme.node_bg)
                    .border_1()
                    .border_color(self.theme.edge_preview_invalid)
                    .text_xs()
                    .text_color(self.theme.node_title)
                    .child(format!("Unregistered node: {kind}"))
                    .into_any_element()
            };

            let mut framed = div().child(NodeFrameElement::new(
                node_id,
                pos,
                origin,
                self.geometry.clone(),
                Rc::clone(&on_node_select),
                inner,
            ));
            if let Some(sz) = explicit_size {
                framed = framed.w(px(sz.width)).h(px(sz.height));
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

        // Underlying canvas element: prepaints BEFORE nodes (recording scene_bounds), then paints
        // AFTER ALL nodes have finished prepainting (flushing fresh bounds -> zero-lag edges!).
        let edge_canvas_entity = cx.weak_entity();
        let bridge_pre = self.geometry.clone();
        let bridge_paint = self.geometry.clone();
        let theme = self.theme;
        let edge_cache = Rc::clone(&self.edge_cache);
        let edge_style_resolver = self.edge_style.clone();

        let underlay = canvas(
            move |bounds, _window, _cx| {
                bridge_pre.set_scene_bounds(bounds);
                bounds
            },
            move |bounds, _, window, cx| {
                // 1. Background grid
                if let Some(grid) = theme.grid_size {
                    let vp =
                        CanvasSize::new(bounds.size.width.as_f32(), bounds.size.height.as_f32());
                    if let Some(canvas_entity) = edge_canvas_entity.upgrade() {
                        let vp_transform = canvas_entity.read(cx).view.viewport;
                        let (minor, major) =
                            build_grid_paths(vp, grid, vp_transform, bounds.origin);
                        if let Some(path) = minor {
                            window.paint_path(path, theme.grid_minor);
                        }
                        if let Some(path) = major {
                            window.paint_path(path, theme.grid_major);
                        }
                    }
                }

                // 2. Flush this frame's prepainted node/port geometry and paint all visible edges!
                let Some(canvas_entity) = edge_canvas_entity.upgrade() else {
                    return;
                };

                // Flush measurements and gather routes in one synchronous borrow
                let mut edges_to_paint = Vec::new();
                let mut should_fit = false;
                let mut vp_transform = ViewportTransform::default();

                canvas_entity.update(cx, |this, cx| {
                    vp_transform = this.view.viewport;
                    let view = &mut this.view;
                    let controller = &this.controller;
                    let bridge = &bridge_paint;
                    let resolver = &edge_style_resolver;
                    let mut cache = edge_cache.borrow_mut();

                    this.backend.read_with(cx, &mut |src| {
                        let flushed = bridge.flush_into_view(src, view);
                        if this.fit_on_first_frame && flushed {
                            should_fit = true;
                        }
                        let pres = controller.presentation(src, view);
                        let view_rect = ViewRect::new(
                            ViewPoint::default(),
                            jellyflow::ViewSize::new(
                                bounds.size.width.as_f32(),
                                bounds.size.height.as_f32(),
                            ),
                        );

                        let dragging_active = !pres.dragging_nodes.is_empty();
                        let hidden_reconnecting = pres
                            .connection_preview
                            .as_ref()
                            .and_then(|p| p.reconnecting_edge);

                        let routes = view.visible_edges(src, view_rect);
                        for mut route in routes {
                            if Some(route.edge) == hidden_reconnecting {
                                continue;
                            }
                            if dragging_active
                                && let Some(edge_facts) = src.edge(route.edge)
                                && let Some(updated) =
                                    view.resolve_edge_with_offset(src, edge_facts, |nid| {
                                        if pres.dragging_nodes.contains(&nid) {
                                            pres.drag_delta
                                        } else {
                                            CanvasPoint::default()
                                        }
                                    })
                            {
                                route = updated;
                            }

                            let selected = view.selection.edges.contains(&route.edge);
                            let hovered = pres.hovered_edge == Some(route.edge);
                            let style = if let Some(resolve) = resolver {
                                resolve(route.edge, src, selected, hovered)
                            } else {
                                let color = if selected {
                                    theme.edge_selected
                                } else if hovered {
                                    theme.edge_hover
                                } else {
                                    theme.edge_default
                                };
                                let width = if selected || hovered {
                                    theme.edge_width + 0.75
                                } else {
                                    theme.edge_width
                                };
                                EdgeVisualStyle::solid(color, width)
                                    .with_target_marker(EdgeMarker::Arrow)
                            };

                            let stroke = if dragging_active {
                                build_edge_stroke(&route.path, style, vp_transform, bounds.origin)
                            } else {
                                cache.get_or_build(
                                    route.edge,
                                    &route.path,
                                    style,
                                    vp_transform,
                                    bounds.origin,
                                )
                            };
                            let marker = build_target_marker(
                                &route.path,
                                style.target_marker,
                                style.width * 3.8,
                                vp_transform,
                                bounds.origin,
                            );
                            if let Some(stroke_path) = stroke {
                                edges_to_paint.push((stroke_path, marker, style.color));
                            }
                        }
                    });

                    if should_fit {
                        this.fit_on_first_frame = false;
                        let fit_entity = cx.weak_entity();
                        window.on_next_frame(move |_, cx| {
                            if let Some(e) = fit_entity.upgrade() {
                                e.update(cx, |this, cx| {
                                    this.fit_view(false, cx);
                                });
                            }
                        });
                    }
                });

                for (stroke_path, marker_path, color) in edges_to_paint {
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

        // Overlay canvas: paints ABOVE nodes (alignment guides, marquee rect, active preview wire)
        // AND registers global window mouse-move / mouse-up listeners for smooth dragging outside bounds.
        let overlay_entity = cx.weak_entity();
        let overlay_presentation = presentation.clone();
        let overlay_theme = self.theme;
        let overlay_vp = viewport;

        let overlay = canvas(
            |bounds, _, _| bounds,
            move |bounds, _, window, _cx| {
                // Register global window mouse listeners for move/up so dragging never stalls outside canvas
                let move_entity = overlay_entity.clone();
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                    if phase.bubble()
                        && let Some(entity) = move_entity.upgrade()
                    {
                        entity.update(cx, |this, cx| {
                            if !this.controller.is_idle() || bounds.contains(&ev.position) {
                                this.handle_pointer_move(ev.position, window, cx);
                            }
                        });
                    }
                });
                let up_entity = overlay_entity.clone();
                window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, cx| {
                    if phase.bubble()
                        && let Some(entity) = up_entity.upgrade()
                    {
                        entity.update(cx, |this, cx| {
                            this.handle_pointer_up(ev.position, window, cx);
                        });
                    }
                });

                // Alignment guides
                for guide in &overlay_presentation.alignment_guides {
                    match guide.axis {
                        AlignmentAxis::Vertical => {
                            if let Some(pt) = project_point(
                                CanvasPoint::new(guide.coordinate, 0.0),
                                overlay_vp,
                                bounds.origin,
                            ) {
                                window.paint_quad(fill(
                                    Bounds::new(
                                        point(pt.x, bounds.origin.y),
                                        size(px(1.0), bounds.size.height),
                                    ),
                                    overlay_theme.guide_line,
                                ));
                            }
                        }
                        AlignmentAxis::Horizontal => {
                            if let Some(pt) = project_point(
                                CanvasPoint::new(0.0, guide.coordinate),
                                overlay_vp,
                                bounds.origin,
                            ) {
                                window.paint_quad(fill(
                                    Bounds::new(
                                        point(bounds.origin.x, pt.y),
                                        size(bounds.size.width, px(1.0)),
                                    ),
                                    overlay_theme.guide_line,
                                ));
                            }
                        }
                    }
                }

                // Marquee selection box
                if let Some(rect) = overlay_presentation.marquee_rect
                    && let Some(max) = rect.checked_max()
                    && let (Some(tl), Some(br)) = (
                        project_point(rect.origin, overlay_vp, bounds.origin),
                        project_point(max, overlay_vp, bounds.origin),
                    )
                {
                    let marquee_bounds = Bounds::from_corners(tl, br);
                    window.paint_quad(fill(marquee_bounds, overlay_theme.marquee_fill));
                    window.paint_quad(outline(
                        marquee_bounds,
                        overlay_theme.marquee_border,
                        open_gpui::BorderStyle::Solid,
                    ));
                }

                // Active connection preview wire
                if let Some(preview) = &overlay_presentation.connection_preview
                    && let Some(path) = &preview.path
                {
                    let (color, pattern) = match preview.valid {
                        Some(true) => (overlay_theme.edge_preview_valid, EdgeStrokePattern::Solid),
                        Some(false) => (
                            overlay_theme.edge_preview_invalid,
                            EdgeStrokePattern::Dashed,
                        ),
                        None => (
                            overlay_theme.edge_preview_neutral,
                            EdgeStrokePattern::Dashed,
                        ),
                    };
                    let style = EdgeVisualStyle::solid(color, overlay_theme.edge_width + 0.5)
                        .with_pattern(pattern);
                    if let Some(stroke) = build_edge_stroke(path, style, overlay_vp, bounds.origin)
                    {
                        window.paint_path(stroke, color);
                    }
                }
            },
        )
        .size_full()
        .absolute()
        .inset_0();

        let scroll_weak = cx.weak_entity();
        let mut root = div()
            .id("jellyflow-canvas")
            .relative()
            .size_full()
            .bg(self.theme.background)
            .track_focus(&self.focus_handle)
            .on_any_mouse_down(cx.listener(
                |this, ev: &open_gpui::TargetedEvent<open_gpui::MouseDownEvent>, window, cx| {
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
            .on_scroll(move |ev, _window, cx| {
                let win_ev = ev.window_event();
                if let Some(canvas) = scroll_weak.upgrade() {
                    canvas.update(cx, |this, cx| {
                        this.handle_scroll(win_ev.delta, win_ev.position, win_ev.modifiers, cx)
                    })
                } else {
                    ScrollWheelIntent::allow_default()
                }
            })
            .on_key_down(cx.listener(Self::handle_key_down))
            .on_key_up(cx.listener(|this, ev, _, _| this.handle_key_up(ev)))
            .child(underlay)
            .children(node_elements)
            .child(overlay);

        if let Some(handle) = &self.pointer_capture {
            root = root.track_pointer_capture(handle);
        }

        root.clip_to_border_box()
    }
}
