use std::rc::Rc;

use jellyflow::{
    CanvasSize, GraphStore, GraphTransaction, HandlePosition, NodeId, Port, PortDirection, PortId,
    StoreError,
};
use open_gpui::{
    AnyElement, App, Entity, Hsla, InteractiveElement, IntoElement, MouseButton, ParentElement,
    Styled, WeakEntity, div,
};

use crate::canvas::{CanvasDataSource, GraphCanvas};
use crate::port::{PortHandle, PortShape, labeled_port_row, port_marker};
use crate::theme::GraphTheme;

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

    /// One-line declarative port widget looking up metadata from
    /// [`NodeDef`](super::NodeDef) by `key`.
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
