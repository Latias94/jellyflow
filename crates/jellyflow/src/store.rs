use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};

use crate::geometry::CanvasPoint;
use crate::ids::{EdgeId, GraphId, NodeId, PortId};
use crate::model::{
    BranchSide, Edge, EdgeAnchor, EdgeEndpoint, EdgeKind, EdgeMarkerKind, EdgeReconnectable,
    EdgeRoute, Graph, GraphValidationError, HandlePosition, Node, NodeExtent, NodeSizing, Port,
    PortCapacity, PortDirection, valid_origin,
};
use crate::policy::{
    ConnectionDecision, ConnectionEndpoint, ConnectionRejection, ConnectionValidator, GraphPolicy,
    evaluate_connection,
};

/// Split monotonic revision counters separating structural topology, spatial geometry, and payload
/// content edits.
///
/// Content-only edits (such as typing text inside a note card) increment only `content`, allowing
/// [`crate::CanvasView::sync_graph`] to skip spatial/routing resyncs in `O(1)`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct GraphRevisions {
    pub topology: u64,
    pub geometry: u64,
    pub content: u64,
}

impl GraphRevisions {
    #[must_use]
    pub const fn spatial_key(self) -> (u64, u64) {
        (self.topology, self.geometry)
    }
}

/// Optional fine-grained mutation hint for `O(dirty)` view synchronization via
/// [`crate::CanvasView::sync_delta`].
#[derive(Debug, Default, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct GraphDelta {
    pub dirty_nodes: Vec<NodeId>,
    pub removed_nodes: Vec<NodeId>,
    pub dirty_edges: Vec<EdgeId>,
    pub removed_edges: Vec<EdgeId>,
    pub hierarchy_changed: bool,
}

impl GraphDelta {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.dirty_nodes.is_empty()
            && self.removed_nodes.is_empty()
            && self.dirty_edges.is_empty()
            && self.removed_edges.is_empty()
            && !self.hierarchy_changed
    }
}

/// Read-only projection of one node for renderer-neutral view, layout, and interaction queries.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct NodeFacts<'a> {
    pub id: NodeId,
    pub kind: Cow<'a, str>,
    pub pos: CanvasPoint,
    pub sizing: NodeSizing,
    pub origin: (f32, f32),
    pub branch_parent: Option<NodeId>,
    pub sibling_order: i64,
    pub branch_side: BranchSide,
    pub collapsed: bool,
    pub container: Option<NodeId>,
    pub extent: NodeExtent,
    pub expand_container: bool,
    pub is_container: bool,
    pub hidden: bool,
    pub muted: bool,
    pub draggable: Option<bool>,
    pub selectable: Option<bool>,
    pub deletable: Option<bool>,
    pub resizable: Option<bool>,
    pub z_index: i32,
}

impl<'a> NodeFacts<'a> {
    #[must_use]
    pub fn new(id: NodeId, kind: impl Into<Cow<'a, str>>, pos: CanvasPoint) -> Self {
        Self {
            id,
            kind: kind.into(),
            pos,
            sizing: NodeSizing::auto(),
            origin: (0.0, 0.0),
            branch_parent: None,
            sibling_order: 0,
            branch_side: BranchSide::Auto,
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

/// Read-only projection of one optional port.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct PortFacts<'a> {
    pub id: PortId,
    pub node: NodeId,
    pub key: Cow<'a, str>,
    pub direction: PortDirection,
    pub capacity: PortCapacity,
    pub side: Option<HandlePosition>,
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

/// Read-only projection of one edge.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct EdgeFacts<'a> {
    pub id: EdgeId,
    pub source: NodeId,
    pub target: NodeId,
    pub source_anchor: EdgeAnchor,
    pub target_anchor: EdgeAnchor,
    pub kind: EdgeKind,
    pub route: EdgeRoute,
    pub waypoints: Cow<'a, [CanvasPoint]>,
    pub source_marker: EdgeMarkerKind,
    pub target_marker: EdgeMarkerKind,
    pub label: Option<Cow<'a, str>>,
    pub hidden: bool,
    pub selectable: Option<bool>,
    pub deletable: Option<bool>,
    pub reconnectable: Option<EdgeReconnectable>,
    pub interaction_width: Option<f32>,
    pub z_index: Option<i32>,
}

impl<'a> EdgeFacts<'a> {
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

/// Dyn-compatible read-only graph source implemented by [`GraphStore`], [`Graph`], or any external
/// controlled application domain (SQLite, CRDT, application entity).
///
/// Port methods default to empty so mindmap/whiteboard hosts without ports need zero boilerplate.
pub trait GraphSource {
    /// Stable document identifier preventing stale view caches when swapping documents with
    /// matching revision counters.
    fn source_id(&self) -> GraphId;

    /// Optional split revision counters enabling `O(1)` no-op syncs and content-only fast paths.
    fn revisions(&self) -> Option<GraphRevisions>;

    fn node(&self, id: NodeId) -> Option<NodeFacts<'_>>;
    fn for_each_node(&self, f: &mut dyn FnMut(NodeFacts<'_>));
    fn edge(&self, id: EdgeId) -> Option<EdgeFacts<'_>>;
    fn for_each_edge(&self, f: &mut dyn FnMut(EdgeFacts<'_>));

    /// Optional port lookup (default: no ports).
    fn port(&self, _id: PortId) -> Option<PortFacts<'_>> {
        None
    }

    /// Visits all ports owned by `node` (default: none).
    fn for_each_node_port(&self, _node: NodeId, _f: &mut dyn FnMut(PortFacts<'_>)) {}

    /// Visits all edge IDs anchored to `port`. Indexed stores override this in `O(degree)`.
    fn for_each_port_edge(&self, port: PortId, f: &mut dyn FnMut(EdgeId)) {
        let target = EdgeAnchor::Port(port);
        self.for_each_edge(&mut |edge| {
            if edge.source_anchor == target || edge.target_anchor == target {
                f(edge.id);
            }
        });
    }

    /// Visits all edge IDs incident to `node`. Indexed stores override this in `O(degree)`.
    fn for_each_node_edge(&self, node: NodeId, f: &mut dyn FnMut(EdgeId)) {
        self.for_each_edge(&mut |edge| {
            if edge.source == node || edge.target == node {
                f(edge.id);
            }
        });
    }

    /// Visits ordered branch children of `parent` (`None` visits top-level branch roots), sorted by
    /// `(sibling_order, node_id)`. Indexed stores override this in `O(children)`.
    fn for_each_branch_child(&self, parent: Option<NodeId>, f: &mut dyn FnMut(NodeId)) {
        let mut children = Vec::new();
        self.for_each_node(&mut |node| {
            if node.branch_parent == parent {
                children.push((node.sibling_order, node.id));
            }
        });
        children.sort();
        for (_, id) in children {
            f(id);
        }
    }

    /// Visits direct container children owned by `container`. Indexed stores override in `O(children)`.
    fn for_each_container_child(&self, container: NodeId, f: &mut dyn FnMut(NodeId)) {
        self.for_each_node(&mut |node| {
            if node.container == Some(container) {
                f(node.id);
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
        sizing: node.sizing,
        origin: node.origin,
        branch_parent: node.branch_parent,
        sibling_order: node.sibling_order,
        branch_side: node.branch_side,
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
        source: edge.source,
        target: edge.target,
        source_anchor: edge.source_anchor,
        target_anchor: edge.target_anchor,
        kind: edge.kind,
        route: edge.route,
        waypoints: Cow::Borrowed(&edge.waypoints),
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

/// Plain serializable graph mutation emitted by canvas interactions or layout passes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum GraphChange {
    MoveNodes(Vec<(NodeId, CanvasPoint)>),
    ResizeNode {
        node: NodeId,
        sizing: NodeSizing,
    },
    ReparentBranch {
        node: NodeId,
        parent: Option<NodeId>,
        sibling_order: i64,
        side: Option<BranchSide>,
    },
    ReorderSiblings {
        parent: Option<NodeId>,
        ordered_nodes: Vec<NodeId>,
    },
    SetContainer {
        node: NodeId,
        container: Option<NodeId>,
    },
    SetCollapsed {
        node: NodeId,
        collapsed: bool,
    },
    SetNodesMuted {
        nodes: Vec<NodeId>,
        muted: bool,
    },
    SetNodesLocked {
        nodes: Vec<NodeId>,
        locked: bool,
    },
    Connect {
        source: NodeId,
        source_anchor: EdgeAnchor,
        target: NodeId,
        target_anchor: EdgeAnchor,
        kind: EdgeKind,
    },
    Reconnect {
        edge: EdgeId,
        endpoint: EdgeEndpoint,
        node: NodeId,
        anchor: EdgeAnchor,
    },
    Disconnect(EdgeId),
    /// Atomically splices an existing `node` onto `edge` (`A -> B` becomes `A -> node -> B`).
    SpliceNodeOntoEdge {
        edge: EdgeId,
        node: NodeId,
        in_anchor: EdgeAnchor,
        out_anchor: EdgeAnchor,
    },
    /// Atomically dissolves `node` (`A -> node -> B` becomes `A -> B`, promoting branch children
    /// and container members to the dissolved node's parent/container).
    DissolveNode {
        node: NodeId,
    },
    SetEdgeRoute {
        edge: EdgeId,
        route: EdgeRoute,
        waypoints: Option<Vec<CanvasPoint>>,
    },
    Delete {
        nodes: Vec<NodeId>,
        edges: Vec<EdgeId>,
    },
}

/// Version-stamped batch of [`GraphChange`] items emitted by an interactive gesture.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChangeBatch {
    /// Topology revision observed when the gesture started (allows controlled stores to detect
    /// concurrent edits cleanly).
    pub base_topology_rev: Option<u64>,
    pub changes: Vec<GraphChange>,
}

impl ChangeBatch {
    #[must_use]
    pub fn new(changes: Vec<GraphChange>, base_topology_rev: Option<u64>) -> Self {
        Self {
            base_topology_rev,
            changes,
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }
}

/// Summary of mutations committed by a [`GraphStore`] or [`GraphCommandTarget`] operation.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ChangeSummary {
    pub changed: bool,
    pub added_edges: Vec<EdgeId>,
    pub removed_edges: Vec<EdgeId>,
    pub removed_nodes: Vec<NodeId>,
}

/// Structured receipt returned after applying a [`ChangeBatch`] so UI adapters and external
/// observers (such as a PDF reader) know whether edits succeeded or were rejected.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ChangeApplyReport {
    pub applied: bool,
    pub summary: ChangeSummary,
    pub error: Option<String>,
}

impl ChangeApplyReport {
    #[must_use]
    pub fn ok(summary: ChangeSummary) -> Self {
        Self {
            applied: summary.changed,
            summary,
            error: None,
        }
    }

    #[must_use]
    pub fn rejected(reason: impl Into<String>) -> Self {
        Self {
            applied: false,
            summary: ChangeSummary::default(),
            error: Some(reason.into()),
        }
    }
}

/// Renderer-neutral write/command contract shared by all UI adapters (`gpui-kit`, `egui`, `iced`,
/// web). Implemented directly for [`GraphStore`] (uncontrolled mode) or any controlled host domain.
pub trait GraphCommandTarget: GraphSource {
    fn policy(&self) -> GraphPolicy;

    /// Optional custom domain connection validator evaluated after structural policy checks.
    fn validate_custom_connection(
        &self,
        _source: ConnectionEndpoint,
        _target: ConnectionEndpoint,
        _kind: EdgeKind,
    ) -> Result<(), String> {
        Ok(())
    }

    fn apply_change_batch(&mut self, batch: &ChangeBatch) -> ChangeApplyReport;

    fn undo(&mut self) -> bool {
        false
    }

    fn redo(&mut self) -> bool {
        false
    }

    fn copy_selection(&mut self, _nodes: &[NodeId]) -> bool {
        false
    }

    fn paste_clipboard(&mut self, _offset: CanvasPoint) -> Option<(Vec<NodeId>, Vec<EdgeId>)> {
        None
    }

    fn duplicate_selection(
        &mut self,
        _nodes: &[NodeId],
        _offset: CanvasPoint,
    ) -> Option<(Vec<NodeId>, Vec<EdgeId>)> {
        None
    }
}

/// Errors returned by [`GraphStore`] operations.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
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
    #[error("branch reparenting node {node} under {parent} would create a cycle")]
    BranchCycle { node: NodeId, parent: NodeId },
    #[error("assigning node {node} to container {container} would create a cycle")]
    ContainerCycle { node: NodeId, container: NodeId },
    #[error("edge {edge} cannot be reconnected at {endpoint:?} under current policy")]
    ReconnectNotAllowed {
        edge: EdgeId,
        endpoint: EdgeEndpoint,
    },
    #[error("stale topology revision: expected {expected}, actual {actual}")]
    StaleRevision { expected: u64, actual: u64 },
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
    node_ports: FxHashMap<NodeId, BTreeSet<PortId>>,
    port_edges: FxHashMap<PortId, BTreeSet<EdgeId>>,
    node_edges: FxHashMap<NodeId, BTreeSet<EdgeId>>,
    branch_children: FxHashMap<Option<NodeId>, BTreeSet<(i64, NodeId)>>,
    container_children: FxHashMap<NodeId, BTreeSet<NodeId>>,
}

impl GraphIndex {
    fn rebuild<N, E, P>(graph: &Graph<N, E, P>) -> Self {
        let mut index = Self::default();
        for node in graph.nodes.values() {
            index.insert_node_hierarchy(
                node.id,
                node.branch_parent,
                node.sibling_order,
                node.container,
            );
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

    fn insert_node_hierarchy(
        &mut self,
        node: NodeId,
        branch_parent: Option<NodeId>,
        sibling_order: i64,
        container: Option<NodeId>,
    ) {
        self.branch_children
            .entry(branch_parent)
            .or_default()
            .insert((sibling_order, node));
        if let Some(cid) = container {
            self.container_children.entry(cid).or_default().insert(node);
        }
    }

    fn remove_node_hierarchy(
        &mut self,
        node: NodeId,
        branch_parent: Option<NodeId>,
        sibling_order: i64,
        container: Option<NodeId>,
    ) {
        if let Some(set) = self.branch_children.get_mut(&branch_parent) {
            set.remove(&(sibling_order, node));
            if set.is_empty() {
                self.branch_children.remove(&branch_parent);
            }
        }
        if let Some(cid) = container
            && let Some(set) = self.container_children.get_mut(&cid)
        {
            set.remove(&node);
            if set.is_empty() {
                self.container_children.remove(&cid);
            }
        }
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

    fn remove_edge(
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum RevisionBump {
    Topology,
    Geometry,
    Content,
}

#[derive(Clone)]
struct NodeLockState {
    node: NodeId,
    draggable: Option<bool>,
    resizable: Option<bool>,
}

#[derive(Clone)]
enum UndoOp<N, E, P> {
    MoveNodes(Vec<(NodeId, CanvasPoint, CanvasPoint)>),
    ResizeNode {
        node: NodeId,
        before: NodeSizing,
        after: NodeSizing,
    },
    UpdateNodeData {
        node: NodeId,
        before: N,
        after: N,
    },
    ReparentBranch {
        node: NodeId,
        old_parent: Option<NodeId>,
        old_order: i64,
        old_side: BranchSide,
        new_parent: Option<NodeId>,
        new_order: i64,
        new_side: BranchSide,
    },
    ReorderSiblings {
        parent: Option<NodeId>,
        records: Vec<(NodeId, i64, i64)>,
    },
    SetContainer {
        node: NodeId,
        before: Option<NodeId>,
        after: Option<NodeId>,
    },
    SetCollapsed {
        node: NodeId,
        before: bool,
        after: bool,
    },
    SetNodesMuted {
        nodes: Vec<NodeId>,
        muted: bool,
    },
    SetNodesLocked {
        before: Vec<NodeLockState>,
        locked: bool,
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
        old_source: NodeId,
        old_source_anchor: EdgeAnchor,
        old_target: NodeId,
        old_target_anchor: EdgeAnchor,
        new_source: NodeId,
        new_source_anchor: EdgeAnchor,
        new_target: NodeId,
        new_target_anchor: EdgeAnchor,
        removed: Vec<Edge<E>>,
    },
    RemoveEdge(Edge<E>),
    SetEdgeRoute {
        edge: EdgeId,
        before_route: EdgeRoute,
        before_waypoints: Vec<CanvasPoint>,
        after_route: EdgeRoute,
        after_waypoints: Vec<CanvasPoint>,
    },
    Delete {
        nodes: Vec<Node<N>>,
        ports: Vec<Port<P>>,
        edges: Vec<Edge<E>>,
        reparented_branches: Vec<(NodeId, Option<NodeId>, Option<NodeId>)>,
        reparented_containers: Vec<(NodeId, Option<NodeId>, Option<NodeId>)>,
    },
    Batch(Vec<UndoOp<N, E, P>>),
    Snapshot {
        before: Box<Graph<N, E, P>>,
        after: Box<Graph<N, E, P>>,
    },
}

impl<N, E, P> UndoOp<N, E, P> {
    fn revision_bump(&self) -> RevisionBump {
        match self {
            Self::UpdateNodeData { .. } => RevisionBump::Content,
            Self::MoveNodes(_) | Self::ResizeNode { .. } | Self::SetEdgeRoute { .. } => {
                RevisionBump::Geometry
            }
            Self::Batch(ops) => {
                let mut kind = RevisionBump::Content;
                for op in ops {
                    match op.revision_bump() {
                        RevisionBump::Topology => return RevisionBump::Topology,
                        RevisionBump::Geometry => kind = RevisionBump::Geometry,
                        RevisionBump::Content => {}
                    }
                }
                kind
            }
            _ => RevisionBump::Topology,
        }
    }
}

struct UndoEntry<N, E, P> {
    op: UndoOp<N, E, P>,
    coalesce_key: Option<String>,
}

/// Portable snapshot of a copied subgraph (nodes, their ports, internal hierarchy, and internal edges).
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

type StoreValidator<N, E, P> = Box<
    dyn Fn(&Graph<N, E, P>, ConnectionEndpoint, ConnectionEndpoint, EdgeKind) -> Result<(), String>,
>;

/// Owned, synchronous, undo-capable graph store (uncontrolled mode).
pub struct GraphStore<N = (), E = (), P = ()> {
    graph: Graph<N, E, P>,
    index: GraphIndex,
    policy: GraphPolicy,
    validator: Option<StoreValidator<N, E, P>>,
    default_edge_route: Option<EdgeRoute>,
    default_edge_source_marker: Option<EdgeMarkerKind>,
    default_edge_target_marker: Option<EdgeMarkerKind>,
    revisions: GraphRevisions,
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
            default_edge_route: None,
            default_edge_source_marker: None,
            default_edge_target_marker: None,
            revisions: GraphRevisions::default(),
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

    /// Configures default routing and target marker applied to every edge created via
    /// [`GraphChange::Connect`] or [`Self::connect`].
    #[must_use]
    pub fn with_edge_defaults(mut self, route: EdgeRoute, target_marker: EdgeMarkerKind) -> Self {
        self.default_edge_route = Some(route);
        self.default_edge_target_marker = Some(target_marker);
        self
    }

    /// Updates the default route used for newly connected edges.
    pub fn set_default_edge_route(&mut self, route: Option<EdgeRoute>) {
        self.default_edge_route = route;
    }

    /// Updates default source/target arrow markers used for newly connected edges.
    pub fn set_default_edge_markers(
        &mut self,
        source: Option<EdgeMarkerKind>,
        target: Option<EdgeMarkerKind>,
    ) {
        self.default_edge_source_marker = source;
        self.default_edge_target_marker = target;
    }

    /// Clears undo and redo history in O(1) without cloning or re-indexing the graph.
    pub fn clear_history(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
    }

    /// Installs a custom connection validation callback evaluated on every connect/reconnect.
    #[must_use]
    pub fn with_connection_validator(
        mut self,
        validator: impl Fn(
            &Graph<N, E, P>,
            ConnectionEndpoint,
            ConnectionEndpoint,
            EdgeKind,
        ) -> Result<(), String>
        + 'static,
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
    pub fn revisions(&self) -> GraphRevisions {
        self.revisions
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

    /// Runs ONLY this store's custom connection validator.
    pub fn validate_custom_connection(
        &self,
        source: ConnectionEndpoint,
        target: ConnectionEndpoint,
        kind: EdgeKind,
    ) -> Result<(), String> {
        match &self.validator {
            Some(v) => v(&self.graph, source, target, kind),
            None => Ok(()),
        }
    }

    /// Evaluates whether connecting `a` and `b` is permitted under this store's policy and custom
    /// validator.
    #[must_use]
    pub fn evaluate_connection(
        &self,
        a: ConnectionEndpoint,
        b: ConnectionEndpoint,
        kind: EdgeKind,
        ignoring_edge: Option<EdgeId>,
    ) -> ConnectionDecision {
        let custom = self.validator.as_ref().map(|v| {
            move |from: ConnectionEndpoint, to: ConnectionEndpoint, edge_kind: EdgeKind| {
                v(&self.graph, from, to, edge_kind)
            }
        });
        evaluate_connection(
            self,
            &self.policy,
            a,
            b,
            kind,
            ignoring_edge,
            custom.as_ref().map(|f| f as ConnectionValidator<'_>),
        )
    }

    /// Convenience helper for evaluating a typed port-to-port `EdgeKind::Flow` connection.
    #[must_use]
    pub fn evaluate_port_connection(
        &self,
        a: PortId,
        b: PortId,
        ignoring_edge: Option<EdgeId>,
    ) -> ConnectionDecision {
        let Some(pa) = self.graph.ports.get(&a) else {
            return ConnectionDecision::Rejected(ConnectionRejection::MissingPort(a));
        };
        let Some(pb) = self.graph.ports.get(&b) else {
            return ConnectionDecision::Rejected(ConnectionRejection::MissingPort(b));
        };
        self.evaluate_connection(
            ConnectionEndpoint::port(pa.node, a),
            ConnectionEndpoint::port(pb.node, b),
            EdgeKind::Flow,
            ignoring_edge,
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
        self.bump_revision(RevisionBump::Topology);
        Ok(())
    }

    fn bump_revision(&mut self, bump: RevisionBump) {
        match bump {
            RevisionBump::Topology => {
                self.revisions.topology = self.revisions.topology.wrapping_add(1);
            }
            RevisionBump::Geometry => {
                self.revisions.geometry = self.revisions.geometry.wrapping_add(1);
            }
            RevisionBump::Content => {
                self.revisions.content = self.revisions.content.wrapping_add(1);
            }
        }
    }

    fn branch_has_ancestor(&self, node: NodeId, ancestor: NodeId) -> bool {
        let mut cur = Some(node);
        let mut seen = FxHashSet::default();
        while let Some(id) = cur {
            if id == ancestor {
                return true;
            }
            if !seen.insert(id) {
                break;
            }
            cur = self.graph.nodes.get(&id).and_then(|n| n.branch_parent);
        }
        false
    }

    fn container_has_ancestor(&self, node: NodeId, ancestor: NodeId) -> bool {
        let mut cur = Some(node);
        let mut seen = FxHashSet::default();
        while let Some(id) = cur {
            if id == ancestor {
                return true;
            }
            if !seen.insert(id) {
                break;
            }
            cur = self.graph.nodes.get(&id).and_then(|n| n.container);
        }
        false
    }
}

type ExecResult<T, N, E, P> = Result<(T, UndoOp<N, E, P>), StoreError>;
type OptExecResult<T, N, E, P> = Result<(T, Option<UndoOp<N, E, P>>), StoreError>;

impl<N: Clone, E: Clone, P: Clone> GraphStore<N, E, P> {
    /// Runs an arbitrary validated mutation as a single undoable step.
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
        self.bump_revision(RevisionBump::Topology);
        Ok(out)
    }

    /// Executes multiple store mutations as one atomic transaction and one single undo entry.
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
                    let bump = op.revision_bump();
                    self.push_undo_op(op, None);
                    self.bump_revision(bump);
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

    pub fn add_node(&mut self, node: Node<N>) -> Result<NodeId, StoreError> {
        self.add_node_with_ports(node, std::iter::empty())
    }

    pub fn add_node_with_ports(
        &mut self,
        node: Node<N>,
        ports: impl IntoIterator<Item = Port<P>>,
    ) -> Result<NodeId, StoreError> {
        let (id, op) = self.exec_add_node_with_ports(node, ports)?;
        self.push_undo_op(op, None);
        self.bump_revision(RevisionBump::Topology);
        Ok(id)
    }

    pub fn add_port(&mut self, port: Port<P>) -> Result<PortId, StoreError> {
        let (id, op) = self.exec_add_port(port)?;
        self.push_undo_op(op, None);
        self.bump_revision(RevisionBump::Topology);
        Ok(id)
    }

    pub fn remove_port(&mut self, port: PortId) -> Result<Port<P>, StoreError> {
        let (removed, op) = self.exec_remove_port(port)?;
        self.push_undo_op(op, None);
        self.bump_revision(RevisionBump::Topology);
        Ok(removed)
    }

    /// Mutates a node's typed payload directly in place as one undo step.
    /// Increments only `revisions.content` (avoiding full spatial/routing view resync).
    pub fn update_node_data<R>(
        &mut self,
        node: NodeId,
        f: impl FnOnce(&mut N) -> R,
    ) -> Result<R, StoreError> {
        let (out, op) = self.exec_update_node_data(node, f)?;
        self.push_undo_op(op, None);
        self.bump_revision(RevisionBump::Content);
        Ok(out)
    }

    /// Mutates a node's typed payload while coalescing consecutive edits with the same `coalesce_key`.
    pub fn update_node_data_coalesced<R>(
        &mut self,
        node: NodeId,
        coalesce_key: impl Into<String>,
        f: impl FnOnce(&mut N) -> R,
    ) -> Result<R, StoreError> {
        let key = coalesce_key.into();
        let (out, op) = self.exec_update_node_data(node, f)?;
        self.push_undo_op(op, Some(key));
        self.bump_revision(RevisionBump::Content);
        Ok(out)
    }

    pub fn move_nodes(
        &mut self,
        moves: impl IntoIterator<Item = (NodeId, CanvasPoint)>,
    ) -> Result<bool, StoreError> {
        let Some(op) = self.exec_move_nodes(moves)? else {
            return Ok(false);
        };
        self.push_undo_op(op, None);
        self.bump_revision(RevisionBump::Geometry);
        Ok(true)
    }

    pub fn resize_node(&mut self, id: NodeId, sizing: NodeSizing) -> Result<bool, StoreError> {
        let Some(op) = self.exec_resize_node(id, sizing)? else {
            return Ok(false);
        };
        self.push_undo_op(op, None);
        self.bump_revision(RevisionBump::Geometry);
        Ok(true)
    }

    pub fn reparent_branch(
        &mut self,
        node: NodeId,
        parent: Option<NodeId>,
        sibling_order: i64,
        side: Option<BranchSide>,
    ) -> Result<bool, StoreError> {
        let Some(op) = self.exec_reparent_branch(node, parent, sibling_order, side)? else {
            return Ok(false);
        };
        self.push_undo_op(op, None);
        self.bump_revision(RevisionBump::Topology);
        Ok(true)
    }

    pub fn reorder_siblings(
        &mut self,
        parent: Option<NodeId>,
        ordered_nodes: Vec<NodeId>,
    ) -> Result<bool, StoreError> {
        let Some(op) = self.exec_reorder_siblings(parent, ordered_nodes)? else {
            return Ok(false);
        };
        self.push_undo_op(op, None);
        self.bump_revision(RevisionBump::Topology);
        Ok(true)
    }

    pub fn set_container(
        &mut self,
        node: NodeId,
        container: Option<NodeId>,
    ) -> Result<bool, StoreError> {
        let Some(op) = self.exec_set_container(node, container)? else {
            return Ok(false);
        };
        self.push_undo_op(op, None);
        self.bump_revision(RevisionBump::Topology);
        Ok(true)
    }

    pub fn set_collapsed(&mut self, node: NodeId, collapsed: bool) -> Result<bool, StoreError> {
        let Some(op) = self.exec_set_collapsed(node, collapsed)? else {
            return Ok(false);
        };
        self.push_undo_op(op, None);
        self.bump_revision(RevisionBump::Topology);
        Ok(true)
    }

    /// Sets the application bypass flag on all specified nodes in one undo step.
    pub fn set_nodes_muted(
        &mut self,
        nodes: impl IntoIterator<Item = NodeId>,
        muted: bool,
    ) -> Result<bool, StoreError> {
        self.transaction(|tx| tx.set_nodes_muted(nodes, muted))
    }

    /// Overrides both drag and resize permissions in one undo step.
    pub fn set_nodes_locked(
        &mut self,
        nodes: impl IntoIterator<Item = NodeId>,
        locked: bool,
    ) -> Result<bool, StoreError> {
        self.transaction(|tx| tx.set_nodes_locked(nodes, locked))
    }

    pub fn connect_with_data(
        &mut self,
        a: ConnectionEndpoint,
        b: ConnectionEndpoint,
        kind: EdgeKind,
        data: E,
    ) -> Result<(EdgeId, Vec<EdgeId>), StoreError> {
        let ((id, replaced), op) = self.exec_connect_with_data(a, b, kind, data)?;
        self.push_undo_op(op, None);
        self.bump_revision(RevisionBump::Topology);
        Ok((id, replaced))
    }

    pub fn reconnect(
        &mut self,
        edge_id: EdgeId,
        endpoint: EdgeEndpoint,
        target: ConnectionEndpoint,
    ) -> Result<Vec<EdgeId>, StoreError> {
        let (replaced, op) = self.exec_reconnect(edge_id, endpoint, target)?;
        if let Some(op) = op {
            self.push_undo_op(op, None);
            self.bump_revision(RevisionBump::Topology);
        }
        Ok(replaced)
    }

    pub fn disconnect(&mut self, edge_id: EdgeId) -> Result<Edge<E>, StoreError> {
        let (removed, op) = self.exec_disconnect(edge_id)?;
        self.push_undo_op(op, None);
        self.bump_revision(RevisionBump::Topology);
        Ok(removed)
    }

    pub fn set_edge_route(
        &mut self,
        edge_id: EdgeId,
        route: EdgeRoute,
        waypoints: Option<Vec<CanvasPoint>>,
    ) -> Result<bool, StoreError> {
        let Some(op) = self.exec_set_edge_route(edge_id, route, waypoints)? else {
            return Ok(false);
        };
        self.push_undo_op(op, None);
        self.bump_revision(RevisionBump::Geometry);
        Ok(true)
    }

    pub fn delete(
        &mut self,
        nodes: impl IntoIterator<Item = NodeId>,
        edges: impl IntoIterator<Item = EdgeId>,
    ) -> ChangeSummary {
        let (summary, op) = self.exec_delete(nodes, edges);
        if let Some(op) = op {
            self.push_undo_op(op, None);
            self.bump_revision(RevisionBump::Topology);
        }
        summary
    }

    /// Atomically splices an existing node `node_id` onto `edge_id` (`A -> B` becomes
    /// `A -> node_id -> B`), preserving the original edge's `kind`, `route`, markers, and `data`
    /// in a single undoable transaction.
    pub fn splice_node_onto_edge(
        &mut self,
        edge_id: EdgeId,
        node_id: NodeId,
        in_anchor: EdgeAnchor,
        out_anchor: EdgeAnchor,
    ) -> Result<(EdgeId, EdgeId), StoreError> {
        self.transaction(|tx| tx.splice_node_onto_edge(edge_id, node_id, in_anchor, out_anchor))
    }

    /// Atomically adds `node` (with optional `ports`) and splices it onto `edge_id` in a single
    /// undoable transaction (ideal for inserting Reroute knots or Shader nodes directly onto a wire).
    pub fn insert_node_onto_edge(
        &mut self,
        edge_id: EdgeId,
        node: Node<N>,
        ports: impl IntoIterator<Item = Port<P>>,
        in_anchor: EdgeAnchor,
        out_anchor: EdgeAnchor,
    ) -> Result<(NodeId, EdgeId, EdgeId), StoreError> {
        self.transaction(|tx| tx.insert_node_onto_edge(edge_id, node, ports, in_anchor, out_anchor))
    }

    /// Atomically removes `node_id` and bridges its compatible upstream inputs directly to its
    /// downstream outputs in a single undoable transaction (the exact inverse of
    /// [`Self::splice_node_onto_edge`], matching Blender/Houdini `Ctrl+X` Dissolve).
    ///
    /// Any branch children and container members owned by `node_id` are promoted cleanly to
    /// `node_id`'s parent/container before deletion. Returns the newly created bridge edge IDs.
    pub fn dissolve_node(&mut self, node_id: NodeId) -> Result<Vec<EdgeId>, StoreError> {
        self.transaction(|tx| tx.dissolve_node(node_id))
    }

    /// Captures a standalone [`GraphClipboard`] snapshot of `nodes`, their ports, internal branch &
    /// container links, and internal edges.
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
        for &nid in &source_nodes {
            if let Some(node) = self.graph.nodes.get(&nid) {
                copied_nodes.push(node.clone());
            }
            if let Some(pids) = self.index.node_ports.get(&nid) {
                for &pid in pids {
                    if let Some(port) = self.graph.ports.get(&pid) {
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
            .filter(|e| source_nodes.contains(&e.source) && source_nodes.contains(&e.target))
            .cloned()
            .collect();
        GraphClipboard {
            nodes: copied_nodes,
            ports: copied_ports,
            edges: copied_edges,
            paste_count: 0,
        }
    }

    /// Pastes a [`GraphClipboard`] with fresh IDs, preserving internal branch/container links and
    /// cascading by `step_offset * (paste_count + 1)`, as one single undo step.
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

        for src_node in &clipboard.nodes {
            if node_map.contains_key(&src_node.id)
                || !src_node.pos.is_finite()
                || !valid_origin(src_node.origin)
                || !src_node.sizing.is_valid()
                || !src_node.extent.is_valid()
            {
                return Err(StoreError::InvalidGeometry);
            }
            let next_pos = src_node.pos.offset(offset);
            if !next_pos.is_finite() {
                return Err(StoreError::InvalidGeometry);
            }
            let new_nid = NodeId::new();
            node_map.insert(src_node.id, new_nid);
            let mut cloned = src_node.clone();
            cloned.id = new_nid;
            cloned.pos = next_pos;
            new_nodes.push(cloned);
        }
        // Remap internal branch_parent and container links; clear external ones.
        for node in &mut new_nodes {
            node.branch_parent = node.branch_parent.and_then(|p| node_map.get(&p).copied());
            node.container = node.container.and_then(|c| node_map.get(&c).copied());
        }

        let mut seen_port_keys: BTreeSet<(NodeId, String)> = BTreeSet::new();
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
            let (Some(&new_source), Some(&new_target)) = (
                node_map.get(&src_edge.source),
                node_map.get(&src_edge.target),
            ) else {
                continue;
            };
            let new_src_anchor = match src_edge.source_anchor {
                EdgeAnchor::Port(pid) => match port_map.get(&pid) {
                    Some(&mapped) => EdgeAnchor::Port(mapped),
                    None => continue,
                },
                other => other,
            };
            let new_dst_anchor = match src_edge.target_anchor {
                EdgeAnchor::Port(pid) => match port_map.get(&pid) {
                    Some(&mapped) => EdgeAnchor::Port(mapped),
                    None => continue,
                },
                other => other,
            };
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
            for wp in &mut cloned.waypoints {
                let next = wp.offset(offset);
                if !next.is_finite() {
                    return Err(StoreError::InvalidGeometry);
                }
                *wp = next;
            }
            cloned.id = EdgeId::new();
            cloned.source = new_source;
            cloned.target = new_target;
            cloned.source_anchor = new_src_anchor;
            cloned.target_anchor = new_dst_anchor;
            new_edges.push(cloned);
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
        self.bump_revision(RevisionBump::Topology);
        clipboard.paste_count = clipboard.paste_count.saturating_add(1);
        Ok((new_node_ids, new_edge_ids))
    }

    pub fn copy_to_clipboard(&mut self, nodes: impl IntoIterator<Item = NodeId>) -> bool {
        let clip = self.copy_subgraph(nodes);
        if clip.is_empty() {
            return false;
        }
        self.clipboard = Some(clip);
        true
    }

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

    pub fn duplicate_nodes(
        &mut self,
        nodes: impl IntoIterator<Item = NodeId>,
        offset: CanvasPoint,
    ) -> Result<(Vec<NodeId>, Vec<EdgeId>), StoreError> {
        let mut clip = self.copy_subgraph(nodes);
        self.paste_subgraph(&mut clip, offset)
    }

    pub fn undo(&mut self) -> bool {
        let Some(entry) = self.undo_stack.pop_back() else {
            return false;
        };
        let bump = entry.op.revision_bump();
        self.apply_undo_op(&entry.op);
        self.redo_stack.push(UndoEntry {
            op: entry.op,
            coalesce_key: None,
        });
        self.bump_revision(bump);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(entry) = self.redo_stack.pop() else {
            return false;
        };
        let bump = entry.op.revision_bump();
        self.apply_redo_op(&entry.op);
        self.undo_stack.push_back(UndoEntry {
            op: entry.op,
            coalesce_key: None,
        });
        self.bump_revision(bump);
        true
    }

    // -----------------------------------------------------------------------
    // Internal primitive executors (shared by direct methods & GraphTransaction)
    // -----------------------------------------------------------------------

    fn exec_add_node_with_ports(
        &mut self,
        node: Node<N>,
        ports: impl IntoIterator<Item = Port<P>>,
    ) -> ExecResult<NodeId, N, E, P> {
        if !node.pos.is_finite()
            || !valid_origin(node.origin)
            || !node.sizing.is_valid()
            || !node.extent.is_valid()
        {
            return Err(StoreError::InvalidGeometry);
        }
        let id = node.id;
        if self.graph.nodes.contains_key(&id) {
            return Err(StoreError::DuplicateNode(id));
        }
        if let Some(parent) = node.branch_parent {
            if parent == id {
                return Err(StoreError::BranchCycle { node: id, parent });
            }
            if !self.graph.nodes.contains_key(&parent) {
                return Err(StoreError::MissingNode(parent));
            }
        }
        if let Some(container) = node.container {
            if container == id {
                return Err(StoreError::ContainerCycle {
                    node: id,
                    container,
                });
            }
            if !self.graph.nodes.contains_key(&container) {
                return Err(StoreError::MissingNode(container));
            }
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

    fn exec_add_port(&mut self, port: Port<P>) -> ExecResult<PortId, N, E, P> {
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
    ) -> ExecResult<R, N, E, P> {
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
        sizing: NodeSizing,
    ) -> Result<Option<UndoOp<N, E, P>>, StoreError> {
        if !sizing.is_valid() {
            return Err(StoreError::InvalidGeometry);
        }
        let current = self
            .graph
            .nodes
            .get(&id)
            .ok_or(StoreError::MissingNode(id))?
            .sizing;
        if current == sizing {
            return Ok(None);
        }
        if let Some(node) = self.graph.nodes.get_mut(&id) {
            node.sizing = sizing;
        }
        Ok(Some(UndoOp::ResizeNode {
            node: id,
            before: current,
            after: sizing,
        }))
    }

    fn exec_reparent_branch(
        &mut self,
        node_id: NodeId,
        new_parent: Option<NodeId>,
        new_order: i64,
        side: Option<BranchSide>,
    ) -> Result<Option<UndoOp<N, E, P>>, StoreError> {
        let node = self
            .graph
            .nodes
            .get(&node_id)
            .ok_or(StoreError::MissingNode(node_id))?;
        let old_parent = node.branch_parent;
        let old_order = node.sibling_order;
        let old_side = node.branch_side;
        let new_side = side.unwrap_or(old_side);
        if old_parent == new_parent && old_order == new_order && old_side == new_side {
            return Ok(None);
        }
        if let Some(parent_id) = new_parent {
            if !self.graph.nodes.contains_key(&parent_id) {
                return Err(StoreError::MissingNode(parent_id));
            }
            if self.branch_has_ancestor(parent_id, node_id) {
                return Err(StoreError::BranchCycle {
                    node: node_id,
                    parent: parent_id,
                });
            }
        }
        let op = UndoOp::ReparentBranch {
            node: node_id,
            old_parent,
            old_order,
            old_side,
            new_parent,
            new_order,
            new_side,
        };
        self.apply_redo_op(&op);
        Ok(Some(op))
    }

    fn exec_reorder_siblings(
        &mut self,
        parent: Option<NodeId>,
        ordered_nodes: Vec<NodeId>,
    ) -> Result<Option<UndoOp<N, E, P>>, StoreError> {
        if let Some(pid) = parent
            && !self.graph.nodes.contains_key(&pid)
        {
            return Err(StoreError::MissingNode(pid));
        }
        let mut records = Vec::with_capacity(ordered_nodes.len());
        let mut seen = FxHashSet::default();
        let mut any_changed = false;
        for (idx, node_id) in ordered_nodes.into_iter().enumerate() {
            if !seen.insert(node_id) {
                continue;
            }
            let node = self
                .graph
                .nodes
                .get(&node_id)
                .ok_or(StoreError::MissingNode(node_id))?;
            if node.branch_parent != parent {
                continue;
            }
            let next_order = (idx as i64) * 10;
            if node.sibling_order != next_order {
                any_changed = true;
            }
            records.push((node_id, node.sibling_order, next_order));
        }
        if !any_changed || records.is_empty() {
            return Ok(None);
        }
        let op = UndoOp::ReorderSiblings { parent, records };
        self.apply_redo_op(&op);
        Ok(Some(op))
    }

    fn exec_set_container(
        &mut self,
        node_id: NodeId,
        new_container: Option<NodeId>,
    ) -> Result<Option<UndoOp<N, E, P>>, StoreError> {
        let before = self
            .graph
            .nodes
            .get(&node_id)
            .ok_or(StoreError::MissingNode(node_id))?
            .container;
        if before == new_container {
            return Ok(None);
        }
        if let Some(cid) = new_container {
            if !self.graph.nodes.contains_key(&cid) {
                return Err(StoreError::MissingNode(cid));
            }
            if self.container_has_ancestor(cid, node_id) {
                return Err(StoreError::ContainerCycle {
                    node: node_id,
                    container: cid,
                });
            }
        }
        let op = UndoOp::SetContainer {
            node: node_id,
            before,
            after: new_container,
        };
        self.apply_redo_op(&op);
        Ok(Some(op))
    }

    fn exec_set_collapsed(
        &mut self,
        node_id: NodeId,
        collapsed: bool,
    ) -> Result<Option<UndoOp<N, E, P>>, StoreError> {
        let before = self
            .graph
            .nodes
            .get(&node_id)
            .ok_or(StoreError::MissingNode(node_id))?
            .collapsed;
        if before == collapsed {
            return Ok(None);
        }
        let op = UndoOp::SetCollapsed {
            node: node_id,
            before,
            after: collapsed,
        };
        self.apply_redo_op(&op);
        Ok(Some(op))
    }

    fn collect_node_changes<T>(
        &self,
        nodes: impl IntoIterator<Item = NodeId>,
        record: impl Fn(&Node<N>) -> Option<T>,
    ) -> Result<Vec<T>, StoreError> {
        let mut seen = FxHashSet::default();
        let mut records = Vec::new();
        for id in nodes {
            if seen.insert(id) {
                let node = self
                    .graph
                    .nodes
                    .get(&id)
                    .ok_or(StoreError::MissingNode(id))?;
                records.extend(record(node));
            }
        }
        Ok(records)
    }

    fn exec_set_nodes_muted(
        &mut self,
        nodes: impl IntoIterator<Item = NodeId>,
        muted: bool,
    ) -> Result<Option<UndoOp<N, E, P>>, StoreError> {
        let nodes =
            self.collect_node_changes(nodes, |node| (node.muted != muted).then_some(node.id))?;
        if nodes.is_empty() {
            return Ok(None);
        }
        let op = UndoOp::SetNodesMuted { nodes, muted };
        self.apply_redo_op(&op);
        Ok(Some(op))
    }

    fn exec_set_nodes_locked(
        &mut self,
        nodes: impl IntoIterator<Item = NodeId>,
        locked: bool,
    ) -> Result<Option<UndoOp<N, E, P>>, StoreError> {
        let allowed = Some(!locked);
        let before = self.collect_node_changes(nodes, |node| {
            (node.draggable != allowed || node.resizable != allowed).then_some(NodeLockState {
                node: node.id,
                draggable: node.draggable,
                resizable: node.resizable,
            })
        })?;
        if before.is_empty() {
            return Ok(None);
        }
        let op = UndoOp::SetNodesLocked { before, locked };
        self.apply_redo_op(&op);
        Ok(Some(op))
    }

    fn exec_connect_with_data(
        &mut self,
        a: ConnectionEndpoint,
        b: ConnectionEndpoint,
        kind: EdgeKind,
        data: E,
    ) -> ExecResult<(EdgeId, Vec<EdgeId>), N, E, P> {
        let (src, dst, replaced_ids) = match self.evaluate_connection(a, b, kind, None) {
            ConnectionDecision::Allowed {
                source,
                target,
                replaced_edges,
            } => (source, target, replaced_edges),
            ConnectionDecision::Rejected(reason) => {
                return Err(StoreError::ConnectionRejected(reason));
            }
        };
        let removed: Vec<Edge<E>> = replaced_ids
            .iter()
            .filter_map(|eid| self.graph.edges.get(eid).cloned())
            .collect();
        let mut added =
            Edge::with_anchors(src.node, src.anchor, dst.node, dst.anchor, data).with_kind(kind);
        if let Some(route) = self.default_edge_route {
            added.route = route;
        }
        if let Some(marker) = self.default_edge_source_marker {
            added.source_marker = marker;
        }
        if let Some(marker) = self.default_edge_target_marker {
            added.target_marker = marker;
        }
        let id = added.id;
        let op = UndoOp::Connect { added, removed };
        self.apply_redo_op(&op);
        Ok(((id, replaced_ids), op))
    }

    fn exec_reconnect(
        &mut self,
        edge_id: EdgeId,
        endpoint: EdgeEndpoint,
        target: ConnectionEndpoint,
    ) -> OptExecResult<Vec<EdgeId>, N, E, P> {
        let edge_facts = self.edge(edge_id).ok_or(StoreError::MissingEdge(edge_id))?;
        if !self.policy.edge_reconnectable(&edge_facts, endpoint) {
            return Err(StoreError::ReconnectNotAllowed {
                edge: edge_id,
                endpoint,
            });
        }
        let old_source = edge_facts.source;
        let old_source_anchor = edge_facts.source_anchor;
        let old_target = edge_facts.target;
        let old_target_anchor = edge_facts.target_anchor;
        let kind = edge_facts.kind;
        let (a, b) = match endpoint {
            EdgeEndpoint::Source => (
                target,
                ConnectionEndpoint::new(old_target, old_target_anchor),
            ),
            EdgeEndpoint::Target => (
                ConnectionEndpoint::new(old_source, old_source_anchor),
                target,
            ),
        };
        let (src, dst, replaced_ids) = match self.evaluate_connection(a, b, kind, Some(edge_id)) {
            ConnectionDecision::Allowed {
                source,
                target,
                replaced_edges,
            } => (source, target, replaced_edges),
            ConnectionDecision::Rejected(reason) => {
                return Err(StoreError::ConnectionRejected(reason));
            }
        };
        if src.node == old_source
            && src.anchor == old_source_anchor
            && dst.node == old_target
            && dst.anchor == old_target_anchor
            && replaced_ids.is_empty()
        {
            return Ok((Vec::new(), None));
        }
        let removed: Vec<Edge<E>> = replaced_ids
            .iter()
            .filter_map(|eid| self.graph.edges.get(eid).cloned())
            .collect();
        let op = UndoOp::Reconnect {
            edge: edge_id,
            old_source,
            old_source_anchor,
            old_target,
            old_target_anchor,
            new_source: src.node,
            new_source_anchor: src.anchor,
            new_target: dst.node,
            new_target_anchor: dst.anchor,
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
        waypoints: Option<Vec<CanvasPoint>>,
    ) -> Result<Option<UndoOp<N, E, P>>, StoreError> {
        if !route.is_valid()
            || waypoints
                .as_ref()
                .is_some_and(|wps| wps.iter().any(|p| !p.is_finite()))
        {
            return Err(StoreError::InvalidGeometry);
        }
        let edge = self
            .graph
            .edges
            .get(&edge_id)
            .ok_or(StoreError::MissingEdge(edge_id))?;
        let before_route = edge.route;
        let before_waypoints = edge.waypoints.clone();
        let after_waypoints = waypoints.unwrap_or_else(|| before_waypoints.clone());
        if before_route == route && before_waypoints == after_waypoints {
            return Ok(None);
        }
        let op = UndoOp::SetEdgeRoute {
            edge: edge_id,
            before_route,
            before_waypoints,
            after_route: route,
            after_waypoints,
        };
        self.apply_redo_op(&op);
        Ok(Some(op))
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

        let mut reparented_branches = Vec::new();
        let mut reparented_containers = Vec::new();
        for (&nid, node) in &self.graph.nodes {
            if removable_nodes.contains(&nid) {
                continue;
            }
            if let Some(bp) = node.branch_parent
                && removable_nodes.contains(&bp)
            {
                // Promote to nearest surviving ancestor.
                let mut ancestor = self.graph.nodes.get(&bp).and_then(|n| n.branch_parent);
                let mut visited = FxHashSet::from_iter([nid]);
                while let Some(a) = ancestor {
                    if !visited.insert(a) {
                        ancestor = None;
                        break;
                    }
                    if !removable_nodes.contains(&a) {
                        break;
                    }
                    ancestor = self.graph.nodes.get(&a).and_then(|n| n.branch_parent);
                }
                reparented_branches.push((nid, Some(bp), ancestor));
            }
            if let Some(cid) = node.container
                && removable_nodes.contains(&cid)
            {
                let mut ancestor = self.graph.nodes.get(&cid).and_then(|n| n.container);
                let mut visited = FxHashSet::from_iter([nid]);
                while let Some(a) = ancestor {
                    if !visited.insert(a) {
                        ancestor = None;
                        break;
                    }
                    if !removable_nodes.contains(&a) {
                        break;
                    }
                    ancestor = self.graph.nodes.get(&a).and_then(|n| n.container);
                }
                reparented_containers.push((nid, Some(cid), ancestor));
            }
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
            reparented_branches,
            reparented_containers,
        };
        self.apply_redo_op(&op);
        (summary, Some(op))
    }

    // -----------------------------------------------------------------------
    // Incremental UndoOp replay (forward & reverse)
    // -----------------------------------------------------------------------

    fn insert_node_raw(&mut self, node: Node<N>) {
        self.index.insert_node_hierarchy(
            node.id,
            node.branch_parent,
            node.sibling_order,
            node.container,
        );
        self.graph.nodes.insert(node.id, node);
    }

    fn remove_node_raw(&mut self, node_id: NodeId) {
        if let Some(node) = self.graph.nodes.remove(&node_id) {
            self.index.remove_node_hierarchy(
                node.id,
                node.branch_parent,
                node.sibling_order,
                node.container,
            );
            self.index.node_ports.remove(&node_id);
            self.index.node_edges.remove(&node_id);
        }
    }

    fn insert_edge_raw(&mut self, edge: Edge<E>) {
        self.index.insert_edge(
            edge.id,
            edge.source,
            edge.target,
            edge.source_anchor,
            edge.target_anchor,
        );
        self.graph.edges.insert(edge.id, edge);
    }

    fn remove_edge_raw(&mut self, edge_id: EdgeId) {
        if let Some(edge) = self.graph.edges.remove(&edge_id) {
            self.index.remove_edge(
                edge_id,
                edge.source,
                edge.target,
                edge.source_anchor,
                edge.target_anchor,
            );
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

    fn set_node_branch_raw(
        &mut self,
        node_id: NodeId,
        new_parent: Option<NodeId>,
        new_order: i64,
        new_side: BranchSide,
    ) {
        if let Some(node) = self.graph.nodes.get_mut(&node_id) {
            let old_parent = node.branch_parent;
            let old_order = node.sibling_order;
            let container = node.container;
            self.index
                .remove_node_hierarchy(node_id, old_parent, old_order, container);
            node.branch_parent = new_parent;
            node.sibling_order = new_order;
            node.branch_side = new_side;
            self.index
                .insert_node_hierarchy(node_id, new_parent, new_order, container);
        }
    }

    fn set_node_container_raw(&mut self, node_id: NodeId, new_container: Option<NodeId>) {
        if let Some(node) = self.graph.nodes.get_mut(&node_id) {
            let bp = node.branch_parent;
            let ord = node.sibling_order;
            let old_container = node.container;
            self.index
                .remove_node_hierarchy(node_id, bp, ord, old_container);
            node.container = new_container;
            self.index
                .insert_node_hierarchy(node_id, bp, ord, new_container);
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
                    n.sizing = *after;
                }
            }
            UndoOp::UpdateNodeData { node, after, .. } => {
                if let Some(n) = self.graph.nodes.get_mut(node) {
                    n.data = after.clone();
                }
            }
            UndoOp::ReparentBranch {
                node,
                new_parent,
                new_order,
                new_side,
                ..
            } => {
                self.set_node_branch_raw(*node, *new_parent, *new_order, *new_side);
            }
            UndoOp::ReorderSiblings { parent, records } => {
                for &(node_id, _, after_order) in records {
                    let side = self
                        .graph
                        .nodes
                        .get(&node_id)
                        .map_or(BranchSide::Auto, |n| n.branch_side);
                    self.set_node_branch_raw(node_id, *parent, after_order, side);
                }
            }
            UndoOp::SetContainer { node, after, .. } => {
                self.set_node_container_raw(*node, *after);
            }
            UndoOp::SetCollapsed { node, after, .. } => {
                if let Some(n) = self.graph.nodes.get_mut(node) {
                    n.collapsed = *after;
                }
            }
            UndoOp::SetNodesMuted { nodes, muted } => {
                for id in nodes {
                    if let Some(node) = self.graph.nodes.get_mut(id) {
                        node.muted = *muted;
                    }
                }
            }
            UndoOp::SetNodesLocked { before, locked } => {
                for state in before {
                    if let Some(node) = self.graph.nodes.get_mut(&state.node) {
                        node.draggable = Some(!locked);
                        node.resizable = Some(!locked);
                    }
                }
            }
            UndoOp::AddSubgraph {
                nodes,
                ports,
                edges,
            } => {
                for n in nodes {
                    self.insert_node_raw(n.clone());
                }
                for p in ports {
                    self.insert_port_raw(p.clone());
                }
                for e in edges {
                    self.insert_edge_raw(e.clone());
                }
            }
            UndoOp::AddPort(port) => self.insert_port_raw(port.clone()),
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
                old_source,
                old_source_anchor,
                old_target,
                old_target_anchor,
                new_source,
                new_source_anchor,
                new_target,
                new_target_anchor,
                removed,
            } => {
                for e in removed {
                    self.remove_edge_raw(e.id);
                }
                self.index.remove_edge(
                    *edge,
                    *old_source,
                    *old_target,
                    *old_source_anchor,
                    *old_target_anchor,
                );
                if let Some(e) = self.graph.edges.get_mut(edge) {
                    e.source = *new_source;
                    e.source_anchor = *new_source_anchor;
                    e.target = *new_target;
                    e.target_anchor = *new_target_anchor;
                }
                self.index.insert_edge(
                    *edge,
                    *new_source,
                    *new_target,
                    *new_source_anchor,
                    *new_target_anchor,
                );
            }
            UndoOp::RemoveEdge(edge) => self.remove_edge_raw(edge.id),
            UndoOp::SetEdgeRoute {
                edge,
                after_route,
                after_waypoints,
                ..
            } => {
                if let Some(e) = self.graph.edges.get_mut(edge) {
                    e.route = *after_route;
                    e.waypoints = after_waypoints.clone();
                }
            }
            UndoOp::Delete {
                nodes,
                ports,
                edges,
                reparented_branches,
                reparented_containers,
            } => {
                for e in edges {
                    self.remove_edge_raw(e.id);
                }
                for p in ports {
                    self.remove_port_raw(p.id);
                }
                for &(nid, _, after_parent) in reparented_branches {
                    if let Some((ord, side)) = self
                        .graph
                        .nodes
                        .get(&nid)
                        .map(|n| (n.sibling_order, n.branch_side))
                    {
                        self.set_node_branch_raw(nid, after_parent, ord, side);
                    }
                }
                for &(nid, _, after_container) in reparented_containers {
                    self.set_node_container_raw(nid, after_container);
                }
                for n in nodes {
                    self.remove_node_raw(n.id);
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
                    n.sizing = *before;
                }
            }
            UndoOp::UpdateNodeData { node, before, .. } => {
                if let Some(n) = self.graph.nodes.get_mut(node) {
                    n.data = before.clone();
                }
            }
            UndoOp::ReparentBranch {
                node,
                old_parent,
                old_order,
                old_side,
                ..
            } => {
                self.set_node_branch_raw(*node, *old_parent, *old_order, *old_side);
            }
            UndoOp::ReorderSiblings { parent, records } => {
                for &(node_id, before_order, _) in records {
                    let side = self
                        .graph
                        .nodes
                        .get(&node_id)
                        .map_or(BranchSide::Auto, |n| n.branch_side);
                    self.set_node_branch_raw(node_id, *parent, before_order, side);
                }
            }
            UndoOp::SetContainer { node, before, .. } => {
                self.set_node_container_raw(*node, *before);
            }
            UndoOp::SetCollapsed { node, before, .. } => {
                if let Some(n) = self.graph.nodes.get_mut(node) {
                    n.collapsed = *before;
                }
            }
            UndoOp::SetNodesMuted { nodes, muted } => {
                for id in nodes {
                    if let Some(node) = self.graph.nodes.get_mut(id) {
                        node.muted = !muted;
                    }
                }
            }
            UndoOp::SetNodesLocked { before, .. } => {
                for state in before {
                    if let Some(node) = self.graph.nodes.get_mut(&state.node) {
                        node.draggable = state.draggable;
                        node.resizable = state.resizable;
                    }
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
                    self.remove_node_raw(n.id);
                }
            }
            UndoOp::AddPort(port) => self.remove_port_raw(port.id),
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
                old_source,
                old_source_anchor,
                old_target,
                old_target_anchor,
                new_source,
                new_source_anchor,
                new_target,
                new_target_anchor,
                removed,
            } => {
                self.index.remove_edge(
                    *edge,
                    *new_source,
                    *new_target,
                    *new_source_anchor,
                    *new_target_anchor,
                );
                if let Some(e) = self.graph.edges.get_mut(edge) {
                    e.source = *old_source;
                    e.source_anchor = *old_source_anchor;
                    e.target = *old_target;
                    e.target_anchor = *old_target_anchor;
                }
                self.index.insert_edge(
                    *edge,
                    *old_source,
                    *old_target,
                    *old_source_anchor,
                    *old_target_anchor,
                );
                for e in removed {
                    self.insert_edge_raw(e.clone());
                }
            }
            UndoOp::RemoveEdge(edge) => self.insert_edge_raw(edge.clone()),
            UndoOp::SetEdgeRoute {
                edge,
                before_route,
                before_waypoints,
                ..
            } => {
                if let Some(e) = self.graph.edges.get_mut(edge) {
                    e.route = *before_route;
                    e.waypoints = before_waypoints.clone();
                }
            }
            UndoOp::Delete {
                nodes,
                ports,
                edges,
                reparented_branches,
                reparented_containers,
            } => {
                for n in nodes {
                    self.insert_node_raw(n.clone());
                }
                for &(nid, before_parent, _) in reparented_branches {
                    if let Some((ord, side)) = self
                        .graph
                        .nodes
                        .get(&nid)
                        .map(|n| (n.sibling_order, n.branch_side))
                    {
                        self.set_node_branch_raw(nid, before_parent, ord, side);
                    }
                }
                for &(nid, before_container, _) in reparented_containers {
                    self.set_node_container_raw(nid, before_container);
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

    pub fn resize_node(&mut self, id: NodeId, sizing: NodeSizing) -> Result<bool, StoreError> {
        if let Some(op) = self.store.exec_resize_node(id, sizing)? {
            self.ops.push(op);
            return Ok(true);
        }
        Ok(false)
    }

    pub fn reparent_branch(
        &mut self,
        node: NodeId,
        parent: Option<NodeId>,
        sibling_order: i64,
        side: Option<BranchSide>,
    ) -> Result<bool, StoreError> {
        if let Some(op) = self
            .store
            .exec_reparent_branch(node, parent, sibling_order, side)?
        {
            self.ops.push(op);
            return Ok(true);
        }
        Ok(false)
    }

    pub fn reorder_siblings(
        &mut self,
        parent: Option<NodeId>,
        ordered_nodes: Vec<NodeId>,
    ) -> Result<bool, StoreError> {
        if let Some(op) = self.store.exec_reorder_siblings(parent, ordered_nodes)? {
            self.ops.push(op);
            return Ok(true);
        }
        Ok(false)
    }

    pub fn set_container(
        &mut self,
        node: NodeId,
        container: Option<NodeId>,
    ) -> Result<bool, StoreError> {
        if let Some(op) = self.store.exec_set_container(node, container)? {
            self.ops.push(op);
            return Ok(true);
        }
        Ok(false)
    }

    pub fn set_collapsed(&mut self, node: NodeId, collapsed: bool) -> Result<bool, StoreError> {
        if let Some(op) = self.store.exec_set_collapsed(node, collapsed)? {
            self.ops.push(op);
            return Ok(true);
        }
        Ok(false)
    }

    /// Sets the application bypass flag as part of this transaction.
    pub fn set_nodes_muted(
        &mut self,
        nodes: impl IntoIterator<Item = NodeId>,
        muted: bool,
    ) -> Result<bool, StoreError> {
        if let Some(op) = self.store.exec_set_nodes_muted(nodes, muted)? {
            self.ops.push(op);
            return Ok(true);
        }
        Ok(false)
    }

    /// Overrides both drag and resize permissions as part of this transaction.
    pub fn set_nodes_locked(
        &mut self,
        nodes: impl IntoIterator<Item = NodeId>,
        locked: bool,
    ) -> Result<bool, StoreError> {
        if let Some(op) = self.store.exec_set_nodes_locked(nodes, locked)? {
            self.ops.push(op);
            return Ok(true);
        }
        Ok(false)
    }

    pub fn connect_with_data(
        &mut self,
        a: ConnectionEndpoint,
        b: ConnectionEndpoint,
        kind: EdgeKind,
        data: E,
    ) -> Result<(EdgeId, Vec<EdgeId>), StoreError> {
        let ((id, replaced), op) = self.store.exec_connect_with_data(a, b, kind, data)?;
        self.ops.push(op);
        Ok((id, replaced))
    }

    pub fn reconnect(
        &mut self,
        edge_id: EdgeId,
        endpoint: EdgeEndpoint,
        target: ConnectionEndpoint,
    ) -> Result<Vec<EdgeId>, StoreError> {
        let (replaced, op) = self.store.exec_reconnect(edge_id, endpoint, target)?;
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
        waypoints: Option<Vec<CanvasPoint>>,
    ) -> Result<bool, StoreError> {
        if let Some(op) = self.store.exec_set_edge_route(edge_id, route, waypoints)? {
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

    fn rollback_to(&mut self, checkpoint: usize) {
        while self.ops.len() > checkpoint {
            if let Some(op) = self.ops.pop() {
                self.store.apply_undo_op(&op);
            }
        }
    }

    /// Atomically splices existing `node_id` onto `edge_id` inside this transaction.
    ///
    /// On any validation or connection error, all intermediate mutations performed by this call
    /// are rolled back cleanly without disturbing earlier operations in an outer transaction.
    pub fn splice_node_onto_edge(
        &mut self,
        edge_id: EdgeId,
        node_id: NodeId,
        in_anchor: EdgeAnchor,
        out_anchor: EdgeAnchor,
    ) -> Result<(EdgeId, EdgeId), StoreError> {
        let original = self
            .store
            .graph
            .edges
            .get(&edge_id)
            .cloned()
            .ok_or(StoreError::MissingEdge(edge_id))?;
        let mid_pos = self
            .store
            .graph
            .nodes
            .get(&node_id)
            .ok_or(StoreError::MissingNode(node_id))?
            .pos;
        if original.source == node_id || original.target == node_id {
            return Err(StoreError::ConnectionRejected(
                ConnectionRejection::SelfLoop(node_id),
            ));
        }
        // Reject reusing the exact same Single-capacity port for both incoming and outgoing halves.
        if let (EdgeAnchor::Port(in_pid), EdgeAnchor::Port(out_pid)) = (in_anchor, out_anchor)
            && in_pid == out_pid
            && self
                .store
                .graph
                .ports
                .get(&in_pid)
                .is_some_and(|p| p.capacity == PortCapacity::Single)
        {
            return Err(StoreError::ConnectionRejected(
                ConnectionRejection::CapacityExceeded(in_pid),
            ));
        }

        let src_pos = self
            .store
            .graph
            .nodes
            .get(&original.source)
            .map_or(mid_pos, |n| n.pos);
        let dst_pos = self
            .store
            .graph
            .nodes
            .get(&original.target)
            .map_or(mid_pos, |n| n.pos);
        let (wp_first, wp_second) =
            split_waypoints_for_splice(&original.waypoints, src_pos, dst_pos, mid_pos);

        let checkpoint = self.ops.len();
        let attempt = (|| -> Result<(EdgeId, EdgeId), StoreError> {
            let _ = self.disconnect(edge_id)?;
            let (first_id, _) = self.connect_with_data(
                ConnectionEndpoint::new(original.source, original.source_anchor),
                ConnectionEndpoint::new(node_id, in_anchor),
                original.kind,
                original.data.clone(),
            )?;
            if let Some(e1) = self.store.graph.edges.get_mut(&first_id) {
                e1.route = original.route;
                e1.waypoints = wp_first;
                e1.source_marker = original.source_marker;
                e1.target_marker = original.target_marker;
                e1.label = original.label.clone();
                e1.deletable = original.deletable;
                e1.reconnectable = original.reconnectable;
                e1.interaction_width = original.interaction_width;
                e1.z_index = original.z_index;
                if let Some(UndoOp::Connect { added, .. }) = self.ops.last_mut() {
                    *added = e1.clone();
                }
            }
            let (second_id, replaced2) = self.connect_with_data(
                ConnectionEndpoint::new(node_id, out_anchor),
                ConnectionEndpoint::new(original.target, original.target_anchor),
                original.kind,
                original.data.clone(),
            )?;
            if replaced2.contains(&first_id) {
                let err_port = out_anchor
                    .port_id()
                    .or_else(|| in_anchor.port_id())
                    .unwrap_or_default();
                return Err(StoreError::ConnectionRejected(
                    ConnectionRejection::CapacityExceeded(err_port),
                ));
            }
            if let Some(e2) = self.store.graph.edges.get_mut(&second_id) {
                e2.route = original.route;
                e2.waypoints = wp_second;
                e2.source_marker = original.source_marker;
                e2.target_marker = original.target_marker;
                e2.deletable = original.deletable;
                e2.reconnectable = original.reconnectable;
                e2.interaction_width = original.interaction_width;
                e2.z_index = original.z_index;
                if let Some(UndoOp::Connect { added, .. }) = self.ops.last_mut() {
                    *added = e2.clone();
                }
            }
            Ok((first_id, second_id))
        })();

        if attempt.is_err() {
            self.rollback_to(checkpoint);
        }
        attempt
    }

    /// Atomically inserts `node` with `ports` onto `edge_id` inside this transaction.
    ///
    /// Rolls back both the newly added node/ports and any partial splice on error.
    pub fn insert_node_onto_edge(
        &mut self,
        edge_id: EdgeId,
        node: Node<N>,
        ports: impl IntoIterator<Item = Port<P>>,
        in_anchor: EdgeAnchor,
        out_anchor: EdgeAnchor,
    ) -> Result<(NodeId, EdgeId, EdgeId), StoreError> {
        let checkpoint = self.ops.len();
        let attempt = (|| -> Result<(NodeId, EdgeId, EdgeId), StoreError> {
            let node_id = self.add_node_with_ports(node, ports)?;
            let (e1, e2) = self.splice_node_onto_edge(edge_id, node_id, in_anchor, out_anchor)?;
            Ok((node_id, e1, e2))
        })();
        if attempt.is_err() {
            self.rollback_to(checkpoint);
        }
        attempt
    }

    /// Atomically removes `node_id`, promotes any branch children and container members to its
    /// parent/container, and bridges compatible incoming `Flow`/`Structural` edges directly to
    /// outgoing edges of matching kind.
    ///
    /// Rolls back cleanly to its checkpoint on any unexpected error.
    pub fn dissolve_node(&mut self, node_id: NodeId) -> Result<Vec<EdgeId>, StoreError> {
        let node = self
            .store
            .graph
            .nodes
            .get(&node_id)
            .cloned()
            .ok_or(StoreError::MissingNode(node_id))?;

        let mut incoming: Vec<Edge<E>> = self
            .store
            .graph
            .edges
            .values()
            .filter(|e| e.target == node_id && e.source != node_id && e.kind != EdgeKind::Reference)
            .cloned()
            .collect();
        incoming.sort_by_key(|e| e.id);

        let mut outgoing: Vec<Edge<E>> = self
            .store
            .graph
            .edges
            .values()
            .filter(|e| e.source == node_id && e.target != node_id && e.kind != EdgeKind::Reference)
            .cloned()
            .collect();
        outgoing.sort_by_key(|e| e.id);

        let mut branch_children: Vec<(NodeId, i64, BranchSide)> = self
            .store
            .graph
            .nodes
            .values()
            .filter(|n| n.branch_parent == Some(node_id))
            .map(|n| (n.id, n.sibling_order, n.branch_side))
            .collect();
        branch_children.sort_by_key(|&(id, order, _)| (order, id));

        let mut container_members: Vec<NodeId> = self
            .store
            .graph
            .nodes
            .values()
            .filter(|n| n.container == Some(node_id))
            .map(|n| n.id)
            .collect();
        container_members.sort();

        let checkpoint = self.ops.len();
        let attempt = (|| -> Result<Vec<EdgeId>, StoreError> {
            for (child_id, sibling_order, side) in branch_children {
                self.reparent_branch(child_id, node.branch_parent, sibling_order, Some(side))?;
            }
            for member_id in container_members {
                self.set_container(member_id, node.container)?;
            }
            let _ = self.delete([node_id], std::iter::empty());

            let mut bridged = Vec::new();
            for e_out in &outgoing {
                for e_in in &incoming {
                    if e_in.kind != e_out.kind || e_in.source == e_out.target {
                        continue;
                    }
                    let src_ep = ConnectionEndpoint::new(e_in.source, e_in.source_anchor);
                    let dst_ep = ConnectionEndpoint::new(e_out.target, e_out.target_anchor);
                    match self.connect_with_data(src_ep, dst_ep, e_in.kind, e_in.data.clone()) {
                        Ok((new_eid, _)) => {
                            let _ = self.set_edge_route(new_eid, e_in.route, None);
                            bridged.push(new_eid);
                            break;
                        }
                        Err(StoreError::ConnectionRejected(_)) => continue,
                        Err(other) => return Err(other),
                    }
                }
            }
            Ok(bridged)
        })();
        if attempt.is_err() {
            self.rollback_to(checkpoint);
        }
        attempt
    }
}

impl<N: Clone, E: Clone + Default, P: Clone> GraphTransaction<'_, N, E, P> {
    pub fn connect(
        &mut self,
        a: ConnectionEndpoint,
        b: ConnectionEndpoint,
        kind: EdgeKind,
    ) -> Result<(EdgeId, Vec<EdgeId>), StoreError> {
        self.connect_with_data(a, b, kind, E::default())
    }
}

impl<N: Clone, E: Clone + Default, P: Clone> GraphStore<N, E, P> {
    /// Connects two endpoints using `E::default()`.
    pub fn connect(
        &mut self,
        a: ConnectionEndpoint,
        b: ConnectionEndpoint,
        kind: EdgeKind,
    ) -> Result<(EdgeId, Vec<EdgeId>), StoreError> {
        self.connect_with_data(a, b, kind, E::default())
    }

    /// Convenience helper for connecting two typed ports.
    pub fn connect_ports(
        &mut self,
        a: PortId,
        b: PortId,
    ) -> Result<(EdgeId, Vec<EdgeId>), StoreError> {
        let pa = self
            .graph
            .ports
            .get(&a)
            .ok_or(StoreError::MissingPort(a))?
            .node;
        let pb = self
            .graph
            .ports
            .get(&b)
            .ok_or(StoreError::MissingPort(b))?
            .node;
        self.connect(
            ConnectionEndpoint::port(pa, a),
            ConnectionEndpoint::port(pb, b),
            EdgeKind::Flow,
        )
    }

    /// Convenience helper for connecting two nodes with a floating edge (zero ports required).
    pub fn connect_nodes(
        &mut self,
        source: NodeId,
        target: NodeId,
        kind: EdgeKind,
    ) -> Result<(EdgeId, Vec<EdgeId>), StoreError> {
        self.connect(
            ConnectionEndpoint::floating(source),
            ConnectionEndpoint::floating(target),
            kind,
        )
    }

    /// Atomically applies a slice of [`GraphChange`] items as a single undo entry.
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
                    GraphChange::ResizeNode { node, sizing } => {
                        if tx.resize_node(*node, *sizing)? {
                            total.changed = true;
                        }
                    }
                    GraphChange::ReparentBranch {
                        node,
                        parent,
                        sibling_order,
                        side,
                    } => {
                        if tx.reparent_branch(*node, *parent, *sibling_order, *side)? {
                            total.changed = true;
                        }
                    }
                    GraphChange::ReorderSiblings {
                        parent,
                        ordered_nodes,
                    } => {
                        if tx.reorder_siblings(*parent, ordered_nodes.clone())? {
                            total.changed = true;
                        }
                    }
                    GraphChange::SetContainer { node, container } => {
                        if tx.set_container(*node, *container)? {
                            total.changed = true;
                        }
                    }
                    GraphChange::SetCollapsed { node, collapsed } => {
                        if tx.set_collapsed(*node, *collapsed)? {
                            total.changed = true;
                        }
                    }
                    GraphChange::SetNodesMuted { nodes, muted } => {
                        total.changed |= tx.set_nodes_muted(nodes.iter().copied(), *muted)?;
                    }
                    GraphChange::SetNodesLocked { nodes, locked } => {
                        total.changed |= tx.set_nodes_locked(nodes.iter().copied(), *locked)?;
                    }
                    GraphChange::Connect {
                        source,
                        source_anchor,
                        target,
                        target_anchor,
                        kind,
                    } => {
                        let (added, replaced) = tx.connect(
                            ConnectionEndpoint::new(*source, *source_anchor),
                            ConnectionEndpoint::new(*target, *target_anchor),
                            *kind,
                        )?;
                        total.changed = true;
                        total.added_edges.push(added);
                        total.removed_edges.extend(replaced);
                    }
                    GraphChange::Reconnect {
                        edge,
                        endpoint,
                        node,
                        anchor,
                    } => {
                        let before_len = tx.ops.len();
                        let replaced = tx.reconnect(
                            *edge,
                            *endpoint,
                            ConnectionEndpoint::new(*node, *anchor),
                        )?;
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
                    GraphChange::SpliceNodeOntoEdge {
                        edge,
                        node,
                        in_anchor,
                        out_anchor,
                    } => {
                        let (e1, e2) =
                            tx.splice_node_onto_edge(*edge, *node, *in_anchor, *out_anchor)?;
                        total.changed = true;
                        total.removed_edges.push(*edge);
                        total.added_edges.push(e1);
                        total.added_edges.push(e2);
                    }
                    GraphChange::DissolveNode { node } => {
                        let bridged = tx.dissolve_node(*node)?;
                        total.changed = true;
                        total.removed_nodes.push(*node);
                        total.added_edges.extend(bridged);
                    }
                    GraphChange::SetEdgeRoute {
                        edge,
                        route,
                        waypoints,
                    } => {
                        if tx.set_edge_route(*edge, *route, waypoints.clone())? {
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

    /// Applies a revision-checked [`ChangeBatch`], returning a structured [`ChangeApplyReport`].
    pub fn apply_change_batch(&mut self, batch: &ChangeBatch) -> ChangeApplyReport {
        if let Some(expected) = batch.base_topology_rev
            && expected != self.revisions.topology
        {
            return ChangeApplyReport::rejected(
                StoreError::StaleRevision {
                    expected,
                    actual: self.revisions.topology,
                }
                .to_string(),
            );
        }
        match self.apply_changes(&batch.changes) {
            Ok(summary) => ChangeApplyReport::ok(summary),
            Err(err) => ChangeApplyReport::rejected(err.to_string()),
        }
    }
}

impl<N: Clone, E: Clone + Default, P: Clone> GraphCommandTarget for GraphStore<N, E, P> {
    fn policy(&self) -> GraphPolicy {
        GraphStore::policy(self)
    }

    fn validate_custom_connection(
        &self,
        source: ConnectionEndpoint,
        target: ConnectionEndpoint,
        kind: EdgeKind,
    ) -> Result<(), String> {
        GraphStore::validate_custom_connection(self, source, target, kind)
    }

    fn apply_change_batch(&mut self, batch: &ChangeBatch) -> ChangeApplyReport {
        GraphStore::apply_change_batch(self, batch)
    }

    fn undo(&mut self) -> bool {
        GraphStore::undo(self)
    }

    fn redo(&mut self) -> bool {
        GraphStore::redo(self)
    }

    fn copy_selection(&mut self, nodes: &[NodeId]) -> bool {
        GraphStore::copy_to_clipboard(self, nodes.iter().copied())
    }

    fn paste_clipboard(&mut self, offset: CanvasPoint) -> Option<(Vec<NodeId>, Vec<EdgeId>)> {
        GraphStore::paste_from_clipboard(self, offset).ok()
    }

    fn duplicate_selection(
        &mut self,
        nodes: &[NodeId],
        offset: CanvasPoint,
    ) -> Option<(Vec<NodeId>, Vec<EdgeId>)> {
        GraphStore::duplicate_nodes(self, nodes.iter().copied(), offset).ok()
    }
}

#[cfg(feature = "json")]
impl<
    N: Clone + Serialize + serde::de::DeserializeOwned,
    E: Clone + Serialize + serde::de::DeserializeOwned,
    P: Clone + Serialize + serde::de::DeserializeOwned,
> GraphStore<N, E, P>
{
    pub fn to_json_pretty(&self) -> Result<String, StoreError> {
        serde_json::to_string_pretty(&self.graph).map_err(|e| StoreError::Json(e.to_string()))
    }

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
    fn source_id(&self) -> GraphId {
        self.graph.id
    }

    fn revisions(&self) -> Option<GraphRevisions> {
        Some(self.revisions)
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

fn split_waypoints_for_splice(
    waypoints: &[CanvasPoint],
    src: CanvasPoint,
    dst: CanvasPoint,
    mid: CanvasPoint,
) -> (Vec<CanvasPoint>, Vec<CanvasPoint>) {
    if waypoints.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let mut best_seg = 0_usize;
    let mut best_dist_sq = f64::INFINITY;
    let seg_count = waypoints.len() + 1;
    for seg in 0..seg_count {
        let a = if seg == 0 { src } else { waypoints[seg - 1] };
        let b = if seg == waypoints.len() {
            dst
        } else {
            waypoints[seg]
        };
        let d2 = point_to_segment_dist_sq(mid, a, b);
        if d2 < best_dist_sq {
            best_dist_sq = d2;
            best_seg = seg;
        }
    }
    (
        waypoints[..best_seg].to_vec(),
        waypoints[best_seg..].to_vec(),
    )
}

fn point_to_segment_dist_sq(p: CanvasPoint, a: CanvasPoint, b: CanvasPoint) -> f64 {
    let ax = f64::from(a.x);
    let ay = f64::from(a.y);
    let bx = f64::from(b.x);
    let by = f64::from(b.y);
    let px = f64::from(p.x);
    let py = f64::from(p.y);
    let abx = bx - ax;
    let aby = by - ay;
    let len_sq = abx * abx + aby * aby;
    let t = if len_sq <= f64::EPSILON {
        0.0
    } else {
        (((px - ax) * abx + (py - ay) * aby) / len_sq).clamp(0.0, 1.0)
    };
    let dx = px - (ax + abx * t);
    let dy = py - (ay + aby * t);
    dx * dx + dy * dy
}
