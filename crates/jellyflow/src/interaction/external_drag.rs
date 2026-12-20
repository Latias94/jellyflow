use crate::{CanvasInput, DocumentKey, ExternalDragInput, PointerSample};

/// Host-side coordinator for a single external drag. Numeric IDs are converted to
/// decimal strings for the engine. Hosts with string IDs can use `ExternalDragSession<String>`.
/// Dispatch the returned inputs in order and call end on release, including outside drops.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalDragSession<I = u64> {
    active: Option<(DocumentKey, I)>,
    inside: bool,
    suppressed: Option<I>,
}

impl<I> Default for ExternalDragSession<I> {
    fn default() -> Self {
        Self::new()
    }
}

impl<I> ExternalDragSession<I> {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            active: None,
            inside: false,
            suppressed: None,
        }
    }

    /// Call on document replacement even if the pointer is stationary or outside.
    pub fn sync_document(&mut self, document: DocumentKey) -> Option<CanvasInput> {
        if self
            .active
            .as_ref()
            .is_some_and(|(key, _)| *key != document)
        {
            self.suppressed = self.active.take().map(|(_, id)| id);
            return self.clear_preview(ExternalDragInput::Cancel);
        }
        None
    }

    pub fn leave(&mut self) -> Option<CanvasInput> {
        self.clear_preview(ExternalDragInput::Leave)
    }

    /// Finish the physical drag, releasing any document-switch suppression.
    pub fn end(&mut self) -> Option<CanvasInput> {
        self.active = None;
        self.suppressed = None;
        self.clear_preview(ExternalDragInput::Cancel)
    }

    pub fn cancel(&mut self) -> Option<CanvasInput> {
        self.end()
    }

    fn clear_preview(&mut self, input: ExternalDragInput) -> Option<CanvasInput> {
        std::mem::take(&mut self.inside).then_some(CanvasInput::ExternalDrag(input))
    }
}

impl<I: Eq + ToString> ExternalDragSession<I> {
    /// Enter on first contact or re-entry, otherwise move the current payload.
    pub fn hover(
        &mut self,
        document: DocumentKey,
        payload_id: I,
        sample: PointerSample,
    ) -> impl Iterator<Item = CanvasInput> + use<I> {
        self.steps(document, payload_id, sample, false)
    }

    /// A host can receive a drop before its first hover. Enter and drop then share the sample.
    pub fn drop_at(
        &mut self,
        document: DocumentKey,
        payload_id: I,
        sample: PointerSample,
    ) -> impl Iterator<Item = CanvasInput> + use<I> {
        self.steps(document, payload_id, sample, true)
    }

    fn steps(
        &mut self,
        document: DocumentKey,
        payload_id: I,
        sample: PointerSample,
        dropping: bool,
    ) -> impl Iterator<Item = CanvasInput> + use<I> {
        let cleanup = self.sync_document(document);
        let mut enter = None;
        let mut action = None;
        if self.suppressed.as_ref() != Some(&payload_id) {
            if !self.inside || self.active.as_ref().is_none_or(|(_, id)| *id != payload_id) {
                enter = Some(ExternalDragInput::Enter {
                    payload_id: payload_id.to_string(),
                    sample,
                });
                self.active = Some((document, payload_id));
                self.inside = true;
            }
            if dropping {
                self.inside = false;
                self.active = None;
                action = Some(ExternalDragInput::Drop(sample));
            } else if enter.is_none() {
                action = Some(ExternalDragInput::Move(sample));
            }
        }
        cleanup.into_iter().chain(
            enter
                .into_iter()
                .chain(action)
                .map(CanvasInput::ExternalDrag),
        )
    }
}
