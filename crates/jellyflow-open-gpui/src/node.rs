use std::collections::BTreeMap;
use std::rc::Rc;

use jellyflow::{
    CanvasPoint, CanvasSize, Graph, HandlePosition, Node, NodeId, Port, PortCapacity,
    PortDirection, PortId,
};
use open_gpui::{
    AnyElement, AnyView, App, Bounds, Element, ElementId, GlobalElementId, Hsla,
    InspectorElementId, InteractiveElement, IntoElement, LayoutId, MouseButton, MouseDownEvent,
    ParentElement, Pixels, Point, Render, Styled, WeakEntity, Window, div, px,
};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::canvas::GraphCanvas;
use crate::layout_cache::SceneGeometryBridge;
use crate::port::{PortHandle, PortShape, labeled_port_row, port_marker};
use crate::theme::GraphTheme;

/// Declarative definition of one port on a [`NodeDef`].
#[derive(Debug, Clone)]
pub struct PortDef {
    pub key: String,
    pub label: String,
    pub direction: PortDirection,
    pub capacity: PortCapacity,
    pub side: HandlePosition,
    pub shape: PortShape,
    pub color: Option<Hsla>,
    pub data: Value,
}

impl PortDef {
    #[must_use]
    pub fn input(key: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            direction: PortDirection::In,
            capacity: PortCapacity::Single,
            side: HandlePosition::Left,
            shape: PortShape::Circle,
            color: None,
            data: Value::Null,
        }
    }

    #[must_use]
    pub fn output(key: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            direction: PortDirection::Out,
            capacity: PortCapacity::Multi,
            side: HandlePosition::Right,
            shape: PortShape::Circle,
            color: None,
            data: Value::Null,
        }
    }

    #[must_use]
    pub const fn with_capacity(mut self, capacity: PortCapacity) -> Self {
        self.capacity = capacity;
        self
    }

    #[must_use]
    pub const fn with_side(mut self, side: HandlePosition) -> Self {
        self.side = side;
        self
    }

    #[must_use]
    pub const fn with_shape(mut self, shape: PortShape) -> Self {
        self.shape = shape;
        self
    }

    #[must_use]
    pub const fn with_color(mut self, color: Hsla) -> Self {
        self.color = Some(color);
        self
    }

    #[must_use]
    pub fn with_data(mut self, data: Value) -> Self {
        self.data = data;
        self
    }
}

pub type NodeViewFactory = Rc<dyn Fn(NodeContext, &mut Window, &mut App) -> AnyView>;

/// Single-place node registration combining graph semantics, discovery metadata, default typed
/// data, default ports, and the Open GPUI retained view factory.
#[derive(Clone)]
pub struct NodeDef {
    pub kind: String,
    pub title: String,
    pub category: Vec<String>,
    pub default_size: Option<CanvasSize>,
    pub ports: Vec<PortDef>,
    default_data: Rc<dyn Fn() -> Value>,
    view_factory: NodeViewFactory,
}

impl NodeDef {
    /// Creates a node definition with typed default data `D: Serialize`.
    #[must_use]
    pub fn new<D, V>(
        kind: impl Into<String>,
        title: impl Into<String>,
        default_data: D,
        view_factory: impl Fn(NodeContext, &mut Window, &mut App) -> open_gpui::Entity<V> + 'static,
    ) -> Self
    where
        D: Clone + Serialize + 'static,
        V: Render + 'static,
    {
        Self {
            kind: kind.into(),
            title: title.into(),
            category: Vec::new(),
            default_size: None,
            ports: Vec::new(),
            default_data: Rc::new(move || {
                serde_json::to_value(default_data.clone()).unwrap_or(Value::Null)
            }),
            view_factory: Rc::new(move |ctx, window, cx| {
                AnyView::from(view_factory(ctx, window, cx))
            }),
        }
    }

    #[must_use]
    pub fn category(mut self, path: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.category = path.into_iter().map(Into::into).collect();
        self
    }

    #[must_use]
    pub const fn size(mut self, width: f32, height: f32) -> Self {
        self.default_size = Some(CanvasSize::new(width, height));
        self
    }

    #[must_use]
    pub fn port(mut self, port: PortDef) -> Self {
        self.ports.push(port);
        self
    }

    #[must_use]
    pub fn input(self, key: impl Into<String>, label: impl Into<String>) -> Self {
        self.port(PortDef::input(key, label))
    }

    #[must_use]
    pub fn output(self, key: impl Into<String>, label: impl Into<String>) -> Self {
        self.port(PortDef::output(key, label))
    }

    #[must_use]
    pub fn port_def(&self, key: &str) -> Option<&PortDef> {
        self.ports.iter().find(|p| p.key == key)
    }

    /// Instantiates a fresh `(Node<Value>, Vec<Port>)` at `pos` with this definition's defaults.
    #[must_use]
    pub fn instantiate(&self, pos: CanvasPoint) -> (Node<Value>, Vec<Port>) {
        let mut node = Node::new(self.kind.clone(), pos, (self.default_data)());
        node.size = self.default_size;
        let node_id = node.id;
        let ports = self
            .ports
            .iter()
            .map(|p| {
                Port::new(node_id, p.key.clone(), p.direction)
                    .with_capacity(p.capacity)
                    .with_side(p.side)
                    .with_data(p.data.clone())
            })
            .collect();
        (node, ports)
    }

    pub(crate) fn create_view(
        &self,
        ctx: NodeContext,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyView {
        (self.view_factory)(ctx, window, cx)
    }
}

/// Registry mapping node `kind` strings to their unified [`NodeDef`].
#[derive(Default, Clone)]
pub struct NodeRegistry {
    defs: BTreeMap<String, NodeDef>,
}

impl NodeRegistry {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, def: NodeDef) -> &mut Self {
        self.defs.insert(def.kind.clone(), def);
        self
    }

    #[must_use]
    pub fn get(&self, kind: &str) -> Option<&NodeDef> {
        self.defs.get(kind)
    }

    pub fn defs(&self) -> impl Iterator<Item = &NodeDef> {
        self.defs.values()
    }

    /// Convenience helper to instantiate a registered kind directly into a [`Graph`].
    pub fn spawn_into(&self, graph: &mut Graph, kind: &str, pos: CanvasPoint) -> Option<NodeId> {
        let def = self.defs.get(kind)?;
        let (node, ports) = def.instantiate(pos);
        let id = graph.add_node(node);
        for port in ports {
            graph.add_port(port);
        }
        Some(id)
    }
}

/// Ergonomic handle passed into every custom Open GPUI node view.
///
/// Gives synchronous typed reads/writes, port connection queries, dynamic port CRUD, and one-line
/// declarative [`NodeContext::port`] rendering.
#[derive(Clone)]
pub struct NodeContext {
    node_id: NodeId,
    kind: String,
    canvas: WeakEntity<GraphCanvas>,
}

impl NodeContext {
    pub(crate) fn new(node_id: NodeId, kind: String, canvas: WeakEntity<GraphCanvas>) -> Self {
        Self {
            node_id,
            kind,
            canvas,
        }
    }

    #[must_use]
    pub const fn node_id(&self) -> NodeId {
        self.node_id
    }

    #[must_use]
    pub fn kind(&self) -> &str {
        &self.kind
    }

    /// Reads and deserializes this node's typed data `D`.
    #[must_use]
    pub fn data<D: DeserializeOwned>(&self, cx: &App) -> Option<D> {
        let raw = self.raw_data(cx)?;
        serde_json::from_value(raw).ok()
    }

    /// Reads this node's raw JSON data.
    #[must_use]
    pub fn raw_data(&self, cx: &App) -> Option<Value> {
        let canvas = self.canvas.upgrade()?;
        canvas.read(cx).read_node_data_cloned(self.node_id, cx)
    }

    /// Synchronously mutates this node's typed data `D` as one undoable step.
    pub fn update_data<D: Serialize + DeserializeOwned>(
        &self,
        cx: &mut App,
        mut f: impl FnMut(&mut D),
    ) {
        self.update_data_inner(cx, None, &mut f);
    }

    /// Synchronously mutates this node's typed data `D` while coalescing consecutive edits sharing
    /// `coalesce_key` (ideal for text inputs and number sliders).
    pub fn update_data_coalesced<D: Serialize + DeserializeOwned>(
        &self,
        cx: &mut App,
        coalesce_key: &str,
        mut f: impl FnMut(&mut D),
    ) {
        self.update_data_inner(cx, Some(coalesce_key), &mut f);
    }

    fn update_data_inner<D: Serialize + DeserializeOwned>(
        &self,
        cx: &mut App,
        coalesce_key: Option<&str>,
        f: &mut dyn FnMut(&mut D),
    ) {
        let Some(canvas) = self.canvas.upgrade() else {
            return;
        };
        let node_id = self.node_id;
        canvas.update(cx, |canvas, cx| {
            canvas.update_node_data(node_id, coalesce_key, cx, &mut |raw| {
                if let Ok(mut typed) = serde_json::from_value::<D>(raw.clone()) {
                    f(&mut typed);
                    if let Ok(next) = serde_json::to_value(&typed) {
                        *raw = next;
                    }
                }
            });
        });
    }

    /// Returns whether the node's port with local `key` currently has at least one edge.
    #[must_use]
    pub fn is_port_connected(&self, key: &str, cx: &App) -> bool {
        let Some(canvas) = self.canvas.upgrade() else {
            return false;
        };
        canvas.read(cx).is_port_key_connected(self.node_id, key, cx)
    }

    /// Returns whether this node is currently selected.
    #[must_use]
    pub fn is_selected(&self, cx: &App) -> bool {
        let Some(canvas) = self.canvas.upgrade() else {
            return false;
        };
        canvas
            .read(cx)
            .view()
            .selection
            .nodes
            .contains(&self.node_id)
    }

    /// Returns all real ports currently attached to this node `(PortId, key, direction)`.
    #[must_use]
    pub fn ports(&self, cx: &App) -> Vec<(PortId, String, PortDirection)> {
        let Some(canvas) = self.canvas.upgrade() else {
            return Vec::new();
        };
        canvas.read(cx).node_ports_summary(self.node_id, cx)
    }

    /// Dynamically adds a real port to this node (e.g. a new Condition branch or Blueprint pin).
    pub fn add_port(&self, mut port: Port, cx: &mut App) {
        port.node = self.node_id;
        if let Some(canvas) = self.canvas.upgrade() {
            canvas.update(cx, |canvas, cx| canvas.add_port(port, cx));
        }
    }

    /// Dynamically removes a real port (and its incident edges) from this node.
    pub fn remove_port(&self, port_id: PortId, cx: &mut App) {
        if let Some(canvas) = self.canvas.upgrade() {
            canvas.update(cx, |canvas, cx| canvas.remove_port(port_id, cx));
        }
    }

    /// Returns the active [`GraphTheme`] of the hosting canvas.
    #[must_use]
    pub fn theme(&self, cx: &App) -> GraphTheme {
        self.canvas
            .upgrade()
            .map_or_else(GraphTheme::default, |c| *c.read(cx).theme())
    }

    /// One-line declarative port widget looking up metadata from [`NodeDef`] by `key`.
    #[must_use]
    pub fn port(&self, key: &str, cx: &App) -> AnyElement {
        let Some(canvas) = self.canvas.upgrade() else {
            return div().into_any_element();
        };
        let canvas_ref = canvas.read(cx);
        let Some((port_id, direction, side)) = canvas_ref.find_port(self.node_id, key, cx) else {
            return div().into_any_element();
        };
        let def = canvas_ref
            .registry()
            .get(&self.kind)
            .and_then(|d| d.port_def(key));
        let label = def.map_or(key, |d| d.label.as_str());
        let color = def.and_then(|d| d.color);
        let shape = def.map_or(PortShape::Circle, |d| d.shape);
        let side = def.map_or(side, |d| d.side);
        self.render_port_element(port_id, direction, label, side, shape, color, cx)
    }

    /// Renders a declarative labeled port by explicit [`PortId`] (useful for dynamic ports).
    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub fn port_by_id(
        &self,
        port_id: PortId,
        direction: PortDirection,
        label: &str,
        side: HandlePosition,
        shape: PortShape,
        color: Option<Hsla>,
        cx: &App,
    ) -> AnyElement {
        self.render_port_element(port_id, direction, label, side, shape, color, cx)
    }

    fn port_press_handler(&self) -> crate::port::PortMouseDownHandler {
        let weak = self.canvas.clone();
        Rc::new(move |port_id, win_pos, window, cx| {
            if let Some(canvas) = weak.upgrade() {
                canvas.update(cx, |this, cx| {
                    this.handle_port_mouse_down(port_id, win_pos, window, cx);
                });
            }
        })
    }

    /// Renders just the interactive port handle marker without a text label.
    #[must_use]
    pub fn port_handle_only(
        &self,
        port_id: PortId,
        side: HandlePosition,
        shape: PortShape,
        color: Option<Hsla>,
        cx: &App,
    ) -> AnyElement {
        let Some(canvas) = self.canvas.upgrade() else {
            return div().into_any_element();
        };
        let canvas_ref = canvas.read(cx);
        let theme = *canvas_ref.theme();
        let state = canvas_ref.port_visual_state(port_id, cx);
        let marker = port_marker(&theme, color, shape, state);
        let handle = PortHandle::new(
            self.node_id,
            port_id,
            side,
            theme.port_hit_diameter,
            canvas_ref.geometry_bridge(),
            self.port_press_handler(),
            marker,
        );
        handle.into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_port_element(
        &self,
        port_id: PortId,
        direction: PortDirection,
        label: &str,
        side: HandlePosition,
        shape: PortShape,
        color: Option<Hsla>,
        cx: &App,
    ) -> AnyElement {
        let Some(canvas) = self.canvas.upgrade() else {
            return div().into_any_element();
        };
        let canvas_ref = canvas.read(cx);
        let theme = *canvas_ref.theme();
        let state = canvas_ref.port_visual_state(port_id, cx);
        let marker = port_marker(&theme, color, shape, state);
        let handle = PortHandle::new(
            self.node_id,
            port_id,
            side,
            theme.port_hit_diameter,
            canvas_ref.geometry_bridge(),
            self.port_press_handler(),
            marker,
        );
        labeled_port_row(direction, label, handle, &theme)
    }

    /// Wraps a header/grip element so dragging it moves the node, while interactive widgets placed
    /// in the node body stay isolated via standard GPUI event propagation.
    #[must_use]
    pub fn drag_handle(&self, child: impl IntoElement, _cx: &App) -> AnyElement {
        if self.canvas.upgrade().is_none() {
            return child.into_any_element();
        }
        let node_id = self.node_id;
        let weak = self.canvas.clone();
        div()
            .cursor_grab()
            .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                let win_ev = ev.window_event();
                if let Some(canvas) = weak.upgrade() {
                    cx.stop_propagation();
                    canvas.update(cx, |c, cx| {
                        c.handle_node_mouse_down(
                            node_id,
                            win_ev.position,
                            win_ev.modifiers,
                            window,
                            cx,
                        );
                    });
                }
            })
            .child(child)
            .into_any_element()
    }
}

/// Optional styled node card helper for fast, consistent custom node authoring.
pub struct NodeCard {
    title: String,
    badge: Option<String>,
    accent: Option<Hsla>,
    width: Option<f32>,
    header_action: Option<AnyElement>,
    rows: Vec<AnyElement>,
    footer: Option<AnyElement>,
}

impl NodeCard {
    #[must_use]
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            badge: None,
            accent: None,
            width: None,
            header_action: None,
            rows: Vec::new(),
            footer: None,
        }
    }

    #[must_use]
    pub fn badge(mut self, badge: impl Into<String>) -> Self {
        self.badge = Some(badge.into());
        self
    }

    #[must_use]
    pub const fn accent(mut self, color: Hsla) -> Self {
        self.accent = Some(color);
        self
    }

    #[must_use]
    pub const fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    #[must_use]
    pub fn header_action(mut self, el: impl IntoElement) -> Self {
        self.header_action = Some(el.into_any_element());
        self
    }

    #[must_use]
    pub fn row(mut self, el: impl IntoElement) -> Self {
        self.rows.push(el.into_any_element());
        self
    }

    #[must_use]
    pub fn footer(mut self, el: impl IntoElement) -> Self {
        self.footer = Some(el.into_any_element());
        self
    }

    /// Finishes the card using `ctx` for theme, selection border, and header drag handle.
    #[must_use]
    pub fn build(self, ctx: &NodeContext, cx: &App) -> AnyElement {
        let theme = ctx.theme(cx);
        let selected = ctx.is_selected(cx);
        let border_color = if selected {
            theme.node_selected_border
        } else {
            theme.node_border
        };

        let mut header_left = div().flex().items_center().gap(px(6.0)).child(
            div()
                .text_sm()
                .text_color(theme.node_title)
                .child(self.title),
        );
        if let Some(badge) = self.badge {
            header_left = header_left.child(
                div()
                    .px(px(6.0))
                    .py(px(1.0))
                    .rounded(px(4.0))
                    .bg(self.accent.unwrap_or(theme.port_border).opacity(0.22))
                    .text_xs()
                    .text_color(self.accent.unwrap_or(theme.node_title))
                    .child(badge),
            );
        }

        let mut header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .px(px(10.0))
            .py(px(7.0))
            .bg(theme.node_header_bg)
            .border_b_1()
            .border_color(theme.node_border)
            .child(header_left);
        if let Some(action) = self.header_action {
            header = header.child(
                div()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(action),
            );
        }

        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(10.0))
            // Keep interactive widgets inside body from starting a canvas pan/marquee if clicked
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        for row in self.rows {
            body = body.child(row);
        }

        let mut card = div()
            .flex()
            .flex_col()
            .rounded(px(theme.node_radius))
            .bg(theme.node_bg)
            .border_1()
            .border_color(border_color)
            .overflow_hidden()
            .child(ctx.drag_handle(header, cx))
            .child(body);

        if let Some(width) = self.width {
            card = card.w(px(width));
        }
        if let Some(footer) = self.footer {
            card = card.child(
                div()
                    .px(px(10.0))
                    .py(px(6.0))
                    .border_t_1()
                    .border_color(theme.node_border)
                    .text_xs()
                    .text_color(theme.node_muted)
                    .child(footer),
            );
        }
        card.into_any_element()
    }
}

pub(crate) type NodeSelectHandler =
    Rc<dyn Fn(NodeId, Point<Pixels>, open_gpui::Modifiers, &mut Window, &mut App)>;

/// Thin wrapper element placed around every mounted node view inside `GraphCanvas` to record
/// canonical post-layout bounds into [`SceneGeometryBridge`] during `prepaint`.
pub(crate) struct NodeFrameElement {
    node: NodeId,
    canonical_pos: CanvasPoint,
    origin: (f32, f32),
    bridge: SceneGeometryBridge,
    on_select: NodeSelectHandler,
    child: Option<AnyElement>,
}

impl NodeFrameElement {
    pub fn new(
        node: NodeId,
        canonical_pos: CanvasPoint,
        origin: (f32, f32),
        bridge: SceneGeometryBridge,
        on_select: NodeSelectHandler,
        child: impl IntoElement,
    ) -> Self {
        Self {
            node,
            canonical_pos,
            origin,
            bridge,
            on_select,
            child: Some(child.into_any_element()),
        }
    }
}

impl Element for NodeFrameElement {
    type RequestLayoutState = AnyElement;
    type PrepaintState = open_gpui::Hitbox;

    fn id(&self) -> Option<ElementId> {
        Some(ElementId::from(self.node.as_u128() as u64))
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
        let mut child = self.child.take().expect("node frame child present");
        let layout_id = child.request_layout(window, cx);
        (layout_id, child)
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        child: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        // Record node BEFORE prepainting children so child PortHandles can attach to this node!
        self.bridge
            .record_node(self.node, self.canonical_pos, self.origin, bounds);
        let hitbox = window.insert_hitbox(bounds, open_gpui::HitboxBehavior::Normal);
        child.prepaint(window, cx);
        hitbox
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        child: &mut Self::RequestLayoutState,
        hitbox: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let node = self.node;
        let hitbox = hitbox.clone();
        let on_select = Rc::clone(&self.on_select);
        window.on_mouse_event(
            move |event: &MouseDownEvent, phase, window: &mut Window, cx: &mut App| {
                if phase.bubble()
                    && event.button == MouseButton::Left
                    && hitbox.is_mouse_event_target(window)
                {
                    cx.stop_propagation();
                    on_select(node, event.position, event.modifiers, window, cx);
                }
            },
        );
        child.paint(window, cx);
    }
}
