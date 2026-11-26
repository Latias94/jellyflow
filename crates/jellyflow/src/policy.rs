use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::ids::{EdgeId, NodeId, PortId};
use crate::model::{EdgeEndpoint, EdgeReconnectable, PortCapacity, PortDirection};
use crate::store::{EdgeFacts, GraphSource, NodeFacts};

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
    pub default_resizable: bool,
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
            default_resizable: false,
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
    pub const fn with_resizable(mut self, resizable: bool) -> Self {
        self.default_resizable = resizable;
        self
    }

    #[must_use]
    pub fn node_draggable(&self, node: &NodeFacts<'_>) -> bool {
        !node.hidden && node.draggable.unwrap_or(self.default_draggable)
    }

    #[must_use]
    pub fn node_selectable(&self, node: &NodeFacts<'_>) -> bool {
        !node.hidden && node.selectable.unwrap_or(self.default_selectable)
    }

    #[must_use]
    pub fn node_deletable(&self, node: &NodeFacts<'_>) -> bool {
        !node.hidden && node.deletable.unwrap_or(self.default_deletable)
    }

    #[must_use]
    pub fn node_resizable(&self, node: &NodeFacts<'_>) -> bool {
        !node.hidden && node.resizable.unwrap_or(self.default_resizable)
    }

    #[must_use]
    pub fn edge_selectable(&self, edge: &EdgeFacts<'_>) -> bool {
        !edge.hidden && edge.selectable.unwrap_or(self.default_selectable)
    }

    #[must_use]
    pub fn edge_deletable(&self, edge: &EdgeFacts<'_>) -> bool {
        !edge.hidden && edge.deletable.unwrap_or(self.default_deletable)
    }

    #[must_use]
    pub fn edge_reconnectable(&self, edge: &EdgeFacts<'_>, endpoint: EdgeEndpoint) -> bool {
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
pub fn evaluate_connection<S: GraphSource + ?Sized>(
    source: &S,
    policy: &GraphPolicy,
    a: PortId,
    b: PortId,
    ignoring_edge: Option<EdgeId>,
    custom_validator: Option<ConnectionValidator<'_>>,
) -> ConnectionDecision {
    evaluate_connection_with_cycle_check(
        source,
        policy,
        a,
        b,
        ignoring_edge,
        custom_validator,
        |from_node, to_node, replaced_edges| {
            creates_cycle(source, from_node, to_node, ignoring_edge, replaced_edges)
        },
    )
}

pub(crate) fn evaluate_connection_with_cycle_check<S: GraphSource + ?Sized>(
    source: &S,
    policy: &GraphPolicy,
    a: PortId,
    b: PortId,
    ignoring_edge: Option<EdgeId>,
    custom_validator: Option<ConnectionValidator<'_>>,
    cycle_check: impl FnOnce(NodeId, NodeId, &BTreeSet<EdgeId>) -> bool,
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
        if duplicate || Some(edge_id) == ignoring_edge {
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
    for port in [&from, &to] {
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

    if !policy.allow_cycles && cycle_check(from.node, to.node, &replaced_edges) {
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

pub(crate) fn creates_cycle<S: GraphSource + ?Sized>(
    source: &S,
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
