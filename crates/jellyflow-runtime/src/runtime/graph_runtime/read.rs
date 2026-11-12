use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use jellyflow_core::core::{EdgeId, Graph, NodeId, PortId};

use super::index::IncidentNodeQuery;
use super::{
    AdapterFrameNodeFacts, AdapterNodeRuntimeFacts, DocumentEpoch, EdgeIncarnationMap,
    EdgeInstanceKey, GraphIndex, GraphRevision, GraphRuntimePolicy, GraphSnapshot,
    NodeIncarnationMap, NodeLifetimeKey, PortIncarnationMap, PortInstanceKey, RuntimeProvenance,
};

/// Graph facts and indices used by snapshots, native frames and interaction queries.
///
/// Command history, mutation hooks and forward allocators belong to the standalone writer.
pub(super) struct GraphReadState {
    pub(super) provenance: RuntimeProvenance,
    pub(super) graph: Arc<Graph>,
    pub(super) revision: GraphRevision,
    pub(super) document_epoch: DocumentEpoch,
    pub(super) policy: GraphRuntimePolicy,
    pub(super) index: GraphIndex,
    pub(super) incarnations: NodeIncarnationMap,
    pub(super) edge_incarnations: EdgeIncarnationMap,
    pub(super) port_incarnations: PortIncarnationMap,
}

impl GraphReadState {
    pub(super) fn snapshot(&self) -> GraphSnapshot {
        GraphSnapshot::new(
            self.provenance,
            Arc::clone(&self.graph),
            self.revision,
            self.document_epoch,
            self.incarnations.clone(),
            self.edge_incarnations.clone(),
            self.port_incarnations.clone(),
        )
    }

    pub(super) fn node_lifetime_key(&self, node: NodeId) -> Option<NodeLifetimeKey> {
        Some(NodeLifetimeKey::new(
            self.provenance,
            node,
            self.incarnations.get(&node).copied()?,
        ))
    }

    pub(super) fn port_instance_key(&self, port: PortId) -> Option<PortInstanceKey> {
        let record = self.graph.port(&port)?;
        let node_incarnation = self.incarnations.get(&record.node).copied()?;
        let port_incarnation = self.port_incarnations.get(&port)?.incarnation();
        Some(PortInstanceKey::new(
            self.provenance,
            record.node,
            node_incarnation,
            port,
            port_incarnation,
        ))
    }

    pub(super) fn edge_instance_key(&self, edge: EdgeId) -> Option<EdgeInstanceKey> {
        let incarnation = self.edge_incarnations.get(&edge)?.incarnation();
        Some(EdgeInstanceKey::new(self.provenance, edge, incarnation))
    }

    pub(super) fn adapter_frame_node_facts(
        &self,
        nodes: &BTreeSet<NodeId>,
        port_nodes_in_render_order: &[NodeId],
        port_scan_limit: usize,
    ) -> AdapterFrameNodeFacts {
        let mut remaining_port_scan = port_scan_limit;
        let mut port_identities_examined = 0_u64;
        let mut port_budget_omitted_nodes = BTreeSet::new();
        let mut admitted_port_instances = BTreeMap::new();
        for node in port_nodes_in_render_order.iter().rev().copied() {
            let Some(record) = self.graph.node(&node) else {
                continue;
            };
            if record.ports.len() > remaining_port_scan {
                port_budget_omitted_nodes.insert(node);
                continue;
            }
            remaining_port_scan = remaining_port_scan.saturating_sub(record.ports.len());
            port_identities_examined =
                port_identities_examined.saturating_add(record.ports.len() as u64);
            let mut port_order = Vec::with_capacity(record.ports.len());
            let mut port_instances = BTreeMap::new();
            for port in &record.ports {
                if let Some(instance) = self.port_instance_key(*port) {
                    port_order.push(*port);
                    port_instances.insert(*port, instance);
                }
            }
            admitted_port_instances.insert(node, (port_order, port_instances));
        }
        let facts = nodes
            .iter()
            .filter_map(|node| {
                let lifetime = self.node_lifetime_key(*node)?;
                let incident_edges = self.index.incident_edge_snapshot(*node)?;
                let (port_order, port_instances) =
                    admitted_port_instances.remove(node).unwrap_or_default();
                Some((
                    *node,
                    AdapterNodeRuntimeFacts {
                        lifetime,
                        incident_edges,
                        port_order,
                        port_instances,
                    },
                ))
            })
            .collect();
        AdapterFrameNodeFacts {
            nodes: facts,
            port_identities_examined,
            port_budget_omitted_nodes,
        }
    }

    pub(super) fn adapter_frame_incident_routing_dependencies(
        &self,
        nodes: &BTreeSet<NodeId>,
        excluded: &BTreeSet<NodeId>,
        node_limit: usize,
        scan_limit: usize,
    ) -> IncidentNodeQuery {
        self.index
            .incident_nodes_for_nodes(&self.graph, nodes, excluded, node_limit, scan_limit)
    }
}
