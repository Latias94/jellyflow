use egui::{CursorIcon, Event, Key, Modifiers, PointerButton as EguiPointerButton};
use jellyflow::{CanvasKeyAction, CursorHint, ModifiersState, PointerButton};

pub(crate) fn modifiers(mods: Modifiers) -> ModifiersState {
    ModifiersState {
        shift: mods.shift,
        alt: mods.alt,
        control: mods.ctrl,
        meta: mods.mac_cmd,
        secondary: mods.command,
    }
}

pub(crate) fn pointer_button(button: EguiPointerButton) -> Option<PointerButton> {
    match button {
        EguiPointerButton::Primary => Some(PointerButton::Left),
        EguiPointerButton::Middle => Some(PointerButton::Middle),
        EguiPointerButton::Secondary => Some(PointerButton::Right),
        _ => None,
    }
}

pub(crate) fn cursor_icon(hint: CursorHint) -> CursorIcon {
    match hint {
        CursorHint::Default => CursorIcon::Default,
        CursorHint::Pointer => CursorIcon::PointingHand,
        CursorHint::Grab => CursorIcon::Grab,
        CursorHint::Grabbing => CursorIcon::Grabbing,
        CursorHint::Crosshair => CursorIcon::Crosshair,
        CursorHint::Move => CursorIcon::Move,
        CursorHint::ResizeNs => CursorIcon::ResizeVertical,
        CursorHint::ResizeEw => CursorIcon::ResizeHorizontal,
        CursorHint::ResizeNesw => CursorIcon::ResizeNeSw,
        CursorHint::ResizeNwse => CursorIcon::ResizeNwSe,
        CursorHint::NotAllowed => CursorIcon::NotAllowed,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HostShortcut {
    Undo,
    Redo,
    Copy,
    Paste,
    Duplicate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CanvasKeyInput {
    Action(CanvasKeyAction),
    Shortcut(HostShortcut),
}

pub(crate) fn translate_key_event(event: &Event, branch_shortcuts: bool) -> Option<CanvasKeyInput> {
    let Event::Key {
        key,
        pressed: true,
        modifiers: mods,
        ..
    } = event
    else {
        return None;
    };

    if mods.command && !mods.alt {
        return match key {
            Key::Z if mods.shift => Some(CanvasKeyInput::Shortcut(HostShortcut::Redo)),
            Key::Z => Some(CanvasKeyInput::Shortcut(HostShortcut::Undo)),
            Key::Y if !mods.shift => Some(CanvasKeyInput::Shortcut(HostShortcut::Redo)),
            Key::C if !mods.shift => Some(CanvasKeyInput::Shortcut(HostShortcut::Copy)),
            Key::V if !mods.shift => Some(CanvasKeyInput::Shortcut(HostShortcut::Paste)),
            Key::D if !mods.shift => Some(CanvasKeyInput::Shortcut(HostShortcut::Duplicate)),
            Key::A if !mods.shift => Some(CanvasKeyInput::Action(CanvasKeyAction::SelectAll)),
            _ => None,
        };
    }

    if mods.alt && !mods.command && !mods.shift {
        return match key {
            Key::ArrowLeft => Some(CanvasKeyInput::Action(CanvasKeyAction::NavigateBack)),
            Key::ArrowRight => Some(CanvasKeyInput::Action(CanvasKeyAction::NavigateForward)),
            _ => None,
        };
    }

    match key {
        Key::Escape => Some(CanvasKeyInput::Action(CanvasKeyAction::Escape)),
        Key::Delete | Key::Backspace if !mods.any() => {
            Some(CanvasKeyInput::Action(CanvasKeyAction::DeleteSelection))
        }
        Key::F2 if !mods.any() => Some(CanvasKeyInput::Action(CanvasKeyAction::EditSelection)),
        Key::Tab if !mods.command && !mods.alt => {
            Some(CanvasKeyInput::Action(CanvasKeyAction::FocusNext {
                reverse: mods.shift,
            }))
        }
        Key::F if branch_shortcuts && !mods.any() => {
            Some(CanvasKeyInput::Action(CanvasKeyAction::ToggleCollapse))
        }
        Key::Enter if branch_shortcuts && !mods.command && !mods.alt => {
            if mods.shift {
                Some(CanvasKeyInput::Action(CanvasKeyAction::ExitFocus))
            } else {
                Some(CanvasKeyInput::Action(CanvasKeyAction::FocusSubtree))
            }
        }
        Key::ArrowLeft if !mods.command && !mods.alt => {
            if branch_shortcuts && !mods.shift {
                Some(CanvasKeyInput::Action(CanvasKeyAction::NavigateParent))
            } else {
                Some(CanvasKeyInput::Action(CanvasKeyAction::Nudge {
                    dx: -1,
                    dy: 0,
                    fast: mods.shift,
                }))
            }
        }
        Key::ArrowRight if !mods.command && !mods.alt => {
            if branch_shortcuts && !mods.shift {
                Some(CanvasKeyInput::Action(CanvasKeyAction::NavigateFirstChild))
            } else {
                Some(CanvasKeyInput::Action(CanvasKeyAction::Nudge {
                    dx: 1,
                    dy: 0,
                    fast: mods.shift,
                }))
            }
        }
        Key::ArrowUp if !mods.command && !mods.alt => {
            if branch_shortcuts && !mods.shift {
                Some(CanvasKeyInput::Action(CanvasKeyAction::NavigatePrevSibling))
            } else {
                Some(CanvasKeyInput::Action(CanvasKeyAction::Nudge {
                    dx: 0,
                    dy: -1,
                    fast: mods.shift,
                }))
            }
        }
        Key::ArrowDown if !mods.command && !mods.alt => {
            if branch_shortcuts && !mods.shift {
                Some(CanvasKeyInput::Action(CanvasKeyAction::NavigateNextSibling))
            } else {
                Some(CanvasKeyInput::Action(CanvasKeyAction::Nudge {
                    dx: 0,
                    dy: 1,
                    fast: mods.shift,
                }))
            }
        }
        _ => None,
    }
}
