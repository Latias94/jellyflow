use crate::{ArrowDirection, SiblingDirection, SiblingPosition};
use jellyflow::{KeySample, LogicalKey as Key};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum FocusScope {
    CanvasNode,
    OutlineRow,
    InlineTextEdit { ime_composing: bool },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum MindmapKeyIntent {
    InsertSibling(SiblingPosition),
    InsertChild,
    Indent,
    Outdent,
    Navigate(ArrowDirection),
    MoveSibling(SiblingDirection),
    Delete,
    Edit,
    ExitEdit,
    /// Cancel a live gesture first. Clear selection only if there is no gesture.
    CancelDragOrClearSelection,
}

/// Resolve a key press without consuming text input, IME events or platform shortcuts.
pub fn resolve_mindmap_key(scope: FocusScope, sample: KeySample) -> Option<MindmapKeyIntent> {
    use MindmapKeyIntent::*;
    let m = sample.modifiers;
    if !sample.pressed || sample.composing || m.control || m.meta || m.secondary {
        return None;
    }
    if let FocusScope::InlineTextEdit { ime_composing } = scope {
        return (!ime_composing && sample.key == Key::Escape).then_some(ExitEdit);
    }
    if m.alt {
        return match sample.key {
            Key::ArrowUp => Some(MoveSibling(SiblingDirection::Prev)),
            Key::ArrowDown => Some(MoveSibling(SiblingDirection::Next)),
            _ => None,
        };
    }
    Some(match sample.key {
        Key::Escape => CancelDragOrClearSelection,
        Key::Enter => InsertSibling(if m.shift {
            SiblingPosition::Before
        } else {
            SiblingPosition::After
        }),
        Key::Tab if m.shift => Outdent,
        Key::Tab if scope == FocusScope::OutlineRow => Indent,
        Key::Tab => InsertChild,
        Key::F2 => Edit,
        Key::Delete | Key::Backspace if !m.shift => Delete,
        Key::ArrowUp => Navigate(ArrowDirection::Up),
        Key::ArrowDown => Navigate(ArrowDirection::Down),
        Key::ArrowLeft => Navigate(ArrowDirection::Left),
        Key::ArrowRight => Navigate(ArrowDirection::Right),
        _ => return None,
    })
}
