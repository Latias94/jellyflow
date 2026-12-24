use rustc_hash::FxHashSet;
use serde::{Deserialize, Serialize};

use crate::ids::{EdgeId, NodeId, PortId};
use crate::model::{
    EdgeAnchor, EdgeEndpoint, EdgeKind, EdgeReconnectable, PortCapacity, PortDirection,
};
use crate::store::{EdgeFacts, GraphSource, NodeFacts};

/// Connection directionality rules when connecting typed [`EdgeAnchor::Port`] handles.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionMode {
    /// Port-to-port connections must go from an `Out` port to an `In` port (reversed pairs are normalized).
    #[default]
    Strict,
    /// Any two distinct ports may connect regardless of direction.
    Loose,
}

/// Authoritative fallback policy for connection validation and interaction affordances.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct GraphPolicy {
    /// Global user editing restriction, independent of per-node and per-edge capabilities.
    #[serde(default)]
    pub read_only: bool,
    pub connection_mode: ConnectionMode,
    pub allow_cycles: bool,
    /// When `false` (default), `EdgeKind::Reference` cross-links bypass DAG cycle rejection so
    /// mindmaps and DAGs can still carry arbitrary conceptual reference webs.
    pub enforce_cycles_on_reference: bool,
    pub allow_self_loops: bool,
    pub allow_duplicate_node_edges: bool,
    pub replace_on_single_capacity: bool,
    pub default_draggable: bool,
    pub default_selectable: bool,
    pub default_deletable: bool,
    pub default_resizable: bool,
    pub default_reconnectable: EdgeReconnectable,
    /// Fallback controlling whether bendable edges expose midpoint bend handles and drag/reset interactions.
    #[serde(default = "default_true")]
    pub default_bendable: bool,
    #[serde(default = "default_true")]
    pub default_label_draggable: bool,
}

const fn default_true() -> bool {
    true
}

impl Default for GraphPolicy {
    fn default() -> Self {
        Self::editable_default()
    }
}

impl GraphPolicy {
    const fn editable_default() -> Self {
        Self {
            read_only: false,
            connection_mode: ConnectionMode::Strict,
            allow_cycles: true,
            enforce_cycles_on_reference: false,
            allow_self_loops: false,
            allow_duplicate_node_edges: true,
            replace_on_single_capacity: true,
            default_draggable: true,
            default_selectable: true,
            default_deletable: true,
            default_resizable: false,
            default_reconnectable: EdgeReconnectable::Both,
            default_bendable: true,
            default_label_draggable: true,
        }
    }

    /// Strict acyclic port-graph policy ideal for Shader Graphs, Blueprints, and AI DAGs
    /// (`allow_cycles = false`, `allow_self_loops = false`, `replace_on_single_capacity = true`).
    #[must_use]
    pub const fn dag() -> Self {
        Self::editable_default().with_cycles(false)
    }

    /// Read-only inspection policy allowing selection and navigation.
    #[must_use]
    pub const fn read_only() -> Self {
        Self {
            read_only: true,
            replace_on_single_capacity: false,
            default_draggable: false,
            default_deletable: false,
            default_reconnectable: EdgeReconnectable::None,
            default_bendable: false,
            default_label_draggable: false,
            ..Self::editable_default()
        }
    }

    #[must_use]
    pub const fn is_read_only(&self) -> bool {
        self.read_only
    }

    #[must_use]
    pub const fn with_read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }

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
    pub const fn with_resizable(mut self, resizable: bool) -> Self {
        self.default_resizable = resizable;
        self
    }

    #[must_use]
    pub const fn with_self_loops(mut self, allow_self_loops: bool) -> Self {
        self.allow_self_loops = allow_self_loops;
        self
    }

    #[must_use]
    pub const fn with_replace_on_single_capacity(mut self, replace: bool) -> Self {
        self.replace_on_single_capacity = replace;
        self
    }

    #[must_use]
    pub const fn with_duplicate_node_edges(mut self, allow: bool) -> Self {
        self.allow_duplicate_node_edges = allow;
        self
    }

    #[must_use]
    pub const fn with_reconnectable(mut self, reconnectable: EdgeReconnectable) -> Self {
        self.default_reconnectable = reconnectable;
        self
    }

    #[must_use]
    pub const fn with_bendable(mut self, bendable: bool) -> Self {
        self.default_bendable = bendable;
        self
    }

    #[must_use]
    pub const fn with_label_draggable(mut self, draggable: bool) -> Self {
        self.default_label_draggable = draggable;
        self
    }

    #[must_use]
    pub const fn with_draggable(mut self, draggable: bool) -> Self {
        self.default_draggable = draggable;
        self
    }

    #[must_use]
    pub const fn with_selectable(mut self, selectable: bool) -> Self {
        self.default_selectable = selectable;
        self
    }

    #[must_use]
    pub const fn with_deletable(mut self, deletable: bool) -> Self {
        self.default_deletable = deletable;
        self
    }

    #[must_use]
    pub fn node_draggable(&self, node: &NodeFacts<'_>) -> bool {
        !self.is_read_only()
            && !node.locked
            && !node.hidden
            && node.draggable.unwrap_or(self.default_draggable)
    }

    #[must_use]
    pub fn node_selectable(&self, node: &NodeFacts<'_>) -> bool {
        !node.hidden && node.selectable.unwrap_or(self.default_selectable)
    }

    #[must_use]
    pub fn node_deletable(&self, node: &NodeFacts<'_>) -> bool {
        !self.is_read_only() && !node.hidden && node.deletable.unwrap_or(self.default_deletable)
    }

    #[must_use]
    pub fn node_resizable(&self, node: &NodeFacts<'_>) -> bool {
        !self.is_read_only()
            && !node.locked
            && !node.hidden
            && node.resizable.unwrap_or(self.default_resizable)
    }

    #[must_use]
    pub fn edge_selectable(&self, edge: &EdgeFacts<'_>) -> bool {
        !edge.hidden && edge.selectable.unwrap_or(self.default_selectable)
    }

    #[must_use]
    pub fn edge_deletable(&self, edge: &EdgeFacts<'_>) -> bool {
        !self.is_read_only() && !edge.hidden && edge.deletable.unwrap_or(self.default_deletable)
    }

    #[must_use]
    pub fn edge_reconnectable(&self, edge: &EdgeFacts<'_>, endpoint: EdgeEndpoint) -> bool {
        !self.is_read_only()
            && !edge.hidden
            && edge
                .reconnectable
                .unwrap_or(self.default_reconnectable)
                .allows(endpoint)
    }

    #[must_use]
    pub fn edge_bendable(&self, edge: &EdgeFacts<'_>) -> bool {
        !self.is_read_only() && !edge.hidden && edge.bendable.unwrap_or(self.default_bendable)
    }

    #[must_use]
    pub fn edge_label_draggable(&self, edge: &EdgeFacts<'_>) -> bool {
        !self.is_read_only() && !edge.hidden && self.default_label_draggable
    }
}

/// One node-and-anchor endpoint for a candidate connection.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ConnectionEndpoint {
    pub node: NodeId,
    pub anchor: EdgeAnchor,
}

impl ConnectionEndpoint {
    #[must_use]
    pub const fn new(node: NodeId, anchor: EdgeAnchor) -> Self {
        Self { node, anchor }
    }

    #[must_use]
    pub const fn port(node: NodeId, port: PortId) -> Self {
        Self {
            node,
            anchor: EdgeAnchor::Port(port),
        }
    }

    #[must_use]
    pub fn floating(node: NodeId) -> Self {
        Self {
            node,
            anchor: EdgeAnchor::default(),
        }
    }
}

/// Structured reason a candidate connection was rejected.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ConnectionRejection {
    #[error("document is read-only")]
    ReadOnly,
    #[error("missing node {0}")]
    MissingNode(NodeId),
    #[error("missing port {0}")]
    MissingPort(PortId),
    #[error("port {port} does not belong to node {node}")]
    PortOwnerMismatch { node: NodeId, port: PortId },
    #[error("invalid anchor parameters")]
    InvalidAnchor,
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

/// Result of evaluating a candidate connection between two endpoints.
#[derive(Debug, Clone, PartialEq)]
pub enum ConnectionDecision {
    Allowed {
        source: ConnectionEndpoint,
        target: ConnectionEndpoint,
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

/// Optional application connection validator callback `(source, target, kind) -> Result<(), reason>`.
pub type ConnectionValidator<'a> =
    &'a dyn Fn(ConnectionEndpoint, ConnectionEndpoint, EdgeKind) -> Result<(), String>;

/// Synchronously evaluates whether connecting `a` and `b` is allowed under `policy` and an optional
/// custom validator. For port-to-port connections in `Strict` mode, `(In, Out)` pairs are
/// automatically normalized to `(Out, In)`.
#[must_use]
pub fn evaluate_connection<S: GraphSource + ?Sized>(
    source: &S,
    policy: &GraphPolicy,
    a: ConnectionEndpoint,
    b: ConnectionEndpoint,
    kind: EdgeKind,
    ignoring_edge: Option<EdgeId>,
    custom_validator: Option<ConnectionValidator<'_>>,
) -> ConnectionDecision {
    evaluate_connection_with_cycle_check(
        source,
        policy,
        a,
        b,
        kind,
        ignoring_edge,
        custom_validator,
        |from_node, to_node, replaced_edges| {
            creates_cycle(
                source,
                policy,
                from_node,
                to_node,
                ignoring_edge,
                replaced_edges,
            )
        },
    )
}

/// Convenience helper for typed port-to-port connection evaluation.
#[must_use]
pub fn evaluate_port_connection<S: GraphSource + ?Sized>(
    source: &S,
    policy: &GraphPolicy,
    a: PortId,
    b: PortId,
    ignoring_edge: Option<EdgeId>,
    custom_validator: Option<ConnectionValidator<'_>>,
) -> ConnectionDecision {
    if policy.is_read_only() {
        return ConnectionDecision::Rejected(ConnectionRejection::ReadOnly);
    }
    let Some(pa) = source.port(a) else {
        return ConnectionDecision::Rejected(ConnectionRejection::MissingPort(a));
    };
    let Some(pb) = source.port(b) else {
        return ConnectionDecision::Rejected(ConnectionRejection::MissingPort(b));
    };
    evaluate_connection(
        source,
        policy,
        ConnectionEndpoint::port(pa.node, a),
        ConnectionEndpoint::port(pb.node, b),
        EdgeKind::Flow,
        ignoring_edge,
        custom_validator,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn evaluate_connection_with_cycle_check<S: GraphSource + ?Sized>(
    source: &S,
    policy: &GraphPolicy,
    a: ConnectionEndpoint,
    b: ConnectionEndpoint,
    kind: EdgeKind,
    ignoring_edge: Option<EdgeId>,
    custom_validator: Option<ConnectionValidator<'_>>,
    cycle_check: impl FnOnce(NodeId, NodeId, &FxHashSet<EdgeId>) -> bool,
) -> ConnectionDecision {
    if policy.is_read_only() {
        return ConnectionDecision::Rejected(ConnectionRejection::ReadOnly);
    }
    if source.node(a.node).is_none() {
        return ConnectionDecision::Rejected(ConnectionRejection::MissingNode(a.node));
    }
    if source.node(b.node).is_none() {
        return ConnectionDecision::Rejected(ConnectionRejection::MissingNode(b.node));
    }
    if !a.anchor.is_valid() || !b.anchor.is_valid() {
        return ConnectionDecision::Rejected(ConnectionRejection::InvalidAnchor);
    }

    let port_a = match a.anchor {
        EdgeAnchor::Port(pid) => match source.port(pid) {
            None => return ConnectionDecision::Rejected(ConnectionRejection::MissingPort(pid)),
            Some(p) if p.node != a.node => {
                return ConnectionDecision::Rejected(ConnectionRejection::PortOwnerMismatch {
                    node: a.node,
                    port: pid,
                });
            }
            Some(p) => Some(p),
        },
        _ => None,
    };
    let port_b = match b.anchor {
        EdgeAnchor::Port(pid) => match source.port(pid) {
            None => return ConnectionDecision::Rejected(ConnectionRejection::MissingPort(pid)),
            Some(p) if p.node != b.node => {
                return ConnectionDecision::Rejected(ConnectionRejection::PortOwnerMismatch {
                    node: b.node,
                    port: pid,
                });
            }
            Some(p) => Some(p),
        },
        _ => None,
    };

    if let (Some(pa), Some(pb)) = (&port_a, &port_b)
        && pa.id == pb.id
    {
        return ConnectionDecision::Rejected(ConnectionRejection::SamePort);
    }

    let (from_ep, to_ep, from_port, to_port) = match (port_a, port_b) {
        (Some(pa), Some(pb)) => match policy.connection_mode {
            ConnectionMode::Strict => match (pa.direction, pb.direction) {
                (PortDirection::Out, PortDirection::In) => (a, b, Some(pa), Some(pb)),
                (PortDirection::In, PortDirection::Out) => (b, a, Some(pb), Some(pa)),
                _ => {
                    return ConnectionDecision::Rejected(
                        ConnectionRejection::IncompatibleDirection,
                    );
                }
            },
            ConnectionMode::Loose => (a, b, Some(pa), Some(pb)),
        },
        (pa, pb) => (a, b, pa, pb),
    };

    if !policy.allow_self_loops && from_ep.node == to_ep.node {
        return ConnectionDecision::Rejected(ConnectionRejection::SelfLoop(from_ep.node));
    }

    // Duplicate check: exact duplicate port pairs are always rejected; duplicate non-port edges
    // between the same nodes are governed by `policy.allow_duplicate_node_edges`.
    let mut duplicate = false;
    match (from_ep.anchor.port_id(), to_ep.anchor.port_id()) {
        (Some(fp), Some(tp)) => {
            source.for_each_port_edge(fp, &mut |edge_id| {
                if duplicate || Some(edge_id) == ignoring_edge {
                    return;
                }
                if let Some(edge) = source.edge(edge_id)
                    && edge.source_anchor == EdgeAnchor::Port(fp)
                    && edge.target_anchor == EdgeAnchor::Port(tp)
                {
                    duplicate = true;
                }
            });
        }
        _ if !policy.allow_duplicate_node_edges => {
            source.for_each_node_edge(from_ep.node, &mut |edge_id| {
                if duplicate || Some(edge_id) == ignoring_edge {
                    return;
                }
                if let Some(edge) = source.edge(edge_id)
                    && edge.source == from_ep.node
                    && edge.target == to_ep.node
                    && edge.kind == kind
                {
                    duplicate = true;
                }
            });
        }
        _ => {}
    }
    if duplicate {
        return ConnectionDecision::Rejected(ConnectionRejection::DuplicateConnection);
    }

    let mut replaced_edges = FxHashSet::default();
    for port in [from_port, to_port].into_iter().flatten() {
        if port.capacity == PortCapacity::Single {
            let mut existing = Vec::new();
            source.for_each_port_edge(port.id, &mut |edge_id| {
                if Some(edge_id) != ignoring_edge {
                    existing.push(edge_id);
                }
            });
            if !existing.is_empty() {
                if policy.replace_on_single_capacity
                    && existing.iter().all(|&id| {
                        source
                            .edge(id)
                            .is_some_and(|edge| policy.edge_deletable(&edge))
                    })
                {
                    replaced_edges.extend(existing);
                } else {
                    return ConnectionDecision::Rejected(ConnectionRejection::CapacityExceeded(
                        port.id,
                    ));
                }
            }
        }
    }

    if edge_participates_in_cycle_check(kind, policy)
        && cycle_check(from_ep.node, to_ep.node, &replaced_edges)
    {
        return ConnectionDecision::Rejected(ConnectionRejection::CycleDetected);
    }

    if let Some(validator) = custom_validator
        && let Err(reason) = validator(from_ep, to_ep, kind)
    {
        return ConnectionDecision::Rejected(ConnectionRejection::Custom(reason));
    }

    let mut replaced: Vec<EdgeId> = replaced_edges.into_iter().collect();
    replaced.sort_unstable();
    ConnectionDecision::Allowed {
        source: from_ep,
        target: to_ep,
        replaced_edges: replaced,
    }
}

pub(crate) fn edge_participates_in_cycle_check(kind: EdgeKind, policy: &GraphPolicy) -> bool {
    !policy.allow_cycles && (kind != EdgeKind::Reference || policy.enforce_cycles_on_reference)
}

pub(crate) fn creates_cycle<S: GraphSource + ?Sized>(
    source: &S,
    policy: &GraphPolicy,
    from_node: NodeId,
    to_node: NodeId,
    ignoring_edge: Option<EdgeId>,
    replaced_edges: &FxHashSet<EdgeId>,
) -> bool {
    if from_node == to_node {
        return true;
    }
    let mut visited = FxHashSet::default();
    visited.insert(to_node);
    let mut stack = vec![to_node];
    while let Some(current) = stack.pop() {
        let mut found_cycle = false;
        source.for_each_node_edge(current, &mut |edge_id| {
            if found_cycle || Some(edge_id) == ignoring_edge || replaced_edges.contains(&edge_id) {
                return;
            }
            let Some(edge) = source.edge(edge_id) else {
                return;
            };
            if edge.source == current && edge_participates_in_cycle_check(edge.kind, policy) {
                if edge.target == from_node {
                    found_cycle = true;
                } else if visited.insert(edge.target) {
                    stack.push(edge.target);
                }
            }
        });
        if found_cycle {
            return true;
        }
    }
    false
}
