use jellyflow::{CanvasKeyAction, PointerCaptureEffect};
use open_gpui::{Context, KeyDownEvent, KeyUpEvent, Window};

use super::{CanvasDataSource, GraphCanvas, input::modifiers_state};

impl<S: CanvasDataSource + 'static> GraphCanvas<S> {
    pub(super) fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if window.default_prevented()
            || event.prefer_character_input
            || !self.focus.handle().is_focused(window)
        {
            return;
        }
        let key = event.keystroke.key.as_str();
        let native = event.keystroke.modifiers;
        let mods = modifiers_state(native, cx);
        if key == "space" {
            if !event.is_held && !native.function {
                self.session.borrow_mut().on_space_key_down(mods);
            }
            return;
        }
        if mods.secondary && !mods.alt && !(mods.control && mods.meta) && !native.function {
            let handled = match key {
                "z" if mods.shift => {
                    self.redo(cx);
                    true
                }
                "z" => {
                    self.undo(cx);
                    true
                }
                "y" => {
                    self.redo(cx);
                    true
                }
                "c" => self.copy_selection(cx),
                "v" => self.paste(cx),
                "d" => self.duplicate_selection(cx),
                "0" => {
                    self.reset_zoom(cx);
                    true
                }
                "=" | "+" => {
                    self.zoom_by(1.2, cx);
                    true
                }
                "-" => {
                    self.zoom_by(1.0 / 1.2, cx);
                    true
                }
                _ => false,
            };
            if handled {
                cx.stop_propagation();
                return;
            }
        }
        let no_command = !mods.secondary && !mods.control && !mods.meta && !mods.alt;
        if key == "tab" && no_command && !native.function {
            let node = {
                let source = self.source.read(cx);
                self.view
                    .borrow()
                    .focus_next_node(source, &source.policy(), mods.shift)
            };
            if let Some(node) = node {
                self.focus_node(node, true, cx);
                window.prevent_default();
                cx.stop_propagation();
            }
            return;
        }
        let action = match key {
            "escape" if !mods.any() && !native.function => CanvasKeyAction::Escape,
            "backspace" | "delete" if no_command => CanvasKeyAction::DeleteSelection,
            "a" if mods.only_secondary() && !native.function => CanvasKeyAction::SelectAll,
            "left" if no_command => CanvasKeyAction::Nudge {
                dx: -1,
                dy: 0,
                fast: mods.shift,
            },
            "right" if no_command => CanvasKeyAction::Nudge {
                dx: 1,
                dy: 0,
                fast: mods.shift,
            },
            "up" if no_command => CanvasKeyAction::Nudge {
                dx: 0,
                dy: -1,
                fast: mods.shift,
            },
            "down" if no_command => CanvasKeyAction::Nudge {
                dx: 0,
                dy: 1,
                fast: mods.shift,
            },
            _ => return,
        };
        let source = self.source.read(cx);
        let effects = self.session.borrow_mut().on_key_action(
            source,
            &mut self.view.borrow_mut(),
            action,
            &source.policy(),
        );
        if effects.needs_redraw
            || !effects.changes.is_empty()
            || effects.capture != PointerCaptureEffect::NoChange
        {
            cx.stop_propagation();
        }
        self.apply_session_effects(effects, window, cx);
    }

    pub(super) fn handle_key_up(&mut self, event: &KeyUpEvent) {
        if event.keystroke.key == "space" {
            self.session.borrow_mut().on_space_key_up();
        }
    }
}
