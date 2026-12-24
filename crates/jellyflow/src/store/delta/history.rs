//! Keep guarded replay scoped to fields the transaction actually changed.
use super::{BeforeChanges, PayloadDelta, PayloadEq, TransactionDiff, UndoOp};
use crate::{EdgeId, Graph, GraphSource, NodeId};
use rustc_hash::{FxHashMap, FxHashSet};

#[derive(Default)]
pub(in crate::store) struct HistoryFields {
    nodes: FxHashMap<NodeId, NodeFields>,
    edges: FxHashMap<EdgeId, EdgeFields>,
}

struct NodeFields {
    pos: bool,
    width: bool,
    height: bool,
    z_index: bool,
    hidden: bool,
    muted: bool,
    locked: bool,
    connect_handle_sides: bool,
    branch_parent: bool,
    original_order: Option<i64>,
    order_in_branch_op: bool,
    branch_side: bool,
    branch_layout: bool,
    branch_summary: bool,
    branch_connector: bool,
    branch_offset: bool,
    branch_side_locked: bool,
    collapsed: bool,
    container: bool,
    container_collapsed: bool,
}

struct EdgeFields {
    source: bool,
    target: bool,
    route: bool,
    waypoints: bool,
    label: bool,
    placement: bool,
    extra_labels: bool,
}

impl TransactionDiff {
    pub(in crate::store) fn for_commit<N, E, P>(
        graph: &Graph<N, E, P>,
        ops: &[UndoOp<N, E, P>],
        eq: Option<&PayloadEq<N, E, P>>,
        remote: bool,
    ) -> (Self, HistoryFields) {
        let before = BeforeChanges::new(graph, ops);
        let payloads = before.payload_delta(eq);
        let mut fields = HistoryFields::default();
        // A single structural operation already omits unchanged records.
        if !remote && ops.len() > 1 {
            for (&id, old) in &before.nodes {
                let (Some(old), Some(new)) = (old, graph.node(id)) else {
                    continue;
                };
                fields.nodes.insert(
                    id,
                    NodeFields {
                        pos: old.pos != new.pos,
                        width: old.sizing.width != new.sizing.width,
                        height: old.sizing.height != new.sizing.height,
                        z_index: old.z_index != new.z_index,
                        hidden: old.hidden != new.hidden,
                        muted: old.muted != new.muted,
                        locked: old.locked != new.locked,
                        connect_handle_sides: old.connect_handle_sides != new.connect_handle_sides,
                        branch_parent: old.branch_parent != new.branch_parent,
                        original_order: (old.sibling_order != new.sibling_order)
                            .then_some(old.sibling_order),
                        order_in_branch_op: false,
                        branch_side: old.branch_side != new.branch_side,
                        branch_layout: old.branch_layout != new.branch_layout,
                        branch_summary: old.branch_summary != new.branch_summary,
                        branch_connector: old.branch_connector != new.branch_connector,
                        branch_offset: old.branch_offset != new.branch_offset,
                        branch_side_locked: old.branch_side_locked != new.branch_side_locked,
                        collapsed: old.collapsed != new.collapsed,
                        container: old.container != new.container,
                        container_collapsed: old.container_collapsed != new.container_collapsed,
                    },
                );
            }
            for (&id, old) in &before.edges {
                let (Some(old), Some(new)) = (old, graph.edge(id)) else {
                    continue;
                };
                fields.edges.insert(
                    id,
                    EdgeFields {
                        source: (old.source, old.source_anchor) != (new.source, new.source_anchor),
                        target: (old.target, old.target_anchor) != (new.target, new.target_anchor),
                        route: old.route != new.route,
                        waypoints: old.waypoints != new.waypoints,
                        label: old.label != new.label,
                        placement: old.label_placement != new.label_placement,
                        extra_labels: old.extra_labels != new.extra_labels,
                    },
                );
            }
        }
        (before.into_delta(payloads), fields)
    }
}

impl HistoryFields {
    pub(in crate::store) fn prune<N, E, P>(
        mut self,
        graph: &Graph<N, E, P>,
        ops: &mut Vec<UndoOp<N, E, P>>,
        payloads: &PayloadDelta,
    ) {
        if ops.len() < 2 {
            return;
        }
        // Insertions (including ID reuse) and removals need the full intermediate log.
        let mut inserted_nodes = FxHashSet::default();
        let mut inserted_edges = FxHashSet::default();
        let mut changed_ports = FxHashSet::default();
        for op in ops.iter() {
            match op {
                UndoOp::AddSubgraph {
                    nodes,
                    ports,
                    edges,
                } => {
                    inserted_nodes.extend(nodes.iter().map(|node| node.id));
                    inserted_edges.extend(edges.iter().map(|edge| edge.id));
                    changed_ports.extend(ports.iter().map(|port| port.id));
                }
                UndoOp::Delete { ports, .. } => {
                    changed_ports.extend(ports.iter().map(|port| port.id));
                }
                UndoOp::AddPort(port) | UndoOp::RemovePort { port, .. } => {
                    changed_ports.insert(port.id);
                }
                UndoOp::TransferPort { port, .. } => {
                    changed_ports.insert(*port);
                }
                // Once temporary parent changes are removed, a reorder under that
                // temporary parent must travel with the net branch edit instead.
                UndoOp::ReparentBranch {
                    node,
                    old_parent,
                    new_parent,
                    ..
                } if old_parent != new_parent => {
                    if let Some(fields) = self.nodes.get_mut(node) {
                        fields.order_in_branch_op = !fields.branch_parent;
                    }
                }
                UndoOp::Connect { added, .. } => {
                    inserted_edges.insert(added.id);
                }
                _ => {}
            }
        }
        // Only IDs present both before and after the transaction have field masks.
        let mut recreated_nodes = FxHashSet::default();
        for id in &inserted_nodes {
            if self.nodes.remove(id).is_some() {
                recreated_nodes.insert(*id);
            }
        }
        for id in &inserted_edges {
            self.edges.remove(id);
        }
        // Even a net-unchanged child must detach before replay removes its parent.
        if !recreated_nodes.is_empty() {
            for (id, fields) in &mut self.nodes {
                let node = &graph.nodes[id];
                if node
                    .branch_parent
                    .is_some_and(|p| recreated_nodes.contains(&p))
                {
                    fields.branch_parent = true;
                    fields.order_in_branch_op = false;
                }
                if node.container.is_some_and(|p| recreated_nodes.contains(&p)) {
                    fields.container = true;
                }
            }
        }
        // Preserve the entire chain on the affected endpoint, including hops between
        // stable endpoints. Removing a node or port clears its incidence index.
        if !changed_ports.is_empty() || !recreated_nodes.is_empty() {
            let changed = |anchor: crate::EdgeAnchor| {
                anchor.port_id().is_some_and(|p| changed_ports.contains(&p))
            };
            for op in ops.iter() {
                if let UndoOp::Reconnect {
                    edge,
                    old_source,
                    new_source,
                    old_target,
                    new_target,
                    old_source_anchor,
                    new_source_anchor,
                    old_target_anchor,
                    new_target_anchor,
                    ..
                } = op
                    && let Some(fields) = self.edges.get_mut(edge)
                {
                    fields.source |= recreated_nodes.contains(old_source)
                        || recreated_nodes.contains(new_source)
                        || changed(*old_source_anchor)
                        || changed(*new_source_anchor);
                    fields.target |= recreated_nodes.contains(old_target)
                        || recreated_nodes.contains(new_target)
                        || changed(*old_target_anchor)
                        || changed(*new_target_anchor);
                }
            }
        }
        ops.retain_mut(|op| match op {
            UndoOp::UpdateNodeData { node, .. } => {
                inserted_nodes.contains(node)
                    || !graph.nodes.contains_key(node)
                    || payloads.nodes.contains(node)
            }
            UndoOp::UpdateEdgeData { edge, .. } => {
                inserted_edges.contains(edge)
                    || !graph.edges.contains_key(edge)
                    || payloads.edges.contains(edge)
            }
            UndoOp::MoveNodes(records) => {
                records.retain(|(id, ..)| self.nodes.get(id).is_none_or(|f| f.pos));
                !records.is_empty()
            }
            UndoOp::SetNodesZIndex(records) => {
                records.retain(|(id, ..)| self.nodes.get(id).is_none_or(|f| f.z_index));
                !records.is_empty()
            }
            UndoOp::SetNodesMuted { nodes, .. } => {
                nodes.retain(|id| self.nodes.get(id).is_none_or(|f| f.muted));
                !nodes.is_empty()
            }
            UndoOp::SetNodesLocked { nodes, .. } => {
                nodes.retain(|id| self.nodes.get(id).is_none_or(|f| f.locked));
                !nodes.is_empty()
            }
            UndoOp::ReorderSiblings { records, .. } => {
                records.retain(|(id, ..)| {
                    self.nodes
                        .get(id)
                        .is_none_or(|f| f.original_order.is_some() && !f.order_in_branch_op)
                });
                !records.is_empty()
            }
            UndoOp::Delete {
                reparented_branches,
                reparented_containers,
                ..
            } => {
                reparented_branches
                    .retain(|(id, ..)| self.nodes.get(id).is_none_or(|f| f.branch_parent));
                reparented_containers
                    .retain(|(id, ..)| self.nodes.get(id).is_none_or(|f| f.container));
                true
            }
            UndoOp::SetNodeHidden { node, .. } => self.nodes.get(node).is_none_or(|f| f.hidden),
            UndoOp::SetNodeConnectHandleSides { node, .. } => {
                self.nodes.get(node).is_none_or(|f| f.connect_handle_sides)
            }
            UndoOp::SetContainer { node, .. } => self.nodes.get(node).is_none_or(|f| f.container),
            UndoOp::SetBranchOffset { node, .. } => {
                self.nodes.get(node).is_none_or(|f| f.branch_offset)
            }
            UndoOp::SetBranchSummary { node, .. } => {
                self.nodes.get(node).is_none_or(|f| f.branch_summary)
            }
            UndoOp::SetBranchConnector { node, .. } => {
                self.nodes.get(node).is_none_or(|f| f.branch_connector)
            }
            UndoOp::SetBranchLayout { node, .. } => {
                self.nodes.get(node).is_none_or(|f| f.branch_layout)
            }
            UndoOp::SetBranchSideLocked { node, .. } => {
                self.nodes.get(node).is_none_or(|f| f.branch_side_locked)
            }
            UndoOp::SetCollapsed { node, .. } => self.nodes.get(node).is_none_or(|f| f.collapsed),
            UndoOp::SetContainerCollapsed { node, .. } => {
                self.nodes.get(node).is_none_or(|f| f.container_collapsed)
            }
            UndoOp::SetEdgeLabel { edge, .. } => self.edges.get(edge).is_none_or(|f| f.label),
            UndoOp::SetEdgeLabelPlacement { edge, .. } => {
                self.edges.get(edge).is_none_or(|f| f.placement)
            }
            UndoOp::SetEdgeExtraLabels { edge, .. }
            | UndoOp::TranslateEdgeExtraLabels { edge, .. } => {
                self.edges.get(edge).is_none_or(|f| f.extra_labels)
            }
            UndoOp::ResizeNode {
                node,
                before,
                after,
            } => {
                if let Some(f) = self.nodes.get(node) {
                    let sizing = graph.nodes[node].sizing;
                    if !f.width {
                        before.width = sizing.width;
                        after.width = sizing.width;
                    }
                    if !f.height {
                        before.height = sizing.height;
                        after.height = sizing.height;
                    }
                }
                before != after
            }
            UndoOp::SetEdgeRoute {
                edge,
                before_route,
                after_route,
                before_waypoints,
                after_waypoints,
            } => {
                if let Some(f) = self.edges.get(edge) {
                    if !f.route && !f.waypoints {
                        return false;
                    }
                    let live = &graph.edges[edge];
                    if !f.route {
                        *before_route = live.route;
                        *after_route = live.route;
                    }
                    if !f.waypoints
                        && (*before_waypoints != live.waypoints
                            || *after_waypoints != live.waypoints)
                    {
                        before_waypoints.clone_from(&live.waypoints);
                        after_waypoints.clone_from(&live.waypoints);
                    }
                }
                before_route != after_route || before_waypoints != after_waypoints
            }
            UndoOp::ReparentBranch {
                node,
                old_parent,
                new_parent,
                old_order,
                new_order,
                old_side,
                new_side,
            } => {
                if let Some(f) = self.nodes.get_mut(node) {
                    let live = &graph.nodes[node];
                    if !f.branch_parent {
                        *old_parent = live.branch_parent;
                        *new_parent = live.branch_parent;
                    }
                    if f.order_in_branch_op || f.original_order.is_none() {
                        *old_order = f.original_order.take().unwrap_or(live.sibling_order);
                        *new_order = live.sibling_order;
                    }
                    if !f.branch_side {
                        *old_side = live.branch_side;
                        *new_side = live.branch_side;
                    }
                }
                old_parent != new_parent || old_order != new_order || old_side != new_side
            }
            UndoOp::Reconnect {
                edge,
                old_source,
                old_source_anchor,
                new_source,
                new_source_anchor,
                old_target,
                old_target_anchor,
                new_target,
                new_target_anchor,
                removed,
            } => {
                if let Some(f) = self.edges.get(edge) {
                    let live = &graph.edges[edge];
                    if !f.source {
                        *old_source = live.source;
                        *new_source = live.source;
                        *old_source_anchor = live.source_anchor;
                        *new_source_anchor = live.source_anchor;
                    }
                    if !f.target {
                        *old_target = live.target;
                        *new_target = live.target;
                        *old_target_anchor = live.target_anchor;
                        *new_target_anchor = live.target_anchor;
                    }
                }
                !removed.is_empty()
                    || old_source != new_source
                    || old_source_anchor != new_source_anchor
                    || old_target != new_target
                    || old_target_anchor != new_target_anchor
            }
            _ => true,
        });
    }
}

#[cfg(test)]
mod tests {
    use crate::store::source::GraphIndex;
    use crate::{
        CanvasPoint, ConnectionEndpoint, Edge, EdgeEndpoint, Graph, GraphStore, Node, Port,
        PortDirection,
    };

    #[test]
    fn reconnect_across_node_recreation_preserves_the_incidence_index() {
        let mut graph: Graph = Graph::new();
        let [a, b, c] =
            ["a", "b", "c"].map(|name| graph.add_node(Node::new(name, CanvasPoint::default(), ())));
        let edge = graph.add_edge(Edge::between_nodes(a, b));
        let mut replacement = graph.nodes[&b].clone();
        replacement.pos.x = 250.;
        let mut store = GraphStore::new(graph);
        let check = |store: &GraphStore| {
            assert_eq!(store.index, GraphIndex::rebuild(store.graph()));
            store.graph().validate().unwrap();
        };
        check(&store);
        store
            .transaction(|tx| {
                tx.reconnect(edge, EdgeEndpoint::Target, ConnectionEndpoint::floating(c))?;
                tx.delete([b], []);
                assert_eq!(tx.add_node_with_ports(replacement, [])?, b);
                tx.reconnect(edge, EdgeEndpoint::Target, ConnectionEndpoint::floating(b))?;
                Ok(())
            })
            .unwrap();
        check(&store);
        assert!(store.undo());
        check(&store);
        assert_eq!(store.graph().nodes[&b].pos.x, 0.);
        assert!(store.redo());
        check(&store);
        assert_eq!(store.graph().nodes[&b].pos.x, 250.);
        store.delete([b], []);
        check(&store);
        assert!(!store.graph().edges.contains_key(&edge));
    }

    #[test]
    fn reconnect_across_port_recreation_preserves_the_incidence_index() {
        let mut graph: Graph = Graph::new();
        let [a, b, c] =
            ["a", "b", "c"].map(|name| graph.add_node(Node::new(name, CanvasPoint::default(), ())));
        let out = graph.add_port(Port::new(a, "out", PortDirection::Out));
        let input = graph.add_port(Port::new(b, "old", PortDirection::In));
        let other = graph.add_port(Port::new(c, "in", PortDirection::In));
        let edge = graph.add_edge(Edge::between_ports(a, out, b, input));
        let mut store = GraphStore::new(graph);
        let check = |store: &GraphStore| {
            assert_eq!(store.index, GraphIndex::rebuild(store.graph()));
        };
        check(&store);
        store
            .transaction(|tx| {
                tx.reconnect(
                    edge,
                    EdgeEndpoint::Target,
                    ConnectionEndpoint::port(c, other),
                )?;
                let mut port = tx.remove_port(input)?;
                port.key = "new".into();
                assert_eq!(tx.add_port(port)?, input);
                tx.reconnect(
                    edge,
                    EdgeEndpoint::Target,
                    ConnectionEndpoint::port(b, input),
                )?;
                Ok(())
            })
            .unwrap();
        check(&store);
        assert!(store.undo());
        check(&store);
        assert_eq!(store.graph().ports[&input].key, "old");
        assert!(store.redo());
        check(&store);
        assert_eq!(store.graph().ports[&input].key, "new");
        store.remove_port(input).unwrap();
        check(&store);
        assert!(!store.graph().edges.contains_key(&edge));
    }
}
