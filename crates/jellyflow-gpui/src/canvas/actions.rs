use gpui_kit::base::TextSelection;
use gpui_kit::{ClipboardItem, Context, KeyDownEvent, KeyUpEvent, Window};
use jellyflow::{
    CanvasEngine, CanvasEvent, CanvasKeyAction, CanvasPoint, CanvasView, ChangeApplyReport,
    ChangeBatch, ChangeOrigin, CursorHint, EdgeId, GraphChange, NodeId, ViewportTransition,
};

use crate::source::CanvasDataSource;

use super::input::{convert_modifiers, resolve_cursor};
use super::{FlowCanvas, FlowCanvasEvent};

impl<S: CanvasDataSource> FlowCanvas<S> {
    /// Programmatically replaces the canvas selection with `node` (or clears selection when `None`),
    /// emitting [`CanvasEvent::SelectionChanged`] with [`ChangeOrigin::Programmatic`] when changed.
    pub fn select_node(&mut self, node: Option<NodeId>, cx: &mut Context<Self>) -> bool {
        let changed = {
            let mut engine = self.engine.borrow_mut();
            let src = self.source.read(cx);
            engine.sync(src);
            if let Some(id) = node
                && src.node(id).is_none()
            {
                return false;
            }
            let prev = engine.view.selection.clone();
            engine.view.selection.nodes.clear();
            engine.view.selection.edges.clear();
            if let Some(id) = node {
                engine.view.selection.nodes.insert(id);
            }
            if engine.view.selection != prev {
                Some(engine.view.selection.clone())
            } else {
                None
            }
        };
        if let Some(selection) = changed {
            cx.emit(FlowCanvasEvent::Engine(CanvasEvent::SelectionChanged {
                selection,
                origin: ChangeOrigin::Programmatic,
            }));
            cx.notify();
            true
        } else {
            false
        }
    }

    /// Returns a snapshot of the current node and edge selection.
    #[must_use]
    pub fn selection(&self) -> jellyflow::Selection {
        self.engine.borrow().view.selection.clone()
    }

    /// Replaces the selection with an arbitrary set of existing visible nodes, emitting
    /// [`CanvasEvent::SelectionChanged`] if selection changed.
    pub fn select_nodes(
        &mut self,
        nodes: impl IntoIterator<Item = NodeId>,
        cx: &mut Context<Self>,
    ) -> bool {
        let changed = {
            let mut engine = self.engine.borrow_mut();
            let src = self.source.read(cx);
            engine.sync(src);
            let prev = engine.view.selection.clone();
            engine.view.selection.nodes.clear();
            engine.view.selection.edges.clear();
            for id in nodes {
                if src.node(id).is_some() && engine.view.is_node_effectively_visible(id) {
                    engine.view.selection.nodes.insert(id);
                }
            }
            (engine.view.selection != prev).then(|| engine.view.selection.clone())
        };
        if let Some(selection) = changed {
            cx.emit(FlowCanvasEvent::Engine(CanvasEvent::SelectionChanged {
                selection,
                origin: ChangeOrigin::Programmatic,
            }));
            cx.notify();
            true
        } else {
            false
        }
    }

    /// Selects a single edge (or clears selection when `None`), emitting
    /// [`CanvasEvent::SelectionChanged`] when selection changes.
    pub fn select_edge(&mut self, edge: Option<EdgeId>, cx: &mut Context<Self>) -> bool {
        let changed = {
            let mut engine = self.engine.borrow_mut();
            let src = self.source.read(cx);
            engine.sync(src);
            let prev = engine.view.selection.clone();
            engine.view.selection.nodes.clear();
            engine.view.selection.edges.clear();
            if let Some(eid) = edge
                && src.edge(eid).is_some()
            {
                engine.view.selection.edges.insert(eid);
            }
            (engine.view.selection != prev).then(|| engine.view.selection.clone())
        };
        if let Some(selection) = changed {
            cx.emit(FlowCanvasEvent::Engine(CanvasEvent::SelectionChanged {
                selection,
                origin: ChangeOrigin::Programmatic,
            }));
            cx.notify();
            true
        } else {
            false
        }
    }

    /// Clears node and edge selection, emitting [`CanvasEvent::SelectionChanged`] if non-empty.
    pub fn clear_selection(&mut self, cx: &mut Context<Self>) -> bool {
        self.select_node(None, cx)
    }

    /// Steps backward in the data source's undo history, synchronizing view & emitting events.
    pub fn undo(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.perform_history_step(false, window, cx)
    }

    /// Steps forward in the data source's redo history, synchronizing view & emitting events.
    pub fn redo(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.perform_history_step(true, window, cx)
    }

    /// Copies the current node selection to the data source's graph clipboard.
    pub fn copy_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let selected: Vec<NodeId> = self
            .engine
            .borrow()
            .view
            .selection
            .nodes
            .iter()
            .copied()
            .collect();
        if selected.is_empty() {
            return false;
        }
        let copied = self
            .source
            .update(cx, |src, _| src.copy_selection(&selected));
        if copied {
            cx.emit(FlowCanvasEvent::ClipboardCopied);
        }
        copied
    }

    /// Pastes the data source's graph clipboard offset by `step_offset`, selecting pasted visible nodes.
    pub fn paste_clipboard(
        &mut self,
        step_offset: CanvasPoint,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let pasted = self.source.update(cx, |src, src_cx| {
            let res = src.paste_clipboard(step_offset);
            if res
                .as_ref()
                .is_some_and(|(n, e)| !n.is_empty() || !e.is_empty())
            {
                src_cx.notify();
            }
            res
        });
        if let Some((nodes, edges)) = pasted
            && (!nodes.is_empty() || !edges.is_empty())
        {
            if self.captured_button.is_some() {
                self.cancel_all_gestures(window, cx);
            }
            self.finish_clipboard_paste(nodes, edges, cx);
            return true;
        }
        false
    }

    /// Duplicates the current node selection offset by `step_offset` in a single atomic Undo step.
    pub fn duplicate_selection(
        &mut self,
        step_offset: CanvasPoint,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let selected: Vec<NodeId> = self
            .engine
            .borrow()
            .view
            .selection
            .nodes
            .iter()
            .copied()
            .collect();
        if selected.is_empty() {
            return false;
        }
        let dup = self.source.update(cx, |src, src_cx| {
            let res = src.duplicate_selection(&selected, step_offset);
            if res
                .as_ref()
                .is_some_and(|(n, e)| !n.is_empty() || !e.is_empty())
            {
                src_cx.notify();
            }
            res
        });
        if let Some((nodes, edges)) = dup
            && (!nodes.is_empty() || !edges.is_empty())
        {
            if self.captured_button.is_some() {
                self.cancel_all_gestures(window, cx);
            }
            self.finish_clipboard_paste(nodes, edges, cx);
            return true;
        }
        false
    }

    /// Returns the node currently being edited inline, if any.
    #[must_use]
    pub fn editing_node(&self) -> Option<NodeId> {
        self.editing_node
    }

    /// Marks a visible node for inline editing. The host supplies and focuses the editor.
    pub fn begin_edit(&mut self, node: NodeId, cx: &mut Context<Self>) {
        let mut engine = self.engine.borrow_mut();
        if self.editing_node != Some(node) && engine.view.is_node_effectively_visible(node) {
            self.editing_node = Some(node);
            engine.session.on_space_key_up();
            cx.notify();
        }
    }

    /// Ends inline editing and returns keyboard focus to the canvas.
    pub fn end_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing_node.take().is_some() {
            cx.notify();
        }
        window.focus(&self.focus_handle, cx);
    }

    /// Deletes the current node/edge selection honoring `GraphPolicy::default_deletable`.
    pub fn delete_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dispatch_key_action(CanvasKeyAction::DeleteSelection, window, cx);
    }

    /// Runs a layout solver closure, applies the resulting `GraphChange`s atomically to `source`,
    /// returns the authoritative [`ChangeApplyReport`], and animates moved cards smoothly when
    /// applied.
    pub fn apply_layout_animated_report<E>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        compute: impl FnOnce(&S, &CanvasView) -> Result<Vec<GraphChange>, E>,
    ) -> Result<Option<ChangeApplyReport>, E> {
        let (before, changes) = {
            let mut engine = self.engine.borrow_mut();
            let src = self.source.read(cx);
            engine.sync(src);
            let before = engine.capture_layout_rect_snapshot(src);
            let changes = compute(src, &engine.view)?;
            (before, changes)
        };
        if changes.is_empty() {
            return Ok(None);
        }
        let batch = ChangeBatch::new(changes, None);
        let report = self.source.update(cx, |src, src_cx| {
            let report = src.apply_change_batch(&batch);
            if report.applied {
                src_cx.notify();
            }
            report
        });
        if !report.applied {
            {
                let mut engine = self.engine.borrow_mut();
                let src = self.source.read(cx);
                engine.sync(src);
            }
            cx.emit(FlowCanvasEvent::MutationRejected(report.clone()));
            cx.notify();
            return Ok(Some(report));
        }

        let started = {
            let mut engine = self.engine.borrow_mut();
            engine.set_reduce_motion(cx.reduce_motion());
            let src = self.source.read(cx);
            engine.sync(src);
            engine.animate_layout_from_rect_snapshot(&before, src)
        };
        cx.emit(FlowCanvasEvent::GraphMutated);
        if started {
            self.ensure_tick_scheduled(window, cx);
        }
        cx.notify();
        Ok(Some(report))
    }

    /// Convenience wrapper around [`Self::apply_layout_animated_report`] returning `Ok(true)` iff a
    /// non-empty layout batch was actually applied to `source`.
    pub fn apply_layout_animated<E>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        compute: impl FnOnce(&S, &CanvasView) -> Result<Vec<GraphChange>, E>,
    ) -> Result<bool, E> {
        Ok(self
            .apply_layout_animated_report(window, cx, compute)?
            .is_some_and(|report| report.applied))
    }

    pub(super) fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Host editors can enter inline edit mode before the embedded input takes keyboard focus.
        if self.editing_node.is_some() || !self.focus_handle.is_focused(window) {
            return;
        }
        let mods = convert_modifiers(event.keystroke.modifiers, cx);
        let key = event.keystroke.key.as_str();

        if key == "space" {
            let armed = self.engine.borrow_mut().session.on_space_key_down(mods);
            if armed {
                self.cursor = CursorHint::Grab;
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }

        if mods.secondary && !mods.alt {
            match key {
                "a" if !mods.shift => {
                    cx.stop_propagation();
                    self.dispatch_key_action(CanvasKeyAction::SelectAll, window, cx);
                    return;
                }
                "c" if !mods.shift => {
                    if TextSelection::has_selection(window, cx) {
                        let text = TextSelection::selected_text(window, cx);
                        if !text.is_empty() {
                            cx.write_to_clipboard(ClipboardItem::new_string(text));
                            cx.stop_propagation();
                            return;
                        }
                    }
                    let selected: Vec<NodeId> = self
                        .engine
                        .borrow()
                        .view
                        .selection
                        .nodes
                        .iter()
                        .copied()
                        .collect();
                    if !selected.is_empty() {
                        let copied = self
                            .source
                            .update(cx, |src, _| src.copy_selection(&selected));
                        if copied {
                            cx.stop_propagation();
                            cx.emit(FlowCanvasEvent::ClipboardCopied);
                        }
                    }
                    return;
                }
                "v" if !mods.shift => {
                    let pasted = self.source.update(cx, |src, src_cx| {
                        let res = src.paste_clipboard(CanvasPoint::new(36.0, 36.0));
                        if res
                            .as_ref()
                            .is_some_and(|(n, e)| !n.is_empty() || !e.is_empty())
                        {
                            src_cx.notify();
                        }
                        res
                    });
                    if let Some((nodes, edges)) = pasted
                        && (!nodes.is_empty() || !edges.is_empty())
                    {
                        cx.stop_propagation();
                        if self.captured_button.is_some() {
                            self.cancel_all_gestures(window, cx);
                        }
                        self.finish_clipboard_paste(nodes, edges, cx);
                    }
                    return;
                }
                "d" if !mods.shift => {
                    let selected: Vec<NodeId> = self
                        .engine
                        .borrow()
                        .view
                        .selection
                        .nodes
                        .iter()
                        .copied()
                        .collect();
                    if !selected.is_empty() {
                        let dup = self.source.update(cx, |src, src_cx| {
                            let res =
                                src.duplicate_selection(&selected, CanvasPoint::new(36.0, 36.0));
                            if res
                                .as_ref()
                                .is_some_and(|(n, e)| !n.is_empty() || !e.is_empty())
                            {
                                src_cx.notify();
                            }
                            res
                        });
                        if let Some((nodes, edges)) = dup
                            && (!nodes.is_empty() || !edges.is_empty())
                        {
                            cx.stop_propagation();
                            if self.captured_button.is_some() {
                                self.cancel_all_gestures(window, cx);
                            }
                            self.finish_clipboard_paste(nodes, edges, cx);
                        }
                    }
                    return;
                }
                "z" => {
                    if self.perform_history_step(mods.shift, window, cx) {
                        cx.stop_propagation();
                    }
                    return;
                }
                "y" if !mods.shift => {
                    if self.perform_history_step(true, window, cx) {
                        cx.stop_propagation();
                    }
                    return;
                }
                "0" if !mods.shift => {
                    cx.stop_propagation();
                    let padding = self.engine.borrow().session.bindings().fit_view_padding_px;
                    self.fit_view(padding, Some(ViewportTransition::FAST), window, cx);
                    return;
                }
                "1" if !mods.shift => {
                    cx.stop_propagation();
                    self.reset_zoom(Some(ViewportTransition::FAST), window, cx);
                    return;
                }
                "2" if !mods.shift => {
                    cx.stop_propagation();
                    let padding = self.engine.borrow().session.bindings().fit_view_padding_px;
                    self.fit_selection(padding, Some(ViewportTransition::FAST), window, cx);
                    return;
                }
                "=" | "+" => {
                    cx.stop_propagation();
                    self.zoom_by(1.18, Some(ViewportTransition::FAST), window, cx);
                    return;
                }
                "-" if !mods.shift => {
                    cx.stop_propagation();
                    self.zoom_by(1.0 / 1.18, Some(ViewportTransition::FAST), window, cx);
                    return;
                }
                _ => {}
            }
        }

        let branch_shortcuts = self.engine.borrow().session.bindings().branch_shortcuts;
        let action = match key {
            "escape" => Some(CanvasKeyAction::Escape),
            "f2" if !mods.any() => Some(CanvasKeyAction::EditSelection),
            "delete" | "backspace" => Some(CanvasKeyAction::DeleteSelection),
            "tab" if !mods.control && !mods.meta && !mods.alt => Some(CanvasKeyAction::FocusNext {
                reverse: mods.shift,
            }),
            "left" if mods.alt && !mods.shift && !mods.control && !mods.meta => {
                Some(CanvasKeyAction::NavigateBack)
            }
            "right" if mods.alt && !mods.shift && !mods.control && !mods.meta => {
                Some(CanvasKeyAction::NavigateForward)
            }
            "left" if mods.alt => Some(CanvasKeyAction::Nudge {
                dx: -1,
                dy: 0,
                fast: mods.shift,
            }),
            "right" if mods.alt => Some(CanvasKeyAction::Nudge {
                dx: 1,
                dy: 0,
                fast: mods.shift,
            }),
            "up" if mods.alt => Some(CanvasKeyAction::Nudge {
                dx: 0,
                dy: -1,
                fast: mods.shift,
            }),
            "down" if mods.alt => Some(CanvasKeyAction::Nudge {
                dx: 0,
                dy: 1,
                fast: mods.shift,
            }),
            "left" => Some(CanvasKeyAction::NavigateParent),
            "right" => Some(CanvasKeyAction::NavigateFirstChild),
            "up" => Some(CanvasKeyAction::NavigatePrevSibling),
            "down" => Some(CanvasKeyAction::NavigateNextSibling),
            "f" if branch_shortcuts && !mods.any() => Some(CanvasKeyAction::ToggleCollapse),
            "enter" if branch_shortcuts && mods.shift => Some(CanvasKeyAction::ExitFocus),
            "enter" if branch_shortcuts && !mods.any() => Some(CanvasKeyAction::FocusSubtree),
            _ => None,
        };
        if let Some(action) = action {
            cx.stop_propagation();
            if action == CanvasKeyAction::Escape && TextSelection::has_selection(window, cx) {
                TextSelection::clear(window, cx);
                cx.notify();
                return;
            }
            if action == CanvasKeyAction::Escape && self.active_external_drag.is_some() {
                self.cancel_external_drag(window, cx);
            }
            self.dispatch_key_action(action, window, cx);
        }
    }

    pub(super) fn handle_key_up(
        &mut self,
        event: &KeyUpEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.key == "space" {
            let mut engine = self.engine.borrow_mut();
            if engine.session.space_held() {
                engine.session.on_space_key_up();
                self.cursor =
                    resolve_cursor(&engine.session, engine.session.controller().cursor_hint());
                cx.notify();
            }
        }
    }

    fn dispatch_key_action(
        &mut self,
        action: CanvasKeyAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            CanvasKeyAction::NavigateBack => {
                return self.navigate_back(Some(ViewportTransition::FAST), window, cx);
            }
            CanvasKeyAction::NavigateForward => {
                return self.navigate_forward(Some(ViewportTransition::FAST), window, cx);
            }
            CanvasKeyAction::ToggleCollapse => {
                let selected = self.engine.borrow().view.selection.nodes.first().copied();
                if let Some(node) = selected {
                    self.toggle_collapse(node, window, cx);
                }
                return;
            }
            _ => {}
        }
        let effects = {
            let mut engine = self.engine.borrow_mut();
            let src = self.source.read(cx);
            let policy = self.effective_policy(src);
            let CanvasEngine { view, session } = &mut *engine;
            session.on_key_action(src, view, action, &policy)
        };
        self.apply_session_effects(effects, window, cx);
    }

    fn finish_clipboard_paste(
        &mut self,
        nodes: Vec<NodeId>,
        edges: Vec<EdgeId>,
        cx: &mut Context<Self>,
    ) {
        let sel_changed = {
            let mut engine = self.engine.borrow_mut();
            let src = self.source.read(cx);
            let policy = self.effective_policy(src);
            engine.sync(src);
            let prev = engine.view.selection.clone();
            let visible_selectable: Vec<NodeId> = nodes
                .iter()
                .copied()
                .filter(|&id| {
                    engine.view.is_node_effectively_visible(id)
                        && src.node(id).is_some_and(|n| policy.node_selectable(&n))
                })
                .collect();
            if !visible_selectable.is_empty() {
                engine.view.selection.nodes.clear();
                engine.view.selection.edges.clear();
                engine.view.selection.nodes.extend(visible_selectable);
            }
            (engine.view.selection != prev).then(|| engine.view.selection.clone())
        };
        cx.emit(FlowCanvasEvent::GraphMutated);
        cx.emit(FlowCanvasEvent::ClipboardPasted { nodes, edges });
        if let Some(selection) = sel_changed {
            cx.emit(FlowCanvasEvent::Engine(CanvasEvent::SelectionChanged {
                selection,
                origin: ChangeOrigin::User,
            }));
        }
        cx.notify();
    }

    fn perform_history_step(
        &mut self,
        redo: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let changed = self.source.update(cx, |src, src_cx| {
            let ok = if redo { src.redo() } else { src.undo() };
            if ok {
                src_cx.notify();
            }
            ok
        });
        if changed {
            if self.captured_button.is_some() {
                self.cancel_all_gestures(window, cx);
            }
            let sel_changed = {
                let mut engine = self.engine.borrow_mut();
                let src = self.source.read(cx);
                let prev = engine.view.selection.clone();
                engine.sync(src);
                (engine.view.selection != prev).then(|| engine.view.selection.clone())
            };
            cx.emit(FlowCanvasEvent::GraphMutated);
            if let Some(selection) = sel_changed {
                cx.emit(FlowCanvasEvent::Engine(CanvasEvent::SelectionChanged {
                    selection,
                    origin: ChangeOrigin::User,
                }));
            }
            cx.notify();
        }
        changed
    }
}
