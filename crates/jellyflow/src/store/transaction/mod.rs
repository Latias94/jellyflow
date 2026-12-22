//! Atomic graph edits and transaction lifecycle.

mod batch;
mod commit;
mod dissolve;
mod merge;
mod splice;
mod summary;

use crate::geometry::CanvasPoint;
use crate::ids::{EdgeId, NodeId, PortId};
use crate::model::{
    BranchConnectorStyle, BranchLayoutMode, BranchSide, Edge, EdgeEndpoint, EdgeKind,
    EdgeLabelPlacement, EdgeRoute, Graph, Node, NodeSizing, Port,
};
use crate::policy::ConnectionEndpoint;
use crate::store::history::UndoOp;
use crate::store::{ChangeSummary, GraphSource, GraphTransaction, StoreError, TransactionSource};

impl<N: Clone, E: Clone, P: Clone> GraphTransaction<'_, N, E, P> {
    #[must_use]
    pub fn graph(&self) -> &Graph<N, E, P> {
        &self.store.graph
    }

    #[must_use]
    pub fn as_source(&self) -> TransactionSource<'_, N, E, P> {
        TransactionSource {
            store: &*self.store,
        }
    }

    pub fn for_each_port(&self, visit: &mut dyn FnMut(NodeId, PortId)) {
        self.for_each_port_id(visit);
    }

    pub fn for_each_port_id(&self, visit: &mut dyn FnMut(NodeId, PortId)) {
        self.as_source().for_each_port(&mut |p| visit(p.node, p.id));
    }

    pub fn add_node_with_ports(
        &mut self,
        node: Node<N>,
        ports: impl IntoIterator<Item = Port<P>>,
    ) -> Result<NodeId, StoreError> {
        let (id, op) = self.store.exec_add_node_with_ports(node, ports)?;
        self.ops.push(op);
        self.touched_summary_parents
            .extend(self.store.graph.nodes[&id].hierarchy_parent());
        Ok(id)
    }

    pub fn add_port(&mut self, port: Port<P>) -> Result<PortId, StoreError> {
        let (id, op) = self.store.exec_add_port(port)?;
        self.ops.push(op);
        Ok(id)
    }

    /// Inserts an edge preserving its host-assigned identity and complete record.
    pub fn add_edge(&mut self, edge: Edge<E>) -> Result<EdgeId, StoreError> {
        let id = edge.id;
        let op = self.store.exec_insert_connection(edge, &[])?;
        self.ops.push(op);
        Ok(id)
    }

    pub fn set_node_hidden(&mut self, node: NodeId, hidden: bool) -> Result<bool, StoreError> {
        let before = self
            .graph()
            .nodes
            .get(&node)
            .ok_or(StoreError::MissingNode(node))?
            .hidden;
        if before == hidden {
            return Ok(false);
        }
        let op = UndoOp::SetNodeHidden {
            node,
            before,
            after: hidden,
        };
        self.store.apply_redo_op(&op);
        self.ops.push(op);
        Ok(true)
    }

    pub fn set_edge_label(
        &mut self,
        edge: EdgeId,
        label: Option<String>,
    ) -> Result<bool, StoreError> {
        let before = self
            .graph()
            .edges
            .get(&edge)
            .ok_or(StoreError::MissingEdge(edge))?
            .label
            .clone();
        if before == label {
            return Ok(false);
        }
        let op = UndoOp::SetEdgeLabel {
            edge,
            before,
            after: label,
        };
        self.store.apply_redo_op(&op);
        self.ops.push(op);
        Ok(true)
    }

    pub fn remove_port(&mut self, port: PortId) -> Result<Port<P>, StoreError> {
        let (removed, op) = self.store.exec_remove_port(port)?;
        self.ops.push(op);
        Ok(removed)
    }

    pub fn update_node_data<R>(
        &mut self,
        node: NodeId,
        f: impl FnOnce(&mut N) -> R,
    ) -> Result<R, StoreError> {
        let (out, op) = self.store.exec_update_node_data(node, f)?;
        self.ops.push(op);
        Ok(out)
    }

    /// Mutates an edge's typed payload in place within this transaction.
    /// Increments only `revisions.content` without triggering topology or route invalidation.
    pub fn update_edge_data<R>(
        &mut self,
        edge: EdgeId,
        f: impl FnOnce(&mut E) -> R,
    ) -> Result<R, StoreError> {
        let (out, op) = self.store.exec_update_edge_data(edge, f)?;
        self.ops.push(op);
        Ok(out)
    }

    pub fn move_nodes(
        &mut self,
        moves: impl IntoIterator<Item = (NodeId, CanvasPoint)>,
    ) -> Result<bool, StoreError> {
        if let Some(op) = self.store.exec_move_nodes(moves)? {
            self.ops.push(op);
            return Ok(true);
        }
        Ok(false)
    }

    pub fn set_nodes_z_index(
        &mut self,
        indices: impl IntoIterator<Item = (NodeId, i32)>,
    ) -> Result<bool, StoreError> {
        if let Some(op) = self.store.exec_set_nodes_z_index(indices)? {
            self.ops.push(op);
            return Ok(true);
        }
        Ok(false)
    }

    pub fn resize_node(&mut self, id: NodeId, sizing: NodeSizing) -> Result<bool, StoreError> {
        if let Some(op) = self.store.exec_resize_node(id, sizing)? {
            self.ops.push(op);
            return Ok(true);
        }
        Ok(false)
    }

    pub fn set_branch_connector(
        &mut self,
        node: NodeId,
        connector: Option<BranchConnectorStyle>,
    ) -> Result<bool, StoreError> {
        if connector.is_some_and(|style| !style.is_valid()) {
            return Err(StoreError::InvalidGeometry);
        }
        let before = self
            .store
            .graph
            .nodes
            .get(&node)
            .ok_or(StoreError::MissingNode(node))?
            .branch_connector;
        if before == connector {
            return Ok(false);
        }
        let op = UndoOp::SetBranchConnector {
            node,
            before,
            after: connector,
        };
        self.store.apply_redo_op(&op);
        self.ops.push(op);
        Ok(true)
    }

    pub fn reparent_branch(
        &mut self,
        node: NodeId,
        parent: Option<NodeId>,
        sibling_order: i64,
        side: Option<BranchSide>,
    ) -> Result<bool, StoreError> {
        if parent.is_some() && self.summary_edits.contains_key(&node) {
            self.prune_owner(node);
        }
        if let Some(op) = self
            .store
            .exec_reparent_branch(node, parent, sibling_order, side)?
        {
            let UndoOp::ReparentBranch { old_parent, .. } = op else {
                unreachable!()
            };
            self.ops.push(op);
            if let Some(old) = old_parent
                && Some(old) != parent
            {
                let index = self.ops.len() - 1;
                self.store.for_each_summary_for_target(node, &mut |owner| {
                    if self.store.graph.nodes[&owner]
                        .branch_summary
                        .as_ref()
                        .is_some_and(|s| s.parent == old)
                    {
                        self.summary_edits.entry(owner).or_default().push(index);
                    }
                });
            }
            self.touched_summary_parents.extend(old_parent);
            self.touched_summary_parents.extend(parent);
            return Ok(true);
        }
        Ok(false)
    }

    pub fn reorder_siblings(
        &mut self,
        parent: Option<NodeId>,
        ordered_nodes: Vec<NodeId>,
    ) -> Result<bool, StoreError> {
        if let Some(op) = self.store.exec_reorder_siblings(parent, ordered_nodes)? {
            self.touched_summary_parents.extend(parent);
            self.ops.push(op);
            return Ok(true);
        }
        Ok(false)
    }

    pub fn set_container(
        &mut self,
        node: NodeId,
        container: Option<NodeId>,
    ) -> Result<bool, StoreError> {
        if let Some(op) = self.store.exec_set_container(node, container)? {
            self.ops.push(op);
            return Ok(true);
        }
        Ok(false)
    }

    pub fn set_branch_offset(
        &mut self,
        node: NodeId,
        offset: CanvasPoint,
    ) -> Result<bool, StoreError> {
        if let Some(op) = self.store.exec_set_branch_offset(node, offset)? {
            self.ops.push(op);
            return Ok(true);
        }
        Ok(false)
    }

    pub fn set_branch_layout(
        &mut self,
        node: NodeId,
        layout: Option<BranchLayoutMode>,
    ) -> Result<bool, StoreError> {
        if let Some(op) = self.store.exec_set_branch_layout(node, layout)? {
            self.ops.push(op);
            return Ok(true);
        }
        Ok(false)
    }

    pub fn set_branch_side_locked(
        &mut self,
        node: NodeId,
        locked: bool,
    ) -> Result<bool, StoreError> {
        if let Some(op) = self.store.exec_set_branch_side_locked(node, locked)? {
            self.ops.push(op);
            return Ok(true);
        }
        Ok(false)
    }

    pub fn set_collapsed(&mut self, node: NodeId, collapsed: bool) -> Result<bool, StoreError> {
        if let Some(op) = self.store.exec_set_collapsed(node, collapsed)? {
            self.ops.push(op);
            return Ok(true);
        }
        Ok(false)
    }

    pub fn set_container_collapsed(
        &mut self,
        node: NodeId,
        collapsed: bool,
    ) -> Result<bool, StoreError> {
        if let Some(op) = self.store.exec_set_container_collapsed(node, collapsed)? {
            self.ops.push(op);
            return Ok(true);
        }
        Ok(false)
    }

    /// Sets the application bypass flag as part of this transaction.
    pub fn set_nodes_muted(
        &mut self,
        nodes: impl IntoIterator<Item = NodeId>,
        muted: bool,
    ) -> Result<bool, StoreError> {
        if let Some(op) = self.store.exec_set_nodes_muted(nodes, muted)? {
            self.ops.push(op);
            return Ok(true);
        }
        Ok(false)
    }

    /// Changes the per-node override for connection handle visibility.
    pub fn set_node_connect_handle_sides(
        &mut self,
        node: NodeId,
        sides: Option<crate::SideMask>,
    ) -> Result<bool, StoreError> {
        let record = self
            .store
            .graph
            .nodes
            .get_mut(&node)
            .ok_or(StoreError::MissingNode(node))?;
        let before = record.connect_handle_sides;
        if before == sides {
            return Ok(false);
        }
        self.ops.push(UndoOp::SetNodeConnectHandleSides {
            node,
            before,
            after: sides,
        });
        record.connect_handle_sides = sides;
        Ok(true)
    }

    /// Toggles the drag and resize lock as part of this transaction.
    pub fn set_nodes_locked(
        &mut self,
        nodes: impl IntoIterator<Item = NodeId>,
        locked: bool,
    ) -> Result<bool, StoreError> {
        if let Some(op) = self.store.exec_set_nodes_locked(nodes, locked)? {
            self.ops.push(op);
            return Ok(true);
        }
        Ok(false)
    }

    pub fn connect_with_data(
        &mut self,
        a: ConnectionEndpoint,
        b: ConnectionEndpoint,
        kind: EdgeKind,
        data: E,
    ) -> Result<(EdgeId, Vec<EdgeId>), StoreError> {
        let ((id, replaced), op) =
            self.store
                .exec_connect_with_data(a, b, kind, data, self.remote)?;
        self.ops.push(op);
        Ok((id, replaced))
    }

    pub fn reconnect(
        &mut self,
        edge_id: EdgeId,
        endpoint: EdgeEndpoint,
        target: ConnectionEndpoint,
    ) -> Result<Vec<EdgeId>, StoreError> {
        let (replaced, op) = self
            .store
            .exec_reconnect(edge_id, endpoint, target, self.remote)?;
        if let Some(op) = op {
            self.ops.push(op);
        }
        Ok(replaced)
    }

    pub fn disconnect(&mut self, edge_id: EdgeId) -> Result<Edge<E>, StoreError> {
        let (removed, op) = self.store.exec_disconnect(edge_id)?;
        self.ops.push(op);
        Ok(removed)
    }

    pub fn set_edge_label_placement(
        &mut self,
        edge: EdgeId,
        placement: EdgeLabelPlacement,
    ) -> Result<bool, StoreError> {
        let Some(op) = self.store.exec_set_edge_label_placement(edge, placement)? else {
            return Ok(false);
        };
        self.ops.push(op);
        Ok(true)
    }

    pub fn set_edge_route(
        &mut self,
        edge_id: EdgeId,
        route: EdgeRoute,
        waypoints: Option<Vec<CanvasPoint>>,
    ) -> Result<bool, StoreError> {
        if let Some(op) = self.store.exec_set_edge_route(edge_id, route, waypoints)? {
            self.ops.push(op);
            return Ok(true);
        }
        Ok(false)
    }

    pub(super) fn ungroup_container(&mut self, container: NodeId) -> Result<(), StoreError> {
        let node = self
            .store
            .node(container)
            .ok_or(StoreError::MissingNode(container))?;
        if !node.is_container {
            return Err(StoreError::NotContainer(container));
        }
        if !self.remote && self.store.policy.is_read_only() {
            return Err(StoreError::ReadOnly);
        }
        if !self.remote && !self.store.policy.node_deletable(&node) {
            return Err(StoreError::NotDeletable(container));
        }
        // Delete already promotes direct members to their nearest surviving ancestor.
        self.delete([container], []);
        Ok(())
    }

    pub fn delete(
        &mut self,
        nodes: impl IntoIterator<Item = NodeId>,
        edges: impl IntoIterator<Item = EdgeId>,
    ) -> ChangeSummary {
        let (summary, op) = self.store.exec_delete(nodes, edges, self.remote);
        if let Some(op) = op {
            if let UndoOp::Delete {
                nodes,
                reparented_branches,
                ..
            } = &op
            {
                self.touched_summary_parents
                    .extend(nodes.iter().filter_map(|n| n.branch_parent));
                self.touched_summary_parents
                    .extend(reparented_branches.iter().filter_map(|r| r.2));
            }
            self.ops.push(op);
            self.prune_deleted(&summary.removed_nodes);
        }
        summary
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PortDirection;
    use crate::store::{GraphStore, source::GraphIndex};

    #[derive(Debug)]
    enum HostError {
        Store,
        Layout,
    }
    impl From<StoreError> for HostError {
        fn from(_: StoreError) -> Self {
            Self::Store
        }
    }

    #[test]
    fn host_failure_rolls_back_every_index_and_both_history_stacks() {
        let mut graph: Graph = Graph::new();
        let a = graph.add_node(Node::new("a", CanvasPoint::default(), ()));
        let b = graph.add_node(Node::new("b", CanvasPoint::default(), ()));
        let c = graph.add_node(
            Node::new("c", CanvasPoint::default(), ())
                .with_branch_parent(a, 1)
                .with_container(a),
        );
        let p = graph.add_port(Port::new(a, "out", PortDirection::Out));
        let q = graph.add_port(Port::new(c, "in", PortDirection::In));
        graph.add_edge(Edge::between_ports(a, p, c, q));
        let mut store = GraphStore::new(graph);
        store.set_collapsed(a, true).unwrap();
        store.set_collapsed(b, true).unwrap();
        assert!(store.undo());
        let before = store.graph.clone();
        let base = store.revisions();
        let index = store.index.clone();
        let result = store.try_transaction::<(), HostError>(|tx| {
            tx.merge_node_topology(a, b, Default::default())?;
            assert_eq!(tx.store.index, GraphIndex::rebuild(tx.graph()));
            tx.remove_port(p)?;
            tx.set_branch_layout(b, Some(BranchLayoutMode::Bilateral))?;
            Err(HostError::Layout)
        });
        assert!(matches!(result, Err(HostError::Layout)));
        assert_eq!(store.index, index);
        assert_eq!(store.graph, before);
        assert_eq!(store.revisions(), base);
        assert!(store.redo() && store.graph.nodes[&b].collapsed);
        assert!(store.undo() && store.undo() && !store.can_undo());
        store
            .transaction(|tx| tx.merge_node_topology(a, b, Default::default()))
            .unwrap();
        let merged = store.index.clone();
        assert_eq!(merged, GraphIndex::rebuild(&store.graph));
        assert!(store.undo());
        assert_eq!(store.index, index);
        assert!(store.redo());
        assert_eq!(store.index, merged);
    }
}
