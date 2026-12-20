pub(crate) use gpui_kit::base::{
    GlobalState, Root, SelectableText, TextSelection, TextSelectionLayer, ThemeAppearance,
};
pub(crate) use gpui_kit::*;

#[derive(Default)]
pub(crate) struct BackendTextSelection {
    anchor: std::rc::Rc<std::cell::Cell<Option<Point<Pixels>>>>,
}

impl crate::TextSelectionHost for BackendTextSelection {
    fn standalone_layer(&self, window: &Window) -> Option<AnyElement> {
        window
            .root::<Root>()
            .flatten()
            .is_none()
            .then(|| TextSelectionLayer.into_any_element())
    }

    fn paint(&self, bounds: Bounds<Pixels>, window: &mut Window) {
        // The native layer is shared by all views in a window. Track the originating
        // press in capture, even when another pane consumes its bubble event.
        // The window layer extends a range in bubble. End it in capture before
        // a sibling canvas can become a participant in the same drag.
        let anchor = self.anchor.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase.capture()
                && event.pressed_button == Some(MouseButton::Left)
                && anchor.get().is_some()
                && !bounds.contains(&event.position)
            {
                TextSelection::end(window, cx);
            }
        });
        let anchor = self.anchor.clone();
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase.capture() && event.button == MouseButton::Left {
                let p = event.position;
                anchor.set(
                    (bounds.contains(&p) && TextSelection::is_selectable_at(p, window, cx))
                        .then_some(p),
                );
            }
        });
    }

    fn is_selectable_at(&self, position: Point<Pixels>, window: &Window, cx: &mut App) -> bool {
        TextSelection::is_selectable_at(position, window, cx)
    }

    fn has_owned_text_selection(
        &self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        self.anchor.get().is_some_and(|p| bounds.contains(&p))
            && TextSelection::has_selection(window, cx)
    }

    fn selected_text(&self, window: &mut Window, cx: &mut App) -> String {
        TextSelection::selected_text(window, cx)
    }

    fn suppress(&self, window: &mut Window, cx: &mut App) {
        GlobalState::init(cx);
        GlobalState::suppress_text_selection(cx);
        // A canvas capture can consume the mouse-up before the text layer receives it.
        if self.anchor.get().is_some() {
            TextSelection::end(window, cx);
        }
    }

    fn clear(&self, window: &mut Window, cx: &mut App) {
        self.anchor.set(None);
        TextSelection::clear(window, cx);
    }
}

// Root binds Copy before raw key listeners and trims its own clipboard payload.
// Resolve the action at the focused canvas before it bubbles up to Root.
pub(crate) fn bind_copy_action(
    element: Stateful<Div>,
    copy: impl Fn(&(), &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    element.on_action(move |_: &gpui_kit::base::input::Copy, window, cx| copy(&(), window, cx))
}
