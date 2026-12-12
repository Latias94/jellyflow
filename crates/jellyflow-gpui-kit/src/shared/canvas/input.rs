use std::time::Instant;

use jellyflow::{
    ApplyOutcome, CanvasEffects, CanvasEvent, CanvasInput, ChangeOrigin, CursorHint, DropIntent,
    ExternalDragInput, FocusEffect, GraphCommandTarget, InputContext, ModifiersState, PinchSample,
    PointerButton, PointerSample, ViewDelta, ViewPoint, ViewRect, ViewSize, WheelSample,
};

use crate::ExternalDragPayload;
use crate::backend::*;

use super::{FlowCanvas, FlowCanvasEvent};

impl<S: GraphCommandTarget + 'static> FlowCanvas<S> {
    pub(super) fn dispatch_input(
        &mut self,
        input: CanvasInput,
        context: InputContext,
        cx: &mut Context<Self>,
    ) -> CanvasEffects {
        let mut engine = self.engine.borrow_mut();
        if engine.reduce_motion() != cx.reduce_motion() {
            engine.set_reduce_motion(cx.reduce_motion());
        }
        let before = matches!(input, CanvasInput::PointerUp(_) | CanvasInput::Key(_))
            .then(|| engine.view().selection().clone());
        let mut effects = self.source.update(cx, |source, cx| {
            let mut effects = if let Some(hook) = &self.drop_hook {
                engine.dispatch_with_hook(source, input, context, |source, event, changes| {
                    hook(source, event, changes)
                })
            } else {
                engine.dispatch(source, input, context)
            };
            if let Some(ApplyOutcome::Applied(receipt)) = &effects.apply_outcome {
                // Pasted or duplicated nodes can land outside the current focus root.
                if !receipt.delta.added_nodes.is_empty() {
                    let view = engine.view();
                    let mut selection = view.selection().clone();
                    selection
                        .nodes
                        .retain(|&id| view.is_node_effectively_visible(id));
                    if selection != *view.selection() {
                        engine.set_selection(source, selection.clone());
                        effects.events.retain_mut(|event| {
                            if let CanvasEvent::SelectionChanged {
                                selection: event_selection,
                                ..
                            } = event
                            {
                                event_selection.clone_from(&selection);
                                return before.as_ref() != Some(&selection);
                            }
                            true
                        });
                    }
                }
                cx.notify();
            }
            effects
        });
        let selection = engine.view().selection();
        if before.is_some_and(|before| before != *selection)
            && !effects
                .events
                .iter()
                .any(|event| matches!(event, CanvasEvent::SelectionChanged { .. }))
        {
            effects.events.push(CanvasEvent::SelectionChanged {
                selection: selection.clone(),
                origin: ChangeOrigin::User,
            });
        }
        effects
    }

    pub(super) fn publish_effects(&mut self, effects: CanvasEffects, cx: &mut Context<Self>) {
        let cursor_changed = self.cursor != effects.cursor;
        self.cursor = effects.cursor;
        for event in effects.events {
            let event = match event {
                CanvasEvent::WireDropped(wire) => FlowCanvasEvent::WireDropped(wire),
                CanvasEvent::ContextMenuRequested(request) => FlowCanvasEvent::ContextMenu(request),
                CanvasEvent::MutationRejected(error) => FlowCanvasEvent::MutationRejected(error),
                CanvasEvent::DropRequested {
                    external_payload_id: Some(_),
                    ..
                }
                | CanvasEvent::DropCommitted {
                    external_payload_id: Some(_),
                    ..
                } => continue,
                event => FlowCanvasEvent::Engine(event),
            };
            cx.emit(event);
        }
        if matches!(effects.apply_outcome, Some(ApplyOutcome::Applied(_))) {
            cx.emit(FlowCanvasEvent::GraphMutated);
        }
        if effects.redraw || cursor_changed {
            cx.notify();
        }
    }

    pub(super) fn apply_effects(
        &mut self,
        effects: CanvasEffects,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if effects.suppress_text_selection {
            BackendTextSelection::suppress(window, cx);
        }
        if effects.clear_text_selection {
            BackendTextSelection::clear(window, cx);
        }
        if matches!(effects.focus, FocusEffect::RequestCanvas) {
            window.focus(&self.focus_handle, cx);
            window.prevent_default();
        }
        if effects.needs_tick {
            self.ensure_tick_scheduled(window, cx);
        }
        self.publish_effects(effects, cx);
    }

    fn forward(
        &mut self,
        input: CanvasInput,
        context: InputContext,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let effects = self.dispatch_input(input, context, cx);
        let consumed = effects.consumed;
        self.apply_effects(effects, window, cx);
        consumed
    }

    pub(super) fn ensure_tick_scheduled(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.engine.borrow().needs_tick() || self.tick_scheduled.replace(true) {
            return;
        }
        self.last_tick_at.get_or_insert_with(Instant::now);
        let weak = cx.entity().downgrade();
        let flag = self.tick_scheduled.clone();
        window.on_next_frame(move |window, cx| {
            flag.set(false);
            let _ = weak.update(cx, |this, cx| this.on_animation_frame(window, cx));
        });
    }

    fn on_animation_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_external_drag.is_some() && !cx.has_active_drag() {
            self.cancel_external_drag(window, cx);
        }
        let now = Instant::now();
        let dt_secs = self.last_tick_at.replace(now).map_or(1.0 / 60.0, |prev| {
            now.saturating_duration_since(prev).as_secs_f32().min(0.05)
        });
        self.forward(
            CanvasInput::Tick { dt_secs },
            InputContext::default(),
            window,
            cx,
        );
        if !self.engine.borrow().needs_tick() {
            self.last_tick_at = None;
        }
    }

    pub(super) fn handle_focus_lost(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.capture_focus = None;
        self.active_external_drag = None;
        self.forward(CanvasInput::FocusLost, InputContext::default(), window, cx);
    }

    fn capture_lost_focus(&self, window: &Window) -> bool {
        self.capture_focus
            .as_ref()
            .is_some_and(|focus| !focus.is_focused(window))
    }

    fn local_point(&self, pos: Point<Pixels>) -> ViewPoint {
        let origin = self.viewport_bounds.get().origin;
        ViewPoint::new((pos.x - origin.x).as_f32(), (pos.y - origin.y).as_f32())
    }

    fn pointer_sample(
        &self,
        pos: Point<Pixels>,
        button: PointerButton,
        modifiers: Modifiers,
        click_count: usize,
        cx: &App,
    ) -> PointerSample {
        PointerSample::new(
            self.local_point(pos),
            button,
            convert_modifiers(modifiers, cx),
            self.viewport_size(),
            self.input_started_at.elapsed().as_secs_f64(),
            click_count.min(u8::MAX.into()) as u8,
        )
    }

    fn pointer_context(&self) -> InputContext {
        let mut context = InputContext::default();
        // An explicit offscreen rect overrides the engine's default bottom-right hit target
        // on frames where the native minimap is hidden.
        context.minimap_rect = Some(self.minimap_rect.get().unwrap_or(ViewRect::new(
            ViewPoint::new(-2.0, -2.0),
            ViewSize::new(1.0, 1.0),
        )));
        context
    }

    pub(super) fn handle_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(button) = convert_mouse_button(event.button) else {
            return;
        };
        let sample = self.pointer_sample(
            event.position,
            button,
            event.modifiers,
            event.click_count,
            cx,
        );
        let mut context = self.pointer_context();
        context.has_keyboard_focus = self.focus_handle.is_focused(window);
        context.over_interactive_child = self.press_over_child.get() || window.default_prevented();
        if button == PointerButton::Left {
            context.over_selectable_text =
                BackendTextSelection::is_selectable_at(event.position, window, cx);
            context.has_text_selection = BackendTextSelection::has_selection(window, cx);
        }
        let had_capture = self.engine.borrow().captured_button().is_some();
        self.forward(CanvasInput::PointerDown(sample), context, window, cx);
        if !had_capture && self.engine.borrow().captured_button().is_some() {
            self.capture_focus = window.focused(cx);
        }
        if context.over_interactive_child || self.tool_mode() == jellyflow::ToolMode::Passthrough {
            window.prevent_default();
        }
    }

    pub(super) fn handle_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let button = event
            .pressed_button
            .and_then(convert_mouse_button)
            .unwrap_or(PointerButton::Left);
        let sample = self.pointer_sample(event.position, button, event.modifiers, 0, cx);
        self.forward(
            CanvasInput::PointerMove(sample),
            self.pointer_context(),
            window,
            cx,
        );
    }

    pub(super) fn handle_captured_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let captured = self.engine.borrow().captured_button();
        if let Some(button) = captured {
            if self.capture_lost_focus(window) {
                self.handle_focus_lost(window, cx);
            } else if event.pressed_button.and_then(convert_mouse_button) == Some(button) {
                self.handle_mouse_move(event, window, cx);
            } else {
                self.capture_focus = None;
                self.forward(
                    CanvasInput::PointerCancel,
                    InputContext::default(),
                    window,
                    cx,
                );
            }
            cx.stop_propagation();
        }
    }

    pub(super) fn handle_captured_up(
        &mut self,
        event: &MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(button) = convert_mouse_button(event.button) else {
            return;
        };
        if self.engine.borrow().captured_button() != Some(button) {
            return;
        }
        // GPUI blur subscriptions can run on the next draw, after a native release.
        if self.capture_lost_focus(window) {
            self.handle_focus_lost(window, cx);
            cx.stop_propagation();
            return;
        }
        self.capture_focus = None;
        let sample = self.pointer_sample(
            event.position,
            button,
            event.modifiers,
            event.click_count,
            cx,
        );
        self.forward(
            CanvasInput::PointerUp(sample),
            self.pointer_context(),
            window,
            cx,
        );
        cx.stop_propagation();
    }

    pub(super) fn handle_mouse_exit(
        &mut self,
        event: &MouseExitEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let captured = self.engine.borrow().captured_button();
        if captured.is_some() && captured != event.pressed_button.and_then(convert_mouse_button) {
            self.capture_focus = None;
            self.forward(
                CanvasInput::PointerCancel,
                InputContext::default(),
                window,
                cx,
            );
        }
        self.cancel_external_drag(window, cx);
    }

    pub(super) fn handle_hover(
        &mut self,
        hover: &bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !*hover {
            self.forward(
                CanvasInput::PointerLeave,
                InputContext::default(),
                window,
                cx,
            );
        }
    }

    pub(super) fn handle_scroll(
        &mut self,
        event: &ScrollEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let delta = event.delta.pixel_delta(window.line_height());
        let input = CanvasInput::Wheel(WheelSample::new(
            self.local_point(event.position),
            ViewDelta::new(delta.x.as_f32(), delta.y.as_f32()),
            convert_modifiers(event.modifiers, cx),
            self.viewport_size(),
        ));
        if self.forward(input, InputContext::default(), window, cx) {
            cx.stop_propagation();
        }
    }

    pub(super) fn handle_pinch(
        &mut self,
        event: &PinchEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = CanvasInput::Pinch(PinchSample::new(
            self.local_point(event.position),
            1.0 + event.delta,
            self.viewport_size(),
        ));
        if self.forward(input, InputContext::default(), window, cx) {
            cx.stop_propagation();
        }
    }

    pub(super) fn handle_external_drag_move(
        &mut self,
        event: &DragMoveEvent<ExternalDragPayload>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.viewport_bounds.get().contains(&event.event.position) {
            self.cancel_external_drag(window, cx);
            return;
        }
        let payload = event.drag(cx).clone();
        let sample = self.pointer_sample(
            event.event.position,
            PointerButton::Left,
            event.event.modifiers,
            0,
            cx,
        );
        let input = if self
            .active_external_drag
            .as_ref()
            .is_some_and(|previous| previous.id == payload.id)
        {
            ExternalDragInput::Move(sample)
        } else {
            let payload_id = payload.id.clone();
            self.active_external_drag = Some(payload);
            ExternalDragInput::Enter { payload_id, sample }
        };
        self.forward(
            CanvasInput::ExternalDrag(input),
            InputContext::default(),
            window,
            cx,
        );
    }

    pub(super) fn cancel_external_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_external_drag.take().is_some() {
            self.forward(
                CanvasInput::ExternalDrag(ExternalDragInput::Cancel),
                InputContext::default(),
                window,
                cx,
            );
        }
    }

    pub(super) fn handle_external_drop(
        &mut self,
        payload: &ExternalDragPayload,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pos = window.mouse_position();
        if !self.viewport_bounds.get().contains(&pos) {
            self.cancel_external_drag(window, cx);
            return;
        }
        let sample = self.pointer_sample(pos, PointerButton::Left, window.modifiers(), 0, cx);
        if self
            .active_external_drag
            .take()
            .is_none_or(|active| active.id != payload.id)
        {
            self.forward(
                CanvasInput::ExternalDrag(ExternalDragInput::Enter {
                    payload_id: payload.id.clone(),
                    sample,
                }),
                InputContext::default(),
                window,
                cx,
            );
        }
        let effects = self.dispatch_input(
            CanvasInput::ExternalDrag(ExternalDragInput::Drop(sample)),
            InputContext::default(),
            cx,
        );
        if !matches!(effects.apply_outcome, Some(ApplyOutcome::Rejected(_)))
            && let Some(preview) = effects.events.iter().find_map(|event| match event {
                CanvasEvent::DropRequested {
                    preview,
                    external_payload_id: Some(id),
                    ..
                } if id == &payload.id => Some(*preview),
                _ => None,
            })
        {
            let canvas_pos = match preview.intent {
                DropIntent::Canvas { pos } => pos,
                _ => sample
                    .view_pos
                    .to_canvas_point(self.viewport())
                    .unwrap_or_default(),
            };
            cx.emit(FlowCanvasEvent::ExternalDrop {
                payload: payload.clone(),
                intent: preview.intent,
                canvas_pos,
            });
        }
        self.apply_effects(effects, window, cx);
    }
}

fn convert_mouse_button(button: MouseButton) -> Option<PointerButton> {
    match button {
        MouseButton::Left => Some(PointerButton::Left),
        MouseButton::Middle => Some(PointerButton::Middle),
        MouseButton::Right => Some(PointerButton::Right),
        MouseButton::Navigate(_) => None,
    }
}

pub(super) fn convert_modifiers(m: Modifiers, cx: &App) -> ModifiersState {
    ModifiersState::new(m.shift, m.alt, m.control, m.platform, m.secondary(cx))
}

pub(super) fn convert_cursor_hint(hint: CursorHint) -> CursorStyle {
    match hint {
        CursorHint::Pointer => CursorStyle::PointingHand,
        CursorHint::Grab => CursorStyle::OpenHand,
        CursorHint::Grabbing | CursorHint::Move => CursorStyle::ClosedHand,
        CursorHint::Crosshair => CursorStyle::Crosshair,
        CursorHint::ResizeNs => CursorStyle::ResizeUpDown,
        CursorHint::ResizeEw => CursorStyle::ResizeLeftRight,
        CursorHint::ResizeNesw => CursorStyle::ResizeUpRightDownLeft,
        CursorHint::ResizeNwse => CursorStyle::ResizeUpLeftDownRight,
        CursorHint::NotAllowed => CursorStyle::OperationNotAllowed,
        _ => CursorStyle::Arrow,
    }
}
