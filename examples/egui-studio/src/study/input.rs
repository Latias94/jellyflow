use super::*;
use egui::{Event, Id};
use jellyflow::{CanvasInput, InputContext, KeySample};
use jellyflow_egui::key_sample_from_event;
use jellyflow_mindmap::{FocusScope, MindmapKeyIntent, resolve_mindmap_key};

enum Action {
    History(bool),
    Connect(NodeId),
    Summary,
    Connector,
    Mindmap(MindmapKeyIntent),
    Canvas(KeySample),
}

fn command_key(event: &Event) -> Option<Key> {
    match event {
        Event::Key {
            key,
            pressed: true,
            modifiers: m,
            ..
        } if (m.command || m.ctrl || m.mac_cmd) && !m.alt && !m.shift => Some(*key),
        _ => None,
    }
}

#[derive(Default)]
pub(super) struct KeyBatch {
    pending: Vec<Action>,
    events: Vec<CanvasEvent>,
    changed: bool,
    replayed: bool,
}

impl StudyScene {
    pub(super) fn route_keys(&mut self, ctx: &Context, ui: &Ui) -> (ImeState, KeyBatch) {
        let ime = jellyflow_egui::ime_state(ctx);
        let composing = ime.blocked;
        let canvas = ui.next_auto_id();
        let owns_keys = !composing
            && ctx.memory(|m| {
                m.has_focus(canvas) || (m.focused().is_none() && !self.other_widget_focused)
            });
        let escape = || ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape));
        if !composing {
            match self.rename.as_ref().map(|s| s.edit.phase()) {
                Some(EditPhase::Pending) if !owns_keys => self.suspend_rename(),
                Some(EditPhase::Pending) if escape() => self.cancel_rename(),
                Some(EditPhase::Pending | EditPhase::Suspended) => self.promote_rename(),
                _ => {}
            }
        }
        if !self.canvas.engine.has_active_gesture()
            && !self.canvas.has_text_selection(ctx)
            && self.rename.is_none()
            && self.context_menu.is_none()
            && self.canvas.active_external_drag().is_none()
            && owns_keys
        {
            if ctx.input_mut(|i| {
                i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, Key::Num0)
            }) {
                self.fit_layout(48., Some(ViewportTransition::FAST));
            }
            if !self.reveal_return.is_empty() && escape() {
                let policy = self.policy();
                if let Err(error) = pop_reveal_return_compacted(
                    &mut self.reveal_return,
                    &self.store,
                    &mut self.canvas.engine,
                    &policy,
                    &mut self.layout_scratch,
                    jellyflow_mindmap::CompactionOptions::new(false),
                    None,
                ) {
                    self.status = error.to_string();
                }
            } else if (self.active_tag.is_some() || !self.search_query.is_empty()) && escape() {
                self.active_tag = None;
                self.search_query.clear();
                self.refresh_emphasis();
            } else if self.canvas.engine.view().focus_root().is_some() && escape() {
                self.canvas.set_focus_root(&self.store, None);
                self.refresh_fold_layout();
            }
        }
        (ime, self.handle_keys(ctx, canvas, composing))
    }
    fn handle_keys(&mut self, ctx: &Context, canvas: Id, composing: bool) -> KeyBatch {
        let mut batch = KeyBatch::default();
        if self.canvas.editing_node().is_some() || !ctx.memory(|m| m.has_focus(canvas)) {
            return batch;
        }
        let blocked = composing
            || self.canvas.engine.has_active_gesture()
            || self.canvas.active_external_drag().is_some()
            || self
                .rename
                .as_ref()
                .is_some_and(|s| s.edit.phase() == EditPhase::Active);
        let selected = !self.canvas.engine.view().selection().nodes.is_empty();
        let mut intents = Vec::new();
        // The adapter pairs native payloads with key echoes. Interleaved bare
        // shortcuts use the graph clipboard at their exact position.
        let mut clipboard = None;
        ctx.input_mut(|input| {
            let writes_clipboard = input.events.iter().any(|event| {
                matches!(event, Event::Copy | Event::Cut)
                    || matches!(command_key(event), Some(Key::C | Key::X))
            });
            let native_paste = blocked
                || !writes_clipboard
                || input.events.iter().any(|event| {
                    matches!(event, Event::PasteImage(_))
                        || matches!(event, Event::Paste(text) if !text.is_empty())
                });
            let paste_key = input
                .events
                .iter()
                .any(|event| command_key(event) == Some(Key::V));
            input.events.retain(|event| {
                if !native_paste && matches!(event, Event::Paste(_)) {
                    // Some integrations send both the key and an empty payload.
                    if !paste_key && let Some(sample) = key_sample_from_event(event) {
                        intents.push(Action::Canvas(sample));
                    }
                    return false;
                }
                if matches!(
                    event,
                    Event::Cut | Event::Copy | Event::Paste(_) | Event::PasteImage(_)
                ) {
                    clipboard.get_or_insert(intents.len());
                    return true;
                }
                let Event::Key {
                    key,
                    pressed: true,
                    modifiers: m,
                    repeat,
                    ..
                } = event
                else {
                    return true;
                };
                if (m.command || m.ctrl || m.mac_cmd)
                    && !m.alt
                    && !(m.ctrl && m.mac_cmd)
                    && (*key == Key::Z || (*key == Key::Y && !m.shift))
                {
                    // Never allow a canvas history event to bypass the presentation stack.
                    if !blocked {
                        intents.push(Action::History(*key == Key::Y || m.shift));
                    }
                    return false;
                }
                if blocked {
                    return true;
                }
                let command = m.command || m.ctrl || m.mac_cmd;
                if command
                    && !m.shift
                    && !m.alt
                    && (matches!(key, Key::X | Key::C) || (*key == Key::V && native_paste))
                {
                    clipboard.get_or_insert(intents.len());
                    return true;
                }
                if selected && !repeat && !m.shift && !m.alt && !command && *key == Key::L {
                    let sel = &self.canvas.engine.view().selection().nodes;
                    if sel.len() == 1
                        && let Some(&node) = sel.first()
                        && self
                            .store
                            .graph()
                            .nodes
                            .get(&node)
                            .is_some_and(|n| !n.is_container && !n.data.is_frame)
                    {
                        intents.push(Action::Connect(node));
                        return false;
                    }
                }
                if selected && !repeat && m.shift && !m.alt {
                    let shortcut = match (*key, command) {
                        (Key::S, _) => Some(Action::Summary),
                        (Key::B, true) | (Key::C, false) => Some(Action::Connector),
                        _ => None,
                    };
                    if let Some(action) = shortcut {
                        intents.push(action);
                        return false;
                    }
                }
                let Some(mut sample) = key_sample_from_event(event) else {
                    return true;
                };
                sample.modifiers.secondary = command;
                // Editing, Escape, and deletion are dispatched by the canvas.
                if selected
                    && matches!(
                        key,
                        Key::Enter
                            | Key::Tab
                            | Key::ArrowUp
                            | Key::ArrowDown
                            | Key::ArrowLeft
                            | Key::ArrowRight
                    )
                    && let Some(intent) = resolve_mindmap_key(FocusScope::CanvasNode, sample)
                {
                    intents.push(Action::Mindmap(intent));
                    return false;
                }
                if matches!(
                    key,
                    Key::Delete | Key::Backspace | Key::D | Key::A | Key::F | Key::V
                ) && self
                    .canvas
                    .engine
                    .profile()
                    .bindings
                    .resolve(sample)
                    .is_some()
                {
                    intents.push(Action::Canvas(sample));
                    return false;
                }
                true
            });
        });
        if let Some(index) = clipboard {
            batch.pending = intents.split_off(index);
        }
        self.execute_keys(intents, &mut batch);
        batch
    }

    fn execute_keys(&mut self, intents: Vec<Action>, batch: &mut KeyBatch) {
        for intent in intents {
            match intent {
                Action::History(redo) => {
                    batch.replayed = true;
                    self.history_step(redo);
                }
                Action::Canvas(sample) => {
                    let mut context = InputContext::default();
                    context.has_keyboard_focus = true;
                    let effects = self.canvas.engine.dispatch(
                        &mut self.store,
                        CanvasInput::Key(sample),
                        context,
                    );
                    batch.changed |= effects.committed_receipts().next().is_some();
                    for event in effects.events {
                        if self.topics
                            && let CanvasEvent::NodeFoldToggled {
                                node,
                                view_local: true,
                                ..
                            } = event
                        {
                            self.changed_topic_folds.insert(node);
                        }
                        batch.events.push(event);
                    }
                }
                Action::Connect(node) => {
                    self.context_menu = None;
                    self.cancel_peek();
                    if self.canvas.begin_connect_from_node(&self.store, node, None) {
                        self.status =
                            "Connecting: click a target card to link, or press Esc to cancel."
                                .into();
                    }
                }
                Action::Summary => self.add_summary(),
                Action::Connector => self.cycle_connector(),
                Action::Mindmap(intent) => self.apply_key(intent),
            }
            self.record();
        }
    }

    pub(super) fn finish_keys(&mut self, mut batch: KeyBatch, resp: &mut FlowCanvasResponse) {
        if batch.events.is_empty() {
            batch.events = std::mem::take(&mut resp.events);
        } else {
            batch.events.append(&mut resp.events);
        }
        let pending = std::mem::take(&mut batch.pending);
        if !pending.is_empty() {
            self.record();
            self.execute_keys(pending, &mut batch);
            resp.response.ctx.request_repaint();
        }
        resp.events = batch.events;
        resp.changed |= batch.changed;
        if batch.replayed {
            self.reconcile_rename();
        }
    }
}
