use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use crate::ids::{EdgeId, NodeId, PortId};
use crate::model::Graph;

use super::history::{RevisionChanges, UndoOp};
use super::source::{edge_to_facts, node_to_facts};
use super::{EdgeFacts, GraphDelta, GraphSource, NodeFacts};

impl GraphDelta {
    /// Reconstructs the original facts of touched records by walking the transaction backwards.
    /// No payload comparisons or traversal of untouched records are needed for command batches.
    pub(super) fn from_undo_ops<N, E, P>(
        graph: &Graph<N, E, P>,
        ops: &[UndoOp<N, E, P>],
    ) -> (Self, RevisionChanges) {
        let mut before = BeforeChanges {
            graph,
            nodes: BTreeMap::new(),
            edges: BTreeMap::new(),
            ports: BTreeMap::new(),
            payloads: BTreeSet::new(),
        };
        for op in ops.iter().rev() {
            before.rewind(op);
        }
        before.into_delta()
    }
}

struct BeforeChanges<'a, N, E, P> {
    graph: &'a Graph<N, E, P>,
    nodes: BTreeMap<NodeId, Option<NodeFacts<'a>>>,
    edges: BTreeMap<EdgeId, Option<EdgeFacts<'a>>>,
    // Original membership. Replacing an existing port may also change its opaque payload.
    ports: BTreeMap<PortId, bool>,
    payloads: BTreeSet<NodeId>,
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

    fn rewind(&mut self, op: &'a UndoOp<N, E, P>) {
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
            UndoOp::SetBranchOffset { node, before, .. } => {
                if let Some(node) = self.node(*node) {
                    node.branch_offset = *before;
                }
            }
            UndoOp::SetBranchLayout { node, before, .. } => {
                if let Some(node) = self.node(*node) {
                    node.branch_layout = *before;
                }
            }
            UndoOp::SetBranchSideLocked { node, before, .. } => {
                if let Some(node) = self.node(*node) {
                    node.branch_side_locked = *before;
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
            UndoOp::AddSubgraph {
                nodes,
                edges,
                ports,
            } => {
                self.ports.extend(ports.iter().map(|p| (p.id, false)));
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
                ports,
            } => {
                self.ports.extend(ports.iter().map(|p| (p.id, true)));
                // Delete followed by insertion with the same ID can replace the payload.
                self.payloads.extend(
                    nodes
                        .iter()
                        .filter(|node| self.nodes.contains_key(&node.id))
                        .map(|node| node.id),
                );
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
            UndoOp::AddPort(port) => {
                self.ports.insert(port.id, false);
            }
            UndoOp::RemovePort { port, edges } => {
                self.ports.insert(port.id, true);
                self.edges.extend(
                    edges
                        .iter()
                        .map(|edge| (edge.id, Some(edge_to_facts(edge)))),
                );
            }
            UndoOp::TransferPort { port, .. } => {
                self.ports.insert(*port, true);
            }
            UndoOp::UpdateNodeData { node, .. } => {
                self.payloads.insert(*node);
            }
            UndoOp::Batch { ops, .. } => {
                for op in ops.iter().rev() {
                    self.rewind(op);
                }
            }
            UndoOp::Snapshot { .. } => unreachable!("snapshot mutations are outside transactions"),
        }
    }

    fn into_delta(self) -> (GraphDelta, RevisionChanges) {
        let mut delta = GraphDelta {
            ports_changed: self
                .ports
                .into_iter()
                .any(|(id, existed)| existed || self.graph.ports.contains_key(&id)),
            ..GraphDelta::default()
        };
        let mut revisions = RevisionChanges {
            content: self
                .payloads
                .iter()
                .any(|id| self.graph.nodes.contains_key(id)),
            ..RevisionChanges::default()
        };
        for (id, before) in self.nodes {
            match (before, self.graph.node(id)) {
                (None, Some(_)) => delta.added_nodes.push(id),
                (Some(_), None) => delta.removed_nodes.push(id),
                (Some(mut before), Some(after)) if before != after => {
                    delta.dirty_nodes.push(id);
                    delta.hierarchy_changed |= before.branch_parent != after.branch_parent
                        || before.sibling_order != after.sibling_order
                        || before.branch_side != after.branch_side
                        || before.branch_layout != after.branch_layout
                        || before.branch_side_locked != after.branch_side_locked
                        || before.container != after.container
                        || before.collapsed != after.collapsed
                        || before.hidden != after.hidden;
                    // Compare the remaining facts independently of canceled geometry edits.
                    revisions.geometry |= before.pos != after.pos
                        || before.sizing != after.sizing
                        || before.branch_offset != after.branch_offset;
                    before.pos = after.pos;
                    before.sizing = after.sizing;
                    before.branch_offset = after.branch_offset;
                    revisions.topology |= before != after;
                }
                _ => {}
            }
        }
        delta.hierarchy_changed |= !delta.added_nodes.is_empty() || !delta.removed_nodes.is_empty();
        for (id, before) in self.edges {
            match (before, self.graph.edge(id)) {
                (None, Some(_)) => delta.added_edges.push(id),
                (Some(_), None) => delta.removed_edges.push(id),
                (Some(mut before), Some(after)) if before != after => {
                    delta.dirty_edges.push(id);
                    revisions.geometry |=
                        before.route != after.route || before.waypoints != after.waypoints;
                    before.route = after.route;
                    before.waypoints = after.waypoints.clone();
                    revisions.topology |= before != after;
                }
                _ => {}
            }
        }
        revisions.topology |= delta.hierarchy_changed
            || delta.ports_changed
            || !delta.added_edges.is_empty()
            || !delta.removed_edges.is_empty();
        (delta, revisions)
    }
}
