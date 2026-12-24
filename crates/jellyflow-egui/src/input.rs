mod clipboard;
pub(crate) use clipboard::mark_graph_copy;

use egui::{
    Context, CursorIcon, Event, EventFilter, Id, Key, Modifiers, MouseWheelSource, MouseWheelUnit,
    PointerButton as EguiButton, Pos2, Rect, Response, TouchPhase,
    text_selection::LabelSelectionState,
};
use jellyflow::{
    CanvasEngine, CanvasEvent, CanvasInput, CanvasPoint, ClipboardShortcutAction, CommitError,
    CursorHint, CustomPointerPhase, DocumentKey, DropCommitOutcome, DropIntent, ExternalDragInput,
    ExternalDragSession, FocusEffect, GesturePhase, GraphCommandTarget, HostShortcut, InputContext,
    KeyBinding, KeySample, LogicalKey, ModifiersState, PinchSample, PointerButton,
    PointerCaptureEffect, PointerSample, ToolMode, ViewDelta, ViewportTransform, WheelSample,
    WheelSource, resolve_clipboard_shortcut,
};

use crate::{ExternalDragPayload, FlowCanvasCallbacks, paint::Projection};

use self::clipboard::{PasteAction, PasteCheck, is_key_paste, paste_actions};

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
        CursorHint::Text => CursorIcon::Text,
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

/// Converts a supported native key or clipboard event into a core key sample.
pub fn key_sample_from_event(event: &Event) -> Option<KeySample> {
    let command = ModifiersState::new(false, false, false, false, true);
    let (key, pressed, repeat, mods) = match *event {
        Event::Key {
            key,
            pressed,
            repeat,
            modifiers: mods,
            ..
        } => (key, pressed, repeat, modifiers(mods)),
        Event::Cut => (Key::X, true, false, command),
        Event::Copy => (Key::C, true, false, command),
        Event::Paste(_) | Event::PasteImage(_) => (Key::V, true, false, command),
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
        Key::OpenBracket => LogicalKey::Char('['),
        Key::CloseBracket => LogicalKey::Char(']'),
        Key::A => LogicalKey::Char('a'),
        Key::B => LogicalKey::Char('b'),
        Key::C => LogicalKey::Char('c'),
        Key::D => LogicalKey::Char('d'),
        Key::E => LogicalKey::Char('e'),
        Key::F => LogicalKey::Char('f'),
        Key::G => LogicalKey::Char('g'),
        Key::H => LogicalKey::Char('h'),
        Key::I => LogicalKey::Char('i'),
        Key::J => LogicalKey::Char('j'),
        Key::K => LogicalKey::Char('k'),
        Key::L => LogicalKey::Char('l'),
        Key::M => LogicalKey::Char('m'),
        Key::N => LogicalKey::Char('n'),
        Key::O => LogicalKey::Char('o'),
        Key::P => LogicalKey::Char('p'),
        Key::Q => LogicalKey::Char('q'),
        Key::R => LogicalKey::Char('r'),
        Key::S => LogicalKey::Char('s'),
        Key::T => LogicalKey::Char('t'),
        Key::U => LogicalKey::Char('u'),
        Key::V => LogicalKey::Char('v'),
        Key::W => LogicalKey::Char('w'),
        Key::X => LogicalKey::Char('x'),
        Key::Y => LogicalKey::Char('y'),
        Key::Z => LogicalKey::Char('z'),
        Key::Num1 => LogicalKey::Char('1'),
        Key::Num2 => LogicalKey::Char('2'),
        Key::Num3 => LogicalKey::Char('3'),
        Key::Num4 => LogicalKey::Char('4'),
        Key::Num5 => LogicalKey::Char('5'),
        Key::Num6 => LogicalKey::Char('6'),
        Key::Num7 => LogicalKey::Char('7'),
        Key::Num8 => LogicalKey::Char('8'),
        Key::Num9 => LogicalKey::Char('9'),
        Key::Plus | Key::Equals => LogicalKey::Plus,
        Key::Minus => LogicalKey::Minus,
        Key::Num0 => LogicalKey::Zero,
        _ => return None,
    };
    Some(
        KeySample::new(key, mods)
            .with_pressed(pressed)
            .with_repeat(repeat),
    )
}

pub(crate) fn window_focused(input: &egui::RawInput) -> bool {
    // Some integrations send the blur event before updating the focus flag.
    input.focused
        && !input
            .events
            .iter()
            .any(|event| matches!(event, Event::WindowFocused(false)))
}

fn consume(ctx: &Context, event: &Event) {
    ctx.input_mut(|input| {
        if let Some(index) = input.events.iter().position(|next| next == event) {
            input.events.remove(index);
        }
    });
}

fn touch_pressure(events: &[Event], pos: Pos2) -> Option<f32> {
    events.iter().rev().find_map(|event| match *event {
        Event::Touch {
            pos: touch_pos,
            force: Some(force),
            ..
        } if force.is_finite() && force >= 0.0 && touch_pos.distance_sq(pos) <= 1.0 => Some(force),
        _ => None,
    })
}

#[derive(Clone, Copy)]
struct WidgetRegion {
    rect: Rect,
    id: Option<Id>,
    kind: WidgetKind,
}

#[derive(Clone, Copy)]
enum WidgetKind {
    Text(jellyflow::NodeId),
    Child,
    Region {
        allow_drag: bool,
        allow_wheel: bool,
        allow_pinch: bool,
    },
}

#[derive(Default)]
pub(crate) struct WidgetRegions(Vec<WidgetRegion>);

impl WidgetRegions {
    pub fn push(&mut self, rect: Rect, id: Option<Id>, text_node: Option<jellyflow::NodeId>) {
        if rect.is_positive() {
            self.0.push(WidgetRegion {
                rect,
                id,
                kind: text_node.map_or(WidgetKind::Child, WidgetKind::Text),
            });
        }
    }

    pub fn interactive_region(
        &mut self,
        rect: Rect,
        allow_drag: bool,
        allow_wheel: bool,
        allow_pinch: bool,
    ) {
        if rect.is_positive() {
            self.0.push(WidgetRegion {
                rect,
                id: None,
                kind: WidgetKind::Region {
                    allow_drag,
                    allow_wheel,
                    allow_pinch,
                },
            });
        }
    }

    pub fn extend_clipped(&mut self, other: Self, clip: Rect) {
        for mut region in other.0 {
            region.rect = region.rect.intersect(clip);
            if region.rect.is_positive() {
                self.0.push(region);
            }
        }
    }

    fn hit(
        &self,
        ctx: &Context,
        pos: Pos2,
        context: &mut InputContext,
    ) -> Option<jellyflow::NodeId> {
        ctx.interaction_snapshot(|snapshot| {
            let mut text = None;
            for region in &self.0 {
                if region.rect.contains(pos)
                    || region.id.is_some_and(|id| {
                        snapshot.clicked == Some(id)
                            || snapshot.dragged == Some(id)
                            || snapshot.drag_stopped == Some(id)
                            || snapshot.hovered.contains(&id)
                    })
                {
                    match region.kind {
                        WidgetKind::Text(node) => text = Some(node),
                        // Keep legacy child arbitration (including hand-tool and
                        // secondary presses) while reserving wheel input for egui.
                        WidgetKind::Child => {
                            context.over_interactive_child = true;
                            context.allow_wheel = false;
                        }
                        WidgetKind::Region {
                            allow_drag,
                            allow_wheel,
                            allow_pinch,
                        } => {
                            context.allow_drag &= allow_drag;
                            context.allow_wheel &= allow_wheel;
                            context.allow_pinch &= allow_pinch;
                        }
                    }
                }
            }
            context.over_interactive_child |= !context.allow_drag;
            text
        })
    }

    fn owns_selection_at(&self, ctx: &Context, pos: Pos2) -> bool {
        let key = selection_key(ctx);
        let owner = ctx.data(|data| data.get_temp::<Id>(key));
        self.0.iter().any(|region| {
            matches!(region.kind, WidgetKind::Text(_))
                && region.id == owner
                && region.rect.contains(pos)
        })
    }

    pub(crate) fn owns(&self, id: Id) -> bool {
        self.0.iter().any(|region| region.id == Some(id))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct CanvasOwner {
    widget: Id,
    document: DocumentKey,
}

fn touch_owner(
    ctx: &Context,
    canvas: CanvasOwner,
    any_touches: bool,
    can_claim: bool,
    release: bool,
) -> (Option<CanvasOwner>, bool) {
    let id = Id::unique(("jellyflow-touch-owner", ctx.viewport_id()));
    ctx.data_mut(|data| {
        let mut owner = data.get_temp::<CanvasOwner>(id);
        if release && owner == Some(canvas) {
            data.remove::<CanvasOwner>(id);
            owner = None;
        }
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

#[derive(Clone, Copy)]
struct WheelGesture {
    source: WheelSource,
    modifiers: ModifiersState,
    phase: GesturePhase,
}

impl WheelGesture {
    fn smoothed_sample(self, projection: Projection, pos: Pos2, delta: egui::Vec2) -> WheelSample {
        WheelSample::new(
            projection.local(pos),
            ViewDelta::new(delta.x, delta.y),
            self.modifiers,
            projection.size(),
        )
        .with_source(self.source)
        .with_phase(self.phase)
        .with_pre_smoothed(true)
    }

    fn from_event(event: &Event) -> Option<Self> {
        let Event::MouseWheel {
            unit,
            source,
            phase,
            modifiers: mods,
            ..
        } = *event
        else {
            return None;
        };
        let phase = match phase {
            TouchPhase::Start => GesturePhase::Start,
            TouchPhase::End | TouchPhase::Cancel => GesturePhase::End,
            TouchPhase::Move if source == MouseWheelSource::Momentum => GesturePhase::Momentum,
            TouchPhase::Move => GesturePhase::Update,
        };
        // egui reports touchscreens through Event::Touch, never as a wheel source.
        let source = match (unit, source) {
            (MouseWheelUnit::Line | MouseWheelUnit::Page, _) | (_, MouseWheelSource::Wheel) => {
                WheelSource::MouseWheel
            }
            (MouseWheelUnit::Point, _) => WheelSource::Precision,
        };
        Some(Self {
            source,
            modifiers: modifiers(mods),
            phase,
        })
    }
}

#[derive(Default)]
pub(crate) struct NativeInput {
    widgets: WidgetRegions,
    pinch_center: Option<Pos2>,
    release_touch: bool,
    wheel: Option<WheelGesture>,
    wheel_start: Option<Pos2>,
    external: Option<ExternalDragPayload>,
    drag_session: ExternalDragSession<String>,
    pending_drag_cancel: Option<CanvasInput>,
    last_capture: Option<(PointerSample, ViewportTransform)>,
    custom_capture: bool,
    last_modifiers: Option<ModifiersState>,
    time: Option<f64>,
    had_focus: bool,
    edit_owner: Option<crate::ime::EditOwner>,
    copy_key: bool,
    cut_key: bool,
    paste_fence_dirty: bool,
    suppress_text: bool,
}

impl NativeInput {
    pub(crate) fn clear_timebase(&mut self) {
        self.time = None;
    }

    pub(crate) fn cancel_pending_paste(&mut self) {
        self.paste_fence_dirty = true;
    }

    pub(crate) fn owns_editor_focus(&self, ctx: &Context) -> bool {
        self.edit_owner
            .as_ref()
            .is_some_and(|owner| owner.focused(ctx))
    }

    pub(crate) fn claim_editor(&mut self, ctx: &Context, widget: Id) {
        crate::ime::EditOwner::claim(&mut self.edit_owner, ctx, widget);
    }

    pub(crate) fn reconcile_editor(&mut self, engine: &CanvasEngine) {
        if self.edit_owner.is_some() && engine.editing_node().is_none() {
            self.end_edit();
        }
    }

    pub(crate) fn end_edit(&mut self) {
        self.edit_owner = None;
        self.cancel_pending_paste();
        self.copy_key = false;
        self.cut_key = false;
    }
}

#[derive(Default)]
pub(crate) struct FrameInputEffects {
    pub paste_requests: Vec<jellyflow::PasteRequest>,
    pub paste_images: Vec<std::sync::Arc<egui::ColorImage>>,
    pub now: f64,
    pub focused: bool,
    pub keyboard_blocked: bool,
    pub events: Vec<CanvasEvent>,
    pub committed_receipts: Vec<jellyflow::ChangeReceipt>,
    pub drop_handled: bool,
    pub cursor: Option<CursorHint>,
    pub external_release: Option<(ExternalDragPayload, CanvasPoint)>,
    pub hover_pos: Option<Pos2>,
    pub suppress_text: bool,
    pub yields_cursor: bool,
}

// egui exposes selection presence but keeps the endpoint IDs private. Record
// the native widget that began selection, scoped to the current viewport.
fn selection_key(ctx: &Context) -> Id {
    Id::unique(("jellyflow-text-origin", ctx.viewport_id()))
}

// Match LabelSelectionState's end-of-pass cleanup, after every sibling had a
// chance to consume Escape. Its public has_selection() spans all viewports.
#[derive(Default)]
struct SelectionCleanup;

impl egui::Plugin for SelectionCleanup {
    fn debug_name(&self) -> &'static str {
        "Jellyflow text selection"
    }

    fn on_end_pass(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx();
        let key = selection_key(ctx);
        let (escape, pressed) =
            ctx.input(|i| (i.key_pressed(Key::Escape), i.pointer.any_pressed()));
        if escape || pressed {
            let pass = ctx.cumulative_pass_nr();
            ctx.data_mut(|data| {
                if escape || data.get_temp::<u64>(key.with("hover")) != Some(pass) {
                    data.remove::<Id>(key);
                }
            });
        }
    }
}

pub(crate) fn track_selection(response: &Response) {
    let ctx = &response.ctx;
    let key = selection_key(ctx);
    if response.hovered() && ctx.input(|i| i.pointer.any_pressed()) {
        let pass = ctx.cumulative_pass_nr();
        ctx.data_mut(|data| data.insert_temp(key.with("hover"), pass));
    }
    // A plain click is not a range, even if another viewport owns one.
    if response.dragged()
        || response.drag_stopped()
        || response.double_clicked()
        || response.triple_clicked()
        || (response.clicked()
            && ctx.input(|i| i.modifiers.shift)
            && ctx.plugin::<LabelSelectionState>().lock().has_selection())
    {
        ctx.plugin_or_default::<SelectionCleanup>();
        ctx.data_mut(|data| data.insert_temp(key, response.id));
    }
}

impl NativeInput {
    pub fn has_text_selection(&self, ctx: &Context) -> bool {
        let key = selection_key(ctx);
        let owner = ctx.data(|data| data.get_temp::<Id>(key));
        owner.is_some_and(|id| {
            self.widgets
                .0
                .iter()
                .any(|region| matches!(region.kind, WidgetKind::Text(_)) && region.id == Some(id))
        }) && ctx.plugin::<LabelSelectionState>().lock().has_selection()
    }

    pub fn begin_external_drag(&mut self, payload: ExternalDragPayload) {
        self.cancel_external_drag();
        self.external = Some(payload);
    }

    pub fn cancel_external_drag(&mut self) {
        self.external = None;
        if let Some(cancel) = self.drag_session.cancel() {
            self.pending_drag_cancel = Some(cancel);
        }
    }

    /// Core already cancelled the gesture. A delayed cancel must not reach a new drag.
    pub fn reset_after_gesture_cancel(&mut self) {
        self.release_touch |= self.pinch_center.is_some();
        self.reset_camera_input();
        self.external = None;
        self.drag_session = ExternalDragSession::new();
        self.pending_drag_cancel = None;
        self.custom_capture = false;
        // Keep last_capture until handle can release the egui drag using its Response.
    }

    pub fn active_external_drag(&self) -> Option<&ExternalDragPayload> {
        self.external.as_ref()
    }

    pub fn reset_document(&mut self, response: &Response) {
        let key = selection_key(&response.ctx);
        response.ctx.data_mut(|data| {
            if data
                .get_temp::<Id>(key)
                .is_some_and(|id| self.widgets.owns(id))
            {
                data.remove::<Id>(key);
            }
        });
        self.widgets = WidgetRegions::default();
        self.reset_window(response);
    }

    fn reset_camera_input(&mut self) {
        self.pinch_center = None;
        self.wheel = None;
        self.wheel_start = None;
    }

    fn reset_window(&mut self, response: &Response) {
        self.reset_camera_input();
        self.had_focus = false;
        self.last_modifiers = None;
        self.time = None;
        self.reset_capture(response);
        self.copy_key = false;
        self.cut_key = false;
    }

    fn reset_capture(&mut self, response: &Response) {
        if response.ctx.is_being_dragged(response.id) {
            response.ctx.stop_dragging();
        }
        self.last_capture = None;
        self.custom_capture = false;
        self.suppress_text = false;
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
        key_resolver: Option<&crate::KeyResolver>,
    ) -> FrameInputEffects {
        let ctx = &response.ctx;
        engine.set_viewport_size(projection.size());
        let mut frame = Dispatch {
            composing: crate::ime_state(ctx).blocked,
            engine,
            target,
            callbacks,
            key_resolver,
            response,
            projection,
            effects: FrameInputEffects::default(),
        };
        let was_visual = frame.engine.wake_demand().needs_visual_frame();
        let (now, events, focused, hover_pos, pointer, mods, scroll, zoom, touch, any_touches) =
            ctx.input(|i| {
                (
                    i.time,
                    i.events.clone(),
                    window_focused(&i.raw),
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
        // Invalidate a previous origin once per press, including presses in
        // non-canvas labels. A sibling can already have registered this pass.
        if ctx.input(|i| i.pointer.primary_pressed() && !i.modifiers.shift) {
            let key = selection_key(ctx);
            let pass = ctx.cumulative_pass_nr();
            ctx.data_mut(|data| {
                if data.get_temp::<u64>(key) != Some(pass) {
                    data.remove::<Id>(key);
                    data.insert_temp(key, pass);
                }
            });
        }
        frame.effects.now = now;
        frame.effects.hover_pos = hover_pos.filter(|&pos| frame.inside_layer(pos));
        frame.effects.focused = focused;
        let canvas = CanvasOwner {
            widget: response.id,
            document: frame.target.document_key(),
        };
        let keyboard_blocked = frame.keyboard_blocked();
        frame.effects.keyboard_blocked = keyboard_blocked;
        if keyboard_blocked {
            self.copy_key = false;
            self.cut_key = false;
        }
        let cancel_pending_paste = std::mem::take(&mut self.paste_fence_dirty);
        let paste = paste_actions(
            ctx,
            &events,
            PasteCheck {
                canvas,
                engine: frame.engine,
                key_resolver: frame.key_resolver,
                window_focused: frame.effects.focused,
                keyboard_blocked,
                cancel_pending: cancel_pending_paste,
            },
        );
        let release_touch = std::mem::take(&mut self.release_touch);
        if !frame.effects.focused {
            touch_owner(ctx, canvas, any_touches, false, release_touch);
            frame.send(CanvasInput::WindowBlur, InputContext::default());
            frame.send(CanvasInput::PointerLeave, InputContext::default());
            self.reset_window(response);
            self.external = None;
            self.pending_drag_cancel = None;
            frame.send_drag_cleanup(self.drag_session.end());
            response.surrender_focus();
            frame.effects.hover_pos = None;
            return frame.effects;
        }
        // egui can drop focus on Escape before a newly focused canvas has
        // installed its event filter. Route that key to the previous owner.
        if !keyboard_blocked
            && frame.engine.tool_mode() != ToolMode::Passthrough
            && events.iter().any(|e| {
                matches!(
                    e,
                    Event::Key {
                        key: Key::Escape,
                        pressed: true,
                        ..
                    }
                )
            })
            && ctx.memory(|m| m.focused().is_none() && m.had_focus_last_frame(response.id))
        {
            response.request_focus();
        }
        // A native child can cover a canvas-owned click and cause egui to
        // surrender focus on release. Never displace a newly focused editor.
        if self.had_focus
            && !keyboard_blocked
            && frame.engine.editing_node().is_none()
            && frame.engine.captured_button() == Some(PointerButton::Left)
            && ctx.memory(|memory| memory.focused().is_none())
            && events.iter().any(|event| {
                matches!(event, Event::PointerButton {
                button: EguiButton::Primary, pressed: false, pos, ..
            } if frame.contains(*pos))
            })
        {
            response.request_focus();
        }
        // Transferring focus to the mounted inline editor stays within this canvas.
        let editing = frame.engine.editing_node().is_some() && self.owns_editor_focus(ctx);
        if self.had_focus && !response.has_focus() && !editing {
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
            let escape = frame.owns_keyboard()
                && events.iter().any(|event| {
                    matches!(
                        event,
                        Event::Key {
                            key: Key::Escape,
                            pressed: true,
                            ..
                        }
                    )
                });
            if touch_canceled || !(still_held || native_release || escape) {
                frame.send(CanvasInput::PointerCancel, InputContext::default());
                self.reset_capture(response);
            }
        } else if self.last_capture.is_some() {
            self.reset_capture(response);
        }
        if self.external.is_some() && self.custom_capture {
            frame.send(CanvasInput::PointerCancel, InputContext::default());
            self.reset_capture(response);
        }
        frame.send_drag_cleanup(self.pending_drag_cancel.take());
        frame.send_drag_cleanup(self.drag_session.sync_document(canvas.document));

        let fresh_touch = events.iter().any(|event| {
            matches!(
                event,
                Event::Touch {
                    phase: TouchPhase::Start,
                    ..
                }
            )
        });
        let can_claim_touch = fresh_touch
            && !touch_canceled
            && frame.engine.tool_mode() != ToolMode::Passthrough
            && touch.is_some_and(|touch| {
                frame.engine.captured_button().is_some() || frame.inside_layer(touch.start_pos)
            });
        let (touch_owner, touch_claimed) =
            touch_owner(ctx, canvas, any_touches, can_claim_touch, release_touch);
        let mods_state = modifiers(mods);
        if self.last_modifiers != Some(mods_state) {
            self.last_modifiers = Some(mods_state);
            frame.send(
                CanvasInput::ModifiersChanged(mods_state),
                InputContext::default(),
            );
        }
        let owned_touch = touch.filter(|_| {
            !touch_canceled
                && touch_owner == Some(canvas)
                && frame.engine.tool_mode() != ToolMode::Passthrough
                // A replacement finger can land in the same batch as a lift,
                // leaving the original gesture timestamp unchanged.
                && (self.pinch_center.is_some() || fresh_touch)
        });
        if owned_touch.is_none()
            && let Some(pos) = self.pinch_center.take()
        {
            frame.pan_and_zoom(
                pos,
                egui::Vec2::ZERO,
                1.,
                GesturePhase::End,
                self.context(&frame, pos),
            );
        }
        if touch_canceled {
            frame.send(CanvasInput::PointerLeave, InputContext::default());
            if self.external.take().is_some() {
                frame.send_drag_cleanup(self.drag_session.cancel());
            }
            frame.effects.hover_pos = None;
        } else if let Some(touch) = owned_touch {
            if touch_claimed {
                self.reset_camera_input();
                frame.send(CanvasInput::PointerCancel, InputContext::default());
                self.reset_capture(response);
                if self.external.take().is_some() {
                    frame.send_drag_cleanup(self.drag_session.cancel());
                }
            }
            let starting = self.pinch_center.replace(touch.center_pos).is_none();
            let (anchor, phase) = if starting {
                (touch.start_pos, GesturePhase::Start)
            } else {
                (
                    touch.center_pos - touch.translation_delta,
                    GesturePhase::Update,
                )
            };
            let context = self.context(&frame, anchor);
            if touch_claimed && context.allow_pinch && frame.contains(touch.start_pos) {
                response.request_focus();
            }
            frame.pan_and_zoom(
                anchor,
                touch.translation_delta,
                touch.zoom_delta,
                phase,
                context,
            );
        } else if touch_owner.is_none() && touch.is_none() && self.external.is_some() {
            self.handle_external(&mut frame, &events, pointer, mods_state);
        } else if touch_owner.is_none() && touch.is_none() {
            self.handle_events(&mut frame, &events, &paste, pointer, mods_state);
            self.handle_wheel(&mut frame, &events, hover_pos, scroll, zoom);
        }
        self.had_focus = response.has_focus() || editing;
        if response.has_focus() {
            // Retain focus during local IME composition. The dispatch fence leaves the
            // keys available to the composer, including Escape.
            let filter = if !frame.engine.is_external_text_editing()
                && frame.engine.tool_mode() != ToolMode::Passthrough
            {
                EventFilter {
                    tab: frame.engine.profile().bindings.tab_navigation
                        != jellyflow::TabNavigationPolicy::Host,
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    escape: true,
                }
            } else {
                EventFilter::default()
            };
            ctx.memory_mut(|mem| mem.set_focus_lock_filter(response.id, filter));
        }
        // Elapsed idle time predates any motion started by this batch of events.
        if was_visual && frame.engine.wake_demand().needs_visual_frame() && dt > 0.0 {
            let validator =
                |from, to, kind| frame.target.validate_custom_connection(from, to, kind);
            let effects = if let Some(handler) = frame.callbacks.on_drag_preview.as_mut() {
                frame.engine.tick_with_handlers(
                    frame.target,
                    dt,
                    Some(&validator),
                    |source, view, preview, roots| handler(source, view, preview, roots),
                )
            } else {
                frame
                    .engine
                    .tick_with_handlers(frame.target, dt, Some(&validator), |_, _, _, _| None)
            };
            frame.collect_effects(effects);
        }
        frame.effects.suppress_text |= self.suppress_text;
        if frame.engine.captured_button().is_none() {
            self.reset_capture(response);
        }
        frame.effects
    }

    fn handle_wheel<T: GraphCommandTarget + ?Sized>(
        &mut self,
        frame: &mut Dispatch<'_, '_, T>,
        events: &[Event],
        hover_pos: Option<Pos2>,
        scroll: egui::Vec2,
        zoom: f32,
    ) {
        let ctx = &frame.response.ctx;
        let Some(pos) = hover_pos.or(self.wheel_start) else {
            return;
        };
        let mut context = self.context(frame, pos);
        context.over_occluder |= !frame.inside_layer(pos);
        frame.effects.yields_cursor = context.over_interactive_child;

        // A pass has one smoothed delta. Keep the last stream alive until it is delivered.
        let mut ending = false;
        for mut wheel in events.iter().filter_map(WheelGesture::from_event) {
            if ending {
                self.finish_wheel(frame, pos, context);
                ending = false;
            }
            if wheel.phase == GesturePhase::End {
                self.wheel.get_or_insert(wheel);
                ending = true;
                continue;
            }
            if wheel.phase == GesturePhase::Start {
                self.wheel_start = Some(pos);
                frame.wheel(pos, egui::Vec2::ZERO, wheel, context);
            } else if self.wheel_start.is_some()
                && let Some(active) = self.wheel
            {
                wheel.source = active.source;
            }
            self.wheel = Some(wheel);
        }
        self.apply_wheel_delta(frame, pos, context, events, scroll, zoom);
        if ending || !ctx.input(|i| i.is_scrolling()) {
            self.finish_wheel(frame, pos, context);
        }
    }

    fn finish_wheel<T: GraphCommandTarget + ?Sized>(
        &mut self,
        frame: &mut Dispatch<'_, '_, T>,
        pos: Pos2,
        context: InputContext,
    ) {
        if let Some(mut wheel) = self.wheel.take()
            && (self.wheel_start.take().is_some() || wheel.phase == GesturePhase::End)
        {
            wheel.phase = GesturePhase::End;
            frame.wheel(pos, egui::Vec2::ZERO, wheel, context);
        }
    }

    fn apply_wheel_delta<T: GraphCommandTarget + ?Sized>(
        &self,
        frame: &mut Dispatch<'_, '_, T>,
        pos: Pos2,
        context: InputContext,
        events: &[Event],
        scroll: egui::Vec2,
        zoom: f32,
    ) {
        let ctx = &frame.response.ctx;
        if self.wheel_start.is_none() && context.over_occluder {
            return;
        }
        let mut wheel = self.wheel.unwrap_or_else(|| WheelGesture {
            source: WheelSource::Unknown,
            modifiers: ctx.input(|i| modifiers(i.modifiers)),
            phase: GesturePhase::None,
        });
        // Move-only devices decide ownership per sample without ending the zoom detent.
        if self.wheel_start.is_none() {
            wheel.phase = GesturePhase::None;
        } else if wheel.phase == GesturePhase::Start {
            wheel.phase = GesturePhase::Update;
        }
        let consumed = if (zoom - 1.).abs() > 1e-4 {
            if self.wheel.is_some() && !events.iter().any(|e| matches!(e, Event::Zoom(_))) {
                // egui reports a modified wheel as exp(speed * smoothed_delta).
                // Recover the delta so the same wheel stream owns every phase.
                let speed = ctx.options(|options| options.input_options.scroll_zoom_speed);
                let delta = egui::vec2(0., zoom.ln() / speed);
                // egui latches the zoom modifier until the gesture ends.
                wheel.modifiers.control = true;
                wheel.modifiers.shift = false;
                frame.wheel(pos, delta, wheel, context)
            } else {
                // Native Zoom events have no wheel phases. Touch has its own lifecycle.
                frame.pan_and_zoom(pos - scroll, scroll, zoom, GesturePhase::None, context)
            }
        } else if scroll.length_sq() > 1e-4 {
            frame.wheel(pos, scroll, wheel, context)
        } else {
            return;
        };
        if consumed && scroll != egui::Vec2::ZERO {
            ctx.input_mut(|input| input.smooth_scroll_delta = egui::Vec2::ZERO);
        }
    }

    fn handle_events<T: GraphCommandTarget + ?Sized>(
        &mut self,
        frame: &mut Dispatch<'_, '_, T>,
        events: &[Event],
        paste: &[(usize, PasteAction)],
        pointer: Option<Pos2>,
        mods: ModifiersState,
    ) {
        let ctx = &frame.response.ctx;
        let has_key = |shortcut| {
            events.iter().any(|event| {
                matches!(event, Event::Key { .. })
                    && key_sample_from_event(event).and_then(|sample| frame.resolve_key(sample))
                        == Some(KeyBinding::Shortcut(shortcut))
            })
        };
        let has_copy_key = has_key(HostShortcut::Copy);
        let has_cut_key = has_key(HostShortcut::Cut);
        let mut paste = paste.iter().copied().peekable();
        let mut processed_hover = false;
        for (index, event) in events.iter().enumerate() {
            if paste.peek().is_some_and(|(next, _)| *next == index) {
                if let Some((_, action)) = paste.next()
                    && frame.owns_keyboard()
                {
                    match action {
                        PasteAction::Press => {
                            let selection = self.has_text_selection(ctx);
                            frame.paste(event, selection);
                        }
                        PasteAction::Echo
                            if frame.engine.editing_node().is_none()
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
                    let sample = frame.sample_with_pressure(
                        pos,
                        button,
                        modifiers(mods),
                        touch_pressure(events, pos),
                    );
                    let context = self.context(frame, pos);
                    if pressed
                        && frame.engine.captured_button().is_none()
                        && inside
                        && ctx
                            .dragged_id()
                            .is_none_or(|id| id == frame.response.id || self.widgets.owns(id))
                    {
                        // An existing label range takes precedence over Shift's
                        // additive card selection in SelectWhenSelected mode.
                        if button == PointerButton::Left
                            && mods.shift
                            && !mods.alt
                            && !mods.command
                            && !mods.ctrl
                            && !mods.mac_cmd
                            && !frame.engine.has_active_gesture()
                            && !frame
                                .engine
                                .profile()
                                .connection
                                .node_body_connect_modifier
                                .matches(sample.modifiers)
                            && context.has_text_selection
                            && context.over_selectable_text
                            && !context.over_interactive_child
                            && self.widgets.owns_selection_at(ctx, pos)
                            && frame.engine.profile().text
                                == jellyflow::TextDragPolicy::SelectWhenSelected
                            && frame.engine.tool_mode() == ToolMode::Select
                        {
                            frame.response.request_focus();
                            continue;
                        }
                        let first_event = frame.effects.events.len();
                        frame.send(CanvasInput::PointerDown(sample), context);
                        if frame.engine.captured_button().is_some() {
                            self.custom_capture =
                                frame.effects.events[first_event..].iter().any(|event| {
                                    matches!(event, CanvasEvent::CustomPointer(event)
                                    if event.phase == CustomPointerPhase::Down)
                                });
                            self.last_capture = Some((sample, frame.engine.viewport()));
                            self.suppress_text |= frame.effects.suppress_text;
                        }
                    } else if !pressed && frame.engine.captured_button() == Some(button) {
                        frame.send(CanvasInput::PointerUp(sample), context);
                        self.reset_capture(frame.response);
                    }
                }
                Event::PointerMoved(pos) => {
                    self.pointer_motion(frame, pos, mods, touch_pressure(events, pos));
                    processed_hover = true;
                }
                Event::PointerGone => {
                    frame.send(CanvasInput::PointerCancel, InputContext::default());
                    frame.send(CanvasInput::PointerLeave, InputContext::default());
                    self.reset_capture(frame.response);
                    processed_hover = true;
                }
                // Cancelled and unowned payloads must never fall through to
                // the core's key-only graph paste shortcut.
                Event::Paste(_) | Event::PasteImage(_) => {}
                Event::Key { pressed: false, .. } if frame.composing => {
                    self.handle_key(frame, event, false)
                }
                Event::Key { .. } if is_key_paste(event, frame.engine, frame.key_resolver) => {}
                _ if frame.response.has_focus() => {
                    let duplicate = match event {
                        Event::Copy => has_copy_key || self.copy_key,
                        Event::Cut => has_cut_key || self.cut_key,
                        _ => false,
                    };
                    self.handle_key(frame, event, duplicate);
                }
                _ => {}
            }
        }
        if let Some(pos) =
            pointer.filter(|_| frame.engine.captured_button().is_some() || !processed_hover)
        {
            self.pointer_motion(frame, pos, mods, touch_pressure(events, pos));
        }
    }

    fn lose_focus<T: GraphCommandTarget + ?Sized>(&mut self, frame: &mut Dispatch<'_, '_, T>) {
        self.reset_camera_input();
        frame.send(CanvasInput::FocusLost, InputContext::default());
        frame.send_drag_cleanup(self.drag_session.leave());
        self.reset_capture(frame.response);
        self.copy_key = false;
        self.cut_key = false;
        self.had_focus = false;
    }

    fn handle_key<T: GraphCommandTarget + ?Sized>(
        &mut self,
        frame: &mut Dispatch<'_, '_, T>,
        event: &Event,
        clipboard_echo: bool,
    ) {
        let Some(sample) =
            key_sample_from_event(event).map(|sample| sample.with_composing(frame.composing))
        else {
            return;
        };
        let bindings = frame.engine.profile().bindings;
        let copy = Some(KeyBinding::Shortcut(HostShortcut::Copy));
        let cut = Some(KeyBinding::Shortcut(HostShortcut::Cut));
        if !sample.pressed {
            let pressed_binding = frame.resolve_key(sample.with_pressed(true));
            if pressed_binding == copy || sample.key == LogicalKey::Char('c') {
                self.copy_key = false;
            }
            if pressed_binding == cut || sample.key == LogicalKey::Char('x') {
                self.cut_key = false;
            }
        }
        if !frame.owns_keyboard() {
            // Release a previously held space-pan without consuming the editor's event.
            if sample.composing && !sample.pressed {
                frame.send(CanvasInput::Key(sample), InputContext::default());
            }
            return;
        }
        let decision = frame.key_decision(sample);
        let binding = frame
            .engine
            .keymap_overrides()
            .resolve_with(bindings, sample, decision);
        let context = self.context_at_focus(frame);
        let ctx = &frame.response.ctx;
        let clipboard_action = resolve_clipboard_shortcut(
            binding,
            context.has_text_selection,
            frame.engine.is_text_editing(),
            frame.engine.tool_mode(),
        );
        if clipboard_action == ClipboardShortcutAction::NativeTextSelection {
            return;
        }
        let start = frame.effects.events.len();
        if clipboard_echo
            && !frame.engine.is_text_editing()
            && frame.engine.tool_mode() != ToolMode::Passthrough
        {
            consume(ctx, event);
        } else if frame.send_key(sample, context, decision) {
            if matches!(event, Event::Key { pressed: true, .. }) {
                self.copy_key |= clipboard_action == ClipboardShortcutAction::CanvasCopy;
                self.cut_key |= clipboard_action == ClipboardShortcutAction::CanvasCut;
            }
            if frame.effects.events[start..].contains(&CanvasEvent::ClipboardCopied) {
                mark_graph_copy(ctx, frame.target.document_key());
            }
            consume(ctx, event);
        } else if bindings.tab_navigation == jellyflow::TabNavigationPolicy::ExitAtBoundary
            && let Some(KeyBinding::Action(jellyflow::CanvasKeyAction::FocusNext { reverse })) =
                binding
            && !frame.engine.is_text_editing()
            && frame.engine.tool_mode() != ToolMode::Passthrough
        {
            ctx.memory_mut(|memory| {
                memory.move_focus(if reverse {
                    egui::FocusDirection::Previous
                } else {
                    egui::FocusDirection::Next
                })
            });
            consume(ctx, event);
        }
    }

    fn pointer_motion<T: GraphCommandTarget + ?Sized>(
        &mut self,
        frame: &mut Dispatch<'_, '_, T>,
        pos: Pos2,
        mods: ModifiersState,
        pressure: Option<f32>,
    ) {
        let button = frame.engine.captured_button();
        if button.is_none() && !frame.contains(pos) {
            frame.send(CanvasInput::PointerLeave, InputContext::default());
            return;
        }
        let sample =
            frame.sample_with_pressure(pos, button.unwrap_or(PointerButton::Left), mods, pressure);
        if button.is_some()
            && self.last_capture.is_some_and(|(last, viewport)| {
                last.view_pos == sample.view_pos
                    && last.modifiers == sample.modifiers
                    && last.viewport_size == sample.viewport_size
                    && last.pressure == sample.pressure
                    && viewport == frame.engine.viewport()
            })
        {
            return;
        }
        frame.send(CanvasInput::PointerMove(sample), self.context(frame, pos));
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
        let Some(payload) = self.external.take() else {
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
                // A palette drag can start outside the canvas's keyboard focus.
                Event::Key {
                    key: Key::Escape, ..
                } if frame.keyboard_blocked() => continue,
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
                    frame.send_drag_cleanup(self.drag_session.cancel());
                    return;
                }
                _ => {}
            }
        }
        let held = frame.response.ctx.input(|i| i.pointer.primary_down());
        let context = self.context_at_focus(frame);
        let pos = release.or_else(|| pointer.filter(|_| held).map(|pos| (pos, mods)));
        // Leave the core drag while over native chrome. Its widgets must remain
        // mounted until release, and a blocked release cannot fall back to a canvas drop.
        if let Some((pos, mods)) = pos.filter(|&(pos, _)| {
            frame.inside_layer(pos)
                && !frame.engine.hit_plan().is_some_and(|plan| {
                    matches!(
                        plan.pick_detail(
                            frame.engine.view(),
                            frame.target,
                            frame.projection.local(pos)
                        )
                        .part,
                        jellyflow::CanvasPart::Overlay(_)
                    )
                })
        }) {
            let sample = frame.sample(pos, PointerButton::Left, mods);
            let document = frame.target.document_key();
            if release.is_some() {
                for input in self
                    .drag_session
                    .drop_at(document, payload.id.clone(), sample)
                {
                    let dropping =
                        matches!(input, CanvasInput::ExternalDrag(ExternalDragInput::Drop(_)));
                    if !frame.send(input, context) {
                        break;
                    }
                    if dropping
                        && !frame.effects.drop_handled
                        && let Some(pos) = sample.view_pos.to_canvas_point(frame.engine.viewport())
                    {
                        frame.effects.external_release = Some((payload, pos));
                        break;
                    }
                }
                frame.send_drag_cleanup(self.drag_session.end());
                return;
            }
            for input in self
                .drag_session
                .hover(document, payload.id.clone(), sample)
            {
                frame.send(input, context);
            }
        } else if held && release.is_none() {
            frame.send_drag_cleanup(self.drag_session.leave());
        } else {
            frame.send_drag_cleanup(self.drag_session.end());
            return;
        }
        self.external = Some(payload);
    }

    fn context_at_focus<T: GraphCommandTarget + ?Sized>(
        &self,
        frame: &Dispatch<'_, '_, T>,
    ) -> InputContext {
        let mut context = InputContext::default();
        context.has_keyboard_focus = frame.response.has_focus();
        context.has_text_selection = self.has_text_selection(&frame.response.ctx);
        context
    }

    fn context<T: GraphCommandTarget + ?Sized>(
        &self,
        frame: &Dispatch<'_, '_, T>,
        pos: Pos2,
    ) -> InputContext {
        let mut context = self.context_at_focus(frame);
        context.over_occluder = frame.occluded(frame.projection.local(pos));
        let text = self.widgets.hit(&frame.response.ctx, pos, &mut context);
        // Only resolve z-order when a native widget also claims the point.
        if text.is_some() || context.over_interactive_child {
            let target = frame.engine.hit_plan().map(|plan| {
                plan.pick(
                    frame.engine.view(),
                    frame.target,
                    frame.projection.local(pos),
                )
            });
            if matches!(target, Some(jellyflow::HitTarget::OffscreenIndicator(_))) {
                return self.context_at_focus(frame);
            }
            context.over_selectable_text = text.is_some_and(
                |node| !matches!(target, Some(jellyflow::HitTarget::Node(top)) if top != node),
            );
        }
        context
    }
}

struct Dispatch<'a, 'b, T: ?Sized> {
    composing: bool,
    engine: &'a mut CanvasEngine,
    target: &'a mut T,
    callbacks: &'a mut FlowCanvasCallbacks<'b, T>,
    key_resolver: Option<&'a crate::KeyResolver>,
    response: &'a Response,
    projection: Projection,
    effects: FrameInputEffects,
}

impl<T: GraphCommandTarget + ?Sized> Dispatch<'_, '_, T> {
    fn key_decision(&self, sample: KeySample) -> jellyflow::KeyBindingOverride {
        if sample.composing {
            return jellyflow::KeyBindingOverride::Inherit;
        }
        self.key_resolver
            .map_or(jellyflow::KeyBindingOverride::Inherit, |resolver| {
                resolver(sample)
            })
    }

    fn resolve_key(&self, sample: KeySample) -> Option<KeyBinding> {
        self.engine.keymap_overrides().resolve_with(
            self.engine.profile().bindings,
            sample,
            self.key_decision(sample),
        )
    }

    fn send_key(
        &mut self,
        sample: KeySample,
        context: InputContext,
        decision: jellyflow::KeyBindingOverride,
    ) -> bool {
        let effects = self.engine.dispatch_with_key_resolver(
            self.target,
            CanvasInput::Key(sample),
            context,
            |_| decision,
        );
        let consumed = effects.consumed;
        self.collect_effects(effects);
        consumed
    }
    fn keyboard_blocked(&self) -> bool {
        self.composing || self.engine.is_external_text_editing()
    }

    fn owns_keyboard(&self) -> bool {
        self.response.has_focus() && !self.keyboard_blocked()
    }

    fn wheel(
        &mut self,
        pos: Pos2,
        delta: egui::Vec2,
        wheel: WheelGesture,
        context: InputContext,
    ) -> bool {
        let sample = wheel.smoothed_sample(self.projection, pos, delta);
        self.send(CanvasInput::Wheel(sample), context)
    }

    // Core scales around the previous center, then translates to the current one.
    fn pan_and_zoom(
        &mut self,
        anchor: Pos2,
        delta: egui::Vec2,
        zoom: f32,
        phase: GesturePhase,
        context: InputContext,
    ) -> bool {
        let sample = PinchSample::new(self.projection.local(anchor), zoom, self.projection.size())
            .with_pan_delta(ViewDelta::new(delta.x, delta.y))
            .with_phase(phase);
        self.send(CanvasInput::Pinch(sample), context)
    }

    fn send_drag_cleanup(&mut self, input: Option<CanvasInput>) {
        if let Some(input) = input {
            self.send(input, InputContext::default());
        }
    }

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
        self.sample_with_pressure(pos, button, mods, None)
    }

    fn sample_with_pressure(
        &self,
        pos: Pos2,
        button: PointerButton,
        mods: ModifiersState,
        pressure: Option<f32>,
    ) -> PointerSample {
        let mut sample = PointerSample::new(
            self.projection.local(pos),
            button,
            mods,
            self.projection.size(),
            self.effects.now,
            0,
        );
        sample.pressure = pressure;
        sample
    }

    // The gesture has already been resolved against the keyboard bindings and
    // focused document. The user may have released Command before releasing V.
    fn paste(&mut self, event: &Event, has_selection: bool) {
        if self.engine.is_text_editing() || self.engine.tool_mode() == ToolMode::Passthrough {
            return;
        }
        let image = matches!(event, Event::PasteImage(_));
        let text = match event {
            Event::Paste(text) if !text.is_empty() => Some(text),
            _ => None,
        };
        let owned = self.engine.profile().bindings.host_shortcut_policy
            != jellyflow::HostShortcutPolicy::EmitEvent
            && clipboard::owns_paste(&self.response.ctx, self.target.document_key(), event);
        let native_text = text;
        let text = text.filter(|_| !owned).cloned();
        let mut external = None;
        let mut effects =
            self.engine
                .handle_paste(self.target, text, image && !owned, |_, request| {
                    if request.text.is_some() || request.has_image {
                        external = Some(request);
                    }
                    jellyflow::PasteOutcome::Unhandled
                });
        if owned
            && !effects.consumed
            && effects.committed_receipts().next().is_none()
            && (image || native_text.is_some())
        {
            effects.merge(self.engine.handle_paste(
                self.target,
                native_text.cloned(),
                image,
                |_, request| {
                    external = Some(request);
                    jellyflow::PasteOutcome::Unhandled
                },
            ));
        }
        effects.clear_text_selection |=
            has_selection && effects.committed_receipts().next().is_some();
        if effects.consumed || external.is_some() {
            consume(&self.response.ctx, event);
        }
        if let Some(request) = external {
            if let Event::PasteImage(image) = event {
                self.effects.paste_images.push(image.clone());
            }
            self.effects.paste_requests.push(request);
        }
        self.collect_effects(effects);
    }

    fn send(&mut self, input: CanvasInput, context: InputContext) -> bool {
        let effects = self.engine.dispatch_with_handlers(
            self.target,
            input,
            context,
            |source, view, preview, roots| {
                let handler = self.callbacks.on_drag_preview.as_mut()?;
                handler(source, view, preview, roots)
            },
            |target, view, request| {
                if let Some(handler) = self.callbacks.on_drop_handler.as_mut() {
                    if self.callbacks.edge_splice.is_none()
                        || !matches!(request.preview.intent, DropIntent::SpliceEdge { .. })
                    {
                        return handler(target, view, request);
                    }
                    let outcome = handler(target, view, request.clone());
                    if !matches!(outcome, DropCommitOutcome::Unhandled) {
                        return outcome;
                    }
                }
                let (Some(resolve), DropIntent::SpliceEdge { edge, .. }, [node], None) = (
                    self.callbacks.edge_splice.as_mut(),
                    request.preview.intent,
                    request.drag_roots.as_slice(),
                    request.external_payload_id.as_ref(),
                ) else {
                    return DropCommitOutcome::Unhandled;
                };
                let Some((in_anchor, out_anchor)) = resolve(target, edge, *node) else {
                    return DropCommitOutcome::Rejected(CommitError::Validation(
                        "No available ports for this splice".into(),
                    ));
                };
                // commit_resolved_splice_drop calls resolve_splice_anchors against both outer
                // anchors after validating the stamp, then verifies the single atomic write.
                jellyflow::commit_resolved_splice_drop(
                    target,
                    request,
                    jellyflow::SpliceAnchorPolicy::ExplicitAnchors {
                        in_anchor,
                        out_anchor,
                    },
                    |_, _, _| true,
                )
            },
        );
        let consumed = effects.consumed;
        self.collect_effects(effects);
        consumed
    }

    fn collect_effects(&mut self, effects: jellyflow::CanvasEffects) {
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
        if effects.clear_text_selection {
            // Omit the native endpoint for one pass. egui then drops only this
            // viewport's range, whereas clear_selection() clears all viewports.
            self.effects.suppress_text = true;
            let key = selection_key(ctx);
            ctx.data_mut(|data| data.remove::<Id>(key));
        }
        self.effects.suppress_text |= effects.suppress_text_selection;
        self.effects.cursor = effects.cursor.or(self.effects.cursor);
        self.effects
            .committed_receipts
            .extend(effects.committed_receipts().cloned());
        self.effects.drop_handled |= effects.drop_handled;
        self.effects.events.extend(effects.events);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wheel_units_sources_and_momentum_reach_core_independently() {
        use MouseWheelSource::{Momentum, Trackpad, Unknown, Wheel};
        use MouseWheelUnit::{Line, Page, Point};
        let sample = |unit, source, phase| {
            WheelGesture::from_event(&Event::MouseWheel {
                unit,
                source,
                phase,
                delta: egui::Vec2::ZERO,
                modifiers: Modifiers::NONE,
            })
            .unwrap()
        };
        for (unit, source) in [(Line, Unknown), (Page, Unknown), (Point, Wheel)] {
            assert_eq!(
                sample(unit, source, TouchPhase::Move).source,
                WheelSource::MouseWheel
            );
        }
        for source in [Unknown, Trackpad, Momentum] {
            assert_eq!(
                sample(Point, source, TouchPhase::Move).source,
                WheelSource::Precision
            );
        }
        for (phase, expected) in [
            (TouchPhase::Start, GesturePhase::Start),
            (TouchPhase::Move, GesturePhase::Momentum),
            (TouchPhase::End, GesturePhase::End),
            (TouchPhase::Cancel, GesturePhase::End),
        ] {
            let gesture = sample(Point, Momentum, phase);
            assert_eq!(gesture.phase, expected);
            let projection = Projection {
                rect: Rect::from_min_size(Pos2::ZERO, egui::vec2(600., 400.)),
                viewport: ViewportTransform::default(),
            };
            let wheel = gesture.smoothed_sample(projection, Pos2::ZERO, egui::vec2(1.5, 2.));
            assert!(wheel.pre_smoothed);
            assert_eq!(wheel.delta_px, ViewDelta::new(1.5, 2.));
            assert_eq!(wheel.phase, expected);
        }
        assert_eq!(
            sample(Point, Trackpad, TouchPhase::Move).phase,
            GesturePhase::Update
        );
    }

    #[test]
    fn key_repeat_is_preserved_only_for_native_key_events() {
        let event = Event::Key {
            key: Key::ArrowDown,
            physical_key: None,
            pressed: true,
            repeat: true,
            modifiers: Modifiers::NONE,
        };
        assert!(key_sample_from_event(&event).unwrap().repeat);
        assert!(!key_sample_from_event(&Event::Copy).unwrap().repeat);
    }

    #[test]
    fn touch_pressure_rejects_negative_and_non_finite_forces() {
        let pos = egui::pos2(10.0, 20.0);
        let touch = |force| Event::Touch {
            device_id: egui::TouchDeviceId(1),
            id: egui::TouchId(1),
            phase: TouchPhase::Move,
            pos,
            force: Some(force),
        };
        for invalid in [-0.01, -1.0, f32::NEG_INFINITY, f32::INFINITY, f32::NAN] {
            assert_eq!(touch_pressure(&[touch(invalid)], pos), None);
        }
        assert_eq!(touch_pressure(&[touch(0.0)], pos), Some(0.0));
        assert_eq!(touch_pressure(&[touch(0.65)], pos), Some(0.65));
    }
}
