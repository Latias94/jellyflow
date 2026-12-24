use crate::store::{SpliceExpectation, verify_splice_commit};
use crate::{
    ApplyOutcome, CanvasEffects, CanvasEvent, ChangeBatch, ChangeOrigin, ChangeReceipt,
    DropCommitOutcome, DropIntent, DropRequest, GraphChange, GraphCommandTarget, GraphDelta,
    GraphSource, NodeId, PasteOutcome, PastePlacement, ViewPoint,
};

use super::{CanvasEngine, DocumentStamp, HeldPointer};

impl CanvasEngine {
    /// Applies programmatic graph commands as one batch stamped against the current document.
    pub fn command<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &mut T,
        changes: Vec<GraphChange>,
    ) -> ApplyOutcome {
        self.sync(target);
        let batch = ChangeBatch::new(changes).with_stamp(DocumentStamp::of(target));
        self.submit_and_sync(target, &batch, true)
    }

    pub fn apply_batch<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &mut T,
        batch: impl std::borrow::Borrow<ChangeBatch>,
    ) -> ApplyOutcome {
        self.sync(target);
        self.submit_and_sync(target, batch.borrow(), true)
    }
    pub fn apply_batch_animated<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &mut T,
        batch: impl std::borrow::Borrow<ChangeBatch>,
    ) -> ApplyOutcome {
        self.sync(target);
        let before = self.capture_layout_rect_snapshot(target);
        let result = self.submit_and_sync(target, batch.borrow(), true);
        if matches!(result, ApplyOutcome::Applied(_)) {
            self.animate_layout_from_rect_snapshot(&before, target);
        }
        result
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
        drop_view_pos: Option<ViewPoint>,
        on_drop: &mut F,
    ) where
        T: GraphCommandTarget + ?Sized,
        F: FnMut(&mut T, &crate::CanvasView, DropRequest) -> DropCommitOutcome,
    {
        let mut batch = std::mem::take(&mut self.controller.output.batch);
        if self.view.is_projected_view() {
            batch.changes.retain_mut(|change| match change {
                GraphChange::MoveNodes(moves) => {
                    moves.retain(|(id, _)| !self.view.locks_node_coordinates(*id));
                    !moves.is_empty()
                }
                GraphChange::ResizeNode { node, .. } => {
                    !self.view.locks_node_coordinates(*node)
                        || target.node(*node).is_some_and(|n| !n.is_container)
                }
                _ => true,
            });
        }
        let request = effects
            .events
            .iter()
            .find(|event| matches!(event, CanvasEvent::DropRequested { .. }));
        if batch.is_empty() && request.is_none() {
            return;
        }
        let spatial = request.is_some()
            || effects.events.iter().any(|event| {
                matches!(
                    event,
                    CanvasEvent::EdgesCut { .. } | CanvasEvent::BranchesDetached { .. }
                )
            });
        batch = if spatial {
            batch.with_geometry_stamp(stamp)
        } else {
            batch.with_stamp(stamp)
        };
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
            // A relation attachment depends on the label slot content observed at drop time.
            if matches!(preview.intent, DropIntent::AttachToEdge { .. }) {
                batch = batch.with_content_stamp(stamp);
            }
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
                Ok(()) => {
                    let mut request = DropRequest::new(
                        *preview,
                        drag_roots.clone(),
                        dragging_nodes.clone(),
                        *drag_delta,
                        *raw_delta,
                        external_payload_id.clone(),
                        batch.clone(),
                    );
                    request.drop_view_pos = drop_view_pos;
                    request.drop_canvas_pos =
                        drop_view_pos.and_then(|point| point.to_canvas_point(self.viewport()));
                    on_drop(target, &self.view, request)
                }
            };
            let (outcome, completed) = match result {
                DropCommitOutcome::Unhandled if external_payload_id.is_some() => {
                    effects.drop_handled = false;
                    (ApplyOutcome::Noop, false)
                }
                DropCommitOutcome::Unhandled => {
                    let expected = match preview.intent {
                        DropIntent::SpliceEdge { edge, .. } => {
                            SpliceExpectation::from_batch(target, &batch, edge)
                        }
                        _ => None,
                    };
                    let outcome = self.submit_and_sync(target, &batch, false);
                    let done = match (&outcome, preview.intent) {
                        (ApplyOutcome::Applied(receipt), DropIntent::SpliceEdge { .. }) => expected
                            .is_some_and(|expected| {
                                verify_splice_commit(target, receipt, &expected)
                            }),
                        (ApplyOutcome::Applied(_), intent) => !intent.is_host_only(),
                        _ => false,
                    };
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
            self.submit_and_sync(target, &batch, false)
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

    fn receipt_folds(
        &self,
        receipt: &ChangeReceipt,
        continuous: bool,
    ) -> Vec<(NodeId, bool, bool)> {
        if !continuous {
            return self.view.effective_folds();
        }
        receipt
            .delta
            .dirty_nodes
            .iter()
            .map(|&id| {
                (
                    id,
                    self.view.is_collapsed(id),
                    self.view.is_container_collapsed(id),
                )
            })
            .collect()
    }

    fn submit_and_sync<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &mut T,
        batch: &ChangeBatch,
        report: bool,
    ) -> ApplyOutcome {
        if batch.is_empty() {
            return ApplyOutcome::Noop;
        }
        if let Err(error) = batch.validate(target) {
            return ApplyOutcome::Rejected(error);
        }
        let outcome = target.apply_change_batch(batch);
        if let ApplyOutcome::Applied(receipt) = &outcome {
            let focus = self.view.focus_root();
            let folds = report.then(|| {
                self.receipt_folds(
                    receipt,
                    self.receipt_continues(receipt, DocumentStamp::of(target)),
                )
            });
            self.sync_receipt(target, receipt);
            if let Some(folds) = folds {
                if self
                    .view
                    .focus_root()
                    .is_some_and(|id| !self.view.is_node_effectively_visible(id))
                {
                    self.view.set_focus_root(target, None);
                    self.prune_transients(target);
                }
                self.view
                    .report_fold_changes(folds, false, &mut self.pending_events);
                if focus != self.view.focus_root() {
                    self.pending_events.push(CanvasEvent::FocusRootChanged {
                        root: self.view.focus_root(),
                        origin: ChangeOrigin::Programmatic,
                    });
                }
            }
        }
        outcome
    }

    fn sync_receipt<S: GraphSource + ?Sized>(&mut self, target: &S, receipt: &ChangeReceipt) {
        let current = DocumentStamp::of(target);
        if self.document != Some(current.key) {
            self.sync(target);
            return;
        }
        let previous = self.snapshot_if_topology_changed(current);
        self.sync_receipt_view(target, receipt, current, previous);
        self.refresh_drop_preview(target);
        self.invalidate_frame();
        self.prune_transients(target);
    }

    fn sync_receipt_view<S: GraphSource + ?Sized>(
        &mut self,
        target: &S,
        receipt: &ChangeReceipt,
        current: DocumentStamp,
        previous: Option<super::visual::Snapshot>,
    ) {
        self.prune_layout_roots(target);
        if self.receipt_continues(receipt, current) {
            self.view.sync_delta(target, &receipt.delta);
        } else {
            self.view.resync_graph(target);
        }
        self.text_surface = None;
        self.invalidate_native_hits();
        if let Some(previous) = previous {
            self.finish_projection(target, previous);
        }
        self.spatial_stamp = Some(current.spatial_key());
        self.synced_revisions = current.known_revisions();
    }

    fn receipt_continues(&self, receipt: &ChangeReceipt, current: DocumentStamp) -> bool {
        !receipt.full_resync
            && receipt.document_key() == current.key
            && current.known_revisions() == Some(receipt.revisions)
            && self.synced_revisions.is_some()
            && receipt.base_revisions == self.synced_revisions
    }

    /// Synchronizes a committed remote edit and reconciles gestures against the updated document.
    pub fn sync_remote_receipt<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        receipt: &ChangeReceipt,
    ) -> CanvasEffects {
        self.sync_receipt_effects(source, receipt, false, ChangeOrigin::Remote, None)
    }

    /// Synchronizes a remote edit and animates moved nodes outside the active gesture.
    pub fn sync_remote_receipt_animated<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        receipt: &ChangeReceipt,
    ) -> CanvasEffects {
        self.sync_receipt_effects(source, receipt, true, ChangeOrigin::Remote, None)
    }

    /// Synchronizes a locally committed receipt (such as an external mindmap transaction)
    /// using the supplied `origin` instead of `ChangeOrigin::Remote`.
    pub fn sync_local_receipt<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        receipt: &ChangeReceipt,
        origin: ChangeOrigin,
    ) -> CanvasEffects {
        self.sync_receipt_effects(source, receipt, false, origin, None)
    }

    /// Synchronizes a locally committed receipt and optionally updates selection to the
    /// visible, selectable subset of `next_nodes`, emitting at most one `SelectionChanged`.
    pub fn sync_local_receipt_selecting<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        receipt: &ChangeReceipt,
        origin: ChangeOrigin,
        next_nodes: Option<&[NodeId]>,
    ) -> CanvasEffects {
        self.sync_receipt_effects(source, receipt, false, origin, next_nodes)
    }

    fn sync_receipt_effects<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        receipt: &ChangeReceipt,
        animate: bool,
        origin: ChangeOrigin,
        next_nodes: Option<&[NodeId]>,
    ) -> CanvasEffects {
        let current = DocumentStamp::of(source);
        if receipt.document != current.key.source_id() {
            return self.finalize_rejection(crate::CommitError::StaleDocument {
                expected: current.key.source_id(),
                actual: receipt.document,
            });
        }
        if let (Some(received), Some(loaded)) = (receipt.instance_id, current.key.instance_id())
            && received != loaded
        {
            return self.finalize_rejection(crate::CommitError::StaleInstance);
        }
        if self.document != Some(current.key) {
            self.sync(source);
            let mut effects = CanvasEffects {
                redraw: true,
                ..CanvasEffects::default()
            };
            if let Some(ids) = next_nodes {
                let next = self.selectable_nodes(source, ids.iter().copied());
                if self.replace_selection(source, next) {
                    effects.events.push(CanvasEvent::SelectionChanged {
                        selection: self.view.selection().clone(),
                        origin,
                    });
                }
            }
            return self.finish_effects(effects);
        }
        let selection = self.view.selection().clone();
        let focus = self.view.focus_root();

        let gesture_nodes = self.controller.remote_sync_gesture_nodes();
        let continuous = self.receipt_continues(receipt, current);
        let old_folds = self.receipt_folds(receipt, continuous);
        let folds = |view: &crate::CanvasView, node| {
            (view.is_collapsed(node), view.is_container_collapsed(node))
        };
        let folded_since = |before: (bool, bool), after: (bool, bool)| {
            (!before.0 && after.0) || (!before.1 && after.1)
        };
        let target_folds: Vec<_> = gesture_nodes
            .iter()
            .map(|&id| (id, folds(&self.view, id)))
            .collect();
        let editor = self.edit.map(|edit| (edit, folds(&self.view, edit.node)));
        let from: Vec<_> = if animate && continuous {
            receipt
                .delta
                .dirty_nodes
                .iter()
                .copied()
                .filter_map(|id| {
                    let resting = self.view.view_resting_pos(id)?;
                    (self.view.is_node_effectively_visible(id)
                        && !self.controller.has_visual_override(id))
                    .then(|| (id, resting, self.layout_animator.visual_pos(id, resting)))
                })
                .collect()
        } else {
            Vec::new()
        };

        // A receipt gap can change any active target, including a node absent from this delta.
        let resting: Vec<_> = self
            .layout_animator
            .visual_node_ids()
            .filter(|_| !animate || !continuous)
            .map(|id| {
                (
                    id,
                    self.view.view_resting_pos(id),
                    self.view.node_rect(source, id),
                )
            })
            .collect();
        let previous = self.snapshot_if_topology_changed(current);
        self.sync_receipt_view(source, receipt, current, previous);
        let mut cancelled = false;
        for (id, position, rect) in resting {
            if position != self.view.view_resting_pos(id) || rect != self.view.node_rect(source, id)
            {
                cancelled |= self.layout_animator.cancel_node(id);
            }
        }
        if cancelled {
            self.layout_generation = self.layout_generation.wrapping_add(1);
        }
        self.graph_policy = Some(source.policy());
        if self
            .view
            .focus_root()
            .is_some_and(|root| !self.view.is_node_effectively_visible(root))
        {
            self.view.set_focus_root(source, None);
        }
        self.view.prune_node_selection();
        let mut selected_edges = std::mem::take(&mut self.view.selection.edges);
        selected_edges.retain(|&id| {
            source.edge(id).is_some_and(|edge| {
                !edge.hidden && self.view.resolve_effective_edge_endpoints(&edge).is_some()
            })
        });
        self.view.selection.edges = selected_edges;
        self.edit = editor.and_then(|(edit, before)| {
            let after = folds(&self.view, edit.node);
            (self.view.is_node_effectively_visible(edit.node) && !folded_since(before, after))
                .then_some(super::EditState {
                    collapsed: after.0,
                    ..edit
                })
        });
        let newly_folded = target_folds
            .into_iter()
            .filter_map(|(id, before)| folded_since(before, folds(&self.view, id)).then_some(id))
            .collect();
        let mut effects = self.reconcile_active_gesture_after_sync(
            source,
            &newly_folded,
            continuous.then_some(&receipt.delta),
            !from.is_empty() || self.layout_animator.is_active(),
        );
        effects.redraw = true;
        self.view
            .report_fold_changes(old_folds, false, &mut effects.events);
        for (id, resting, from) in from {
            if let Some(to) = self.view.view_resting_pos(id)
                && to != resting
                && self.view.is_node_effectively_visible(id)
                && !self.controller.has_visual_override(id)
            {
                self.layout_animator.animate_node(id, from, to);
            }
        }
        if let Some(ids) = next_nodes {
            let next = self.selectable_nodes(source, ids.iter().copied());
            self.replace_selection(source, next);
        }
        self.invalidate_frame();
        self.prune_transients(source);
        self.refresh_emphasis(source);
        if focus != self.view.focus_root() {
            effects.events.push(CanvasEvent::FocusRootChanged {
                root: self.view.focus_root(),
                origin,
            });
        }
        if self.view.selection() != &selection {
            effects.events.push(CanvasEvent::SelectionChanged {
                selection: self.view.selection().clone(),
                origin,
            });
        }
        self.finish_effects(effects)
    }

    fn finalize_rejection(&self, error: crate::CommitError) -> CanvasEffects {
        let mut effects = CanvasEffects::default();
        self.report_outcome(&mut effects, ApplyOutcome::Rejected(error));
        let wake = self.wake_demand();
        effects.cursor = Some(self.resolved_cursor());
        effects.wake = Some(wake);
        effects.needs_tick = wake.needs_tick();
        effects.needs_visual_frame = wake.needs_visual_frame();
        effects
    }

    fn reconcile_active_gesture_after_sync<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        newly_folded: &std::collections::BTreeSet<NodeId>,
        delta: Option<&GraphDelta>,
        routes_in_motion: bool,
    ) -> CanvasEffects {
        let visible = |node| self.view.is_node_effectively_visible(node);
        let pointer_survives = match self.pointer {
            Some(HeldPointer::Branch {
                child,
                can_reparent,
                ..
            }) => {
                visible(child)
                    && self.view.structural_route(child).is_some()
                    && (!can_reparent
                        || source
                            .node(child)
                            .is_some_and(|node| self.view.can_drag_node(&source.policy(), &node)))
            }
            Some(HeldPointer::Adornment { node, .. }) => visible(node),
            Some(HeldPointer::Click { part, .. } | HeldPointer::RightClickOrPan { part, .. }) => {
                match part.precise_target() {
                    // An unarmed click or right-click has no label snapshot. Reject any slot
                    // whose edge or endpoints were dirtied/moved or whose sync wasn't continuous.
                    crate::HitTarget::EdgeLabel(edge, index) => {
                        !self.view.is_edge_dirty(edge)
                            && delta.is_some_and(|delta| {
                                !delta.dirty_edges.contains(&edge)
                                    && !delta.added_edges.contains(&edge)
                                    && !delta.removed_edges.contains(&edge)
                                    && source.edge(edge).is_some_and(|facts| {
                                        let Some((eff_src, eff_dst)) =
                                            self.view.resolve_effective_edge_endpoints(&facts)
                                        else {
                                            return false;
                                        };
                                        let endpoints =
                                            [facts.source, facts.target, eff_src, eff_dst];
                                        let endpoint_changed = endpoints.iter().any(|n| {
                                            delta.dirty_nodes.contains(n)
                                                || delta.removed_nodes.contains(n)
                                        });
                                        !endpoint_changed
                                            && !facts.hidden
                                            && self.view.has_label_slot(
                                                edge,
                                                index,
                                                self.profile().scene.include_unlabeled_edge_labels,
                                            )
                                    })
                            })
                    }
                    crate::HitTarget::OffscreenIndicator(rep) => {
                        visible(rep) && delta.is_some_and(|delta| !delta.dirty_nodes.contains(&rep))
                    }
                    _ => self.pointer_part_still_valid(source, part),
                }
            }
            _ => true,
        };
        let current = DocumentStamp::of(source);
        let spatial_changed = delta.is_none()
            || self
                .gesture_stamp
                .is_none_or(|before| current.topology_or_geometry_changed(&before));
        let displayed = self.controller.drag_positions_before_sync();
        if !pointer_survives
            || !self.controller.reconcile_remote_gesture(
                source,
                &mut self.view,
                newly_folded,
                self.last_sample.map(|(sample, _)| sample),
                spatial_changed,
                routes_in_motion,
            )
        {
            return self.cancel_gesture();
        }
        self.awaiting_drop_label_publish &= self.has_label_attach_drop();
        self.refresh_drop_preview(source);
        self.controller
            .restore_drag_positions(&self.view, displayed);
        if self.has_active_gesture() {
            self.gesture_stamp = Some(current);
        }
        CanvasEffects::default()
    }

    pub(super) fn report_outcome(&self, effects: &mut CanvasEffects, outcome: ApplyOutcome) {
        match &outcome {
            ApplyOutcome::Applied(_) => effects.redraw = true,
            ApplyOutcome::Rejected(error) => effects
                .events
                .push(CanvasEvent::MutationRejected(error.clone())),
            ApplyOutcome::Noop => {}
        }
        effects.apply_outcomes.push(outcome);
    }

    pub(super) fn history_command<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &mut T,
        undo: bool,
    ) -> CanvasEffects {
        let snapshot = (!self.motion_disabled()).then(|| {
            let mut before = self.capture_layout_rect_snapshot(target);
            before
                .positions
                .retain(|&id, _| self.view.is_node_effectively_visible(id));
            before
                .sizes
                .retain(|&id, _| self.view.is_node_effectively_visible(id));
            before
        });
        let previous = self.snapshot_visible(crate::ExitGhostReason::Deleted);
        let mut effects = self.cancel_gesture();
        let before = DocumentStamp::of(target);
        let replay = if undo {
            target.undo_outcome()
        } else {
            target.redo_outcome()
        };
        let outcome = match replay {
            crate::UndoOutcome::ReadOnly => ApplyOutcome::Rejected(crate::CommitError::ReadOnly),
            crate::UndoOutcome::Empty {
                skipped_conflicted: 0,
            } => ApplyOutcome::Noop,
            crate::UndoOutcome::Empty { skipped_conflicted } => {
                effects.events.push(CanvasEvent::UndoConflict {
                    undo,
                    skipped_conflicted,
                });
                ApplyOutcome::Rejected(crate::CommitError::UndoConflict { skipped_conflicted })
            }
            crate::UndoOutcome::Applied {
                receipt,
                skipped_conflicted,
            } => {
                if skipped_conflicted > 0 {
                    effects.events.push(CanvasEvent::UndoConflict {
                        undo,
                        skipped_conflicted,
                    });
                }
                let after = DocumentStamp::of(target);
                // The view still reflects the state before this successful replay.
                let folds = self.receipt_folds(&receipt, self.receipt_continues(&receipt, after));
                if before.key != after.key {
                    self.sync(target);
                } else if !after.topology_or_geometry_changed(&before) {
                    self.sync_receipt(target, &receipt);
                } else {
                    if !self.view.is_projected_view() {
                        self.clear_view_layout_overrides(None, false);
                    }
                    self.layout_animator.clear();
                    self.preview_animator.clear();
                    self.sync_receipt_view(target, &receipt, after, Some(previous));
                    self.prune_transients(target);
                    self.invalidate_frame();
                    if let Some(mut snapshot) = snapshot {
                        snapshot
                            .positions
                            .retain(|&id, _| self.view.is_node_effectively_visible(id));
                        snapshot
                            .sizes
                            .retain(|&id, _| self.view.is_node_effectively_visible(id));
                        self.animate_layout_from_rect_snapshot(&snapshot, target);
                    }
                }
                self.view
                    .report_fold_changes(folds, false, &mut effects.events);
                ApplyOutcome::Applied(receipt)
            }
        };
        self.view.prune_node_selection();
        self.report_outcome(&mut effects, outcome);
        effects
    }

    /// Runs a toolbar or palette action independently of keyboard focus and shortcut routing.
    fn direct_command<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &mut T,
        write: bool,
        action: impl FnOnce(&mut Self, &mut T) -> CanvasEffects,
    ) -> CanvasEffects {
        self.sync(target);
        let before = self.view.selection.clone();
        let focus_before = self.view.focus_root();
        if write && target.policy().is_read_only() {
            let mut effects = self.cancel_gesture();
            self.report_outcome(
                &mut effects,
                ApplyOutcome::Rejected(crate::CommitError::ReadOnly),
            );
            return self.finish_effects(effects);
        }
        let mut effects = action(self, target);
        if self
            .view
            .focus_root()
            .is_some_and(|root| !self.view.is_node_effectively_visible(root))
        {
            self.view.set_focus_root(target, None);
            self.prune_transients(target);
        }
        effects.consumed |= matches!(
            effects.last_apply_outcome(),
            Some(ApplyOutcome::Applied(_) | ApplyOutcome::Rejected(_))
        );
        if focus_before != self.view.focus_root()
            && !effects
                .events
                .iter()
                .any(|event| matches!(event, CanvasEvent::FocusRootChanged { .. }))
        {
            effects.redraw = true;
            effects.events.push(CanvasEvent::FocusRootChanged {
                root: self.view.focus_root(),
                origin: ChangeOrigin::User,
            });
        }
        if before != self.view.selection {
            self.refresh_emphasis(target);
            effects.redraw = true;
            effects.events.push(CanvasEvent::SelectionChanged {
                selection: self.view.selection.clone(),
                origin: ChangeOrigin::User,
            });
        }
        self.finish_effects(effects)
    }

    pub fn undo<T: GraphCommandTarget + ?Sized>(&mut self, target: &mut T) -> CanvasEffects {
        self.direct_command(target, true, |engine, target| {
            engine.history_command(target, true)
        })
    }

    pub fn redo<T: GraphCommandTarget + ?Sized>(&mut self, target: &mut T) -> CanvasEffects {
        self.direct_command(target, true, |engine, target| {
            engine.history_command(target, false)
        })
    }

    pub fn delete_selection<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &mut T,
    ) -> CanvasEffects {
        self.direct_command(target, true, |engine, target| {
            let canceled = engine.cancel_gesture();
            engine.view.prune_node_selection();
            let mut effects = engine.controller.on_key(
                target,
                &mut engine.view,
                crate::CanvasKeyAction::DeleteSelection,
                &target.policy(),
            );
            effects.redraw |= canceled.redraw;
            let stamp = DocumentStamp::of(target);
            engine.resolve_changes(target, &mut effects, stamp, None, &mut |_, _, _| {
                DropCommitOutcome::Unhandled
            });
            effects
        })
    }

    pub fn copy_selection<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &mut T,
    ) -> CanvasEffects {
        self.direct_command(target, false, |engine, target| {
            let mut effects = CanvasEffects::default();
            if target.copy_selection(&engine.selected_visible_nodes()) {
                effects.events.push(CanvasEvent::ClipboardCopied);
                effects.consumed = true;
            }
            effects
        })
    }

    pub fn duplicate_selection<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &mut T,
    ) -> CanvasEffects {
        self.direct_command(target, true, |engine, target| {
            engine.clipboard_command(target, true)
        })
    }

    pub fn paste_graph_clipboard<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &mut T,
    ) -> CanvasEffects {
        self.direct_command(target, true, |engine, target| {
            engine.clipboard_command(target, false)
        })
    }

    pub fn cut_selection<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &mut T,
    ) -> CanvasEffects {
        self.direct_command(target, true, Self::cut_selected_nodes)
    }

    pub(super) fn cut_selected_nodes<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &mut T,
    ) -> CanvasEffects {
        let nodes = self.selected_visible_nodes();
        if nodes.is_empty() {
            return CanvasEffects::default();
        }
        let mut effects = self.cancel_gesture();
        let batch = ChangeBatch::new(vec![GraphChange::Delete {
            nodes,
            edges: Vec::new(),
        }])
        .with_geometry_stamp(DocumentStamp::of(target));
        let outcome = target.cut_selection(&batch);
        if let ApplyOutcome::Applied(receipt) = &outcome {
            self.sync_receipt(target, receipt);
            effects.events.push(CanvasEvent::ClipboardCopied);
        }
        self.report_outcome(&mut effects, outcome);
        effects
    }

    /// Dispatches an input with a host clipboard snapshot. Only an eligible Paste
    /// shortcut invokes the handler. Pass the native text and image availability
    /// here whenever the system clipboard can supersede the graph clipboard.
    pub fn dispatch_with_paste_handler<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &mut T,
        input: crate::CanvasInput,
        context: crate::InputContext,
        text: Option<String>,
        has_image: bool,
        handler: impl FnOnce(&mut T, crate::PasteRequest) -> PasteOutcome,
    ) -> CanvasEffects {
        if context.has_keyboard_focus
            && !self.external_text_editing
            && self.profile().bindings.host_shortcut_policy
                == crate::HostShortcutPolicy::HandleInEngine
            && match &input {
                crate::CanvasInput::Key(sample) => {
                    self.keymap.resolve(self.profile().bindings, *sample)
                }
                crate::CanvasInput::KeyBinding(binding) => Some(*binding),
                _ => None,
            } == Some(crate::KeyBinding::Shortcut(crate::HostShortcut::Paste))
        {
            let mut effects = self.handle_paste(target, text, has_image, handler);
            effects.clear_text_selection = context.has_text_selection
                && matches!(effects.last_apply_outcome(), Some(ApplyOutcome::Applied(_)));
            return effects;
        }
        self.dispatch(target, input, context)
    }

    fn cancel_for_paste(&mut self) -> CanvasEffects {
        // Consecutive native paste events share the last pointer location, even
        // when the host handles them without another pointer or keyboard sample.
        let location = self.last_sample;
        let effects = self.cancel_gesture();
        self.last_sample = location;
        effects
    }

    fn paste_view_pos(&self) -> ViewPoint {
        let viewport = crate::ViewRect::new(ViewPoint::default(), self.viewport_size);
        self.last_sample
            .map(|(sample, _)| sample.view_pos)
            .filter(|&point| viewport.contains_point(point))
            .unwrap_or_else(|| viewport.center().unwrap_or_default())
    }

    fn paste_at_placement<T: GraphCommandTarget + ?Sized>(&self, target: &mut T) -> PasteOutcome {
        match self.profile().interaction.paste_placement {
            PastePlacement::StepOffset(step) => target.paste_clipboard(step),
            PastePlacement::AtPointerOrViewportCenter => self
                .paste_view_pos()
                .to_canvas_point(self.viewport())
                .map_or(PasteOutcome::Unhandled, |center| {
                    target.paste_clipboard_at(center)
                }),
        }
    }

    /// Call on a native paste with the current system clipboard contents. External
    /// data goes to the handler first; when no external text or image is present,
    /// Unhandled falls back to the graph clipboard.
    pub fn handle_paste<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &mut T,
        text: Option<String>,
        has_image: bool,
        handler: impl FnOnce(&mut T, crate::PasteRequest) -> PasteOutcome,
    ) -> CanvasEffects {
        if self.external_text_editing {
            return self.finish_effects(CanvasEffects::default());
        }
        self.sync(target);
        if self.is_text_editing() || self.tool_mode() == crate::ToolMode::Passthrough {
            return self.finish_effects(CanvasEffects::default());
        }
        if self.profile().bindings.host_shortcut_policy == crate::HostShortcutPolicy::EmitEvent {
            return self.finish_effects(CanvasEffects {
                consumed: true,
                events: vec![CanvasEvent::ShortcutRequested(crate::HostShortcut::Paste)],
                ..Default::default()
            });
        }
        let before = self.view.selection.clone();
        let view_pos = self.paste_view_pos();
        let Some(canvas_pos) = view_pos.to_canvas_point(self.viewport()) else {
            return self.finish_effects(CanvasEffects::default());
        };
        let request = crate::PasteRequest {
            source_id: target.source_id(),
            canvas_pos,
            view_pos,
            text,
            has_image,
            has_graph_clipboard: target.has_graph_clipboard(),
        };
        let base_revisions = target.revisions();
        let mut insert_only = false;
        let (effects, pasted) = if target.policy().is_read_only() {
            (
                self.cancel_gesture(),
                PasteOutcome::Rejected(crate::CommitError::ReadOnly),
            )
        } else {
            let effects = self.cancel_for_paste();
            let fallback = request.text.is_none() && !request.has_image;
            let pasted = match handler(target, request) {
                PasteOutcome::Unhandled if fallback => {
                    insert_only = target.paste_is_insert_only();
                    self.paste_at_placement(target)
                }
                other => other,
            };
            (effects, pasted)
        };
        let mut effects = self.finish_paste(target, base_revisions, pasted, insert_only, effects);
        if before != self.view.selection {
            self.refresh_emphasis(target);
            effects.redraw = true;
            effects.events.push(CanvasEvent::SelectionChanged {
                selection: self.view.selection.clone(),
                origin: crate::ChangeOrigin::User,
            });
        }
        self.finish_effects(effects)
    }

    pub(super) fn clipboard_command<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &mut T,
        duplicate: bool,
    ) -> CanvasEffects {
        let base_revisions = target.revisions();
        let effects = self.cancel_for_paste();
        let insert_only = target.paste_is_insert_only();
        let pasted = if duplicate {
            target.duplicate_selection_outcome(
                &self.selected_visible_nodes(),
                crate::DEFAULT_PASTE_OFFSET,
            )
        } else {
            self.paste_at_placement(target)
        };
        self.finish_paste(target, base_revisions, pasted, insert_only, effects)
    }

    fn finish_paste<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &T,
        base_revisions: Option<crate::GraphRevisions>,
        pasted: PasteOutcome,
        insert_only: bool,
        mut effects: CanvasEffects,
    ) -> CanvasEffects {
        effects.consumed = !matches!(pasted, PasteOutcome::Empty | PasteOutcome::Unhandled);
        let outcome = match pasted {
            PasteOutcome::Empty | PasteOutcome::Unhandled => ApplyOutcome::Noop,
            PasteOutcome::Rejected(error) => ApplyOutcome::Rejected(error),
            PasteOutcome::Committed {
                receipt,
                nodes,
                edges,
            } => {
                self.sync_receipt(target, &receipt);
                self.view.selection.clear();
                self.view.selection.nodes.extend(nodes.iter().copied());
                self.view.prune_node_selection();
                effects
                    .events
                    .push(CanvasEvent::ClipboardPasted { nodes, edges });
                ApplyOutcome::Applied(receipt)
            }
            PasteOutcome::Inserted { nodes, edges } => {
                effects.events.push(CanvasEvent::ClipboardPasted {
                    nodes: nodes.clone(),
                    edges: edges.clone(),
                });
                let ports_changed = target.pasted_nodes_have_ports(&nodes);
                let delta = GraphDelta {
                    added_nodes: nodes,
                    added_edges: edges,
                    hierarchy_changed: true,
                    ..GraphDelta::default()
                };
                let mut receipt = ChangeReceipt::new(
                    target.source_id(),
                    target.revisions().unwrap_or_default(),
                    delta,
                )
                .with_instance_id(target.instance_id());
                receipt.base_revisions = base_revisions;
                receipt.full_resync =
                    !insert_only || base_revisions.is_none() || target.revisions().is_none();
                // Fresh port IDs on new nodes cannot invalidate existing port measurements.
                self.sync_receipt(target, &receipt);
                receipt.delta.ports_changed = ports_changed;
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
