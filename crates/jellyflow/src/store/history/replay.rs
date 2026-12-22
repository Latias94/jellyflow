use crate::ids::{EdgeId, NodeId, PortId};
use crate::model::{Edge, Graph};
use crate::policy::ConnectionEndpoint;
use crate::store::delta::{PayloadDelta, PayloadEq};
use rustc_hash::FxHashMap;

use super::{GraphIndex, GraphStore, UndoOp};

pub(super) enum Prepared<N, E, P> {
    NodeData(NodeId, N),
    EdgeData(EdgeId, E),
    Snapshot(Box<Graph<N, E, P>>, GraphIndex),
    Batch(Vec<Self>),
    Remove {
        nodes: Vec<NodeId>,
        ports: Vec<PortId>,
        edges: Vec<EdgeId>,
    },
    Connect {
        remove: Vec<EdgeId>,
        add: Vec<Edge<E>>,
    },
    Reconnect {
        edge: EdgeId,
        source: ConnectionEndpoint,
        target: ConnectionEndpoint,
        remove: Vec<EdgeId>,
        add: Vec<Edge<E>>,
    },
    Op(UndoOp<N, E, P>, bool),
}

impl<N, E, P> Prepared<N, E, P> {
    /// Compare only the final value of each surviving record before publishing any writes.
    pub(super) fn redo_payload_delta(
        &self,
        graph: &Graph<N, E, P>,
        eq: Option<&PayloadEq<N, E, P>>,
    ) -> PayloadDelta {
        let mut nodes = FxHashMap::default();
        let mut edges = FxHashMap::default();
        let mut ports = FxHashMap::default();
        self.collect_writes(&mut nodes, &mut edges, &mut ports);
        let mut changed = PayloadDelta::default();
        for (id, data) in nodes {
            if let Some(old) = graph.nodes.get(&id)
                && eq.is_none_or(|cmp| !(cmp.node)(&old.data, data))
            {
                changed.nodes.insert(id);
            }
        }
        for (id, data) in edges {
            if let Some(old) = graph.edges.get(&id)
                && eq.is_none_or(|cmp| !(cmp.edge)(&old.data, data))
            {
                changed.edges.insert(id);
            }
        }
        for (id, data) in ports {
            if let Some(old) = graph.ports.get(&id)
                && eq.is_none_or(|cmp| !(cmp.port)(&old.data, data))
            {
                changed.ports.insert(id);
            }
        }
        changed
    }

    fn collect_writes<'a>(
        &'a self,
        nodes: &mut FxHashMap<NodeId, &'a N>,
        edges: &mut FxHashMap<EdgeId, &'a E>,
        ports: &mut FxHashMap<PortId, &'a P>,
    ) {
        match self {
            Self::Batch(steps) => {
                for step in steps {
                    step.collect_writes(nodes, edges, ports);
                }
            }
            Self::NodeData(id, data) => {
                nodes.insert(*id, data);
            }
            Self::EdgeData(id, data) => {
                edges.insert(*id, data);
            }
            Self::Op(UndoOp::AddPort(port), _) => {
                ports.insert(port.id, &port.data);
            }
            Self::Op(
                UndoOp::AddSubgraph {
                    nodes: ns,
                    edges: es,
                    ports: ps,
                },
                _,
            ) => {
                nodes.extend(ns.iter().map(|n| (n.id, &n.data)));
                edges.extend(es.iter().map(|e| (e.id, &e.data)));
                ports.extend(ps.iter().map(|p| (p.id, &p.data)));
            }
            Self::Op(
                UndoOp::Delete {
                    nodes: ns,
                    edges: es,
                    ports: ps,
                    ..
                },
                _,
            ) => {
                for n in ns {
                    nodes.remove(&n.id);
                }
                for e in es {
                    edges.remove(&e.id);
                }
                for p in ps {
                    ports.remove(&p.id);
                }
            }
            Self::Remove {
                nodes: ns,
                edges: es,
                ports: ps,
            } => {
                for id in ns {
                    nodes.remove(id);
                }
                for id in es {
                    edges.remove(id);
                }
                for id in ps {
                    ports.remove(id);
                }
            }
            Self::Connect { remove, add } | Self::Reconnect { remove, add, .. } => {
                for id in remove {
                    edges.remove(id);
                }
                edges.extend(add.iter().map(|e| (e.id, &e.data)));
            }
            Self::Op(_, _) | Self::Snapshot(..) => {}
        }
    }
}

/// Prepare the entire sequence before writing, including clones provided by the host.
pub(super) fn prepare<N: Clone, E: Clone, P: Clone>(
    op: &UndoOp<N, E, P>,
    undo: bool,
) -> Prepared<N, E, P> {
    match op {
        UndoOp::UpdateNodeData {
            node,
            before,
            after,
        } => Prepared::NodeData(*node, if undo { before } else { after }.clone()),
        UndoOp::UpdateEdgeData {
            edge,
            before,
            after,
        } => Prepared::EdgeData(*edge, if undo { before } else { after }.clone()),
        UndoOp::Snapshot { before, after, .. } => {
            let graph = if undo { before } else { after }.clone();
            let index = GraphIndex::rebuild(&graph);
            Prepared::Snapshot(graph, index)
        }
        UndoOp::Batch { ops, .. } => Prepared::Batch(if undo {
            ops.iter().rev().map(|op| prepare(op, undo)).collect()
        } else {
            ops.iter().map(|op| prepare(op, undo)).collect()
        }),
        UndoOp::Connect { added, removed } => {
            let (remove, add) = if undo {
                (vec![added.id], removed.clone())
            } else {
                (removed.iter().map(|e| e.id).collect(), vec![added.clone()])
            };
            Prepared::Connect { remove, add }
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
            let (source, target, remove, add) = if undo {
                (
                    ConnectionEndpoint::new(*old_source, *old_source_anchor),
                    ConnectionEndpoint::new(*old_target, *old_target_anchor),
                    Vec::new(),
                    removed.clone(),
                )
            } else {
                (
                    ConnectionEndpoint::new(*new_source, *new_source_anchor),
                    ConnectionEndpoint::new(*new_target, *new_target_anchor),
                    removed.iter().map(|e| e.id).collect(),
                    Vec::new(),
                )
            };
            Prepared::Reconnect {
                edge: *edge,
                source,
                target,
                remove,
                add,
            }
        }
        UndoOp::AddSubgraph {
            nodes,
            ports,
            edges,
        } if undo => Prepared::Remove {
            nodes: nodes.iter().map(|n| n.id).collect(),
            ports: ports.iter().map(|p| p.id).collect(),
            edges: edges.iter().map(|e| e.id).collect(),
        },
        UndoOp::AddPort(port) if undo => Prepared::Remove {
            nodes: Vec::new(),
            ports: vec![port.id],
            edges: Vec::new(),
        },
        UndoOp::RemovePort { port, edges } if !undo => Prepared::Remove {
            nodes: Vec::new(),
            ports: vec![port.id],
            edges: edges.iter().map(|e| e.id).collect(),
        },
        UndoOp::RemoveEdge(edge) if !undo => Prepared::Remove {
            nodes: Vec::new(),
            ports: Vec::new(),
            edges: vec![edge.id],
        },
        _ => Prepared::Op(op.clone(), undo),
    }
}

impl<N: Clone, E: Clone, P: Clone> GraphStore<N, E, P> {
    pub(super) fn apply_prepared(&mut self, prepared: Prepared<N, E, P>) {
        match prepared {
            Prepared::NodeData(node, data) => {
                if let Some(node) = self.graph.nodes.get_mut(&node) {
                    node.data = data;
                }
            }
            Prepared::EdgeData(edge, data) => {
                if let Some(edge) = self.graph.edges.get_mut(&edge) {
                    edge.data = data;
                }
            }
            Prepared::Snapshot(graph, index) => {
                self.graph = *graph;
                self.index = index;
            }
            Prepared::Batch(steps) => {
                for step in steps {
                    self.apply_prepared(step);
                }
            }
            Prepared::Remove {
                nodes,
                ports,
                edges,
            } => {
                for edge in edges {
                    self.remove_edge_raw(edge);
                }
                for port in ports {
                    self.remove_port_raw(port);
                }
                for node in nodes {
                    self.remove_node_raw(node);
                }
            }
            Prepared::Connect { remove, add } => {
                for edge in remove {
                    self.remove_edge_raw(edge);
                }
                for edge in add {
                    self.insert_edge_raw(edge);
                }
            }
            Prepared::Reconnect {
                edge,
                source,
                target,
                remove,
                add,
            } => {
                for edge in remove {
                    self.remove_edge_raw(edge);
                }
                self.reconnect_raw(edge, source.node, source.anchor, target.node, target.anchor);
                for edge in add {
                    self.insert_edge_raw(edge);
                }
            }
            Prepared::Op(op, true) => self.replay_undo(op),
            Prepared::Op(op, false) => self.replay_redo(op),
        }
    }
}
