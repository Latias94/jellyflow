use std::collections::BTreeMap;
use std::rc::Rc;

use jellyflow::{
    CanvasPoint, CanvasSize, GraphStore, GraphTransaction, HandlePosition, NodeId, Port,
    PortCapacity, PortDirection, PortId, StoreError,
};
use open_gpui::{
    AnyElement, AnyView, App, Bounds, Element, ElementId, Entity, GlobalElementId, Hsla,
    InspectorElementId, InteractiveElement, IntoElement, LayoutId, MouseButton, MouseDownEvent,
    ParentElement, Pixels, Point, Render, Styled, WeakEntity, Window, div, px,
};

use crate::canvas::{CanvasDataSource, GraphCanvas};
use crate::layout_cache::SceneGeometryBridge;
use crate::port::{PortHandle, PortShape, labeled_port_row, port_marker};
use crate::theme::GraphTheme;

/// Declarative UI/port specification on a [`NodeDef`].
#[derive(Debug, Clone)]
pub struct PortDef {
    pub key: String,
    pub label: String,
    pub direction: PortDirection,
    pub capacity: PortCapacity,
    pub side: HandlePosition,
    pub shape: PortShape,
    pub color: Option<Hsla>,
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

    /// Instantiates a real [`Port`] with `P::default()` metadata.
    #[must_use]
    pub fn to_port<P: Default>(&self, node: NodeId) -> Port<P> {
        self.to_port_with_data(node, P::default())
    }

    /// Instantiates a real [`Port`] with typed metadata `data`.
    #[must_use]
    pub fn to_port_with_data<P>(&self, node: NodeId, data: P) -> Port<P> {
        Port::with_data(node, self.key.clone(), self.direction, data)
            .with_capacity(self.capacity)
            .with_side(self.side)
    }
}

pub type NodeViewFactory<S> = Rc<dyn Fn(NodeContext<S>, &mut Window, &mut App) -> AnyView>;

/// Single-place node registration combining graph kind, discovery metadata, declarative port
/// metadata, and the retained Open GPUI view factory parameterized on data source `S`.
pub struct NodeDef<S: CanvasDataSource + 'static = GraphStore> {
    pub kind: String,
    pub title: String,
    pub category: Vec<String>,
    pub default_size: Option<CanvasSize>,
    pub ports: Vec<PortDef>,
    view_factory: NodeViewFactory<S>,
}

impl<S: CanvasDataSource + 'static> Clone for NodeDef<S> {
    fn clone(&self) -> Self {
        Self {
            kind: self.kind.clone(),
            title: self.title.clone(),
            category: self.category.clone(),
            default_size: self.default_size,
            ports: self.ports.clone(),
            view_factory: Rc::clone(&self.view_factory),
        }
    }
}

impl<S: CanvasDataSource + 'static> NodeDef<S> {
    /// Creates a node definition for any view `V: Render + 'static` backed by source `S`.
    #[must_use]
    pub fn new<V>(
        kind: impl Into<String>,
        title: impl Into<String>,
        view_factory: impl Fn(NodeContext<S>, &mut Window, &mut App) -> Entity<V> + 'static,
    ) -> Self
    where
        V: Render + 'static,
    {
        Self {
            kind: kind.into(),
            title: title.into(),
            category: Vec::new(),
            default_size: None,
            ports: Vec::new(),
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

    pub(crate) fn create_view(
        &self,
        ctx: NodeContext<S>,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyView {
        (self.view_factory)(ctx, window, cx)
    }
}

/// Registry mapping node `kind` strings to their unified [`NodeDef`].
pub struct NodeRegistry<S: CanvasDataSource + 'static = GraphStore> {
    defs: BTreeMap<String, NodeDef<S>>,
}

impl<S: CanvasDataSource + 'static> Default for NodeRegistry<S> {
    fn default() -> Self {
        Self {
            defs: BTreeMap::new(),
        }
    }
}

impl<S: CanvasDataSource + 'static> Clone for NodeRegistry<S> {
    fn clone(&self) -> Self {
        Self {
            defs: self.defs.clone(),
        }
    }
}

impl<S: CanvasDataSource + 'static> NodeRegistry<S> {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, def: NodeDef<S>) -> &mut Self {
        self.defs.insert(def.kind.clone(), def);
        self
    }

    #[must_use]
    pub fn get(&self, kind: &str) -> Option<&NodeDef<S>> {
        self.defs.get(kind)
    }

    pub fn defs(&self) -> impl Iterator<Item = &NodeDef<S>> {
        self.defs.values()
    }

    /// Case-insensitive ranked search across registered node `title`, `kind`, and `category`
    /// segments (empty query returns all registered definitions in deterministic order).
    #[must_use]
    pub fn search(&self, query: &str) -> Vec<&NodeDef<S>> {
        let needle = query.trim().to_ascii_lowercase();
        if needle.is_empty() {
            return self.defs.values().collect();
        }
        let mut ranked: Vec<(u8, &NodeDef<S>)> = self
            .defs
            .values()
            .filter_map(|def| {
                let title = def.title.to_ascii_lowercase();
                let kind = def.kind.to_ascii_lowercase();
                let rank = if title.starts_with(&needle) {
                    0
                } else if title.contains(&needle) {
                    1
                } else if kind.contains(&needle) {
                    2
                } else if def
                    .category
                    .iter()
                    .any(|c| c.to_ascii_lowercase().contains(&needle))
                {
                    3
                } else {
                    return None;
                };
                Some((rank, def))
            })
            .collect();
        ranked.sort_by(|(ra, a), (rb, b)| {
            ra.cmp(rb)
                .then_with(|| a.title.cmp(&b.title))
                .then_with(|| a.kind.cmp(&b.kind))
        });
        ranked.into_iter().map(|(_, d)| d).collect()
    }
}

/// Strongly typed, zero-copy handle passed into every custom Open GPUI node view.
///
/// Reads and mutates `Entity<S>` directly with zero JSON serialization, queries live port
/// connection state, and renders declarative [`NodeContext::port`] handles.
pub struct NodeContext<S: CanvasDataSource + 'static = GraphStore> {
    node_id: NodeId,
    kind: String,
    source: Entity<S>,
    canvas: WeakEntity<GraphCanvas<S>>,
}

impl<S: CanvasDataSource + 'static> Clone for NodeContext<S> {
    fn clone(&self) -> Self {
        Self {
            node_id: self.node_id,
            kind: self.kind.clone(),
            source: self.source.clone(),
            canvas: self.canvas.clone(),
        }
    }
}

impl<S: CanvasDataSource + 'static> NodeContext<S> {
    pub(crate) fn new(
        node_id: NodeId,
        kind: String,
        source: Entity<S>,
        canvas: WeakEntity<GraphCanvas<S>>,
    ) -> Self {
        Self {
            node_id,
            kind,
            source,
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

    /// Returns the underlying strongly typed data-source entity directly.
    #[must_use]
    pub fn source(&self) -> &Entity<S> {
        &self.source
    }

    /// Reads the strongly typed data source `S` synchronously with zero copying.
    pub fn read_source<R>(&self, cx: &App, f: impl FnOnce(&S) -> R) -> R {
        f(self.source.read(cx))
    }

    /// Mutates the strongly typed data source `S` synchronously and notifies observers.
    pub fn update_source<R>(&self, cx: &mut App, f: impl FnOnce(&mut S) -> R) -> R {
        self.source.update(cx, |src, cx| {
            let out = f(src);
            cx.notify();
            out
        })
    }

    /// Returns whether the node's port with local `key` currently has at least one edge.
    #[must_use]
    pub fn is_port_connected(&self, key: &str, cx: &App) -> bool {
        let src = self.source.read(cx);
        let mut found = None;
        src.for_each_node_port(self.node_id, &mut |p| {
            if p.key.as_ref() == key {
                found = Some(p.id);
            }
        });
        found.is_some_and(|pid| src.is_port_connected(pid))
    }

    /// Returns whether this node is currently selected.
    #[must_use]
    pub fn is_selected(&self, cx: &App) -> bool {
        self.canvas
            .upgrade()
            .is_some_and(|c| c.read(cx).is_node_selected(self.node_id))
    }

    /// Returns all real ports currently attached to this node `(PortId, key, direction)`.
    #[must_use]
    pub fn ports(&self, cx: &App) -> Vec<(PortId, String, PortDirection)> {
        let src = self.source.read(cx);
        let mut out = Vec::new();
        src.for_each_node_port(self.node_id, &mut |p| {
            out.push((p.id, p.key.into_owned(), p.direction));
        });
        out
    }

    /// Returns the active explicit or live-resizing size for this node, if any.
    #[must_use]
    pub fn explicit_size(&self, cx: &App) -> Option<CanvasSize> {
        self.canvas
            .upgrade()
            .and_then(|c| c.read(cx).active_node_size(self.node_id, cx))
    }

    /// Returns the active [`GraphTheme`] of the hosting canvas.
    #[must_use]
    pub fn theme(&self, cx: &App) -> GraphTheme {
        self.canvas
            .upgrade()
            .map_or_else(GraphTheme::default, |c| c.read(cx).theme())
    }

    /// One-line declarative port widget looking up metadata from [`NodeDef`] by `key`.
    #[must_use]
    pub fn port(&self, key: &str, cx: &App) -> AnyElement {
        let Some(canvas) = self.canvas.upgrade() else {
            return div().into_any_element();
        };
        let src = self.source.read(cx);
        let mut found = None;
        src.for_each_node_port(self.node_id, &mut |p| {
            if p.key.as_ref() == key {
                found = Some((p.id, p.direction, p.side, p.resolved_side()));
            }
        });
        let Some((port_id, direction, explicit_side, resolved_side)) = found else {
            return div().into_any_element();
        };
        let canvas_ref = canvas.read(cx);
        let def = canvas_ref
            .registry()
            .get(&self.kind)
            .and_then(|d| d.port_def(key));
        let label = def.map_or(key, |d| d.label.as_str());
        let color = def.and_then(|d| d.color);
        let shape = def.map_or(PortShape::Circle, |d| d.shape);
        // Explicit Port::side from the authoritative graph model wins over PortDef default side.
        let side = explicit_side
            .or_else(|| def.map(|d| d.side))
            .unwrap_or(resolved_side);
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
        let theme = canvas_ref.theme();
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
        let theme = canvas_ref.theme();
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
            .child(child)
            .into_any_element()
    }
}

/// Zero-copy typed convenience methods when the canvas is backed by [`GraphStore`].
impl<N, E, P> NodeContext<GraphStore<N, E, P>>
where
    N: Clone + 'static,
    E: Clone + Default + 'static,
    P: Clone + 'static,
{
    /// Borrows this node's strongly typed payload `&N` directly without cloning or serialization.
    #[must_use]
    pub fn node_data<'a>(&self, cx: &'a App) -> Option<&'a N> {
        self.source
            .read(cx)
            .graph()
            .nodes
            .get(&self.node_id)
            .map(|n| &n.data)
    }

    /// Mutates this node's typed payload `N` as one undoable step.
    pub fn update_node_data<R>(&self, cx: &mut App, f: impl FnOnce(&mut N) -> R) -> Option<R> {
        let node_id = self.node_id;
        self.update_source(cx, |store| store.update_node_data(node_id, f).ok())
    }

    /// Mutates this node's typed payload `N` while coalescing consecutive edits with the same key.
    pub fn update_node_data_coalesced<R>(
        &self,
        cx: &mut App,
        coalesce_key: impl Into<String>,
        f: impl FnOnce(&mut N) -> R,
    ) -> Option<R> {
        let node_id = self.node_id;
        self.update_source(cx, |store| {
            store
                .update_node_data_coalesced(node_id, coalesce_key, f)
                .ok()
        })
    }

    /// Executes an atomic multi-op transaction (e.g. mutating node data + adding a dynamic port)
    /// as one single undo step.
    pub fn transaction<R>(
        &self,
        cx: &mut App,
        f: impl FnOnce(&mut GraphTransaction<'_, N, E, P>) -> Result<R, StoreError>,
    ) -> Result<R, StoreError> {
        self.update_source(cx, |store| store.transaction(f))
    }

    /// Dynamically adds a real port to this node.
    pub fn add_port(&self, mut port: Port<P>, cx: &mut App) {
        port.node = self.node_id;
        let _ = self.update_source(cx, |store| store.add_port(port));
    }

    /// Dynamically removes a real port (and its incident edges) from this node.
    pub fn remove_port(&self, port_id: PortId, cx: &mut App) {
        let _ = self.update_source(cx, |store| store.remove_port(port_id));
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
    ///
    /// Clicking anywhere inside the body or footer bubbles to `NodeFrameElement` (which selects
    /// and raises the node without stealing focus from inner inputs or starting a card drag).
    #[must_use]
    pub fn build<S: CanvasDataSource + 'static>(
        self,
        ctx: &NodeContext<S>,
        cx: &App,
    ) -> AnyElement {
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

        let mut body = div().flex().flex_col().flex_1().gap(px(8.0)).p(px(10.0));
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

        if let Some(sz) = ctx.explicit_size(cx) {
            card = card.w(px(sz.width)).h(px(sz.height));
        } else if let Some(width) = self.width {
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

/// Optional styled backdrop frame helper for spatial group/comment nodes (`Node::group_frame`).
///
/// Renders a translucent tinted container with a draggable header strip so dragging the header
/// carries contained higher-`z_index` nodes (or hold `Alt`/`Option` to move the frame alone).
pub struct GroupFrame {
    title: String,
    badge: Option<String>,
    accent: Option<Hsla>,
    header_action: Option<AnyElement>,
}

impl GroupFrame {
    #[must_use]
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            badge: None,
            accent: None,
            header_action: None,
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
    pub fn header_action(mut self, el: impl IntoElement) -> Self {
        self.header_action = Some(el.into_any_element());
        self
    }

    #[must_use]
    pub fn build<S: CanvasDataSource + 'static>(
        self,
        ctx: &NodeContext<S>,
        cx: &App,
    ) -> AnyElement {
        let theme = ctx.theme(cx);
        let selected = ctx.is_selected(cx);
        let accent = self.accent.unwrap_or(theme.node_selected_border);
        let border_color = if selected {
            theme.node_selected_border
        } else {
            accent.opacity(0.42)
        };
        let sz = ctx
            .explicit_size(cx)
            .unwrap_or(CanvasSize::new(360.0, 220.0));

        let mut header_left = div().flex().items_center().gap(px(6.0)).child(
            div()
                .text_xs()
                .text_color(theme.node_title)
                .child(self.title),
        );
        if let Some(badge) = self.badge {
            header_left = header_left.child(
                div()
                    .px(px(5.0))
                    .py(px(1.0))
                    .rounded(px(4.0))
                    .bg(accent.opacity(0.22))
                    .text_xs()
                    .text_color(accent)
                    .child(badge),
            );
        }

        let mut header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .px(px(10.0))
            .py(px(6.0))
            .bg(accent.opacity(0.16))
            .border_b_1()
            .border_color(border_color)
            .child(header_left);
        if let Some(action) = self.header_action {
            header = header.child(
                div()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(action),
            );
        }

        div()
            .w(px(sz.width))
            .h(px(sz.height))
            .flex()
            .flex_col()
            .rounded(px(theme.node_radius + 2.0))
            .bg(accent.opacity(0.06))
            .border_1()
            .border_color(border_color)
            .overflow_hidden()
            .child(ctx.drag_handle(header, cx))
            .child(div().flex_1())
            .into_any_element()
    }
}

pub(crate) type NodeSelectHandler =
    Rc<dyn Fn(NodeId, Point<Pixels>, open_gpui::Modifiers, &mut Window, &mut App)>;

/// Thin wrapper element placed around every mounted node view inside `GraphCanvas` to record
/// canonical post-layout bounds into [`SceneGeometryBridge`] during `prepaint` and select/raise
/// the node on left-click without stealing focus from inner inputs or starting a card drag.
pub(crate) struct NodeFrameElement {
    node: NodeId,
    canonical_pos: CanvasPoint,
    origin: (f32, f32),
    overview_mode: bool,
    is_backdrop: bool,
    bridge: SceneGeometryBridge,
    on_select: NodeSelectHandler,
    child: Option<AnyElement>,
}

impl NodeFrameElement {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        node: NodeId,
        canonical_pos: CanvasPoint,
        origin: (f32, f32),
        overview_mode: bool,
        is_backdrop: bool,
        bridge: SceneGeometryBridge,
        on_select: NodeSelectHandler,
        child: impl IntoElement,
    ) -> Self {
        Self {
            node,
            canonical_pos,
            origin,
            overview_mode,
            is_backdrop,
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
        let raw = self.node.as_u128();
        Some(ElementId::from((raw as u64) ^ ((raw >> 64) as u64)))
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
        // Record node BEFORE prepainting children so child PortHandles attach to this node.
        self.bridge.record_node(
            self.node,
            self.canonical_pos,
            self.origin,
            bounds,
            self.overview_mode,
        );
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
        // Backdrop group/comment frames (z_index < 0) paint underneath resting edges, so let
        // empty-interior left clicks bubble through to the canvas (for edge picking, marquee
        // selection inside groups, and zero-drag backdrop selection on release).
        if !self.is_backdrop {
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
        }
        child.paint(window, cx);
    }
}
