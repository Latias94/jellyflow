use crate::geometry::CanvasPoint;
use crate::ids::{EdgeId, GraphId, NodeId, PortId};
use crate::model::{
    BranchSide, Edge, EdgeAnchor, EdgeEndpoint, EdgeKind, EdgeRoute, Graph, Node, NodeSizing, Port,
    PortCapacity,
};
use crate::policy::{ConnectionEndpoint, ConnectionRejection};

use super::history::UndoOp;
use super::source::GraphIndex;
use super::{
    ApplyOutcome, ChangeBatch, ChangeReceipt, ChangeSummary, CommitError, GraphChange,
    GraphCommandTarget, GraphDelta, GraphRevisions, GraphSource, GraphStore, GraphTransaction,
    PasteOutcome, StoreError,
};

impl ChangeBatch {
    #[must_use]
    pub fn new(changes: Vec<GraphChange>) -> Self {
        Self {
            changes,
            ..Self::default()
        }
    }

    #[must_use]
    pub const fn with_source_id(mut self, source_id: GraphId) -> Self {
        self.source_id = Some(source_id);
        self
    }

    #[must_use]
    pub const fn with_expected_topology_rev(mut self, revision: u64) -> Self {
        self.expected_topology_rev = Some(revision);
        self
    }

    #[must_use]
    pub const fn with_expected_geometry_rev(mut self, revision: u64) -> Self {
        self.expected_geometry_rev = Some(revision);
        self
    }

    /// Checks the document stamp, both revision preconditions, and the document's editing policy.
    /// A revision precondition requires the source to expose revision counters.
    pub fn validate<S: GraphSource + ?Sized>(&self, source: &S) -> Result<(), CommitError> {
        if let Some(expected) = self.source_id {
            let actual = source.source_id();
            if expected != actual {
                return Err(CommitError::StaleDocument { expected, actual });
            }
        }
        if self.expected_topology_rev.is_some() || self.expected_geometry_rev.is_some() {
            let actual = source.revisions().ok_or_else(|| {
                CommitError::Validation("target does not expose revision counters".into())
            })?;
            if self
                .expected_topology_rev
                .is_some_and(|rev| rev != actual.topology)
                || self
                    .expected_geometry_rev
                    .is_some_and(|rev| rev != actual.geometry)
            {
                return Err(CommitError::StaleRevision {
                    expected_topology: self.expected_topology_rev,
                    actual_topology: actual.topology,
                    expected_geometry: self.expected_geometry_rev,
                    actual_geometry: actual.geometry,
                });
            }
        }
        if source.policy().is_read_only() {
            return Err(CommitError::ReadOnly);
        }
        Ok(())
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }
}

impl ChangeReceipt {
    /// Creates a receipt for an applied batch, deriving the summary from its net changes.
    #[must_use]
    pub fn new(document: GraphId, revisions: GraphRevisions, delta: GraphDelta) -> Self {
        let summary = ChangeSummary {
            changed: true,
            added_edges: delta.added_edges.clone(),
            removed_edges: delta.removed_edges.clone(),
            removed_nodes: delta.removed_nodes.clone(),
        };
        Self {
            document,
            revisions,
            delta,
            summary,
            full_resync: false,
        }
    }

    /// Marks a receipt for full view synchronization. A target can pass an empty delta if its
    /// storage backend cannot determine the IDs affected by the commit.
    #[must_use]
    pub const fn with_full_resync(mut self, full_resync: bool) -> Self {
        self.full_resync = full_resync;
        self
    }
}

impl From<StoreError> for CommitError {
    fn from(error: StoreError) -> Self {
        match error {
            StoreError::ReadOnly
            | StoreError::ConnectionRejected(ConnectionRejection::ReadOnly) => Self::ReadOnly,
            StoreError::NotDeletable(node) => Self::NotDeletable(node),
            StoreError::SpliceWouldReplaceEdge { existing_edge } => {
                Self::SpliceWouldReplaceEdge { existing_edge }
            }
            StoreError::ConnectionRejected(_)
            | StoreError::InvalidGeometry
            | StoreError::BranchCycle { .. }
            | StoreError::ContainerCycle { .. }
            | StoreError::ReconnectNotAllowed { .. }
            | StoreError::Validation(..) => Self::Validation(error.to_string()),
            _ => Self::Store(error.to_string()),
        }
    }
}

impl<N: Clone, E: Clone, P: Clone> GraphStore<N, E, P> {
    /// Runs a trusted maintenance mutation with structural validation. An unchanged graph leaves
    /// history and revisions intact. The closure's result is returned in both cases.
    pub fn mutate<R>(&mut self, f: impl FnOnce(&mut Graph<N, E, P>) -> R) -> Result<R, StoreError>
    where
        N: PartialEq,
        E: PartialEq,
        P: PartialEq,
    {
        let before = self.graph.clone();
        let out = f(&mut self.graph);
        if let Err(errors) = self.graph.validate() {
            self.graph = before;
            return Err(StoreError::Validation(errors.len(), errors));
        }
        if self.graph == before {
            return Ok(out);
        }
        let after = self.graph.clone();
        self.index = GraphIndex::rebuild(&self.graph);
        let op = UndoOp::Snapshot {
            before: Box::new(before),
            after: Box::new(after),
        };
        self.bump_revisions_for(&op);
        self.push_undo_op(op, None);
        Ok(out)
    }

    /// Combines trusted store operations in one transaction and one undo entry. Individual
    /// operations retain their validation rules. Use [`Self::apply_change_batch`] for user commands.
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
                let mut ops = tx.ops;
                let op = match ops.len() {
                    0 => None,
                    1 => ops.pop(),
                    _ => Some(UndoOp::Batch(ops)),
                };
                if let Some(op) = op {
                    self.bump_revisions_for(&op);
                    self.push_undo_op(op, None);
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
    /// in a single undoable transaction. Occupied ports cannot silently evict unrelated edges.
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
        self.splice_node_onto_edge_with_replacement(edge_id, node_id, in_anchor, out_anchor, false)
    }

    fn splice_node_onto_edge_with_replacement(
        &mut self,
        edge_id: EdgeId,
        node_id: NodeId,
        in_anchor: EdgeAnchor,
        out_anchor: EdgeAnchor,
        allow_replace_existing: bool,
    ) -> Result<(EdgeId, EdgeId), StoreError> {
        if self.store.policy.is_read_only() {
            return Err(StoreError::ReadOnly);
        }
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
        // Both halves must survive the splice, even when replacement of other edges is permitted.
        let first_ports = [original.source_anchor.port_id(), in_anchor.port_id()];
        for port in [out_anchor.port_id(), original.target_anchor.port_id()]
            .into_iter()
            .flatten()
        {
            if first_ports.contains(&Some(port))
                && self
                    .store
                    .graph
                    .ports
                    .get(&port)
                    .is_some_and(|p| p.capacity == PortCapacity::Single)
            {
                return Err(ConnectionRejection::CapacityExceeded(port).into());
            }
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
        let mut first = original.clone();
        first.id = EdgeId::new();
        first.target = node_id;
        first.target_anchor = in_anchor;
        first.waypoints = wp_first;

        let mut second = original;
        second.id = EdgeId::new();
        second.source = node_id;
        second.source_anchor = out_anchor;
        second.waypoints = wp_second;
        second.label = None;

        // Validate against the prospective topology. The second half sees the first as well as
        // any permitted replacements, so cycle checks and domain validators see the combined edit.
        let checkpoint = self.ops.len();
        let attempt = (|| -> Result<(EdgeId, EdgeId), StoreError> {
            self.disconnect(edge_id)?;
            let first_id = self.stage_splice_half(first, allow_replace_existing)?;
            let second_id = self.stage_splice_half(second, allow_replace_existing)?;
            Ok((first_id, second_id))
        })();

        if attempt.is_err() {
            self.rollback_to(checkpoint);
        }
        attempt
    }

    fn stage_splice_half(
        &mut self,
        edge: Edge<E>,
        allow_replace_existing: bool,
    ) -> Result<EdgeId, StoreError> {
        let from = ConnectionEndpoint::new(edge.source, edge.source_anchor);
        let to = ConnectionEndpoint::new(edge.target, edge.target_anchor);
        let (actual_from, actual_to, replaced) =
            self.store.resolve_connection(from, to, edge.kind, None)?;
        if from != actual_from || to != actual_to {
            return Err(ConnectionRejection::IncompatibleDirection.into());
        }
        if !allow_replace_existing && let Some(&existing_edge) = replaced.first() {
            return Err(StoreError::SpliceWouldReplaceEdge { existing_edge });
        }
        let id = edge.id;
        let op = self.store.exec_insert_connection(edge, &replaced);
        self.ops.push(op);
        Ok(id)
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
        if self.store.policy.is_read_only() {
            return Err(StoreError::ReadOnly);
        }
        let node = self
            .store
            .node(node_id)
            .ok_or(StoreError::MissingNode(node_id))?;
        if !self.store.policy.node_deletable(&node) {
            return Err(StoreError::NotDeletable(node_id));
        }

        let mut incoming = Vec::new();
        let mut outgoing = Vec::new();
        self.store.for_each_node_edge(node_id, &mut |edge_id| {
            let Some(edge) = self.store.graph.edges.get(&edge_id) else {
                return;
            };
            if edge.kind == EdgeKind::Reference || edge.source == edge.target {
                return;
            }
            if edge.target == node_id {
                incoming.push(edge.clone());
            } else {
                outgoing.push(edge.clone());
            }
        });

        let checkpoint = self.ops.len();
        let attempt = (|| -> Result<Vec<EdgeId>, StoreError> {
            // Delete promotes both branch children and container members to surviving ancestors.
            let deleted = self.delete([node_id], std::iter::empty());
            if deleted.removed_nodes.is_empty() {
                return Err(StoreError::NotDeletable(node_id));
            }

            let mut bridged = Vec::new();
            for e_out in &outgoing {
                for e_in in &incoming {
                    if e_in.kind != e_out.kind || e_in.source == e_out.target {
                        continue;
                    }
                    let src_ep = ConnectionEndpoint::new(e_in.source, e_in.source_anchor);
                    let dst_ep = ConnectionEndpoint::new(e_out.target, e_out.target_anchor);
                    let (src, dst) = match self
                        .store
                        .resolve_connection(src_ep, dst_ep, e_in.kind, None)
                    {
                        Ok((src, dst, replaced)) if replaced.is_empty() => (src, dst),
                        Ok(_) | Err(StoreError::ConnectionRejected(_)) => continue,
                        Err(other) => return Err(other),
                    };
                    let edge =
                        self.store
                            .new_connection_edge(src, dst, e_in.kind, e_in.data.clone());
                    let id = edge.id;
                    self.ops.push(self.store.exec_insert_connection(edge, &[]));
                    self.set_edge_route(id, e_in.route, None)?;
                    bridged.push(id);
                    break;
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

    fn apply_change(&mut self, change: &GraphChange) -> Result<(), StoreError> {
        match change {
            GraphChange::MoveNodes(moves) => {
                self.move_nodes(moves.iter().copied())?;
            }
            GraphChange::ResizeNode { node, sizing } => {
                self.resize_node(*node, *sizing)?;
            }
            GraphChange::ReparentBranch {
                node,
                parent,
                sibling_order,
                side,
            } => {
                self.reparent_branch(*node, *parent, *sibling_order, *side)?;
            }
            GraphChange::ReorderSiblings {
                parent,
                ordered_nodes,
            } => {
                self.reorder_siblings(*parent, ordered_nodes.clone())?;
            }
            GraphChange::SetContainer { node, container } => {
                self.set_container(*node, *container)?;
            }
            GraphChange::SetCollapsed { node, collapsed } => {
                self.set_collapsed(*node, *collapsed)?;
            }
            GraphChange::SetNodesMuted { nodes, muted } => {
                self.set_nodes_muted(nodes.iter().copied(), *muted)?;
            }
            GraphChange::SetNodesLocked { nodes, locked } => {
                self.set_nodes_locked(nodes.iter().copied(), *locked)?;
            }
            GraphChange::Connect {
                source,
                source_anchor,
                target,
                target_anchor,
                kind,
            } => {
                self.connect(
                    ConnectionEndpoint::new(*source, *source_anchor),
                    ConnectionEndpoint::new(*target, *target_anchor),
                    *kind,
                )?;
            }
            GraphChange::Reconnect {
                edge,
                endpoint,
                node,
                anchor,
            } => {
                self.reconnect(*edge, *endpoint, ConnectionEndpoint::new(*node, *anchor))?;
            }
            GraphChange::Disconnect(edge) => {
                let facts = self
                    .store
                    .edge(*edge)
                    .ok_or(StoreError::MissingEdge(*edge))?;
                if self.store.policy.edge_deletable(&facts) {
                    self.disconnect(*edge)?;
                }
            }
            GraphChange::SpliceNodeOntoEdge {
                edge,
                node,
                in_anchor,
                out_anchor,
                allow_replace_existing,
            } => {
                self.splice_node_onto_edge_with_replacement(
                    *edge,
                    *node,
                    *in_anchor,
                    *out_anchor,
                    *allow_replace_existing,
                )?;
            }
            GraphChange::DissolveNode { node } => {
                self.dissolve_node(*node)?;
            }
            GraphChange::SetEdgeRoute {
                edge,
                route,
                waypoints,
            } => {
                self.set_edge_route(*edge, *route, waypoints.clone())?;
            }
            GraphChange::Delete { nodes, edges } => {
                self.delete(nodes.iter().copied(), edges.iter().copied());
            }
        }
        Ok(())
    }
}

impl<N: Clone, E: Clone + Default, P: Clone> GraphStore<N, E, P> {
    /// Applies unstamped commands atomically. Queued user commands should use a stamped
    /// [`ChangeBatch`] and [`Self::apply_change_batch`].
    pub fn apply_changes(&mut self, changes: &[GraphChange]) -> Result<ChangeSummary, StoreError> {
        if self.policy.is_read_only() {
            return Err(StoreError::ReadOnly);
        }
        self.apply_recorded_changes(changes)
            .map(|receipt| receipt.map_or_else(ChangeSummary::default, |receipt| receipt.summary))
    }

    /// Validates and atomically applies a command batch as a single undo entry.
    pub fn apply_change_batch(&mut self, batch: &ChangeBatch) -> ApplyOutcome {
        if let Err(error) = batch.validate(self) {
            return ApplyOutcome::Rejected(error);
        }
        match self.apply_recorded_changes(&batch.changes) {
            Ok(Some(receipt)) => ApplyOutcome::Applied(receipt),
            Ok(None) => ApplyOutcome::Noop,
            Err(error) => ApplyOutcome::Rejected(error.into()),
        }
    }

    fn apply_recorded_changes(
        &mut self,
        changes: &[GraphChange],
    ) -> Result<Option<ChangeReceipt>, StoreError> {
        let delta = self.transaction(|tx| {
            for change in changes {
                tx.apply_change(change)?;
            }
            let delta = GraphDelta::from_undo_ops(tx.graph(), &tx.ops);
            if delta.as_ref().is_some_and(GraphDelta::is_empty) {
                // Edits inside this batch may cancel each other out.
                tx.ops.clear();
            }
            Ok(delta)
        })?;
        if delta.as_ref().is_some_and(GraphDelta::is_empty) {
            return Ok(None);
        }
        let full_resync = delta.is_none();
        Ok(Some(
            ChangeReceipt::new(self.source_id(), self.revisions, delta.unwrap_or_default())
                .with_full_resync(full_resync),
        ))
    }
}

impl<N: Clone, E: Clone + Default, P: Clone> GraphCommandTarget for GraphStore<N, E, P> {
    fn validate_custom_connection(
        &self,
        source: ConnectionEndpoint,
        target: ConnectionEndpoint,
        kind: EdgeKind,
    ) -> Result<(), String> {
        GraphStore::validate_custom_connection(self, source, target, kind)
    }

    fn apply_change_batch(&mut self, batch: &ChangeBatch) -> ApplyOutcome {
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

    fn paste_clipboard(&mut self, step: CanvasPoint) -> PasteOutcome {
        GraphStore::paste_from_clipboard(self, step)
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
