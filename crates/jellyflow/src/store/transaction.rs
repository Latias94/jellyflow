use crate::geometry::CanvasPoint;
use crate::ids::{EdgeId, GraphId, NodeId, PortId};
use crate::model::{
    BranchConnectorStyle, BranchLayoutMode, BranchSide, BranchSummary, Edge, EdgeAnchor,
    EdgeEndpoint, EdgeKind, EdgeLabelPlacement, EdgeRoute, Graph, Node, NodeSizing, Port,
    PortCapacity,
};
use crate::policy::{ConnectionEndpoint, ConnectionRejection};

use super::delta::PayloadEq;
use super::history::UndoOp;
use super::source::GraphIndex;
use super::{
    ApplyOutcome, ChangeBatch, ChangeReceipt, ChangeSummary, CommitError, GraphChange,
    GraphCommandTarget, GraphDelta, GraphRevisions, GraphSource, GraphStore, GraphTransaction,
    MergeSelfLoopPolicy, MergeTopologyOptions, MergeTopologyReport, PasteOutcome, StoreError,
    TransactionSource,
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

    #[must_use]
    pub fn with_expected_instance_id(mut self, instance: u64) -> Self {
        self.expected_instance_id = Some(instance);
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
        if self.expected_instance_id.is_some() && self.expected_instance_id != source.instance_id()
        {
            return Err(CommitError::StaleInstance);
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
            base_revisions: None,
            revisions,
            delta,
            summary,
            full_resync: false,
        }
    }

    #[must_use]
    pub const fn with_base_revisions(mut self, base: GraphRevisions) -> Self {
        self.base_revisions = Some(base);
        self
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
            | StoreError::InvalidSummary(_)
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
    /// For panic-safe snapshots, cloning a payload must produce independent mutable state.
    /// Mutations through shared interior state cannot be rolled back.
    pub fn mutate<R>(&mut self, f: impl FnOnce(&mut Graph<N, E, P>) -> R) -> Result<R, StoreError>
    where
        N: PartialEq,
        E: PartialEq,
        P: PartialEq,
    {
        let mut after = self.graph.clone();
        let out = f(&mut after);
        if let Err(errors) = after.validate() {
            return Err(StoreError::Validation(errors.len(), errors));
        }
        if self.graph == after {
            return Ok(out);
        }
        let revisions = super::history::RevisionChanges::between(&self.graph, &after);
        let index = GraphIndex::rebuild(&after);
        let before = std::mem::replace(&mut self.graph, after.clone());
        self.index = index;
        let op = UndoOp::Snapshot {
            revisions,
            before: Box::new(before),
            after: Box::new(after),
        };
        self.bump_revisions_for(&op);
        self.push_undo_op(op, None);
        Ok(out)
    }

    /// Combines trusted store operations in one transaction and one undo entry.
    /// Summary ranges are checked against the final sibling order and wings. Use [`Self::apply_change_batch`] for user commands.
    pub fn transaction<R>(
        &mut self,
        f: impl FnOnce(&mut GraphTransaction<'_, N, E, P>) -> Result<R, StoreError>,
    ) -> Result<R, StoreError> {
        self.try_transaction(f)
    }

    /// Rolls back staged operations on either a store error or a host error.
    pub fn try_transaction<R, Err: From<StoreError>>(
        &mut self,
        f: impl FnOnce(&mut GraphTransaction<'_, N, E, P>) -> Result<R, Err>,
    ) -> Result<R, Err> {
        self.commit_transaction(f, None).map(|(value, _)| value)
    }

    /// Commits an indexed transaction and reports its net changes since the base revisions.
    /// The Clone-only path conservatively counts replaced port payloads as changed.
    pub fn try_transaction_receipt<Err: From<StoreError>>(
        &mut self,
        f: impl FnOnce(&mut GraphTransaction<'_, N, E, P>) -> Result<(), Err>,
    ) -> Result<ApplyOutcome, Err> {
        self.transaction_receipt(f, None)
    }

    /// Compares original and final payloads as well as structural facts, so reverted
    /// data edits do not advance revisions or invalidate redo history.
    pub fn try_transaction_receipt_eq<Err: From<StoreError>>(
        &mut self,
        f: impl FnOnce(&mut GraphTransaction<'_, N, E, P>) -> Result<(), Err>,
    ) -> Result<ApplyOutcome, Err>
    where
        N: PartialEq,
        E: PartialEq,
        P: PartialEq,
    {
        self.transaction_receipt(
            f,
            Some(PayloadEq {
                node: N::eq,
                edge: E::eq,
                port: P::eq,
            }),
        )
    }

    fn transaction_receipt<Err: From<StoreError>>(
        &mut self,
        f: impl FnOnce(&mut GraphTransaction<'_, N, E, P>) -> Result<(), Err>,
        eq: Option<PayloadEq<N, E, P>>,
    ) -> Result<ApplyOutcome, Err> {
        let base = self.revisions;
        let ((), delta) = self.commit_transaction(f, eq)?;
        Ok(match delta {
            None => ApplyOutcome::Noop,
            Some(delta) => ApplyOutcome::Applied(
                ChangeReceipt::new(self.source_id(), self.revisions, delta)
                    .with_base_revisions(base),
            ),
        })
    }

    fn commit_transaction<R, Err: From<StoreError>>(
        &mut self,
        f: impl FnOnce(&mut GraphTransaction<'_, N, E, P>) -> Result<R, Err>,
        eq: Option<PayloadEq<N, E, P>>,
    ) -> Result<(R, Option<GraphDelta>), Err> {
        let mut guard = RollbackGuard(GraphTransaction {
            store: self,
            touched_summary_parents: Default::default(),
            ops: Vec::new(),
        });
        let tx = &mut guard.0;
        let value = f(tx)?;
        tx.prune_reparented(0);
        tx.validate_summaries()?;
        let (delta, revisions) = GraphDelta::from_undo_ops(tx.graph(), &tx.ops, eq);
        // Taking the log disarms the guard, including for a net no-op.
        let ops = std::mem::take(&mut tx.ops);
        if delta.is_empty() && !revisions.content {
            return Ok((value, None));
        }
        let op = UndoOp::Batch { ops, revisions };
        tx.store.bump_revisions_for(&op);
        tx.store.push_undo_op(op, None);
        Ok((value, Some(delta)))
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

// Keep Clone bounds on the private guard rather than the public handle.
struct RollbackGuard<'a, N: Clone, E: Clone, P: Clone>(GraphTransaction<'a, N, E, P>);

impl<N: Clone, E: Clone, P: Clone> Drop for RollbackGuard<'_, N, E, P> {
    fn drop(&mut self) {
        self.0.rollback_to(0);
    }
}

impl<N: Clone, E: Clone, P: Clone> GraphTransaction<'_, N, E, P> {
    fn validate_summaries(&mut self) -> Result<(), StoreError> {
        let mut parents: Vec<_> = self.touched_summary_parents.drain().collect();
        parents.sort_unstable();
        let mut repairs = Vec::new();
        for parent in parents {
            let Some(owners) = self.store.index.summary_children_by_parent.get(&parent) else {
                continue;
            };
            // GraphIndex keeps owners in NodeId order.
            for &owner in owners {
                let summary = self.store.graph.nodes[&owner]
                    .branch_summary
                    .as_ref()
                    .unwrap();
                if !summary.valid_range(owner, self.store) {
                    let after = self.repair_invalid_range(owner, summary)?;
                    repairs.push((owner, after));
                }
            }
        }
        for (owner, after) in repairs {
            self.replace_summary(owner, after, false);
        }
        Ok(())
    }

    // Preserve the single-member move and infallible delete contracts. A
    // separate insertion, reorder or explicit range edit must validate as given.
    fn repair_invalid_range(
        &self,
        owner: NodeId,
        summary: &BranchSummary,
    ) -> Result<Option<BranchSummary>, StoreError> {
        let parent = Some(summary.parent);
        let mut moved = None;
        let mut deleted = false;
        let invalid = StoreError::InvalidSummary(owner);
        for op in &self.ops {
            match op {
                UndoOp::ReparentBranch {
                    node,
                    old_parent,
                    new_parent,
                    ..
                } if *new_parent == parent => {
                    if *old_parent != parent
                        || !summary.targets.contains(node)
                        || moved.is_some_and(|id| id != *node)
                    {
                        return Err(invalid);
                    }
                    moved = Some(*node);
                }
                UndoOp::ReorderSiblings { parent: p, .. } if *p == parent => return Err(invalid),
                UndoOp::AddSubgraph { nodes, .. }
                    if nodes
                        .iter()
                        .any(|n| n.id == owner || n.branch_parent == parent) =>
                {
                    return Err(invalid);
                }
                UndoOp::SetBranchSummary {
                    node,
                    pruned_by_delete,
                    ..
                } if *node == owner => {
                    if !pruned_by_delete {
                        return Err(invalid);
                    }
                    deleted = true;
                }
                UndoOp::Delete {
                    reparented_branches,
                    ..
                } => {
                    deleted |= reparented_branches.iter().any(|r| r.2 == parent);
                }
                _ => {}
            }
        }
        if let Some(id) = moved {
            let mut after = summary.clone();
            after.targets.retain(|&target| target != id);
            if after.valid_range(owner, self.store) {
                return Ok(Some(after));
            }
        } else if deleted {
            return Ok(None);
        }
        Err(invalid)
    }

    fn replace_summary(
        &mut self,
        node: NodeId,
        after: Option<BranchSummary>,
        pruned_by_delete: bool,
    ) {
        let before = self.store.graph.nodes[&node].branch_summary.clone();
        self.touched_summary_parents
            .extend(before.iter().chain(&after).map(|s| s.parent));
        let op = UndoOp::SetBranchSummary {
            node,
            before,
            after,
            pruned_by_delete,
        };
        self.store.apply_redo_op(&op);
        self.ops.push(op);
    }

    // Ranges may be temporarily incomplete. Reconcile once per owner against
    // the final parents so the undo log never retains intermediate target lists.
    fn prune_reparented(&mut self, checkpoint: usize) {
        let mut detached = rustc_hash::FxHashSet::default();
        let mut owners = std::collections::BTreeSet::new();
        for op in &self.ops[checkpoint..] {
            if let UndoOp::ReparentBranch {
                node,
                old_parent: Some(old),
                ..
            } = op
                && self
                    .store
                    .graph
                    .nodes
                    .get(node)
                    .is_some_and(|n| n.branch_parent != Some(*old))
                && detached.insert((*old, *node))
            {
                self.store.for_each_summary_for_target(*node, &mut |id| {
                    owners.insert(id);
                });
            }
        }
        for owner in owners {
            let Some(range) = self.store.graph.nodes[&owner].branch_summary.as_ref() else {
                continue;
            };
            let mut after = range.clone();
            after
                .targets
                .retain(|id| !detached.contains(&(range.parent, *id)));
            if range != &after {
                self.replace_summary(owner, (!after.targets.is_empty()).then_some(after), false);
            }
        }
    }

    fn prune_deleted(&mut self, detached: &[NodeId]) {
        let removed: rustc_hash::FxHashSet<_> = detached.iter().copied().collect();
        let mut owners = std::collections::BTreeSet::new();
        for &node in detached {
            self.store.for_each_summary_for_target(node, &mut |id| {
                owners.insert(id);
            });
            self.store.for_each_branch_summary_child(node, &mut |id| {
                owners.insert(id);
            });
        }
        for owner in owners {
            let mut after = self.store.graph.nodes[&owner]
                .branch_summary
                .clone()
                .unwrap();
            after.targets.retain(|id| !removed.contains(id));
            let attached =
                !after.targets.is_empty() && self.store.graph.nodes.contains_key(&after.parent);
            self.replace_summary(owner, attached.then_some(after), true);
        }
    }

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

    pub fn set_branch_summary(
        &mut self,
        node: NodeId,
        summary: Option<BranchSummary>,
    ) -> Result<bool, StoreError> {
        let record = self
            .store
            .graph
            .nodes
            .get(&node)
            .ok_or(StoreError::MissingNode(node))?;
        if let Some(range) = &summary {
            self.store
                .validate_summary_parent(node, record.branch_parent, range)?;
        }
        if record.branch_summary == summary {
            return Ok(false);
        }
        self.replace_summary(node, summary, false);
        Ok(true)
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
        if let Some(op) = self
            .store
            .exec_reparent_branch(node, parent, sibling_order, side)?
        {
            let UndoOp::ReparentBranch { old_parent, .. } = op else {
                unreachable!()
            };
            self.ops.push(op);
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

    pub fn delete(
        &mut self,
        nodes: impl IntoIterator<Item = NodeId>,
        edges: impl IntoIterator<Item = EdgeId>,
    ) -> ChangeSummary {
        let (summary, op) = self.store.exec_delete(nodes, edges);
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

    /// Consumes a node while keeping the target payload and surviving edge identities.
    /// The explicit loop policy also applies to normally restricted interactive connections.
    pub fn merge_node_topology(
        &mut self,
        source: NodeId,
        target: NodeId,
        options: MergeTopologyOptions,
    ) -> Result<MergeTopologyReport, StoreError> {
        if self.store.policy.is_read_only() {
            return Err(StoreError::ReadOnly);
        }
        let node = self
            .store
            .node(source)
            .ok_or(StoreError::MissingNode(source))?;
        if !self.store.graph.nodes.contains_key(&target) {
            return Err(StoreError::MissingNode(target));
        }
        if !self.store.policy.node_deletable(&node) {
            return Err(StoreError::NotDeletable(source));
        }
        if self.store.branch_has_ancestor(target, source) {
            return Err(StoreError::BranchCycle {
                node: source,
                parent: target,
            });
        }
        let mut report = MergeTopologyReport::default();
        self.store
            .for_each_branch_child(Some(source), &mut |id| report.promoted_children.push(id));
        let checkpoint = self.ops.len();
        if let Err(error) = self.append_children(target, &report.promoted_children) {
            self.rollback_to(checkpoint);
            return Err(error);
        }
        if options.preserve_source_ports {
            self.transfer_ports(source, target, &mut report);
        }
        let mut incident = Vec::new();
        self.store
            .for_each_node_edge(source, &mut |id| incident.push(id));
        let endpoint = |owner, anchor: EdgeAnchor| {
            if owner != source {
                (owner, anchor)
            } else if !options.preserve_source_ports && anchor.port_id().is_some() {
                (target, EdgeAnchor::default())
            } else {
                (target, anchor)
            }
        };
        for id in incident {
            let edge = &self.store.graph.edges[&id];
            let (new_source, new_source_anchor) = endpoint(edge.source, edge.source_anchor);
            let (new_target, new_target_anchor) = endpoint(edge.target, edge.target_anchor);
            if edge.kind == EdgeKind::Structural
                || (new_source == new_target
                    && options.self_loop_policy == MergeSelfLoopPolicy::Remove)
            {
                // Leave these incident to the source for the final deletion.
                continue;
            }
            let op = UndoOp::Reconnect {
                edge: id,
                old_source: edge.source,
                old_source_anchor: edge.source_anchor,
                old_target: edge.target,
                old_target_anchor: edge.target_anchor,
                new_source,
                new_source_anchor,
                new_target,
                new_target_anchor,
                removed: Vec::new(),
            };
            self.store.apply_redo_op(&op);
            self.ops.push(op);
            report.retargeted_edges.push(id);
        }
        report.removed_edges = self.delete([source], []).removed_edges;
        // A contraction can close a longer path even when no self-loop survives.
        // Validate the final adjacency, excluding edges removed by this merge.
        let policy = &self.store.policy;
        if !policy.allow_cycles
            && report.retargeted_edges.iter().any(|&id| {
                let edge = &self.store.graph.edges[&id];
                crate::policy::edge_participates_in_cycle_check(edge.kind, policy)
                    && crate::policy::creates_cycle(
                        self.store,
                        policy,
                        edge.source,
                        edge.target,
                        Some(id),
                        &Default::default(),
                    )
            })
        {
            self.rollback_to(checkpoint);
            return Err(StoreError::ConnectionRejected(
                ConnectionRejection::CycleDetected,
            ));
        }
        Ok(report)
    }

    fn append_children(&mut self, target: NodeId, children: &[NodeId]) -> Result<(), StoreError> {
        if children.is_empty() {
            return Ok(());
        }
        let mut existing = Vec::new();
        self.store.for_each_branch_child(Some(target), &mut |id| {
            existing.push(id);
        });
        let mut last = existing
            .last()
            .map_or(-1, |id| self.store.graph.nodes[id].sibling_order);
        if last.checked_add(children.len() as i64).is_none() {
            // Only renumber existing siblings if the order space is exhausted.
            last = (existing.len() as i64 - 1) * 10;
            self.reorder_siblings(Some(target), existing)?;
        }
        for &child in children {
            last += 1;
            self.reparent_branch(child, Some(target), last, None)?;
        }
        Ok(())
    }

    fn transfer_ports(&mut self, source: NodeId, target: NodeId, report: &mut MergeTopologyReport) {
        let mut keys = std::collections::BTreeSet::new();
        self.store.for_each_node_port(target, &mut |p| {
            keys.insert(p.key.into_owned());
        });
        // Reserve every original name before generating suffixes for collisions.
        let mut collisions = std::collections::BTreeSet::new();
        self.store.for_each_node_port(source, &mut |p| {
            if !keys.insert(p.key.into_owned()) {
                collisions.insert(p.id);
            }
            report.transferred_ports.push(p.id);
        });
        for &port in &report.transferred_ports {
            let old_key = self.store.graph.ports[&port].key.clone();
            let mut new_key = old_key.clone();
            if collisions.contains(&port) {
                let mut suffix = 2;
                loop {
                    new_key = format!("{old_key}_{suffix}");
                    if keys.insert(new_key.clone()) {
                        break;
                    }
                    suffix += 1;
                }
            }
            let op = UndoOp::TransferPort {
                port,
                source,
                target,
                old_key,
                new_key,
            };
            self.store.apply_redo_op(&op);
            self.ops.push(op);
        }
    }

    fn rollback_to(&mut self, checkpoint: usize) {
        while self.ops.len() > checkpoint {
            if let Some(op) = self.ops.pop() {
                self.store.replay_undo(op);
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
        second.label_placement = EdgeLabelPlacement::Auto;
        second.extra_labels.clear();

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
        let op = self.store.exec_insert_connection(edge, &replaced)?;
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
                    let single_pair = incoming.iter().filter(|e| e.kind == e_in.kind).count() == 1
                        && outgoing.iter().filter(|e| e.kind == e_in.kind).count() == 1;
                    let edge = if single_pair {
                        // Keep all incoming style and payload fields, replacing the terminal end.
                        let mut edge = e_in.clone();
                        edge.id = EdgeId::new();
                        edge.source = src.node;
                        edge.source_anchor = src.anchor;
                        edge.target = dst.node;
                        edge.target_anchor = dst.anchor;
                        edge.target_marker = e_out.target_marker;
                        edge.waypoints.extend_from_slice(&e_out.waypoints);
                        edge.extra_labels.extend_from_slice(&e_out.extra_labels);
                        if edge.label.is_none() {
                            edge.label.clone_from(&e_out.label);
                            edge.label_placement = e_out.label_placement;
                        } else if let Some(label) = &e_out.label {
                            edge.extra_labels.push(
                                crate::EdgeLabel::new(label).with_placement(e_out.label_placement),
                            );
                        }
                        edge
                    } else {
                        let mut edge =
                            self.store
                                .new_connection_edge(src, dst, e_in.kind, e_in.data.clone());
                        edge.route = e_in.route;
                        edge
                    };
                    let id = edge.id;
                    self.ops.push(self.store.exec_insert_connection(edge, &[])?);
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

    /// Applies a policy-checked batch and returns the delta relative to this call's entry.
    pub fn apply_changes(&mut self, changes: &[GraphChange]) -> Result<GraphDelta, StoreError> {
        let checkpoint = self.ops.len();
        self.stage_changes(changes)?;
        self.prune_reparented(checkpoint);
        Ok(GraphDelta::from_undo_ops(self.graph(), &self.ops[checkpoint..], None).0)
    }

    fn stage_changes(&mut self, changes: &[GraphChange]) -> Result<(), StoreError> {
        if self.store.policy.is_read_only() {
            return Err(StoreError::ReadOnly);
        }
        let checkpoint = self.ops.len();
        for change in changes {
            if let Err(error) = self.apply_change(change) {
                self.rollback_to(checkpoint);
                return Err(error);
            }
        }
        Ok(())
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
            GraphChange::SetBranchOffset { node, offset } => {
                self.set_branch_offset(*node, *offset)?;
            }
            GraphChange::SetBranchSummary { node, summary } => {
                self.set_branch_summary(*node, summary.clone())?;
            }
            GraphChange::SetBranchConnector { node, connector } => {
                self.set_branch_connector(*node, *connector)?;
            }
            GraphChange::SetBranchLayout { node, layout } => {
                self.set_branch_layout(*node, *layout)?;
            }
            GraphChange::SetBranchSideLocked { node, locked } => {
                self.set_branch_side_locked(*node, *locked)?;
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
            GraphChange::SetEdgeExtraLabels { edge, labels } => {
                if let Some(op) = self.store.exec_set_edge_extra_labels(*edge, labels)? {
                    self.ops.push(op);
                }
            }
            GraphChange::TranslateEdgeExtraLabels { edge, delta } => {
                if let Some(op) = self.store.exec_translate_edge_extra_labels(*edge, *delta)? {
                    self.ops.push(op);
                }
            }
            GraphChange::SetEdgeLabelPlacement { edge, placement } => {
                self.set_edge_label_placement(*edge, *placement)?;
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
        let (_, delta) = self.commit_transaction(|tx| tx.stage_changes(changes), None)?;
        Ok(delta.map_or_else(ChangeSummary::default, |delta| {
            ChangeReceipt::new(self.source_id(), self.revisions, delta).summary
        }))
    }

    /// Validates and atomically applies a command batch as a single undo entry.
    pub fn apply_change_batch(&mut self, batch: &ChangeBatch) -> ApplyOutcome {
        if let Err(error) = batch.validate(self) {
            return ApplyOutcome::Rejected(error);
        }
        self.try_transaction_receipt(|tx| tx.stage_changes(&batch.changes))
            .unwrap_or_else(|error| ApplyOutcome::Rejected(error.into()))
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

    fn paste_is_insert_only(&self) -> bool {
        true
    }

    fn pasted_nodes_have_ports(&self, nodes: &[NodeId]) -> bool {
        nodes
            .iter()
            .any(|id| self.index.node_ports.contains_key(id))
    }

    fn has_graph_clipboard(&self) -> bool {
        self.has_clipboard()
    }

    fn cut_selection(&mut self, batch: &ChangeBatch) -> ApplyOutcome {
        if let Err(error) = batch.validate(self) {
            return ApplyOutcome::Rejected(error);
        }
        let [GraphChange::Delete { nodes, edges }] = batch.changes.as_slice() else {
            return ApplyOutcome::Rejected(CommitError::Validation(
                "cut requires a single deletion".into(),
            ));
        };
        if !edges.is_empty() {
            return ApplyOutcome::Rejected(CommitError::Validation(
                "cut only copies edges internal to the selected nodes".into(),
            ));
        }
        for &id in nodes {
            if !self
                .node(id)
                .is_some_and(|n| self.policy().node_deletable(&n))
            {
                return ApplyOutcome::Rejected(CommitError::NotDeletable(id));
            }
        }
        let clip = self.copy_subgraph(nodes.iter().copied());
        if clip.is_empty() {
            return ApplyOutcome::Noop;
        }
        let outcome = self.apply_change_batch(batch);
        if matches!(outcome, ApplyOutcome::Applied(_)) {
            self.clipboard = Some(clip);
        }
        outcome
    }

    fn duplicate_selection_outcome(
        &mut self,
        nodes: &[NodeId],
        offset: CanvasPoint,
    ) -> PasteOutcome {
        match self.duplicate_nodes(nodes.iter().copied(), offset) {
            Ok((nodes, _)) if nodes.is_empty() => PasteOutcome::Empty,
            Ok((nodes, edges)) => PasteOutcome::Inserted { nodes, edges },
            Err(error) => PasteOutcome::Rejected(error.into()),
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PortDirection;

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
