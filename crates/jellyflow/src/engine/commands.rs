use crate::{
    ApplyOutcome, CanvasEffects, CanvasEvent, CanvasPoint, ChangeBatch, ChangeReceipt, CommitError,
    DropIntent, GraphChange, GraphCommandTarget, GraphDelta, GraphSource, NodeId, PasteOutcome,
};

use super::{CanvasEngine, DocumentStamp};

impl DocumentStamp {
    fn stamp(self, batch: &mut ChangeBatch, geometry: bool) {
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
                | GraphChange::SetEdgeRoute { .. }
        )
    })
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
        hook: &mut F,
    ) where
        T: GraphCommandTarget + ?Sized,
        F: FnMut(&T, &CanvasEvent, &mut ChangeBatch) -> Result<(), CommitError>,
    {
        let mut batch = std::mem::take(&mut effects.batch);
        let request = effects
            .events
            .iter()
            .find(|event| matches!(event, CanvasEvent::DropRequested { .. }));
        if batch.is_empty() && request.is_none() {
            return;
        }
        let geometry = changes_geometry(&batch)
            || matches!(
                request,
                Some(CanvasEvent::DropRequested {
                    external_payload_id: None,
                    ..
                })
            )
            || effects
                .events
                .iter()
                .any(|event| matches!(event, CanvasEvent::EdgesCut { .. }));
        stamp.stamp(&mut batch, geometry);
        let geometry_before_hook = batch.expected_geometry_rev;
        let before_hook = batch.changes.len();
        if let Some(request) = request
            && let Err(error) = batch.validate(target).and_then(|()| {
                hook(target, request, &mut batch)?;
                if let Some(revision) = geometry_before_hook
                    && batch.expected_geometry_rev != Some(revision)
                {
                    ChangeBatch::default()
                        .with_expected_geometry_rev(revision)
                        .validate(target)?;
                    batch.expected_geometry_rev.get_or_insert(revision);
                }
                Ok(())
            })
        {
            self.report_outcome(effects, ApplyOutcome::Rejected(error));
            return;
        }
        let has_domain_changes = batch.changes.len() > before_hook;
        let geometry = changes_geometry(&batch);
        stamp.stamp(&mut batch, geometry);

        let outcome = self.submit_batch(target, &batch);
        let committed = match (&outcome, request) {
            (
                ApplyOutcome::Applied(receipt),
                Some(CanvasEvent::DropRequested {
                    preview,
                    drag_roots,
                    dragging_nodes,
                    external_payload_id,
                }),
            ) if match preview.intent {
                DropIntent::SpliceEdge { edge, .. } => {
                    if receipt.full_resync {
                        target.edge(edge).is_none()
                    } else {
                        receipt.delta.removed_edges.contains(&edge)
                    }
                }
                DropIntent::MergeInto { .. } => has_domain_changes,
                _ => true,
            } =>
            {
                Some(CanvasEvent::DropCommitted {
                    preview: *preview,
                    drag_roots: drag_roots.clone(),
                    dragging_nodes: dragging_nodes.clone(),
                    external_payload_id: external_payload_id.clone(),
                })
            }
            _ => None,
        };
        effects.events.retain_mut(|event| {
            let CanvasEvent::EdgesCut { edges } = event else {
                return true;
            };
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
        if self.document != Some(target.source_id()) || receipt.document != target.source_id() {
            self.sync(target);
        } else {
            if receipt.full_resync {
                self.view.resync_graph(target);
            } else {
                self.view.sync_delta(target, &receipt.delta);
            }
            self.spatial_stamp = Some(DocumentStamp::from_source(target).spatial_key());
            self.invalidate_frame();
            self.prune_transients(target);
        }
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
