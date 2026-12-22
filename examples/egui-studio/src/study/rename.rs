use super::*;

#[derive(Default, PartialEq, Eq)]
pub(super) enum EditorState {
    #[default]
    Unmounted,
    Mounted,
    Blurred,
    Cancel,
}

impl Rename {
    pub(super) fn finish_ime(&mut self, ctx: &Context, id: egui::Id, ime: ImeState) {
        if ime.committed {
            // TextEdit applies the events in order and selects the entire final
            // preedit. Removing that range preserves every preceding commit,
            // including replacements in the middle of a title.
            let mut confirmed = self.edit.draft().clone();
            if ime.preedit_after_commit
                && let Some(range) =
                    TextEdit::load_state(ctx, id).and_then(|state| state.cursor.char_range())
            {
                egui::TextBuffer::delete_char_range(&mut confirmed, range.as_sorted_char_range());
            }
            self.before_preedit = Some(confirmed);
        }
        if !ime.active
            && let Some(confirmed) = self.before_preedit.take()
        {
            // Legacy Disabled can leave temporary text in the widget.
            *self.edit.draft_mut() = confirmed;
        }
    }
}

impl StudyScene {
    pub(super) fn cancel_rename(&mut self) {
        self.rename = None;
        self.canvas.set_editing_node(None);
    }

    pub(crate) fn suspend_rename(&mut self) {
        if let Some(session) = &mut self.rename {
            if let Some(confirmed) = session.before_preedit.take() {
                *session.edit.draft_mut() = confirmed;
            }
            session.edit.suspend();
            session.needs_focus = false;
            self.canvas.set_editing_node(None);
        }
    }

    pub(crate) fn reconcile_rename(&mut self) -> Option<EditReconcile> {
        let edit = &mut self.rename.as_mut()?.edit;
        let live = self
            .store
            .graph()
            .nodes
            .get(&edit.target())
            .map(|n| &n.data.title);
        let state = edit.reconcile(self.store.document_key(), live);
        match state {
            EditReconcile::WrongDocument => self.cancel_rename(),
            EditReconcile::Conflicted | EditReconcile::Missing => self.suspend_rename(),
            _ => {}
        }
        Some(state)
    }

    pub(super) fn start_rename(&mut self, node: NodeId) {
        self.reconcile_rename();
        let Some(card) = self.store.graph().nodes.get(&node) else {
            return;
        };
        if card.data.is_frame || card.is_container {
            return;
        }
        if let Some(session) = &mut self.rename {
            if session.edit.target() == node {
                if session.edit.conflict().is_none() {
                    session.needs_focus = true;
                    self.reveal_node(node, true);
                    self.promote_rename();
                }
                return;
            }
            if session.edit.is_dirty() {
                self.status = "Finish the current rename first.".into();
                return;
            }
        }
        self.rename = Some(Rename {
            edit: EditSession::new_pending(
                self.store.document_key(),
                node,
                card.data.title.clone(),
            ),
            needs_focus: true,
            before_preedit: None,
        });
        self.reveal_node(node, true);
        self.promote_rename();
    }

    pub(super) fn promote_rename(&mut self) {
        let engine = &self.canvas.engine;
        // A resize debounce also reports Panning, but the camera is already stationary.
        if engine.is_viewport_moving() && engine.pending_viewport_settle_wake().is_none() {
            return;
        }
        let full = self.lod() == NodeLod::Full;
        let Some(session) = &mut self.rename else {
            return;
        };
        let edit = &mut session.edit;
        if edit.phase() == EditPhase::Active || !session.needs_focus {
            return;
        }
        let node = edit.target();
        if full && self.canvas.engine.view().is_node_effectively_visible(node) {
            edit.promote_active();
            self.canvas.begin_edit(node);
        } else {
            self.suspend_rename();
        }
    }

    pub(super) fn commit_rename(&mut self, commit: bool, painter: &egui::Painter) {
        if !commit {
            self.cancel_rename();
            return;
        }
        if !matches!(
            self.reconcile_rename(),
            Some(EditReconcile::Dirty | EditReconcile::Clean)
        ) {
            return;
        }
        let Some(edit) = self.rename.as_ref().map(|session| &session.edit) else {
            return;
        };
        let node = edit.target();
        let Some(card) = self.store.graph().nodes.get(&node) else {
            return;
        };
        let next = edit.draft().trim();
        if !edit.is_dirty() || next == card.data.title {
            self.rename = None;
            self.canvas.set_editing_node(None);
            return;
        }
        if next.is_empty() {
            self.suspend_rename();
            self.status = "Enter a non-empty title.".into();
            return;
        }
        let style = styles::node_style(
            &self.palette,
            &self.theme,
            &self.store,
            node,
            self.policy().layout.branch_layout_mode(),
        );
        let mut geometry = LayoutGeometry::sizes_from_view(self.canvas.engine.view());
        let old = styles::measure_card(painter, card, style, &geometry);
        let mut renamed = card.clone();
        renamed.data.title = next.to_owned();
        let new = if self.topics {
            styles::topic_size(
                painter,
                next,
                style,
                self.canvas.engine.view().has_branch_children(node),
            )
        } else {
            styles::measure_card(painter, &renamed, style, &geometry)
        };
        let before = self.canvas.capture_layout_rect_snapshot(&self.store);
        geometry.node_sizes.insert(node, new);
        let policy = self.policy().with_reflow(ReflowPolicy::LocalSlackFirst);
        let outcome = self
            .store
            .try_transaction::<_, jellyflow_mindmap::MindmapError>(|tx| {
                tx.update_node_data(node, |card| card.title = renamed.data.title)?;
                if self.topics {
                    tx.resize_node(node, NodeSizing::fixed_size(new))?;
                }
                if old != new {
                    let changes = if self.layout_mode == StudyLayoutMode::Shoal {
                        shoal_changes(&tx.as_source(), geometry, branch_roots(tx.graph()))?
                    } else {
                        plan_mindmap_command(
                            &tx.as_source(),
                            &policy,
                            &geometry,
                            &mut self.layout_scratch,
                            &MindmapCommand::ReflowOnSizeChange {
                                changed_nodes: vec![node],
                                anchor: (!self.topics).then_some(node),
                            },
                        )?
                        .changes
                    };
                    tx.apply_changes(&changes)?;
                }
                Ok(())
            });
        match outcome {
            Ok(_) => {
                self.rename = None;
                self.canvas.set_editing_node(None);
                self.status = "Renamed.".to_owned();
                self.reflow_from_snapshot(&before);
            }
            Err(error) => {
                self.suspend_rename();
                self.status = error.to_string();
            }
        }
    }

    pub(super) fn overwrite_rename(&mut self, painter: &egui::Painter) {
        let Some(session) = &mut self.rename else {
            return;
        };
        if let Some(live) = session.edit.conflict().cloned() {
            session.edit.accept_live_as_baseline(live);
            self.commit_rename(true, painter);
        }
    }

    pub(crate) fn rename_banner(&mut self, ui: &mut Ui) {
        self.reconcile_rename();
        let Some(session) = &self.rename else { return };
        let edit = &session.edit;
        if edit.phase() != EditPhase::Suspended || session.needs_focus {
            return;
        }
        let node = edit.target();
        let missing = !self.store.graph().nodes.contains_key(&node);
        let conflict = edit.conflict();
        // The canvas normally consumes the next auto ID. Keep keyboard focus on it
        // when the banner inserts widgets ahead of it (including during F2 resume).
        let canvas_focused = ui.memory(|m| m.has_focus(ui.next_auto_id()));
        let (resume, overwrite, discard) = egui::Frame::new()
            .fill(ui.visuals().panel_fill)
            .inner_margin(egui::Margin::symmetric(8, 5))
            .show(ui, |ui| {
                let actions = ui
                    .horizontal_wrapped(|ui| {
                        ui.strong(if missing {
                            "Card deleted. Your draft is still available."
                        } else if conflict.is_some() {
                            "Title changed while editing."
                        } else {
                            "Rename paused."
                        });
                        let resume =
                            !missing && conflict.is_none() && ui.button("Resume editing").clicked();
                        let overwrite =
                            conflict.is_some() && ui.button("Overwrite live title").clicked();
                        if ui.button("Copy draft").clicked() {
                            ui.ctx().copy_text(edit.draft().clone());
                        }
                        (resume, overwrite, ui.button("Discard draft").clicked())
                    })
                    .inner;
                if let Some(live) = conflict {
                    ui.add(egui::Label::new(format!("Live title · {live}")).truncate());
                }
                ui.add(egui::Label::new(format!("Draft · {}", edit.draft())).truncate());
                actions
            })
            .inner;
        if canvas_focused {
            ui.memory_mut(|m| m.request_focus(ui.next_auto_id()));
        }
        if resume {
            self.start_rename(node);
        } else if overwrite {
            self.overwrite_rename(ui.painter());
        } else if discard {
            self.cancel_rename();
        }
    }

    pub(super) fn finish_rename(&mut self, ui: &Ui, editor: EditorState, composing: bool) {
        let ctx = ui.ctx();
        // The adapter may clear editing_node before the old TextEdit gets a blur pass.
        // Defer blur while the pointer is down so toolbar history wins on release.
        if let Some(session) = &mut self.rename
            && session.edit.phase() == EditPhase::Active
        {
            let blurred = editor != EditorState::Mounted
                || self.canvas.editing_node() != Some(session.edit.target());
            if (composing || session.before_preedit.is_some())
                && (blurred || ctx.input(|i| !i.focused))
            {
                self.suspend_rename();
                ctx.request_repaint();
            } else if blurred {
                let commit = editor != EditorState::Cancel;
                if commit && ctx.input(|i| i.pointer.any_down()) {
                    self.canvas.set_editing_node(None);
                } else {
                    self.commit_rename(commit, ui.painter());
                    if ctx.input(|i| i.key_pressed(Key::Enter) || i.key_pressed(Key::Escape)) {
                        self.canvas.end_edit(ctx);
                    }
                    ctx.request_discard("Finish inline edit");
                }
            }
        }
    }
}
