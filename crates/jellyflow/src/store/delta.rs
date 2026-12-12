use std::borrow::Cow;
use std::collections::BTreeMap;

use crate::ids::{EdgeId, NodeId};
use crate::model::Graph;

use super::history::UndoOp;
use super::source::{edge_to_facts, node_to_facts};
use super::{EdgeFacts, GraphDelta, GraphSource, NodeFacts};

impl GraphDelta {
    /// Reconstructs the original facts of touched records by walking the transaction backwards.
    /// No payload comparisons or traversal of untouched records are needed for command batches.
    pub(super) fn from_undo_ops<N, E, P>(
        graph: &Graph<N, E, P>,
        ops: &[UndoOp<N, E, P>],
    ) -> Option<Self> {
        let mut before = BeforeChanges {
            graph,
            nodes: BTreeMap::new(),
            edges: BTreeMap::new(),
        };
        for op in ops.iter().rev() {
            if !before.rewind(op) {
                return None;
            }
        }
        Some(before.into_delta())
    }
}

struct BeforeChanges<'a, N, E, P> {
    graph: &'a Graph<N, E, P>,
    nodes: BTreeMap<NodeId, Option<NodeFacts<'a>>>,
    edges: BTreeMap<EdgeId, Option<EdgeFacts<'a>>>,
}

impl<'a, N, E, P> BeforeChanges<'a, N, E, P> {
    fn node(&mut self, id: NodeId) -> Option<&mut NodeFacts<'a>> {
        let graph = self.graph;
        self.nodes
            .entry(id)
            .or_insert_with(|| graph.node(id))
            .as_mut()
    }

    fn edge(&mut self, id: EdgeId) -> Option<&mut EdgeFacts<'a>> {
        let graph = self.graph;
        self.edges
            .entry(id)
            .or_insert_with(|| graph.edge(id))
            .as_mut()
    }

    fn rewind(&mut self, op: &'a UndoOp<N, E, P>) -> bool {
        match op {
            UndoOp::MoveNodes(records) => {
                for &(node, pos, _) in records {
                    if let Some(before) = self.node(node) {
                        before.pos = pos;
                    }
                }
            }
            UndoOp::ResizeNode { node, before, .. } => {
                if let Some(node) = self.node(*node) {
                    node.sizing = *before;
                }
            }
            UndoOp::ReparentBranch {
                node,
                old_parent,
                old_order,
                old_side,
                ..
            } => {
                if let Some(before) = self.node(*node) {
                    before.branch_parent = *old_parent;
                    before.sibling_order = *old_order;
                    before.branch_side = *old_side;
                }
            }
            UndoOp::ReorderSiblings { records, .. } => {
                for &(node, order, _) in records {
                    if let Some(before) = self.node(node) {
                        before.sibling_order = order;
                    }
                }
            }
            UndoOp::SetContainer { node, before, .. } => {
                if let Some(node) = self.node(*node) {
                    node.container = *before;
                }
            }
            UndoOp::SetCollapsed { node, before, .. } => {
                if let Some(node) = self.node(*node) {
                    node.collapsed = *before;
                }
            }
            UndoOp::SetNodesMuted { nodes, muted } => {
                for &node in nodes {
                    if let Some(before) = self.node(node) {
                        before.muted = !muted;
                    }
                }
            }
            UndoOp::SetNodesLocked { before, .. } => {
                for state in before {
                    if let Some(node) = self.node(state.node) {
                        node.draggable = state.draggable;
                        node.resizable = state.resizable;
                    }
                }
            }
            UndoOp::AddSubgraph { nodes, edges, .. } => {
                self.nodes.extend(nodes.iter().map(|node| (node.id, None)));
                self.edges.extend(edges.iter().map(|edge| (edge.id, None)));
            }
            UndoOp::Connect { added, removed } => {
                self.edges.insert(added.id, None);
                self.edges.extend(
                    removed
                        .iter()
                        .map(|edge| (edge.id, Some(edge_to_facts(edge)))),
                );
            }
            UndoOp::Reconnect {
                edge,
                old_source,
                old_source_anchor,
                old_target,
                old_target_anchor,
                removed,
                ..
            } => {
                if let Some(before) = self.edge(*edge) {
                    before.source = *old_source;
                    before.source_anchor = *old_source_anchor;
                    before.target = *old_target;
                    before.target_anchor = *old_target_anchor;
                }
                self.edges.extend(
                    removed
                        .iter()
                        .map(|edge| (edge.id, Some(edge_to_facts(edge)))),
                );
            }
            UndoOp::RemoveEdge(edge) => {
                self.edges.insert(edge.id, Some(edge_to_facts(edge)));
            }
            UndoOp::SetEdgeRoute {
                edge,
                before_route,
                before_waypoints,
                ..
            } => {
                if let Some(before) = self.edge(*edge) {
                    before.route = *before_route;
                    before.waypoints = Cow::Borrowed(before_waypoints);
                }
            }
            UndoOp::Delete {
                nodes,
                edges,
                reparented_branches,
                reparented_containers,
                ..
            } => {
                self.nodes.extend(
                    nodes
                        .iter()
                        .map(|node| (node.id, Some(node_to_facts(node)))),
                );
                self.edges.extend(
                    edges
                        .iter()
                        .map(|edge| (edge.id, Some(edge_to_facts(edge)))),
                );
                for &(node, parent, _) in reparented_branches {
                    if let Some(before) = self.node(node) {
                        before.branch_parent = parent;
                    }
                }
                for &(node, container, _) in reparented_containers {
                    if let Some(before) = self.node(node) {
                        before.container = container;
                    }
                }
            }
            // These operations are available to trusted host transactions, outside ChangeBatch.
            UndoOp::AddPort(_)
            | UndoOp::RemovePort { .. }
            | UndoOp::UpdateNodeData { .. }
            | UndoOp::Snapshot { .. }
            | UndoOp::Batch(_) => return false,
        }
        true
    }

    fn into_delta(self) -> GraphDelta {
        let mut delta = GraphDelta::default();
        for (id, before) in self.nodes {
            match (before, self.graph.node(id)) {
                (None, Some(_)) => delta.added_nodes.push(id),
                (Some(_), None) => delta.removed_nodes.push(id),
                (Some(before), Some(after)) if before != after => {
                    delta.dirty_nodes.push(id);
                    delta.hierarchy_changed |= before.branch_parent != after.branch_parent
                        || before.sibling_order != after.sibling_order
                        || before.branch_side != after.branch_side
                        || before.container != after.container
                        || before.collapsed != after.collapsed
                        || before.hidden != after.hidden;
                }
                _ => {}
            }
        }
        delta.hierarchy_changed |= !delta.added_nodes.is_empty() || !delta.removed_nodes.is_empty();
        for (id, before) in self.edges {
            match (before, self.graph.edge(id)) {
                (None, Some(_)) => delta.added_edges.push(id),
                (Some(_), None) => delta.removed_edges.push(id),
                (Some(before), Some(after)) if before != after => delta.dirty_edges.push(id),
                _ => {}
            }
        }
        delta
    }
}
