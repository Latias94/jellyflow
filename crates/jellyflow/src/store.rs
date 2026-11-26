use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::geometry::{CanvasPoint, CanvasSize};
use crate::ids::{EdgeId, NodeId, PortId};
use crate::model::{
    Edge, EdgeEndpoint, EdgeReconnectable, EdgeRoute, Graph, GraphValidationError, HandlePosition,
    Node, Port, PortCapacity, PortDirection,
};

/// Read-only projection of one node for renderer-neutral view/layout/interaction queries.
#[derive(Debug, Clone, Copy)]
pub struct NodeFacts<'a> {
    pub id: NodeId,
    pub kind: &'a str,
    pub pos: CanvasPoint,
    pub size: Option<CanvasSize>,
    pub origin: (f32, f32),
    pub parent: Option<NodeId>,
    pub hidden: bool,
    pub collapsed: bool,
    pub draggable: Option<bool>,
    pub selectable: Option<bool>,
    pub deletable: Option<bool>,
}

/// Read-only projection of one port.
#[derive(Debug, Clone, Copy)]
pub struct PortFacts<'a> {
    pub id: PortId,
    pub node: NodeId,
    pub key: &'a str,
    pub direction: PortDirection,
    pub capacity: PortCapacity,
    pub side: Option<HandlePosition>,
}

impl PortFacts<'_> {
    #[must_use]
    pub fn resolved_side(self) -> HandlePosition {
        self.side
            .unwrap_or_else(|| HandlePosition::fallback_for_direction(self.direction))
    }
}

/// Read-only projection of one edge.
#[derive(Debug, Clone, Copy)]
pub struct EdgeFacts<'a> {
    pub id: EdgeId,
    pub from: PortId,
    pub to: PortId,
    pub route: EdgeRoute,
    pub label: Option<&'a str>,
    pub hidden: bool,
    pub selectable: Option<bool>,
    pub deletable: Option<bool>,
    pub reconnectable: Option<EdgeReconnectable>,
    pub interaction_width: Option<f32>,
}

/// Dyn-compatible read-only graph source implemented by [`GraphStore`], [`Graph`],
/// or any external application domain model (controlled mode).
pub trait GraphSource {
    /// Monotonically increasing revision number bumped whenever graph facts change.
    fn revision(&self) -> u64;
    fn node(&self, id: NodeId) -> Option<NodeFacts<'_>>;
    fn for_each_node(&self, f: &mut dyn FnMut(NodeFacts<'_>));
    fn port(&self, id: PortId) -> Option<PortFacts<'_>>;
    fn for_each_node_port(&self, node: NodeId, f: &mut dyn FnMut(PortFacts<'_>));
    fn edge(&self, id: EdgeId) -> Option<EdgeFacts<'_>>;
    fn for_each_edge(&self, f: &mut dyn FnMut(EdgeFacts<'_>));
    fn for_each_port_edge(&self, port: PortId, f: &mut dyn FnMut(EdgeId));
    fn for_each_node_edge(&self, node: NodeId, f: &mut dyn FnMut(EdgeId));

    /// Returns whether `port` currently has at least one incident edge.
    fn is_port_connected(&self, port: PortId) -> bool {
        let mut connected = false;
        self.for_each_port_edge(port, &mut |_| connected = true);
        connected
    }
}

fn node_to_facts<N>(node: &Node<N>) -> NodeFacts<'_> {
    NodeFacts {
        id: node.id,
        kind: &node.kind,
        pos: node.pos,
        size: node.size,
        origin: node.origin,
        parent: node.parent,
        hidden: node.hidden,
        collapsed: node.collapsed,
        draggable: node.draggable,
        selectable: node.selectable,
        deletable: node.deletable,
    }
}

fn port_to_facts(port: &Port) -> PortFacts<'_> {
    PortFacts {
        id: port.id,
        node: port.node,
        key: &port.key,
        direction: port.direction,
        capacity: port.capacity,
        side: port.side,
    }
}

fn edge_to_facts<E>(edge: &Edge<E>) -> EdgeFacts<'_> {
    EdgeFacts {
        id: edge.id,
        from: edge.from,
        to: edge.to,
        route: edge.route,
        label: edge.label.as_deref(),
        hidden: edge.hidden,
        selectable: edge.selectable,
        deletable: edge.deletable,
        reconnectable: edge.reconnectable,
        interaction_width: edge.interaction_width,
    }
}

impl<N, E> GraphSource for Graph<N, E> {
    fn revision(&self) -> u64 {
        0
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

    fn for_each_port_edge(&self, port: PortId, f: &mut dyn FnMut(EdgeId)) {
        for (&id, edge) in &self.edges {
            if edge.from == port || edge.to == port {
                f(id);
            }
        }
    }

    fn for_each_node_edge(&self, node: NodeId, f: &mut dyn FnMut(EdgeId)) {
        for (&id, edge) in &self.edges {
            let from_match = self.ports.get(&edge.from).is_some_and(|p| p.node == node);
            let to_match = self.ports.get(&edge.to).is_some_and(|p| p.node == node);
            if from_match || to_match {
                f(id);
            }
        }
    }
}

/// Connection directionality rules.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionMode {
    /// Connections must go from an `Out` port to an `In` port (reversed pairs are normalized).
    #[default]
    Strict,
    /// Any two distinct ports may connect regardless of direction.
    Loose,
}

/// Authoritative fallback policy for connection validation and interaction affordances.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct GraphPolicy {
    pub connection_mode: ConnectionMode,
    pub allow_cycles: bool,
    pub allow_self_loops: bool,
    pub replace_on_single_capacity: bool,
    pub default_draggable: bool,
    pub default_selectable: bool,
    pub default_deletable: bool,
    pub default_reconnectable: EdgeReconnectable,
}

impl Default for GraphPolicy {
    fn default() -> Self {
        Self {
            connection_mode: ConnectionMode::Strict,
            allow_cycles: true,
            allow_self_loops: false,
            replace_on_single_capacity: true,
            default_draggable: true,
            default_selectable: true,
            default_deletable: true,
            default_reconnectable: EdgeReconnectable::Both,
        }
    }
}

impl GraphPolicy {
    #[must_use]
    pub const fn with_cycles(mut self, allow_cycles: bool) -> Self {
        self.allow_cycles = allow_cycles;
        self
    }

    #[must_use]
    pub const fn with_connection_mode(mut self, mode: ConnectionMode) -> Self {
        self.connection_mode = mode;
        self
    }

    #[must_use]
    pub fn node_draggable(&self, node: NodeFacts<'_>) -> bool {
        !node.hidden && node.draggable.unwrap_or(self.default_draggable)
    }

    #[must_use]
    pub fn node_selectable(&self, node: NodeFacts<'_>) -> bool {
        !node.hidden && node.selectable.unwrap_or(self.default_selectable)
    }

    #[must_use]
    pub fn node_deletable(&self, node: NodeFacts<'_>) -> bool {
        !node.hidden && node.deletable.unwrap_or(self.default_deletable)
    }

    #[must_use]
    pub fn edge_selectable(&self, edge: EdgeFacts<'_>) -> bool {
        !edge.hidden && edge.selectable.unwrap_or(self.default_selectable)
    }

    #[must_use]
    pub fn edge_deletable(&self, edge: EdgeFacts<'_>) -> bool {
        !edge.hidden && edge.deletable.unwrap_or(self.default_deletable)
    }

    #[must_use]
    pub fn edge_reconnectable(&self, edge: EdgeFacts<'_>, endpoint: EdgeEndpoint) -> bool {
        !edge.hidden
            && edge
                .reconnectable
                .unwrap_or(self.default_reconnectable)
                .allows(endpoint)
    }
}

/// Structured reason a candidate connection was rejected.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ConnectionRejection {
    #[error("missing port {0}")]
    MissingPort(PortId),
    #[error("cannot connect a port to itself")]
    SamePort,
    #[error("self-loop connections on node {0} are not allowed")]
    SelfLoop(NodeId),
    #[error("incompatible port directions")]
    IncompatibleDirection,
    #[error("duplicate connection already exists")]
    DuplicateConnection,
    #[error("port {0} is at single-edge capacity")]
    CapacityExceeded(PortId),
    #[error("connection would introduce a cycle")]
    CycleDetected,
    #[error("{0}")]
    Custom(String),
}

/// Result of evaluating a candidate connection between two ports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionDecision {
    Allowed {
        from: PortId,
        to: PortId,
        replaced_edges: Vec<EdgeId>,
    },
    Rejected(ConnectionRejection),
}

impl ConnectionDecision {
    #[must_use]
    pub const fn is_allowed(&self) -> bool {
        matches!(self, Self::Allowed { .. })
    }
}

/// Optional application connection validator callback `(from_port, to_port) -> Result<(), reason>`.
pub type ConnectionValidator<'a> = &'a dyn Fn(PortId, PortId) -> Result<(), String>;

/// Synchronously evaluates whether connecting `a` and `b` is allowed under `policy` and an optional
/// custom validator. In `Strict` mode, `(In, Out)` pairs are automatically normalized to `(Out, In)`.
#[must_use]
pub fn evaluate_connection(
    source: &dyn GraphSource,
    policy: &GraphPolicy,
    a: PortId,
    b: PortId,
    ignoring_edge: Option<EdgeId>,
    custom_validator: Option<ConnectionValidator<'_>>,
) -> ConnectionDecision {
    if a == b {
        return ConnectionDecision::Rejected(ConnectionRejection::SamePort);
    }
    let Some(port_a) = source.port(a) else {
        return ConnectionDecision::Rejected(ConnectionRejection::MissingPort(a));
    };
    let Some(port_b) = source.port(b) else {
        return ConnectionDecision::Rejected(ConnectionRejection::MissingPort(b));
    };

    let (from, to) = match policy.connection_mode {
        ConnectionMode::Strict => match (port_a.direction, port_b.direction) {
            (PortDirection::Out, PortDirection::In) => (port_a, port_b),
            (PortDirection::In, PortDirection::Out) => (port_b, port_a),
            _ => {
                return ConnectionDecision::Rejected(ConnectionRejection::IncompatibleDirection);
            }
        },
        ConnectionMode::Loose => (port_a, port_b),
    };

    if !policy.allow_self_loops && from.node == to.node {
        return ConnectionDecision::Rejected(ConnectionRejection::SelfLoop(from.node));
    }

    let mut duplicate = false;
    source.for_each_port_edge(from.id, &mut |edge_id| {
        if Some(edge_id) == ignoring_edge {
            return;
        }
        if let Some(edge) = source.edge(edge_id)
            && edge.from == from.id
            && edge.to == to.id
        {
            duplicate = true;
        }
    });
    if duplicate {
        return ConnectionDecision::Rejected(ConnectionRejection::DuplicateConnection);
    }

    let mut replaced_edges = BTreeSet::new();
    for port in [from, to] {
        if port.capacity == PortCapacity::Single {
            let mut existing = Vec::new();
            source.for_each_port_edge(port.id, &mut |edge_id| {
                if Some(edge_id) != ignoring_edge {
                    existing.push(edge_id);
                }
            });
            if !existing.is_empty() {
                if policy.replace_on_single_capacity {
                    replaced_edges.extend(existing);
                } else {
                    return ConnectionDecision::Rejected(ConnectionRejection::CapacityExceeded(
                        port.id,
                    ));
                }
            }
        }
    }

    if !policy.allow_cycles
        && creates_cycle(source, from.node, to.node, ignoring_edge, &replaced_edges)
    {
        return ConnectionDecision::Rejected(ConnectionRejection::CycleDetected);
    }

    if let Some(validator) = custom_validator
        && let Err(reason) = validator(from.id, to.id)
    {
        return ConnectionDecision::Rejected(ConnectionRejection::Custom(reason));
    }

    ConnectionDecision::Allowed {
        from: from.id,
        to: to.id,
        replaced_edges: replaced_edges.into_iter().collect(),
    }
}

fn creates_cycle(
    source: &dyn GraphSource,
    from_node: NodeId,
    to_node: NodeId,
    ignoring_edge: Option<EdgeId>,
    replaced_edges: &BTreeSet<EdgeId>,
) -> bool {
    if from_node == to_node {
        return true;
    }
    let mut visited = BTreeSet::from([to_node]);
    let mut stack = vec![to_node];
    while let Some(current) = stack.pop() {
        let mut next_nodes = Vec::new();
        source.for_each_node_edge(current, &mut |edge_id| {
            if Some(edge_id) == ignoring_edge || replaced_edges.contains(&edge_id) {
                return;
            }
            let Some(edge) = source.edge(edge_id) else {
                return;
            };
            let (Some(src), Some(dst)) = (source.port(edge.from), source.port(edge.to)) else {
                return;
            };
            if src.node == current {
                next_nodes.push(dst.node);
            }
        });
        for next in next_nodes {
            if next == from_node {
                return true;
            }
            if visited.insert(next) {
                stack.push(next);
            }
        }
    }
    false
}

/// Plain serializable graph mutation emitted by canvas interactions (unified for uncontrolled and
/// controlled modes).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum GraphChange {
    MoveNodes(Vec<(NodeId, CanvasPoint)>),
    ResizeNode {
        node: NodeId,
        size: Option<CanvasSize>,
    },
    Connect {
        from: PortId,
        to: PortId,
    },
    Reconnect {
        edge: EdgeId,
        endpoint: EdgeEndpoint,
        to: PortId,
    },
    Disconnect(EdgeId),
    Delete {
        nodes: Vec<NodeId>,
        edges: Vec<EdgeId>,
    },
}

/// Summary of mutations committed by a [`GraphStore`] operation.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ChangeSummary {
    pub changed: bool,
    pub added_edges: Vec<EdgeId>,
    pub removed_edges: Vec<EdgeId>,
    pub removed_nodes: Vec<NodeId>,
}

/// Errors returned by [`GraphStore`] operations.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StoreError {
    #[error("missing node {0}")]
    MissingNode(NodeId),
    #[error("missing port {0}")]
    MissingPort(PortId),
    #[error("missing edge {0}")]
    MissingEdge(EdgeId),
    #[error("invalid non-finite or non-positive geometry")]
    InvalidGeometry,
    #[error(transparent)]
    ConnectionRejected(#[from] ConnectionRejection),
    #[error("graph validation failed with {0} error(s)")]
    Validation(usize, Vec<GraphValidationError>),
    #[error("json error: {0}")]
    Json(String),
}

#[derive(Debug, Default, Clone)]
struct GraphIndex {
    node_ports: BTreeMap<NodeId, BTreeSet<PortId>>,
    port_edges: BTreeMap<PortId, BTreeSet<EdgeId>>,
    node_edges: BTreeMap<NodeId, BTreeSet<EdgeId>>,
}

impl GraphIndex {
    fn rebuild<N, E>(graph: &Graph<N, E>) -> Self {
        let mut index = Self::default();
        for (&port_id, port) in &graph.ports {
            index
                .node_ports
                .entry(port.node)
                .or_default()
                .insert(port_id);
        }
        for (&edge_id, edge) in &graph.edges {
            index
                .port_edges
                .entry(edge.from)
                .or_default()
                .insert(edge_id);
            index.port_edges.entry(edge.to).or_default().insert(edge_id);
            if let Some(src) = graph.ports.get(&edge.from) {
                index
                    .node_edges
                    .entry(src.node)
                    .or_default()
                    .insert(edge_id);
            }
            if let Some(dst) = graph.ports.get(&edge.to) {
                index
                    .node_edges
                    .entry(dst.node)
                    .or_default()
                    .insert(edge_id);
            }
        }
        index
    }
}

struct UndoEntry<N, E> {
    snapshot: Graph<N, E>,
    coalesce_key: Option<String>,
}

/// Owned, synchronous, undo-capable graph store (uncontrolled mode).
pub struct GraphStore<N = Value, E = Value> {
    graph: Graph<N, E>,
    index: GraphIndex,
    policy: GraphPolicy,
    #[allow(clippy::type_complexity)]
    validator: Option<Box<dyn Fn(&Graph<N, E>, PortId, PortId) -> Result<(), String>>>,
    revision: u64,
    undo_stack: VecDeque<UndoEntry<N, E>>,
    redo_stack: Vec<Graph<N, E>>,
    max_history: usize,
}

impl<N: Clone, E: Clone + Default> Default for GraphStore<N, E> {
    fn default() -> Self {
        Self::new(Graph::new())
    }
}

impl<N: Clone, E: Clone> GraphStore<N, E> {
    /// Creates a store wrapping `graph` with default policy and 100-entry undo history.
    #[must_use]
    pub fn new(graph: Graph<N, E>) -> Self {
        let index = GraphIndex::rebuild(&graph);
        Self {
            graph,
            index,
            policy: GraphPolicy::default(),
            validator: None,
            revision: 0,
            undo_stack: VecDeque::new(),
            redo_stack: Vec::new(),
            max_history: 100,
        }
    }

    #[must_use]
    pub fn with_policy(mut self, policy: GraphPolicy) -> Self {
        self.policy = policy;
        self
    }

    #[must_use]
    pub fn with_max_history(mut self, max_history: usize) -> Self {
        self.max_history = max_history;
        self
    }

    /// Installs a custom connection validation callback evaluated on every connect/reconnect.
    #[must_use]
    pub fn with_connection_validator(
        mut self,
        validator: impl Fn(&Graph<N, E>, PortId, PortId) -> Result<(), String> + 'static,
    ) -> Self {
        self.validator = Some(Box::new(validator));
        self
    }

    #[must_use]
    pub fn graph(&self) -> &Graph<N, E> {
        &self.graph
    }

    #[must_use]
    pub fn policy(&self) -> GraphPolicy {
        self.policy
    }

    pub fn set_policy(&mut self, policy: GraphPolicy) {
        self.policy = policy;
    }

    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    #[must_use]
    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    #[must_use]
    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    /// Evaluates whether connecting `a` and `b` is permitted under this store's policy and
    /// custom validator.
    #[must_use]
    pub fn evaluate_connection(
        &self,
        a: PortId,
        b: PortId,
        ignoring_edge: Option<EdgeId>,
    ) -> ConnectionDecision {
        let custom = self
            .validator
            .as_ref()
            .map(|v| move |from: PortId, to: PortId| v(&self.graph, from, to));
        evaluate_connection(
            self,
            &self.policy,
            a,
            b,
            ignoring_edge,
            custom.as_ref().map(|f| f as ConnectionValidator<'_>),
        )
    }

    /// Runs an arbitrary validated mutation as a single undoable step.
    pub fn mutate(&mut self, f: impl FnOnce(&mut Graph<N, E>)) {
        self.push_undo(None);
        f(&mut self.graph);
        self.commit_rebuild();
    }

    /// Replaces the entire graph document and clears undo/redo history.
    pub fn replace_graph(&mut self, graph: Graph<N, E>) -> Result<(), StoreError> {
        if let Err(errors) = graph.validate() {
            return Err(StoreError::Validation(errors.len(), errors));
        }
        self.graph = graph;
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.commit_rebuild();
        Ok(())
    }

    /// Adds a node and optional ports in one undo step.
    pub fn add_node_with_ports(
        &mut self,
        node: Node<N>,
        ports: impl IntoIterator<Item = Port>,
    ) -> NodeId {
        self.push_undo(None);
        let id = self.graph.add_node(node);
        for mut port in ports {
            port.node = id;
            self.graph.add_port(port);
        }
        self.commit_rebuild();
        id
    }

    /// Adds a port to an existing node.
    pub fn add_port(&mut self, port: Port) -> Result<PortId, StoreError> {
        if !self.graph.nodes.contains_key(&port.node) {
            return Err(StoreError::MissingNode(port.node));
        }
        self.push_undo(None);
        let id = self.graph.add_port(port);
        self.commit_rebuild();
        Ok(id)
    }

    /// Removes a port and its incident edges.
    pub fn remove_port(&mut self, port: PortId) -> Result<Port, StoreError> {
        if !self.graph.ports.contains_key(&port) {
            return Err(StoreError::MissingPort(port));
        }
        self.push_undo(None);
        let removed = self
            .graph
            .remove_port(port)
            .ok_or(StoreError::MissingPort(port))?;
        self.commit_rebuild();
        Ok(removed)
    }

    /// Mutates a node's typed payload directly in place as one undo step.
    pub fn update_node_data<R>(
        &mut self,
        node: NodeId,
        f: impl FnOnce(&mut N) -> R,
    ) -> Result<R, StoreError> {
        self.update_node_data_inner(node, None, f)
    }

    /// Mutates a node's typed payload while coalescing consecutive edits with the same `coalesce_key`
    /// (ideal for text typing or slider drags).
    pub fn update_node_data_coalesced<R>(
        &mut self,
        node: NodeId,
        coalesce_key: impl Into<String>,
        f: impl FnOnce(&mut N) -> R,
    ) -> Result<R, StoreError> {
        self.update_node_data_inner(node, Some(coalesce_key.into()), f)
    }

    fn update_node_data_inner<R>(
        &mut self,
        node: NodeId,
        coalesce_key: Option<String>,
        f: impl FnOnce(&mut N) -> R,
    ) -> Result<R, StoreError> {
        if !self.graph.nodes.contains_key(&node) {
            return Err(StoreError::MissingNode(node));
        }
        self.push_undo(coalesce_key);
        let entry = self
            .graph
            .nodes
            .get_mut(&node)
            .ok_or(StoreError::MissingNode(node))?;
        let out = f(&mut entry.data);
        self.revision = self.revision.wrapping_add(1);
        Ok(out)
    }

    /// Moves one or more nodes atomically in a single undo step.
    pub fn move_nodes(
        &mut self,
        moves: impl IntoIterator<Item = (NodeId, CanvasPoint)>,
    ) -> Result<bool, StoreError> {
        let moves: Vec<_> = moves.into_iter().collect();
        if moves.is_empty() {
            return Ok(false);
        }
        let mut any_changed = false;
        for &(id, pos) in &moves {
            if !pos.is_finite() {
                return Err(StoreError::InvalidGeometry);
            }
            let node = self
                .graph
                .nodes
                .get(&id)
                .ok_or(StoreError::MissingNode(id))?;
            if node.pos != pos {
                any_changed = true;
            }
        }
        if !any_changed {
            return Ok(false);
        }
        self.push_undo(None);
        for (id, pos) in moves {
            if let Some(node) = self.graph.nodes.get_mut(&id) {
                node.pos = pos;
            }
        }
        self.revision = self.revision.wrapping_add(1);
        Ok(true)
    }

    /// Sets or clears a node's explicit authored size.
    pub fn resize_node(
        &mut self,
        id: NodeId,
        size: Option<CanvasSize>,
    ) -> Result<bool, StoreError> {
        if let Some(s) = size
            && !s.is_positive_finite()
        {
            return Err(StoreError::InvalidGeometry);
        }
        let current = self
            .graph
            .nodes
            .get(&id)
            .ok_or(StoreError::MissingNode(id))?
            .size;
        if current == size {
            return Ok(false);
        }
        self.push_undo(None);
        if let Some(node) = self.graph.nodes.get_mut(&id) {
            node.size = size;
        }
        self.revision = self.revision.wrapping_add(1);
        Ok(true)
    }

    /// Connects two ports with a supplied edge payload `data`, honoring [`GraphPolicy`] and custom
    /// connection validation.
    pub fn connect_with_data(
        &mut self,
        a: PortId,
        b: PortId,
        data: E,
    ) -> Result<(EdgeId, Vec<EdgeId>), StoreError> {
        let (from, to, replaced) = match self.evaluate_connection(a, b, None) {
            ConnectionDecision::Allowed {
                from,
                to,
                replaced_edges,
            } => (from, to, replaced_edges),
            ConnectionDecision::Rejected(reason) => {
                return Err(StoreError::ConnectionRejected(reason));
            }
        };
        self.push_undo(None);
        for edge_id in &replaced {
            self.graph.remove_edge(*edge_id);
        }
        let id = self.graph.add_edge(Edge::with_data(from, to, data));
        self.commit_rebuild();
        Ok((id, replaced))
    }

    /// Reconnects one endpoint of an existing edge to `to_port`.
    pub fn reconnect(
        &mut self,
        edge_id: EdgeId,
        endpoint: EdgeEndpoint,
        to_port: PortId,
    ) -> Result<Vec<EdgeId>, StoreError> {
        let edge = self
            .graph
            .edges
            .get(&edge_id)
            .ok_or(StoreError::MissingEdge(edge_id))?;
        let (a, b) = match endpoint {
            EdgeEndpoint::Source => (to_port, edge.to),
            EdgeEndpoint::Target => (edge.from, to_port),
        };
        let (from, to, replaced) = match self.evaluate_connection(a, b, Some(edge_id)) {
            ConnectionDecision::Allowed {
                from,
                to,
                replaced_edges,
            } => (from, to, replaced_edges),
            ConnectionDecision::Rejected(reason) => {
                return Err(StoreError::ConnectionRejected(reason));
            }
        };
        self.push_undo(None);
        for removed_id in &replaced {
            self.graph.remove_edge(*removed_id);
        }
        if let Some(edge) = self.graph.edges.get_mut(&edge_id) {
            edge.from = from;
            edge.to = to;
        }
        self.commit_rebuild();
        Ok(replaced)
    }

    /// Removes a single edge.
    pub fn disconnect(&mut self, edge_id: EdgeId) -> Result<Edge<E>, StoreError> {
        if !self.graph.edges.contains_key(&edge_id) {
            return Err(StoreError::MissingEdge(edge_id));
        }
        self.push_undo(None);
        let removed = self
            .graph
            .remove_edge(edge_id)
            .ok_or(StoreError::MissingEdge(edge_id))?;
        self.commit_rebuild();
        Ok(removed)
    }

    /// Deletes a set of nodes and edges (respecting policy deletability) in one undo step.
    pub fn delete(
        &mut self,
        nodes: impl IntoIterator<Item = NodeId>,
        edges: impl IntoIterator<Item = EdgeId>,
    ) -> ChangeSummary {
        let removable_nodes: Vec<NodeId> = nodes
            .into_iter()
            .filter(|&id| self.node(id).is_some_and(|n| self.policy.node_deletable(n)))
            .collect();
        let removable_edges: Vec<EdgeId> = edges
            .into_iter()
            .filter(|&id| self.edge(id).is_some_and(|e| self.policy.edge_deletable(e)))
            .collect();
        if removable_nodes.is_empty() && removable_edges.is_empty() {
            return ChangeSummary::default();
        }
        self.push_undo(None);
        let mut summary = ChangeSummary {
            changed: true,
            ..ChangeSummary::default()
        };
        let before_edges: BTreeSet<EdgeId> = self.graph.edges.keys().copied().collect();
        for node_id in removable_nodes {
            if self.graph.remove_node(node_id).is_some() {
                summary.removed_nodes.push(node_id);
            }
        }
        for edge_id in removable_edges {
            self.graph.remove_edge(edge_id);
        }
        let after_edges: BTreeSet<EdgeId> = self.graph.edges.keys().copied().collect();
        summary.removed_edges = before_edges.difference(&after_edges).copied().collect();
        self.commit_rebuild();
        summary
    }

    /// Reverts to the previous undo snapshot.
    pub fn undo(&mut self) -> bool {
        let Some(entry) = self.undo_stack.pop_back() else {
            return false;
        };
        let current = std::mem::replace(&mut self.graph, entry.snapshot);
        self.redo_stack.push(current);
        self.commit_rebuild();
        true
    }

    /// Re-applies the most recently undone snapshot.
    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo_stack.pop() else {
            return false;
        };
        let current = std::mem::replace(&mut self.graph, next);
        self.undo_stack.push_back(UndoEntry {
            snapshot: current,
            coalesce_key: None,
        });
        self.commit_rebuild();
        true
    }

    fn push_undo(&mut self, coalesce_key: Option<String>) {
        if self.max_history == 0 {
            return;
        }
        self.redo_stack.clear();
        if let Some(key) = &coalesce_key
            && self
                .undo_stack
                .back()
                .and_then(|e| e.coalesce_key.as_deref())
                == Some(key.as_str())
        {
            return;
        }
        while self.undo_stack.len() >= self.max_history {
            self.undo_stack.pop_front();
        }
        self.undo_stack.push_back(UndoEntry {
            snapshot: self.graph.clone(),
            coalesce_key,
        });
    }

    fn commit_rebuild(&mut self) {
        self.index = GraphIndex::rebuild(&self.graph);
        self.revision = self.revision.wrapping_add(1);
    }
}

impl<N: Clone, E: Clone + Default> GraphStore<N, E> {
    /// Connects two ports using `E::default()` for the new edge payload.
    pub fn connect(&mut self, a: PortId, b: PortId) -> Result<(EdgeId, Vec<EdgeId>), StoreError> {
        self.connect_with_data(a, b, E::default())
    }

    /// Applies a batch of [`GraphChange`] items emitted by [`crate::CanvasController`].
    pub fn apply_changes(&mut self, changes: &[GraphChange]) -> Result<ChangeSummary, StoreError> {
        let mut total = ChangeSummary::default();
        for change in changes {
            match change {
                GraphChange::MoveNodes(moves) => {
                    if self.move_nodes(moves.iter().copied())? {
                        total.changed = true;
                    }
                }
                GraphChange::ResizeNode { node, size } => {
                    if self.resize_node(*node, *size)? {
                        total.changed = true;
                    }
                }
                GraphChange::Connect { from, to } => {
                    let (added, replaced) = self.connect(*from, *to)?;
                    total.changed = true;
                    total.added_edges.push(added);
                    total.removed_edges.extend(replaced);
                }
                GraphChange::Reconnect { edge, endpoint, to } => {
                    let replaced = self.reconnect(*edge, *endpoint, *to)?;
                    total.changed = true;
                    total.removed_edges.extend(replaced);
                }
                GraphChange::Disconnect(edge) => {
                    self.disconnect(*edge)?;
                    total.changed = true;
                    total.removed_edges.push(*edge);
                }
                GraphChange::Delete { nodes, edges } => {
                    let sub = self.delete(nodes.iter().copied(), edges.iter().copied());
                    if sub.changed {
                        total.changed = true;
                        total.removed_nodes.extend(sub.removed_nodes);
                        total.removed_edges.extend(sub.removed_edges);
                    }
                }
            }
        }
        Ok(total)
    }
}

impl<N: Clone + Serialize + DeserializeOwned, E: Clone + Serialize + DeserializeOwned>
    GraphStore<N, E>
{
    /// Serializes the graph document to pretty JSON.
    pub fn to_json_pretty(&self) -> Result<String, StoreError> {
        serde_json::to_string_pretty(&self.graph).map_err(|e| StoreError::Json(e.to_string()))
    }

    /// Deserializes and validates a graph document from JSON.
    pub fn from_json(json: &str) -> Result<Self, StoreError> {
        let graph: Graph<N, E> =
            serde_json::from_str(json).map_err(|e| StoreError::Json(e.to_string()))?;
        if let Err(errors) = graph.validate() {
            return Err(StoreError::Validation(errors.len(), errors));
        }
        Ok(Self::new(graph))
    }
}

impl<N, E> GraphSource for GraphStore<N, E> {
    fn revision(&self) -> u64 {
        self.revision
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
}
