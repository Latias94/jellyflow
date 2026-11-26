use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde::{Deserialize, Serialize};

use crate::geometry::{CanvasPoint, CanvasSize};
use crate::ids::{EdgeId, NodeId, PortId};
use crate::model::{
    Edge, EdgeEndpoint, EdgeReconnectable, EdgeRoute, Graph, GraphValidationError, HandlePosition,
    Node, Port, PortCapacity, PortDirection, valid_origin,
};
use crate::policy::{
    ConnectionDecision, ConnectionRejection, ConnectionValidator, GraphPolicy, evaluate_connection,
};

/// Read-only projection of one node for renderer-neutral view/layout/interaction queries.
#[derive(Debug, Clone)]
pub struct NodeFacts<'a> {
    pub id: NodeId,
    pub kind: Cow<'a, str>,
    pub pos: CanvasPoint,
    pub size: Option<CanvasSize>,
    pub origin: (f32, f32),
    pub hidden: bool,
    pub draggable: Option<bool>,
    pub selectable: Option<bool>,
    pub deletable: Option<bool>,
    pub resizable: Option<bool>,
    pub z_index: i32,
    pub group: bool,
}

/// Read-only projection of one port.
#[derive(Debug, Clone)]
pub struct PortFacts<'a> {
    pub id: PortId,
    pub node: NodeId,
    pub key: Cow<'a, str>,
    pub direction: PortDirection,
    pub capacity: PortCapacity,
    pub side: Option<HandlePosition>,
}

impl PortFacts<'_> {
    #[must_use]
    pub fn resolved_side(&self) -> HandlePosition {
        self.side
            .unwrap_or_else(|| HandlePosition::fallback_for_direction(self.direction))
    }
}

/// Read-only projection of one edge.
#[derive(Debug, Clone)]
pub struct EdgeFacts<'a> {
    pub id: EdgeId,
    pub from: PortId,
    pub to: PortId,
    pub route: EdgeRoute,
    pub label: Option<Cow<'a, str>>,
    pub hidden: bool,
    pub selectable: Option<bool>,
    pub deletable: Option<bool>,
    pub reconnectable: Option<EdgeReconnectable>,
    pub interaction_width: Option<f32>,
}

/// Dyn-compatible read-only graph source implemented by [`GraphStore`], [`Graph`],
/// or any external application domain model (controlled mode).
pub trait GraphSource {
    /// Optional monotonically increasing revision number bumped whenever graph facts change.
    ///
    /// Return `Some(rev)` for versioned stores (enabling O(1) no-op `sync_graph` checks), or
    /// `None` for unversioned plain structs like [`Graph`].
    fn revision(&self) -> Option<u64>;
    fn node(&self, id: NodeId) -> Option<NodeFacts<'_>>;
    fn for_each_node(&self, f: &mut dyn FnMut(NodeFacts<'_>));
    fn port(&self, id: PortId) -> Option<PortFacts<'_>>;
    fn for_each_node_port(&self, node: NodeId, f: &mut dyn FnMut(PortFacts<'_>));
    fn edge(&self, id: EdgeId) -> Option<EdgeFacts<'_>>;
    fn for_each_edge(&self, f: &mut dyn FnMut(EdgeFacts<'_>));

    /// Visits all edge IDs incident to `port`. Default implementation scans `for_each_edge`;
    /// indexed stores like [`GraphStore`] override this in O(degree).
    fn for_each_port_edge(&self, port: PortId, f: &mut dyn FnMut(EdgeId)) {
        self.for_each_edge(&mut |edge| {
            if edge.from == port || edge.to == port {
                f(edge.id);
            }
        });
    }

    /// Visits all edge IDs incident to `node`. Default implementation scans `for_each_edge`;
    /// indexed stores like [`GraphStore`] override this in O(degree).
    fn for_each_node_edge(&self, node: NodeId, f: &mut dyn FnMut(EdgeId)) {
        self.for_each_edge(&mut |edge| {
            let from_match = self.port(edge.from).is_some_and(|p| p.node == node);
            let to_match = self.port(edge.to).is_some_and(|p| p.node == node);
            if from_match || to_match {
                f(edge.id);
            }
        });
    }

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
        kind: Cow::Borrowed(&node.kind),
        pos: node.pos,
        size: node.size,
        origin: node.origin,
        hidden: node.hidden,
        draggable: node.draggable,
        selectable: node.selectable,
        deletable: node.deletable,
        resizable: node.resizable,
        z_index: node.z_index,
        group: node.group,
    }
}

fn port_to_facts<P>(port: &Port<P>) -> PortFacts<'_> {
    PortFacts {
        id: port.id,
        node: port.node,
        key: Cow::Borrowed(&port.key),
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
        label: edge.label.as_deref().map(Cow::Borrowed),
        hidden: edge.hidden,
        selectable: edge.selectable,
        deletable: edge.deletable,
        reconnectable: edge.reconnectable,
        interaction_width: edge.interaction_width,
    }
}

impl<N, E, P> GraphSource for Graph<N, E, P> {
    fn revision(&self) -> Option<u64> {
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
    SetEdgeRoute {
        edge: EdgeId,
        route: EdgeRoute,
    },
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
    #[error("node {0} already exists")]
    DuplicateNode(NodeId),
    #[error("port {0} already exists")]
    DuplicatePort(PortId),
    #[error("invalid non-finite or non-positive geometry")]
    InvalidGeometry,
    #[error("edge {edge} cannot be reconnected at {endpoint:?} under current policy")]
    ReconnectNotAllowed {
        edge: EdgeId,
        endpoint: EdgeEndpoint,
    },
    #[error(transparent)]
    ConnectionRejected(#[from] ConnectionRejection),
    #[error("graph validation failed with {0} error(s)")]
    Validation(usize, Vec<GraphValidationError>),
    #[cfg(feature = "json")]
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
    fn rebuild<N, E, P>(graph: &Graph<N, E, P>) -> Self {
        let mut index = Self::default();
        for port in graph.ports.values() {
            index.insert_port(port.node, port.id);
        }
        for edge in graph.edges.values() {
            let src_node = graph.ports.get(&edge.from).map(|p| p.node);
            let dst_node = graph.ports.get(&edge.to).map(|p| p.node);
            index.insert_edge(edge.id, edge.from, edge.to, src_node, dst_node);
        }
        index
    }

    fn insert_port(&mut self, node: NodeId, port: PortId) {
        self.node_ports.entry(node).or_default().insert(port);
    }

    fn remove_port(&mut self, node: NodeId, port: PortId) {
        if let Some(ports) = self.node_ports.get_mut(&node) {
            ports.remove(&port);
            if ports.is_empty() {
                self.node_ports.remove(&node);
            }
        }
        self.port_edges.remove(&port);
    }

    fn insert_edge(
        &mut self,
        edge: EdgeId,
        from: PortId,
        to: PortId,
        from_node: Option<NodeId>,
        to_node: Option<NodeId>,
    ) {
        self.port_edges.entry(from).or_default().insert(edge);
        self.port_edges.entry(to).or_default().insert(edge);
        if let Some(n) = from_node {
            self.node_edges.entry(n).or_default().insert(edge);
        }
        if let Some(n) = to_node {
            self.node_edges.entry(n).or_default().insert(edge);
        }
    }

    fn remove_edge(
        &mut self,
        edge: EdgeId,
        from: PortId,
        to: PortId,
        from_node: Option<NodeId>,
        to_node: Option<NodeId>,
    ) {
        for pid in [from, to] {
            if let Some(set) = self.port_edges.get_mut(&pid) {
                set.remove(&edge);
                if set.is_empty() {
                    self.port_edges.remove(&pid);
                }
            }
        }
        for nid in [from_node, to_node].into_iter().flatten() {
            if let Some(set) = self.node_edges.get_mut(&nid) {
                set.remove(&edge);
                if set.is_empty() {
                    self.node_edges.remove(&nid);
                }
            }
        }
    }
}

#[derive(Clone)]
enum UndoOp<N, E, P> {
    MoveNodes(Vec<(NodeId, CanvasPoint, CanvasPoint)>),
    ResizeNode {
        node: NodeId,
        before: Option<CanvasSize>,
        after: Option<CanvasSize>,
    },
    UpdateNodeData {
        node: NodeId,
        before: N,
        after: N,
    },
    AddSubgraph {
        nodes: Vec<Node<N>>,
        ports: Vec<Port<P>>,
        edges: Vec<Edge<E>>,
    },
    AddPort(Port<P>),
    RemovePort {
        port: Port<P>,
        edges: Vec<Edge<E>>,
    },
    Connect {
        added: Edge<E>,
        removed: Vec<Edge<E>>,
    },
    Reconnect {
        edge: EdgeId,
        old_from: PortId,
        old_to: PortId,
        new_from: PortId,
        new_to: PortId,
        removed: Vec<Edge<E>>,
    },
    RemoveEdge(Edge<E>),
    SetEdgeRoute {
        edge: EdgeId,
        before: EdgeRoute,
        after: EdgeRoute,
    },
    Delete {
        nodes: Vec<Node<N>>,
        ports: Vec<Port<P>>,
        edges: Vec<Edge<E>>,
    },
    Batch(Vec<UndoOp<N, E, P>>),
    Snapshot {
        before: Box<Graph<N, E, P>>,
        after: Box<Graph<N, E, P>>,
    },
}

struct UndoEntry<N, E, P> {
    op: UndoOp<N, E, P>,
    coalesce_key: Option<String>,
}

/// Portable snapshot of a copied subgraph (nodes, their ports, and internal edges).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GraphClipboard<N = (), E = (), P = ()> {
    pub nodes: Vec<Node<N>>,
    pub ports: Vec<Port<P>>,
    pub edges: Vec<Edge<E>>,
    #[serde(default)]
    pub paste_count: u32,
}

impl<N, E, P> Default for GraphClipboard<N, E, P> {
    fn default() -> Self {
        Self {
            nodes: Vec::new(),
            ports: Vec::new(),
            edges: Vec::new(),
            paste_count: 0,
        }
    }
}

impl<N, E, P> GraphClipboard<N, E, P> {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }
}

/// Owned, synchronous, undo-capable graph store (uncontrolled mode).
pub struct GraphStore<N = (), E = (), P = ()> {
    graph: Graph<N, E, P>,
    index: GraphIndex,
    policy: GraphPolicy,
    #[allow(clippy::type_complexity)]
    validator: Option<Box<dyn Fn(&Graph<N, E, P>, PortId, PortId) -> Result<(), String>>>,
    revision: u64,
    undo_stack: VecDeque<UndoEntry<N, E, P>>,
    redo_stack: Vec<UndoEntry<N, E, P>>,
    clipboard: Option<GraphClipboard<N, E, P>>,
    max_history: usize,
}

impl<N, E, P> Default for GraphStore<N, E, P> {
    fn default() -> Self {
        Self::new(Graph::new())
    }
}

impl<N, E, P> GraphStore<N, E, P> {
    /// Creates a store wrapping `graph` with default policy and 100-entry undo history.
    #[must_use]
    pub fn new(graph: Graph<N, E, P>) -> Self {
        let index = GraphIndex::rebuild(&graph);
        Self {
            graph,
            index,
            policy: GraphPolicy::default(),
            validator: None,
            revision: 0,
            undo_stack: VecDeque::new(),
            redo_stack: Vec::new(),
            clipboard: None,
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
        validator: impl Fn(&Graph<N, E, P>, PortId, PortId) -> Result<(), String> + 'static,
    ) -> Self {
        self.validator = Some(Box::new(validator));
        self
    }

    #[must_use]
    pub fn graph(&self) -> &Graph<N, E, P> {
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

    #[must_use]
    pub fn has_clipboard(&self) -> bool {
        self.clipboard.as_ref().is_some_and(|c| !c.is_empty())
    }

    /// Breaks coalescing on the latest undo entry so the next gesture starts a fresh undo group.
    pub fn seal_undo_group(&mut self) {
        if let Some(last) = self.undo_stack.back_mut() {
            last.coalesce_key = None;
        }
    }

    /// Runs ONLY this store's custom connection validator (without re-running structural policy
    /// or cycle detection). Safe to pass into [`evaluate_connection`] with an `ignoring_edge`.
    pub fn validate_custom_connection(&self, from: PortId, to: PortId) -> Result<(), String> {
        match &self.validator {
            Some(v) => v(&self.graph, from, to),
            None => Ok(()),
        }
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

    /// Replaces the entire graph document and clears undo/redo history.
    pub fn replace_graph(&mut self, graph: Graph<N, E, P>) -> Result<(), StoreError> {
        if let Err(errors) = graph.validate() {
            return Err(StoreError::Validation(errors.len(), errors));
        }
        self.graph = graph;
        self.index = GraphIndex::rebuild(&self.graph);
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.bump_revision();
        Ok(())
    }

    fn bump_revision(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }
}

type ExecResult<T, N, E, P> = Result<(T, UndoOp<N, E, P>), StoreError>;
type OptExecResult<T, N, E, P> = Result<(T, Option<UndoOp<N, E, P>>), StoreError>;

impl<N: Clone, E: Clone, P: Clone> GraphStore<N, E, P> {
    /// Runs an arbitrary validated mutation as a single undoable step.
    /// Rolls back automatically if [`Graph::validate`] fails.
    pub fn mutate<R>(&mut self, f: impl FnOnce(&mut Graph<N, E, P>) -> R) -> Result<R, StoreError> {
        let before = self.graph.clone();
        let out = f(&mut self.graph);
        if let Err(errors) = self.graph.validate() {
            self.graph = before;
            return Err(StoreError::Validation(errors.len(), errors));
        }
        let after = self.graph.clone();
        self.index = GraphIndex::rebuild(&self.graph);
        self.push_undo_op(
            UndoOp::Snapshot {
                before: Box::new(before),
                after: Box::new(after),
            },
            None,
        );
        self.bump_revision();
        Ok(out)
    }

    /// Executes multiple store mutations as one atomic transaction and one single undo entry.
    /// If the closure returns `Err`, all intermediate edits are rolled back completely.
    pub fn transaction<R>(
        &mut self,
        f: impl FnOnce(&mut GraphTransaction<'_, N, E, P>) -> Result<R, StoreError>,
    ) -> Result<R, StoreError> {
        let mut tx = GraphTransaction {
            store: self,
            ops: Vec::new(),
        };
        match f(&mut tx) {
            Ok(val) => {
                let ops = tx.ops;
                if !ops.is_empty() {
                    let op = if ops.len() == 1 {
                        ops.into_iter().next().unwrap()
                    } else {
                        UndoOp::Batch(ops)
                    };
                    self.push_undo_op(op, None);
                    self.bump_revision();
                }
                Ok(val)
            }
            Err(err) => {
                let ops = tx.ops;
                for op in ops.iter().rev() {
                    self.apply_undo_op(op);
                }
                Err(err)
            }
        }
    }

    /// Adds a validated node and optional ports in one undo step.
    pub fn add_node_with_ports(
        &mut self,
        node: Node<N>,
        ports: impl IntoIterator<Item = Port<P>>,
    ) -> Result<NodeId, StoreError> {
        let (id, op) = self.exec_add_node_with_ports(node, ports)?;
        self.push_undo_op(op, None);
        self.bump_revision();
        Ok(id)
    }

    /// Adds a validated port to an existing node.
    pub fn add_port(&mut self, port: Port<P>) -> Result<PortId, StoreError> {
        let (id, op) = self.exec_add_port(port)?;
        self.push_undo_op(op, None);
        self.bump_revision();
        Ok(id)
    }

    /// Removes a port and its incident edges.
    pub fn remove_port(&mut self, port: PortId) -> Result<Port<P>, StoreError> {
        let (removed, op) = self.exec_remove_port(port)?;
        self.push_undo_op(op, None);
        self.bump_revision();
        Ok(removed)
    }

    /// Mutates a node's typed payload directly in place as one undo step.
    pub fn update_node_data<R>(
        &mut self,
        node: NodeId,
        f: impl FnOnce(&mut N) -> R,
    ) -> Result<R, StoreError> {
        let (out, op) = self.exec_update_node_data(node, f)?;
        self.push_undo_op(op, None);
        self.bump_revision();
        Ok(out)
    }

    /// Mutates a node's typed payload while coalescing consecutive edits with the same `coalesce_key`
    /// (ideal for text typing or slider drags).
    pub fn update_node_data_coalesced<R>(
        &mut self,
        node: NodeId,
        coalesce_key: impl Into<String>,
        f: impl FnOnce(&mut N) -> R,
    ) -> Result<R, StoreError> {
        let key = coalesce_key.into();
        let (out, op) = self.exec_update_node_data(node, f)?;
        self.push_undo_op(op, Some(key));
        self.bump_revision();
        Ok(out)
    }

    /// Moves one or more nodes atomically in a single undo step.
    pub fn move_nodes(
        &mut self,
        moves: impl IntoIterator<Item = (NodeId, CanvasPoint)>,
    ) -> Result<bool, StoreError> {
        let Some(op) = self.exec_move_nodes(moves)? else {
            return Ok(false);
        };
        self.push_undo_op(op, None);
        self.bump_revision();
        Ok(true)
    }

    /// Sets or clears a node's explicit authored size.
    pub fn resize_node(
        &mut self,
        id: NodeId,
        size: Option<CanvasSize>,
    ) -> Result<bool, StoreError> {
        let Some(op) = self.exec_resize_node(id, size)? else {
            return Ok(false);
        };
        self.push_undo_op(op, None);
        self.bump_revision();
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
        let ((id, replaced), op) = self.exec_connect_with_data(a, b, data)?;
        self.push_undo_op(op, None);
        self.bump_revision();
        Ok((id, replaced))
    }

    /// Reconnects one endpoint of an existing edge to `to_port`.
    pub fn reconnect(
        &mut self,
        edge_id: EdgeId,
        endpoint: EdgeEndpoint,
        to_port: PortId,
    ) -> Result<Vec<EdgeId>, StoreError> {
        let (replaced, op) = self.exec_reconnect(edge_id, endpoint, to_port)?;
        if let Some(op) = op {
            self.push_undo_op(op, None);
            self.bump_revision();
        }
        Ok(replaced)
    }

    /// Removes a single edge.
    pub fn disconnect(&mut self, edge_id: EdgeId) -> Result<Edge<E>, StoreError> {
        let (removed, op) = self.exec_disconnect(edge_id)?;
        self.push_undo_op(op, None);
        self.bump_revision();
        Ok(removed)
    }

    /// Updates an edge's visual routing style (`Bezier`, `SmoothStep`, `Orthogonal`, `Straight`)
    /// as one undoable step.
    pub fn set_edge_route(
        &mut self,
        edge_id: EdgeId,
        route: EdgeRoute,
    ) -> Result<bool, StoreError> {
        let Some(op) = self.exec_set_edge_route(edge_id, route)? else {
            return Ok(false);
        };
        self.push_undo_op(op, None);
        self.bump_revision();
        Ok(true)
    }

    /// Deletes a set of nodes and edges (respecting policy deletability) in one undo step.
    pub fn delete(
        &mut self,
        nodes: impl IntoIterator<Item = NodeId>,
        edges: impl IntoIterator<Item = EdgeId>,
    ) -> ChangeSummary {
        let (summary, op) = self.exec_delete(nodes, edges);
        if let Some(op) = op {
            self.push_undo_op(op, None);
            self.bump_revision();
        }
        summary
    }

    /// Captures a standalone [`GraphClipboard`] snapshot of `nodes`, their ports, and all internal
    /// edges connecting them.
    #[must_use]
    pub fn copy_subgraph(
        &self,
        nodes: impl IntoIterator<Item = NodeId>,
    ) -> GraphClipboard<N, E, P> {
        let source_nodes: BTreeSet<NodeId> = nodes
            .into_iter()
            .filter(|id| self.graph.nodes.contains_key(id))
            .collect();
        if source_nodes.is_empty() {
            return GraphClipboard::default();
        }
        let mut copied_nodes = Vec::with_capacity(source_nodes.len());
        let mut copied_ports = Vec::new();
        let mut port_ids = BTreeSet::new();
        for &nid in &source_nodes {
            if let Some(node) = self.graph.nodes.get(&nid) {
                copied_nodes.push(node.clone());
            }
            if let Some(pids) = self.index.node_ports.get(&nid) {
                for &pid in pids {
                    if let Some(port) = self.graph.ports.get(&pid) {
                        port_ids.insert(pid);
                        copied_ports.push(port.clone());
                    }
                }
            }
        }
        let mut candidate_edges = BTreeSet::new();
        for &nid in &source_nodes {
            if let Some(eids) = self.index.node_edges.get(&nid) {
                candidate_edges.extend(eids.iter().copied());
            }
        }
        let copied_edges: Vec<Edge<E>> = candidate_edges
            .into_iter()
            .filter_map(|eid| self.graph.edges.get(&eid))
            .filter(|e| port_ids.contains(&e.from) && port_ids.contains(&e.to))
            .cloned()
            .collect();
        GraphClipboard {
            nodes: copied_nodes,
            ports: copied_ports,
            edges: copied_edges,
            paste_count: 0,
        }
    }

    /// Pastes a [`GraphClipboard`] into this store with fresh IDs, cascading by
    /// `step_offset * (paste_count + 1)`, as one single atomic undo step.
    pub fn paste_subgraph(
        &mut self,
        clipboard: &mut GraphClipboard<N, E, P>,
        step_offset: CanvasPoint,
    ) -> Result<(Vec<NodeId>, Vec<EdgeId>), StoreError> {
        if !step_offset.is_finite() {
            return Err(StoreError::InvalidGeometry);
        }
        if clipboard.is_empty() {
            return Ok((Vec::new(), Vec::new()));
        }
        let step = (clipboard.paste_count.saturating_add(1)) as f32;
        let offset = CanvasPoint::new(step_offset.x * step, step_offset.y * step);
        if !offset.is_finite() {
            return Err(StoreError::InvalidGeometry);
        }

        let mut node_map: BTreeMap<NodeId, NodeId> = BTreeMap::new();
        let mut port_map: BTreeMap<PortId, PortId> = BTreeMap::new();
        let mut new_nodes = Vec::with_capacity(clipboard.nodes.len());
        let mut new_ports = Vec::with_capacity(clipboard.ports.len());
        let mut new_edges = Vec::with_capacity(clipboard.edges.len());

        let mut seen_port_keys: BTreeSet<(NodeId, String)> = BTreeSet::new();
        for src_node in &clipboard.nodes {
            if node_map.contains_key(&src_node.id)
                || !src_node.pos.is_finite()
                || !valid_origin(src_node.origin)
                || src_node.size.is_some_and(|s| !s.is_positive_finite())
            {
                return Err(StoreError::InvalidGeometry);
            }
            let mut cloned = src_node.clone();
            let next_pos = cloned.pos.offset(offset);
            if !next_pos.is_finite() {
                return Err(StoreError::InvalidGeometry);
            }
            let new_nid = NodeId::new();
            cloned.id = new_nid;
            cloned.pos = next_pos;
            node_map.insert(src_node.id, new_nid);
            new_nodes.push(cloned);
        }
        for src_port in &clipboard.ports {
            let Some(&new_owner) = node_map.get(&src_port.node) else {
                continue;
            };
            if port_map.contains_key(&src_port.id)
                || src_port.key.trim().is_empty()
                || !seen_port_keys.insert((new_owner, src_port.key.clone()))
            {
                return Err(StoreError::InvalidGeometry);
            }
            let mut cloned = src_port.clone();
            let new_pid = PortId::new();
            cloned.id = new_pid;
            cloned.node = new_owner;
            port_map.insert(src_port.id, new_pid);
            new_ports.push(cloned);
        }
        for src_edge in &clipboard.edges {
            if let (Some(&new_from), Some(&new_to)) =
                (port_map.get(&src_edge.from), port_map.get(&src_edge.to))
            {
                if !src_edge.route.is_valid()
                    || src_edge
                        .interaction_width
                        .is_some_and(|w| !w.is_finite() || w <= 0.0)
                {
                    return Err(StoreError::InvalidGeometry);
                }
                let mut cloned = src_edge.clone();
                if let Some(center) = cloned.route.center() {
                    let next_center = center.offset(offset);
                    if !next_center.is_finite() {
                        return Err(StoreError::InvalidGeometry);
                    }
                    cloned.route = cloned.route.with_center(Some(next_center));
                }
                cloned.id = EdgeId::new();
                cloned.from = new_from;
                cloned.to = new_to;
                new_edges.push(cloned);
            }
        }

        let new_node_ids: Vec<NodeId> = new_nodes.iter().map(|n| n.id).collect();
        let new_edge_ids: Vec<EdgeId> = new_edges.iter().map(|e| e.id).collect();
        let op = UndoOp::AddSubgraph {
            nodes: new_nodes,
            ports: new_ports,
            edges: new_edges,
        };
        self.apply_redo_op(&op);
        self.push_undo_op(op, None);
        self.bump_revision();
        clipboard.paste_count = clipboard.paste_count.saturating_add(1);
        Ok((new_node_ids, new_edge_ids))
    }

    /// Copies `nodes` (and their ports + internal edges) into this store's internal clipboard.
    pub fn copy_to_clipboard(&mut self, nodes: impl IntoIterator<Item = NodeId>) -> bool {
        let clip = self.copy_subgraph(nodes);
        if clip.is_empty() {
            return false;
        }
        self.clipboard = Some(clip);
        true
    }

    /// Pastes from this store's internal clipboard shifted by `step_offset * (paste_count + 1)`.
    pub fn paste_from_clipboard(
        &mut self,
        step_offset: CanvasPoint,
    ) -> Result<(Vec<NodeId>, Vec<EdgeId>), StoreError> {
        let Some(mut clip) = self.clipboard.take() else {
            return Ok((Vec::new(), Vec::new()));
        };
        let result = self.paste_subgraph(&mut clip, step_offset);
        self.clipboard = Some(clip);
        result
    }

    /// Duplicates `nodes` (along with their ports and internal edges between them) shifted by
    /// `offset` as a single atomic undo step. Returns `(new_node_ids, new_edge_ids)`.
    pub fn duplicate_nodes(
        &mut self,
        nodes: impl IntoIterator<Item = NodeId>,
        offset: CanvasPoint,
    ) -> Result<(Vec<NodeId>, Vec<EdgeId>), StoreError> {
        let mut clip = self.copy_subgraph(nodes);
        self.paste_subgraph(&mut clip, offset)
    }

    /// Reverts the most recent undoable step.
    pub fn undo(&mut self) -> bool {
        let Some(entry) = self.undo_stack.pop_back() else {
            return false;
        };
        self.apply_undo_op(&entry.op);
        self.redo_stack.push(UndoEntry {
            op: entry.op,
            coalesce_key: None,
        });
        self.bump_revision();
        true
    }

    /// Re-applies the most recently undone step.
    pub fn redo(&mut self) -> bool {
        let Some(entry) = self.redo_stack.pop() else {
            return false;
        };
        self.apply_redo_op(&entry.op);
        self.undo_stack.push_back(UndoEntry {
            op: entry.op,
            coalesce_key: None,
        });
        self.bump_revision();
        true
    }

    // -----------------------------------------------------------------------
    // Internal primitive executors (shared by direct methods & GraphTransaction)
    // -----------------------------------------------------------------------

    fn exec_add_node_with_ports(
        &mut self,
        node: Node<N>,
        ports: impl IntoIterator<Item = Port<P>>,
    ) -> Result<(NodeId, UndoOp<N, E, P>), StoreError> {
        if !node.pos.is_finite()
            || !valid_origin(node.origin)
            || node.size.is_some_and(|s| !s.is_positive_finite())
        {
            return Err(StoreError::InvalidGeometry);
        }
        let id = node.id;
        if self.graph.nodes.contains_key(&id) {
            return Err(StoreError::DuplicateNode(id));
        }
        let mut seen_keys = BTreeSet::new();
        let mut seen_port_ids = BTreeSet::new();
        let mut prepared_ports = Vec::new();
        for mut port in ports {
            port.node = id;
            if self.graph.ports.contains_key(&port.id) || !seen_port_ids.insert(port.id) {
                return Err(StoreError::DuplicatePort(port.id));
            }
            if port.key.trim().is_empty() {
                return Err(StoreError::Validation(
                    1,
                    vec![GraphValidationError::EmptyPortKey(port.id)],
                ));
            }
            if !seen_keys.insert(port.key.clone()) {
                return Err(StoreError::Validation(
                    1,
                    vec![GraphValidationError::DuplicatePortKey {
                        node: id,
                        key: port.key,
                    }],
                ));
            }
            prepared_ports.push(port);
        }

        let op = UndoOp::AddSubgraph {
            nodes: vec![node],
            ports: prepared_ports,
            edges: Vec::new(),
        };
        self.apply_redo_op(&op);
        Ok((id, op))
    }

    fn exec_add_port(&mut self, port: Port<P>) -> Result<(PortId, UndoOp<N, E, P>), StoreError> {
        if !self.graph.nodes.contains_key(&port.node) {
            return Err(StoreError::MissingNode(port.node));
        }
        if self.graph.ports.contains_key(&port.id) {
            return Err(StoreError::DuplicatePort(port.id));
        }
        if port.key.trim().is_empty() {
            return Err(StoreError::Validation(
                1,
                vec![GraphValidationError::EmptyPortKey(port.id)],
            ));
        }
        let duplicate_key = self.index.node_ports.get(&port.node).is_some_and(|pids| {
            pids.iter()
                .filter_map(|pid| self.graph.ports.get(pid))
                .any(|p| p.key == port.key)
        });
        if duplicate_key {
            return Err(StoreError::Validation(
                1,
                vec![GraphValidationError::DuplicatePortKey {
                    node: port.node,
                    key: port.key,
                }],
            ));
        }
        let id = port.id;
        let op = UndoOp::AddPort(port);
        self.apply_redo_op(&op);
        Ok((id, op))
    }

    fn exec_remove_port(&mut self, port_id: PortId) -> ExecResult<Port<P>, N, E, P> {
        let Some(port) = self.graph.ports.get(&port_id).cloned() else {
            return Err(StoreError::MissingPort(port_id));
        };
        let incident_ids: Vec<EdgeId> = self
            .index
            .port_edges
            .get(&port_id)
            .map(|s| s.iter().copied().collect())
            .unwrap_or_default();
        let edges: Vec<Edge<E>> = incident_ids
            .into_iter()
            .filter_map(|eid| self.graph.edges.get(&eid).cloned())
            .collect();
        let op = UndoOp::RemovePort {
            port: port.clone(),
            edges,
        };
        self.apply_redo_op(&op);
        Ok((port, op))
    }

    fn exec_update_node_data<R>(
        &mut self,
        node: NodeId,
        f: impl FnOnce(&mut N) -> R,
    ) -> Result<(R, UndoOp<N, E, P>), StoreError> {
        let entry = self
            .graph
            .nodes
            .get_mut(&node)
            .ok_or(StoreError::MissingNode(node))?;
        let before = entry.data.clone();
        let out = f(&mut entry.data);
        let after = entry.data.clone();
        Ok((
            out,
            UndoOp::UpdateNodeData {
                node,
                before,
                after,
            },
        ))
    }

    fn exec_move_nodes(
        &mut self,
        moves: impl IntoIterator<Item = (NodeId, CanvasPoint)>,
    ) -> Result<Option<UndoOp<N, E, P>>, StoreError> {
        let moves: Vec<_> = moves.into_iter().collect();
        if moves.is_empty() {
            return Ok(None);
        }
        let mut records = Vec::with_capacity(moves.len());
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
            records.push((id, node.pos, pos));
        }
        if !any_changed {
            return Ok(None);
        }
        for &(id, _, after) in &records {
            if let Some(node) = self.graph.nodes.get_mut(&id) {
                node.pos = after;
            }
        }
        Ok(Some(UndoOp::MoveNodes(records)))
    }

    fn exec_resize_node(
        &mut self,
        id: NodeId,
        size: Option<CanvasSize>,
    ) -> Result<Option<UndoOp<N, E, P>>, StoreError> {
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
            return Ok(None);
        }
        if let Some(node) = self.graph.nodes.get_mut(&id) {
            node.size = size;
        }
        Ok(Some(UndoOp::ResizeNode {
            node: id,
            before: current,
            after: size,
        }))
    }

    fn exec_connect_with_data(
        &mut self,
        a: PortId,
        b: PortId,
        data: E,
    ) -> ExecResult<(EdgeId, Vec<EdgeId>), N, E, P> {
        let (from, to, replaced_ids) = match self.evaluate_connection(a, b, None) {
            ConnectionDecision::Allowed {
                from,
                to,
                replaced_edges,
            } => (from, to, replaced_edges),
            ConnectionDecision::Rejected(reason) => {
                return Err(StoreError::ConnectionRejected(reason));
            }
        };
        let removed: Vec<Edge<E>> = replaced_ids
            .iter()
            .filter_map(|eid| self.graph.edges.get(eid).cloned())
            .collect();
        let added = Edge::with_data(from, to, data);
        let id = added.id;
        let op = UndoOp::Connect { added, removed };
        self.apply_redo_op(&op);
        Ok(((id, replaced_ids), op))
    }

    fn exec_reconnect(
        &mut self,
        edge_id: EdgeId,
        endpoint: EdgeEndpoint,
        to_port: PortId,
    ) -> OptExecResult<Vec<EdgeId>, N, E, P> {
        let edge_facts = self.edge(edge_id).ok_or(StoreError::MissingEdge(edge_id))?;
        if !self.policy.edge_reconnectable(&edge_facts, endpoint) {
            return Err(StoreError::ReconnectNotAllowed {
                edge: edge_id,
                endpoint,
            });
        }
        let old_from = edge_facts.from;
        let old_to = edge_facts.to;
        let (a, b) = match endpoint {
            EdgeEndpoint::Source => (to_port, old_to),
            EdgeEndpoint::Target => (old_from, to_port),
        };
        let (from, to, replaced_ids) = match self.evaluate_connection(a, b, Some(edge_id)) {
            ConnectionDecision::Allowed {
                from,
                to,
                replaced_edges,
            } => (from, to, replaced_edges),
            ConnectionDecision::Rejected(reason) => {
                return Err(StoreError::ConnectionRejected(reason));
            }
        };
        if from == old_from && to == old_to && replaced_ids.is_empty() {
            return Ok((Vec::new(), None));
        }
        let removed: Vec<Edge<E>> = replaced_ids
            .iter()
            .filter_map(|eid| self.graph.edges.get(eid).cloned())
            .collect();
        let op = UndoOp::Reconnect {
            edge: edge_id,
            old_from,
            old_to,
            new_from: from,
            new_to: to,
            removed,
        };
        self.apply_redo_op(&op);
        Ok((replaced_ids, Some(op)))
    }

    fn exec_disconnect(&mut self, edge_id: EdgeId) -> ExecResult<Edge<E>, N, E, P> {
        let Some(edge) = self.graph.edges.get(&edge_id).cloned() else {
            return Err(StoreError::MissingEdge(edge_id));
        };
        let op = UndoOp::RemoveEdge(edge.clone());
        self.apply_redo_op(&op);
        Ok((edge, op))
    }

    fn exec_set_edge_route(
        &mut self,
        edge_id: EdgeId,
        route: EdgeRoute,
    ) -> Result<Option<UndoOp<N, E, P>>, StoreError> {
        if !route.is_valid() {
            return Err(StoreError::InvalidGeometry);
        }
        let current = self
            .graph
            .edges
            .get(&edge_id)
            .ok_or(StoreError::MissingEdge(edge_id))?
            .route;
        if current == route {
            return Ok(None);
        }
        if let Some(edge) = self.graph.edges.get_mut(&edge_id) {
            edge.route = route;
        }
        Ok(Some(UndoOp::SetEdgeRoute {
            edge: edge_id,
            before: current,
            after: route,
        }))
    }

    fn exec_delete(
        &mut self,
        nodes: impl IntoIterator<Item = NodeId>,
        edges: impl IntoIterator<Item = EdgeId>,
    ) -> (ChangeSummary, Option<UndoOp<N, E, P>>) {
        let removable_nodes: BTreeSet<NodeId> = nodes
            .into_iter()
            .filter(|&id| {
                self.node(id)
                    .is_some_and(|n| self.policy.node_deletable(&n))
            })
            .collect();
        let mut removable_edges: BTreeSet<EdgeId> = edges
            .into_iter()
            .filter(|&id| {
                self.edge(id)
                    .is_some_and(|e| self.policy.edge_deletable(&e))
            })
            .collect();
        for &nid in &removable_nodes {
            if let Some(incident) = self.index.node_edges.get(&nid) {
                removable_edges.extend(incident.iter().copied());
            }
        }
        if removable_nodes.is_empty() && removable_edges.is_empty() {
            return (ChangeSummary::default(), None);
        }

        let mut deleted_nodes = Vec::with_capacity(removable_nodes.len());
        let mut deleted_ports = Vec::new();
        for &nid in &removable_nodes {
            if let Some(node) = self.graph.nodes.get(&nid) {
                deleted_nodes.push(node.clone());
            }
            if let Some(pids) = self.index.node_ports.get(&nid) {
                for &pid in pids {
                    if let Some(port) = self.graph.ports.get(&pid) {
                        deleted_ports.push(port.clone());
                    }
                }
            }
        }
        let deleted_edges: Vec<Edge<E>> = removable_edges
            .iter()
            .filter_map(|eid| self.graph.edges.get(eid).cloned())
            .collect();

        let summary = ChangeSummary {
            changed: true,
            added_edges: Vec::new(),
            removed_edges: deleted_edges.iter().map(|e| e.id).collect(),
            removed_nodes: deleted_nodes.iter().map(|n| n.id).collect(),
        };
        let op = UndoOp::Delete {
            nodes: deleted_nodes,
            ports: deleted_ports,
            edges: deleted_edges,
        };
        self.apply_redo_op(&op);
        (summary, Some(op))
    }

    // -----------------------------------------------------------------------
    // Incremental UndoOp replay (forward & reverse)
    // -----------------------------------------------------------------------

    fn insert_edge_raw(&mut self, edge: Edge<E>) {
        let from_node = self.graph.ports.get(&edge.from).map(|p| p.node);
        let to_node = self.graph.ports.get(&edge.to).map(|p| p.node);
        self.index
            .insert_edge(edge.id, edge.from, edge.to, from_node, to_node);
        self.graph.edges.insert(edge.id, edge);
    }

    fn remove_edge_raw(&mut self, edge_id: EdgeId) {
        if let Some(edge) = self.graph.edges.remove(&edge_id) {
            let from_node = self.graph.ports.get(&edge.from).map(|p| p.node);
            let to_node = self.graph.ports.get(&edge.to).map(|p| p.node);
            self.index
                .remove_edge(edge_id, edge.from, edge.to, from_node, to_node);
        }
    }

    fn insert_port_raw(&mut self, port: Port<P>) {
        self.index.insert_port(port.node, port.id);
        self.graph.ports.insert(port.id, port);
    }

    fn remove_port_raw(&mut self, port_id: PortId) {
        if let Some(port) = self.graph.ports.remove(&port_id) {
            self.index.remove_port(port.node, port_id);
        }
    }

    fn apply_redo_op(&mut self, op: &UndoOp<N, E, P>) {
        match op {
            UndoOp::MoveNodes(records) => {
                for &(id, _, after) in records {
                    if let Some(node) = self.graph.nodes.get_mut(&id) {
                        node.pos = after;
                    }
                }
            }
            UndoOp::ResizeNode { node, after, .. } => {
                if let Some(n) = self.graph.nodes.get_mut(node) {
                    n.size = *after;
                }
            }
            UndoOp::UpdateNodeData { node, after, .. } => {
                if let Some(n) = self.graph.nodes.get_mut(node) {
                    n.data = after.clone();
                }
            }
            UndoOp::AddSubgraph {
                nodes,
                ports,
                edges,
            } => {
                for n in nodes {
                    self.graph.nodes.insert(n.id, n.clone());
                }
                for p in ports {
                    self.insert_port_raw(p.clone());
                }
                for e in edges {
                    self.insert_edge_raw(e.clone());
                }
            }
            UndoOp::AddPort(port) => {
                self.insert_port_raw(port.clone());
            }
            UndoOp::RemovePort { port, edges } => {
                for e in edges {
                    self.remove_edge_raw(e.id);
                }
                self.remove_port_raw(port.id);
            }
            UndoOp::Connect { added, removed } => {
                for e in removed {
                    self.remove_edge_raw(e.id);
                }
                self.insert_edge_raw(added.clone());
            }
            UndoOp::Reconnect {
                edge,
                old_from,
                old_to,
                new_from,
                new_to,
                removed,
            } => {
                for e in removed {
                    self.remove_edge_raw(e.id);
                }
                let old_fn = self.graph.ports.get(old_from).map(|p| p.node);
                let old_tn = self.graph.ports.get(old_to).map(|p| p.node);
                self.index
                    .remove_edge(*edge, *old_from, *old_to, old_fn, old_tn);
                if let Some(e) = self.graph.edges.get_mut(edge) {
                    e.from = *new_from;
                    e.to = *new_to;
                }
                let new_fn = self.graph.ports.get(new_from).map(|p| p.node);
                let new_tn = self.graph.ports.get(new_to).map(|p| p.node);
                self.index
                    .insert_edge(*edge, *new_from, *new_to, new_fn, new_tn);
            }
            UndoOp::RemoveEdge(edge) => {
                self.remove_edge_raw(edge.id);
            }
            UndoOp::SetEdgeRoute { edge, after, .. } => {
                if let Some(e) = self.graph.edges.get_mut(edge) {
                    e.route = *after;
                }
            }
            UndoOp::Delete {
                nodes,
                ports,
                edges,
            } => {
                for e in edges {
                    self.remove_edge_raw(e.id);
                }
                for p in ports {
                    self.remove_port_raw(p.id);
                }
                for n in nodes {
                    self.graph.nodes.remove(&n.id);
                    self.index.node_ports.remove(&n.id);
                    self.index.node_edges.remove(&n.id);
                }
            }
            UndoOp::Batch(ops) => {
                for sub in ops {
                    self.apply_redo_op(sub);
                }
            }
            UndoOp::Snapshot { after, .. } => {
                self.graph = (**after).clone();
                self.index = GraphIndex::rebuild(&self.graph);
            }
        }
    }

    fn apply_undo_op(&mut self, op: &UndoOp<N, E, P>) {
        match op {
            UndoOp::MoveNodes(records) => {
                for &(id, before, _) in records {
                    if let Some(node) = self.graph.nodes.get_mut(&id) {
                        node.pos = before;
                    }
                }
            }
            UndoOp::ResizeNode { node, before, .. } => {
                if let Some(n) = self.graph.nodes.get_mut(node) {
                    n.size = *before;
                }
            }
            UndoOp::UpdateNodeData { node, before, .. } => {
                if let Some(n) = self.graph.nodes.get_mut(node) {
                    n.data = before.clone();
                }
            }
            UndoOp::AddSubgraph {
                nodes,
                ports,
                edges,
            } => {
                for e in edges {
                    self.remove_edge_raw(e.id);
                }
                for p in ports {
                    self.remove_port_raw(p.id);
                }
                for n in nodes {
                    self.graph.nodes.remove(&n.id);
                    self.index.node_ports.remove(&n.id);
                    self.index.node_edges.remove(&n.id);
                }
            }
            UndoOp::AddPort(port) => {
                self.remove_port_raw(port.id);
            }
            UndoOp::RemovePort { port, edges } => {
                self.insert_port_raw(port.clone());
                for e in edges {
                    self.insert_edge_raw(e.clone());
                }
            }
            UndoOp::Connect { added, removed } => {
                self.remove_edge_raw(added.id);
                for e in removed {
                    self.insert_edge_raw(e.clone());
                }
            }
            UndoOp::Reconnect {
                edge,
                old_from,
                old_to,
                new_from,
                new_to,
                removed,
            } => {
                let new_fn = self.graph.ports.get(new_from).map(|p| p.node);
                let new_tn = self.graph.ports.get(new_to).map(|p| p.node);
                self.index
                    .remove_edge(*edge, *new_from, *new_to, new_fn, new_tn);
                if let Some(e) = self.graph.edges.get_mut(edge) {
                    e.from = *old_from;
                    e.to = *old_to;
                }
                let old_fn = self.graph.ports.get(old_from).map(|p| p.node);
                let old_tn = self.graph.ports.get(old_to).map(|p| p.node);
                self.index
                    .insert_edge(*edge, *old_from, *old_to, old_fn, old_tn);
                for e in removed {
                    self.insert_edge_raw(e.clone());
                }
            }
            UndoOp::RemoveEdge(edge) => {
                self.insert_edge_raw(edge.clone());
            }
            UndoOp::SetEdgeRoute { edge, before, .. } => {
                if let Some(e) = self.graph.edges.get_mut(edge) {
                    e.route = *before;
                }
            }
            UndoOp::Delete {
                nodes,
                ports,
                edges,
            } => {
                for n in nodes {
                    self.graph.nodes.insert(n.id, n.clone());
                }
                for p in ports {
                    self.insert_port_raw(p.clone());
                }
                for e in edges {
                    self.insert_edge_raw(e.clone());
                }
            }
            UndoOp::Batch(ops) => {
                for sub in ops.iter().rev() {
                    self.apply_undo_op(sub);
                }
            }
            UndoOp::Snapshot { before, .. } => {
                self.graph = (**before).clone();
                self.index = GraphIndex::rebuild(&self.graph);
            }
        }
    }

    fn push_undo_op(&mut self, op: UndoOp<N, E, P>, coalesce_key: Option<String>) {
        if self.max_history == 0 {
            return;
        }
        self.redo_stack.clear();

        if let Some(key) = &coalesce_key
            && let Some(last) = self.undo_stack.back_mut()
            && last.coalesce_key.as_deref() == Some(key.as_str())
            && let (
                UndoOp::UpdateNodeData {
                    node: prev_node,
                    after: prev_after,
                    ..
                },
                UndoOp::UpdateNodeData {
                    node: next_node,
                    after: next_after,
                    ..
                },
            ) = (&mut last.op, &op)
            && *prev_node == *next_node
        {
            *prev_after = next_after.clone();
            return;
        }

        while self.undo_stack.len() >= self.max_history {
            self.undo_stack.pop_front();
        }
        self.undo_stack.push_back(UndoEntry { op, coalesce_key });
    }
}

/// Scoped atomic transaction handle created by [`GraphStore::transaction`].
///
/// All operations executed on this handle commit together as one single undo entry, or roll back
/// completely if the closure returns `Err`.
pub struct GraphTransaction<'a, N, E, P> {
    store: &'a mut GraphStore<N, E, P>,
    ops: Vec<UndoOp<N, E, P>>,
}

impl<N: Clone, E: Clone, P: Clone> GraphTransaction<'_, N, E, P> {
    #[must_use]
    pub fn graph(&self) -> &Graph<N, E, P> {
        &self.store.graph
    }

    pub fn add_node_with_ports(
        &mut self,
        node: Node<N>,
        ports: impl IntoIterator<Item = Port<P>>,
    ) -> Result<NodeId, StoreError> {
        let (id, op) = self.store.exec_add_node_with_ports(node, ports)?;
        self.ops.push(op);
        Ok(id)
    }

    pub fn add_port(&mut self, port: Port<P>) -> Result<PortId, StoreError> {
        let (id, op) = self.store.exec_add_port(port)?;
        self.ops.push(op);
        Ok(id)
    }

    pub fn remove_port(&mut self, port: PortId) -> Result<Port<P>, StoreError> {
        let (removed, op) = self.store.exec_remove_port(port)?;
        self.ops.push(op);
        Ok(removed)
    }

    pub fn update_node_data<R>(
        &mut self,
        node: NodeId,
        f: impl FnOnce(&mut N) -> R,
    ) -> Result<R, StoreError> {
        let (out, op) = self.store.exec_update_node_data(node, f)?;
        self.ops.push(op);
        Ok(out)
    }

    pub fn move_nodes(
        &mut self,
        moves: impl IntoIterator<Item = (NodeId, CanvasPoint)>,
    ) -> Result<bool, StoreError> {
        if let Some(op) = self.store.exec_move_nodes(moves)? {
            self.ops.push(op);
            return Ok(true);
        }
        Ok(false)
    }

    pub fn resize_node(
        &mut self,
        id: NodeId,
        size: Option<CanvasSize>,
    ) -> Result<bool, StoreError> {
        if let Some(op) = self.store.exec_resize_node(id, size)? {
            self.ops.push(op);
            return Ok(true);
        }
        Ok(false)
    }

    pub fn connect_with_data(
        &mut self,
        a: PortId,
        b: PortId,
        data: E,
    ) -> Result<(EdgeId, Vec<EdgeId>), StoreError> {
        let ((id, replaced), op) = self.store.exec_connect_with_data(a, b, data)?;
        self.ops.push(op);
        Ok((id, replaced))
    }

    pub fn reconnect(
        &mut self,
        edge_id: EdgeId,
        endpoint: EdgeEndpoint,
        to_port: PortId,
    ) -> Result<Vec<EdgeId>, StoreError> {
        let (replaced, op) = self.store.exec_reconnect(edge_id, endpoint, to_port)?;
        if let Some(op) = op {
            self.ops.push(op);
        }
        Ok(replaced)
    }

    pub fn disconnect(&mut self, edge_id: EdgeId) -> Result<Edge<E>, StoreError> {
        let (removed, op) = self.store.exec_disconnect(edge_id)?;
        self.ops.push(op);
        Ok(removed)
    }

    pub fn set_edge_route(
        &mut self,
        edge_id: EdgeId,
        route: EdgeRoute,
    ) -> Result<bool, StoreError> {
        if let Some(op) = self.store.exec_set_edge_route(edge_id, route)? {
            self.ops.push(op);
            return Ok(true);
        }
        Ok(false)
    }

    pub fn delete(
        &mut self,
        nodes: impl IntoIterator<Item = NodeId>,
        edges: impl IntoIterator<Item = EdgeId>,
    ) -> ChangeSummary {
        let (summary, op) = self.store.exec_delete(nodes, edges);
        if let Some(op) = op {
            self.ops.push(op);
        }
        summary
    }
}

impl<N: Clone, E: Clone + Default, P: Clone> GraphTransaction<'_, N, E, P> {
    pub fn connect(&mut self, a: PortId, b: PortId) -> Result<(EdgeId, Vec<EdgeId>), StoreError> {
        self.connect_with_data(a, b, E::default())
    }
}

impl<N: Clone, E: Clone + Default, P: Clone> GraphStore<N, E, P> {
    /// Connects two ports using `E::default()` for the new edge payload.
    pub fn connect(&mut self, a: PortId, b: PortId) -> Result<(EdgeId, Vec<EdgeId>), StoreError> {
        self.connect_with_data(a, b, E::default())
    }

    /// Atomically applies a batch of [`GraphChange`] items emitted by [`crate::CanvasController`]
    /// as a single undo entry. Rolls back completely on error.
    pub fn apply_changes(&mut self, changes: &[GraphChange]) -> Result<ChangeSummary, StoreError> {
        self.transaction(|tx| {
            let mut total = ChangeSummary::default();
            for change in changes {
                match change {
                    GraphChange::MoveNodes(moves) => {
                        if tx.move_nodes(moves.iter().copied())? {
                            total.changed = true;
                        }
                    }
                    GraphChange::ResizeNode { node, size } => {
                        if tx.resize_node(*node, *size)? {
                            total.changed = true;
                        }
                    }
                    GraphChange::Connect { from, to } => {
                        let (added, replaced) = tx.connect(*from, *to)?;
                        total.changed = true;
                        total.added_edges.push(added);
                        total.removed_edges.extend(replaced);
                    }
                    GraphChange::Reconnect { edge, endpoint, to } => {
                        let before_len = tx.ops.len();
                        let replaced = tx.reconnect(*edge, *endpoint, *to)?;
                        if tx.ops.len() > before_len {
                            total.changed = true;
                        }
                        total.removed_edges.extend(replaced);
                    }
                    GraphChange::Disconnect(edge) => {
                        tx.disconnect(*edge)?;
                        total.changed = true;
                        total.removed_edges.push(*edge);
                    }
                    GraphChange::SetEdgeRoute { edge, route } => {
                        if tx.set_edge_route(*edge, *route)? {
                            total.changed = true;
                        }
                    }
                    GraphChange::Delete { nodes, edges } => {
                        let sub = tx.delete(nodes.iter().copied(), edges.iter().copied());
                        if sub.changed {
                            total.changed = true;
                            total.removed_nodes.extend(sub.removed_nodes);
                            total.removed_edges.extend(sub.removed_edges);
                        }
                    }
                }
            }
            Ok(total)
        })
    }
}

#[cfg(feature = "json")]
impl<
    N: Clone + Serialize + serde::de::DeserializeOwned,
    E: Clone + Serialize + serde::de::DeserializeOwned,
    P: Clone + Serialize + serde::de::DeserializeOwned,
> GraphStore<N, E, P>
{
    /// Serializes the graph document to pretty JSON.
    pub fn to_json_pretty(&self) -> Result<String, StoreError> {
        serde_json::to_string_pretty(&self.graph).map_err(|e| StoreError::Json(e.to_string()))
    }

    /// Deserializes and validates a graph document from JSON.
    pub fn from_json(json: &str) -> Result<Self, StoreError> {
        let graph: Graph<N, E, P> =
            serde_json::from_str(json).map_err(|e| StoreError::Json(e.to_string()))?;
        if let Err(errors) = graph.validate() {
            return Err(StoreError::Validation(errors.len(), errors));
        }
        Ok(Self::new(graph))
    }
}

impl<N, E, P> GraphSource for GraphStore<N, E, P> {
    fn revision(&self) -> Option<u64> {
        Some(self.revision)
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
