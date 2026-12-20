use egui::{Context, Event, Id, Key};
use jellyflow::{GraphId, HostShortcut, InputBindings, KeyBinding};

use super::{CanvasOwner, key_sample};

#[derive(Clone, Copy)]
pub(super) enum PasteAction {
    Press(Option<CanvasOwner>),
    Echo(Option<CanvasOwner>),
}

#[derive(Clone, Copy)]
enum PasteGesture {
    Key(Option<CanvasOwner>),
    Clipboard {
        owner: Option<CanvasOwner>,
        pass: u64,
        via_command: bool,
    },
}

impl PasteGesture {
    fn owner(self) -> Option<CanvasOwner> {
        match self {
            Self::Key(owner) | Self::Clipboard { owner, .. } => owner,
        }
    }
}

#[derive(Clone, Default)]
struct PasteScope {
    pass: Option<u64>,
    gesture: Option<PasteGesture>,
    orphaned_release: bool,
    // The outer option tracks the modifier chord. Its owner is absent for native widgets.
    command_owner: Option<Option<CanvasOwner>>,
    actions: Vec<Option<PasteAction>>,
}

impl PasteScope {
    fn observe(
        &mut self,
        pass: u64,
        events: &[Event],
        focus: Option<CanvasOwner>,
        stable_focus: bool,
        window_focused: bool,
        bindings: InputBindings,
    ) {
        self.pass = Some(pass);
        self.actions.clear();
        if !window_focused {
            self.command_owner = None;
            self.orphaned_release |= self.gesture.take().is_some();
            for event in events.iter().filter(|event| is_paste_event(event)) {
                if let Event::Key { pressed, .. } = event {
                    self.orphaned_release = *pressed;
                }
                self.actions.push(None);
            }
            return;
        }
        // Some backends report V-up before delivering the native clipboard in
        // the same pass. Never fall back to graph data ahead of that content.
        let has_external = events.iter().any(|event| {
            matches!(event, Event::PasteImage(_))
                || matches!(event, Event::Paste(text) if !text.is_empty())
        });
        let mut native_pending = events
            .iter()
            .filter(|e| matches!(e, Event::Paste(_) | Event::PasteImage(_)))
            .count();
        for event in events {
            let key_paste = || {
                key_sample(event).and_then(|sample| bindings.resolve(sample.with_pressed(true)))
                    == Some(KeyBinding::Shortcut(HostShortcut::Paste))
            };
            let action = match event {
                Event::ModifiersChanged(mods) if mods.command => {
                    if self.command_owner.is_none()
                        && matches!(
                            self.gesture,
                            Some(PasteGesture::Clipboard {
                                via_command: false,
                                ..
                            })
                        )
                    {
                        self.gesture = None;
                    }
                    self.command_owner.get_or_insert(focus);
                    continue;
                }
                Event::ModifiersChanged(_) => {
                    self.command_owner = None;
                    continue;
                }
                Event::Key {
                    key: Key::V,
                    pressed: false,
                    ..
                } => {
                    let gesture = self.gesture.take();
                    let orphan = std::mem::take(&mut self.orphaned_release);
                    let owner = if let Some(owner) = &mut self.command_owner {
                        // A release bounds the next V press even if Command is still held.
                        std::mem::replace(owner, focus)
                    } else {
                        focus.filter(|_| stable_focus)
                    };
                    // winit can omit the key-down entirely when the OS clipboard is empty.
                    let owner = match gesture {
                        Some(PasteGesture::Key(owner)) => owner,
                        None if cfg!(not(target_arch = "wasm32")) && !orphan && key_paste() => {
                            owner
                        }
                        _ => None,
                    };
                    if native_pending > 0 {
                        Some(PasteAction::Echo(owner))
                    } else {
                        Some(PasteAction::Press(owner))
                    }
                }
                Event::Key {
                    key: Key::V,
                    pressed: true,
                    repeat,
                    ..
                } => {
                    if !repeat {
                        self.orphaned_release = false;
                    }
                    if !key_paste() {
                        if !repeat && self.gesture.is_none() {
                            self.gesture = Some(PasteGesture::Key(None));
                        }
                        None
                    } else if *repeat {
                        Some(PasteAction::Echo(
                            self.gesture.and_then(PasteGesture::owner),
                        ))
                    } else if let Some(PasteGesture::Clipboard {
                        owner,
                        pass: seen,
                        via_command,
                    }) = self.gesture
                        && (seen == pass || via_command)
                    {
                        Some(PasteAction::Echo(owner))
                    } else {
                        // Native contents may follow on a later pass. Only fall back to
                        // the graph on release if no clipboard event arrived.
                        self.gesture = Some(PasteGesture::Key(focus));
                        Some(PasteAction::Echo(focus))
                    }
                }
                Event::Paste(_) | Event::PasteImage(_) => {
                    native_pending -= 1;
                    let owner = match self.gesture {
                        Some(PasteGesture::Key(owner)) => owner,
                        Some(PasteGesture::Clipboard {
                            owner,
                            via_command: true,
                            ..
                        }) if self.command_owner.is_some() => owner,
                        _ => focus,
                    };
                    self.gesture = Some(PasteGesture::Clipboard {
                        owner,
                        pass,
                        via_command: self.command_owner.is_some(),
                    });
                    if has_external && matches!(event, Event::Paste(text) if text.is_empty()) {
                        Some(PasteAction::Echo(owner))
                    } else {
                        Some(PasteAction::Press(owner))
                    }
                }
                _ => continue,
            };
            self.actions.push(action);
        }
    }
}

fn is_paste_event(event: &Event) -> bool {
    matches!(
        event,
        Event::Key { key: Key::V, .. } | Event::Paste(_) | Event::PasteImage(_)
    )
}

pub(super) fn paste_actions(
    ctx: &Context,
    canvas: CanvasOwner,
    events: &[Event],
    bindings: InputBindings,
    window_focused: bool,
) -> Vec<(usize, PasteAction)> {
    let scope_id = Id::unique(("jellyflow-paste", ctx.viewport_id()));
    let pass = ctx.cumulative_pass_nr();
    let (widget, had_focus) = ctx.memory(|memory| {
        let widget = memory.focused().filter(|_| window_focused);
        (
            widget,
            widget.is_some_and(|id| memory.had_focus_last_frame(id)),
        )
    });
    let (mut scope, focus, stable_focus) = ctx.data_mut(|data| {
        let previous =
            widget.and_then(|id| data.get_temp::<(GraphId, Option<u64>)>(scope_id.with(id)));
        let mut scope = data.get_temp::<PasteScope>(scope_id).unwrap_or_default();
        let cached = data.get_temp::<(GraphId, Option<u64>)>(scope_id.with(canvas.widget));
        if cached.is_some_and(|doc| doc != canvas.document) {
            if scope
                .gesture
                .and_then(PasteGesture::owner)
                .is_some_and(|owner| owner.widget == canvas.widget)
            {
                scope.gesture = None;
                scope.orphaned_release = true;
            }
            if scope
                .command_owner
                .flatten()
                .is_some_and(|owner| owner.widget == canvas.widget)
            {
                scope.command_owner = Some(None);
            }
        }
        data.insert_temp(scope_id.with(canvas.widget), canvas.document);
        let focus = widget.and_then(|widget| {
            let document = data.get_temp::<(GraphId, Option<u64>)>(scope_id.with(widget))?;
            Some(CanvasOwner { widget, document })
        });
        let stable_focus = had_focus && focus.is_some_and(|owner| Some(owner.document) == previous);
        (scope, focus, stable_focus)
    });
    let new_pass = scope.pass != Some(pass);
    let actions = ctx.input(|input| {
        let raw = &input.raw.events;
        if new_pass {
            // Native events remain visible here even if a sibling widget consumed them.
            scope.observe(pass, raw, focus, stable_focus, window_focused, bindings);
        }
        let mut available = events
            .iter()
            .enumerate()
            .filter(|(_, event)| is_paste_event(event))
            .peekable();
        raw.iter()
            .filter(|event| is_paste_event(event))
            .zip(&scope.actions)
            .filter_map(|(event, &action)| {
                let (index, _) = available.next_if(|(_, available)| *available == event)?;
                Some((index, action?))
            })
            .collect()
    });
    ctx.data_mut(|data| data.insert_temp(scope_id, scope));
    actions
}
