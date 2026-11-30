use std::cell::RefCell;
use std::rc::Rc;

use jellyflow::{CanvasPoint, CanvasRect, MiniMapProjection};
use open_gpui::{
    App, DispatchPhase, Hitbox, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    PointerCaptureHandle, WeakEntity, Window,
};

use super::{MiniMapDragState, view_point};
use crate::canvas::{CanvasDataSource, GraphCanvas};

pub(super) fn register<S: CanvasDataSource + 'static>(
    window: &mut Window,
    hitbox: Hitbox,
    drag_state: Rc<RefCell<MiniMapDragState>>,
    canvas_weak: WeakEntity<GraphCanvas<S>>,
    pointer_capture: Option<PointerCaptureHandle>,
    projection: MiniMapProjection,
    visible_canvas: Option<CanvasRect>,
) {
    let down_drag = Rc::clone(&drag_state);
    let down_canvas = canvas_weak.clone();
    window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
        if phase != DispatchPhase::Bubble
            || ev.button != MouseButton::Left
            || !hitbox.is_mouse_event_target(window)
        {
            return;
        }
        cx.stop_propagation();
        if let Some(cap) = &pointer_capture
            && window.capture_pointer(cap, MouseButton::Left).is_err()
        {
            return;
        }
        let clicked = projection.minimap_to_canvas(view_point(ev.position));
        let grab_offset = visible_canvas
            .filter(|rect| rect.contains_point(clicked))
            .and_then(CanvasRect::center)
            .map_or_else(CanvasPoint::default, |center| {
                CanvasPoint::new(center.x - clicked.x, center.y - clicked.y)
            });
        *down_drag.borrow_mut() = MiniMapDragState {
            locked_projection: Some(projection),
            grab_offset,
        };
        if grab_offset == CanvasPoint::default()
            && let Some(canvas) = down_canvas.upgrade()
        {
            canvas.update(cx, |c, cx| c.center_on_canvas_point(clicked, cx));
        }
    });

    let end_drag_state = Rc::clone(&drag_state);
    let end_canvas = canvas_weak.clone();
    let end_drag = move |window: &mut Window, cx: &mut App| {
        *end_drag_state.borrow_mut() = MiniMapDragState::default();
        if let Some(cap) = &pointer_capture {
            let _ = window.release_pointer(cap);
        }
        if let Some(canvas) = end_canvas.upgrade() {
            canvas.update(cx, |_, cx| cx.notify());
        }
    };

    let move_drag = Rc::clone(&drag_state);
    let end_on_move = end_drag.clone();
    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
        let state = *move_drag.borrow();
        if let (DispatchPhase::Capture, Some(locked)) = (phase, state.locked_projection) {
            if ev.pressed_button != Some(MouseButton::Left) {
                end_on_move(window, cx);
                return;
            }
            cx.stop_propagation();
            let target = locked
                .minimap_to_canvas(view_point(ev.position))
                .offset(state.grab_offset);
            if let Some(canvas) = canvas_weak.upgrade() {
                canvas.update(cx, |c, cx| c.center_on_canvas_point(target, cx));
            }
        }
    });

    let up_drag = Rc::clone(&drag_state);
    let end_on_up = end_drag.clone();
    window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture
            && ev.button == MouseButton::Left
            && up_drag.borrow().locked_projection.is_some()
        {
            cx.stop_propagation();
            end_on_up(window, cx);
        }
    });
    window.on_pointer_cancel(move |_, phase, window, cx| {
        if phase == DispatchPhase::Capture && drag_state.borrow().locked_projection.is_some() {
            end_drag(window, cx);
        }
    });
}
