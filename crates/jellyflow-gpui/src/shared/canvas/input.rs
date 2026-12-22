use jellyflow::{
    ApplyOutcome, CanvasEffects, CanvasEvent, CanvasInput, CanvasPart, CursorHint,
    DropCommitOutcome, DropPreview, ExternalDragInput, FocusEffect, GesturePhase,
    GraphCommandTarget, InputContext, ModifiersState, PinchSample, PointerButton,
    PointerCaptureEffect, PointerSample, ViewDelta, ViewPoint, WheelSample, WheelSource,
};

use crate::ExternalDragPayload;
use crate::backend::*;

use super::{DragHost, FlowCanvas, FlowCanvasEvent};

impl<S: GraphCommandTarget + 'static> FlowCanvas<S> {
    pub(super) fn dispatch_input<R>(
        &mut self,
        input: CanvasInput,
        context: InputContext,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
        result: impl FnOnce(&CanvasEffects) -> R,
    ) -> R {
        if matches!(
            input,
            CanvasInput::PointerCancel | CanvasInput::FocusLost | CanvasInput::WindowBlur
        ) {
            self.scroll_streams.clear();
        }
        self.mutate_engine(window, cx, |canvas, engine, cx| {
            super::element::sync_minimap_override(
                engine,
                canvas.viewport_size(),
                &canvas.appearance,
            );
            let effects = canvas.source.update(cx, |source, _| {
                engine.dispatch_with_handlers(
                    source,
                    input,
                    context,
                    |source, view, preview, roots| {
                        canvas
                            .drag_preview
                            .as_ref()
                            .and_then(|handler| handler(source, view, preview, roots))
                    },
                    |source, request| {
                        let outcome = canvas
                            .drop_handler
                            .as_ref()
                            .map_or(DropCommitOutcome::Unhandled, |handler| {
                                handler(source, request.clone())
                            });
                        if outcome != DropCommitOutcome::Unhandled {
                            return outcome;
                        }
                        match &canvas.edge_splice_resolver {
                            Some(compatible) => commit_splice(source, request, compatible.as_ref()),
                            None => DropCommitOutcome::Unhandled,
                        }
                    },
                )
            });
            canvas.notify_commit(
                effects.apply_outcome.as_ref(),
                jellyflow::ChangeOrigin::User,
                cx,
            );
            (result(&effects), Some(effects))
        })
    }

    pub(super) fn publish_effects(&mut self, effects: CanvasEffects, cx: &mut Context<Self>) {
        let cursor_changed = self.cursor != effects.cursor;
        self.cursor = effects.cursor;
        if effects.capture == PointerCaptureEffect::Release {
            self.capture_focus = None;
        }
        if self.is_motion_disabled() {
            self.edge_anim_scheduled.clear();
            self.last_edge_anim_at.set(None);
        }
        if !self.engine().needs_visual_frame() {
            self.tick_scheduled.clear();
        }
        self.publish_events(effects.events, cx);
        if matches!(effects.apply_outcome, Some(ApplyOutcome::Applied(_))) {
            cx.emit(FlowCanvasEvent::GraphMutated);
        }
        if let jellyflow::ViewportSettleAction::Settled(settled) = effects.viewport_settle {
            self.publish_settled(settled.viewport, settled.viewport_size, settled.lod, cx);
        }
        self.reconcile_viewport_settle(cx);
        if effects.redraw || cursor_changed {
            cx.notify();
        }
    }

    pub(super) fn publish_pending_events(&mut self, cx: &mut Context<Self>) {
        let events = self.engine.borrow_mut().drain_pending_events();
        self.publish_events(events, cx);
    }

    fn publish_events(
        &mut self,
        events: impl IntoIterator<Item = CanvasEvent>,
        cx: &mut Context<Self>,
    ) {
        for event in events {
            if matches!(event, CanvasEvent::FocusRootChanged { .. }) {
                self.reset_input_streams();
            }
            let event = match event {
                CanvasEvent::WireDropped(wire) => FlowCanvasEvent::WireDropped(wire),
                CanvasEvent::ContextMenuRequested(request) => FlowCanvasEvent::ContextMenu(request),
                CanvasEvent::CustomPointer(event) => FlowCanvasEvent::CustomPointer(event),
                CanvasEvent::PartClicked {
                    part: CanvasPart::EdgeLabel { edge, slot },
                    canvas_pos,
                    modifiers,
                } => FlowCanvasEvent::EdgeLabelClicked {
                    edge,
                    slot,
                    canvas_pos,
                    modifiers,
                },
                CanvasEvent::PartDoubleClicked {
                    part: CanvasPart::EdgeLabel { edge, slot },
                    canvas_pos,
                    modifiers,
                } => FlowCanvasEvent::EdgeLabelDoubleClicked {
                    edge,
                    slot,
                    canvas_pos,
                    modifiers,
                },
                CanvasEvent::PartClicked {
                    part: CanvasPart::Host(part),
                    canvas_pos,
                    modifiers,
                } => FlowCanvasEvent::HostPartClicked {
                    part,
                    canvas_pos,
                    modifiers,
                },
                CanvasEvent::PartDoubleClicked {
                    part: CanvasPart::Host(part),
                    canvas_pos,
                    modifiers,
                } => FlowCanvasEvent::HostPartDoubleClicked {
                    part,
                    canvas_pos,
                    modifiers,
                },
                CanvasEvent::MutationRejected(error) => FlowCanvasEvent::MutationRejected(error),
                CanvasEvent::ClipboardCopied => {
                    self.record_graph_copy(cx);
                    FlowCanvasEvent::ClipboardCopied
                }
                CanvasEvent::DropRequested {
                    external_payload_id: Some(_),
                    ..
                } => continue,
                event => FlowCanvasEvent::Engine(event),
            };
            cx.emit(event);
        }
    }

    pub(super) fn apply_effects(
        &mut self,
        effects: CanvasEffects,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if effects.suppress_text_selection {
            self.text_selection_host.suppress(window, cx);
        }
        if effects.clear_text_selection && self.has_text_selection(window, cx) {
            self.text_selection_host.clear(window, cx);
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
        self.publish_effects(effects, cx);
        self.ensure_tick_scheduled(window, cx);
    }

    pub(super) fn forward(
        &mut self,
        input: CanvasInput,
        context: InputContext,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.dispatch_input(input, context, Some(window), cx, |effects| effects.consumed)
    }

    pub(super) fn ensure_tick_scheduled(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.engine().needs_visual_frame() {
            self.tick_scheduled.clear();
            return;
        }
        let weak = cx.entity().downgrade();
        self.tick_scheduled
            .schedule(window, cx, move |window, cx, elapsed| {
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
        self.reset_input_streams();
        self.forward(CanvasInput::WindowBlur, InputContext::default(), window, cx);
    }

    fn capture_lost_focus(&self, window: &Window) -> bool {
        self.capture_focus
            .as_ref()
            .is_some_and(|focus| !focus.is_focused(window))
    }

    pub(super) fn local_point(&self, pos: Point<Pixels>) -> ViewPoint {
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

    pub(super) fn text_context(
        &self,
        pos: Point<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> InputContext {
        let mut context = InputContext::default();
        context.has_keyboard_focus = self.focus_handle.is_focused(window);
        context.over_selectable_text = self.viewport_bounds.get().contains(&pos)
            && self.text_selection_host.is_selectable_at(pos, window, cx);
        context.has_text_selection = self.has_text_selection(window, cx);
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
        self.last_pointer = Some((event.position, event.modifiers));
        let mut context = self.text_context(event.position, window, cx);
        // The minimap landmark prevents native focus without claiming the press.
        context.over_interactive_child = self.press_over_child.get()
            || (window.default_prevented()
                && !self
                    .pick_detail(event.position)
                    .is_some_and(|hit| hit.part == CanvasPart::MiniMap));
        if button == PointerButton::Left {
            context.over_interactive_child |= !context.has_keyboard_focus
                && (window.focused(cx) != focus_before_press
                    || self
                        .editing_node()
                        .and_then(|node| self.node_screen_bounds(node, cx))
                        .is_some_and(|bounds| bounds.contains(&event.position)))
                && self.focus_handle.contains_focused(window, cx);
        }
        // Leave the child override unset for native presses. The engine gives Space-pan,
        // Hand, Lasso and Cut priority over nodrag, even when a child has taken focus.
        context = context.with_over_occluder(self.over_hud(event.position));
        if context.over_occluder || !context.over_interactive_child {
            context = context.with_allow_drag(!context.over_occluder);
        }
        self.forward(CanvasInput::PointerDown(sample), context, window, cx);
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
        if self.drag_host.native() && cx.has_active_drag() {
            return;
        }
        let button = event
            .pressed_button
            .and_then(convert_mouse_button)
            .unwrap_or(PointerButton::Left);
        let sample = self.pointer_sample(event.position, button, event.modifiers, 0, cx);
        self.last_pointer = Some((event.position, event.modifiers));
        let context = if self.has_active_gesture() {
            InputContext::default()
        } else {
            self.text_context(event.position, window, cx)
        };
        self.forward(CanvasInput::PointerMove(sample), context, window, cx);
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
        if event.button == MouseButton::Left && self.drag_host.native() {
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
        self.last_pointer = Some((event.position, event.modifiers));
        let context = self.text_context(event.position, window, cx);
        self.forward(CanvasInput::PointerUp(sample), context, window, cx);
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
        self.last_pointer = None;
        self.leave_external_drag(window, cx);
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
        let mut context = InputContext::default();
        if let Some((position, _)) = self.last_pointer {
            self.last_pointer = Some((position, modifiers));
            context = self.text_context(position, window, cx);
        }
        self.forward(
            CanvasInput::ModifiersChanged(convert_modifiers(modifiers, cx)),
            context,
            window,
            cx,
        );
        self.refresh_text_hover(context, window, cx);
    }

    // The core caches native text hits on pointer samples. A stationary pointer can
    // acquire a new text surface when Space or a modifier changes the active tool.
    pub(super) fn refresh_text_hover(
        &mut self,
        context: InputContext,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((position, modifiers)) = self.last_pointer
            && !self.has_active_gesture()
        {
            let sample = self.pointer_sample(position, PointerButton::Left, modifiers, 0, cx);
            self.forward(CanvasInput::PointerMove(sample), context, window, cx);
        }
    }

    pub(super) fn handle_hover(
        &mut self,
        hover: &bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !*hover {
            // GPUI can suspend hover during keyboard input without a pointer exit.
            if !self
                .viewport_bounds
                .get()
                .contains(&window.mouse_position())
            {
                self.last_pointer = None;
            }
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

    pub(super) fn camera_context(&self, position: Point<Pixels>) -> InputContext {
        InputContext::default().with_over_occluder(self.over_hud(position))
    }

    pub(super) fn ends_active_scroll(&self, event: &ScrollEvent) -> bool {
        gesture_phase(event.touch_phase) == GesturePhase::End
            && self.scroll_streams.contains(&scroll_source(event))
    }

    pub(super) fn handle_scroll(
        &mut self,
        event: &ScrollEvent,
        context: InputContext,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sync_document(cx);
        let source = scroll_source(event);
        let phase = match gesture_phase(event.touch_phase) {
            GesturePhase::End => {
                self.scroll_streams.remove(&source);
                GesturePhase::End
            }
            // Windows wheel notches arrive as Moved without Started or Ended.
            GesturePhase::Update
                if source == WheelSource::MouseWheel && !self.scroll_streams.contains(&source) =>
            {
                GesturePhase::None
            }
            phase => {
                self.scroll_streams.insert(source);
                phase
            }
        };
        let delta = event.delta.pixel_delta(window.line_height());
        let sample = WheelSample::new(
            self.local_point(event.position),
            ViewDelta::new(delta.x.as_f32(), delta.y.as_f32()),
            convert_modifiers(event.modifiers, cx),
            self.viewport_size(),
        )
        .with_source(source)
        .with_phase(phase);
        if self.forward(CanvasInput::Wheel(sample), context, window, cx) {
            cx.stop_propagation();
        }
    }

    pub(super) fn handle_pinch(
        &mut self,
        event: &PinchEvent,
        context: InputContext,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // GPUI supplies a focal point and incremental magnification, with no pan delta.
        let sample = PinchSample::new(
            self.local_point(event.position),
            1.0 + event.delta,
            self.viewport_size(),
        )
        .with_phase(gesture_phase(event.phase));
        if self.forward(CanvasInput::Pinch(sample), context, window, cx) {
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
    /// drop policy, handler, and [`FlowCanvasEvent::ExternalDrop`] fallback used by native
    /// GPUI `.on_drag::<ExternalDragPayload>` drops.
    pub fn commit_external_drag(
        &mut self,
        payload: ExternalDragPayload,
        window_pos: Point<Pixels>,
        modifiers: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<DropPreview> {
        self.sync_document(cx);
        // Blur notifications run on the next draw. A host can release before that draw.
        if matches!(&self.drag_host, DragHost::Imperative {id, started_focused: true} if *id == payload.id)
            && !self.focus_handle.is_focused(window)
        {
            self.cancel_external_drag(window, cx);
        }
        if matches!(&self.drag_host, DragHost::ImperativeCancelled(id) if *id == payload.id) {
            return None;
        }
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
        let document = self.sync_document(cx);
        if native_drag && matches!(self.drag_host, DragHost::NativeCancelled) {
            return None;
        }
        if !self.viewport_bounds.get().contains(&window_pos) {
            self.leave_external_drag(window, cx);
            return None;
        }
        let sample = self.pointer_sample(window_pos, PointerButton::Left, modifiers, 0, cx);
        let mut inputs = self
            .external_drag
            .hover(document, payload_id.to_owned(), sample)
            .peekable();
        inputs.peek()?;
        for input in inputs {
            if let CanvasInput::ExternalDrag(ExternalDragInput::Enter { payload_id, .. }) = &input {
                self.hovered_payload = Some(payload_id.clone());
                self.drag_host = if native_drag {
                    DragHost::Native
                } else {
                    DragHost::Imperative {
                        id: payload_id.clone(),
                        started_focused: self.focus_handle.is_focused(window),
                    }
                };
            }
            self.forward(input, InputContext::default(), window, cx);
        }
        self.drop_preview(cx)
    }

    // Profile, focus and tool changes have already cancelled the engine gesture.
    pub(super) fn reset_input_streams(&mut self) {
        self.scroll_streams.clear();
        let _ = self.external_drag.cancel();
        self.mark_host_drag_cancelled();
    }

    fn mark_host_drag_cancelled(&mut self) -> bool {
        self.drag_host = match &self.drag_host {
            DragHost::Native => DragHost::NativeCancelled,
            DragHost::Imperative { id, .. } => DragHost::ImperativeCancelled(id.clone()),
            _ => return false,
        };
        self.hovered_payload = None;
        true
    }

    /// A cancelled imperative payload needs a fresh update before it can be committed.
    pub fn cancel_external_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(input) = self.external_drag.cancel() {
            self.forward(input, InputContext::default(), window, cx);
        }
        self.mark_host_drag_cancelled()
    }

    fn leave_external_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(input) = self.external_drag.leave() {
            self.hovered_payload = None;
            self.forward(input, InputContext::default(), window, cx);
        }
    }

    pub(super) fn finish_external_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.drag_host.native() && !cx.has_active_drag() {
            self.drag_host = DragHost::Idle;
            self.hovered_payload = None;
            if let Some(input) = self.external_drag.end() {
                self.forward(input, InputContext::default(), window, cx);
            }
        }
    }

    pub(super) fn handle_external_drop(
        &mut self,
        payload: &ExternalDragPayload,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sync_document(cx);
        if matches!(self.drag_host, DragHost::NativeCancelled) {
            self.drag_host = DragHost::Idle;
            return;
        }
        self.commit_external_drop_at(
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
        if !self.viewport_bounds.get().contains(&pos) {
            self.cancel_external_drag(window, cx);
            return None;
        }
        let sample = self.pointer_sample(pos, PointerButton::Left, modifiers, 0, cx);
        let document = self.sync_document(cx);
        let inputs = self
            .external_drag
            .drop_at(document, payload.id.clone(), sample);
        self.hovered_payload = None;
        let mut drop_effects = None;
        for input in inputs {
            if matches!(input, CanvasInput::ExternalDrag(ExternalDragInput::Drop(_))) {
                drop_effects = self.dispatch_input(
                    input,
                    InputContext::default(),
                    Some(window),
                    cx,
                    |effects| {
                        if matches!(effects.apply_outcome, Some(ApplyOutcome::Rejected(_))) {
                            return None;
                        }
                        effects.events.iter().find_map(|event| match event {
                            CanvasEvent::DropRequested {
                                preview,
                                external_payload_id: Some(id),
                                ..
                            } if id == &payload.id => Some((*preview, effects.drop_handled)),
                            _ => None,
                        })
                    },
                );
            } else {
                self.forward(input, InputContext::default(), window, cx);
            }
        }
        let _ = self.external_drag.end();
        self.drag_host = DragHost::Idle;
        let (preview, handled) = drop_effects?;
        if !handled {
            let canvas_pos = preview.intent.canvas_position(
                sample
                    .view_pos
                    .to_canvas_point(self.viewport())
                    .unwrap_or_default(),
            );
            cx.emit(FlowCanvasEvent::ExternalDrop {
                payload: payload.clone(),
                preview,
                intent: preview.intent,
                canvas_pos,
            });
        }
        Some(preview)
    }
}

fn scroll_source(event: &ScrollEvent) -> WheelSource {
    if event.source == ScrollSource::Touch {
        WheelSource::Touch
    } else if event.delta.precise() {
        WheelSource::Precision
    } else {
        WheelSource::MouseWheel
    }
}

fn gesture_phase(phase: TouchPhase) -> GesturePhase {
    match phase {
        TouchPhase::Started => GesturePhase::Start,
        TouchPhase::Moved => GesturePhase::Update,
        TouchPhase::Ended | TouchPhase::Cancelled => GesturePhase::End,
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
        CursorHint::Text => CursorStyle::IBeam,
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

/// Port-only splices use the core resolver. For a node endpoint, attach the new
/// half to the inserted card's perimeter and keep the original endpoint intact.
fn commit_splice<S: GraphCommandTarget>(
    target: &mut S,
    request: jellyflow::DropRequest,
    compatible: &super::EdgeSpliceResolver<S>,
) -> DropCommitOutcome {
    use jellyflow::{CommitError, DropIntent, EdgeAnchor, GraphChange, SpliceExpectation};
    let DropIntent::SpliceEdge { edge, .. } = request.preview.intent else {
        return DropCommitOutcome::Unhandled;
    };
    if request.external_payload_id.is_some() {
        return DropCommitOutcome::Unhandled;
    }
    let Some(original) = target.edge(edge) else {
        return DropCommitOutcome::Rejected(CommitError::MissingEdge(edge));
    };
    let anchors = (
        original.source_anchor.port_id(),
        original.target_anchor.port_id(),
    );
    if anchors.0.is_some() && anchors.1.is_some() {
        return jellyflow::commit_splice_drop(target, request, compatible);
    }
    let &[node] = request.drag_roots.as_slice() else {
        return DropCommitOutcome::Rejected(CommitError::NoSplicePorts);
    };
    let mut batch = request.default_batch;
    if let Err(error) = batch.validate(target) {
        return DropCommitOutcome::Rejected(error);
    }
    let mut in_anchor = EdgeAnchor::default();
    let mut out_anchor = EdgeAnchor::default();
    if let Some(port) = anchors.0.or(anchors.1) {
        // A mixed edge still has one typed half. Resolve it without replacing an occupied input.
        let policy = target
            .policy()
            .with_connection_mode(jellyflow::ConnectionMode::Strict)
            .with_replace_on_single_capacity(false);
        let mut candidate = None;
        target.visit_node_ports(node, &mut |p| {
            use jellyflow::{ConnectionDecision, ConnectionEndpoint};
            let inserted = ConnectionEndpoint::port(node, p.id);
            let (from, to, output, input) = if anchors.0.is_some() {
                (ConnectionEndpoint::port(original.source, port), inserted, port, p.id)
            } else {
                (inserted, ConnectionEndpoint::port(original.target, port), p.id, port)
            };
            let decision = jellyflow::evaluate_connection(
                target, &policy, from, to, original.kind, Some(edge), None,
            );
            if matches!(decision, ConnectionDecision::Allowed { source, target, .. } if source == from && target == to)
                && compatible(target, output, input)
                && candidate.is_none_or(|id| p.id < id)
            {
                candidate = Some(p.id);
            }
        });
        let Some(id) = candidate else {
            return DropCommitOutcome::Rejected(CommitError::NoSplicePorts);
        };
        if anchors.0.is_some() {
            in_anchor = EdgeAnchor::port(id);
        } else {
            out_anchor = EdgeAnchor::port(id);
        }
    }
    let expected = SpliceExpectation::new(
        target.document_key(),
        &original,
        node,
        in_anchor,
        out_anchor,
    );
    batch.changes.push(GraphChange::SpliceNodeOntoEdge {
        edge,
        node,
        in_anchor,
        out_anchor,
        allow_replace_existing: false,
    });
    let outcome = target.apply_change_batch(&batch);
    let completed = match &outcome {
        ApplyOutcome::Applied(receipt) => {
            jellyflow::verify_splice_commit(target, receipt, &expected)
        }
        _ => false,
    };
    DropCommitOutcome::from_apply(outcome, completed)
}
