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

pub(crate) struct BackendTextSelection;

impl BackendTextSelection {
    pub(crate) fn standalone_layer(_: &Window) -> Option<AnyElement> {
        None
    }

    pub(crate) fn is_selectable_at(_: Point<Pixels>, _: &Window, _: &mut App) -> bool {
        false
    }

    pub(crate) fn has_selection(_: &mut Window, _: &mut App) -> bool {
        false
    }

    pub(crate) fn suppress(_: &mut Window, _: &mut App) {}

    pub(crate) fn clear(_: &mut Window, _: &mut App) {}

    pub(crate) fn copy(_: &mut Window, _: &mut App) -> bool {
        false
    }
}
