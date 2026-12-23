use crate::DocumentKey;
use crate::geometry::CanvasPoint;
use crate::ids::{EdgeId, GraphId, NodeId};
use crate::model::EdgeKind;
use crate::policy::ConnectionEndpoint;
use crate::store::delta::TransactionDiff;
use crate::store::{
    ApplyOutcome, ChangeBatch, ChangeReceipt, ChangeSummary, CommitError, ContentDelta,
    DocumentStamp, GraphChange, GraphCommandTarget, GraphDelta, GraphRevisions, GraphSource,
    GraphStore, GraphTransaction, PasteOutcome, StoreError,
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

    /// Pins the content revision observed at read time before queuing a content-dependent edit.
    #[must_use]
    pub const fn with_expected_content_rev(mut self, revision: u64) -> Self {
        self.expected_content_rev = Some(revision);
        self
    }

    /// Pins the document loading and topology. Spatial edits also depend on geometry,
    /// and replacing a label array depends on both its content and geometry.
    #[must_use]
    pub fn with_stamp(mut self, stamp: DocumentStamp) -> Self {
        self.source_id = Some(stamp.key.source_id());
        self.expected_instance_id = stamp.key.instance_id();
        self.expected_topology_rev = stamp.known_revisions().map(|rev| rev.topology);
        if let Some(revisions) = stamp.known_revisions() {
            for change in &self.changes {
                match change {
                    GraphChange::SetEdgeExtraLabels { .. } => {
                        self.expected_content_rev.get_or_insert(revisions.content);
                        self.expected_geometry_rev.get_or_insert(revisions.geometry);
                    }
                    GraphChange::MoveNodes(_)
                    | GraphChange::SetNodesZIndex(_)
                    | GraphChange::ResizeNode { .. }
                    | GraphChange::SetBranchConnector { .. }
                    | GraphChange::SetBranchOffset { .. }
                    | GraphChange::ReparentBranch { .. }
                    | GraphChange::SetEdgeRoute { .. }
                    | GraphChange::SetEdgeLabelPlacement { .. }
                    | GraphChange::TranslateEdgeExtraLabels { .. } => {
                        self.expected_geometry_rev.get_or_insert(revisions.geometry);
                    }
                    _ => {}
                }
            }
        }
        self
    }

    /// Also guard geometry read by the planner, even for a topology-only result.
    #[must_use]
    pub fn with_geometry_stamp(mut self, stamp: DocumentStamp) -> Self {
        if let Some(revisions) = stamp.known_revisions() {
            self.expected_geometry_rev.get_or_insert(revisions.geometry);
        }
        self.with_stamp(stamp)
    }

    /// Also guard content read by the planner.
    #[must_use]
    pub fn with_content_stamp(mut self, stamp: DocumentStamp) -> Self {
        if let Some(revisions) = stamp.known_revisions() {
            self.expected_content_rev.get_or_insert(revisions.content);
        }
        self.with_stamp(stamp)
    }

    /// Checks the document stamp, requested revision preconditions, and the document's editing policy.
    /// A revision precondition requires the source to expose revision counters.
    pub fn validate<S: GraphSource + ?Sized>(&self, source: &S) -> Result<(), CommitError> {
        if source.policy().is_read_only() {
            return Err(CommitError::ReadOnly);
        }
        self.validate_preconditions(source)
    }

    /// Checks only identity and revisions, including for read-only remote observers.
    pub fn validate_preconditions<S: GraphSource + ?Sized>(
        &self,
        source: &S,
    ) -> Result<(), CommitError> {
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
        if self.expected_topology_rev.is_some()
            || self.expected_geometry_rev.is_some()
            || self.expected_content_rev.is_some()
        {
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
            if let Some(expected) = self.expected_content_rev
                && expected != actual.content
            {
                return Err(CommitError::StaleContent {
                    expected,
                    actual: actual.content,
                });
            }
        }
        Ok(())
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }
}

impl ChangeReceipt {
    /// Derives the summary from net changes. For incremental sync and remote animation,
    /// use [Self::from_transition] or supply [Self::with_base_revisions] and the
    /// source's runtime identity via [Self::with_instance_id].
    #[must_use]
    pub fn new(document: GraphId, revisions: GraphRevisions, delta: GraphDelta) -> Self {
        let summary = ChangeSummary {
            changed: !delta.is_empty(),
            added_edges: delta.added_edges.clone(),
            removed_edges: delta.removed_edges.clone(),
            removed_nodes: delta.removed_nodes.clone(),
        };
        Self {
            document,
            instance_id: None,
            content_delta: ContentDelta::default(),
            base_revisions: None,
            revisions,
            delta,
            summary,
            full_resync: false,
        }
    }

    #[must_use]
    pub fn from_transition(
        document: DocumentKey,
        base_revisions: GraphRevisions,
        revisions: GraphRevisions,
        delta: GraphDelta,
    ) -> Self {
        Self::new(document.source_id(), revisions, delta)
            .with_instance_id(document.instance_id())
            .with_base_revisions(base_revisions)
    }

    #[must_use]
    pub const fn document_key(&self) -> DocumentKey {
        DocumentKey::new(self.document, self.instance_id)
    }

    #[must_use]
    pub const fn with_instance_id(mut self, id: Option<u64>) -> Self {
        self.instance_id = id;
        self
    }

    #[must_use]
    pub fn with_content_delta(mut self, delta: ContentDelta) -> Self {
        self.summary.changed = self.full_resync || !self.delta.is_empty() || !delta.is_empty();
        self.content_delta = delta;
        self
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
        // An opaque applied edit can be known to have changed without any precise IDs.
        self.summary.changed =
            full_resync || !self.delta.is_empty() || !self.content_delta.is_empty();
        self.full_resync = full_resync;
        self
    }
}

impl From<StoreError> for CommitError {
    fn from(error: StoreError) -> Self {
        match error {
            StoreError::ReadOnly => Self::ReadOnly,
            StoreError::NotDeletable(node) => Self::NotDeletable(node),
            StoreError::EdgeNotDeletable(edge) => Self::EdgeNotDeletable(edge),
            StoreError::SpliceWouldReplaceEdge { existing_edge } => {
                Self::SpliceWouldReplaceEdge { existing_edge }
            }
            StoreError::ConnectionRejected(reason) => Self::ConnectionRejected(reason),
            StoreError::NotContainer(id) => Self::NotContainer(id),
            StoreError::MissingNode(id) => Self::MissingNode(id),
            StoreError::MissingEdge(id) => Self::MissingEdge(id),
            StoreError::MissingPort(id) => Self::MissingPort(id),
            StoreError::InvalidGeometry => Self::InvalidGeometry,
            StoreError::InvalidSummary(_) => Self::InvalidSummary,
            StoreError::BranchCycle { .. } => Self::BranchCycle,
            StoreError::ContainerCycle { .. } => Self::ContainerCycle,
            StoreError::ReconnectNotAllowed { .. } => Self::ReconnectNotAllowed,
            StoreError::Validation(..) => Self::Validation(error.to_string()),
            _ => Self::Store(error.to_string()),
        }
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
    /// Implicit summary membership reconciliation runs when the outer transaction commits.
    pub fn apply_changes(&mut self, changes: &[GraphChange]) -> Result<GraphDelta, StoreError> {
        let checkpoint = self.ops.len();
        self.stage_changes(changes)?;
        Ok(TransactionDiff::from_undo_ops(self.graph(), &self.ops[checkpoint..], None).delta)
    }

    fn stage_changes(&mut self, changes: &[GraphChange]) -> Result<(), StoreError> {
        if !self.remote && self.store.policy.is_read_only() {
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
            GraphChange::SetNodesZIndex(indices) => {
                self.set_nodes_z_index(indices.iter().copied())?;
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
            GraphChange::SetContainerCollapsed { node, collapsed } => {
                self.set_container_collapsed(*node, *collapsed)?;
            }
            GraphChange::SetNodesMuted { nodes, muted } => {
                self.set_nodes_muted(nodes.iter().copied(), *muted)?;
            }
            GraphChange::SetNodeConnectHandleSides { node, sides } => {
                self.set_node_connect_handle_sides(*node, *sides)?;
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
                if self.remote || self.store.policy.edge_deletable(&facts) {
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
            GraphChange::UngroupContainer { container } => self.ungroup_container(*container)?,
            GraphChange::Delete { nodes, edges } => {
                self.delete(nodes.iter().copied(), edges.iter().copied());
            }
        }
        Ok(())
    }
}

impl<N: Clone, E: Clone + Default, P: Clone> GraphStore<N, E, P> {
    /// Applies trusted remote commands atomically without adding a local undo entry.
    pub fn apply_remote_changes(
        &mut self,
        changes: &[GraphChange],
    ) -> Result<ApplyOutcome, StoreError> {
        self.try_remote_transaction_receipt(|tx| tx.stage_changes(changes))
    }

    /// Checks document/revision guards while bypassing interactive permission locks.
    pub fn apply_remote_batch(&mut self, batch: &ChangeBatch) -> ApplyOutcome {
        if let Err(error) = batch.validate_preconditions(self) {
            return ApplyOutcome::Rejected(error);
        }
        self.apply_remote_changes(&batch.changes)
            .unwrap_or_else(|error| ApplyOutcome::Rejected(error.into()))
    }

    /// Applies unstamped commands atomically. Queued user commands should use a stamped
    /// [`ChangeBatch`] and [`Self::apply_change_batch`].
    pub fn apply_changes(&mut self, changes: &[GraphChange]) -> Result<ChangeSummary, StoreError> {
        let (_, receipt) = self.commit_transaction(|tx| tx.stage_changes(changes), None)?;
        Ok(receipt.map_or_else(ChangeSummary::default, |receipt| receipt.summary))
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

    fn undo_outcome(&mut self) -> crate::UndoOutcome {
        self.undo_receipt()
    }

    fn redo_outcome(&mut self) -> crate::UndoOutcome {
        self.redo_receipt()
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

    fn paste_clipboard_at(&mut self, target_center: CanvasPoint) -> PasteOutcome {
        GraphStore::paste_from_clipboard_at(self, target_center)
    }

    fn duplicate_selection(
        &mut self,
        nodes: &[NodeId],
        offset: CanvasPoint,
    ) -> Option<(Vec<NodeId>, Vec<EdgeId>)> {
        GraphStore::duplicate_nodes(self, nodes.iter().copied(), offset).ok()
    }
}
