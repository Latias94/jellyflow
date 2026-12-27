use std::collections::BTreeSet;

use crate::ids::{EdgeId, NodeId, PortId};

use super::{EdgeAnchor, EdgeLabel, Graph, valid_origin};

impl<N, E, P> Graph<N, E, P> {
    /// Validates structural, hierarchical, and numeric integrity of the graph.
    pub fn validate(&self) -> Result<(), Vec<GraphValidationError>> {
        let mut errors = Vec::new();
        let branch_cycles =
            cyclic_paths(self.nodes.iter().map(|(&id, n)| (id, n.hierarchy_parent())));
        let container_cycles = cyclic_paths(self.nodes.iter().map(|(&id, n)| (id, n.container)));

        for (&id, node) in &self.nodes {
            if node.id != id {
                errors.push(GraphValidationError::NodeIdMismatch {
                    key: id,
                    embedded: node.id,
                });
            }
            if !node.pos.is_finite() || !node.branch_offset.is_finite() {
                errors.push(GraphValidationError::NonFiniteNodePosition(id));
            }
            if !node.sizing.is_valid()
                || (node.pos.is_finite()
                    && valid_origin(node.origin)
                    && !node.sizing.fits_at(node.pos, node.origin))
            {
                errors.push(GraphValidationError::InvalidNodeSize(id));
            }
            if !valid_origin(node.origin) {
                errors.push(GraphValidationError::InvalidNodeOrigin(id));
            }
            if !node.extent.is_valid() {
                errors.push(GraphValidationError::InvalidNodeExtent(id));
            }
            if node.branch_connector.is_some_and(|style| !style.is_valid()) {
                errors.push(GraphValidationError::InvalidBranchConnector(id));
            }
            if let Some(summary) = &node.branch_summary
                && (node.branch_parent.is_some() || !summary.valid_range(id, self))
            {
                errors.push(GraphValidationError::InvalidBranchSummary(id));
            }
            if let Some(parent) = node.hierarchy_parent() {
                if parent == id {
                    errors.push(GraphValidationError::BranchCycle(id));
                } else if !self.nodes.contains_key(&parent) {
                    errors.push(GraphValidationError::MissingBranchParent { node: id, parent });
                } else if branch_cycles.contains(&id) {
                    errors.push(GraphValidationError::BranchCycle(id));
                }
            }
            if let Some(container) = node.container {
                if container == id {
                    errors.push(GraphValidationError::ContainerCycle(id));
                } else if !self.nodes.contains_key(&container) {
                    errors.push(GraphValidationError::MissingContainer {
                        node: id,
                        container,
                    });
                } else if container_cycles.contains(&id) {
                    errors.push(GraphValidationError::ContainerCycle(id));
                }
            }
        }

        let mut seen_port_keys: BTreeSet<(NodeId, &str)> = BTreeSet::new();
        for (&id, port) in &self.ports {
            if port.id != id {
                errors.push(GraphValidationError::PortIdMismatch {
                    key: id,
                    embedded: port.id,
                });
            }
            if !self.nodes.contains_key(&port.node) {
                errors.push(GraphValidationError::MissingPortOwner {
                    port: id,
                    node: port.node,
                });
            }
            if !port.valid_fallback_ratio() {
                errors.push(GraphValidationError::InvalidPortFallbackRatio(id));
            }
            if port.key.trim().is_empty() {
                errors.push(GraphValidationError::EmptyPortKey(id));
            } else if !seen_port_keys.insert((port.node, port.key.as_str())) {
                errors.push(GraphValidationError::DuplicatePortKey {
                    node: port.node,
                    key: port.key.clone(),
                });
            }
        }

        for (&id, edge) in &self.edges {
            if edge.id != id {
                errors.push(GraphValidationError::EdgeIdMismatch {
                    key: id,
                    embedded: edge.id,
                });
            }
            if !self.nodes.contains_key(&edge.source) {
                errors.push(GraphValidationError::MissingEdgeSourceNode {
                    edge: id,
                    node: edge.source,
                });
            }
            if !self.nodes.contains_key(&edge.target) {
                errors.push(GraphValidationError::MissingEdgeTargetNode {
                    edge: id,
                    node: edge.target,
                });
            }
            if !edge.source_anchor.is_valid() || !edge.target_anchor.is_valid() {
                errors.push(GraphValidationError::InvalidEdgeAnchor(id));
            }
            if let EdgeAnchor::Port(pid) = edge.source_anchor {
                match self.ports.get(&pid) {
                    None => errors.push(GraphValidationError::MissingEdgeSourcePort {
                        edge: id,
                        port: pid,
                    }),
                    Some(p) if p.node != edge.source => {
                        errors.push(GraphValidationError::EdgePortOwnerMismatch {
                            edge: id,
                            port: pid,
                            expected_node: edge.source,
                            actual_node: p.node,
                        });
                    }
                    Some(_) => {}
                }
            }
            if let EdgeAnchor::Port(pid) = edge.target_anchor {
                match self.ports.get(&pid) {
                    None => errors.push(GraphValidationError::MissingEdgeTargetPort {
                        edge: id,
                        port: pid,
                    }),
                    Some(p) if p.node != edge.target => {
                        errors.push(GraphValidationError::EdgePortOwnerMismatch {
                            edge: id,
                            port: pid,
                            expected_node: edge.target,
                            actual_node: p.node,
                        });
                    }
                    Some(_) => {}
                }
            }
            if let Some(width) = edge.interaction_width
                && (!width.is_finite() || width <= 0.0)
            {
                errors.push(GraphValidationError::InvalidEdgeInteractionWidth(id));
            }
            if !edge.route.is_valid() || edge.waypoints.iter().any(|p| !p.is_finite()) {
                errors.push(GraphValidationError::InvalidEdgeRoute(id));
            }
            if !edge.label_placement.is_valid()
                || !edge.extra_labels.iter().all(EdgeLabel::is_valid)
            {
                errors.push(GraphValidationError::InvalidEdgeLabelPlacement(id));
            }
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }
}

// Absent marks are unvisited. Propagate a cycle to every path leading into it,
// preserving the per-start diagnostics of independent ancestor walks.
fn cyclic_paths(
    parents: impl Iterator<Item = (NodeId, Option<NodeId>)>,
) -> rustc_hash::FxHashSet<NodeId> {
    use rustc_hash::{FxHashMap, FxHashSet};
    let parents: FxHashMap<_, _> = parents.collect();
    enum Mark {
        Visiting,
        Done,
    }
    let mut marks = FxHashMap::default();
    let mut path = Vec::new();
    let mut cyclic = FxHashSet::default();
    for &start in parents.keys() {
        let mut current = Some(start);
        while let Some(id) = current {
            if let Some(mark) = marks.get(&id) {
                if matches!(mark, Mark::Visiting) || cyclic.contains(&id) {
                    cyclic.extend(path.iter().copied());
                }
                break;
            }
            marks.insert(id, Mark::Visiting);
            path.push(id);
            current = parents.get(&id).copied().flatten();
        }
        for id in path.drain(..) {
            marks.insert(id, Mark::Done);
        }
    }
    cyclic
}

/// Structural or numeric integrity error reported by [`Graph::validate`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum GraphValidationError {
    #[error("node map key {key} does not match embedded node id {embedded}")]
    NodeIdMismatch { key: NodeId, embedded: NodeId },
    #[error("node {0} has non-finite position")]
    NonFiniteNodePosition(NodeId),
    #[error("node {0} has invalid sizing constraint")]
    InvalidNodeSize(NodeId),
    #[error("node {0} has invalid origin outside [0.0, 1.0]")]
    InvalidNodeOrigin(NodeId),
    #[error("node {0} has invalid extent constraint")]
    InvalidNodeExtent(NodeId),
    #[error("node {node} references missing branch parent {parent}")]
    MissingBranchParent { node: NodeId, parent: NodeId },
    #[error("invalid summary on node {0}")]
    InvalidBranchSummary(NodeId),
    #[error("invalid branch connector on node {0}")]
    InvalidBranchConnector(NodeId),
    #[error("node {0} participates in a hierarchy cycle")]
    BranchCycle(NodeId),
    #[error("node {node} references missing container {container}")]
    MissingContainer { node: NodeId, container: NodeId },
    #[error("node {0} participates in a container cycle")]
    ContainerCycle(NodeId),
    #[error("port map key {key} does not match embedded port id {embedded}")]
    PortIdMismatch { key: PortId, embedded: PortId },
    #[error("port {port} references missing owner node {node}")]
    MissingPortOwner { port: PortId, node: NodeId },
    #[error("port {0} has an empty key")]
    EmptyPortKey(PortId),
    #[error("port {0} fallback ratio must be finite and within [0, 1]")]
    InvalidPortFallbackRatio(PortId),
    #[error("node {node} has duplicate port key {key:?}")]
    DuplicatePortKey { node: NodeId, key: String },
    #[error("edge map key {key} does not match embedded edge id {embedded}")]
    EdgeIdMismatch { key: EdgeId, embedded: EdgeId },
    #[error("edge {edge} references missing source node {node}")]
    MissingEdgeSourceNode { edge: EdgeId, node: NodeId },
    #[error("edge {edge} references missing target node {node}")]
    MissingEdgeTargetNode { edge: EdgeId, node: NodeId },
    #[error("edge {edge} references missing source port {port}")]
    MissingEdgeSourcePort { edge: EdgeId, port: PortId },
    #[error("edge {edge} references missing target port {port}")]
    MissingEdgeTargetPort { edge: EdgeId, port: PortId },
    #[error(
        "edge {edge} port {port} belongs to node {actual_node} instead of expected node {expected_node}"
    )]
    EdgePortOwnerMismatch {
        edge: EdgeId,
        port: PortId,
        expected_node: NodeId,
        actual_node: NodeId,
    },
    #[error("edge {0} has invalid anchor parameters")]
    InvalidEdgeAnchor(EdgeId),
    #[error("edge {0} has invalid interaction width")]
    InvalidEdgeInteractionWidth(EdgeId),
    #[error("edge {0} has invalid route or waypoint parameters")]
    InvalidEdgeRoute(EdgeId),
    #[error("edge {0} has invalid label placement")]
    InvalidEdgeLabelPlacement(EdgeId),
}
