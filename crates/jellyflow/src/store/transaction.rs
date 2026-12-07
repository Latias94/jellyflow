use crate::geometry::CanvasPoint;
use crate::ids::{EdgeId, NodeId, PortId};
use crate::model::{
    BranchSide, Edge, EdgeAnchor, EdgeEndpoint, EdgeKind, EdgeRoute, Graph, Node, NodeSizing, Port,
    PortCapacity,
};
use crate::policy::{ConnectionEndpoint, ConnectionRejection, GraphPolicy};

use super::history::{RevisionBump, UndoOp};
use super::source::GraphIndex;
use super::{
    ChangeApplyReport, ChangeBatch, ChangeSummary, GraphChange, GraphCommandTarget, GraphStore,
    GraphTransaction, StoreError,
};

impl ChangeBatch {
    #[must_use]
    pub fn new(changes: Vec<GraphChange>, base_topology_rev: Option<u64>) -> Self {
        Self {
            base_topology_rev,
            changes,
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }
}

impl ChangeApplyReport {
    #[must_use]
    pub fn ok(summary: ChangeSummary) -> Self {
        Self {
            applied: summary.changed,
            summary,
            error: None,
        }
    }

    #[must_use]
    pub fn rejected(reason: impl Into<String>) -> Self {
        Self {
            applied: false,
            summary: ChangeSummary::default(),
            error: Some(reason.into()),
        }
    }
}

impl<N: Clone, E: Clone, P: Clone> GraphStore<N, E, P> {
    /// Runs an arbitrary validated mutation as a single undoable step.
    pub fn mutate<R>(&mut self, f: impl FnOnce(&mut Graph<N, E, P>) -> R) -> Result<R, StoreError> {
        let before = self.graph.clone();
        let out = f(&mut self.graph);
        if let Err(errors) = self.graph.validate() {
            self.graph = before;
            return Err(StoreError::Validation(errors.len(), errors));
        }
        let after = self.graph.clone();
        self.index = GraphIndex::rebuild(&self.graph);
        self.push_undo_op(
            UndoOp::Snapshot {
                before: Box::new(before),
                after: Box::new(after),
            },
            None,
        );
        self.bump_revision(RevisionBump::Topology);
        Ok(out)
    }

    /// Executes multiple store mutations as one atomic transaction and one single undo entry.
    pub fn transaction<R>(
        &mut self,
        f: impl FnOnce(&mut GraphTransaction<'_, N, E, P>) -> Result<R, StoreError>,
    ) -> Result<R, StoreError> {
        let mut tx = GraphTransaction {
            store: self,
            ops: Vec::new(),
        };
        match f(&mut tx) {
            Ok(val) => {
                let ops = tx.ops;
                if !ops.is_empty() {
                    let op = if ops.len() == 1 {
                        ops.into_iter().next().unwrap()
                    } else {
                        UndoOp::Batch(ops)
                    };
                    let bump = op.revision_bump();
                    self.push_undo_op(op, None);
                    self.bump_revision(bump);
                }
                Ok(val)
            }
            Err(err) => {
                let ops = tx.ops;
                for op in ops.iter().rev() {
                    self.apply_undo_op(op);
                }
                Err(err)
            }
        }
    }

    /// Atomically splices an existing node `node_id` onto `edge_id` (`A -> B` becomes
    /// `A -> node_id -> B`), preserving the original edge's `kind`, `route`, markers, and `data`
    /// in a single undoable transaction.
    pub fn splice_node_onto_edge(
        &mut self,
        edge_id: EdgeId,
        node_id: NodeId,
        in_anchor: EdgeAnchor,
        out_anchor: EdgeAnchor,
    ) -> Result<(EdgeId, EdgeId), StoreError> {
        self.transaction(|tx| tx.splice_node_onto_edge(edge_id, node_id, in_anchor, out_anchor))
    }

    /// Atomically adds `node` (with optional `ports`) and splices it onto `edge_id` in a single
    /// undoable transaction (ideal for inserting Reroute knots or Shader nodes directly onto a wire).
    pub fn insert_node_onto_edge(
        &mut self,
        edge_id: EdgeId,
        node: Node<N>,
        ports: impl IntoIterator<Item = Port<P>>,
        in_anchor: EdgeAnchor,
        out_anchor: EdgeAnchor,
    ) -> Result<(NodeId, EdgeId, EdgeId), StoreError> {
        self.transaction(|tx| tx.insert_node_onto_edge(edge_id, node, ports, in_anchor, out_anchor))
    }

    /// Atomically removes `node_id` and bridges its compatible upstream inputs directly to its
    /// downstream outputs in a single undoable transaction (the exact inverse of
    /// [`Self::splice_node_onto_edge`], matching Blender/Houdini `Ctrl+X` Dissolve).
    ///
    /// Any branch children and container members owned by `node_id` are promoted cleanly to
    /// `node_id`'s parent/container before deletion. Returns the newly created bridge edge IDs.
    pub fn dissolve_node(&mut self, node_id: NodeId) -> Result<Vec<EdgeId>, StoreError> {
        self.transaction(|tx| tx.dissolve_node(node_id))
    }
}

impl<N: Clone, E: Clone, P: Clone> GraphTransaction<'_, N, E, P> {
    #[must_use]
    pub fn graph(&self) -> &Graph<N, E, P> {
        &self.store.graph
    }

    pub fn add_node_with_ports(
        &mut self,
        node: Node<N>,
        ports: impl IntoIterator<Item = Port<P>>,
    ) -> Result<NodeId, StoreError> {
        let (id, op) = self.store.exec_add_node_with_ports(node, ports)?;
        self.ops.push(op);
        Ok(id)
    }

    pub fn add_port(&mut self, port: Port<P>) -> Result<PortId, StoreError> {
        let (id, op) = self.store.exec_add_port(port)?;
        self.ops.push(op);
        Ok(id)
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

    pub fn resize_node(&mut self, id: NodeId, sizing: NodeSizing) -> Result<bool, StoreError> {
        if let Some(op) = self.store.exec_resize_node(id, sizing)? {
            self.ops.push(op);
            return Ok(true);
        }
        Ok(false)
    }

    pub fn reparent_branch(
        &mut self,
        node: NodeId,
        parent: Option<NodeId>,
        sibling_order: i64,
        side: Option<BranchSide>,
    ) -> Result<bool, StoreError> {
        if let Some(op) = self
            .store
            .exec_reparent_branch(node, parent, sibling_order, side)?
        {
            self.ops.push(op);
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

    pub fn set_collapsed(&mut self, node: NodeId, collapsed: bool) -> Result<bool, StoreError> {
        if let Some(op) = self.store.exec_set_collapsed(node, collapsed)? {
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

    /// Overrides both drag and resize permissions as part of this transaction.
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
        let ((id, replaced), op) = self.store.exec_connect_with_data(a, b, kind, data)?;
        self.ops.push(op);
        Ok((id, replaced))
    }

    pub fn reconnect(
        &mut self,
        edge_id: EdgeId,
        endpoint: EdgeEndpoint,
        target: ConnectionEndpoint,
    ) -> Result<Vec<EdgeId>, StoreError> {
        let (replaced, op) = self.store.exec_reconnect(edge_id, endpoint, target)?;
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

    pub fn delete(
        &mut self,
        nodes: impl IntoIterator<Item = NodeId>,
        edges: impl IntoIterator<Item = EdgeId>,
    ) -> ChangeSummary {
        let (summary, op) = self.store.exec_delete(nodes, edges);
        if let Some(op) = op {
            self.ops.push(op);
        }
        summary
    }

    fn rollback_to(&mut self, checkpoint: usize) {
        while self.ops.len() > checkpoint {
            if let Some(op) = self.ops.pop() {
                self.store.apply_undo_op(&op);
            }
        }
    }

    /// Atomically splices existing `node_id` onto `edge_id` inside this transaction.
    ///
    /// On any validation or connection error, all intermediate mutations performed by this call
    /// are rolled back cleanly without disturbing earlier operations in an outer transaction.
    pub fn splice_node_onto_edge(
        &mut self,
        edge_id: EdgeId,
        node_id: NodeId,
        in_anchor: EdgeAnchor,
        out_anchor: EdgeAnchor,
    ) -> Result<(EdgeId, EdgeId), StoreError> {
        let original = self
            .store
            .graph
            .edges
            .get(&edge_id)
            .cloned()
            .ok_or(StoreError::MissingEdge(edge_id))?;
        let mid_pos = self
            .store
            .graph
            .nodes
            .get(&node_id)
            .ok_or(StoreError::MissingNode(node_id))?
            .pos;
        if original.source == node_id || original.target == node_id {
            return Err(StoreError::ConnectionRejected(
                ConnectionRejection::SelfLoop(node_id),
            ));
        }
        // Reject reusing the exact same Single-capacity port for both incoming and outgoing halves.
        if let (EdgeAnchor::Port(in_pid), EdgeAnchor::Port(out_pid)) = (in_anchor, out_anchor)
            && in_pid == out_pid
            && self
                .store
                .graph
                .ports
                .get(&in_pid)
                .is_some_and(|p| p.capacity == PortCapacity::Single)
        {
            return Err(StoreError::ConnectionRejected(
                ConnectionRejection::CapacityExceeded(in_pid),
            ));
        }

        let src_pos = self
            .store
            .graph
            .nodes
            .get(&original.source)
            .map_or(mid_pos, |n| n.pos);
        let dst_pos = self
            .store
            .graph
            .nodes
            .get(&original.target)
            .map_or(mid_pos, |n| n.pos);
        let (wp_first, wp_second) =
            split_waypoints_for_splice(&original.waypoints, src_pos, dst_pos, mid_pos);

        let checkpoint = self.ops.len();
        let attempt = (|| -> Result<(EdgeId, EdgeId), StoreError> {
            let _ = self.disconnect(edge_id)?;
            let (first_id, _) = self.connect_with_data(
                ConnectionEndpoint::new(original.source, original.source_anchor),
                ConnectionEndpoint::new(node_id, in_anchor),
                original.kind,
                original.data.clone(),
            )?;
            if let Some(e1) = self.store.graph.edges.get_mut(&first_id) {
                e1.route = original.route;
                e1.waypoints = wp_first;
                e1.source_marker = original.source_marker;
                e1.target_marker = original.target_marker;
                e1.label = original.label.clone();
                e1.deletable = original.deletable;
                e1.reconnectable = original.reconnectable;
                e1.interaction_width = original.interaction_width;
                e1.z_index = original.z_index;
                if let Some(UndoOp::Connect { added, .. }) = self.ops.last_mut() {
                    *added = e1.clone();
                }
            }
            let (second_id, replaced2) = self.connect_with_data(
                ConnectionEndpoint::new(node_id, out_anchor),
                ConnectionEndpoint::new(original.target, original.target_anchor),
                original.kind,
                original.data.clone(),
            )?;
            if replaced2.contains(&first_id) {
                let err_port = out_anchor
                    .port_id()
                    .or_else(|| in_anchor.port_id())
                    .unwrap_or_default();
                return Err(StoreError::ConnectionRejected(
                    ConnectionRejection::CapacityExceeded(err_port),
                ));
            }
            if let Some(e2) = self.store.graph.edges.get_mut(&second_id) {
                e2.route = original.route;
                e2.waypoints = wp_second;
                e2.source_marker = original.source_marker;
                e2.target_marker = original.target_marker;
                e2.deletable = original.deletable;
                e2.reconnectable = original.reconnectable;
                e2.interaction_width = original.interaction_width;
                e2.z_index = original.z_index;
                if let Some(UndoOp::Connect { added, .. }) = self.ops.last_mut() {
                    *added = e2.clone();
                }
            }
            Ok((first_id, second_id))
        })();

        if attempt.is_err() {
            self.rollback_to(checkpoint);
        }
        attempt
    }

    /// Atomically inserts `node` with `ports` onto `edge_id` inside this transaction.
    ///
    /// Rolls back both the newly added node/ports and any partial splice on error.
    pub fn insert_node_onto_edge(
        &mut self,
        edge_id: EdgeId,
        node: Node<N>,
        ports: impl IntoIterator<Item = Port<P>>,
        in_anchor: EdgeAnchor,
        out_anchor: EdgeAnchor,
    ) -> Result<(NodeId, EdgeId, EdgeId), StoreError> {
        let checkpoint = self.ops.len();
        let attempt = (|| -> Result<(NodeId, EdgeId, EdgeId), StoreError> {
            let node_id = self.add_node_with_ports(node, ports)?;
            let (e1, e2) = self.splice_node_onto_edge(edge_id, node_id, in_anchor, out_anchor)?;
            Ok((node_id, e1, e2))
        })();
        if attempt.is_err() {
            self.rollback_to(checkpoint);
        }
        attempt
    }

    /// Atomically removes `node_id`, promotes any branch children and container members to its
    /// parent/container, and bridges compatible incoming `Flow`/`Structural` edges directly to
    /// outgoing edges of matching kind.
    ///
    /// Rolls back cleanly to its checkpoint on any unexpected error.
    pub fn dissolve_node(&mut self, node_id: NodeId) -> Result<Vec<EdgeId>, StoreError> {
        let node = self
            .store
            .graph
            .nodes
            .get(&node_id)
            .cloned()
            .ok_or(StoreError::MissingNode(node_id))?;

        let mut incoming: Vec<Edge<E>> = self
            .store
            .graph
            .edges
            .values()
            .filter(|e| e.target == node_id && e.source != node_id && e.kind != EdgeKind::Reference)
            .cloned()
            .collect();
        incoming.sort_by_key(|e| e.id);

        let mut outgoing: Vec<Edge<E>> = self
            .store
            .graph
            .edges
            .values()
            .filter(|e| e.source == node_id && e.target != node_id && e.kind != EdgeKind::Reference)
            .cloned()
            .collect();
        outgoing.sort_by_key(|e| e.id);

        let mut branch_children: Vec<(NodeId, i64, BranchSide)> = self
            .store
            .graph
            .nodes
            .values()
            .filter(|n| n.branch_parent == Some(node_id))
            .map(|n| (n.id, n.sibling_order, n.branch_side))
            .collect();
        branch_children.sort_by_key(|&(id, order, _)| (order, id));

        let mut container_members: Vec<NodeId> = self
            .store
            .graph
            .nodes
            .values()
            .filter(|n| n.container == Some(node_id))
            .map(|n| n.id)
            .collect();
        container_members.sort();

        let checkpoint = self.ops.len();
        let attempt = (|| -> Result<Vec<EdgeId>, StoreError> {
            for (child_id, sibling_order, side) in branch_children {
                self.reparent_branch(child_id, node.branch_parent, sibling_order, Some(side))?;
            }
            for member_id in container_members {
                self.set_container(member_id, node.container)?;
            }
            let _ = self.delete([node_id], std::iter::empty());

            let mut bridged = Vec::new();
            for e_out in &outgoing {
                for e_in in &incoming {
                    if e_in.kind != e_out.kind || e_in.source == e_out.target {
                        continue;
                    }
                    let src_ep = ConnectionEndpoint::new(e_in.source, e_in.source_anchor);
                    let dst_ep = ConnectionEndpoint::new(e_out.target, e_out.target_anchor);
                    match self.connect_with_data(src_ep, dst_ep, e_in.kind, e_in.data.clone()) {
                        Ok((new_eid, _)) => {
                            let _ = self.set_edge_route(new_eid, e_in.route, None);
                            bridged.push(new_eid);
                            break;
                        }
                        Err(StoreError::ConnectionRejected(_)) => continue,
                        Err(other) => return Err(other),
                    }
                }
            }
            Ok(bridged)
        })();
        if attempt.is_err() {
            self.rollback_to(checkpoint);
        }
        attempt
    }
}

impl<N: Clone, E: Clone + Default, P: Clone> GraphTransaction<'_, N, E, P> {
    pub fn connect(
        &mut self,
        a: ConnectionEndpoint,
        b: ConnectionEndpoint,
        kind: EdgeKind,
    ) -> Result<(EdgeId, Vec<EdgeId>), StoreError> {
        self.connect_with_data(a, b, kind, E::default())
    }
}

impl<N: Clone, E: Clone + Default, P: Clone> GraphStore<N, E, P> {
    /// Atomically applies a slice of [`GraphChange`] items as a single undo entry.
    pub fn apply_changes(&mut self, changes: &[GraphChange]) -> Result<ChangeSummary, StoreError> {
        self.transaction(|tx| {
            let mut total = ChangeSummary::default();
            for change in changes {
                match change {
                    GraphChange::MoveNodes(moves) => {
                        if tx.move_nodes(moves.iter().copied())? {
                            total.changed = true;
                        }
                    }
                    GraphChange::ResizeNode { node, sizing } => {
                        if tx.resize_node(*node, *sizing)? {
                            total.changed = true;
                        }
                    }
                    GraphChange::ReparentBranch {
                        node,
                        parent,
                        sibling_order,
                        side,
                    } => {
                        if tx.reparent_branch(*node, *parent, *sibling_order, *side)? {
                            total.changed = true;
                        }
                    }
                    GraphChange::ReorderSiblings {
                        parent,
                        ordered_nodes,
                    } => {
                        if tx.reorder_siblings(*parent, ordered_nodes.clone())? {
                            total.changed = true;
                        }
                    }
                    GraphChange::SetContainer { node, container } => {
                        if tx.set_container(*node, *container)? {
                            total.changed = true;
                        }
                    }
                    GraphChange::SetCollapsed { node, collapsed } => {
                        if tx.set_collapsed(*node, *collapsed)? {
                            total.changed = true;
                        }
                    }
                    GraphChange::SetNodesMuted { nodes, muted } => {
                        total.changed |= tx.set_nodes_muted(nodes.iter().copied(), *muted)?;
                    }
                    GraphChange::SetNodesLocked { nodes, locked } => {
                        total.changed |= tx.set_nodes_locked(nodes.iter().copied(), *locked)?;
                    }
                    GraphChange::Connect {
                        source,
                        source_anchor,
                        target,
                        target_anchor,
                        kind,
                    } => {
                        let (added, replaced) = tx.connect(
                            ConnectionEndpoint::new(*source, *source_anchor),
                            ConnectionEndpoint::new(*target, *target_anchor),
                            *kind,
                        )?;
                        total.changed = true;
                        total.added_edges.push(added);
                        total.removed_edges.extend(replaced);
                    }
                    GraphChange::Reconnect {
                        edge,
                        endpoint,
                        node,
                        anchor,
                    } => {
                        let before_len = tx.ops.len();
                        let replaced = tx.reconnect(
                            *edge,
                            *endpoint,
                            ConnectionEndpoint::new(*node, *anchor),
                        )?;
                        if tx.ops.len() > before_len {
                            total.changed = true;
                        }
                        total.removed_edges.extend(replaced);
                    }
                    GraphChange::Disconnect(edge) => {
                        tx.disconnect(*edge)?;
                        total.changed = true;
                        total.removed_edges.push(*edge);
                    }
                    GraphChange::SpliceNodeOntoEdge {
                        edge,
                        node,
                        in_anchor,
                        out_anchor,
                    } => {
                        let (e1, e2) =
                            tx.splice_node_onto_edge(*edge, *node, *in_anchor, *out_anchor)?;
                        total.changed = true;
                        total.removed_edges.push(*edge);
                        total.added_edges.push(e1);
                        total.added_edges.push(e2);
                    }
                    GraphChange::DissolveNode { node } => {
                        let bridged = tx.dissolve_node(*node)?;
                        total.changed = true;
                        total.removed_nodes.push(*node);
                        total.added_edges.extend(bridged);
                    }
                    GraphChange::SetEdgeRoute {
                        edge,
                        route,
                        waypoints,
                    } => {
                        if tx.set_edge_route(*edge, *route, waypoints.clone())? {
                            total.changed = true;
                        }
                    }
                    GraphChange::Delete { nodes, edges } => {
                        let sub = tx.delete(nodes.iter().copied(), edges.iter().copied());
                        if sub.changed {
                            total.changed = true;
                            total.removed_nodes.extend(sub.removed_nodes);
                            total.removed_edges.extend(sub.removed_edges);
                        }
                    }
                }
            }
            Ok(total)
        })
    }

    /// Applies a revision-checked [`ChangeBatch`], returning a structured [`ChangeApplyReport`].
    pub fn apply_change_batch(&mut self, batch: &ChangeBatch) -> ChangeApplyReport {
        if let Some(expected) = batch.base_topology_rev
            && expected != self.revisions.topology
        {
            return ChangeApplyReport::rejected(
                StoreError::StaleRevision {
                    expected,
                    actual: self.revisions.topology,
                }
                .to_string(),
            );
        }
        match self.apply_changes(&batch.changes) {
            Ok(summary) => ChangeApplyReport::ok(summary),
            Err(err) => ChangeApplyReport::rejected(err.to_string()),
        }
    }
}

impl<N: Clone, E: Clone + Default, P: Clone> GraphCommandTarget for GraphStore<N, E, P> {
    fn policy(&self) -> GraphPolicy {
        GraphStore::policy(self)
    }

    fn validate_custom_connection(
        &self,
        source: ConnectionEndpoint,
        target: ConnectionEndpoint,
        kind: EdgeKind,
    ) -> Result<(), String> {
        GraphStore::validate_custom_connection(self, source, target, kind)
    }

    fn apply_change_batch(&mut self, batch: &ChangeBatch) -> ChangeApplyReport {
        GraphStore::apply_change_batch(self, batch)
    }

    fn undo(&mut self) -> bool {
        GraphStore::undo(self)
    }

    fn redo(&mut self) -> bool {
        GraphStore::redo(self)
    }

    fn copy_selection(&mut self, nodes: &[NodeId]) -> bool {
        GraphStore::copy_to_clipboard(self, nodes.iter().copied())
    }

    fn paste_clipboard(&mut self, offset: CanvasPoint) -> Option<(Vec<NodeId>, Vec<EdgeId>)> {
        GraphStore::paste_from_clipboard(self, offset).ok()
    }

    fn duplicate_selection(
        &mut self,
        nodes: &[NodeId],
        offset: CanvasPoint,
    ) -> Option<(Vec<NodeId>, Vec<EdgeId>)> {
        GraphStore::duplicate_nodes(self, nodes.iter().copied(), offset).ok()
    }
}

fn split_waypoints_for_splice(
    waypoints: &[CanvasPoint],
    src: CanvasPoint,
    dst: CanvasPoint,
    mid: CanvasPoint,
) -> (Vec<CanvasPoint>, Vec<CanvasPoint>) {
    if waypoints.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let mut best_seg = 0_usize;
    let mut best_dist_sq = f64::INFINITY;
    let seg_count = waypoints.len() + 1;
    for seg in 0..seg_count {
        let a = if seg == 0 { src } else { waypoints[seg - 1] };
        let b = if seg == waypoints.len() {
            dst
        } else {
            waypoints[seg]
        };
        let d2 = point_to_segment_dist_sq(mid, a, b);
        if d2 < best_dist_sq {
            best_dist_sq = d2;
            best_seg = seg;
        }
    }
    (
        waypoints[..best_seg].to_vec(),
        waypoints[best_seg..].to_vec(),
    )
}

fn point_to_segment_dist_sq(p: CanvasPoint, a: CanvasPoint, b: CanvasPoint) -> f64 {
    let ax = f64::from(a.x);
    let ay = f64::from(a.y);
    let bx = f64::from(b.x);
    let by = f64::from(b.y);
    let px = f64::from(p.x);
    let py = f64::from(p.y);
    let abx = bx - ax;
    let aby = by - ay;
    let len_sq = abx * abx + aby * aby;
    let t = if len_sq <= f64::EPSILON {
        0.0
    } else {
        (((px - ax) * abx + (py - ay) * aby) / len_sq).clamp(0.0, 1.0)
    };
    let dx = px - (ax + abx * t);
    let dy = py - (ay + aby * t);
    dx * dx + dy * dy
}
