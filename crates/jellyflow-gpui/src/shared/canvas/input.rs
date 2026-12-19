use jellyflow::{
    ApplyOutcome, CanvasEffects, CanvasEvent, CanvasInput, CursorHint, DropIntent, DropPreview,
    ExternalDragInput, FocusEffect, GraphCommandTarget, GraphId, InputContext, ModifiersState,
    PinchSample, PointerButton, PointerCaptureEffect, PointerSample, ViewDelta, ViewPoint,
    ViewRect, ViewSize, WheelSample,
};

use crate::ExternalDragPayload;
use crate::backend::*;

use super::{ActiveExternalDrag, FlowCanvas, FlowCanvasEvent};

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
        self.source.update(cx, |source, cx| {
            let effects = if let Some(hook) = &self.drop_hook {
                engine.dispatch_with_hook(source, input, context, |source, event, changes| {
                    hook(source, event, changes)
                })
            } else {
                engine.dispatch(source, input, context)
            };
            if matches!(effects.apply_outcome, Some(ApplyOutcome::Applied(_))) {
                cx.notify();
            }
            effects
        })
    }

    pub(super) fn publish_effects(&mut self, effects: CanvasEffects, cx: &mut Context<Self>) {
        self.publish_effects_with_settle(effects, false, cx);
    }

    fn publish_effects_with_settle(
        &mut self,
        effects: CanvasEffects,
        debounce_viewport_settle: bool,
        cx: &mut Context<Self>,
    ) {
        if self.engine.borrow().captured_button() != Some(PointerButton::Left) {
            self.minimap_drag = None;
        }
        let cursor_changed = self.cursor != effects.cursor;
        self.cursor = effects.cursor;
        let mut viewport_changed = false;
        for event in effects.events {
            if matches!(event, CanvasEvent::ViewportChanged { .. }) {
                viewport_changed = true;
            }
            let event = match event {
                CanvasEvent::WireDropped(wire) => FlowCanvasEvent::WireDropped(wire),
                CanvasEvent::ContextMenuRequested(request) => FlowCanvasEvent::ContextMenu(request),
                CanvasEvent::MutationRejected(error) => FlowCanvasEvent::MutationRejected(error),
                CanvasEvent::ClipboardCopied => FlowCanvasEvent::ClipboardCopied,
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
        self.reconcile_viewport_settle(viewport_changed, debounce_viewport_settle, cx);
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
        self.apply_effects_with_settle(effects, false, window, cx);
    }

    fn apply_effects_with_settle(
        &mut self,
        effects: CanvasEffects,
        debounce_viewport_settle: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if effects.suppress_text_selection {
            BackendTextSelection::suppress(window, cx);
        }
        if effects.clear_text_selection {
            BackendTextSelection::clear(window, cx);
        }
        if matches!(effects.focus, FocusEffect::RequestCanvas)
            || matches!(
                effects.capture,
                PointerCaptureEffect::Capture(PointerButton::Middle | PointerButton::Right)
            )
        {
            window.focus(&self.focus_handle, cx);
            window.prevent_default();
        }
        match effects.capture {
            PointerCaptureEffect::Capture(_) => self.capture_focus = window.focused(cx),
            PointerCaptureEffect::Release => self.capture_focus = None,
            _ => {}
        }
        if effects.needs_tick {
            self.ensure_tick_scheduled(window, cx);
        }
        self.publish_effects_with_settle(effects, debounce_viewport_settle, cx);
    }

    fn forward(
        &mut self,
        input: CanvasInput,
        context: InputContext,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let debounce = matches!(input, CanvasInput::Wheel(_) | CanvasInput::Pinch(_));
        let effects = self.dispatch_input(input, context, cx);
        let consumed = effects.consumed;
        self.apply_effects_with_settle(effects, debounce, window, cx);
        consumed
    }

    pub(super) fn ensure_tick_scheduled(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.engine.borrow().needs_tick() || self.tick_scheduled.replace(true) {
            return;
        }
        let scheduled_at = cx.background_executor().now();
        let weak = cx.entity().downgrade();
        let flag = self.tick_scheduled.clone();
        window.on_next_frame(move |window, cx| {
            flag.set(false);
            let elapsed = cx
                .background_executor()
                .now()
                .saturating_duration_since(scheduled_at);
            let dt_secs = elapsed.as_secs_f32().min(0.05);
            let _ = weak.update(cx, |this, cx| this.on_animation_frame(dt_secs, window, cx));
        });
    }

    fn on_animation_frame(&mut self, dt_secs: f32, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_external_drag(window, cx);
        self.forward(
            CanvasInput::Tick { dt_secs },
            InputContext::default(),
            window,
            cx,
        );
    }

    pub(super) fn handle_focus_lost(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.capture_focus = None;
        self.suppress_external_drag();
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
            cx.background_executor()
                .now()
                .saturating_duration_since(self.input_started_at)
                .as_secs_f64(),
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

    pub(super) fn capture_mouse_down(
        &mut self,
        _: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.press_over_child.set(false);
        self.focus_before_press = window.focused(cx);
    }

    pub(super) fn handle_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus_before_press = self.focus_before_press.take();
        if self.over_hud(event.position) {
            return;
        }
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
            context.over_interactive_child |= !context.has_keyboard_focus
                && window.focused(cx) != focus_before_press
                && self.focus_handle.contains_focused(window, cx);
            context.over_selectable_text =
                BackendTextSelection::is_selectable_at(event.position, window, cx);
            context.has_text_selection = BackendTextSelection::has_selection(window, cx);
        }
        // Hit-test the unmodified press, including any host occluders. The engine freezes
        // its own projection with 8px padding. Reproject only after capture so even a
        // press in the outer padding is routed to the correct panel.
        let before = self.viewport();
        let mut effects = self.dispatch_input(CanvasInput::PointerDown(sample), context, cx);
        if effects.capture == PointerCaptureEffect::Capture(PointerButton::Left)
            && let Some(panel) = self
                .minimap_projection
                .get()
                .filter(|p| p.panel_rect.contains_point(sample.view_pos))
        {
            self.minimap_drag = Some(panel);
            let corrected = self.minimap_sample(sample);
            if corrected.view_pos != sample.view_pos {
                let motion = self.dispatch_input(CanvasInput::PointerMove(corrected), context, cx);
                // Publish only the resulting camera position for this single native event.
                if motion
                    .events
                    .iter()
                    .any(|e| matches!(e, CanvasEvent::ViewportChanged { .. }))
                {
                    effects
                        .events
                        .retain(|e| !matches!(e, CanvasEvent::ViewportChanged { .. }));
                    if self.viewport() != before {
                        effects.events.extend(motion.events);
                    }
                }
                effects.redraw |= motion.redraw;
            }
        }
        self.apply_effects(effects, window, cx);
        if context.over_interactive_child || self.tool_mode() == jellyflow::ToolMode::Passthrough {
            window.prevent_default();
        }
    }

    fn minimap_sample(&self, mut sample: PointerSample) -> PointerSample {
        if let Some(panel) = self.minimap_drag
            && let Some(core) =
                jellyflow::MiniMapProjection::build(panel.world, panel.panel_rect, 8.0)
            && core.scale != panel.scale
        {
            sample.view_pos = core.canvas_to_minimap(panel.minimap_to_canvas(sample.view_pos));
        }
        sample
    }

    pub(super) fn handle_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.suppressed_external_drag_id.is_some() && cx.has_active_drag() {
            return;
        }
        let button = event
            .pressed_button
            .and_then(convert_mouse_button)
            .unwrap_or(PointerButton::Left);
        let sample = self.pointer_sample(event.position, button, event.modifiers, 0, cx);
        self.forward(
            CanvasInput::PointerMove(self.minimap_sample(sample)),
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

    pub(super) fn handle_mouse_up(
        &mut self,
        event: &MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.button == MouseButton::Left
            && (self.active_external_drag.is_some() || self.suppressed_external_drag_id.is_some())
        {
            // Keep suppression through the native drop callback in the bubble phase.
            let weak = cx.entity().downgrade();
            window.defer(cx, move |window, cx| {
                let _ = weak.update(cx, |canvas, cx| canvas.finish_external_drag(window, cx));
            });
        }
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
            CanvasInput::PointerUp(self.minimap_sample(sample)),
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
        self.pause_external_drag(window, cx);
    }

    pub(super) fn handle_modifiers_changed(
        &mut self,
        event: &ModifiersChangedEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sync_modifiers(event.modifiers, window, cx);
    }

    /// Synchronizes keyboard modifier state without pointer movement, immediately refreshing live
    /// drop merge previews (`DropMergeMode::AltOnly`), axis/aspect locks, and snap overrides.
    ///
    /// `FlowCanvas` listens to `.on_modifiers_changed` automatically when focused. Host apps that
    /// keep focus in a sibling pane during cross-pane external drags can forward their split-pane
    /// root's `.on_modifiers_changed` here in one line.
    pub fn sync_modifiers(
        &mut self,
        modifiers: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let converted = convert_modifiers(modifiers, cx);
        self.forward(
            CanvasInput::ModifiersChanged(converted),
            InputContext::default(),
            window,
            cx,
        );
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

    fn over_hud(&self, position: Point<Pixels>) -> bool {
        let point = self.local_point(position);
        self.engine
            .borrow()
            .occluders()
            .iter()
            .any(|r| r.contains_point(point))
    }

    pub(super) fn handle_scroll(
        &mut self,
        event: &ScrollEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.over_hud(event.position) {
            return;
        }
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
        if self.over_hud(event.position) {
            return;
        }
        let input = CanvasInput::Pinch(PinchSample::new(
            self.local_point(event.position),
            1.0 + event.delta,
            self.viewport_size(),
        ));
        if self.forward(input, InputContext::default(), window, cx) {
            cx.stop_propagation();
        }
    }

    /// Updates a host-driven (non-GPUI-`.on_drag`) external drag session at window coordinates
    /// `window_pos` with live `modifiers`, updating Jellyflow's native `DropPolicy` preview and
    /// returning the resolved [`DropPreview`] when the cursor is inside the canvas viewport.
    pub fn update_external_drag(
        &mut self,
        payload_id: impl Into<String>,
        window_pos: Point<Pixels>,
        modifiers: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<DropPreview> {
        let payload_id = payload_id.into();
        self.update_external_drag_inner(&payload_id, window_pos, modifiers, false, window, cx)
    }

    /// Commits a host-driven external drag at window coordinates `window_pos` through the same
    /// `DropPolicy`, `drop_hook`, and [`FlowCanvasEvent::ExternalDrop`] pipeline used by native
    /// GPUI `.on_drag::<ExternalDragPayload>` drops.
    pub fn commit_external_drag(
        &mut self,
        payload: ExternalDragPayload,
        window_pos: Point<Pixels>,
        modifiers: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<DropPreview> {
        self.commit_external_drop_at(&payload, window_pos, modifiers, window, cx)
    }

    pub(super) fn handle_external_drag_move(
        &mut self,
        event: &DragMoveEvent<ExternalDragPayload>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let payload_id = event.drag(cx).id.clone();
        let _ = self.update_external_drag_inner(
            &payload_id,
            event.event.position,
            event.event.modifiers,
            true,
            window,
            cx,
        );
    }

    fn update_external_drag_inner(
        &mut self,
        payload_id: &str,
        window_pos: Point<Pixels>,
        modifiers: Modifiers,
        native_drag: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<DropPreview> {
        let document = self.source.read(cx).source_id();
        self.sync_external_drag_document(document);
        if self.suppressed_external_drag_id.as_deref() == Some(payload_id) {
            return None;
        }
        self.suppressed_external_drag_id = None;
        if !self.viewport_bounds.get().contains(&window_pos) {
            self.pause_external_drag(window, cx);
            return None;
        }
        let sample = self.pointer_sample(window_pos, PointerButton::Left, modifiers, 0, cx);
        let input = if self.active_external_drag.as_ref().is_some_and(|active| {
            active.id == payload_id && active.inside_viewport && active.native_drag == native_drag
        }) {
            ExternalDragInput::Move(sample)
        } else {
            let payload_id = payload_id.to_owned();
            self.active_external_drag = Some(ActiveExternalDrag {
                id: payload_id.clone(),
                document,
                inside_viewport: true,
                native_drag,
            });
            ExternalDragInput::Enter { payload_id, sample }
        };
        self.forward(
            CanvasInput::ExternalDrag(input),
            self.pointer_context(),
            window,
            cx,
        );
        self.drop_preview(cx)
    }

    pub(super) fn sync_external_drag_document(&mut self, document: GraphId) {
        if self
            .active_external_drag
            .as_ref()
            .is_some_and(|active| active.document != document)
        {
            self.suppress_external_drag();
        }
    }

    pub(super) fn suppress_external_drag(&mut self) -> bool {
        let Some(active) = self.active_external_drag.take() else {
            return false;
        };
        if active.native_drag {
            self.suppressed_external_drag_id = Some(active.id);
        }
        true
    }

    /// Cancels any active native or imperative external drag session and clears its preview.
    pub fn cancel_external_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.pause_external_drag(window, cx);
        self.suppress_external_drag()
    }

    fn pause_external_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Leaving the viewport hides the preview but keeps the drag resumable on re-entry.
        if let Some(active) = &mut self.active_external_drag
            && std::mem::take(&mut active.inside_viewport)
        {
            self.forward(
                CanvasInput::ExternalDrag(ExternalDragInput::Cancel),
                InputContext::default(),
                window,
                cx,
            );
        }
    }

    pub(super) fn finish_external_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let native_active = self
            .active_external_drag
            .as_ref()
            .is_some_and(|active| active.native_drag);
        if !cx.has_active_drag() && (native_active || self.active_external_drag.is_none()) {
            self.pause_external_drag(window, cx);
            if native_active {
                self.active_external_drag = None;
            }
            self.suppressed_external_drag_id = None;
        }
    }

    pub(super) fn handle_external_drop(
        &mut self,
        payload: &ExternalDragPayload,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let _ = self.commit_external_drop_at(
            payload,
            window.mouse_position(),
            window.modifiers(),
            window,
            cx,
        );
    }

    fn commit_external_drop_at(
        &mut self,
        payload: &ExternalDragPayload,
        pos: Point<Pixels>,
        modifiers: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<DropPreview> {
        let document = self.source.read(cx).source_id();
        self.sync_external_drag_document(document);
        if self.suppressed_external_drag_id.take().as_deref() == Some(payload.id.as_str()) {
            return None;
        }
        if !self.viewport_bounds.get().contains(&pos) {
            self.cancel_external_drag(window, cx);
            return None;
        }
        let sample = self.pointer_sample(pos, PointerButton::Left, modifiers, 0, cx);
        if self
            .active_external_drag
            .take()
            .is_none_or(|active| active.id != payload.id || !active.inside_viewport)
        {
            self.forward(
                CanvasInput::ExternalDrag(ExternalDragInput::Enter {
                    payload_id: payload.id.clone(),
                    sample,
                }),
                self.pointer_context(),
                window,
                cx,
            );
        }
        let effects = self.dispatch_input(
            CanvasInput::ExternalDrag(ExternalDragInput::Drop(sample)),
            self.pointer_context(),
            cx,
        );
        let accepted = if !matches!(effects.apply_outcome, Some(ApplyOutcome::Rejected(_)))
            && let Some(preview) = effects.events.iter().find_map(|event| match event {
                CanvasEvent::DropRequested {
                    preview,
                    external_payload_id: Some(id),
                    ..
                } if id == &payload.id => Some(*preview),
                _ => None,
            }) {
            let canvas_pos = match preview.intent {
                DropIntent::Canvas { pos } => pos,
                _ => sample
                    .view_pos
                    .to_canvas_point(self.viewport())
                    .unwrap_or_default(),
            };
            cx.emit(FlowCanvasEvent::ExternalDrop {
                payload: payload.clone(),
                preview,
                intent: preview.intent,
                canvas_pos,
            });
            Some(preview)
        } else {
            None
        };
        self.apply_effects(effects, window, cx);
        accepted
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
