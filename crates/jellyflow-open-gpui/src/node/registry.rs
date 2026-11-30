use std::collections::BTreeMap;
use std::rc::Rc;

use jellyflow::{
    CanvasSize, GraphStore, HandlePosition, NodeId, Port, PortCapacity, PortDirection,
};
use open_gpui::{AnyView, App, Entity, Hsla, Render, Window};

use crate::canvas::CanvasDataSource;
use crate::port::PortShape;

use super::context::NodeContext;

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
