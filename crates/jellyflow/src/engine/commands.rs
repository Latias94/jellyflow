use crate::{
    ApplyOutcome, CanvasEffects, CanvasEvent, ChangeBatch, ChangeOrigin, ChangeReceipt,
    DropCommitOutcome, DropIntent, DropRequest, GraphChange, GraphCommandTarget, GraphDelta,
    GraphSource, NodeId, PasteOutcome, PastePlacement, ViewPoint,
};

use super::{CanvasEngine, DocumentStamp, HeldPointer};

impl DocumentStamp {
    pub(super) fn stamp(self, batch: &mut ChangeBatch, geometry: bool) {
        batch.source_id = Some(self.key.source_id());
        batch.expected_instance_id = self.key.instance_id();
        let revisions = self.known_revisions();
        batch.expected_topology_rev = revisions.map(|rev| rev.topology);
        if geometry && let Some(revisions) = revisions {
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
                | GraphChange::SetEdgeLabelPlacement { .. }
                | GraphChange::TranslateEdgeExtraLabels { .. }
        )
    })
}

fn semantic_drop<S: GraphSource + ?Sized>(
    target: &S,
    intent: DropIntent,
    receipt: &ChangeReceipt,
) -> bool {
    match intent {
        DropIntent::SpliceEdge { edge, .. } => {
            target.edge(edge).is_none()
                && (receipt.full_resync || receipt.delta.removed_edges.contains(&edge))
        }
        _ => !intent.is_host_only(),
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
        DocumentStamp::of(target).stamp(&mut batch, geometry);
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
        drop_view_pos: Option<ViewPoint>,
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
            // A relation attachment depends on the label slot content observed at drop time.
            if matches!(preview.intent, DropIntent::AttachToEdge { .. })
                && let Some(revisions) = stamp.known_revisions()
            {
                batch.expected_content_rev.get_or_insert(revisions.content);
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
                    on_drop(target, request)
                }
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
                            if semantic_drop(target, preview.intent, receipt)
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
            && receipt.document == current.key.source_id()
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
        self.sync_remote(source, receipt, false)
    }

    /// Synchronizes a remote edit and animates moved nodes outside the active gesture.
    pub fn sync_remote_receipt_animated<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        receipt: &ChangeReceipt,
    ) -> CanvasEffects {
        self.sync_remote(source, receipt, true)
    }

    fn sync_remote<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        receipt: &ChangeReceipt,
        animate: bool,
    ) -> CanvasEffects {
        let current = DocumentStamp::of(source);
        if self.document != Some(current.key) {
            self.sync(source);
            return self.finish_effects(CanvasEffects {
                redraw: true,
                ..CanvasEffects::default()
            });
        }
        let selection = self.view.selection().clone();
        let focus = self.view.focus_root();
        let gesture_nodes = self.controller.remote_sync_gesture_nodes(&self.view);
        let group_resize = self.last_sample.and_then(|(sample, _)| {
            self.controller
                .group_resize_after_remote(source, &self.view, sample)
        });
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
        let from: Vec<_> = if animate && self.receipt_continues(receipt, current) {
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

        let previous = self.snapshot_if_topology_changed(current);
        self.sync_receipt_view(source, receipt, current, previous);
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
                    focus_root: self.view.focus_root(),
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
            &gesture_nodes,
            &receipt.delta.dirty_nodes,
            group_resize,
        );
        effects.redraw = true;
        for (id, resting, from) in from {
            if let Some(to) = self.view.view_resting_pos(id)
                && to != resting
                && self.view.is_node_effectively_visible(id)
                && !self.controller.has_visual_override(id)
            {
                self.layout_animator.animate_node(id, from, to);
            }
        }
        self.invalidate_frame();
        self.prune_transients(source);
        if focus != self.view.focus_root() {
            effects.events.push(CanvasEvent::FocusRootChanged {
                root: self.view.focus_root(),
                origin: ChangeOrigin::Remote,
            });
        }
        if self.view.selection() != &selection {
            effects.events.push(CanvasEvent::SelectionChanged {
                selection: self.view.selection().clone(),
                origin: ChangeOrigin::Remote,
            });
        }
        self.finish_effects(effects)
    }

    fn reconcile_active_gesture_after_sync<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        newly_folded: &std::collections::BTreeSet<NodeId>,
        gesture_nodes: &[NodeId],
        dirty_nodes: &[NodeId],
        group_resize: Option<(
            crate::ResizeHandle,
            crate::PointerSample,
            Option<crate::PointerSample>,
        )>,
    ) -> CanvasEffects {
        let visible = |node| self.view.is_node_effectively_visible(node);
        let label = match self.pointer {
            Some(HeldPointer::Click { part, .. }) => match part.precise_target() {
                crate::HitTarget::EdgeLabel(edge, index) => Some((edge, index)),
                _ => None,
            },
            _ => None,
        };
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
                            .is_some_and(|node| source.policy().node_draggable(&node)))
            }
            Some(HeldPointer::Adornment { node, .. }) => visible(node),
            Some(HeldPointer::Click { part, .. }) => match part.precise_target() {
                crate::HitTarget::Edge(edge) => source.edge(edge).is_some_and(|edge| {
                    !edge.hidden && self.view.resolve_effective_edge_endpoints(&edge).is_some()
                }),
                crate::HitTarget::EdgeLabel(edge, index) => source.edge(edge).is_some_and(|edge| {
                    !edge.hidden
                        && edge.label_at(index).is_some()
                        && self.view.resolve_effective_edge_endpoints(&edge).is_some()
                }),
                _ => true,
            },
            _ => true,
        };
        if !pointer_survives
            || !self.controller.reconcile_remote_gesture(
                source,
                &self.view,
                newly_folded,
                gesture_nodes,
                dirty_nodes,
                label,
            )
        {
            return self.cancel_gesture();
        }
        if let Some(group_resize) = group_resize {
            self.controller
                .resume_group_resize_after_remote(source, &self.view, group_resize);
        }
        self.refresh_drop_preview(source);
        if self.has_active_gesture() {
            self.gesture_stamp = Some(DocumentStamp::of(source));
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
        effects.apply_outcome = Some(outcome);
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
        let outcome = if if undo { target.undo() } else { target.redo() } {
            let after = DocumentStamp::of(target);
            let unchanged = !after.topology_or_geometry_changed(&before);
            let mut receipt =
                ChangeReceipt::new(target.source_id(), after.revisions, GraphDelta::default())
                    .with_full_resync(!unchanged);
            receipt.base_revisions = before.known_revisions();
            if unchanged || before.key != after.key {
                self.sync(target);
            } else {
                self.clear_view_layout_overrides(None, false);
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
            ApplyOutcome::Applied(receipt)
        } else {
            ApplyOutcome::Noop
        };
        self.view.prune_node_selection();
        self.report_outcome(&mut effects, outcome);
        effects
    }

    pub(super) fn cut_selection<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &mut T,
    ) -> CanvasEffects {
        let nodes = self.selected_visible_nodes();
        if nodes.is_empty() {
            return CanvasEffects::default();
        }
        let mut effects = self.cancel_gesture();
        let mut batch = ChangeBatch::new(vec![GraphChange::Delete {
            nodes,
            edges: Vec::new(),
        }]);
        DocumentStamp::of(target).stamp(&mut batch, false);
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
        if self.external_text_editing && matches!(input, crate::CanvasInput::Key(_)) {
            return self.finish_effects(CanvasEffects::default());
        }
        if let crate::CanvasInput::Key(sample) = &input
            && context.has_keyboard_focus
            && self.profile().bindings.host_shortcut_policy
                == crate::HostShortcutPolicy::HandleInEngine
            && self.profile().bindings.resolve(*sample)
                == Some(crate::KeyBinding::Shortcut(crate::HostShortcut::Paste))
        {
            let mut effects = self.handle_paste(target, text, has_image, handler);
            effects.clear_text_selection = context.has_text_selection
                && matches!(effects.apply_outcome, Some(ApplyOutcome::Applied(_)));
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

    fn paste_graph_clipboard<T: GraphCommandTarget + ?Sized>(
        &self,
        target: &mut T,
    ) -> PasteOutcome {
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
    /// data takes precedence. Return Unhandled to let native paste continue, or
    /// explicitly call the target's paste_clipboard to choose the graph instead.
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
        let mut effects = CanvasEffects::default();
        let mut insert_only = false;
        let pasted = if target.policy().is_read_only() {
            PasteOutcome::Rejected(crate::CommitError::ReadOnly)
        } else {
            effects = self.cancel_for_paste();
            let external = request.text.is_some() || request.has_image;
            match handler(target, request) {
                PasteOutcome::Unhandled if !external => {
                    insert_only = target.paste_is_insert_only();
                    self.paste_graph_clipboard(target)
                }
                other => other,
            }
        };
        let mut effects = self.finish_paste(target, base_revisions, pasted, insert_only, effects);
        if before != self.view.selection {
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
            self.paste_graph_clipboard(target)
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
                );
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
