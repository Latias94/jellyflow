use super::*;
use egui::{Event, Id};
use jellyflow::{KeySample, LogicalKey, ModifiersState};
use jellyflow_mindmap::{FocusScope, MindmapKeyIntent, resolve_mindmap_key};
impl StudyScene {
    pub(super) fn route_keys(&mut self, ctx: &Context, ui: &Ui) -> crate::input::Ime {
        let ime = crate::input::ime(ctx);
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
                if let Err(error) = self.reveal_return.pop_and_restore(
                    &self.store,
                    &mut self.canvas.engine,
                    &policy,
                    &mut self.layout_scratch,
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
        self.handle_keys(ctx, canvas, composing);
        ime
    }
    fn handle_keys(&mut self, ctx: &Context, canvas: Id, composing: bool) {
        if self.canvas.editing_node().is_some() || !ctx.memory(|m| m.has_focus(canvas)) {
            return;
        }
        let blocked = composing
            || self.canvas.engine.captured_button().is_some()
            || self.canvas.active_external_drag().is_some()
            || self
                .rename
                .as_ref()
                .is_some_and(|s| s.edit.phase() == EditPhase::Active);
        let selected = !self.canvas.engine.view().selection().nodes.is_empty();
        enum Action {
            History(bool),
            Summary,
            Connector,
            Mindmap(MindmapKeyIntent),
        }
        let mut intents = Vec::new();
        ctx.input_mut(|input| {
            input.events.retain(|event| {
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
                if blocked || !selected {
                    return true;
                }
                if !repeat && m.shift && !m.alt {
                    let command = m.command || m.ctrl || m.mac_cmd;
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
                let logical = match key {
                    Key::Enter => LogicalKey::Enter,
                    Key::Tab => LogicalKey::Tab,
                    Key::ArrowUp => LogicalKey::ArrowUp,
                    Key::ArrowDown => LogicalKey::ArrowDown,
                    Key::ArrowLeft => LogicalKey::ArrowLeft,
                    Key::ArrowRight => LogicalKey::ArrowRight,
                    _ => return true,
                };
                let modifiers = ModifiersState::new(m.shift, m.alt, m.ctrl, m.mac_cmd, m.command);
                let sample = KeySample::new(logical, modifiers).with_repeat(*repeat);
                if let Some(intent) = resolve_mindmap_key(FocusScope::CanvasNode, sample) {
                    intents.push(Action::Mindmap(intent));
                    return false;
                }
                true
            });
        });
        for intent in intents {
            match intent {
                Action::History(redo) => self.history(redo),
                Action::Summary => self.add_summary(),
                Action::Connector => self.cycle_connector(),
                Action::Mindmap(intent) => self.apply_key(intent),
            }
            self.record();
        }
    }
}
