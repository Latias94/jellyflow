pub(crate) use gpui::*;

use crate::CanvasTheme;

impl CanvasTheme {
    /// Derives a canvas palette from the native window appearance.
    #[must_use]
    pub fn for_window_appearance(appearance: WindowAppearance) -> Self {
        match appearance {
            WindowAppearance::Dark | WindowAppearance::VibrantDark => Self::dark(),
            WindowAppearance::Light | WindowAppearance::VibrantLight => Self::light(),
        }
    }
}

#[derive(Default)]
pub(crate) struct BackendTextSelection {}

impl crate::TextSelectionHost for BackendTextSelection {}

pub(crate) fn bind_copy_action(
    element: Stateful<Div>,
    _copy: impl Fn(&(), &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    element
}
