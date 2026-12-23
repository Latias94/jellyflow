use super::*;

impl StudyCanvasWorkspace {
    pub(super) fn rebuild_passage_index(&mut self, cx: &App) -> bool {
        let store = self.store.read(cx);
        let stamp = DocumentStamp::of(store);
        let delta = stamp.changed_since(&self.indexed_passages);
        let replaced = stamp.key != self.indexed_passages.key;
        self.indexed_passages = stamp;
        if !replaced && !delta.topology && !delta.content {
            return false;
        }
        self.occurrences = Occurrences::index(store.graph(), &self.passages);
        true
    }

    pub(super) fn on_canvas_event(
        &mut self,
        _canvas: &Entity<FlowCanvas<StudyStore>>,
        event: &FlowCanvasEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            FlowCanvasEvent::ContextMenu(req) => {
                self.finish_title_edit(EditExitMode::Suspend, window, cx);
                // Capture before the menu's own mouse-down replaces the native selection.
                let owned = self
                    .canvas
                    .update(cx, |canvas, cx| canvas.has_text_selection(window, cx));
                let text = if owned {
                    gpui_kit::base::TextSelection::selected_text(window, cx)
                } else {
                    String::new()
                };
                self.context_menu = req
                    .is_valid_for(self.store.read(cx))
                    .then_some((*req, text));
                cx.notify();
            }
            FlowCanvasEvent::Engine(
                CanvasEvent::EditRequested(node) | CanvasEvent::NodeDoubleClicked { node, .. },
            ) => {
                self.begin_title_edit(*node, window, cx);
            }
            FlowCanvasEvent::Engine(CanvasEvent::ViewportChanged { .. }) => cx.notify(),
            FlowCanvasEvent::GeometryMeasured => {
                let measured = self.canvas.read(cx).engine().view().measured_node_sizes();
                self.layout.borrow_mut().sizes = measured;
                if self.initial_layout_pending {
                    self.initial_layout_pending = false;
                    self.settle_initial_state(window, cx);
                }
            }
            FlowCanvasEvent::Engine(CanvasEvent::SelectionChanged {
                selection, origin, ..
            }) => {
                // GPUI delivers programmatic selection events after the reveal has finished.
                if *origin == jellyflow::ChangeOrigin::Programmatic
                    && self.reveal_selection.take().as_ref() == Some(selection)
                {
                    return;
                }
                // A later manual selection supersedes earlier reveal targets.
                self.selection_epoch = self.selection_epoch.wrapping_add(1);
                self.active_node = selection.nodes.iter().next().copied();
                self.revealed.set(None);
                self.passage = None;
                cx.notify();
            }
            FlowCanvasEvent::Engine(CanvasEvent::NodeFoldToggled {
                node,
                collapsed,
                view_local: true,
            }) => {
                // Skip redundant second-pass compaction when already handled atomically by `toggle_fold`.
                if let Some(ix) = self
                    .atomic_fold_events
                    .iter()
                    .position(|&entry| entry == (*node, *collapsed))
                {
                    self.atomic_fold_events.swap_remove(ix);
                } else {
                    self.refresh_fold_layout(cx);
                }
                cx.notify();
            }
            FlowCanvasEvent::Engine(
                CanvasEvent::NodeFoldToggled {
                    view_local: false, ..
                }
                | CanvasEvent::FocusRootChanged { .. },
            ) => {
                self.refresh_fold_layout(cx);
                cx.notify();
            }
            FlowCanvasEvent::Engine(CanvasEvent::DropCommitted {
                preview,
                external_payload_id,
                ..
            }) => {
                if let DropIntent::MergeInto { target } = preview.intent {
                    self.canvas
                        .update(cx, |canvas, cx| canvas.select_node(Some(target), cx));
                    self.status_banner = "Merged cards and kept their citations and links.".into();
                } else if matches!(preview.intent, DropIntent::AttachToEdge { .. }) {
                    self.status_banner = "Attached a citation to the reference link.".into();
                } else if external_payload_id.is_some() {
                    self.status_banner = "Added a linked excerpt.".into();
                }
                cx.notify();
            }
            FlowCanvasEvent::GraphMutated => {
                self.rebuild_passage_index(cx);
                self.reconcile_selection_after_mutation(cx);
                cx.notify();
            }
            FlowCanvasEvent::MutationRejected(error) => {
                self.status_banner = format!("Could not update the canvas. {error}");
                cx.notify();
            }
            _ => {}
        }
    }

    pub(super) fn settle_initial_state(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.store.read(cx).document().can_undo() && !self.store.read(cx).document().can_redo()
        {
            let mode = self.layout.borrow().mode;
            self.apply_mindmap_layout(mode, false, window, cx);
            self.store.update(cx, |s, src_cx| {
                s.document_mut().clear_history();
                src_cx.notify();
            });
            self.canvas.update(cx, |c, cx| c.sync_now(cx));
        }

        match self.demo_state {
            DemoState::Full | DemoState::Dark => {
                self.fit_layout(24., None, window, cx);
            }
            DemoState::Folded => {
                let branch = self.root_id;
                let already_collapsed = self.canvas.read(cx).engine().view().is_collapsed(branch);
                let changed = !already_collapsed && self.toggle_fold(branch, false, window, cx);
                self.fit_layout(24., None, window, cx);
                if changed {
                    self.status_banner =
                        "Folded the study root. Use Unfold to show its chapters.".into();
                }
            }
            DemoState::Compact => {
                self.fit_layout(24., None, window, cx);
                self.canvas.update(cx, |c, cx| {
                    c.set_zoom(0.34, None, window, cx);
                });
                self.status_banner =
                    "Compact LOD (34% zoom): cards condense to clean headers while canonical measurements remain locked."
                        .into();
            }
            DemoState::Overview => {
                self.fit_layout(24., None, window, cx);
                self.canvas.update(cx, |c, cx| {
                    c.set_zoom(0.18, None, window, cx);
                });
                self.status_banner =
                    "Overview LOD (18% zoom): bird's-eye semantic blocks preserve spatial orientation."
                        .into();
            }
            DemoState::Focus => {
                self.focus_branch(Some(self.focus_demo_id), window, cx);
                self.status_banner =
                    "Focus Hoist mode: isolated one study branch cleanly without mutating the underlying document."
                        .into();
            }
        }
        cx.notify();
    }

    pub(super) fn reconcile_selection_after_mutation(&mut self, cx: &mut Context<Self>) {
        let valid_active = {
            let store = self.store.read(cx);
            let canvas = self.canvas.read(cx);
            canvas
                .selection()
                .nodes
                .iter()
                .copied()
                .find(|id| store.graph().nodes.contains_key(id))
        };
        if self.active_node != valid_active {
            self.active_node = valid_active;
            self.canvas.update(cx, |c, cx| {
                c.select_node(valid_active, cx);
            });
        }
    }
}
