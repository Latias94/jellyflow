use std::borrow::Cow;
use std::collections::BTreeMap;

use crate::ids::{EdgeId, NodeId, PortId};
use crate::model::{Edge, Graph};

use super::history::UndoOp;
use super::source::{edge_to_facts, node_to_facts, port_to_facts};
use super::{EdgeFacts, GraphDelta, GraphSource, NodeFacts, PortFacts, RevisionDelta};

/// Equality witnesses supplied only by callers that can compare opaque data.
pub(super) struct PayloadEq<N, E, P> {
    pub node: fn(&N, &N) -> bool,
    pub edge: fn(&E, &E) -> bool,
    pub port: fn(&P, &P) -> bool,
}

impl GraphDelta {
    /// Reconstructs the original facts of touched records by walking the transaction backwards.
    /// No payload comparisons or traversal of untouched records are needed for command batches.
    pub(super) fn from_undo_ops<N, E, P>(
        graph: &Graph<N, E, P>,
        ops: &[UndoOp<N, E, P>],
        eq: Option<&PayloadEq<N, E, P>>,
    ) -> (Self, RevisionDelta) {
        let mut before = BeforeChanges {
            graph,
            nodes: BTreeMap::new(),
            edges: BTreeMap::new(),
            ports: BTreeMap::new(),
            removed_ports: Default::default(),
            payloads: BTreeMap::new(),
            edge_payloads: BTreeMap::new(),
        };
        for op in ops.iter().rev() {
            before.rewind(op);
        }
        before.into_delta(eq)
    }
}

struct BeforeChanges<'a, N, E, P> {
    graph: &'a Graph<N, E, P>,
    nodes: BTreeMap<NodeId, Option<NodeFacts<'a>>>,
    edges: BTreeMap<EdgeId, Option<EdgeFacts<'a>>>,
    removed_ports: rustc_hash::FxHashSet<PortId>,
    ports: BTreeMap<PortId, Option<(PortFacts<'a>, &'a P)>>,
    payloads: BTreeMap<NodeId, &'a N>,
    edge_payloads: BTreeMap<EdgeId, &'a E>,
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

    fn restore_edges(&mut self, removed: &'a [Edge<E>]) {
        for edge in removed {
            // A replacement with the same ID can differ only in application data.
            if self.edges.contains_key(&edge.id) {
                self.edge_payloads.insert(edge.id, &edge.data);
            }
            self.edges.insert(edge.id, Some(edge_to_facts(edge)));
        }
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
            UndoOp::SetNodesZIndex(records) => {
                for &(id, z_index, _) in records {
                    if let Some(node) = self.node(id) {
                        node.z_index = z_index;
                    }
                }
            }
            UndoOp::ResizeNode { node, before, .. } => {
                if let Some(node) = self.node(*node) {
                    node.sizing = *before;
                }
            }
            UndoOp::SetNodeHidden { node, before, .. } => {
                if let Some(node) = self.node(*node) {
                    node.hidden = *before;
                }
            }
            UndoOp::SetNodePermissions { before, .. } => {
                if let Some(node) = self.node(before.node) {
                    node.draggable = before.draggable;
                    node.resizable = before.resizable;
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
            UndoOp::SetBranchSummary { node, before, .. } => {
                if let Some(record) = self.node(*node) {
                    record.branch_summary = before.as_ref();
                }
            }
            UndoOp::SetBranchConnector { node, before, .. } => {
                if let Some(record) = self.node(*node) {
                    record.branch_connector = *before;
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
            UndoOp::SetContainerCollapsed { node, before, .. } => {
                if let Some(node) = self.node(*node) {
                    node.container_collapsed = *before;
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
                self.ports.extend(ports.iter().map(|p| (p.id, None)));
                for node in nodes {
                    self.payloads.remove(&node.id);
                }
                for edge in edges {
                    self.edge_payloads.remove(&edge.id);
                }
                self.nodes.extend(nodes.iter().map(|node| (node.id, None)));
                self.edges.extend(edges.iter().map(|edge| (edge.id, None)));
            }
            UndoOp::Connect { added, removed } => {
                self.edges.insert(added.id, None);
                self.edge_payloads.remove(&added.id);
                self.restore_edges(removed);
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
                self.restore_edges(removed);
            }
            UndoOp::RemoveEdge(edge) => self.restore_edges(std::slice::from_ref(edge)),
            UndoOp::SetEdgeLabel { edge, before, .. } => {
                if let Some(facts) = self.edge(*edge) {
                    facts.label = before.as_deref().map(Cow::Borrowed);
                }
            }
            UndoOp::SetEdgeExtraLabels { edge, before, .. } => {
                if let Some(facts) = self.edge(*edge) {
                    facts.extra_labels = Cow::Borrowed(before);
                }
            }
            UndoOp::TranslateEdgeExtraLabels { edge, points } => {
                if let Some(facts) = self.edge(*edge) {
                    let labels = facts.extra_labels.to_mut();
                    for &(index, point, _) in points {
                        if let Some(label) = labels.get_mut(index)
                            && matches!(label.placement, crate::EdgeLabelPlacement::CanvasPoint(_))
                        {
                            label.placement = crate::EdgeLabelPlacement::CanvasPoint(point);
                        }
                    }
                }
            }
            UndoOp::SetEdgeLabelPlacement { edge, before, .. } => {
                if let Some(facts) = self.edge(*edge) {
                    facts.label_placement = *before;
                }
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
                self.removed_ports.extend(ports.iter().map(|port| port.id));
                self.ports.extend(
                    ports
                        .iter()
                        .map(|p| (p.id, Some((port_to_facts(p), &p.data)))),
                );
                // Delete followed by insertion with the same ID can replace the payload.
                self.payloads.extend(
                    nodes
                        .iter()
                        .filter(|node| self.nodes.contains_key(&node.id))
                        .map(|node| (node.id, &node.data)),
                );
                self.nodes.extend(
                    nodes
                        .iter()
                        .map(|node| (node.id, Some(node_to_facts(node)))),
                );
                self.restore_edges(edges);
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
                self.ports.insert(port.id, None);
            }
            UndoOp::RemovePort { port, edges } => {
                self.removed_ports.insert(port.id);
                self.ports
                    .insert(port.id, Some((port_to_facts(port), &port.data)));
                self.restore_edges(edges);
            }
            UndoOp::TransferPort {
                port,
                source,
                old_key,
                ..
            } => {
                let entry = self.ports.entry(*port).or_insert_with(|| {
                    self.graph
                        .ports
                        .get(port)
                        .map(|p| (port_to_facts(p), &p.data))
                });
                if let Some((facts, _)) = entry {
                    facts.node = *source;
                    facts.key = Cow::Borrowed(old_key);
                }
            }
            UndoOp::UpdateNodeData { node, before, .. } => {
                self.payloads.insert(*node, before);
            }
            UndoOp::UpdateEdgeData { edge, before, .. } => {
                self.edge_payloads.insert(*edge, before);
            }
            UndoOp::Batch { ops, .. } => {
                for op in ops.iter().rev() {
                    self.rewind(op);
                }
            }
            UndoOp::Snapshot { .. } => unreachable!("snapshot mutations are outside transactions"),
        }
    }

    fn into_delta(self, eq: Option<&PayloadEq<N, E, P>>) -> (GraphDelta, RevisionDelta) {
        let mut delta = GraphDelta::default();
        let mut port_content = false;
        for (id, before) in self.ports {
            match (before, self.graph.ports.get(&id)) {
                (None, None) => {}
                (Some((facts, data)), Some(port)) => {
                    port_content |= self.removed_ports.contains(&id)
                        && eq.is_none_or(|cmp| !(cmp.port)(data, &port.data));
                    delta.ports_changed |= facts != port_to_facts(port);
                }
                _ => delta.ports_changed = true,
            }
        }
        let port_structure = delta.ports_changed;
        delta.ports_changed |= port_content;
        let mut revisions = RevisionDelta {
            content: port_content
                || self.payloads.into_iter().any(|(id, before)| {
                    self.graph
                        .nodes
                        .get(&id)
                        .is_some_and(|n| eq.is_none_or(|cmp| !(cmp.node)(before, &n.data)))
                })
                || self.edge_payloads.into_iter().any(|(id, before)| {
                    self.graph
                        .edges
                        .get(&id)
                        .is_some_and(|e| eq.is_none_or(|cmp| !(cmp.edge)(before, &e.data)))
                }),
            ..RevisionDelta::default()
        };
        for (id, before) in self.nodes {
            match (before, self.graph.node(id)) {
                (None, Some(_)) => delta.added_nodes.push(id),
                (Some(_), None) => delta.removed_nodes.push(id),
                (Some(before), Some(after)) if before != after => {
                    delta.dirty_nodes.push(id);
                    delta.hierarchy_changed |= before.branch_parent != after.branch_parent
                        || before.branch_summary != after.branch_summary
                        || before.sibling_order != after.sibling_order
                        || before.branch_side != after.branch_side
                        || before.branch_layout != after.branch_layout
                        || before.branch_side_locked != after.branch_side_locked
                        || before.container != after.container
                        || before.collapsed != after.collapsed
                        || before.container_collapsed != after.container_collapsed
                        || before.hidden != after.hidden;
                    revisions.compare_node(before, after);
                }
                _ => {}
            }
        }
        delta.hierarchy_changed |= !delta.added_nodes.is_empty() || !delta.removed_nodes.is_empty();
        for (id, before) in self.edges {
            match (before, self.graph.edge(id)) {
                (None, Some(_)) => delta.added_edges.push(id),
                (Some(_), None) => delta.removed_edges.push(id),
                (Some(before), Some(after)) if before != after => {
                    delta.dirty_edges.push(id);
                    revisions.compare_edge(before, after);
                }
                _ => {}
            }
        }
        revisions.topology |= delta.hierarchy_changed
            || port_structure
            || !delta.added_edges.is_empty()
            || !delta.removed_edges.is_empty();
        delta.geometry_changed = revisions.geometry;
        (delta, revisions)
    }
}

impl RevisionDelta {
    fn compare_node(&mut self, mut before: NodeFacts<'_>, after: NodeFacts<'_>) {
        // Compare the remaining facts independently of canceled geometry edits.
        self.geometry |= before.pos != after.pos
            || before.sizing != after.sizing
            || before.branch_connector != after.branch_connector
            || before.branch_offset != after.branch_offset
            || before.z_index != after.z_index;
        before.branch_connector = after.branch_connector;
        before.pos = after.pos;
        before.sizing = after.sizing;
        before.branch_offset = after.branch_offset;
        before.z_index = after.z_index;
        self.topology |= before != after;
    }

    fn compare_edge<'a>(&mut self, mut before: EdgeFacts<'a>, after: EdgeFacts<'a>) {
        self.geometry |= before.route != after.route
            || before.waypoints != after.waypoints
            || before.label_placement != after.label_placement;
        let labels = Self::labels(&before.extra_labels, &after.extra_labels);
        self.content |= labels.content || before.label != after.label;
        self.geometry |= labels.geometry;
        before.extra_labels = after.extra_labels.clone();
        before.label = after.label.clone();
        before.label_placement = after.label_placement;
        before.route = after.route;
        before.waypoints = after.waypoints.clone();
        self.topology |= before != after;
    }

    pub(super) fn between<N: PartialEq, E: PartialEq, P: PartialEq>(
        before: &Graph<N, E, P>,
        after: &Graph<N, E, P>,
    ) -> Self {
        let mut changes = Self {
            topology: before.id != after.id
                || before.nodes.keys().ne(after.nodes.keys())
                || before.edges.keys().ne(after.edges.keys())
                || before.ports.keys().ne(after.ports.keys()),
            ..Self::default()
        };
        for (id, old) in &before.nodes {
            if let Some(new) = after.nodes.get(id) {
                changes.content |= old.data != new.data;
                changes.compare_node(node_to_facts(old), node_to_facts(new));
            }
        }
        for (id, old) in &before.edges {
            if let Some(new) = after.edges.get(id) {
                changes.content |= old.data != new.data;
                changes.compare_edge(edge_to_facts(old), edge_to_facts(new));
            }
        }
        for (id, old) in &before.ports {
            if let Some(new) = after.ports.get(id) {
                changes.content |= old.data != new.data;
                changes.topology |= port_to_facts(old) != port_to_facts(new);
            }
        }
        changes
    }
}
