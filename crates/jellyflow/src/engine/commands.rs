use crate::{
    ApplyOutcome, CanvasEffects, CanvasEvent, CanvasPoint, ChangeBatch, ChangeReceipt,
    DropCommitOutcome, DropIntent, DropRequest, GraphChange, GraphCommandTarget, GraphDelta,
    GraphSource, NodeId, PasteOutcome,
};

use super::{CanvasEngine, DocumentStamp};

impl DocumentStamp {
    pub(super) fn stamp(self, batch: &mut ChangeBatch, geometry: bool) {
        batch.source_id = Some(self.id);
        batch.expected_topology_rev = self.revisions.map(|rev| rev.topology);
        if geometry && let Some(revisions) = self.revisions {
            batch
                .expected_geometry_rev
                .get_or_insert(revisions.geometry);
        }
    }
}

fn changes_geometry(batch: &ChangeBatch) -> bool {
    batch.changes.iter().any(|change| {
        matches!(
            change,
            GraphChange::MoveNodes(_)
                | GraphChange::ResizeNode { .. }
                | GraphChange::SetBranchOffset { .. }
                | GraphChange::ReparentBranch { .. }
                | GraphChange::SetEdgeRoute { .. }
        )
    })
}

fn semantic_drop<S: GraphSource + ?Sized>(
    target: &S,
    intent: DropIntent,
    receipt: &ChangeReceipt,
    extended: bool,
) -> bool {
    match intent {
        DropIntent::SpliceEdge { edge, .. } => {
            target.edge(edge).is_none()
                && (receipt.full_resync || receipt.delta.removed_edges.contains(&edge))
        }
        DropIntent::MergeInto { .. } => extended,
        _ => true,
    }
}

/// Adapt legacy, read-only hooks to the atomic drop protocol until hosts migrate.
pub(super) fn legacy_drop<T: GraphCommandTarget + ?Sized>(
    target: &mut T,
    request: DropRequest,
    hook: &mut impl FnMut(&T, &CanvasEvent, &mut ChangeBatch) -> Result<(), crate::CommitError>,
) -> DropCommitOutcome {
    let event = request.event();
    let mut batch = request.default_batch;
    let original = batch.changes.len();
    let required = (
        batch.source_id,
        batch.expected_topology_rev,
        batch.expected_geometry_rev,
    );
    if let Err(error) = hook(target, &event, &mut batch) {
        return DropCommitOutcome::Rejected(error);
    }
    if batch.is_empty() {
        return if original == 0 {
            DropCommitOutcome::Unhandled
        } else {
            DropCommitOutcome::Noop
        };
    }
    // A legacy hook may replace the batch. Never weaken its spatial precondition.
    batch.source_id = batch.source_id.or(required.0);
    batch.expected_topology_rev = batch.expected_topology_rev.or(required.1);
    batch.expected_geometry_rev = batch.expected_geometry_rev.or(required.2);
    if let Err(error) = batch.validate(target) {
        return DropCommitOutcome::Rejected(error);
    }
    match target.apply_change_batch(&batch) {
        ApplyOutcome::Applied(receipt) => DropCommitOutcome::Committed {
            semantic_completed: semantic_drop(
                target,
                request.preview.intent,
                &receipt,
                batch.changes.len() > original,
            ),
            receipt,
        },
        ApplyOutcome::Noop => DropCommitOutcome::Noop,
        ApplyOutcome::Rejected(error) => DropCommitOutcome::Rejected(error),
    }
}

impl CanvasEngine {
    /// Applies programmatic graph commands as one batch stamped against the current document.
    pub fn command<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &mut T,
        changes: Vec<GraphChange>,
    ) -> ApplyOutcome {
        self.sync(target);
        let mut batch = ChangeBatch::new(changes);
        let geometry = changes_geometry(&batch);
        DocumentStamp::from_source(target).stamp(&mut batch, geometry);
        self.submit_batch(target, &batch)
    }

    /// Dissolves a node in one undoable command.
    pub fn dissolve_node<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &mut T,
        node: NodeId,
    ) -> ApplyOutcome {
        self.command(target, vec![GraphChange::DissolveNode { node }])
    }

    pub fn set_nodes_muted<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &mut T,
        nodes: Vec<NodeId>,
        muted: bool,
    ) -> ApplyOutcome {
        self.command(target, vec![GraphChange::SetNodesMuted { nodes, muted }])
    }

    pub fn set_nodes_locked<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &mut T,
        nodes: Vec<NodeId>,
        locked: bool,
    ) -> ApplyOutcome {
        self.command(target, vec![GraphChange::SetNodesLocked { nodes, locked }])
    }

    pub(super) fn resolve_changes<T, F>(
        &mut self,
        target: &mut T,
        effects: &mut CanvasEffects,
        stamp: DocumentStamp,
        on_drop: &mut F,
    ) where
        T: GraphCommandTarget + ?Sized,
        F: FnMut(&mut T, DropRequest) -> DropCommitOutcome,
    {
        let mut batch = std::mem::take(&mut effects.batch);
        let request = effects
            .events
            .iter()
            .find(|event| matches!(event, CanvasEvent::DropRequested { .. }));
        if batch.is_empty() && request.is_none() {
            return;
        }
        let spatial = request.is_some()
            || changes_geometry(&batch)
            || effects.events.iter().any(|event| {
                matches!(
                    event,
                    CanvasEvent::EdgesCut { .. } | CanvasEvent::BranchesDetached { .. }
                )
            });
        stamp.stamp(&mut batch, spatial);
        let mut committed = None;
        let outcome = if let Some(CanvasEvent::DropRequested {
            preview,
            drag_roots,
            dragging_nodes,
            drag_delta,
            raw_delta,
            external_payload_id,
        }) = request
        {
            effects.drop_handled = true;
            let result = match batch.validate(target) {
                Err(err) => {
                    // An invalid spatial request must never reach a host fallback.
                    effects.events.retain(|event| {
                        !matches!(
                            event,
                            CanvasEvent::DropRequested { .. }
                                | CanvasEvent::BranchesDetached { .. }
                        )
                    });
                    self.report_outcome(effects, ApplyOutcome::Rejected(err));
                    return;
                }
                Ok(()) => on_drop(
                    target,
                    DropRequest::new(
                        *preview,
                        drag_roots.clone(),
                        dragging_nodes.clone(),
                        *drag_delta,
                        *raw_delta,
                        external_payload_id.clone(),
                        batch.clone(),
                    ),
                ),
            };
            let (outcome, completed) = match result {
                DropCommitOutcome::Unhandled if external_payload_id.is_some() => {
                    effects.drop_handled = false;
                    (ApplyOutcome::Noop, false)
                }
                DropCommitOutcome::Unhandled => {
                    let outcome = self.submit_batch(target, &batch);
                    let done = matches!(
                        &outcome, ApplyOutcome::Applied(receipt)
                            if semantic_drop(target, preview.intent, receipt, false)
                    );
                    (outcome, done)
                }
                DropCommitOutcome::Committed {
                    receipt,
                    semantic_completed,
                } => {
                    self.sync_receipt(target, &receipt);
                    (ApplyOutcome::Applied(receipt), semantic_completed)
                }
                DropCommitOutcome::Noop => (ApplyOutcome::Noop, false),
                DropCommitOutcome::Rejected(error) => (ApplyOutcome::Rejected(error), false),
            };
            if completed {
                committed = Some(CanvasEvent::DropCommitted {
                    preview: *preview,
                    drag_roots: drag_roots.clone(),
                    dragging_nodes: dragging_nodes.clone(),
                    external_payload_id: external_payload_id.clone(),
                });
            }
            outcome
        } else {
            self.submit_batch(target, &batch)
        };
        effects.events.retain_mut(|event| match event {
            CanvasEvent::EdgesCut { edges } => {
                let ApplyOutcome::Applied(receipt) = &outcome else {
                    return false;
                };
                edges.retain(|edge| {
                    if receipt.full_resync {
                        target.edge(*edge).is_none()
                    } else {
                        receipt.delta.removed_edges.contains(edge)
                    }
                });
                !edges.is_empty()
            }
            CanvasEvent::BranchesDetached { nodes } => {
                nodes.retain(|&id| target.node(id).is_some_and(|n| n.branch_parent.is_none()));
                matches!(outcome, ApplyOutcome::Applied(_)) && !nodes.is_empty()
            }
            _ => true,
        });
        effects.events.extend(committed);
        self.report_outcome(effects, outcome);
    }

    fn submit_batch<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &mut T,
        batch: &ChangeBatch,
    ) -> ApplyOutcome {
        if batch.is_empty() {
            return ApplyOutcome::Noop;
        }
        if let Err(error) = batch.validate(target) {
            return ApplyOutcome::Rejected(error);
        }
        let outcome = target.apply_change_batch(batch);
        if let ApplyOutcome::Applied(receipt) = &outcome {
            self.sync_receipt(target, receipt);
        }
        outcome
    }

    fn sync_receipt<S: GraphSource + ?Sized>(&mut self, target: &S, receipt: &ChangeReceipt) {
        let current = DocumentStamp::from_source(target);
        if self.document != Some(current.id) {
            self.sync(target);
            return;
        }
        self.prune_layout_roots(target);
        let continuous = !receipt.full_resync
            && receipt.document == current.id
            && current.revisions == Some(receipt.revisions)
            && self.synced_revisions.is_some()
            && receipt.base_revisions == self.synced_revisions;
        if continuous {
            self.view.sync_delta(target, &receipt.delta);
        } else {
            self.view.resync_graph(target);
        }
        self.spatial_stamp = Some(current.spatial_key());
        self.synced_revisions = current.revisions;
        self.refresh_drop_preview(target);
        self.invalidate_frame();
        self.prune_transients(target);
    }

    pub(super) fn report_outcome(&self, effects: &mut CanvasEffects, outcome: ApplyOutcome) {
        match &outcome {
            ApplyOutcome::Applied(_) => effects.redraw = true,
            ApplyOutcome::Rejected(error) => effects
                .events
                .push(CanvasEvent::MutationRejected(error.clone())),
            ApplyOutcome::Noop => {}
        }
        effects.apply_outcome = Some(outcome);
    }

    pub(super) fn history_command<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &mut T,
        undo: bool,
    ) -> CanvasEffects {
        let mut effects = self.cancel_gesture();
        self.clear_view_layout_overrides(None, false);
        self.layout_animator.clear();
        let outcome = if if undo { target.undo() } else { target.redo() } {
            let receipt = ChangeReceipt::new(
                target.source_id(),
                target.revisions().unwrap_or_default(),
                GraphDelta::default(),
            )
            .with_full_resync(true);
            self.sync_receipt(target, &receipt);
            ApplyOutcome::Applied(receipt)
        } else {
            ApplyOutcome::Noop
        };
        self.view.prune_node_selection();
        self.report_outcome(&mut effects, outcome);
        effects
    }

    pub(super) fn clipboard_command<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &mut T,
        duplicate: bool,
    ) -> CanvasEffects {
        const PASTE_STEP: CanvasPoint = CanvasPoint::new(24.0, 24.0);
        let mut effects = CanvasEffects::default();
        let pasted = if duplicate {
            let nodes = self.selected_visible_nodes();
            match target.duplicate_selection(&nodes, PASTE_STEP) {
                Some((nodes, edges)) if !nodes.is_empty() => {
                    PasteOutcome::Inserted { nodes, edges }
                }
                _ => PasteOutcome::Empty,
            }
        } else {
            target.paste_clipboard(PASTE_STEP)
        };
        let outcome = match pasted {
            PasteOutcome::Empty => ApplyOutcome::Noop,
            PasteOutcome::Rejected(error) => ApplyOutcome::Rejected(error),
            PasteOutcome::Inserted { nodes, edges } => {
                effects.events.push(CanvasEvent::ClipboardPasted {
                    nodes: nodes.clone(),
                    edges: edges.clone(),
                });
                let delta = GraphDelta {
                    added_nodes: nodes,
                    added_edges: edges,
                    hierarchy_changed: true,
                    ..GraphDelta::default()
                };
                let receipt = ChangeReceipt::new(
                    target.source_id(),
                    target.revisions().unwrap_or_default(),
                    delta,
                );
                self.sync_receipt(target, &receipt);
                self.view.selection.clear();
                self.view
                    .selection
                    .nodes
                    .extend(receipt.delta.added_nodes.iter().copied());
                self.view.prune_node_selection();
                ApplyOutcome::Applied(receipt)
            }
        };
        self.report_outcome(&mut effects, outcome);
        effects
    }

    pub(super) fn selected_visible_nodes(&self) -> Vec<NodeId> {
        self.view
            .selection
            .nodes
            .iter()
            .copied()
            .filter(|&node| self.view.is_node_effectively_visible(node))
            .collect()
    }
}
