pub(crate) use gpui_kit::base::{
    GlobalState, Root, SelectableText, TextSelection, TextSelectionLayer, ThemeAppearance,
};
pub(crate) use gpui_kit::*;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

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

pub(crate) fn contain_selection(viewport: impl IntoElement) -> impl IntoElement {
    use gpui_kit::base::ElementExt as _;
    div()
        .size_full()
        .child(viewport)
        .contain_text_selection("canvas-selection")
}

#[derive(Default)]
struct SelectionOwners(HashMap<WindowId, std::rc::Weak<Cell<bool>>>);
impl Global for SelectionOwners {}

impl SelectionOwners {
    fn owns(window: &Window, cx: &App, owner: &Rc<Cell<bool>>) -> bool {
        owner.get()
            && cx
                .try_global::<Self>()
                .and_then(|owners| owners.0.get(&window.window_handle().window_id()))
                .is_some_and(|current| current.ptr_eq(&Rc::downgrade(owner)))
    }
}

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

    fn paint_with_hitbox(&self, bounds: Bounds<Pixels>, hitbox: &Hitbox, window: &mut Window) {
        let owned = self.owned.clone();
        let region = hitbox.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase.capture()
                && event.pressed_button == Some(MouseButton::Left)
                && SelectionOwners::owns(window, cx, &owned)
                && !(region.is_hovered(window) && bounds.contains(&event.position))
            {
                TextSelection::end(window, cx);
            }
        });
        let owned = self.owned.clone();
        let pressed = self.pressed_inside.clone();
        let region = hitbox.clone();
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase.capture() && event.button == MouseButton::Left {
                let inside = region.is_hovered(window) && bounds.contains(&event.position);
                let id = window.window_handle().window_id();
                if inside {
                    let owners = &mut cx.default_global::<SelectionOwners>().0;
                    owners.retain(|_, owner| owner.strong_count() > 0);
                    if let Some(previous) = owners
                        .insert(id, Rc::downgrade(&owned))
                        .and_then(|owner| owner.upgrade())
                    {
                        previous.set(false);
                    }
                    owned.set(TextSelection::is_selectable_at(event.position, window, cx));
                } else if SelectionOwners::owns(window, cx, &owned) {
                    owned.set(false);
                    cx.default_global::<SelectionOwners>().0.remove(&id);
                }
                pressed.set(inside);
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
        if !SelectionOwners::owns(window, cx, &self.owned) {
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
        if self.pressed_inside.replace(false) && SelectionOwners::owns(window, cx, &self.owned) {
            self.owned.set(false);
            TextSelection::clear(window, cx);
        }
    }

    fn clear(&self, window: &mut Window, cx: &mut App) {
        if !SelectionOwners::owns(window, cx, &self.owned) {
            return;
        }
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

#[cfg(feature = "gpui-fast")]
pub(crate) fn tabular_features() -> FontFeatures {
    FontFeatures::new([(FontFeatureTag::expect_valid(*b"tnum"), 1)])
}

#[cfg(not(feature = "gpui-fast"))]
pub(crate) fn tabular_features() -> FontFeatures {
    FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)]))
}
