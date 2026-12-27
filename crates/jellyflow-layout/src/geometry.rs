use std::collections::{BTreeMap, BTreeSet, HashMap};

use jellyflow::{
    CanvasPoint, CanvasRect, CanvasSize, CanvasView, EdgeEndpointPosition, EdgeId, FxHashMap,
    GraphSource, HandlePosition, NodeFacts, NodeId, PortId,
};
use serde::{Deserialize, Serialize};

use crate::{projection::ContainerVisibility, work::WorkBudget};

/// View measurements and visibility used for placement, fitting, and obstacle routing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct LayoutGeometry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    origin: Option<(u64, u64)>,
    pub default_node_size: CanvasSize,
    pub node_sizes: BTreeMap<NodeId, CanvasSize>,
    /// A size-only snapshot has no graph from which to resolve a released axis.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    partial_node_sizes: BTreeMap<NodeId, [Option<f32>; 2]>,
    /// Coordinate write policy captured independently of placement or visibility.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub all_coordinates_locked: bool,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub locked_coordinates: BTreeSet<NodeId>,
    /// Resting anchors that differ from the document, excluding drag previews and animation.
    #[serde(skip_serializing_if = "FxHashMap::is_empty")]
    pub view_positions: FxHashMap<NodeId, CanvasPoint>,
    /// Expanded pane-local frames. Fixed authored sizes remain unchanged.
    #[serde(skip_serializing_if = "FxHashMap::is_empty")]
    pub view_container_rects: FxHashMap<NodeId, CanvasRect>,
    /// Measured canvas sizes for labels that Shoal should reserve space for.
    pub edge_label_sizes: HashMap<EdgeId, CanvasSize>,
    /// Measured label slots by edge, including the primary label at slot zero.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub edge_label_slot_sizes: BTreeMap<EdgeId, BTreeMap<usize, CanvasSize>>,
    /// Exact measured canvas contacts and outward sides.
    #[serde(with = "port_anchors_serde")]
    pub port_anchors: HashMap<PortId, EdgeEndpointPosition>,
    /// Measured offsets along port faces, normalized to `0.0..=1.0`.
    pub port_ratios: HashMap<PortId, f32>,
    /// Effective view visibility, independent of viewport clipping. `None` uses document visibility.
    pub visible_nodes: Option<BTreeSet<NodeId>>,
    /// Effective sizes of collapsed container headers, separate from canonical measurements.
    pub collapsed_containers: BTreeMap<NodeId, CanvasSize>,
    /// Visible stand-ins for hidden edge endpoints.
    pub endpoint_proxies: BTreeMap<NodeId, NodeId>,
}

mod port_anchors_serde {
    use super::*;
    use jellyflow::CanvasPoint;
    use serde::{Deserializer, Serializer};

    #[derive(Serialize, Deserialize)]
    struct Anchor {
        point: CanvasPoint,
        position: HandlePosition,
    }

    pub fn serialize<S: Serializer>(
        anchors: &HashMap<PortId, EdgeEndpointPosition>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        anchors
            .iter()
            .map(|(&id, anchor)| {
                (
                    id,
                    Anchor {
                        point: anchor.point,
                        position: anchor.position,
                    },
                )
            })
            .collect::<BTreeMap<_, _>>()
            .serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<HashMap<PortId, EdgeEndpointPosition>, D::Error> {
        Ok(BTreeMap::<PortId, Anchor>::deserialize(deserializer)?
            .into_iter()
            .map(|(id, anchor)| {
                (
                    id,
                    EdgeEndpointPosition {
                        point: anchor.point,
                        position: anchor.position,
                    },
                )
            })
            .collect())
    }
}

impl Default for LayoutGeometry {
    fn default() -> Self {
        Self {
            origin: None,
            default_node_size: CanvasSize::new(220.0, 120.0),
            node_sizes: BTreeMap::new(),
            partial_node_sizes: BTreeMap::new(),
            all_coordinates_locked: false,
            locked_coordinates: BTreeSet::new(),
            view_positions: FxHashMap::default(),
            view_container_rects: FxHashMap::default(),
            edge_label_sizes: HashMap::new(),
            edge_label_slot_sizes: BTreeMap::new(),
            port_anchors: HashMap::new(),
            port_ratios: HashMap::new(),
            visible_nodes: None,
            collapsed_containers: BTreeMap::new(),
            endpoint_proxies: BTreeMap::new(),
        }
    }
}

impl LayoutGeometry {
    #[must_use]
    pub fn is_coordinate_locked(&self, id: NodeId) -> bool {
        self.all_coordinates_locked || self.locked_coordinates.contains(&id)
    }

    /// Process-local pane identity and coordinate lock revision captured by a live view snapshot.
    /// Document geometry and size-only snapshots have no originating pane.
    #[must_use]
    pub fn view_origin(&self) -> Option<(u64, u64)> {
        self.origin
    }

    pub(crate) fn capture_origin(&mut self, view: &CanvasView) {
        self.origin
            .get_or_insert((view.pane_id().as_u64(), view.coordinate_lock_rev()));
    }

    pub(crate) fn matches_origin(&self, view: &CanvasView) -> bool {
        self.origin
            .is_none_or(|origin| origin == (view.pane_id().as_u64(), view.coordinate_lock_rev()))
    }

    /// Capture canonical sizes for document edits without importing view-local visibility.
    /// Partial measurements are resolved against the document when reading the snapshot.
    /// Use [Self::node_rect] to include these measurements when looking up a node.
    #[must_use]
    pub fn sizes_from_view(view: &CanvasView) -> Self {
        let mut geometry = Self::default().with_default_node_size(view.default_node_size());
        for &id in view.draw_order() {
            match view.canonical_axis_measured_size(id) {
                Some((Some(width), Some(height))) => {
                    geometry
                        .node_sizes
                        .insert(id, CanvasSize::new(width, height));
                }
                Some((None, None)) | None => {}
                Some((width, height)) => {
                    geometry.partial_node_sizes.insert(id, [width, height]);
                }
            }
        }
        geometry
    }

    /// External measurements are atomic. Only a canonical view can supply a single axis.
    pub(crate) fn measured_axes(
        &self,
        id: NodeId,
        measured: Option<CanvasSize>,
    ) -> Option<[Option<f32>; 2]> {
        if let Some(size) = measured {
            return size
                .is_positive_finite()
                .then_some([Some(size.width), Some(size.height)]);
        }
        self.partial_node_sizes.get(&id).copied()
    }

    pub(crate) fn resolved_node_size(
        &self,
        node: &NodeFacts<'_>,
        measured: Option<CanvasSize>,
    ) -> CanvasSize {
        let axes = self.measured_axes(node.id, measured).unwrap_or_default();
        node.sizing.resolve_axes(axes, self.default_node_size)
    }

    /// Resolve a node's size from atomic or single-axis canonical measurements,
    /// falling back to `fallback` for any unmeasured auto axis.
    #[must_use]
    pub fn resolve_node_size(
        &self,
        id: NodeId,
        sizing: jellyflow::NodeSizing,
        fallback: CanvasSize,
    ) -> CanvasSize {
        let axes = self
            .measured_axes(id, self.node_sizes.get(&id).copied())
            .unwrap_or_default();
        sizing.resolve_axes(axes, fallback)
    }

    /// Clone only canonical node measurements (including single-axis partial
    /// measurements) and `default_node_size`, stripping pane-local visibility,
    /// projections, origin, and measured port contacts.
    #[must_use]
    pub fn sizes_only(&self) -> Self {
        Self {
            default_node_size: self.default_node_size,
            node_sizes: self.node_sizes.clone(),
            partial_node_sizes: self.partial_node_sizes.clone(),
            ..Self::default()
        }
    }

    /// Captures canonical measurements, measured port contacts, and effective fold and focus
    /// visibility. Synchronize `view` with `source` before calling this method.
    #[must_use]
    pub fn from_view<S: GraphSource + ?Sized>(source: &S, view: &CanvasView) -> Self {
        let mut geometry = Self::from_view_nodes(source, view);
        let mut ports_by_node: FxHashMap<NodeId, Vec<PortId>> = FxHashMap::default();
        source.for_each_port(&mut |port| ports_by_node.entry(port.node).or_default().push(port.id));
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
                let Some(local) = measured.rect_in_node.center() else {
                    continue;
                };
                let (offset, length) = match anchor.position {
                    HandlePosition::Left | HandlePosition::Right => (local.y, rect.size.height),
                    HandlePosition::Top | HandlePosition::Bottom => (local.x, rect.size.width),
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
        let mut geometry = Self::sizes_from_view(view);
        geometry.capture_origin(view);
        geometry.all_coordinates_locked =
            view.layout_coordinate_policy() == jellyflow::LayoutCoordinatePolicy::ProjectedView;
        let overrides = view.view_container_rect_overrides();
        let mut visible = BTreeSet::new();
        source.for_each_node(&mut |node| {
            let id = node.id;
            if let Some(axes) = geometry.partial_node_sizes.remove(&id) {
                geometry.node_sizes.insert(
                    id,
                    node.sizing.resolve_axes(axes, geometry.default_node_size),
                );
            }
            if !geometry.all_coordinates_locked && view.locks_node_coordinates(id) {
                geometry.locked_coordinates.insert(id);
            }
            if node.is_container
                && let Some(&rect) = overrides.get(&id)
                && rect.is_positive_finite()
            {
                geometry.view_container_rects.insert(id, rect);
            }
            if let Some(pos) = view.view_resting_pos(id).filter(|&p| p != node.pos) {
                geometry.view_positions.insert(id, pos);
            }
            if view.is_container_collapsed(id)
                && let Some(rect) = view.node_rect(source, id)
            {
                geometry.collapsed_containers.insert(id, rect.size);
            }
            if view.is_node_effectively_visible(id) {
                visible.insert(id);
            } else if let Some(proxy) = view.visible_endpoint_or_proxy(id).filter(|&p| p != id) {
                geometry.endpoint_proxies.insert(id, proxy);
            }
        });
        geometry.visible_nodes = Some(visible);
        geometry
    }

    pub(crate) fn matches_view<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        view: &CanvasView,
    ) -> bool {
        let mut actual = Self::from_view(source, view);
        if self.origin.is_none() {
            actual.origin = None;
        }
        // Size-only snapshots retain raw axes. Compare them before the graph's fallback
        // can make a newly measured axis look identical to the original estimate.
        for &id in self.partial_node_sizes.keys() {
            let Some((width, height)) = view.canonical_axis_measured_size(id) else {
                return false;
            };
            actual.node_sizes.remove(&id);
            actual.partial_node_sizes.insert(id, [width, height]);
        }
        // Label measurements belong to the host. The engine owns node and port measurements.
        if self
            .edge_label_sizes
            .values()
            .chain(
                self.edge_label_slot_sizes
                    .values()
                    .flat_map(BTreeMap::values),
            )
            .any(|size| !size.is_positive_finite())
        {
            return false;
        }
        actual.edge_label_sizes.clone_from(&self.edge_label_sizes);
        actual
            .edge_label_slot_sizes
            .clone_from(&self.edge_label_slot_sizes);
        if self.visible_nodes.is_none()
            && actual
                .visible_nodes
                .as_ref()
                .is_some_and(|ids| ids.len() == source.node_count())
        {
            actual.visible_nodes = None;
        }
        *self == actual
    }

    pub(crate) fn nodes_only(&self) -> Self {
        Self {
            default_node_size: self.default_node_size,
            origin: self.origin,
            node_sizes: self.node_sizes.clone(),
            partial_node_sizes: self.partial_node_sizes.clone(),
            all_coordinates_locked: self.all_coordinates_locked,
            locked_coordinates: self.locked_coordinates.clone(),
            view_positions: self.view_positions.clone(),
            view_container_rects: self.view_container_rects.clone(),
            visible_nodes: self.visible_nodes.clone(),
            collapsed_containers: self.collapsed_containers.clone(),
            endpoint_proxies: self.endpoint_proxies.clone(),
            ..Self::default()
        }
    }

    pub(crate) fn position_of(&self, node: &NodeFacts<'_>) -> CanvasPoint {
        if node.is_container
            && let Some(&rect) = self.view_container_rects.get(&node.id)
            && rect.is_positive_finite()
        {
            let origin = jellyflow::model::normalized_origin(node.origin);
            let pos = CanvasPoint::new(
                rect.origin.x + rect.size.width * origin.0,
                rect.origin.y + rect.size.height * origin.1,
            );
            if pos.is_finite() {
                return pos;
            }
        }
        self.view_positions
            .get(&node.id)
            .copied()
            .unwrap_or(node.pos)
    }

    /// Resolve an anchor in the same coordinate system as measured port contacts.
    pub fn node_position<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        id: NodeId,
    ) -> Option<CanvasPoint> {
        Some(self.position_of(&source.node(id)?))
    }

    /// Resolve the resting rectangle, keeping collapsed headers at the expanded top left.
    pub fn node_rect<S: GraphSource + ?Sized>(&self, source: &S, id: NodeId) -> Option<CanvasRect> {
        let node = source.node(id)?;
        Some(
            crate::projection::resolve_node_rect(&node, self.node_sizes.get(&id).copied(), self)
                .ok()?
                .rect,
        )
    }

    /// Tests a node against the visibility supplied with this geometry.
    #[must_use]
    pub fn is_visible(&self, node: &NodeFacts<'_>) -> bool {
        !node.hidden
            && self.visible_nodes.as_ref().map_or_else(
                || !self.endpoint_proxies.contains_key(&node.id),
                |ids| ids.contains(&node.id),
            )
    }

    /// Visits visible nodes, including only the exposed headers of document-collapsed containers
    /// when no view visibility is supplied.
    pub fn for_each_visible_node<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        mut visit: impl FnMut(NodeFacts<'_>),
    ) {
        ContainerVisibility::default()
            .visit_nodes(
                source,
                self.visible_nodes.as_ref(),
                self,
                &mut WorkBudget::new(None),
                |node, _| {
                    visit(node);
                    Ok(())
                },
            )
            .expect("an unlimited work budget cannot be exceeded");
    }

    /// View visibility carries the effective fold state. Document geometry inherits authored folds.
    #[must_use]
    pub fn is_container_collapsed(&self, node: &NodeFacts<'_>) -> bool {
        self.collapsed_containers.contains_key(&node.id)
            || (self.visible_nodes.is_none() && node.container_collapsed)
    }

    /// Resolves a collapsed header's size using its expanded width for the document default.
    #[must_use]
    pub fn collapsed_container_size(
        &self,
        node: &NodeFacts<'_>,
        expanded_size: CanvasSize,
    ) -> Option<CanvasSize> {
        self.is_container_collapsed(node).then(|| {
            self.collapsed_containers
                .get(&node.id)
                .copied()
                .unwrap_or_else(|| CanvasSize::new(expanded_size.width, 44.0))
        })
    }

    #[must_use]
    pub const fn with_default_node_size(mut self, size: CanvasSize) -> Self {
        self.default_node_size = size;
        self
    }

    #[must_use]
    pub fn with_node_sizes(mut self, sizes: BTreeMap<NodeId, CanvasSize>) -> Self {
        self.node_sizes = sizes;
        self.partial_node_sizes.clear();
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
    pub fn with_edge_label_slot_size(
        mut self,
        edge: EdgeId,
        slot: usize,
        size: CanvasSize,
    ) -> Self {
        self.edge_label_slot_sizes
            .entry(edge)
            .or_default()
            .insert(slot, size);
        self
    }

    /// Reserve a vertical stack of positive, finite slots in slot order, using the
    /// widest slot and the sum of heights. Fall back to the legacy measurement
    /// when no slot is usable or the stack overflows.
    #[must_use]
    pub fn resolved_edge_label_size(&self, edge: EdgeId) -> Option<CanvasSize> {
        self.edge_label_slot_sizes
            .get(&edge)
            .and_then(|slots| {
                slots
                    .values()
                    .copied()
                    .filter(|size| size.is_positive_finite())
                    .reduce(|a, b| CanvasSize::new(a.width.max(b.width), a.height + b.height))
            })
            .filter(|size| size.is_positive_finite())
            .or_else(|| self.edge_label_sizes.get(&edge).copied())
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

    #[must_use]
    pub fn with_collapsed_containers(
        mut self,
        sizes: impl IntoIterator<Item = (NodeId, CanvasSize)>,
    ) -> Self {
        self.collapsed_containers = sizes.into_iter().collect();
        self
    }

    #[must_use]
    pub fn with_endpoint_proxies(
        mut self,
        proxies: impl IntoIterator<Item = (NodeId, NodeId)>,
    ) -> Self {
        self.endpoint_proxies = proxies.into_iter().collect();
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_snapshot_distinguishes_a_released_axis_from_an_equal_measurement() {
        use jellyflow::{Graph, MeasurementKind, Node, NodeSizing};

        let mut graph: Graph = Graph::new();
        let pos = CanvasPoint::default();
        let id =
            graph.add_node(Node::new("card", pos, ()).with_sizing(NodeSizing::fixed_height(40.)));
        let mut view = CanvasView::new();
        view.sync_graph(&graph);
        let measure = |view: &mut CanvasView, graph: &Graph, height| {
            view.set_node_geometry(
                graph,
                id,
                CanvasRect::new(pos, CanvasSize::new(90., height)),
                None,
                MeasurementKind::Canonical,
            );
        };
        measure(&mut view, &graph, 40.);
        graph.nodes.get_mut(&id).unwrap().sizing =
            NodeSizing::auto().with_fallback(CanvasSize::new(60., 75.));
        view.sync_graph(&graph);
        let snapshot = LayoutGeometry::sizes_from_view(&view);
        assert_eq!(
            snapshot.node_rect(&graph, id).unwrap().size,
            CanvasSize::new(90., 75.)
        );
        assert!(snapshot.matches_view(&graph, &view));
        measure(&mut view, &graph, 75.);
        assert!(!snapshot.matches_view(&graph, &view));
    }

    #[test]
    fn invalid_slots_are_ignored_and_an_overflowing_stack_uses_the_legacy_size() {
        let edge = EdgeId::from_u64(1);
        let legacy = CanvasSize::new(50., 10.);
        let geometry = LayoutGeometry::default()
            .with_edge_label_sizes([(edge, legacy)])
            .with_edge_label_slot_size(edge, 0, CanvasSize::new(0., 12.))
            .with_edge_label_slot_size(edge, 1, CanvasSize::new(40., f32::NAN));
        assert_eq!(geometry.resolved_edge_label_size(edge), Some(legacy));
        let slot = CanvasSize::new(60., f32::MAX);
        let geometry = geometry.with_edge_label_slot_size(edge, 2, slot);
        assert_eq!(geometry.resolved_edge_label_size(edge), Some(slot));
        let geometry = geometry.with_edge_label_slot_size(edge, 3, slot);
        assert_eq!(geometry.resolved_edge_label_size(edge), Some(legacy));
    }

    #[test]
    fn nodes_only_preserves_fold_and_proxy_tables() {
        let frame = NodeId::from_u64(1);
        let member = NodeId::from_u64(2);
        let mut geometry = LayoutGeometry::default()
            .with_collapsed_containers([(frame, CanvasSize::new(100.0, 44.0))])
            .with_endpoint_proxies([(member, frame)])
            .with_visible_nodes([frame])
            .with_edge_label_sizes([(EdgeId::from_u64(1), CanvasSize::new(20.0, 10.0))])
            .with_edge_label_slot_size(EdgeId::from_u64(1), 0, CanvasSize::new(20., 10.));
        geometry.view_container_rects.insert(
            frame,
            CanvasRect::new(CanvasPoint::new(12.0, 34.0), CanvasSize::new(140.0, 120.0)),
        );
        let nodes = geometry.nodes_only();
        assert_eq!(nodes.collapsed_containers, geometry.collapsed_containers);
        assert_eq!(nodes.endpoint_proxies, geometry.endpoint_proxies);
        assert_eq!(nodes.visible_nodes, geometry.visible_nodes);
        assert_eq!(nodes.view_container_rects, geometry.view_container_rects);
        assert!(nodes.edge_label_sizes.is_empty());
        assert!(nodes.edge_label_slot_sizes.is_empty());
    }
}
