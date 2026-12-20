use std::borrow::Cow;
use std::collections::BTreeSet;

use rustc_hash::FxHashMap;

use crate::geometry::CanvasPoint;
use crate::ids::{EdgeId, GraphId, NodeId, PortId};
use crate::model::{
    BranchSide, Edge, EdgeAnchor, EdgeKind, EdgeLabelPlacement, EdgeMarkerKind, EdgeRoute, Graph,
    HandlePosition, Node, NodeExtent, NodeSizing, Port, PortCapacity, PortDirection,
};
use crate::policy::GraphPolicy;

use super::{
    EdgeFacts, GraphDelta, GraphIndexCapabilities, GraphRevisions, GraphSource, GraphStore,
    NodeFacts, PortFacts, TransactionSource,
};

impl GraphRevisions {
    #[must_use]
    pub const fn spatial_key(self) -> (u64, u64) {
        (self.topology, self.geometry)
    }
}

impl GraphDelta {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.added_nodes.is_empty()
            && self.dirty_nodes.is_empty()
            && self.removed_nodes.is_empty()
            && self.added_edges.is_empty()
            && self.dirty_edges.is_empty()
            && self.removed_edges.is_empty()
            && !self.ports_changed
            && !self.hierarchy_changed
    }
}

impl<'a> NodeFacts<'a> {
    pub fn hierarchy_parent(&self) -> Option<NodeId> {
        self.branch_parent
            .or_else(|| self.branch_summary.map(|summary| summary.parent))
    }

    #[must_use]
    pub fn new(id: NodeId, kind: impl Into<Cow<'a, str>>, pos: CanvasPoint) -> Self {
        Self {
            id,
            kind: kind.into(),
            pos,
            sizing: NodeSizing::auto(),
            origin: (0.0, 0.0),
            branch_parent: None,
            branch_connector: None,
            branch_summary: None,
            sibling_order: 0,
            branch_side: BranchSide::Auto,
            branch_offset: CanvasPoint::default(),
            branch_layout: None,
            branch_side_locked: false,
            collapsed: false,
            container: None,
            extent: NodeExtent::Unbounded,
            expand_container: false,
            is_container: false,
            hidden: false,
            muted: false,
            draggable: None,
            selectable: None,
            deletable: None,
            resizable: None,
            z_index: 0,
        }
    }
}

impl<'a> PortFacts<'a> {
    #[must_use]
    pub fn new(
        id: PortId,
        node: NodeId,
        key: impl Into<Cow<'a, str>>,
        direction: PortDirection,
    ) -> Self {
        Self {
            id,
            node,
            key: key.into(),
            direction,
            capacity: PortCapacity::default_for_direction(direction),
            side: None,
        }
    }

    #[must_use]
    pub fn resolved_side(&self) -> HandlePosition {
        self.side
            .unwrap_or_else(|| HandlePosition::fallback_for_direction(self.direction))
    }
}

impl<'a> EdgeFacts<'a> {
    /// Slot zero is reserved even when the primary label is absent.
    #[must_use]
    pub fn label_at(&self, index: usize) -> Option<(&str, EdgeLabelPlacement)> {
        if index == 0 {
            return Some((self.label.as_deref()?, self.label_placement));
        }
        let label = self.extra_labels.get(index - 1)?;
        Some((&label.text, label.placement))
    }

    pub(crate) fn has_absolute_extra_label(&self) -> bool {
        self.extra_labels
            .iter()
            .any(|label| matches!(label.placement, EdgeLabelPlacement::CanvasPoint(_)))
    }

    #[must_use]
    pub fn new(id: EdgeId, source: NodeId, target: NodeId) -> Self {
        Self {
            id,
            source,
            target,
            source_anchor: EdgeAnchor::default(),
            target_anchor: EdgeAnchor::default(),
            kind: EdgeKind::Flow,
            route: EdgeRoute::default(),
            waypoints: Cow::Borrowed(&[]),
            label_placement: EdgeLabelPlacement::Auto,
            extra_labels: Cow::Borrowed(&[]),
            source_marker: EdgeMarkerKind::None,
            target_marker: EdgeMarkerKind::Arrow,
            label: None,
            hidden: false,
            selectable: None,
            deletable: None,
            reconnectable: None,
            interaction_width: None,
            z_index: None,
        }
    }
}

pub(super) fn node_to_facts<N>(node: &Node<N>) -> NodeFacts<'_> {
    NodeFacts {
        id: node.id,
        kind: Cow::Borrowed(&node.kind),
        pos: node.pos,
        sizing: node.sizing,
        origin: node.origin,
        branch_parent: node.branch_parent,
        branch_connector: node.branch_connector,
        branch_summary: node.branch_summary.as_ref(),
        sibling_order: node.sibling_order,
        branch_side: node.branch_side,
        branch_offset: node.branch_offset,
        branch_layout: node.branch_layout,
        branch_side_locked: node.branch_side_locked,
        collapsed: node.collapsed,
        container: node.container,
        extent: node.extent,
        expand_container: node.expand_container,
        is_container: node.is_container,
        hidden: node.hidden,
        muted: node.muted,
        draggable: node.draggable,
        selectable: node.selectable,
        deletable: node.deletable,
        resizable: node.resizable,
        z_index: node.z_index,
    }
}

pub(super) fn port_to_facts<P>(port: &Port<P>) -> PortFacts<'_> {
    PortFacts {
        id: port.id,
        node: port.node,
        key: Cow::Borrowed(&port.key),
        direction: port.direction,
        capacity: port.capacity,
        side: port.side,
    }
}

pub(super) fn edge_to_facts<E>(edge: &Edge<E>) -> EdgeFacts<'_> {
    EdgeFacts {
        id: edge.id,
        source: edge.source,
        target: edge.target,
        source_anchor: edge.source_anchor,
        target_anchor: edge.target_anchor,
        kind: edge.kind,
        route: edge.route,
        waypoints: Cow::Borrowed(&edge.waypoints),
        label_placement: edge.label_placement,
        extra_labels: Cow::Borrowed(&edge.extra_labels),
        source_marker: edge.source_marker,
        target_marker: edge.target_marker,
        label: edge.label.as_deref().map(Cow::Borrowed),
        hidden: edge.hidden,
        selectable: edge.selectable,
        deletable: edge.deletable,
        reconnectable: edge.reconnectable,
        interaction_width: edge.interaction_width,
        z_index: edge.z_index,
    }
}

impl<N, E, P> GraphSource for Graph<N, E, P> {
    fn source_id(&self) -> GraphId {
        self.id
    }

    fn revisions(&self) -> Option<GraphRevisions> {
        None
    }

    fn node(&self, id: NodeId) -> Option<NodeFacts<'_>> {
        self.nodes.get(&id).map(node_to_facts)
    }

    fn for_each_node(&self, f: &mut dyn FnMut(NodeFacts<'_>)) {
        for node in self.nodes.values() {
            f(node_to_facts(node));
        }
    }

    fn port(&self, id: PortId) -> Option<PortFacts<'_>> {
        self.ports.get(&id).map(port_to_facts)
    }

    fn for_each_node_port(&self, node: NodeId, f: &mut dyn FnMut(PortFacts<'_>)) {
        for port in self.ports.values().filter(|p| p.node == node) {
            f(port_to_facts(port));
        }
    }

    fn edge(&self, id: EdgeId) -> Option<EdgeFacts<'_>> {
        self.edges.get(&id).map(edge_to_facts)
    }

    fn for_each_edge(&self, f: &mut dyn FnMut(EdgeFacts<'_>)) {
        for edge in self.edges.values() {
            f(edge_to_facts(edge));
        }
    }
}

impl<N, E, P> GraphSource for GraphStore<N, E, P> {
    fn index_capabilities(&self) -> GraphIndexCapabilities {
        GraphIndexCapabilities::ALL
    }
    fn instance_id(&self) -> Option<u64> {
        Some(self.instance_id)
    }
    fn source_id(&self) -> GraphId {
        self.graph.id
    }

    fn revisions(&self) -> Option<GraphRevisions> {
        Some(self.revisions)
    }

    fn policy(&self) -> GraphPolicy {
        self.policy
    }

    fn node(&self, id: NodeId) -> Option<NodeFacts<'_>> {
        self.graph.nodes.get(&id).map(node_to_facts)
    }

    fn for_each_node(&self, f: &mut dyn FnMut(NodeFacts<'_>)) {
        for node in self.graph.nodes.values() {
            f(node_to_facts(node));
        }
    }

    fn port(&self, id: PortId) -> Option<PortFacts<'_>> {
        self.graph.ports.get(&id).map(port_to_facts)
    }

    fn for_each_node_port(&self, node: NodeId, f: &mut dyn FnMut(PortFacts<'_>)) {
        if let Some(ports) = self.index.node_ports.get(&node) {
            for port_id in ports {
                if let Some(port) = self.graph.ports.get(port_id) {
                    f(port_to_facts(port));
                }
            }
        }
    }

    fn edge(&self, id: EdgeId) -> Option<EdgeFacts<'_>> {
        self.graph.edges.get(&id).map(edge_to_facts)
    }

    fn for_each_edge(&self, f: &mut dyn FnMut(EdgeFacts<'_>)) {
        for edge in self.graph.edges.values() {
            f(edge_to_facts(edge));
        }
    }

    fn for_each_port_edge(&self, port: PortId, f: &mut dyn FnMut(EdgeId)) {
        if let Some(edges) = self.index.port_edges.get(&port) {
            for &edge_id in edges {
                f(edge_id);
            }
        }
    }

    fn for_each_node_edge(&self, node: NodeId, f: &mut dyn FnMut(EdgeId)) {
        if let Some(edges) = self.index.node_edges.get(&node) {
            for &edge_id in edges {
                f(edge_id);
            }
        }
    }

    fn for_each_branch_summary_child(&self, key: NodeId, f: &mut dyn FnMut(NodeId)) {
        if let Some(ids) = self.index.summary_children_by_parent.get(&key) {
            for &id in ids {
                f(id);
            }
        }
    }

    fn for_each_summary_for_target(&self, key: NodeId, f: &mut dyn FnMut(NodeId)) {
        if let Some(ids) = self.index.summaries_by_target.get(&key) {
            for &id in ids {
                f(id);
            }
        }
    }

    fn for_each_branch_child(&self, parent: Option<NodeId>, f: &mut dyn FnMut(NodeId)) {
        if let Some(children) = self.index.branch_children.get(&parent) {
            for &(_, node_id) in children {
                f(node_id);
            }
        }
    }

    fn for_each_container_child(&self, container: NodeId, f: &mut dyn FnMut(NodeId)) {
        if let Some(children) = self.index.container_children.get(&container) {
            for &node_id in children {
                f(node_id);
            }
        }
    }
}

impl<N, E, P> GraphSource for TransactionSource<'_, N, E, P> {
    fn index_capabilities(&self) -> GraphIndexCapabilities {
        self.store.index_capabilities()
    }

    fn instance_id(&self) -> Option<u64> {
        self.store.instance_id()
    }
    fn source_id(&self) -> GraphId {
        self.store.source_id()
    }

    fn revisions(&self) -> Option<GraphRevisions> {
        None
    }

    fn policy(&self) -> GraphPolicy {
        self.store.policy()
    }

    fn node(&self, id: NodeId) -> Option<NodeFacts<'_>> {
        self.store.node(id)
    }

    fn for_each_node(&self, f: &mut dyn FnMut(NodeFacts<'_>)) {
        self.store.for_each_node(f)
    }

    fn port(&self, id: PortId) -> Option<PortFacts<'_>> {
        self.store.port(id)
    }

    fn for_each_node_port(&self, node: NodeId, f: &mut dyn FnMut(PortFacts<'_>)) {
        self.store.for_each_node_port(node, f)
    }

    fn edge(&self, id: EdgeId) -> Option<EdgeFacts<'_>> {
        self.store.edge(id)
    }

    fn for_each_edge(&self, f: &mut dyn FnMut(EdgeFacts<'_>)) {
        self.store.for_each_edge(f)
    }

    fn for_each_port_edge(&self, port: PortId, f: &mut dyn FnMut(EdgeId)) {
        self.store.for_each_port_edge(port, f)
    }

    fn for_each_node_edge(&self, node: NodeId, f: &mut dyn FnMut(EdgeId)) {
        self.store.for_each_node_edge(node, f)
    }

    fn for_each_branch_summary_child(&self, key: NodeId, f: &mut dyn FnMut(NodeId)) {
        self.store.for_each_branch_summary_child(key, f)
    }

    fn for_each_summary_for_target(&self, key: NodeId, f: &mut dyn FnMut(NodeId)) {
        self.store.for_each_summary_for_target(key, f)
    }

    fn for_each_branch_child(&self, parent: Option<NodeId>, f: &mut dyn FnMut(NodeId)) {
        self.store.for_each_branch_child(parent, f)
    }

    fn for_each_container_child(&self, container: NodeId, f: &mut dyn FnMut(NodeId)) {
        self.store.for_each_container_child(container, f)
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(super) struct GraphIndex {
    pub(super) node_ports: FxHashMap<NodeId, BTreeSet<PortId>>,
    pub(super) port_edges: FxHashMap<PortId, BTreeSet<EdgeId>>,
    pub(super) node_edges: FxHashMap<NodeId, BTreeSet<EdgeId>>,
    pub(super) summary_children_by_parent: FxHashMap<NodeId, Vec<NodeId>>,
    pub(super) summaries_by_target: FxHashMap<NodeId, Vec<NodeId>>,
    branch_children: FxHashMap<Option<NodeId>, BTreeSet<(i64, NodeId)>>,
    container_children: FxHashMap<NodeId, BTreeSet<NodeId>>,
}

impl GraphIndex {
    pub(super) fn rebuild<N, E, P>(graph: &Graph<N, E, P>) -> Self {
        let mut index = Self::default();
        for node in graph.nodes.values() {
            index.insert_node_hierarchy(node);
        }
        for port in graph.ports.values() {
            index.insert_port(port.node, port.id);
        }
        for edge in graph.edges.values() {
            index.insert_edge(
                edge.id,
                edge.source,
                edge.target,
                edge.source_anchor,
                edge.target_anchor,
            );
        }
        index
    }

    pub(super) fn insert_node_hierarchy<N>(&mut self, record: &crate::Node<N>) {
        let node = record.id;
        if let Some(summary) = &record.branch_summary {
            let insert = |index: &mut FxHashMap<NodeId, Vec<NodeId>>, key| {
                let ids = index.entry(key).or_default();
                if let Err(position) = ids.binary_search(&node) {
                    ids.insert(position, node);
                }
            };
            insert(&mut self.summary_children_by_parent, summary.parent);
            for &target in &summary.targets {
                insert(&mut self.summaries_by_target, target);
            }
        } else {
            self.branch_children
                .entry(record.branch_parent)
                .or_default()
                .insert((record.sibling_order, node));
        }
        if let Some(cid) = record.container {
            self.container_children.entry(cid).or_default().insert(node);
        }
    }

    pub(super) fn remove_node_hierarchy<N>(&mut self, record: &crate::Node<N>) {
        let node = record.id;
        if let Some(summary) = &record.branch_summary {
            let remove = |index: &mut FxHashMap<NodeId, Vec<NodeId>>, key| {
                if let Some(ids) = index.get_mut(&key) {
                    ids.retain(|&id| id != node);
                    if ids.is_empty() {
                        index.remove(&key);
                    }
                }
            };
            remove(&mut self.summary_children_by_parent, summary.parent);
            for &target in &summary.targets {
                remove(&mut self.summaries_by_target, target);
            }
        } else if let Some(set) = self.branch_children.get_mut(&record.branch_parent) {
            set.remove(&(record.sibling_order, node));
            if set.is_empty() {
                self.branch_children.remove(&record.branch_parent);
            }
        }
        if let Some(cid) = record.container
            && let Some(set) = self.container_children.get_mut(&cid)
        {
            set.remove(&node);
            if set.is_empty() {
                self.container_children.remove(&cid);
            }
        }
    }

    pub(super) fn insert_port(&mut self, node: NodeId, port: PortId) {
        self.node_ports.entry(node).or_default().insert(port);
    }

    pub(super) fn remove_port(&mut self, node: NodeId, port: PortId) {
        self.detach_port(node, port);
        self.port_edges.remove(&port);
    }

    pub(super) fn detach_port(&mut self, node: NodeId, port: PortId) {
        if let Some(ports) = self.node_ports.get_mut(&node) {
            ports.remove(&port);
            if ports.is_empty() {
                self.node_ports.remove(&node);
            }
        }
    }

    pub(super) fn insert_edge(
        &mut self,
        edge: EdgeId,
        source: NodeId,
        target: NodeId,
        source_anchor: EdgeAnchor,
        target_anchor: EdgeAnchor,
    ) {
        self.node_edges.entry(source).or_default().insert(edge);
        self.node_edges.entry(target).or_default().insert(edge);
        if let Some(pid) = source_anchor.port_id() {
            self.port_edges.entry(pid).or_default().insert(edge);
        }
        if let Some(pid) = target_anchor.port_id() {
            self.port_edges.entry(pid).or_default().insert(edge);
        }
    }

    pub(super) fn remove_edge(
        &mut self,
        edge: EdgeId,
        source: NodeId,
        target: NodeId,
        source_anchor: EdgeAnchor,
        target_anchor: EdgeAnchor,
    ) {
        for nid in [source, target] {
            if let Some(set) = self.node_edges.get_mut(&nid) {
                set.remove(&edge);
                if set.is_empty() {
                    self.node_edges.remove(&nid);
                }
            }
        }
        for pid in [source_anchor.port_id(), target_anchor.port_id()]
            .into_iter()
            .flatten()
        {
            if let Some(set) = self.port_edges.get_mut(&pid) {
                set.remove(&edge);
                if set.is_empty() {
                    self.port_edges.remove(&pid);
                }
            }
        }
    }
}

impl<S: GraphSource> GraphSource for super::ReadOnly<S> {
    fn is_port_connected(&self, port: PortId) -> bool {
        self.0.is_port_connected(port)
    }
    fn index_capabilities(&self) -> GraphIndexCapabilities {
        self.0.index_capabilities()
    }

    fn instance_id(&self) -> Option<u64> {
        self.0.instance_id()
    }
    fn source_id(&self) -> GraphId {
        self.0.source_id()
    }

    fn revisions(&self) -> Option<GraphRevisions> {
        self.0.revisions()
    }

    fn policy(&self) -> GraphPolicy {
        GraphPolicy {
            read_only: true,
            replace_on_single_capacity: false,
            default_draggable: false,
            default_deletable: false,
            default_resizable: false,
            default_reconnectable: crate::EdgeReconnectable::None,
            ..self.0.policy()
        }
    }

    fn node(&self, id: NodeId) -> Option<NodeFacts<'_>> {
        self.0.node(id)
    }

    fn for_each_node(&self, f: &mut dyn FnMut(NodeFacts<'_>)) {
        self.0.for_each_node(f)
    }

    fn port(&self, id: PortId) -> Option<PortFacts<'_>> {
        self.0.port(id)
    }

    fn for_each_node_port(&self, node: NodeId, f: &mut dyn FnMut(PortFacts<'_>)) {
        self.0.for_each_node_port(node, f)
    }

    fn edge(&self, id: EdgeId) -> Option<EdgeFacts<'_>> {
        self.0.edge(id)
    }

    fn for_each_edge(&self, f: &mut dyn FnMut(EdgeFacts<'_>)) {
        self.0.for_each_edge(f)
    }

    fn for_each_port_edge(&self, port: PortId, f: &mut dyn FnMut(EdgeId)) {
        self.0.for_each_port_edge(port, f)
    }

    fn for_each_node_edge(&self, node: NodeId, f: &mut dyn FnMut(EdgeId)) {
        self.0.for_each_node_edge(node, f)
    }

    fn for_each_branch_summary_child(&self, key: NodeId, f: &mut dyn FnMut(NodeId)) {
        self.0.for_each_branch_summary_child(key, f)
    }

    fn for_each_summary_for_target(&self, key: NodeId, f: &mut dyn FnMut(NodeId)) {
        self.0.for_each_summary_for_target(key, f)
    }

    fn for_each_branch_child(&self, parent: Option<NodeId>, f: &mut dyn FnMut(NodeId)) {
        self.0.for_each_branch_child(parent, f)
    }

    fn for_each_container_child(&self, container: NodeId, f: &mut dyn FnMut(NodeId)) {
        self.0.for_each_container_child(container, f)
    }
}
