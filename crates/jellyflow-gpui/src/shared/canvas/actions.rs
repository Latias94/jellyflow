use jellyflow::{
    ApplyOutcome, CanvasEvent, CanvasInput, CanvasPoint, CanvasView, ChangeOrigin, EdgeId,
    GraphChange, GraphCommandTarget, HostShortcut, KeyBinding, KeySample, LogicalKey,
    ModifiersState, NodeId, PasteOutcome, Selection,
};

use crate::backend::*;

use super::input::convert_modifiers;
use super::{FlowCanvas, FlowCanvasEvent};

impl<S: GraphCommandTarget + 'static> FlowCanvas<S> {
    /// Returns a snapshot of the current node and edge selection.
    #[must_use]
    pub fn selection(&self) -> Selection {
        self.engine.borrow().view().selection().clone()
    }

    pub fn select_node(&mut self, node: Option<NodeId>, cx: &mut Context<Self>) -> bool {
        if node.is_some_and(|id| self.source.read(cx).node(id).is_none()) {
            return false;
        }
        let mut selection = Selection::default();
        selection.nodes.extend(node);
        self.replace_selection(selection, cx)
    }

    pub fn select_nodes(
        &mut self,
        nodes: impl IntoIterator<Item = NodeId>,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut selection = Selection::default();
        {
            let mut engine = self.engine.borrow_mut();
            engine.sync(self.source.read(cx));
            selection.nodes.extend(
                nodes
                    .into_iter()
                    .filter(|&id| engine.view().is_node_effectively_visible(id)),
            );
        }
        self.replace_selection(selection, cx)
    }

    pub fn select_edge(&mut self, edge: Option<EdgeId>, cx: &mut Context<Self>) -> bool {
        let mut selection = Selection::default();
        selection
            .edges
            .extend(edge.filter(|&id| self.source.read(cx).edge(id).is_some()));
        self.replace_selection(selection, cx)
    }

    pub fn clear_selection(&mut self, cx: &mut Context<Self>) -> bool {
        self.replace_selection(Selection::default(), cx)
    }

    fn replace_selection(&mut self, selection: Selection, cx: &mut Context<Self>) -> bool {
        if *self.engine.borrow().view().selection() == selection {
            return false;
        }
        self.engine
            .borrow_mut()
            .set_selection(self.source.read(cx), selection.clone());
        cx.emit(FlowCanvasEvent::Engine(CanvasEvent::SelectionChanged {
            selection,
            origin: ChangeOrigin::Programmatic,
        }));
        cx.notify();
        true
    }

    pub fn undo(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.dispatch_command_key(
            KeySample::new(LogicalKey::Char('z'), command_modifiers()),
            window,
            cx,
        )
    }

    pub fn redo(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let mut modifiers = command_modifiers();
        modifiers.shift = true;
        self.dispatch_command_key(KeySample::new(LogicalKey::Char('z'), modifiers), window, cx)
    }

    pub fn delete_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dispatch_command_key(
            KeySample::new(LogicalKey::Delete, ModifiersState::default()),
            window,
            cx,
        );
    }

    fn dispatch_command_key(
        &mut self,
        sample: KeySample,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut context = jellyflow::InputContext::default();
        context.has_keyboard_focus = true;
        let effects = self.dispatch_input(CanvasInput::Key(sample), context, cx);
        let changed = matches!(effects.apply_outcome, Some(ApplyOutcome::Applied(_)));
        self.apply_effects(effects, window, cx);
        changed
    }

    /// Copies the visible node selection to the command target's clipboard.
    pub fn copy_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let nodes = self.selected_visible_nodes();
        let copied = !nodes.is_empty()
            && self
                .source
                .update(cx, |source, _| source.copy_selection(&nodes));
        if copied {
            cx.emit(FlowCanvasEvent::ClipboardCopied);
        }
        copied
    }

    pub fn paste_clipboard(
        &mut self,
        step: CanvasPoint,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.insert_from_clipboard(window, cx, |source| source.paste_clipboard(step))
    }

    pub fn duplicate_selection(
        &mut self,
        offset: CanvasPoint,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let nodes = self.selected_visible_nodes();
        if nodes.is_empty() {
            return false;
        }
        self.insert_from_clipboard(window, cx, |source| {
            source
                .duplicate_selection(&nodes, offset)
                .map_or(PasteOutcome::Empty, |(nodes, edges)| {
                    PasteOutcome::Inserted { nodes, edges }
                })
        })
    }

    fn selected_visible_nodes(&self) -> Vec<NodeId> {
        let engine = self.engine.borrow();
        engine
            .view()
            .selection()
            .nodes
            .iter()
            .copied()
            .filter(|&id| engine.view().is_node_effectively_visible(id))
            .collect()
    }

    fn insert_from_clipboard(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        insert: impl FnOnce(&mut S) -> PasteOutcome,
    ) -> bool {
        let outcome = self.source.update(cx, |source, cx| {
            let outcome = insert(source);
            if matches!(&outcome, PasteOutcome::Inserted { nodes, .. } if !nodes.is_empty()) {
                cx.notify();
            }
            outcome
        });
        match outcome {
            PasteOutcome::Inserted { nodes, .. } if !nodes.is_empty() => {
                self.handle_focus_lost(window, cx);
                self.select_nodes(nodes, cx);
                cx.emit(FlowCanvasEvent::GraphMutated);
                true
            }
            PasteOutcome::Rejected(error) => {
                cx.emit(FlowCanvasEvent::MutationRejected(error));
                false
            }
            _ => false,
        }
    }

    #[must_use]
    pub fn editing_node(&self) -> Option<NodeId> {
        self.engine.borrow().editing_node()
    }

    /// Registers an inline editor after the host has opened it, or clears it when it closes.
    pub fn set_editing_node(&mut self, node: Option<NodeId>, cx: &mut Context<Self>) {
        let mut engine = self.engine.borrow_mut();
        let before = engine.editing_node();
        engine.set_editing_node(node);
        if engine.editing_node() != before {
            cx.notify();
        }
    }

    pub fn begin_edit(&mut self, node: NodeId, cx: &mut Context<Self>) {
        self.set_editing_node(Some(node), cx);
    }

    pub fn end_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_editing_node(None, cx);
        window.focus(&self.focus_handle, cx);
    }

    /// Applies the solver's changes as one command and animates the resulting geometry.
    pub fn apply_layout_animated_report<E>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        compute: impl FnOnce(&S, &CanvasView) -> Result<Vec<GraphChange>, E>,
    ) -> Result<ApplyOutcome, E> {
        let source = self.source.read(cx);
        self.engine.borrow_mut().sync(source);
        let (before, changes) = {
            let engine = self.engine.borrow();
            (
                engine.capture_layout_rect_snapshot(source),
                compute(source, engine.view())?,
            )
        };
        let mut engine = self.engine.borrow_mut();
        let outcome = self.source.update(cx, |source, cx| {
            let outcome = engine.command(source, changes);
            if matches!(outcome, ApplyOutcome::Applied(_)) {
                cx.notify();
            }
            outcome
        });
        match &outcome {
            ApplyOutcome::Applied(_) => {
                engine.set_reduce_motion(cx.reduce_motion());
                engine.animate_layout_from_rect_snapshot(&before, self.source.read(cx));
                drop(engine);
                self.ensure_tick_scheduled(window, cx);
                cx.emit(FlowCanvasEvent::GraphMutated);
                cx.notify();
            }
            ApplyOutcome::Rejected(error) => {
                cx.emit(FlowCanvasEvent::MutationRejected(error.clone()))
            }
            _ => {}
        }
        Ok(outcome)
    }

    pub fn apply_layout_animated<E>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        compute: impl FnOnce(&S, &CanvasView) -> Result<Vec<GraphChange>, E>,
    ) -> Result<bool, E> {
        Ok(matches!(
            self.apply_layout_animated_report(window, cx, compute)?,
            ApplyOutcome::Applied(_)
        ))
    }

    pub(super) fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.handle_key(&event.keystroke, true, window, cx);
    }

    pub(super) fn handle_key_up(
        &mut self,
        event: &KeyUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.handle_key(&event.keystroke, false, window, cx);
    }

    fn handle_key(
        &mut self,
        key: &Keystroke,
        pressed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(logical) = logical_key(&key.key) else {
            return;
        };
        let sample =
            KeySample::new(logical, convert_modifiers(key.modifiers, cx)).with_pressed(pressed);
        let mut context = jellyflow::InputContext::default();
        context.has_keyboard_focus = self.focus_handle.is_focused(window);
        if pressed && context.has_keyboard_focus && self.editing_node().is_none() {
            if logical == LogicalKey::Escape && BackendTextSelection::has_selection(window, cx) {
                BackendTextSelection::clear(window, cx);
                cx.stop_propagation();
                return;
            }
            if matches!(
                self.profile().bindings.resolve(sample),
                Some(KeyBinding::Shortcut(HostShortcut::Copy))
            ) && BackendTextSelection::copy(window, cx)
            {
                cx.stop_propagation();
                return;
            }
        }
        let effects = self.dispatch_input(CanvasInput::Key(sample), context, cx);
        if effects.consumed {
            cx.stop_propagation();
        }
        self.apply_effects(effects, window, cx);
    }
}

fn command_modifiers() -> ModifiersState {
    ModifiersState::new(
        false,
        false,
        cfg!(not(target_os = "macos")),
        cfg!(target_os = "macos"),
        true,
    )
}

fn logical_key(key: &str) -> Option<LogicalKey> {
    use LogicalKey as Key;
    Some(match key {
        "escape" => Key::Escape,
        "delete" => Key::Delete,
        "backspace" => Key::Backspace,
        "tab" => Key::Tab,
        "enter" => Key::Enter,
        "f2" => Key::F2,
        "up" => Key::ArrowUp,
        "down" => Key::ArrowDown,
        "left" => Key::ArrowLeft,
        "right" => Key::ArrowRight,
        "space" => Key::Space,
        "plus" => Key::Plus,
        "minus" => Key::Minus,
        "0" => Key::Zero,
        other => {
            let mut chars = other.chars();
            let first = chars.next()?;
            if chars.next().is_some() {
                return None;
            }
            Key::Char(first)
        }
    })
}
