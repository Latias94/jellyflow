use gpui_kit::{Focusable as _, Keystroke};
use jellyflow_gpui_kit::key_sample_from_keystroke;
use jellyflow_mindmap::{
    FocusScope, MindmapKeyIntent as Intent, navigate_branch, resolve_mindmap_key,
};

use super::*;

impl StudyCanvasWorkspace {
    pub(super) fn editor_composing(&self, cx: &App) -> bool {
        self.title_input.read(cx).is_composing() || self.note_input.read(cx).is_composing()
    }

    pub(super) fn editor_focused(&self, window: &Window, cx: &App) -> bool {
        [&self.title_input, &self.note_input]
            .iter()
            .any(|input| input.read(cx).focus_handle(cx).is_focused(window))
    }

    pub(super) fn on_shortcut(
        &mut self,
        key: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(view) = self.research.get(&self.kind) {
            if view.update(cx, |view, cx| view.shortcut(key, window, cx)) {
                cx.stop_propagation();
                window.prevent_default();
            }
            return;
        }
        let editor_focused = self.editor_focused(window, cx);
        let search = self.search_input.read(cx);
        if (editor_focused && self.editor_composing(cx))
            || (search.focus_handle(cx).is_focused(window) && search.is_composing())
        {
            return;
        }
        let mods = key.modifiers;
        if key.key == "f" && (mods.control || mods.platform) && !mods.alt && !mods.shift {
            self.toggle_search(window, cx);
        } else if search.focus_handle(cx).is_focused(window)
            && self.search.is_some()
            && mods == Default::default()
            && matches!(key.key.as_str(), "up" | "down")
        {
            self.step_search(key.key == "down", cx);
        } else if editor_focused {
            let scope = FocusScope::InlineTextEdit {
                ime_composing: false,
            };
            if key_intent(scope, key) != Some(Intent::ExitEdit) {
                return;
            }
            self.finish_title_edit(EditExitMode::Suspend, window, cx);
            window.focus(&self.canvas.read(cx).focus_handle(cx), cx);
        } else if key.key == "escape"
            && !crate::workspaces::can_restore(
                self.canvas.read(cx).has_active_gesture(),
                self.pending_drag.borrow().is_some() || cx.has_active_drag(),
                || {
                    self.canvas
                        .update(cx, |canvas, cx| canvas.has_text_selection(window, cx))
                },
            )
        {
            let pending = self.pending_drag.borrow_mut().take().is_some();
            if pending && !self.canvas.read(cx).has_active_gesture() {
                self.canvas
                    .update(cx, |canvas, cx| canvas.cancel_external_drag(window, cx));
                cx.stop_propagation();
                window.prevent_default();
            }
            return;
        } else if key.key == "escape" && self.context_menu.take().is_some() {
            cx.notify();
        } else if key.key == "escape" && self.search.is_some() {
            self.toggle_search(window, cx);
        } else if key.key == "escape" && self.peek.is_some() {
            self.cancel_peek(cx);
        } else if key.key == "enter"
            && mods == Default::default()
            && self.search.is_none()
            && let Some(peek) = &self.peek
        {
            self.activate_card(peek.node, None, window, cx);
        } else if key.key == "escape" && self.chooser.take().is_some() {
            cx.notify();
        } else if key.key == "escape" && self.search.is_none() && self.return_from_reveal(cx) {
            window.prevent_default();
        } else if key.key == "escape" {
            let tag = self.active_tag.borrow().clone();
            if let Some(tag) = tag {
                self.toggle_tag_filter(tag, window, cx);
            } else if !crate::workspaces::escape_focus_or_selection(&self.canvas, window, cx) {
                return;
            }
        } else if key.key == "0"
            && (mods.control || mods.platform)
            && mods.shift
            && !mods.alt
            && self.canvas.read(cx).focus_handle(cx).is_focused(window)
        {
            self.fit_layout(28., Some(ViewportTransition::FAST), window, cx);
        } else {
            if self.search.is_none() {
                self.cancel_peek(cx);
            }
            let canvas = self.canvas.read(cx);
            let canvas_focused = canvas.focus_handle(cx).is_focused(window);
            let outline_focused = self.outline_focus.is_focused(window);
            if canvas_focused && canvas.has_active_gesture() {
                return;
            }
            if key.key == "l" && mods == Default::default() && canvas_focused {
                let selection = canvas.selection();
                if selection.nodes.len() == 1
                    && let Some(&node) = selection.nodes.first()
                    && self
                        .store
                        .read(cx)
                        .graph()
                        .nodes
                        .get(&node)
                        .is_some_and(|card| !card.is_container)
                {
                    self.selected_action(chrome::StudyAction::Connect, window, cx);
                    cx.stop_propagation();
                    window.prevent_default();
                    return;
                }
            }
            // Intercept bare `F` before the canvas default binding so keyboard fold uses the
            // same single-step atomic compaction helper as badge, toolbar, and outline controls.
            if key.key == "f"
                && mods == Default::default()
                && (outline_focused
                    || (canvas_focused && canvas.profile().bindings.branch_shortcuts))
            {
                let selection = canvas.selection();
                let target = if outline_focused {
                    outline_target(self.active_node, &selection)
                } else {
                    selection.nodes.first().copied()
                };
                if let Some(node) = target {
                    self.toggle_fold(node, true, window, cx);
                    cx.notify();
                    cx.stop_propagation();
                    window.prevent_default();
                    return;
                }
            }
            let scope = if outline_focused {
                FocusScope::OutlineRow
            } else if canvas_focused && self.canvas_mode == CanvasMode::Mindmap {
                FocusScope::CanvasNode
            } else {
                return;
            };
            // Deleting the active row invalidates the target, but history remains available.
            if scope == FocusScope::OutlineRow
                && (mods.control || mods.platform)
                && !mods.alt
                && (key.key == "z" || (key.key == "y" && !mods.shift))
            {
                self.canvas.update(cx, |canvas, cx| {
                    if mods.shift || key.key == "y" {
                        canvas.redo(window, cx);
                    } else {
                        canvas.undo(window, cx);
                    }
                });
                window.focus(&self.outline_focus, cx);
                cx.stop_propagation();
                window.prevent_default();
                return;
            }
            let selection = canvas.selection();
            let target = if scope == FocusScope::OutlineRow {
                outline_target(self.active_node, &selection)
            } else {
                self.active_node
            };
            let Some(node) = target.filter(|&node| self.store.read(cx).card(node).is_ok()) else {
                return;
            };
            if (mods.control || mods.platform) && mods.shift && !mods.alt {
                let action = match key.key.as_str() {
                    "p" => chrome::StudyAction::WrapSelection,
                    "s" => chrome::StudyAction::AddSummary,
                    "b" => chrome::StudyAction::ChangeConnector,
                    _ => return,
                };
                self.selected_action(action, window, cx);
                cx.stop_propagation();
                window.prevent_default();
                return;
            }
            let Some(intent) = key_intent(scope, key) else {
                return;
            };
            let nodes = selection.nodes.into_iter().collect();
            match intent {
                Intent::InsertSibling(position) => {
                    self.add_branch(node, Some(position), window, cx)
                }
                Intent::InsertChild => self.add_branch(node, None, window, cx),
                Intent::Navigate(direction) => {
                    let next = navigate_branch(
                        self.store.read(cx),
                        canvas.engine().view(),
                        &self.layout.borrow().mode.policy(),
                        node,
                        direction,
                    );
                    if let Some(next) = next {
                        self.canvas.update(cx, |canvas, cx| {
                            if canvas.visible_node_ids().contains(&next) {
                                canvas.select_node(Some(next), cx);
                            } else {
                                canvas.focus_node(
                                    next,
                                    true,
                                    Some(ViewportTransition::FAST),
                                    window,
                                    cx,
                                );
                            }
                        });
                    }
                }
                Intent::Edit => self.begin_title_edit(node, window, cx),
                Intent::Outdent => {
                    self.run_command(MindmapCommand::Outdent { nodes }, None, window, cx);
                }
                Intent::Indent => {
                    self.run_command(MindmapCommand::Indent { nodes }, None, window, cx);
                }
                Intent::MoveSibling(direction) => {
                    self.run_command(
                        MindmapCommand::MoveSibling { node, direction },
                        None,
                        window,
                        cx,
                    );
                }
                Intent::Delete if scope == FocusScope::OutlineRow => {
                    self.canvas
                        .update(cx, |canvas, cx| canvas.delete_selection(window, cx));
                }
                _ => return,
            }
        }
        cx.stop_propagation();
        window.prevent_default();
    }

    pub(super) fn add_branch(
        &mut self,
        anchor: NodeId,
        position: Option<SiblingPosition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let node = chrome::new_topic(CanvasPoint::default());
        let id = node.id;
        let new_node = self.pending_card(&node);
        let command = match position {
            Some(position) => MindmapCommand::InsertSibling {
                anchor,
                position,
                new_node,
                side: None,
            },
            None => MindmapCommand::InsertChild {
                parent: anchor,
                new_node,
                side: None,
            },
        };
        if self.run_command(command, Some(node), window, cx) {
            self.canvas.update(cx, |canvas, cx| {
                if position.is_some() && canvas.engine().view().focus_root() == Some(anchor) {
                    canvas.set_focus_root(None, window, cx);
                }
            });
            self.begin_title_edit(id, window, cx);
        }
    }

    pub(super) fn pending_card(&self, node: &Node<StudyCard>) -> PendingNodeSpec {
        let style = self
            .layout
            .borrow()
            .preset
            .theme
            .resolve_node_style(1, None);
        let mut spec = PendingNodeSpec::new(node.id, self.card_measurer.measure(node, style));
        spec.sizing = node.sizing;
        spec
    }

    pub(super) fn quick_add_excerpt(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let passage = &self.passages[index];
        let store = self.store.read(cx);
        let stale = self
            .pinned_collector
            .is_some_and(|target| !store.graph().nodes.contains_key(&target.parent));
        if stale {
            self.pinned_collector = None;
        }
        let mut collector = collector_for(store, self.pinned_collector, self.root_id);
        let canvas = self.canvas.read(cx);
        let size = canvas.viewport_size();
        let pos = canvas
            .viewport()
            .canvas_point_at_screen(jellyflow::ViewPoint::new(
                size.width * 0.5,
                size.height * 0.5,
            ))
            .unwrap_or_default();
        let node = passage.excerpt_node(pos);
        let id = node.id;
        let command = collector.as_ref().and_then(|target| {
            target.next_command(
                store,
                &self.layout.borrow().mode.policy(),
                self.pending_card(&node),
            )
        });
        if let Some(command) = command {
            if !self.run_command(command, Some(node), window, cx) {
                return;
            }
            if let Some(parent) = self.store.read(cx).graph().nodes[&id].hierarchy_parent()
                && self.canvas.read(cx).engine().view().is_collapsed(parent)
            {
                self.toggle_fold(parent, true, window, cx);
            }
            if let Some(cursor) = &mut collector {
                cursor.after_sibling = Some(id);
            }
            if self.pinned_collector.is_some() {
                self.pinned_collector = collector;
            }
        } else {
            let result = self.store.update(cx, |store, cx| {
                let result = store
                    .document_mut()
                    .transaction(|tx| tx.add_node_with_ports(node, []));
                if result.is_ok() {
                    cx.notify();
                }
                result
            });
            if let Err(error) = result {
                self.status_banner = format!("Could not add excerpt. {error}");
                cx.notify();
                return;
            }
        }
        let passage = &self.passages[index];

        self.status_banner = format!(
            "{}Collected “{}”. Click View to open the card.",
            if stale {
                "Pinned branch deleted · Sent to Inbox. "
            } else {
                ""
            },
            passage.title
        );
        cx.notify();
    }

    pub(super) fn run_command(
        &mut self,
        command: MindmapCommand,
        node: Option<Node<StudyCard>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let policy = self.layout.borrow().mode.policy();
        let geometry = self.layout.borrow().geometry();
        let result = self.canvas.update(cx, |canvas, canvas_cx| {
            canvas.with_engine_and_source_mut(window, canvas_cx, |engine, store| {
                let mut scratch = LayoutScratch::default();
                let result = if let Some(node) = node {
                    // Card creation defers inline editing to begin_title_edit. Summaries and
                    // wrapped parents should stay selected until the user starts editing.
                    plan_mindmap_command(store, &policy, &geometry, &mut scratch, &command).map(
                        |mut plan| {
                            plan.edit_target = None;
                            store.stage_mindmap_node(node);
                            let report = apply_mindmap_plan_to_engine(engine, store, &plan, true);
                            store.clear_staged_mindmap_nodes();
                            report
                        },
                    )
                } else {
                    apply_mindmap_command_to_engine(
                        engine,
                        store.document_mut(),
                        &policy,
                        &geometry,
                        &mut scratch,
                        &command,
                        |_| chrome::new_topic(CanvasPoint::default()),
                        true,
                    )
                };
                match result {
                    Ok(mut report) => {
                        let effects = std::mem::take(&mut report.effects);
                        (Ok(report), effects)
                    }
                    Err(error) => (Err(error), Default::default()),
                }
            })
        });
        let report = match result {
            Ok(report) => report,
            Err(error) => {
                self.status_banner = format!("Could not edit branch. {error}");
                cx.notify();
                return false;
            }
        };
        match report.apply_outcome {
            ApplyOutcome::Applied(_) => {
                self.active_node = report.next_selection.or_else(|| {
                    self.canvas
                        .read(cx)
                        .selection()
                        .nodes
                        .iter()
                        .next()
                        .copied()
                });
                return true;
            }
            ApplyOutcome::Rejected(error) => {
                self.status_banner = format!("Could not edit branch. {error}");
            }
            _ => return false,
        }
        cx.notify();
        false
    }
}

fn key_intent(scope: FocusScope, key: &Keystroke) -> Option<Intent> {
    resolve_mindmap_key(scope, key_sample_from_keystroke(key)?)
}

/// Selection deliberately does not participate in the collector cursor.
pub(super) fn collector_for(
    store: &StudyStore,
    pin: Option<CollectorTarget>,
    root: NodeId,
) -> Option<CollectorTarget> {
    pin.filter(|target| store.graph().nodes.contains_key(&target.parent))
        .or_else(|| {
            store
                .card(root)
                .ok()
                .filter(|n| n.branch_parent.is_none())
                .map(|_| CollectorTarget::new(root))
        })
}
