//! Host-neutral reducers for one input batch and document-scoped graph paste.
use crate::{DocumentKey, FxHashMap};

/// Reduce raw input once per batch, before dispatching any canvas shortcuts.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ImeState {
    composing: bool,
    blocked: bool,
    committed: bool,
    preedit_after_commit: bool,
}
impl ImeState {
    pub fn begin_input_batch(&mut self) {
        self.blocked = self.composing;
        self.committed = false;
        self.preedit_after_commit = false;
    }
    pub fn observe_enabled(&mut self) {
        self.composing = true;
        self.block_current_batch();
    }
    pub fn observe_preedit(&mut self, text: &str) {
        self.composing = !text.is_empty();
        self.preedit_after_commit = self.committed && self.composing;
        self.block_current_batch();
    }
    pub fn observe_commit(&mut self, _text: &str) {
        self.committed = true;
        self.preedit_after_commit = false;
        self.composing = false;
        self.block_current_batch();
    }
    pub fn observe_disabled(&mut self) {
        self.composing = false;
        self.block_current_batch();
    }
    /// Includes DeleteSurrounding, which consumes input without changing composition.
    pub fn block_current_batch(&mut self) {
        self.blocked = true;
    }
    /// Preserve the order of commit and preedit events for the rest of the batch.
    pub fn focus_lost(&mut self) {
        self.observe_disabled();
    }
    pub fn is_composing(&self) -> bool {
        self.composing
    }
    pub fn blocks_canvas_shortcuts(&self) -> bool {
        self.blocked
    }
    pub fn committed_this_batch(&self) -> bool {
        self.committed
    }
    pub fn preedit_after_commit(&self) -> bool {
        self.preedit_after_commit
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum NativeClipboardState {
    #[default]
    Unknown,
    Empty,
    Fingerprint(u64),
}
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct NativeClipboardObservation {
    pub generation: u64,
    pub state: NativeClipboardState,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GraphClipboardOwnership {
    pub copy_generation: u64,
}

/// One gesture belongs to the focused pane and document at key-down. Invalidate
/// on focus loss, even when the same pane regains focus before the payload arrives.
#[derive(Debug, Default)]
pub struct PasteGestureScope {
    owner: Option<(DocumentKey, u64)>,
}
impl PasteGestureScope {
    pub fn begin(&mut self, document: DocumentKey, pane: u64) {
        self.owner = Some((document, pane));
    }
    pub fn cancel(&mut self) {
        self.owner = None;
    }
    pub fn take(&mut self, document: DocumentKey, pane: u64) -> bool {
        self.owner.take() == Some((document, pane))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardPasteDecision {
    /// Try the graph command even if the host has no clipboard availability probe.
    TryGraph,
    /// Deliver the native payload to the host.
    Native,
    /// Leave the event to its owner (including cancelled and duplicate gestures).
    Delegate,
}
#[derive(Debug, Default, Clone)]
pub struct ClipboardOwnershipTracker {
    native: NativeClipboardObservation,
    owners: FxHashMap<DocumentKey, GraphClipboardOwnership>,
}
impl ClipboardOwnershipTracker {
    pub fn observation(&self) -> NativeClipboardObservation {
        self.native
    }
    /// Unknown means no observation. The first known payload may predate a graph copy.
    pub fn observe_native(&mut self, state: NativeClipboardState) {
        if state == NativeClipboardState::Unknown || self.native.state == state {
            return;
        }
        if self.native.state == NativeClipboardState::Unknown {
            self.native.state = state;
        } else {
            self.native_changed(state);
        }
    }
    /// Use for a native write or OS change notification, even for identical bytes.
    pub fn native_changed(&mut self, state: NativeClipboardState) {
        self.native = NativeClipboardObservation {
            generation: self.native.generation.wrapping_add(1),
            state,
        };
        self.owners.clear();
    }
    pub fn mark_graph_copy(&mut self, document: DocumentKey) {
        self.owners.insert(
            document,
            GraphClipboardOwnership {
                copy_generation: self.native.generation,
            },
        );
    }
    pub fn ownership(&self, document: DocumentKey) -> Option<GraphClipboardOwnership> {
        self.owners.get(&document).copied()
    }
    pub fn forget_document(&mut self, document: DocumentKey) {
        self.owners.remove(&document);
    }
    /// Consume the gesture once. Native observations are global even for a cancelled gesture.
    pub fn decide_paste(
        &mut self,
        scope: &mut PasteGestureScope,
        document: DocumentKey,
        pane: u64,
        state: NativeClipboardState,
    ) -> ClipboardPasteDecision {
        self.observe_native(state);
        if !scope.take(document, pane) {
            return ClipboardPasteDecision::Delegate;
        }
        if self
            .ownership(document)
            .is_some_and(|copy| copy.copy_generation == self.native.generation)
        {
            return ClipboardPasteDecision::TryGraph;
        }
        self.native_fallback()
    }
    /// Preserve the native payload until the graph command has actually handled the paste.
    pub fn native_fallback(&self) -> ClipboardPasteDecision {
        match self.native.state {
            NativeClipboardState::Fingerprint(_) => ClipboardPasteDecision::Native,
            _ => ClipboardPasteDecision::Delegate,
        }
    }
}

/// Result of arbitrating a clipboard shortcut between native read-only text selection,
/// canvas graph clipboard commands, and normal key/event pass-through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ClipboardShortcutAction {
    /// Active read-only text selection owns Copy/Cut so Cut never deletes selected cards.
    NativeTextSelection,
    /// Dispatch canvas graph copy.
    CanvasCopy,
    /// Dispatch canvas graph cut.
    CanvasCut,
    /// Dispatch canvas/native paste routing.
    CanvasPaste,
    /// Not a canvas-owned clipboard shortcut (inline editing, passthrough tool, or other key).
    PassThrough,
}

/// Arbitrates a resolved key binding between native text selection and canvas clipboard actions.
#[must_use]
pub const fn resolve_clipboard_shortcut(
    binding: Option<crate::KeyBinding>,
    has_text_selection: bool,
    text_editing: bool,
    tool_mode: crate::ToolMode,
) -> ClipboardShortcutAction {
    use crate::{HostShortcut, KeyBinding, ToolMode};
    if text_editing || matches!(tool_mode, ToolMode::Passthrough) {
        return ClipboardShortcutAction::PassThrough;
    }
    match binding {
        Some(KeyBinding::Shortcut(HostShortcut::Copy)) => {
            if has_text_selection {
                ClipboardShortcutAction::NativeTextSelection
            } else {
                ClipboardShortcutAction::CanvasCopy
            }
        }
        Some(KeyBinding::Shortcut(HostShortcut::Cut)) => {
            if has_text_selection {
                ClipboardShortcutAction::NativeTextSelection
            } else {
                ClipboardShortcutAction::CanvasCut
            }
        }
        Some(KeyBinding::Shortcut(HostShortcut::Paste)) => ClipboardShortcutAction::CanvasPaste,
        _ => ClipboardShortcutAction::PassThrough,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn enter_after_commit_is_blocked_until_next_batch() {
        let mut ime = ImeState::default();
        ime.observe_enabled();
        ime.begin_input_batch();
        assert!(ime.is_composing() && ime.blocks_canvas_shortcuts());
        ime.observe_commit("text");
        ime.observe_disabled();
        assert!(ime.blocks_canvas_shortcuts() && ime.committed_this_batch());
        ime.begin_input_batch();
        assert_eq!(ime, ImeState::default());
    }
    #[test]
    fn delete_surrounding_only_blocks_this_batch() {
        let mut ime = ImeState::default();
        ime.block_current_batch();
        assert!(ime.blocks_canvas_shortcuts() && !ime.is_composing());
        ime.begin_input_batch();
        assert!(!ime.blocks_canvas_shortcuts());
    }
    #[test]
    fn commit_preedit_blur_preserves_event_order() {
        let mut ime = ImeState::default();
        ime.observe_commit("a");
        ime.observe_preedit("b");
        ime.focus_lost();
        assert!(!ime.is_composing() && ime.blocks_canvas_shortcuts());
        assert!(ime.preedit_after_commit() && ime.committed_this_batch());
        ime.begin_input_batch();
        assert_eq!(ime, ImeState::default());
    }
    #[test]
    fn external_x_y_x_cannot_resurrect_graph_copy() {
        use NativeClipboardState::Fingerprint;
        let doc = DocumentKey::new(crate::GraphId::from_u64(1), None);
        let mut tracker = ClipboardOwnershipTracker::default();
        let mut scope = PasteGestureScope::default();
        tracker.observe_native(Fingerprint(1));
        tracker.mark_graph_copy(doc);
        scope.begin(doc, 2);
        assert_eq!(
            tracker.decide_paste(&mut scope, doc, 2, Fingerprint(1)),
            ClipboardPasteDecision::TryGraph
        );
        tracker.observe_native(Fingerprint(2));
        scope.begin(doc, 2);
        assert_eq!(
            tracker.decide_paste(&mut scope, doc, 2, Fingerprint(1)),
            ClipboardPasteDecision::Native
        );
        assert_eq!(tracker.observation().generation, 2);
        assert_eq!(
            tracker.decide_paste(&mut scope, doc, 2, Fingerprint(1)),
            ClipboardPasteDecision::Delegate
        );
    }
}
