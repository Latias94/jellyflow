mod clipboard;

use egui::{
    Context, CursorIcon, Event, EventFilter, Id, Key, Modifiers, PointerButton as EguiButton, Pos2,
    Rect, Response, text_selection::LabelSelectionState,
};
use jellyflow::{
    ApplyOutcome, CanvasEngine, CanvasEvent, CanvasInput, CanvasPoint, CommitError, CursorHint,
    DropIntent, ExternalDragInput, FocusEffect, GraphChange, GraphCommandTarget, GraphId,
    HostShortcut, InputContext, KeyBinding, KeySample, LogicalKey, ModifiersState, PinchSample,
    PointerButton, PointerCaptureEffect, PointerSample, ToolMode, ViewDelta, ViewRect,
    ViewportTransform, WheelSample, pan_viewport,
};

use crate::{ExternalDragPayload, FlowCanvasCallbacks, paint::Projection};

use self::clipboard::{PasteAction, paste_actions};

fn modifiers(mods: Modifiers) -> ModifiersState {
    ModifiersState::new(mods.shift, mods.alt, mods.ctrl, mods.mac_cmd, mods.command)
}

fn buttons(button: EguiButton) -> Option<PointerButton> {
    match button {
        EguiButton::Primary => Some(PointerButton::Left),
        EguiButton::Middle => Some(PointerButton::Middle),
        EguiButton::Secondary => Some(PointerButton::Right),
        _ => None,
    }
}

fn native_button(button: PointerButton) -> Option<EguiButton> {
    match button {
        PointerButton::Left => Some(EguiButton::Primary),
        PointerButton::Middle => Some(EguiButton::Middle),
        PointerButton::Right => Some(EguiButton::Secondary),
        _ => None,
    }
}

pub(crate) fn cursor_icon(hint: CursorHint) -> CursorIcon {
    match hint {
        CursorHint::Pointer => CursorIcon::PointingHand,
        CursorHint::Grab => CursorIcon::Grab,
        CursorHint::Grabbing => CursorIcon::Grabbing,
        CursorHint::Crosshair => CursorIcon::Crosshair,
        CursorHint::Move => CursorIcon::Move,
        CursorHint::ResizeNs => CursorIcon::ResizeVertical,
        CursorHint::ResizeEw => CursorIcon::ResizeHorizontal,
        CursorHint::ResizeNesw => CursorIcon::ResizeNeSw,
        CursorHint::ResizeNwse => CursorIcon::ResizeNwSe,
        CursorHint::NotAllowed => CursorIcon::NotAllowed,
        _ => CursorIcon::Default,
    }
}

fn key_sample(event: &Event) -> Option<KeySample> {
    let command = ModifiersState::new(false, false, false, false, true);
    let (key, pressed, mods) = match *event {
        Event::Key {
            key,
            pressed,
            modifiers: mods,
            ..
        } => (key, pressed, modifiers(mods)),
        Event::Copy => (Key::C, true, command),
        Event::Paste(_) | Event::PasteImage(_) => (Key::V, true, command),
        _ => return None,
    };
    let key = match key {
        Key::Escape => LogicalKey::Escape,
        Key::Delete => LogicalKey::Delete,
        Key::Backspace => LogicalKey::Backspace,
        Key::Tab => LogicalKey::Tab,
        Key::Enter => LogicalKey::Enter,
        Key::F2 => LogicalKey::F2,
        Key::ArrowUp => LogicalKey::ArrowUp,
        Key::ArrowDown => LogicalKey::ArrowDown,
        Key::ArrowLeft => LogicalKey::ArrowLeft,
        Key::ArrowRight => LogicalKey::ArrowRight,
        Key::Space => LogicalKey::Space,
        Key::A => LogicalKey::Char('a'),
        Key::C => LogicalKey::Char('c'),
        Key::D => LogicalKey::Char('d'),
        Key::F => LogicalKey::Char('f'),
        Key::V => LogicalKey::Char('v'),
        Key::Y => LogicalKey::Char('y'),
        Key::Z => LogicalKey::Char('z'),
        Key::Plus | Key::Equals => LogicalKey::Plus,
        Key::Minus => LogicalKey::Minus,
        Key::Num0 => LogicalKey::Zero,
        _ => return None,
    };
    Some(KeySample::new(key, mods).with_pressed(pressed))
}

fn consume(ctx: &Context, event: &Event) {
    ctx.input_mut(|input| {
        if let Some(index) = input.events.iter().position(|next| next == event) {
            input.events.remove(index);
        }
    });
}

#[derive(Clone, Copy)]
struct WidgetRegion {
    rect: Rect,
    id: Option<Id>,
    text: bool,
}

#[derive(Default)]
pub(crate) struct WidgetRegions(Vec<WidgetRegion>);

impl WidgetRegions {
    pub fn push(&mut self, rect: Rect, id: Option<Id>, text: bool) {
        if rect.is_positive() {
            self.0.push(WidgetRegion { rect, id, text });
        }
    }

    pub fn extend_clipped(&mut self, other: Self, clip: Rect) {
        for region in other.0 {
            self.push(region.rect.intersect(clip), region.id, region.text);
        }
    }

    fn hit(&self, ctx: &Context, pos: Pos2) -> (bool, bool) {
        ctx.interaction_snapshot(|snapshot| {
            let mut interactive = false;
            let mut text = false;
            for region in &self.0 {
                if region.rect.contains(pos)
                    || region.id.is_some_and(|id| {
                        snapshot.clicked == Some(id)
                            || snapshot.dragged == Some(id)
                            || snapshot.drag_stopped == Some(id)
                            || snapshot.hovered.contains(&id)
                    })
                {
                    interactive |= !region.text;
                    text |= region.text;
                }
            }
            (interactive, text)
        })
    }

    fn owns(&self, id: Id) -> bool {
        self.0.iter().any(|region| region.id == Some(id))
    }
}

struct DragPayload {
    payload: ExternalDragPayload,
    entered: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct CanvasOwner {
    widget: Id,
    document: GraphId,
}

fn touch_owner(
    ctx: &Context,
    canvas: CanvasOwner,
    any_touches: bool,
    can_claim: bool,
) -> (Option<CanvasOwner>, bool) {
    let id = Id::unique(("jellyflow-touch-owner", ctx.viewport_id()));
    ctx.data_mut(|data| {
        let owner = data.get_temp::<CanvasOwner>(id);
        if !any_touches {
            data.remove::<CanvasOwner>(id);
            return (None, false);
        } else if owner.is_none() && can_claim {
            data.insert_temp(id, canvas);
            return (Some(canvas), true);
        }
        (owner, false)
    })
}

// Core captures a projection with 8 points of padding. Keep its world bounds
// frozen and convert native motion into that projection for custom padding.
#[derive(Clone, Copy)]
struct MiniMapDrag {
    panel: ViewRect,
    padding: f32,
    scale_ratio: f32,
}

impl MiniMapDrag {
    fn sample(self, mut sample: PointerSample) -> PointerSample {
        if self.scale_ratio != 1.0
            && let Some(center) = self.panel.center()
        {
            let p = &mut sample.view_pos;
            p.x = center.x + (p.x - center.x) * self.scale_ratio;
            p.y = center.y + (p.y - center.y) * self.scale_ratio;
        }
        sample
    }
}

#[derive(Default)]
pub(crate) struct NativeInput {
    widgets: WidgetRegions,
    minimap_rect: Option<ViewRect>,
    minimap_padding: f32,
    captured_minimap: Option<MiniMapDrag>,
    external: Option<DragPayload>,
    cancel_external: bool,
    last_capture: Option<(PointerSample, ViewportTransform)>,
    last_modifiers: Option<ModifiersState>,
    time: Option<f64>,
    had_focus: bool,
    copy_key: bool,
    suppress_text: bool,
}

#[derive(Default)]
pub(crate) struct FrameInputEffects {
    pub now: f64,
    pub focused: bool,
    pub events: Vec<CanvasEvent>,
    pub changed: bool,
    pub viewport_debounced: bool,
    pub cursor: Option<CursorHint>,
    pub external_release: Option<(ExternalDragPayload, CanvasPoint)>,
    pub hover_pos: Option<Pos2>,
    pub suppress_text: bool,
    pub yields_cursor: bool,
}

impl NativeInput {
    pub fn begin_external_drag(&mut self, payload: ExternalDragPayload) {
        self.cancel_external_drag();
        self.external = Some(DragPayload {
            payload,
            entered: false,
        });
    }

    pub fn cancel_external_drag(&mut self) {
        self.cancel_external |= self.external.take().is_some_and(|drag| drag.entered);
    }

    pub fn active_external_drag(&self) -> Option<&ExternalDragPayload> {
        self.external.as_ref().map(|drag| &drag.payload)
    }

    pub fn reset_document(&mut self, response: &Response) {
        self.widgets = WidgetRegions::default();
        self.minimap_rect = None;
        self.reset_capture(response);
        self.external = None;
        self.cancel_external = false;
        self.copy_key = false;
    }

    fn reset_capture(&mut self, response: &Response) {
        if response.ctx.is_being_dragged(response.id) {
            response.ctx.stop_dragging();
        }
        self.last_capture = None;
        self.captured_minimap = None;
        self.suppress_text = false;
    }

    pub fn minimap_padding(&self) -> f32 {
        self.captured_minimap
            .map_or(self.minimap_padding, |drag| drag.padding)
    }

    pub fn set_minimap_rect(&mut self, minimap_rect: Option<ViewRect>, padding: f32) {
        self.minimap_rect = minimap_rect;
        self.minimap_padding = if padding.is_finite() {
            padding.max(0.0)
        } else {
            8.0
        };
    }

    fn minimap_drag<T: GraphCommandTarget + ?Sized>(
        &self,
        frame: &Dispatch<'_, '_, T>,
        sample: PointerSample,
    ) -> Option<MiniMapDrag> {
        let panel = self.minimap_rect?;
        if sample.button != PointerButton::Left || !panel.contains_point(sample.view_pos) {
            return None;
        }
        let padding = self.minimap_padding;
        let scale_ratio = if padding == 8.0 {
            1.0
        } else {
            use jellyflow::MiniMapProjection;
            let world = MiniMapProjection::world_bounds(
                frame.target,
                frame.engine.view(),
                &frame.engine.presentation(frame.target),
                sample.viewport_size,
            )?;
            MiniMapProjection::build(world, panel, 8.0)?.scale
                / MiniMapProjection::build(world, panel, padding)?.scale
        };
        Some(MiniMapDrag {
            panel,
            padding,
            scale_ratio,
        })
    }

    pub fn finish_frame(&mut self, widgets: WidgetRegions) {
        self.widgets = widgets;
    }

    pub fn handle<T: GraphCommandTarget + ?Sized>(
        &mut self,
        response: &Response,
        projection: Projection,
        engine: &mut CanvasEngine,
        target: &mut T,
        callbacks: &mut FlowCanvasCallbacks<'_, T>,
    ) -> FrameInputEffects {
        let ctx = &response.ctx;
        let mut frame = Dispatch {
            engine,
            target,
            callbacks,
            response,
            projection,
            effects: FrameInputEffects::default(),
        };
        let (now, events, focused, hover_pos, pointer, mods, scroll, zoom, touch, any_touches) =
            ctx.input(|i| {
                (
                    i.time,
                    i.events.clone(),
                    i.focused
                        && !i
                            .raw
                            .events
                            .iter()
                            .any(|event| matches!(event, Event::WindowFocused(false))),
                    i.pointer.hover_pos(),
                    i.pointer.latest_pos(),
                    i.modifiers,
                    i.smooth_scroll_delta(),
                    i.zoom_delta(),
                    i.multi_touch(),
                    i.any_touches(),
                )
            });
        let dt = self
            .time
            .replace(now)
            .map_or(0.0, |previous| (now - previous).clamp(0.0, 0.1) as f32);
        frame.effects.now = now;
        frame.effects.hover_pos = hover_pos.filter(|&pos| !frame.occluded(projection.local(pos)));
        frame.effects.focused = focused;
        let canvas = CanvasOwner {
            widget: response.id,
            document: frame.target.source_id(),
        };
        let paste = paste_actions(
            ctx,
            canvas,
            &events,
            frame.engine.profile().bindings,
            frame.effects.focused,
        );
        if !frame.effects.focused {
            touch_owner(ctx, canvas, any_touches, false);
            frame.send(CanvasInput::FocusLost, InputContext::default());
            frame.send(CanvasInput::PointerLeave, InputContext::default());
            self.reset_document(response);
            self.time = None;
            self.had_focus = false;
            response.surrender_focus();
            frame.effects.hover_pos = None;
            return frame.effects;
        }
        if self.had_focus && !response.has_focus() {
            self.lose_focus(&mut frame);
        }
        let touch_canceled = events.iter().any(|event| {
            matches!(
                event,
                Event::Touch {
                    phase: egui::TouchPhase::Cancel,
                    ..
                }
            )
        });
        if let Some(button) = frame.engine.captured_button().and_then(native_button) {
            let released = events.iter().any(|event| matches!(event,
                Event::PointerButton { button: released, pressed: false, .. } if *released == button));
            let held = ctx.input(|input| input.pointer.button_down(button));
            let still_held = ctx.is_being_dragged(response.id) && held && pointer.is_some();
            let native_release = released
                && ctx.dragged_id().is_none()
                && ctx.drag_stopped_id() == Some(response.id);
            let escape = events.iter().any(|event| {
                matches!(
                    event,
                    Event::Key {
                        key: Key::Escape,
                        pressed: true,
                        ..
                    }
                )
            });
            if touch_canceled || !(still_held || native_release || (escape && response.has_focus()))
            {
                frame.send(CanvasInput::PointerCancel, InputContext::default());
                self.reset_capture(response);
            }
        } else if self.last_capture.is_some() {
            self.reset_capture(response);
        }
        if std::mem::take(&mut self.cancel_external) {
            frame.send(
                CanvasInput::ExternalDrag(ExternalDragInput::Cancel),
                InputContext::default(),
            );
        }

        let can_claim_touch = !touch_canceled
            && frame.engine.tool_mode() != ToolMode::Passthrough
            && touch.is_some_and(|touch| {
                frame.engine.captured_button().is_some() || frame.contains(touch.start_pos)
            });
        let (touch_owner, touch_claimed) = touch_owner(ctx, canvas, any_touches, can_claim_touch);
        let mods_state = modifiers(mods);
        if self.last_modifiers != Some(mods_state) {
            self.last_modifiers = Some(mods_state);
            frame.send(
                CanvasInput::ModifiersChanged(mods_state),
                InputContext::default(),
            );
        }
        if touch_canceled {
            frame.send(CanvasInput::PointerLeave, InputContext::default());
            if self.external.take().is_some_and(|drag| drag.entered) {
                frame.send(
                    CanvasInput::ExternalDrag(ExternalDragInput::Cancel),
                    InputContext::default(),
                );
            }
            frame.effects.hover_pos = None;
        } else if let Some(touch) = touch.filter(|_| {
            touch_owner == Some(canvas) && frame.engine.tool_mode() != ToolMode::Passthrough
        }) {
            if touch_claimed {
                frame.send(CanvasInput::PointerCancel, InputContext::default());
                self.reset_capture(response);
                self.external = None;
                response.request_focus();
            }
            let delta = touch.translation_delta;
            if delta.length_sq() > 1e-4
                && let Some(viewport) = pan_viewport(
                    frame.engine.viewport(),
                    ViewDelta::new(delta.x, delta.y),
                    frame.engine.profile().camera.constraints,
                )
            {
                let effects = frame.engine.set_viewport(viewport);
                frame.collect_with_debounce(effects, true);
            }
            frame.send(
                CanvasInput::Pinch(PinchSample::new(
                    projection.local(touch.center_pos),
                    touch.zoom_delta,
                    projection.size(),
                )),
                InputContext::default(),
            );
        } else if touch_owner.is_none() && touch.is_none() && self.external.is_some() {
            self.handle_external(&mut frame, &events, pointer, mods_state);
        } else if touch_owner.is_none() && touch.is_none() {
            self.handle_events(&mut frame, &events, &paste, canvas, pointer, mods_state);
            if let Some(pos) = hover_pos.filter(|&pos| frame.contains(pos)) {
                let (interactive, text) = self.widgets.hit(ctx, pos);
                frame.effects.yields_cursor = interactive || (text && !self.suppress_text);
                if (zoom - 1.0).abs() > 1e-4 {
                    frame.send(
                        CanvasInput::Pinch(PinchSample::new(
                            projection.local(pos),
                            zoom,
                            projection.size(),
                        )),
                        InputContext::default(),
                    );
                } else if scroll.length_sq() > 1e-4 && !interactive {
                    let sample = WheelSample::new(
                        projection.local(pos),
                        ViewDelta::new(scroll.x, scroll.y),
                        modifiers(mods),
                        projection.size(),
                    );
                    if frame.send(CanvasInput::Wheel(sample), InputContext::default()) {
                        ctx.input_mut(|input| input.smooth_scroll_delta = egui::Vec2::ZERO);
                    }
                }
            }
        }
        self.had_focus = response.has_focus();
        if self.had_focus && frame.engine.tool_mode() != ToolMode::Passthrough {
            ctx.memory_mut(|mem| {
                mem.set_focus_lock_filter(
                    response.id,
                    EventFilter {
                        tab: true,
                        horizontal_arrows: true,
                        vertical_arrows: true,
                        escape: true,
                    },
                )
            });
        }
        if frame.engine.needs_tick() && dt > 0.0 {
            frame.send(CanvasInput::Tick { dt_secs: dt }, InputContext::default());
        }
        frame.effects.suppress_text |= self.suppress_text;
        if frame.engine.captured_button().is_none() {
            self.reset_capture(response);
        }
        frame.effects
    }

    fn handle_events<T: GraphCommandTarget + ?Sized>(
        &mut self,
        frame: &mut Dispatch<'_, '_, T>,
        events: &[Event],
        paste: &[(usize, PasteAction)],
        canvas: CanvasOwner,
        pointer: Option<Pos2>,
        mods: ModifiersState,
    ) {
        let ctx = &frame.response.ctx;
        let bindings = frame.engine.profile().bindings;
        let has_copy_key = events.iter().any(|event| {
            matches!(event, Event::Key { .. })
                && key_sample(event).and_then(|sample| bindings.resolve(sample))
                    == Some(KeyBinding::Shortcut(HostShortcut::Copy))
        });
        let mut paste = paste.iter().copied().peekable();
        let mut processed_hover = false;
        for (index, event) in events.iter().enumerate() {
            if paste.peek().is_some_and(|(next, _)| *next == index) {
                if let Some((_, action)) = paste.next()
                    && frame.response.has_focus()
                {
                    let context = self.context_at_focus(frame);
                    match action {
                        PasteAction::Press(Some(owner)) if owner == canvas => {
                            if let Some(sample) = key_sample(event)
                                && frame.send(CanvasInput::Key(sample.with_pressed(true)), context)
                            {
                                consume(ctx, event);
                            }
                        }
                        PasteAction::Echo(Some(owner))
                            if owner == canvas
                                && frame.engine.editing_node().is_none()
                                && frame.engine.tool_mode() != ToolMode::Passthrough =>
                        {
                            consume(ctx, event);
                        }
                        _ => {}
                    }
                }
                continue;
            }
            match *event {
                Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    modifiers: mods,
                } => {
                    let Some(button) = buttons(button) else {
                        continue;
                    };
                    let inside = frame.contains(pos);
                    if pressed
                        && button == PointerButton::Left
                        && !inside
                        && frame.response.has_focus()
                    {
                        frame.response.surrender_focus();
                        self.lose_focus(frame);
                    }
                    let sample = frame.sample(pos, button, modifiers(mods));
                    let context = self.context(frame, pos);
                    if pressed
                        && frame.engine.captured_button().is_none()
                        && inside
                        && ctx
                            .dragged_id()
                            .is_none_or(|id| id == frame.response.id || self.widgets.owns(id))
                    {
                        let drag = self.minimap_drag(frame, sample);
                        let mapped = drag.map_or(sample, |d| d.sample(sample));
                        // A click in the outer padding may map beyond the core hit box.
                        // Capture at the real point first in that case.
                        let down = if drag.is_some_and(|d| {
                            !d.panel.contains_point(mapped.view_pos)
                                || frame.occluded(mapped.view_pos)
                        }) {
                            sample
                        } else {
                            mapped
                        };
                        frame.send(CanvasInput::PointerDown(down), context);
                        if frame.engine.captured_button().is_some() {
                            self.captured_minimap = drag;
                            if down.view_pos != mapped.view_pos {
                                frame.send(CanvasInput::PointerMove(mapped), context);
                            }
                            self.last_capture = Some((sample, frame.engine.viewport()));
                            self.suppress_text |= frame.effects.suppress_text;
                        }
                    } else if !pressed && frame.engine.captured_button() == Some(button) {
                        frame.send(
                            CanvasInput::PointerUp(
                                self.captured_minimap.map_or(sample, |d| d.sample(sample)),
                            ),
                            context,
                        );
                        self.reset_capture(frame.response);
                    }
                }
                Event::PointerMoved(pos) => {
                    self.pointer_motion(frame, pos, mods);
                    processed_hover = true;
                }
                Event::PointerGone => {
                    frame.send(CanvasInput::PointerCancel, InputContext::default());
                    frame.send(CanvasInput::PointerLeave, InputContext::default());
                    self.reset_capture(frame.response);
                    processed_hover = true;
                }
                _ if frame.response.has_focus() => {
                    let duplicate = (has_copy_key || self.copy_key) && matches!(event, Event::Copy);
                    self.handle_key(frame, event, duplicate);
                }
                _ => {}
            }
        }
        if let Some(pos) =
            pointer.filter(|_| frame.engine.captured_button().is_some() || !processed_hover)
        {
            self.pointer_motion(frame, pos, mods);
        }
    }

    fn lose_focus<T: GraphCommandTarget + ?Sized>(&mut self, frame: &mut Dispatch<'_, '_, T>) {
        frame.send(CanvasInput::FocusLost, InputContext::default());
        self.reset_capture(frame.response);
        self.copy_key = false;
        self.had_focus = false;
    }

    fn handle_key<T: GraphCommandTarget + ?Sized>(
        &mut self,
        frame: &mut Dispatch<'_, '_, T>,
        event: &Event,
        clipboard_echo: bool,
    ) {
        let Some(sample) = key_sample(event) else {
            return;
        };
        let bindings = frame.engine.profile().bindings;
        let copy = Some(KeyBinding::Shortcut(HostShortcut::Copy));
        if !sample.pressed && sample.key == LogicalKey::Char('c') {
            self.copy_key = false;
        }
        let binding = bindings.resolve(sample);
        let context = self.context_at_focus(frame);
        let ctx = &frame.response.ctx;
        if context.has_text_selection {
            if binding == copy {
                return;
            }
            if sample.pressed
                && sample.key == LogicalKey::Escape
                && frame.engine.editing_node().is_none()
            {
                ctx.plugin::<LabelSelectionState>().lock().clear_selection();
                consume(ctx, event);
                return;
            }
        }
        if clipboard_echo
            && frame.engine.editing_node().is_none()
            && frame.engine.tool_mode() != ToolMode::Passthrough
        {
            consume(ctx, event);
        } else if frame.send(CanvasInput::Key(sample), context) {
            self.copy_key |= matches!(event, Event::Key { pressed: true, .. }) && binding == copy;
            consume(ctx, event);
        }
    }

    fn pointer_motion<T: GraphCommandTarget + ?Sized>(
        &mut self,
        frame: &mut Dispatch<'_, '_, T>,
        pos: Pos2,
        mods: ModifiersState,
    ) {
        let button = frame.engine.captured_button();
        if button.is_none() && !frame.contains(pos) {
            frame.send(CanvasInput::PointerLeave, InputContext::default());
            return;
        }
        let sample = frame.sample(pos, button.unwrap_or(PointerButton::Left), mods);
        if button.is_some()
            && self.last_capture.is_some_and(|(last, viewport)| {
                last.view_pos == sample.view_pos
                    && last.modifiers == sample.modifiers
                    && last.viewport_size == sample.viewport_size
                    && viewport == frame.engine.viewport()
            })
        {
            return;
        }
        frame.send(
            CanvasInput::PointerMove(self.captured_minimap.map_or(sample, |d| d.sample(sample))),
            self.context(frame, pos),
        );
        if button.is_some() {
            self.last_capture = Some((sample, frame.engine.viewport()));
        }
    }

    fn handle_external<T: GraphCommandTarget + ?Sized>(
        &mut self,
        frame: &mut Dispatch<'_, '_, T>,
        events: &[Event],
        pointer: Option<Pos2>,
        mods: ModifiersState,
    ) {
        let Some(mut drag) = self.external.take() else {
            return;
        };
        let mut release = None;
        for event in events {
            match *event {
                Event::PointerButton {
                    pos,
                    button: EguiButton::Primary,
                    pressed: false,
                    modifiers: mods,
                } => {
                    release = Some((pos, modifiers(mods)));
                    break;
                }
                Event::PointerGone
                | Event::Key {
                    key: Key::Escape,
                    pressed: true,
                    ..
                }
                | Event::Touch {
                    phase: egui::TouchPhase::Cancel,
                    ..
                } => {
                    frame.send(
                        CanvasInput::ExternalDrag(ExternalDragInput::Cancel),
                        InputContext::default(),
                    );
                    return;
                }
                _ => {}
            }
        }
        let held = frame.response.ctx.input(|i| i.pointer.primary_down());
        let context = self.context_at_focus(frame);
        let pos = release.or_else(|| pointer.filter(|_| held).map(|pos| (pos, mods)));
        if let Some((pos, mods)) = pos.filter(|&(pos, _)| frame.inside_layer(pos)) {
            let sample = frame.sample(pos, PointerButton::Left, mods);
            if !drag.entered {
                drag.entered = frame.send(
                    CanvasInput::ExternalDrag(ExternalDragInput::Enter {
                        payload_id: drag.payload.id.clone(),
                        sample,
                    }),
                    context,
                );
            }
            if let Some(canvas_pos) = sample.view_pos.to_canvas_point(frame.engine.viewport())
                && release.is_some()
            {
                frame.send(
                    CanvasInput::ExternalDrag(ExternalDragInput::Drop(sample)),
                    context,
                );
                if !frame.rejected() {
                    frame.effects.external_release = Some((drag.payload, canvas_pos));
                }
                return;
            }
            if drag.entered {
                frame.send(
                    CanvasInput::ExternalDrag(ExternalDragInput::Move(sample)),
                    context,
                );
            }
        } else if drag.entered {
            frame.send(
                CanvasInput::ExternalDrag(ExternalDragInput::Cancel),
                context,
            );
            drag.entered = false;
        }
        if held && release.is_none() {
            self.external = Some(drag);
        }
    }

    fn context_at_focus<T: GraphCommandTarget + ?Sized>(
        &self,
        frame: &Dispatch<'_, '_, T>,
    ) -> InputContext {
        let mut context = InputContext::default();
        context.has_keyboard_focus = frame.response.has_focus();
        context.has_text_selection = frame
            .response
            .ctx
            .plugin::<LabelSelectionState>()
            .lock()
            .has_selection();
        context.minimap_rect = self.captured_minimap.map(|d| d.panel).or(self.minimap_rect);
        context
    }

    fn context<T: GraphCommandTarget + ?Sized>(
        &self,
        frame: &Dispatch<'_, '_, T>,
        pos: Pos2,
    ) -> InputContext {
        let mut context = self.context_at_focus(frame);
        let (interactive, text) = self.widgets.hit(&frame.response.ctx, pos);
        context.over_interactive_child = interactive;
        context.over_selectable_text = text;
        context
    }
}

struct Dispatch<'a, 'b, T: ?Sized> {
    engine: &'a mut CanvasEngine,
    target: &'a mut T,
    callbacks: &'a mut FlowCanvasCallbacks<'b, T>,
    response: &'a Response,
    projection: Projection,
    effects: FrameInputEffects,
}

impl<T: GraphCommandTarget + ?Sized> Dispatch<'_, '_, T> {
    fn occluded(&self, pos: jellyflow::ViewPoint) -> bool {
        self.engine
            .occluders()
            .iter()
            .any(|rect| rect.contains_point(pos))
    }

    fn contains(&self, pos: Pos2) -> bool {
        self.inside_layer(pos) && !self.occluded(self.projection.local(pos))
    }

    fn inside_layer(&self, pos: Pos2) -> bool {
        self.response.enabled()
            && self.response.interact_rect.contains(pos)
            && self
                .response
                .ctx
                .layer_id_at(pos)
                .is_none_or(|layer| layer == self.response.layer_id)
    }

    fn sample(&self, pos: Pos2, button: PointerButton, mods: ModifiersState) -> PointerSample {
        PointerSample::new(
            self.projection.local(pos),
            button,
            mods,
            self.projection.size(),
            self.effects.now,
            0,
        )
    }

    fn send(&mut self, input: CanvasInput, context: InputContext) -> bool {
        let debounce = matches!(input, CanvasInput::Wheel(_) | CanvasInput::Pinch(_));
        let effects =
            self.engine
                .dispatch_with_hook(self.target, input, context, |source, event, batch| {
                    if let CanvasEvent::DropRequested {
                        preview,
                        drag_roots,
                        external_payload_id: None,
                        ..
                    } = event
                        && let DropIntent::SpliceEdge { edge, .. } = preview.intent
                        && let [node] = drag_roots.as_slice()
                        && let Some(resolver) = self.callbacks.edge_splice.as_mut()
                    {
                        let (in_anchor, out_anchor) =
                            resolver(source, edge, *node).ok_or_else(|| {
                                CommitError::Validation("No available ports for this splice".into())
                            })?;
                        batch.changes.push(GraphChange::SpliceNodeOntoEdge {
                            edge,
                            node: *node,
                            in_anchor,
                            out_anchor,
                            allow_replace_existing: false,
                        });
                    }
                    if let Some(hook) = self.callbacks.before_drop.as_mut() {
                        hook(source, event, batch)?;
                    }
                    Ok(())
                });
        let consumed = effects.consumed;
        self.collect_with_debounce(effects, debounce);
        consumed
    }

    fn collect_with_debounce(&mut self, effects: jellyflow::CanvasEffects, debounce: bool) {
        let ctx = &self.response.ctx;
        if effects.focus == FocusEffect::RequestCanvas {
            self.response.request_focus();
        }
        match effects.capture {
            PointerCaptureEffect::Capture(_) => ctx.set_dragged_id(self.response.id),
            PointerCaptureEffect::Release if ctx.is_being_dragged(self.response.id) => {
                ctx.stop_dragging()
            }
            _ => {}
        }
        if effects.clear_text_selection || effects.suppress_text_selection {
            ctx.plugin::<LabelSelectionState>().lock().clear_selection();
        }
        if debounce
            && effects
                .events
                .iter()
                .any(|event| matches!(event, CanvasEvent::ViewportChanged { .. }))
        {
            self.effects.viewport_debounced = true;
        }
        self.effects.suppress_text |= effects.suppress_text_selection;
        self.effects.cursor = Some(effects.cursor);
        self.effects.changed |= matches!(effects.apply_outcome, Some(ApplyOutcome::Applied(_)));
        self.effects.events.extend(effects.events);
    }

    fn rejected(&self) -> bool {
        self.effects
            .events
            .iter()
            .any(|event| matches!(event, CanvasEvent::MutationRejected(_)))
    }
}
