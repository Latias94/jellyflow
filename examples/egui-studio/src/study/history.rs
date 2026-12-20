use super::*;
pub(crate) const HISTORY_LIMIT: usize = 100;
// A fold has no GraphStore entry. Keep its position in the same undo sequence as
// document edits, including implicit unfolds when adding a child to a folded topic.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Presentation {
    pub(super) preset: Preset,
    pub(super) layout: StudyLayoutMode,
}

impl Presentation {
    fn read(editor: &StudyScene) -> Self {
        Self {
            preset: editor.preset,
            layout: editor.layout_mode,
        }
    }
}

pub(crate) struct Edit {
    revisions: GraphRevisions,
    pub(crate) folds: Vec<(NodeId, bool)>,
    previous: Presentation,
}

fn revision_delta(after: GraphRevisions, before: GraphRevisions) -> GraphRevisions {
    GraphRevisions {
        topology: after.topology.wrapping_sub(before.topology),
        geometry: after.geometry.wrapping_sub(before.geometry),
        content: after.content.wrapping_sub(before.content),
    }
}

impl Edit {
    // GraphStore exposes no stack depth. Each independent transaction advances one or
    // more axes, and replay advances exactly the same axes, even for a mixed batch.
    fn replay(&self, store: &mut StudyStore, redo: bool) -> bool {
        let advance = if redo {
            GraphStore::redo
        } else {
            GraphStore::undo
        };
        let rollback = if redo {
            GraphStore::undo
        } else {
            GraphStore::redo
        };
        let start = store.revisions();
        let mut steps = 0;
        loop {
            let done = revision_delta(store.revisions(), start);
            if done == self.revisions {
                return true;
            }
            if done.topology > self.revisions.topology
                || done.geometry > self.revisions.geometry
                || done.content > self.revisions.content
                || !advance(store)
            {
                // The bounded store may have evicted part of the oldest group.
                // Never apply its presentation or leave the graph half restored.
                for _ in 0..steps {
                    rollback(store);
                }
                return false;
            }
            steps += 1;
        }
    }
}

impl StudyScene {
    pub(crate) fn presentation(&self) -> Presentation {
        Presentation::read(self)
    }
    pub(crate) fn reset_history(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.folded.clear();
        self.changed_topic_folds.clear();
        self.history_document = self.store.document_key();
        self.revisions = self.store.revisions();
        self.previous = self.presentation();
    }
    pub(crate) fn restore_presentation(&mut self, state: Presentation) {
        if self.preset != state.preset {
            self.set_preset(state.preset);
        }
        self.theme_layout_pending = false;
        self.layout_mode = state.layout;
        self.sync_topic_profile();
    }
    pub(crate) fn record(&mut self) -> bool {
        if self.history_document != self.store.document_key() {
            self.reset_history();
            return false;
        }
        let current = self.presentation();

        let revisions = revision_delta(self.store.revisions(), self.revisions);
        if revisions.topology != 0 {
            // A removed topic loses its view override without a fold event.
            self.changed_topic_folds.extend(
                self.folded
                    .iter()
                    .filter(|id| !self.store.graph().nodes.contains_key(id)),
            );
        }
        let mut folds = Vec::new();
        for id in std::mem::take(&mut self.changed_topic_folds) {
            let collapsed = self.store.graph().nodes.contains_key(&id)
                && self.canvas.engine.view().is_collapsed(id);
            let changed = if collapsed {
                self.folded.insert(id)
            } else {
                self.folded.remove(&id)
            };
            if changed {
                folds.push((id, !collapsed));
            }
        }
        if revisions != GraphRevisions::default() || !folds.is_empty() || current != self.previous {
            if self.undo.len() == HISTORY_LIMIT {
                self.undo.pop_front();
            }
            self.undo.push_back(Edit {
                revisions,
                folds,
                previous: std::mem::replace(&mut self.previous, current),
            });
            self.store.seal_undo_group();
            self.revisions = self.store.revisions();
            self.redo.clear();
            return true;
        }
        false
    }

    pub(crate) fn history(&mut self, redo: bool) {
        self.history_step(redo);
        self.reconcile_rename();
    }

    pub(super) fn history_step(&mut self, redo: bool) {
        self.suspend_rename();
        self.record();
        let entry = if redo {
            self.redo.pop()
        } else {
            self.undo.pop_back()
        };
        let Some(mut entry) = entry else { return };

        let before = self.canvas.capture_layout_rect_snapshot(&self.store);
        if !entry.replay(&mut self.store, redo) {
            self.revisions = self.store.revisions();
            if redo {
                self.redo.push(entry);
            } else if self.store.policy().is_read_only() {
                self.undo.push_back(entry);
            } else {
                self.undo.clear();
            }
            self.status = "The full edit is no longer available.".into();
            return;
        }
        self.status = if redo { "Redo" } else { "Undo" }.into();
        let state = &entry.previous;
        let switched = state.preset != self.preset || state.layout != self.layout_mode;
        if switched {
            self.restore_presentation(*state);
        }
        self.canvas.engine.sync(&self.store);
        for (id, collapsed) in &mut entry.folds {
            if *collapsed {
                self.folded.insert(*id);
            } else {
                self.folded.remove(id);
            }
            self.canvas
                .set_view_collapsed(&self.store, *id, Some(*collapsed));
            *collapsed = !*collapsed;
        }
        self.refresh_fold_layout();
        self.canvas
            .animate_layout_from_rect_snapshot(&before, &self.store);
        if switched {
            self.fit_layout(46., Some(ViewportTransition::SPRING));
        }
        self.revisions = self.store.revisions();
        std::mem::swap(&mut self.previous, &mut entry.previous);
        if redo {
            self.undo.push_back(entry);
        } else {
            self.redo.push(entry);
        }
    }
}
