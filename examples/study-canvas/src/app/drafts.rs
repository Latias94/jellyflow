use super::*;
use jellyflow::{GraphTransaction, StoreError};
use jellyflow_mindmap::{MindmapError, MindmapPolicy, ReflowAnchorPolicy};
#[derive(Clone, Copy, PartialEq)]
pub(super) enum EditExitMode {
    Suspend,
    Commit,
    Discard,
}

#[derive(Clone, Default, PartialEq, Debug)]
pub(super) struct CardBaseline {
    pub(super) title: String,
    pub(super) note: String,
}

impl CardBaseline {
    pub(super) fn new(title: impl Into<String>, note: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            note: note.into(),
        }
    }
}

// Editing one field must not turn an incoming change to the other into a conflict.
pub(super) struct CardDraft {
    pub(super) title: EditSession<String>,
    pub(super) note: EditSession<String>,
    pub(super) overwrite_pending: bool,
}

impl CardDraft {
    pub(super) fn reconcile(
        &mut self,
        document: DocumentKey,
        title: &str,
        note: &str,
    ) -> (CardBaseline, bool) {
        for (field, live) in [(&mut self.title, title), (&mut self.note, note)] {
            if field.draft() == live {
                field.accept_live_as_baseline(live.to_owned());
            } else {
                field.reconcile(document, Some(&live.to_owned()));
            }
        }
        let values = CardBaseline::new(self.title.draft(), self.note.draft());
        (
            values,
            self.title.conflict().is_some() || self.note.conflict().is_some(),
        )
    }

    pub(super) fn is_dirty(&self) -> bool {
        self.title.is_dirty() || self.note.is_dirty()
    }
}

#[derive(Default)]
pub(super) struct CardEditor {
    pub(super) active: Option<NodeId>,
    pub(super) drafts: BTreeMap<NodeId, CardDraft>,
}

impl CardEditor {
    pub(super) fn sync_document(&mut self, document: DocumentKey) {
        if self
            .drafts
            .values()
            .next()
            .is_some_and(|draft| draft.title.document() != document)
        {
            self.drafts.clear();
            self.active = None;
        }
    }

    pub(super) fn begin(
        &mut self,
        document: DocumentKey,
        id: NodeId,
        title: &str,
        note: &str,
    ) -> (CardBaseline, bool) {
        self.sync_document(document);
        self.active = Some(id);
        let draft = self.drafts.entry(id).or_insert_with(|| CardDraft {
            title: EditSession::new_active(document, id, title.to_owned()),
            note: EditSession::new_active(document, id, note.to_owned()),
            overwrite_pending: false,
        });
        draft.title.promote_active();
        draft.note.promote_active();
        let (values, conflict) = draft.reconcile(document, title, note);
        draft.overwrite_pending &= draft.is_dirty();
        (values, conflict || draft.overwrite_pending)
    }

    pub(super) fn changes<'a>(
        &self,
        values: &'a CardBaseline,
    ) -> (Option<&'a str>, Option<&'a str>) {
        let draft = &self.drafts[&self.active.expect("active card")];
        (
            (&values.title != draft.title.baseline()).then_some(&values.title),
            (&values.note != draft.note.baseline()).then_some(&values.note),
        )
    }

    pub(super) fn remember(&mut self, values: &CardBaseline) -> &mut CardDraft {
        let draft = self
            .drafts
            .get_mut(&self.active.expect("active card"))
            .expect("active draft");
        draft.title.draft_mut().clone_from(&values.title);
        draft.note.draft_mut().clone_from(&values.note);
        draft
    }

    pub(super) fn prepare_commit(
        &mut self,
        current: &StudyCard,
        values: &mut CardBaseline,
    ) -> bool {
        let draft = self.remember(values);
        let (reconciled, conflict) =
            draft.reconcile(draft.title.document(), &current.title, &current.note);
        *values = reconciled;
        if conflict {
            // The next Enter confirms this version only. Recheck both fields on retry.
            draft.overwrite_pending = true;
            draft.title.accept_live_as_baseline(current.title.clone());
            draft.note.accept_live_as_baseline(current.note.clone());
        }
        !conflict
    }

    pub(super) fn finish(&mut self, mode: EditExitMode, values: &CardBaseline) {
        let Some(id) = self.active else { return };
        let draft = self.remember(values);
        if mode == EditExitMode::Suspend && draft.is_dirty() {
            draft.title.suspend();
            draft.note.suspend();
        } else {
            self.drafts.remove(&id);
        }
        self.active = None;
    }
}

impl StudyCanvasWorkspace {
    pub(super) fn begin_title_edit(
        &mut self,
        node: NodeId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let document = self.store.read(cx).document_key();
        self.edit.sync_document(document);
        if self.edit.active == Some(node) {
            return;
        }
        self.finish_title_edit(EditExitMode::Suspend, window, cx);
        let Some(card) = self.store.read(cx).graph().nodes.get(&node) else {
            return;
        };
        let title = card.data.title.clone();
        let note = card.data.note.clone();
        let started = self.canvas.update(cx, |canvas, cx| {
            let _ = canvas.select_node(Some(node), cx);
            if canvas.render_options().resolve_lod(canvas.viewport().zoom) != NodeLod::Full
                || !canvas.visible_node_ids().contains(&node)
            {
                canvas.focus_node(node, true, None, window, cx);
            }
            canvas.set_editing_node(Some(node), cx);
            canvas.editing_node() == Some(node)
        });
        if started {
            let (CardBaseline { title, note }, conflict) =
                self.edit.begin(document, node, &title, &note);
            self.status_banner = if conflict {
                "Conflict · Draft restored · Save to overwrite or discard draft"
            } else if self.edit.drafts[&node].is_dirty() {
                "Draft restored"
            } else {
                "Editing · Enter to save"
            }
            .into();
            self.note_input
                .update(cx, |input, cx| input.set_value(note, window, cx));
            self.title_input.update(cx, |input, cx| {
                input.set_value(title, window, cx);
                input.select_all(window, cx);
                input.focus(window, cx);
            });
            cx.notify();
        }
    }

    pub(super) fn update_card_inputs(
        &self,
        values: CardBaseline,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for (input, value) in [
            (&self.title_input, values.title),
            (&self.note_input, values.note),
        ] {
            if input.read(cx).value().as_ref() != value {
                input.update(cx, |input, cx| input.set_value(value, window, cx));
            }
        }
    }

    pub(super) fn finish_title_edit(
        &mut self,
        mode: EditExitMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit.sync_document(self.store.read(cx).document_key());
        let Some(node) = self.edit.active else { return };
        let mut values = CardBaseline::new(
            self.title_input.read(cx).value().to_string(),
            self.note_input.read(cx).value().to_string(),
        );
        if mode == EditExitMode::Commit {
            if self.editor_composing(cx) {
                return;
            }
            let Some(card) = self.store.read(cx).graph().nodes.get(&node) else {
                self.edit.remember(&values);
                self.status_banner =
                    "Card unavailable · Draft kept · Undo the removal to retry".into();
                cx.notify();
                return;
            };
            if !self.edit.prepare_commit(&card.data, &mut values) {
                self.update_card_inputs(values, window, cx);
                self.status_banner = "Conflict · Card updated elsewhere · Press Enter again to overwrite or discard draft".into();
                cx.notify();
                return;
            }
            let (title, note) = self.edit.changes(&values);
            let result = self.store.update(cx, |store, cx| {
                let layout = self.layout.borrow();
                let style = layout
                    .preset
                    .theme
                    .resolve_node_style_in_layout(
                        store,
                        &mut store.palette.borrow_mut(),
                        node,
                        Some(layout.mode.orientation()),
                    )
                    .0;
                let result = edit_card(store, node, title, note, &layout, |n| {
                    self.card_measurer.measure(n, style)
                });
                if matches!(result, Ok(Some(_))) {
                    cx.notify();
                }
                result
            });
            match result {
                Ok(Some(delta)) => {
                    self.canvas.update(cx, |canvas, cx| {
                        canvas.sync_now(cx);
                        canvas.compensate_world_shift(delta, cx)
                    });
                    self.status_banner = "Saved card.".into();
                }
                Ok(None) => self.status_banner = "Kept the original card.".into(),
                Err(error) => {
                    self.update_card_inputs(values, window, cx);
                    self.status_banner = format!("Could not save card. {error} · Draft kept");
                    cx.notify();
                    return;
                }
            }
        } else if mode == EditExitMode::Discard {
            self.status_banner = "Draft discarded.".into();
        } else if self.edit.changes(&values) != (None, None) {
            self.status_banner = "Draft suspended · Reopen the card to continue".into();
        } else {
            self.status_banner = "Kept the original card.".into();
        }
        self.edit.finish(mode, &values);
        self.canvas.update(cx, |canvas, cx| {
            if mode == EditExitMode::Suspend && !self.editor_focused(window, cx) {
                canvas.set_editing_node(None, cx)
            } else {
                canvas.end_edit(window, cx)
            }
        });
        cx.notify();
    }

    pub(super) fn suspend_drafts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(view) = self.research.get(&self.kind) {
            view.update(cx, |view, cx| view.suspend_draft(cx));
        } else {
            self.finish_title_edit(EditExitMode::Suspend, window, cx);
        }
    }
}
pub(super) fn edit_card(
    store: &mut StudyStore,
    node: NodeId,
    draft: Option<&str>,
    note: Option<&str>,
    layout: &StudyLayout,
    measure: impl FnOnce(&Node<StudyCard>) -> jellyflow::CanvasSize,
) -> Result<Option<CanvasPoint>, MindmapError> {
    let title = draft.map(str::trim).filter(|s| !s.is_empty());
    let current = store
        .graph()
        .nodes
        .get(&node)
        .ok_or(StoreError::MissingNode(node))?;
    if title.is_none_or(|t| current.data.title == t) && note.is_none_or(|n| current.data.note == n)
    {
        return Ok(None);
    }
    let delta = store
        .document_mut()
        .try_transaction::<_, MindmapError>(|tx| {
            tx.update_node_data(node, |card| {
                if let Some(title) = title {
                    title.clone_into(&mut card.title);
                }
                if let Some(note) = note {
                    note.clone_into(&mut card.note);
                }
            })?;
            let card = &tx.graph().nodes[&node];
            if !card.is_container {
                let mut geometry = layout.geometry();
                geometry.node_sizes.insert(node, measure(card));
                let mut policy = layout
                    .mode
                    .policy()
                    .with_reflow_anchor(ReflowAnchorPolicy::LocalSlackFirst);
                // The local solver requires a frame-free tree. Keep tight fitting for
                // edits that can move a frame or one of its members.
                if !tree_needs_container_fit(&tx.as_source(), node) {
                    policy.container_fit = None;
                }
                return reflow_card(tx, node, &policy, &geometry);
            }
            Ok(CanvasPoint::default())
        })?;
    Ok(Some(delta))
}

fn tree_needs_container_fit(source: &impl GraphSource, mut root: NodeId) -> bool {
    while let Some(parent) = source.node(root).and_then(|n| n.hierarchy_parent()) {
        root = parent;
    }
    let mut pending = vec![root];
    while let Some(id) = pending.pop() {
        if source
            .node(id)
            .is_some_and(|n| n.is_container || n.container.is_some())
        {
            return true;
        }
        source.for_each_branch_child(Some(id), &mut |child| pending.push(child));
        source.for_each_branch_summary_child(id, &mut |child| pending.push(child));
    }
    false
}

pub(super) fn reflow_card(
    tx: &mut GraphTransaction<'_, StudyCard, StudyEdgeData, ()>,
    node: NodeId,
    policy: &MindmapPolicy,
    geometry: &LayoutGeometry,
) -> Result<CanvasPoint, MindmapError> {
    let plan = plan_mindmap_command(
        &tx.as_source(),
        policy,
        geometry,
        &mut LayoutScratch::default(),
        &MindmapCommand::ReflowOnSizeChange {
            changed_nodes: vec![node],
            anchor: Some(node),
        },
    )?;
    tx.apply_changes(&plan.changes)?;
    Ok(plan.anchor_world_delta)
}
