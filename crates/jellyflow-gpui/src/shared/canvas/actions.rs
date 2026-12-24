use std::hash::{DefaultHasher, Hash, Hasher};

use jellyflow::{
    ApplyOutcome, CanvasEvent, CanvasInput, CanvasPoint, CanvasView, ChangeOrigin, EdgeId,
    GraphChange, GraphCommandTarget, HostShortcut, KeyBinding, KeySample, LayoutSnapshot,
    LogicalKey, ModifiersState, NodeId, PasteOutcome, Selection,
};

use jellyflow::{CanvasEffects, CanvasEngine, HostShortcutPolicy, NativeClipboardState};
use rustc_hash::FxHashMap;

/// Native clipboard contents at the last successful copy for each loaded document.
#[derive(Default)]
struct DocumentClipboards(jellyflow::ClipboardOwnershipTracker);
impl Global for DocumentClipboards {}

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
        let selection = self.with_engine_mut(cx, |engine, source| {
            engine.sync(source);
            let mut selection = Selection::default();
            selection.nodes.extend(
                nodes
                    .into_iter()
                    .filter(|&id| engine.view().is_node_effectively_visible(id)),
            );
            selection
        });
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
        let changed = self.with_engine_mut(cx, |engine, source| {
            let before = engine.view().selection().clone();
            engine.set_selection(source, selection);
            before != *engine.view().selection()
        });
        if !changed {
            return false;
        }
        let selection = self.selection();
        if let Some((_, modifiers)) = self.last_pointer
            && !self.has_active_gesture()
        {
            // Re-evaluate the cached text surface after a programmatic selection change.
            self.dispatch_input(
                CanvasInput::ModifiersChanged(convert_modifiers(modifiers, cx)),
                jellyflow::InputContext::default(),
                None,
                cx,
                |_| (),
            );
        }
        cx.emit(FlowCanvasEvent::Engine(CanvasEvent::SelectionChanged {
            selection,
            origin: ChangeOrigin::Programmatic,
        }));
        cx.notify();
        true
    }

    pub(super) fn notify_commit(
        &self,
        effects: &CanvasEffects,
        origin: ChangeOrigin,
        cx: &mut Context<Self>,
    ) {
        for receipt in effects.committed_receipts() {
            cx.emit(FlowCanvasEvent::DocumentCommitted {
                document: self.source.read(cx).document_key(),
                receipt: receipt.clone(),
                origin,
            });
            App::notify(cx, self.source.entity_id());
        }
    }

    fn run_command(
        &mut self,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
        origin: ChangeOrigin,
        command: impl FnOnce(&mut CanvasEngine, &mut S) -> CanvasEffects,
    ) -> (bool, bool) {
        self.mutate_engine(window, cx, |canvas, engine, cx| {
            if engine.is_text_editing() {
                return ((false, false), None);
            }
            let mut effects = canvas
                .source
                .update(cx, |target, _| command(engine, target));
            canvas.notify_commit(&effects, origin, cx);
            let applied = effects.committed_receipts().next().is_some();
            effects.clear_text_selection |= applied;
            let copied = effects
                .events
                .iter()
                .any(|e| matches!(e, CanvasEvent::ClipboardCopied));
            ((applied || copied, effects.consumed), Some(effects))
        })
    }

    pub fn undo(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.run_command(
            Some(window),
            cx,
            ChangeOrigin::Programmatic,
            CanvasEngine::undo,
        )
        .0
    }

    pub fn redo(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.run_command(
            Some(window),
            cx,
            ChangeOrigin::Programmatic,
            CanvasEngine::redo,
        )
        .0
    }

    pub fn delete_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.run_command(
            Some(window),
            cx,
            ChangeOrigin::Programmatic,
            CanvasEngine::delete_selection,
        )
        .0
    }

    pub fn cut_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.run_command(
            Some(window),
            cx,
            ChangeOrigin::Programmatic,
            CanvasEngine::cut_selection,
        )
        .0
    }

    pub fn copy_selection(&mut self, cx: &mut Context<Self>) -> bool {
        self.run_command(
            None,
            cx,
            ChangeOrigin::Programmatic,
            CanvasEngine::copy_selection,
        )
        .0
    }

    pub(super) fn record_graph_copy(&self, cx: &mut App) {
        let fingerprint = clipboard_fingerprint(cx.read_from_clipboard().as_ref());
        let document = self.source.read(cx).document_key();
        let tracker = &mut cx.default_global::<DocumentClipboards>().0;
        tracker.observe_native(NativeClipboardState::Fingerprint(fingerprint));
        tracker.mark_graph_copy(document);
    }

    fn emit_shortcut(&self, shortcut: HostShortcut, cx: &mut Context<Self>) -> bool {
        if self.profile().bindings.host_shortcut_policy != HostShortcutPolicy::EmitEvent {
            return false;
        }
        cx.emit(FlowCanvasEvent::Engine(CanvasEvent::ShortcutRequested(
            shortcut,
        )));
        true
    }

    /// A default offset honors the profile placement. A custom offset explicitly overrides it.
    pub fn paste_clipboard(
        &mut self,
        step: CanvasPoint,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.emit_shortcut(HostShortcut::Paste, cx) {
            return false;
        }
        self.run_command(
            Some(window),
            cx,
            ChangeOrigin::Programmatic,
            |engine, target| {
                if step == jellyflow::DEFAULT_PASTE_OFFSET {
                    engine.paste_graph_clipboard(target)
                } else {
                    engine.handle_paste(target, None, false, |target, _| {
                        target.paste_clipboard(step)
                    })
                }
            },
        )
        .0
    }

    pub fn duplicate_selection(
        &mut self,
        offset: CanvasPoint,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.emit_shortcut(HostShortcut::Duplicate, cx) {
            return false;
        }
        self.run_command(
            Some(window),
            cx,
            ChangeOrigin::Programmatic,
            |engine, target| {
                if offset == jellyflow::DEFAULT_PASTE_OFFSET {
                    return engine.duplicate_selection(target);
                }
                engine.sync(target);
                let nodes: Vec<_> = engine
                    .view()
                    .selection()
                    .nodes
                    .iter()
                    .copied()
                    .filter(|&node| engine.view().is_node_effectively_visible(node))
                    .collect();
                if nodes.is_empty() {
                    return CanvasEffects::default();
                }
                engine.handle_paste(target, None, false, |target, _| {
                    target.duplicate_selection_outcome(&nodes, offset)
                })
            },
        )
        .0
    }

    pub(super) fn paste_native(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.emit_shortcut(HostShortcut::Paste, cx) {
            return true;
        }
        let clipboard = cx.read_from_clipboard();
        let document = self.sync_document(cx);
        let fingerprint = clipboard_fingerprint(clipboard.as_ref());
        let pane = cx.entity().entity_id().as_u64();
        let mut scope = jellyflow::PasteGestureScope::default();
        scope.begin(document, pane);
        let decision = cx.default_global::<DocumentClipboards>().0.decide_paste(
            &mut scope,
            document,
            pane,
            NativeClipboardState::Fingerprint(fingerprint),
        );
        if decision == jellyflow::ClipboardPasteDecision::TryGraph
            && self
                .run_command(
                    Some(window),
                    cx,
                    ChangeOrigin::User,
                    CanvasEngine::paste_graph_clipboard,
                )
                .1
        {
            return true;
        }
        let text = clipboard
            .as_ref()
            .and_then(ClipboardItem::text)
            .filter(|text| !text.is_empty());
        let has_image = clipboard.as_ref().is_some_and(|item| {
            item.entries()
                .iter()
                .any(|e| matches!(e, ClipboardEntry::Image(_)))
        });
        let mut external = None;
        let (_, consumed) =
            self.run_command(Some(window), cx, ChangeOrigin::User, |engine, target| {
                engine.handle_paste(target, text, has_image, |_, request| {
                    external = Some(request);
                    PasteOutcome::Unhandled
                })
            });
        if !consumed && let Some(request) = external {
            let has_external = request.text.is_some() || request.has_image;
            cx.emit(FlowCanvasEvent::PasteRequested(request));
            return has_external;
        }
        consumed
    }

    fn graph_command(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        command: impl FnOnce(&mut CanvasEngine, &mut S) -> ApplyOutcome,
    ) -> bool {
        self.run_command(
            Some(window),
            cx,
            ChangeOrigin::Programmatic,
            |engine, target| {
                let outcome = command(engine, target);
                let mut effects = CanvasEffects::default();
                if let ApplyOutcome::Rejected(error) = &outcome {
                    effects
                        .events
                        .push(CanvasEvent::MutationRejected(error.clone()));
                }
                effects.redraw = matches!(outcome, ApplyOutcome::Applied(_));
                effects.apply_outcomes.push(outcome);
                effects
            },
        )
        .0
    }

    pub fn set_nodes_locked(
        &mut self,
        nodes: impl IntoIterator<Item = NodeId>,
        locked: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.graph_command(window, cx, |engine, target| {
            engine.set_nodes_locked(target, nodes.into_iter().collect(), locked)
        })
    }

    pub fn set_nodes_muted(
        &mut self,
        nodes: impl IntoIterator<Item = NodeId>,
        muted: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.graph_command(window, cx, |engine, target| {
            engine.set_nodes_muted(target, nodes.into_iter().collect(), muted)
        })
    }

    pub fn dissolve_node(
        &mut self,
        node: NodeId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.graph_command(window, cx, |engine, target| {
            engine.dissolve_node(target, node)
        })
    }

    pub fn select_all(&mut self, cx: &mut Context<Self>) -> bool {
        let before = self.selection();
        self.update_effects(None, cx, |engine, source| engine.select_all(source));
        before != self.selection()
    }

    pub fn select_subtree(&mut self, root: NodeId, cx: &mut Context<Self>) -> bool {
        let before = self.selection();
        self.update_effects(None, cx, |engine, source| {
            engine.select_subtree(source, root)
        });
        before != self.selection()
    }

    pub fn select_container_members(&mut self, container: NodeId, cx: &mut Context<Self>) -> bool {
        let before = self.selection();
        self.update_effects(None, cx, |engine, source| {
            engine.select_container_members(source, container)
        });
        before != self.selection()
    }

    #[must_use]
    pub fn capture_layout_snapshot(&self, cx: &App) -> LayoutSnapshot {
        self.engine().capture_layout_snapshot(self.source.read(cx))
    }

    #[must_use]
    pub fn export_svg(&self, options: &jellyflow::SvgExportOptions, cx: &App) -> String {
        self.export_svg_with(options, &jellyflow::SvgExportCallbacks::default(), cx)
    }

    #[must_use]
    pub fn export_svg_with(
        &self,
        options: &jellyflow::SvgExportOptions,
        callbacks: &jellyflow::SvgExportCallbacks<'_>,
        cx: &App,
    ) -> String {
        jellyflow::export_svg_with(
            self.source.read(cx),
            self.engine().view(),
            options,
            callbacks,
        )
    }

    #[must_use]
    pub fn export_svg_in_window(
        &self,
        options: &jellyflow::SvgExportOptions,
        callbacks: &jellyflow::SvgExportCallbacks<'_>,
        window: &Window,
        cx: &App,
    ) -> String {
        let measure = |text: &str, size: f32| {
            let run = TextRun {
                len: text.len(),
                font: window.text_style().font(),
                ..Default::default()
            };
            window
                .text_system()
                .shape_line(text.to_owned().into(), px(size), &[run], None)
                .width
                .as_f32()
        };
        let mut callbacks = *callbacks;
        callbacks.measure_text.get_or_insert(&measure);
        self.export_svg_with(options, &callbacks, cx)
    }

    #[must_use]
    pub fn editing_node(&self) -> Option<NodeId> {
        self.engine.borrow().editing_node()
    }

    /// Registers an inline editor after the host has opened it, or clears it when it closes.
    pub fn set_editing_node(&mut self, node: Option<NodeId>, cx: &mut Context<Self>) {
        self.with_engine_mut(cx, |engine, _| engine.set_editing_node(node));
    }

    pub fn begin_edit(&mut self, node: NodeId, cx: &mut Context<Self>) {
        self.update_effects(None, cx, |engine, _| engine.begin_edit(node));
    }

    /// Capture this value before starting asynchronous work for the current editor.
    #[must_use]
    pub fn active_edit_generation(&self) -> Option<u64> {
        self.observe_edit_identity();
        let engine = self.engine();
        engine.editing_node().map(|_| self.edit_token.get())
    }

    /// Ignore late completions, including those for a previous edit of the same node.
    pub fn end_edit_if_current(
        &mut self,
        generation: u64,
        policy: jellyflow::EndEditFocusPolicy,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.sync_document(cx);
        if self.active_edit_generation() != Some(generation) {
            return false;
        }
        self.end_edit_with_policy(policy, window, cx);
        true
    }

    /// Register the focused native editor after beginning an edit. Without a registration,
    /// only Escape bubbling from the edited card can restore canvas focus.
    pub fn set_active_editor_focus_handle(&mut self, handle: Option<FocusHandle>) {
        self.editor_focus = self.editing_node().zip(handle);
    }

    fn owns_editor_focus(&self, window: &Window, cx: &App, bubbling: bool) -> bool {
        let Some(node) = self.editing_node() else {
            return false;
        };
        match &self.editor_focus {
            Some((owner, handle)) => *owner == node && handle.contains_focused(window, cx),
            None => {
                self.focus_handle.is_focused(window)
                    || (bubbling && self.editor_scope.contains_focused(window, cx))
            }
        }
    }

    pub fn end_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.end_edit_with_policy(jellyflow::EndEditFocusPolicy::RequestCanvas, window, cx);
    }

    pub fn end_edit_with_policy(
        &mut self,
        policy: jellyflow::EndEditFocusPolicy,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let owned = self.owns_editor_focus(window, cx, false);
        self.update_effects(Some(window), cx, |engine, _| {
            engine.end_edit(jellyflow::EditEndReason::Host, policy, owned)
        });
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
        self.with_engine_mut_and_tick(window, cx, |engine, _| update(engine))
    }

    /// Applies the solver's changes as one command and animates the resulting geometry.
    pub fn apply_layout_animated_report<E>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        compute: impl FnOnce(&S, &CanvasView) -> Result<Vec<GraphChange>, E>,
    ) -> Result<ApplyOutcome, E> {
        self.mutate_engine(Some(window), cx, |canvas, engine, cx| {
            let source = canvas.source.read(cx);
            engine.sync(source);
            let changes = match compute(source, engine.view()) {
                Ok(changes) => changes,
                Err(error) => return (Err(error), None),
            };
            let before = engine.capture_layout_rect_snapshot(source);
            let outcome = canvas
                .source
                .update(cx, |source, _| engine.command(source, changes));

            let mut effects = CanvasEffects::default();
            match &outcome {
                ApplyOutcome::Applied(_) => {
                    engine.animate_layout_from_rect_snapshot(&before, canvas.source.read(cx));
                    effects.redraw = true;
                }
                ApplyOutcome::Rejected(error) => effects
                    .events
                    .push(CanvasEvent::MutationRejected(error.clone())),
                _ => {}
            }
            effects.apply_outcomes.push(outcome.clone());
            canvas.notify_commit(&effects, ChangeOrigin::Programmatic, cx);
            (Ok(outcome), Some(effects))
        })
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

    pub(super) fn activate_indicator(
        &mut self,
        item: jellyflow::OffscreenIndicatorItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let policy = self.profile().interaction.offscreen_indicator_click_policy;
        if policy != jellyflow::OffscreenIndicatorClickPolicy::Focus {
            cx.emit(FlowCanvasEvent::Engine(
                CanvasEvent::OffscreenIndicatorClicked {
                    representative: item.representative,
                    count: item.count,
                    includes_selected: item.includes_selected,
                },
            ));
        }
        if policy != jellyflow::OffscreenIndicatorClickPolicy::EmitEvent {
            let options = jellyflow::FocusOptions::default()
                .with_transition(self.engine().effective_motion().camera);
            self.focus_node_with(item.representative, options, window, cx);
        }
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
            if !self.emit_shortcut(HostShortcut::Copy, cx) && !self.copy_selection(cx) {
                cx.propagate();
            }
        }
    }

    pub(super) fn copy_owned_text_to_clipboard(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // An active native selection owns Copy even if its projection is empty.
        let text = self.text_selection_host.selected_text(window, cx);
        if !text.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            cx.default_global::<DocumentClipboards>()
                .0
                .native_changed(NativeClipboardState::Unknown);
        }
    }

    fn copy_owned_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.copy_owned_text_to_clipboard(window, cx);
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

    pub(super) fn handle_key(
        &mut self,
        key: &Keystroke,
        pressed: bool,
        repeat: bool,
        prefer_character_input: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The raw key event preserves the composition preference even when there is no
        // native text input handler installed for this frame.
        if pressed
            && !prefer_character_input
            && key.key == "escape"
            && self.editing_node().is_some()
            && !self.is_external_text_editing()
            && self.owns_editor_focus(window, cx, true)
        {
            self.update_effects(Some(window), cx, |engine, _| {
                engine.end_edit(
                    jellyflow::EditEndReason::Cancelled,
                    jellyflow::EndEditFocusPolicy::RestoreIfOwned,
                    true,
                )
            });
            cx.stop_propagation();
            return;
        }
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
        let mut decision = jellyflow::KeyBindingOverride::Inherit;
        let mut resolved = None;
        if pressed {
            if !context.has_keyboard_focus
                || sample.composing
                || self.tool_mode() == jellyflow::ToolMode::Passthrough
            {
                return;
            }
            if self.is_text_editing() {
                return;
            }
            context.has_text_selection = self.has_text_selection(window, cx);
            decision = self
                .key_resolver
                .as_ref()
                .map_or(jellyflow::KeyBindingOverride::Inherit, |resolver| {
                    resolver(sample)
                });
            let binding =
                self.keymap_overrides()
                    .resolve_with(self.profile().bindings, sample, decision);
            resolved = binding;
            match jellyflow::resolve_clipboard_shortcut(
                binding,
                context.has_text_selection,
                self.is_text_editing(),
                self.tool_mode(),
            ) {
                // A read-only text range owns Copy/Cut and must never turn Cut into card deletion.
                jellyflow::ClipboardShortcutAction::NativeTextSelection => {
                    if binding == Some(KeyBinding::Shortcut(HostShortcut::Copy)) {
                        self.copy_owned_text(window, cx);
                    }
                    return;
                }
                jellyflow::ClipboardShortcutAction::CanvasPaste => {
                    if self.paste_native(window, cx) {
                        cx.stop_propagation();
                    }
                    return;
                }
                _ => {}
            }
        }
        let consumed = self.mutate_engine(Some(window), cx, |canvas, engine, cx| {
            let effects = canvas.source.update(cx, |source, _| {
                engine.dispatch_with_key_resolver(source, CanvasInput::Key(sample), context, |_| {
                    decision
                })
            });
            canvas.notify_commit(&effects, ChangeOrigin::User, cx);
            (effects.consumed, Some(effects))
        });
        if consumed {
            cx.stop_propagation();
        }
        // Return boundary navigation to Kit without replaying the key through the resolver.
        let policy = self.profile().bindings.tab_navigation;
        if !consumed
            && pressed
            && !repeat
            && logical == LogicalKey::Tab
            && matches!(
                sample.modifiers,
                jellyflow::ModifiersState::NONE | jellyflow::ModifiersState::SHIFT
            )
            && policy != jellyflow::TabNavigationPolicy::Host
        {
            let reverse = match resolved {
                None => key.modifiers.shift,
                Some(KeyBinding::Action(jellyflow::CanvasKeyAction::FocusNext { reverse }))
                    if policy == jellyflow::TabNavigationPolicy::ExitAtBoundary =>
                {
                    reverse
                }
                _ => return,
            };
            let name = if reverse {
                "root::TabPrev"
            } else {
                "root::Tab"
            };
            if let Ok(action) = cx.build_action(name, None) {
                window.dispatch_action(action, cx);
                cx.stop_propagation();
            }
        }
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
        "plus" | "+" | "=" => Key::Plus,
        "minus" | "-" => Key::Minus,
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
