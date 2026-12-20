use std::collections::{BTreeMap, BTreeSet, HashMap};

use jellyflow::{
    CanvasSize, CanvasView, EdgeEndpointPosition, EdgeId, Graph, GraphSource, GraphStore,
    HandlePosition, NodeFacts, NodeId, PortId,
};

/// Bulk port enumeration for [`LayoutGeometry::from_view`].
///
/// [`Graph`] and [`GraphStore`] visit their port tables once. Custom sources can use the default
/// per-node adapter or override it with a bulk traversal of their own port storage.
pub trait LayoutPortSource: GraphSource {
    fn for_each_port(&self, visit: &mut dyn FnMut(NodeId, PortId)) {
        self.for_each_node(&mut |node| {
            self.for_each_node_port(node.id, &mut |port| visit(node.id, port.id));
        });
    }
}

impl<N, E, P> LayoutPortSource for Graph<N, E, P> {
    fn for_each_port(&self, visit: &mut dyn FnMut(NodeId, PortId)) {
        for port in self.ports.values() {
            visit(port.node, port.id);
        }
    }
}

impl<N, E, P> LayoutPortSource for GraphStore<N, E, P> {
    fn for_each_port(&self, visit: &mut dyn FnMut(NodeId, PortId)) {
        self.graph().for_each_port(visit);
    }
}

impl<N, E, P> LayoutPortSource for jellyflow::TransactionSource<'_, N, E, P> {
    fn for_each_port(&self, visit: &mut dyn FnMut(NodeId, PortId)) {
        self.for_each_port(visit);
    }
}

/// View measurements and visibility used for placement, fitting, and obstacle routing.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct LayoutGeometry {
    pub default_node_size: CanvasSize,
    pub node_sizes: BTreeMap<NodeId, CanvasSize>,
    /// Measured canvas sizes for labels that Shoal should reserve space for.
    pub edge_label_sizes: HashMap<EdgeId, CanvasSize>,
    /// Exact measured canvas contacts and outward sides.
    pub port_anchors: HashMap<PortId, EdgeEndpointPosition>,
    /// Measured offsets along port faces, normalized to `0.0..=1.0`.
    pub port_ratios: HashMap<PortId, f32>,
    /// Effective view visibility, independent of viewport clipping. `None` uses document visibility.
    pub visible_nodes: Option<BTreeSet<NodeId>>,
}

impl Default for LayoutGeometry {
    fn default() -> Self {
        Self {
            default_node_size: CanvasSize::new(220.0, 120.0),
            node_sizes: BTreeMap::new(),
            edge_label_sizes: HashMap::new(),
            port_anchors: HashMap::new(),
            port_ratios: HashMap::new(),
            visible_nodes: None,
        }
    }
}

impl LayoutGeometry {
    /// Capture canonical sizes for document edits without importing view-local visibility.
    #[must_use]
    pub fn sizes_from_view(view: &CanvasView) -> Self {
        Self {
            default_node_size: view.default_node_size(),
            node_sizes: view.measured_node_sizes(),
            ..Self::default()
        }
    }

    /// Captures canonical measurements, measured port contacts, and effective fold and focus
    /// visibility. Synchronize `view` with `source` before calling this method.
    #[must_use]
    pub fn from_view<S: LayoutPortSource + ?Sized>(source: &S, view: &CanvasView) -> Self {
        let mut geometry = Self::from_view_nodes(source, view);
        let mut ports_by_node: HashMap<NodeId, Vec<PortId>> = HashMap::new();
        source.for_each_port(&mut |node, port| ports_by_node.entry(node).or_default().push(port));
        for (node, ports) in ports_by_node {
            if !view.is_node_effectively_visible(node) {
                continue;
            }
            let Some(rect) = view.node_rect(source, node) else {
                continue;
            };
            for port in ports {
                let Some(measured) = view.port_geometry(port).filter(|geom| geom.node == node)
                else {
                    continue;
                };
                let anchor = measured.anchor;
                let (offset, length) = match anchor.position {
                    HandlePosition::Left | HandlePosition::Right => {
                        (anchor.point.y - rect.top(), rect.size.height)
                    }
                    HandlePosition::Top | HandlePosition::Bottom => {
                        (anchor.point.x - rect.left(), rect.size.width)
                    }
                };
                let ratio = (offset / length).clamp(0.0, 1.0);
                if anchor.point.is_finite() && ratio.is_finite() {
                    geometry.port_anchors.insert(port, anchor);
                    geometry.port_ratios.insert(port, ratio);
                }
            }
        }
        geometry
    }

    pub(crate) fn from_view_nodes<S: GraphSource + ?Sized>(source: &S, view: &CanvasView) -> Self {
        let mut visible = Vec::new();
        source.for_each_node(&mut |node| {
            if !node.hidden && view.is_node_effectively_visible(node.id) {
                visible.push(node.id);
            }
        });
        Self {
            visible_nodes: Some(visible.into_iter().collect()),
            ..Self::sizes_from_view(view)
        }
    }

    pub(crate) fn nodes_only(&self) -> Self {
        Self {
            default_node_size: self.default_node_size,
            node_sizes: self.node_sizes.clone(),
            visible_nodes: self.visible_nodes.clone(),
            ..Self::default()
        }
    }

    pub(crate) fn is_visible(&self, node: &NodeFacts<'_>) -> bool {
        !node.hidden
            && self
                .visible_nodes
                .as_ref()
                .is_none_or(|ids| ids.contains(&node.id))
    }

    #[must_use]
    pub const fn with_default_node_size(mut self, size: CanvasSize) -> Self {
        self.default_node_size = size;
        self
    }

    #[must_use]
    pub fn with_node_sizes(mut self, sizes: BTreeMap<NodeId, CanvasSize>) -> Self {
        self.node_sizes = sizes;
        self
    }

    #[must_use]
    pub fn with_edge_label_sizes(
        mut self,
        sizes: impl IntoIterator<Item = (EdgeId, CanvasSize)>,
    ) -> Self {
        self.edge_label_sizes = sizes.into_iter().collect();
        self
    }

    #[must_use]
    pub fn with_port_anchors(
        mut self,
        anchors: impl IntoIterator<Item = (PortId, EdgeEndpointPosition)>,
    ) -> Self {
        self.port_anchors = anchors.into_iter().collect();
        self
    }

    #[must_use]
    pub fn with_port_ratios(mut self, ratios: impl IntoIterator<Item = (PortId, f32)>) -> Self {
        self.port_ratios = ratios.into_iter().collect();
        self
    }

    #[must_use]
    pub fn with_visible_nodes(mut self, nodes: impl IntoIterator<Item = NodeId>) -> Self {
        self.visible_nodes = Some(nodes.into_iter().collect());
        self
    }
}
