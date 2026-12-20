use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::ids::{EdgeId, GraphId, NodeId, PortId};

use super::{Edge, Node, Port};

/// Portable, serializable node-graph and spatial-knowledge document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(bound(
    serialize = "N: Serialize, E: Serialize, P: Serialize",
    deserialize = "N: Deserialize<'de>, E: Deserialize<'de>, P: Deserialize<'de>"
))]
pub struct Graph<N = (), E = (), P = ()> {
    pub id: GraphId,
    pub nodes: BTreeMap<NodeId, Node<N>>,
    #[serde(default = "BTreeMap::new")]
    pub ports: BTreeMap<PortId, Port<P>>,
    pub edges: BTreeMap<EdgeId, Edge<E>>,
}

impl<N, E, P> Default for Graph<N, E, P> {
    fn default() -> Self {
        Self::new()
    }
}

impl<N, E, P> Graph<N, E, P> {
    #[must_use]
    pub fn new() -> Self {
        Self::with_id(GraphId::new())
    }

    #[must_use]
    pub fn with_id(id: GraphId) -> Self {
        Self {
            id,
            nodes: BTreeMap::new(),
            ports: BTreeMap::new(),
            edges: BTreeMap::new(),
        }
    }

    /// Inserts or replaces a node and returns its ID.
    pub fn add_node(&mut self, node: Node<N>) -> NodeId {
        let id = node.id;
        self.nodes.insert(id, node);
        id
    }

    /// Inserts or replaces a port and returns its ID.
    pub fn add_port(&mut self, port: Port<P>) -> PortId {
        let id = port.id;
        self.ports.insert(id, port);
        id
    }

    /// Inserts or replaces an edge and returns its ID.
    pub fn add_edge(&mut self, edge: Edge<E>) -> EdgeId {
        let id = edge.id;
        self.edges.insert(id, edge);
        id
    }

    /// Removes a node along with its ports and incident edges, and clears any child pointers
    /// referencing it (`branch_parent` / `container`).
    pub fn remove_node(&mut self, id: NodeId) -> Option<Node<N>> {
        let removed = self.nodes.remove(&id)?;
        for node in self.nodes.values_mut() {
            if let Some(summary) = &mut node.branch_summary {
                summary.targets.retain(|&target| target != id);
                if summary.parent == id || summary.targets.is_empty() {
                    node.branch_summary = None;
                }
            }
            if node.branch_parent == Some(id) {
                node.branch_parent = removed.branch_parent;
            }
            if node.container == Some(id) {
                node.container = removed.container;
            }
        }
        if let Some(parent) = removed.branch_parent {
            let invalid: Vec<_> = self
                .nodes
                .values()
                .filter_map(|node| {
                    let summary = node.branch_summary.as_ref()?;
                    (summary.parent == parent && !summary.valid_range(node.id, self))
                        .then_some(node.id)
                })
                .collect();
            for owner in invalid {
                self.nodes.get_mut(&owner).unwrap().branch_summary = None;
            }
        }
        let port_ids: BTreeSet<PortId> = self
            .ports
            .values()
            .filter(|port| port.node == id)
            .map(|port| port.id)
            .collect();
        self.ports.retain(|pid, _| !port_ids.contains(pid));
        self.edges.retain(|_, edge| {
            edge.source != id
                && edge.target != id
                && !edge
                    .source_anchor
                    .port_id()
                    .is_some_and(|p| port_ids.contains(&p))
                && !edge
                    .target_anchor
                    .port_id()
                    .is_some_and(|p| port_ids.contains(&p))
        });
        Some(removed)
    }

    /// Removes a port and any edges anchored to it.
    pub fn remove_port(&mut self, id: PortId) -> Option<Port<P>> {
        let removed = self.ports.remove(&id)?;
        self.edges.retain(|_, edge| {
            edge.source_anchor.port_id() != Some(id) && edge.target_anchor.port_id() != Some(id)
        });
        Some(removed)
    }

    /// Removes a single edge.
    pub fn remove_edge(&mut self, id: EdgeId) -> Option<Edge<E>> {
        self.edges.remove(&id)
    }

    /// Iterates all ports owned by a node.
    pub fn node_ports(&self, node: NodeId) -> impl Iterator<Item = &Port<P>> {
        self.ports.values().filter(move |port| port.node == node)
    }

    /// Looks up a node's port by its node-local string key.
    #[must_use]
    pub fn find_port(&self, node: NodeId, key: &str) -> Option<&Port<P>> {
        self.ports
            .values()
            .find(|port| port.node == node && port.key == key)
    }
}
