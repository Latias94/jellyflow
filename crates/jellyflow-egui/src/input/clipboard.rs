use egui::{Context, Event, Id, Key};
use jellyflow::{
    CanvasEngine, ClipboardOwnershipTracker, HostShortcut, KeyBinding, NativeClipboardState,
};

use super::{CanvasOwner, key_sample_from_event};

#[derive(Clone, Copy)]
pub(super) enum PasteAction {
    Press,
    Echo,
}

// A cancelled gesture still owns its release and any native payload in that
// batch. In particular, losing focus and then regaining it cannot revive it.
#[derive(Clone, Copy)]
struct Gesture {
    owner: Option<CanvasOwner>,
    delivered: bool,
    key: Option<Key>,
}

#[derive(Clone, Default)]
struct PasteScope {
    pass: Option<u64>,
    focus: Option<CanvasOwner>,
    gesture: Option<Gesture>,
    // Outer option records the Command chord, even if its owner was lost.
    command_owner: Option<Option<CanvasOwner>>,
    orphaned_release: bool,
    cancelled_payload: bool,
}

pub(super) fn is_key_paste(
    event: &Event,
    engine: &CanvasEngine,
    key_resolver: Option<&crate::KeyResolver>,
) -> bool {
    matches!(event, Event::Key { .. })
        && key_sample_from_event(event).and_then(|sample| {
            let pressed = sample.with_pressed(true).with_repeat(false);
            let decision = key_resolver
                .map_or(jellyflow::KeyBindingOverride::Inherit, |resolver| {
                    resolver(pressed)
                });
            engine
                .keymap_overrides()
                .resolve_with(engine.profile().bindings, pressed, decision)
        }) == Some(KeyBinding::Shortcut(HostShortcut::Paste))
}

fn is_os_paste_chord(event: &Event) -> bool {
    matches!(
        event,
        Event::Key {
            key: Key::V,
            modifiers,
            ..
        } if modifiers.command_only()
    )
}

impl PasteScope {
    fn set_focus(&mut self, focus: Option<CanvasOwner>) {
        if self.focus != focus {
            if let Some(gesture) = &mut self.gesture {
                // A real pending shortcut may still receive its native payload
                // after V-up. A plain V or an IME-owned key has no such debt.
                self.cancelled_payload |= gesture.owner.is_some() && !gesture.delivered;
                gesture.owner = None;
            }
            if self.command_owner.is_some() {
                self.command_owner = Some(None);
            }
            self.focus = focus;
        }
    }

    fn observe(
        &mut self,
        events: &[Event],
        eligible: Option<CanvasOwner>,
        engine: &CanvasEngine,
        key_resolver: Option<&crate::KeyResolver>,
        mac: bool,
    ) -> Vec<Option<PasteAction>> {
        // Exact platform chords take precedence over portable secondary-only overrides.
        let native_paste = Event::Key {
            key: Key::V,
            pressed: true,
            repeat: false,
            physical_key: None,
            modifiers: egui::Modifiers {
                command: true,
                ctrl: !mac,
                mac_cmd: mac,
                ..Default::default()
            },
        };
        let stable_focus = eligible == self.focus;
        self.set_focus(eligible);
        let mut gesture_start = 0;
        let mut released = None;
        let mut delivered_here = false;
        let mut actions = Vec::with_capacity(events.len());
        for (index, event) in events.iter().enumerate() {
            let key_paste = is_key_paste(event, engine, key_resolver);
            // A native payload can replace V-down entirely. Only a released V
            // can still own that payload as part of the same gesture.
            let new_chord = matches!(event, Event::Key { key, pressed: true, repeat: false, .. } if key_paste || *key == Key::V);
            if let Some((key, _)) = released
                && (new_chord || (key != Key::V && is_payload(event)))
            {
                settle_paste(&events[gesture_start..index], &mut actions[gesture_start..]);
                gesture_start = index;
                released = None;
            }
            let matched = match event {
                Event::ModifiersChanged(mods) => {
                    if mods.command {
                        if self.command_owner.is_none() {
                            if self.gesture.is_some_and(|g| g.delivered) {
                                self.gesture = None;
                            }
                            if self.gesture.is_none() {
                                self.cancelled_payload = false;
                            }
                        }
                        self.command_owner.get_or_insert(eligible);
                    } else {
                        self.command_owner = None;
                    }
                    None
                }
                Event::Key {
                    key: Key::V,
                    pressed: true,
                    repeat,
                    ..
                } if !key_paste || is_os_paste_chord(event) => {
                    if !repeat {
                        self.orphaned_release = false;
                        self.cancelled_payload = false;
                        released = None;
                        if !(delivered_here
                            || self.command_owner.is_some()
                                && self.gesture.is_some_and(|g| g.delivered))
                        {
                            self.gesture = Some(Gesture {
                                owner: eligible.filter(|_| key_paste),
                                delivered: false,
                                key: Some(Key::V),
                            });
                        }
                    }
                    Some((self.gesture.and_then(|g| g.owner), PasteAction::Echo))
                }
                Event::Key {
                    key,
                    pressed: true,
                    repeat,
                    ..
                } if key_paste => {
                    let action = if !repeat {
                        self.orphaned_release = false;
                        self.cancelled_payload = false;
                        released = None;
                        delivered_here = true;
                        self.gesture = Some(Gesture {
                            owner: eligible,
                            delivered: true,
                            key: Some(*key),
                        });
                        PasteAction::Press
                    } else {
                        PasteAction::Echo
                    };
                    Some((self.gesture.and_then(|g| g.owner), action))
                }
                Event::Key {
                    key: Key::V,
                    pressed: false,
                    ..
                } => {
                    let chord = self
                        .command_owner
                        .as_mut()
                        .map(|o| std::mem::replace(o, eligible));
                    let orphan = std::mem::take(&mut self.orphaned_release);
                    // egui-winit omits V-down for an empty system clipboard; keep this
                    // missing-keydown workaround strictly scoped to the OS Cmd+V chord.
                    let gesture = self
                        .gesture
                        .take_if(|g| g.key.is_none() || g.key == Some(Key::V))
                        .unwrap_or_else(|| Gesture {
                            owner: chord.unwrap_or(eligible.filter(|_| stable_focus)).filter(
                                |_| {
                                    cfg!(not(target_arch = "wasm32"))
                                        && !orphan
                                        && key_paste
                                        && is_os_paste_chord(event)
                                },
                            ),
                            delivered: false,
                            key: Some(Key::V),
                        });
                    delivered_here = false;
                    released = Some((Key::V, gesture.owner));
                    let action = if gesture.delivered {
                        PasteAction::Echo
                    } else {
                        PasteAction::Press
                    };
                    Some((gesture.owner, action))
                }
                Event::Key {
                    key,
                    pressed: false,
                    ..
                } if key_paste || self.gesture.is_some_and(|g| g.key == Some(*key)) => {
                    let gesture =
                        self.gesture
                            .take_if(|g| g.key == Some(*key))
                            .unwrap_or(Gesture {
                                owner: None,
                                delivered: true,
                                key: Some(*key),
                            });
                    delivered_here = false;
                    released = Some((*key, gesture.owner));
                    Some((gesture.owner, PasteAction::Echo))
                }
                Event::Paste(_) | Event::PasteImage(_) => {
                    let owner = if let Some((_, owner)) = released {
                        self.cancelled_payload = false;
                        owner
                    } else if self.gesture.is_none() && std::mem::take(&mut self.cancelled_payload)
                    {
                        released = Some((Key::V, None));
                        None
                    } else {
                        let owner = match self.gesture {
                            Some(g)
                                if !g.delivered
                                    || delivered_here
                                    || self.command_owner.is_some() =>
                            {
                                g.owner
                            }
                            // Native integrations may replace Cmd/Ctrl+V down with just the payload.
                            _ => self
                                .command_owner
                                .unwrap_or(eligible)
                                .filter(|_| is_key_paste(&native_paste, engine, key_resolver)),
                        };
                        self.cancelled_payload = false;
                        self.gesture = Some(Gesture {
                            owner,
                            delivered: true,
                            key: None,
                        });
                        delivered_here = true;
                        owner
                    };
                    Some((owner, PasteAction::Press))
                }
                _ => None,
            };
            actions.push(matched.and_then(|(owner, action)| {
                (owner.is_some() && owner == eligible).then_some(action)
            }));
        }
        settle_paste(&events[gesture_start..], &mut actions[gesture_start..]);
        actions
    }
}

// Prefer the native payload over its keyboard fallback, and real content over
// an empty clipboard notification. Keep independent text and image payloads.
fn settle_paste(events: &[Event], actions: &mut [Option<PasteAction>]) {
    if !events.iter().any(is_payload) {
        return;
    }
    let has_external = events.iter().any(|event| {
        matches!(event, Event::PasteImage(_))
            || matches!(event, Event::Paste(text) if !text.is_empty())
    });
    for (event, action) in events.iter().zip(actions) {
        if action.is_some()
            && (matches!(event, Event::Key { .. })
                || has_external && matches!(event, Event::Paste(s) if s.is_empty()))
        {
            *action = Some(PasteAction::Echo);
        }
    }
}

fn is_payload(event: &Event) -> bool {
    matches!(event, Event::Paste(_) | Event::PasteImage(_))
}

pub(super) struct PasteCheck<'a> {
    pub canvas: CanvasOwner,
    pub engine: &'a CanvasEngine,
    pub key_resolver: Option<&'a crate::KeyResolver>,
    pub window_focused: bool,
    pub keyboard_blocked: bool,
    pub cancel_pending: bool,
}

pub(super) fn paste_actions(
    ctx: &Context,
    events: &[Event],
    check: PasteCheck<'_>,
) -> Vec<(usize, PasteAction)> {
    let PasteCheck {
        canvas,
        engine,
        key_resolver,
        window_focused,
        keyboard_blocked,
        cancel_pending,
    } = check;
    let id = Id::unique(("jellyflow-paste", ctx.viewport_id()));
    let pass = ctx.cumulative_pass_nr();
    let widget = ctx.memory(|m| m.focused());
    let mut scope = ctx
        .data(|data| data.get_temp::<PasteScope>(id))
        .unwrap_or_default();
    if !window_focused {
        scope.orphaned_release |= scope.gesture.take().is_some();
        scope.command_owner = None;
        scope.cancelled_payload = false;
        scope.focus = None;
        ctx.data_mut(|data| data.insert_temp(id, scope));
        return Vec::new();
    }
    // Only the focused canvas knows its document, bindings and keyboard ownership.
    if widget.is_some_and(|id| id != canvas.widget) {
        if scope
            .focus
            .is_some_and(|owner| owner.widget == canvas.widget)
        {
            scope.set_focus(None);
            ctx.data_mut(|data| data.insert_temp(id, scope));
        }
        return Vec::new();
    }
    if scope.pass == Some(pass) {
        return Vec::new();
    }
    scope.pass = Some(pass);
    if cancel_pending
        && scope
            .focus
            .is_some_and(|owner| owner.widget == canvas.widget)
    {
        scope.set_focus(None);
    }
    // Observe consumed releases, but never invoke a host resolver under the context lock.
    let raw: Vec<_> = ctx.input(|input| {
        input
            .raw
            .events
            .iter()
            .filter(|event| {
                matches!(event, Event::Key { .. } | Event::ModifiersChanged(_)) || is_payload(event)
            })
            .cloned()
            .collect()
    });
    let actions = {
        let eligible = widget.filter(|_| !keyboard_blocked).map(|_| canvas);
        let actions = scope.observe(&raw, eligible, engine, key_resolver, ctx.os().is_mac());
        let mut cursor = 0;
        raw.iter()
            .zip(actions)
            .filter_map(|(raw_event, action)| {
                let action = action?;
                let offset = events[cursor..]
                    .iter()
                    .position(|available| available == raw_event)?;
                let index = cursor + offset;
                cursor = index + 1;
                Some((index, action))
            })
            .collect()
    };
    ctx.data_mut(|data| data.insert_temp(id, scope));
    actions
}

// Only a fingerprint of native content is retained. A local copy (including
// an editor copy) or a changed native payload supersedes older graph copies.
#[derive(Default)]
struct ClipboardObserver;

impl egui::Plugin for ClipboardObserver {
    fn debug_name(&self) -> &'static str {
        "Jellyflow clipboard"
    }

    fn output_hook(&mut self, ctx: &Context, output: &mut egui::FullOutput) {
        for command in &output.platform_output.commands {
            let content = match command {
                egui::OutputCommand::CopyText(text) => egui::util::hash(("text", text)),
                egui::OutputCommand::CopyImage(image) => image_fingerprint(image),
                _ => continue,
            };
            ctx.data_mut(|data| {
                data.get_temp_mut_or_default::<ClipboardOwnershipTracker>(Id::NULL)
                    .native_changed(NativeClipboardState::Fingerprint(content))
            });
        }
    }
}

pub(crate) fn mark_graph_copy(ctx: &Context, document: jellyflow::DocumentKey) {
    ctx.plugin_or_default::<ClipboardObserver>();
    ctx.data_mut(|data| {
        data.get_temp_mut_or_default::<ClipboardOwnershipTracker>(Id::NULL)
            .mark_graph_copy(document);
    });
}

fn image_fingerprint(image: &egui::ColorImage) -> u64 {
    egui::util::hash(("image", image.resolution(), image.pixels()))
}

pub(super) fn owns_paste(ctx: &Context, document: jellyflow::DocumentKey, event: &Event) -> bool {
    let content = match event {
        Event::Paste(text) if !text.is_empty() => Some(egui::util::hash(("text", text))),
        Event::PasteImage(image) => Some(image_fingerprint(image)),
        _ => None,
    };
    ctx.data_mut(|data| {
        let tracker = data.get_temp_mut_or_default::<ClipboardOwnershipTracker>(Id::NULL);
        if let Some(content) = content {
            tracker.observe_native(NativeClipboardState::Fingerprint(content));
        }
        tracker.ownership(document).is_some()
    })
}
