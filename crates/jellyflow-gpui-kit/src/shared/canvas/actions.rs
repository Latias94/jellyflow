use std::hash::{DefaultHasher, Hash, Hasher};

use jellyflow::{
    ApplyOutcome, CanvasEvent, CanvasInput, CanvasPoint, CanvasView, ChangeOrigin, EdgeId,
    GraphChange, GraphCommandTarget, HostShortcut, KeyBinding, KeySample, LayoutSnapshot,
    LogicalKey, ModifiersState, NodeId, PasteOutcome, Selection,
};

use rustc_hash::FxHashMap;

use super::input::convert_modifiers;
use super::{FlowCanvas, FlowCanvasEvent};
use crate::backend::*;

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
        self.set_selection(selection, cx)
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
        self.set_selection(selection, cx)
    }

    pub fn select_edge(&mut self, edge: Option<EdgeId>, cx: &mut Context<Self>) -> bool {
        let mut selection = Selection::default();
        selection
            .edges
            .extend(edge.filter(|&id| self.source.read(cx).edge(id).is_some()));
        self.set_selection(selection, cx)
    }

    pub fn clear_selection(&mut self, cx: &mut Context<Self>) -> bool {
        self.set_selection(Selection::default(), cx)
    }

    /// Replaces the full node, edge and structural selection and publishes the resolved selection.
    pub fn set_selection(&mut self, selection: Selection, cx: &mut Context<Self>) -> bool {
        self.sync_document(cx);
        let before = self.selection();
        if before == selection {
            return false;
        }
        self.engine
            .borrow_mut()
            .set_selection(self.source.read(cx), selection);
        let selection = self.selection();
        if before == selection {
            return false;
        }
        if let Some((_, modifiers)) = self.last_pointer
            && !self.has_active_gesture()
        {
            // Re-evaluate the cached text surface after a programmatic selection change.
            let effects = self.dispatch_input(
                CanvasInput::ModifiersChanged(convert_modifiers(modifiers, cx)),
                jellyflow::InputContext::default(),
                cx,
            );
            self.publish_effects(effects, cx);
        }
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
        if self.is_text_editing() || sample.composing {
            return false;
        }
        let mut context = jellyflow::InputContext::default();
        context.has_keyboard_focus = true;
        context.has_text_selection = self.has_text_selection(window, cx);
        let effects = self.dispatch_input(CanvasInput::Key(sample), context, cx);
        let changed = matches!(effects.apply_outcome, Some(ApplyOutcome::Applied(_)));
        self.apply_effects(effects, window, cx);
        changed
    }

    /// Copies the visible node selection to the command target's clipboard.
    pub fn copy_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let nodes = self.selected_visible_nodes(cx);
        let copied = !nodes.is_empty()
            && self
                .source
                .update(cx, |source, _| source.copy_selection(&nodes));
        if copied {
            self.record_graph_copy(cx);
            cx.emit(FlowCanvasEvent::ClipboardCopied);
        }
        copied
    }

    pub(super) fn record_graph_copy(&mut self, cx: &App) {
        // GPUI has no portable clipboard generation counter. Keep only a fingerprint,
        // so a graph copy takes precedence until the system contents change.
        let clipboard = cx.read_from_clipboard();
        self.graph_clipboard_at = Some((
            self.source.read(cx).document_key(),
            clipboard_fingerprint(clipboard.as_ref()),
        ));
    }

    /// Explicit graph paste uses the caller's offset, independently of native clipboard changes.
    pub fn paste_clipboard(
        &mut self,
        step: CanvasPoint,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.insert_from_clipboard(window, cx, None, |source, _| source.paste_clipboard(step))
            .0
    }

    pub fn duplicate_selection(
        &mut self,
        offset: CanvasPoint,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let nodes = self.selected_visible_nodes(cx);
        if nodes.is_empty() {
            return false;
        }
        self.insert_from_clipboard(window, cx, None, |source, _| {
            source.duplicate_selection_outcome(&nodes, offset)
        })
        .0
    }

    fn paste_native(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let clipboard = cx.read_from_clipboard();
        let document = self.sync_document(cx);
        // A successful copy is authoritative even for targets without clipboard introspection.
        if self.graph_clipboard_at != Some((document, clipboard_fingerprint(clipboard.as_ref()))) {
            self.graph_clipboard_at = None;
        }
        let prefer_graph = self.graph_clipboard_at.is_some();
        let mut external = None;
        let (_, consumed) =
            self.insert_from_clipboard(window, cx, clipboard.as_ref(), |source, request| {
                if prefer_graph {
                    source.paste_clipboard(jellyflow::DEFAULT_PASTE_OFFSET)
                } else {
                    external = Some(request);
                    PasteOutcome::Unhandled
                }
            });
        if !consumed && let Some(request) = external {
            // Notify observers even on an empty fallback, while letting native
            // handlers continue when nothing was inserted or rejected.
            let has_external = request.text.is_some() || request.has_image;
            cx.emit(FlowCanvasEvent::PasteRequested(request));
            return has_external;
        }
        consumed
    }

    fn selected_visible_nodes(&mut self, cx: &App) -> Vec<NodeId> {
        self.sync_document(cx);
        self.engine.borrow_mut().sync(self.source.read(cx));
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
        clipboard: Option<&ClipboardItem>,
        insert: impl FnOnce(&mut S, jellyflow::PasteRequest) -> PasteOutcome,
    ) -> (bool, bool) {
        self.sync_document(cx);
        self.sync_reduce_motion(cx);
        self.sync_minimap();
        let text = clipboard.and_then(ClipboardItem::text);
        let has_image = clipboard.is_some_and(|item| {
            item.entries()
                .iter()
                .any(|e| matches!(e, ClipboardEntry::Image(_)))
        });
        let mut effects = self.source.update(cx, |source, cx| {
            let effects = self
                .engine
                .borrow_mut()
                .handle_paste(source, text, has_image, insert);
            if matches!(effects.apply_outcome, Some(ApplyOutcome::Applied(_))) {
                cx.notify();
            }
            effects
        });
        let applied = matches!(effects.apply_outcome, Some(ApplyOutcome::Applied(_)));
        effects.clear_text_selection |= applied;
        let consumed = effects.consumed;
        self.apply_effects(effects, window, cx);
        (applied, consumed)
    }

    #[must_use]
    pub fn editing_node(&self) -> Option<NodeId> {
        self.engine.borrow().editing_node()
    }

    /// Registers an inline editor after the host has opened it, or clears it when it closes.
    pub fn set_editing_node(&mut self, node: Option<NodeId>, cx: &mut Context<Self>) {
        let changed = {
            let mut engine = self.engine.borrow_mut();
            let before = engine.editing_node();
            engine.set_editing_node(node);
            engine.editing_node() != before
        };
        self.publish_pending_events(cx);
        if changed {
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

    /// Captures layout geometry, including presented sizes and the source document identity.
    #[must_use]
    pub fn capture_layout_rect_snapshot(&self, cx: &App) -> LayoutSnapshot {
        self.engine
            .borrow()
            .capture_layout_rect_snapshot(self.source.read(cx))
    }

    /// Animates from a captured layout to the current geometry and schedules the first tick.
    pub fn animate_layout_from_rect_snapshot(
        &mut self,
        snapshot: &LayoutSnapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.with_engine_mut_and_tick(window, cx, |engine, source| {
            engine.animate_layout_from_rect_snapshot(snapshot, source)
        })
    }

    /// Animates newly visible nodes outward from the parent's current visual position.
    pub fn spawn_layout_from(
        &mut self,
        parent: NodeId,
        nodes: impl IntoIterator<Item = NodeId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.with_engine_mut_and_tick(window, cx, |engine, source| {
            engine.spawn_layout_from(source, parent, nodes);
        });
    }

    /// Set resting positions for a view-local fold or focus layout.
    pub fn set_view_layout_overrides(
        &mut self,
        root: NodeId,
        map: FxHashMap<NodeId, CanvasPoint>,
        animate: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.update_layout_overrides(window, cx, |engine| {
            engine.set_view_layout_overrides(root, map, animate)
        })
    }

    /// Clear one root, or all view-local layouts when root is None.
    pub fn clear_view_layout_overrides(
        &mut self,
        root: Option<NodeId>,
        animate: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.update_layout_overrides(window, cx, |engine| {
            engine.clear_view_layout_overrides(root, animate)
        })
    }

    /// Set speculative positions without changing drop probe geometry.
    pub fn set_drag_preview_overrides(
        &mut self,
        map: FxHashMap<NodeId, CanvasPoint>,
        animate: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.update_layout_overrides(window, cx, |engine| {
            engine.set_drag_preview_overrides(map, animate)
        })
    }

    pub fn clear_drag_preview_overrides(
        &mut self,
        animate: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.update_layout_overrides(window, cx, |engine| {
            engine.clear_drag_preview_overrides(animate)
        })
    }

    fn update_layout_overrides(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        update: impl FnOnce(&mut jellyflow::CanvasEngine) -> bool,
    ) -> bool {
        self.sync_reduce_motion(cx);
        let changed = update(&mut self.engine.borrow_mut());
        if changed {
            self.ensure_tick_scheduled(window, cx);
            cx.notify();
        }
        changed
    }

    /// Applies the solver's changes as one command and animates the resulting geometry.
    pub fn apply_layout_animated_report<E>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        compute: impl FnOnce(&S, &CanvasView) -> Result<Vec<GraphChange>, E>,
    ) -> Result<ApplyOutcome, E> {
        self.sync_reduce_motion(cx);
        let source = self.source.read(cx);
        self.engine.borrow_mut().sync(source);
        let (before, changes) = {
            let engine = self.engine.borrow();
            (
                engine.capture_layout_rect_snapshot(source),
                compute(source, engine.view())?,
            )
        };
        let outcome = self.source.update(cx, |source, cx| {
            let outcome = self.engine.borrow_mut().command(source, changes);
            if matches!(outcome, ApplyOutcome::Applied(_)) {
                cx.notify();
            }
            outcome
        });
        match &outcome {
            ApplyOutcome::Applied(_) => {
                self.engine
                    .borrow_mut()
                    .animate_layout_from_rect_snapshot(&before, self.source.read(cx));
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

    pub(super) fn handle_copy_action(
        &mut self,
        _: &(),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.focus_handle.is_focused(window)
            || self.is_text_editing()
            || self.tool_mode() == jellyflow::ToolMode::Passthrough
        {
            cx.propagate();
            return;
        }
        if self.has_text_selection(window, cx) {
            self.copy_owned_text(window, cx);
        } else {
            let mut context = jellyflow::InputContext::default();
            context.has_keyboard_focus = true;
            let sample = KeySample::new(LogicalKey::Char('c'), command_modifiers());
            if !self.forward(CanvasInput::Key(sample), context, window, cx) {
                cx.propagate();
            }
        }
    }

    fn copy_owned_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // An active native selection owns Copy even if its projection is empty.
        let text = self.text_selection_host.selected_text(window, cx);
        if !text.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            self.graph_clipboard_at = None;
        }
        cx.stop_propagation();
    }

    pub(super) fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.handle_key(
            &event.keystroke,
            true,
            event.is_held,
            event.prefer_character_input,
            window,
            cx,
        );
    }

    pub(super) fn handle_key_up(
        &mut self,
        event: &KeyUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.handle_key(&event.keystroke, false, false, false, window, cx);
    }

    fn handle_key(
        &mut self,
        key: &Keystroke,
        pressed: bool,
        repeat: bool,
        prefer_character_input: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mut sample) = key_sample_from_keystroke(key) else {
            return;
        };
        sample.modifiers = convert_modifiers(key.modifiers, cx);
        let logical = sample.key;
        // GPUI exposes character-input preference, but no marked range on key events.
        // Never turn a bubbling editor keystroke into a canvas command.
        let sample = sample
            .with_pressed(pressed)
            .with_repeat(repeat)
            .with_composing(prefer_character_input);
        let mut context = jellyflow::InputContext::default();
        context.has_keyboard_focus = self.focus_handle.is_focused(window);
        if pressed {
            if !context.has_keyboard_focus
                || sample.composing
                || self.tool_mode() == jellyflow::ToolMode::Passthrough
            {
                return;
            }
            if self.is_text_editing() {
                if logical == LogicalKey::Escape && !self.is_external_text_editing() {
                    self.end_edit(window, cx);
                    cx.stop_propagation();
                }
                return;
            }
            context.has_text_selection = self.has_text_selection(window, cx);
            match self.profile().bindings.resolve(sample) {
                Some(KeyBinding::Shortcut(HostShortcut::Copy)) if context.has_text_selection => {
                    self.copy_owned_text(window, cx);
                    return;
                }
                // A read-only text range must never turn Cut into a card deletion.
                Some(KeyBinding::Shortcut(HostShortcut::Cut)) if context.has_text_selection => {
                    return;
                }
                Some(KeyBinding::Shortcut(HostShortcut::Paste)) => {
                    if self.paste_native(window, cx) {
                        cx.stop_propagation();
                    }
                    return;
                }
                _ => {}
            }
        }
        let effects = self.dispatch_input(CanvasInput::Key(sample), context, cx);
        if effects.consumed {
            cx.stop_propagation();
        }
        self.apply_effects(effects, window, cx);
        if logical == LogicalKey::Space
            && let Some((position, _)) = self.last_pointer
        {
            self.last_pointer = Some((position, key.modifiers));
            let context = self.text_context(position, window, cx);
            self.refresh_text_hover(context, window, cx);
        }
    }
}

fn clipboard_fingerprint(item: Option<&ClipboardItem>) -> u64 {
    let mut hash = DefaultHasher::new();
    if let Some(item) = item {
        item.text().hash(&mut hash);
        for entry in item.entries() {
            if let ClipboardEntry::Image(image) = entry {
                image.hash(&mut hash);
            }
        }
    }
    hash.finish()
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

/// Converts a native keystroke to a pressed sample with the build target's command modifier.
#[must_use]
pub fn key_sample_from_keystroke(keystroke: &Keystroke) -> Option<KeySample> {
    use LogicalKey as Key;
    let key = match keystroke.key.as_str() {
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
    };
    let modifiers = keystroke.modifiers;
    Some(KeySample::new(
        key,
        ModifiersState::new(
            modifiers.shift,
            modifiers.alt,
            modifiers.control,
            modifiers.platform,
            if cfg!(target_os = "macos") {
                modifiers.platform
            } else {
                modifiers.control
            },
        ),
    ))
}
