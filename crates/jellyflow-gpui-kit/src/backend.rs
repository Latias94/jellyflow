pub(crate) use gpui_kit::base::{
    GlobalState, Root, SelectableText, TextSelection, TextSelectionLayer, ThemeAppearance,
};
pub(crate) use gpui_kit::*;

pub(crate) struct BackendTextSelection;

impl BackendTextSelection {
    pub(crate) fn standalone_layer(window: &Window) -> Option<AnyElement> {
        if window.root::<Root>().flatten().is_some() {
            None
        } else {
            Some(TextSelectionLayer.into_any_element())
        }
    }

    pub(crate) fn is_selectable_at(position: Point<Pixels>, window: &Window, cx: &mut App) -> bool {
        TextSelection::is_selectable_at(position, window, cx)
    }

    pub(crate) fn has_selection(window: &mut Window, cx: &mut App) -> bool {
        TextSelection::has_selection(window, cx)
    }

    pub(crate) fn suppress(window: &mut Window, cx: &mut App) {
        GlobalState::init(cx);
        GlobalState::suppress_text_selection(cx);
        // A canvas capture can consume the mouse-up before the text layer receives it.
        TextSelection::end(window, cx);
    }

    pub(crate) fn clear(window: &mut Window, cx: &mut App) {
        TextSelection::clear(window, cx);
    }

    pub(crate) fn copy(window: &mut Window, cx: &mut App) -> bool {
        let text = TextSelection::selected_text(window, cx).trim().to_owned();
        if text.is_empty() {
            return false;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        true
    }
}
