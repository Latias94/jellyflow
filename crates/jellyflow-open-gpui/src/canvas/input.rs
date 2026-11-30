use jellyflow::{
    CanvasHitTarget, CanvasInputSession, CanvasView, ConnectionValidator, EdgeEndpoint, EdgeId,
    GraphPolicy, ModifiersState, NodeId, PointerButton, PointerCaptureEffect, PortId, ResizeHandle,
    SessionEffects, ViewDelta,
};
use open_gpui::{
    App, Context, Modifiers, MouseButton, MouseDownEvent, PinchEvent, Pixels, Point, ScrollDelta,
    ScrollWheelIntent, TargetedEvent, Window, px,
};

use super::{CanvasContextMenuEvent, CanvasDataSource, ContextMenuTarget, GraphCanvas};

impl<S: CanvasDataSource + 'static> GraphCanvas<S> {
    pub(super) fn capture_mouse_down(
        &mut self,
        event: &TargetedEvent<MouseDownEvent>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus.record_capture_revision(window);
        self.cancel_if_capture_lost(window, cx);
        let ev = event.window_event();
        if window.captured_pointer().is_some() {
            cx.stop_propagation();
        } else if ev.button == MouseButton::Left
            && self.session.borrow().should_intercept_canvas_left_down()
        {
            cx.stop_propagation();
            self.handle_canvas_mouse_down(event, window, cx);
        }
    }

    pub(super) fn handle_canvas_mouse_down(
        &mut self,
        event: &TargetedEvent<MouseDownEvent>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ev = event.window_event();
        let Some(button) = pointer_button(ev.button) else {
            return;
        };
        let yield_to_child_focus = button == PointerButton::Left
            && !self.session.borrow().should_intercept_canvas_left_down();
        if yield_to_child_focus && self.focus.child_claimed_focus(window) {
            self.cancel_if_capture_lost(window, cx);
            window.prevent_default();
            return;
        }
        if self.prepare_pointer_down(yield_to_child_focus, window, cx) {
            let pos = self.geometry.to_view_point(ev.position);
            let mods = modifiers_state(ev.modifiers, cx);
            self.dispatch_input(window, cx, |session, src, view, policy, _| {
                session.on_canvas_pointer_down(src, view, button, pos, mods, policy)
            });
        }
    }

    pub(crate) fn handle_node_select_only(
        &mut self,
        node: NodeId,
        modifiers: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.prepare_pointer_down(true, window, cx) {
            let mods = modifiers_state(modifiers, cx);
            self.dispatch_input(window, cx, |session, src, view, policy, _| {
                session.on_node_select_down(src, view, node, mods, policy)
            });
        }
    }

    pub(crate) fn handle_node_drag_mouse_down(
        &mut self,
        node: NodeId,
        pos: Point<Pixels>,
        modifiers: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.prepare_pointer_down(false, window, cx) {
            let pos = self.geometry.to_view_point(pos);
            let mods = modifiers_state(modifiers, cx);
            self.dispatch_input(window, cx, |session, src, view, policy, _| {
                session.on_node_drag_down(src, view, node, pos, mods, policy)
            });
        }
    }

    pub(crate) fn handle_port_mouse_down(
        &mut self,
        port: PortId,
        pos: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.prepare_pointer_down(false, window, cx) {
            let pos = self.geometry.to_view_point(pos);
            self.dispatch_input(window, cx, |session, src, view, policy, validator| {
                session.on_port_pointer_down(src, view, port, pos, policy, Some(validator))
            });
        }
    }

    pub(crate) fn handle_resize_handle_mouse_down(
        &mut self,
        node: NodeId,
        handle: ResizeHandle,
        pos: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.prepare_pointer_down(false, window, cx) {
            let pos = self.geometry.to_view_point(pos);
            self.dispatch_input(window, cx, |session, src, view, policy, _| {
                session.on_resize_handle_down(src, view, node, handle, pos, policy)
            });
        }
    }

    pub(crate) fn handle_edge_reconnect_mouse_down(
        &mut self,
        edge: EdgeId,
        endpoint: EdgeEndpoint,
        pos: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.prepare_pointer_down(false, window, cx) {
            let pos = self.geometry.to_view_point(pos);
            self.dispatch_input(window, cx, |session, src, view, policy, _| {
                session.on_edge_reconnect_down(src, view, edge, endpoint, pos, policy)
            });
        }
    }

    pub(crate) fn handle_edge_bend_mouse_down(
        &mut self,
        edge: EdgeId,
        pos: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.prepare_pointer_down(false, window, cx) {
            let pos = self.geometry.to_view_point(pos);
            self.dispatch_input(window, cx, |session, src, view, policy, _| {
                session.on_edge_bend_down(src, view, edge, pos, policy)
            });
        }
    }

    pub(crate) fn handle_pointer_move(
        &mut self,
        pos: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cancel_if_capture_lost(window, cx);
        let pos = self.geometry.to_view_point(pos);
        let size = self.viewport_size();
        self.dispatch_input(window, cx, |session, src, view, policy, validator| {
            session.on_pointer_move(src, view, pos, size, policy, Some(validator))
        });
    }

    pub(crate) fn handle_pointer_up(
        &mut self,
        button: MouseButton,
        pos: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(button) = pointer_button(button) {
            let pos = self.geometry.to_view_point(pos);
            self.dispatch_input(window, cx, |session, src, view, policy, validator| {
                session.on_pointer_up(src, view, Some(button), pos, policy, Some(validator))
            });
        }
    }

    pub(crate) fn handle_pointer_cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let effects = self.session.borrow_mut().on_cancel();
        self.apply_session_effects(effects, window, cx);
    }

    pub(crate) fn handle_pointer_leave(&mut self, cx: &mut Context<Self>) {
        if self.session.borrow_mut().on_pointer_leave().needs_redraw {
            cx.notify();
        }
    }

    pub(super) fn handle_scroll(
        &mut self,
        delta: ScrollDelta,
        position: Point<Pixels>,
        modifiers: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> ScrollWheelIntent {
        if window.default_prevented() {
            return ScrollWheelIntent::allow_default();
        }
        let delta = delta.pixel_delta(px(20.0));
        let pos = self.geometry.to_view_point(position);
        let effects = self.session.borrow_mut().on_wheel(
            &mut self.view.borrow_mut(),
            ViewDelta::new(delta.x.as_f32(), delta.y.as_f32()),
            pos,
            modifiers_state(modifiers, cx),
        );
        self.apply_session_effects(effects, window, cx);
        ScrollWheelIntent::handled().stop_propagation()
    }

    pub(super) fn handle_pinch(
        &mut self,
        event: &TargetedEvent<PinchEvent>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ev = event.window_event();
        if !ev.delta.is_finite() || ev.delta.abs() <= f32::EPSILON {
            return;
        }
        let pos = self.geometry.to_view_point(ev.position);
        let effects = self.session.borrow_mut().on_pinch(
            &mut self.view.borrow_mut(),
            (1.0 + ev.delta).clamp(0.25, 4.0),
            pos,
        );
        if effects.needs_redraw {
            cx.stop_propagation();
        }
        self.apply_session_effects(effects, window, cx);
    }

    fn prepare_pointer_down(
        &mut self,
        yield_to_child_focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.cancel_if_capture_lost(window, cx);
        self.focus
            .prepare_pointer_down(yield_to_child_focus, window, cx)
    }

    fn cancel_if_capture_lost(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let held = self.session.borrow().captured_button().is_some();
        if held
            && self
                .pointer_capture
                .is_none_or(|handle| !handle.is_captured(window))
        {
            self.handle_pointer_cancel(window, cx);
        }
    }

    fn dispatch_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        event: impl FnOnce(
            &mut CanvasInputSession,
            &S,
            &mut CanvasView,
            &GraphPolicy,
            ConnectionValidator<'_>,
        ) -> SessionEffects,
    ) {
        let source = self.source.read(cx);
        let validator = |from, to| source.validate_custom_connection(from, to);
        let effects = event(
            &mut self.session.borrow_mut(),
            source,
            &mut self.view.borrow_mut(),
            &source.policy(),
            &validator,
        );
        self.apply_session_effects(effects, window, cx);
    }

    pub(super) fn apply_session_effects(
        &mut self,
        mut effects: SessionEffects,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match effects.capture {
            PointerCaptureEffect::Capture(button) => {
                if self.pointer_capture.is_none_or(|handle| {
                    window
                        .capture_pointer(&handle, mouse_button(button))
                        .is_err()
                }) {
                    let canceled = self.session.borrow_mut().on_cancel();
                    effects.needs_redraw |= canceled.needs_redraw;
                    effects.needs_tick = canceled.needs_tick;
                }
            }
            PointerCaptureEffect::Release => {
                if let Some(handle) = self.pointer_capture {
                    let _ = window.release_pointer(&handle);
                }
            }
            PointerCaptureEffect::NoChange => {}
        }
        self.apply_changes(&effects.changes, cx);
        if let Some(drop) = effects.dropped_wire
            && let Some(callback) = self.on_wire_drop.clone()
        {
            window.defer(cx, move |window, cx| callback(drop, window, cx));
        }
        if let Some(menu) = effects.context_menu
            && let Some(callback) = self.on_context_menu.clone()
        {
            let target = match menu.target {
                CanvasHitTarget::Port(port) => ContextMenuTarget::Port(port),
                CanvasHitTarget::ForegroundNode(node) | CanvasHitTarget::BackdropNode(node) => {
                    ContextMenuTarget::Node(node)
                }
                CanvasHitTarget::Edge(edge) => ContextMenuTarget::Edge(edge),
                CanvasHitTarget::Background => ContextMenuTarget::Background,
            };
            let event = CanvasContextMenuEvent {
                target,
                canvas_pos: menu.canvas_pos,
                view_pos: menu.view_pos,
            };
            window.defer(cx, move |window, cx| callback(event, window, cx));
        }
        if effects.needs_tick {
            self.schedule_tick(window, cx);
        }
        if effects.needs_redraw && effects.changes.is_empty() {
            cx.notify();
        }
    }

    pub(super) fn schedule_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.scheduled_tick.is_none() && self.session.borrow().needs_tick() {
            self.scheduled_tick = Some(cx.background_executor().now());
            cx.on_next_frame(window, Self::advance_tick);
        }
    }

    fn advance_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(scheduled_at) = self.scheduled_tick.take() else {
            return;
        };
        self.cancel_if_capture_lost(window, cx);
        if !self.session.borrow().needs_tick() {
            return;
        }
        let elapsed = cx
            .background_executor()
            .now()
            .saturating_duration_since(scheduled_at);
        let dt_secs = elapsed.as_secs_f32().max(0.001);
        // Direct auto-pan should not jump after a stalled frame. Camera transitions use
        // elapsed time so their duration stays independent of the frame rate.
        let dt_secs = if self.session.borrow().viewport_animator().is_active() {
            dt_secs
        } else {
            dt_secs.min(0.05)
        };
        let size = self.viewport_size();
        self.dispatch_input(window, cx, |session, src, view, policy, validator| {
            session.on_tick(src, view, dt_secs, size, policy, Some(validator))
        });
    }
}

pub(super) fn modifiers_state(modifiers: Modifiers, cx: &App) -> ModifiersState {
    ModifiersState {
        shift: modifiers.shift,
        alt: modifiers.alt,
        control: modifiers.control,
        meta: modifiers.platform,
        secondary: modifiers.secondary(cx),
    }
}

fn pointer_button(button: MouseButton) -> Option<PointerButton> {
    match button {
        MouseButton::Left => Some(PointerButton::Left),
        MouseButton::Middle => Some(PointerButton::Middle),
        MouseButton::Right => Some(PointerButton::Right),
        _ => None,
    }
}

fn mouse_button(button: PointerButton) -> MouseButton {
    match button {
        PointerButton::Left => MouseButton::Left,
        PointerButton::Middle => MouseButton::Middle,
        PointerButton::Right => MouseButton::Right,
    }
}
