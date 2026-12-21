pub(crate) use gpui_kit::base::{
    GlobalState, Root, SelectableText, TextSelection, TextSelectionLayer, ThemeAppearance,
};
pub(crate) use gpui_kit::*;

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

// The first standalone canvas installs the window listener before any canvas input
// listeners. In bubble order every canvas then gets to suppress a press first.
#[derive(Default)]
struct SelectionLayers(RefCell<HashSet<WindowId>>);
impl Global for SelectionLayers {}

#[derive(IntoElement)]
struct StandaloneLayer;

impl RenderOnce for StandaloneLayer {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = window.window_handle().window_id();
        if !cx.has_global::<SelectionLayers>() {
            cx.set_global(SelectionLayers::default());
        }
        if !cx.global::<SelectionLayers>().0.borrow_mut().insert(id) {
            return Empty.into_any_element();
        }
        cx.defer(move |cx| {
            cx.global::<SelectionLayers>().0.borrow_mut().remove(&id);
        });
        TextSelectionLayer.into_any_element()
    }
}

#[derive(Default)]
pub(crate) struct BackendTextSelection {
    owned: Rc<Cell<bool>>,
    // A native press has no nonempty selection until the first drag sample.
    pressed_inside: Rc<Cell<bool>>,
}

impl crate::TextSelectionHost for BackendTextSelection {
    fn standalone_layer(&self, window: &Window) -> Option<AnyElement> {
        window
            .root::<Root>()
            .flatten()
            .is_none()
            .then(|| StandaloneLayer.into_any_element())
    }

    fn paint(&self, bounds: Bounds<Pixels>, window: &mut Window) {
        let owned = self.owned.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase.capture()
                && event.pressed_button == Some(MouseButton::Left)
                && owned.get() != bounds.contains(&event.position)
            {
                TextSelection::end(window, cx);
            }
        });
        let owned = self.owned.clone();
        let pressed = self.pressed_inside.clone();
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase.capture() && event.button == MouseButton::Left {
                let inside = bounds.contains(&event.position);
                if event.modifiers.shift && inside != owned.get() {
                    TextSelection::end(window, cx);
                }
                pressed.set(inside);
                owned.set(inside && TextSelection::is_selectable_at(event.position, window, cx));
            }
        });
        let pressed = self.pressed_inside.clone();
        let owned = self.owned.clone();
        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
            if phase.capture()
                && event.button == MouseButton::Left
                && pressed.replace(false)
                && !TextSelection::has_selection(window, cx)
            {
                owned.set(false);
            }
        });
    }

    fn is_selectable_at(&self, position: Point<Pixels>, window: &Window, cx: &mut App) -> bool {
        TextSelection::is_selectable_at(position, window, cx)
    }

    fn has_owned_text_selection(
        &self,
        _bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        if !self.owned.get() {
            return false;
        }
        let selected = TextSelection::has_selection(window, cx);
        if !selected && !self.pressed_inside.get() {
            self.owned.set(false);
        }
        selected
    }

    fn selected_text(&self, window: &mut Window, cx: &mut App) -> String {
        TextSelection::selected_text(window, cx)
    }

    fn suppress(&self, window: &mut Window, cx: &mut App) {
        GlobalState::init(cx);
        GlobalState::suppress_text_selection(cx);
        self.owned.set(false);
        if self.pressed_inside.replace(false) {
            TextSelection::clear(window, cx);
        }
    }

    fn clear(&self, window: &mut Window, cx: &mut App) {
        self.owned.set(false);
        self.pressed_inside.set(false);
        TextSelection::clear(window, cx);
    }
}

// Root binds Copy before raw key listeners and trims its own clipboard payload.
// Resolve the action at the focused canvas before it bubbles up to Root.
// GPUI dispatches keyboard actions only when it prefers key bindings over character input.
// The canvas listener also checks its editor fence for host-dispatched Copy actions.
pub(crate) fn bind_copy_action(
    element: Stateful<Div>,
    copy: impl Fn(&(), &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    element.on_action(move |_: &gpui_kit::base::input::Copy, window, cx| copy(&(), window, cx))
}
