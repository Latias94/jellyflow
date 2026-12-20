use gpui_kit::{Focusable as _, Keystroke};
use jellyflow::{KeySample, LogicalKey, ModifiersState};
use jellyflow_mindmap::{
    FocusScope, MindmapKeyIntent as Intent, apply_mindmap_command, navigate_branch,
    resolve_mindmap_key,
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
            let scope = if self.outline_focus.is_focused(window) {
                FocusScope::OutlineRow
            } else if canvas.focus_handle(cx).is_focused(window)
                && self.canvas_mode == CanvasMode::Mindmap
            {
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
                    self.run_command(MindmapCommand::Outdent { nodes }, None, cx);
                }
                Intent::Indent => {
                    self.run_command(MindmapCommand::Indent { nodes }, None, cx);
                }
                Intent::MoveSibling(direction) => {
                    self.run_command(MindmapCommand::MoveSibling { node, direction }, None, cx);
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
        if self.run_command(command, Some(node), cx) {
            self.canvas.update(cx, |canvas, cx| {
                if position.is_some() && canvas.engine().view().focus_root() == Some(anchor) {
                    canvas.set_focus_root(None, false, window, cx);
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
            if !self.run_command(command, Some(node), cx) {
                return;
            }
            if let Some(parent) = self.store.read(cx).graph().nodes[&id].hierarchy_parent() {
                self.canvas.update(cx, |canvas, cx| {
                    if canvas.engine().view().is_collapsed(parent) {
                        canvas.toggle_collapse(parent, window, cx);
                    }
                });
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
        mut node: Option<Node<StudyCard>>,
        cx: &mut Context<Self>,
    ) -> bool {
        let policy = self.layout.borrow().mode.policy();
        let canvas = self.canvas.read(cx);
        let geometry = self.layout.borrow().geometry();
        let before = canvas.engine().capture_layout_snapshot(self.store.read(cx));
        let result = self.store.update(cx, |store, cx| {
            let result = apply_mindmap_command(
                store.document_mut(),
                &policy,
                &geometry,
                &mut LayoutScratch::default(),
                &command,
                |_| node.take().expect("insert commands supply one card"),
            );
            if matches!(result, Ok(ApplyOutcome::Applied(_))) {
                cx.notify();
            }
            result
        });
        match result {
            Ok(ApplyOutcome::Applied(_)) => {
                self.canvas.update(cx, |canvas, cx| {
                    canvas.sync_now(cx);
                    cx.notify();
                });
                self.animate_canvas_from_snapshot(&before, cx);
                return true;
            }
            Ok(ApplyOutcome::Rejected(error)) => {
                self.status_banner = format!("Could not edit branch. {error}")
            }
            Err(error) => self.status_banner = format!("Could not edit branch. {error}"),
            _ => return false,
        }
        cx.notify();
        false
    }
}

fn key_intent(scope: FocusScope, key: &Keystroke) -> Option<Intent> {
    let logical = match key.key.as_str() {
        "escape" => LogicalKey::Escape,
        "enter" => LogicalKey::Enter,
        "tab" => LogicalKey::Tab,
        "up" => LogicalKey::ArrowUp,
        "down" => LogicalKey::ArrowDown,
        "left" => LogicalKey::ArrowLeft,
        "right" => LogicalKey::ArrowRight,
        "delete" => LogicalKey::Delete,
        "backspace" => LogicalKey::Backspace,
        "f2" => LogicalKey::F2,
        _ => return None,
    };
    let m = key.modifiers;
    let modifiers = ModifiersState::new(
        m.shift,
        m.alt,
        m.control,
        m.platform,
        m.control || m.platform,
    );
    resolve_mindmap_key(scope, KeySample::new(logical, modifiers))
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
