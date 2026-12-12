use crate::backend::{ElementId, SelectableText, SharedString, ThemeAppearance};
use crate::{CanvasTheme, NodeRenderContext};

impl CanvasTheme {
    /// Derives a canvas palette from GPUI Kit's theme appearance.
    #[must_use]
    pub fn for_appearance(appearance: ThemeAppearance) -> Self {
        match appearance {
            ThemeAppearance::Dark => Self::dark(),
            ThemeAppearance::Light => Self::light(),
        }
    }
}

impl NodeRenderContext {
    /// Creates a selectable text run tinted with the canvas selection color.
    /// The active [`jellyflow::TextDragPolicy`] decides whether pressing the run selects
    /// text or starts a card gesture. The canvas supplies a standalone selection layer
    /// automatically when the window does not have a `gpui_kit::base::Root`.
    #[must_use]
    pub fn selectable_text(
        &self,
        id: impl Into<ElementId>,
        text: impl Into<SharedString>,
    ) -> SelectableText {
        SelectableText::new(id, text).selection_color(self.selection_highlight())
    }
}
