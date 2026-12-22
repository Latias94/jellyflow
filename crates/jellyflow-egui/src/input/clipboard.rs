use egui::{Context, Event, Id, Key};
use jellyflow::{HostShortcut, InputBindings, KeyBinding};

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
        bindings: InputBindings,
    ) -> Vec<Option<PasteAction>> {
        let stable_focus = eligible == self.focus;
        self.set_focus(eligible);
        let has_external = events.iter().any(|event| {
            matches!(event, Event::PasteImage(_))
                || matches!(event, Event::Paste(text) if !text.is_empty())
        });
        let mut pending = events.iter().filter(|event| is_payload(event)).count();
        let mut released = None;
        let mut delivered_here = false;
        let mut actions = Vec::new();
        for event in events {
            let key_paste = || {
                key_sample_from_event(event)
                    .and_then(|sample| bindings.resolve(sample.with_pressed(true)))
                    == Some(KeyBinding::Shortcut(HostShortcut::Paste))
            };
            let (owner, action) = match event {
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
                    continue;
                }
                Event::Key {
                    key: Key::V,
                    pressed: true,
                    repeat,
                    ..
                } => {
                    if !repeat {
                        self.orphaned_release = false;
                        self.cancelled_payload = false;
                        released = None;
                        if !(delivered_here
                            || self.command_owner.is_some()
                                && self.gesture.is_some_and(|g| g.delivered))
                        {
                            self.gesture = Some(Gesture {
                                owner: eligible.filter(|_| key_paste()),
                                delivered: false,
                            });
                        }
                    }
                    (self.gesture.and_then(|g| g.owner), PasteAction::Echo)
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
                    // egui-winit omits V-down for an empty system clipboard.
                    let gesture =
                        self.gesture.take().unwrap_or_else(|| Gesture {
                            owner: chord.unwrap_or(eligible.filter(|_| stable_focus)).filter(
                                |_| cfg!(not(target_arch = "wasm32")) && !orphan && key_paste(),
                            ),
                            delivered: false,
                        });
                    delivered_here = false;
                    released = Some(gesture.owner);
                    // Keep a cancelled owner's identity through the full batch.
                    // If the OS payload is delayed, discard it on arrival instead.
                    self.cancelled_payload &= pending == 0;
                    let action = if gesture.delivered || pending > 0 {
                        PasteAction::Echo
                    } else {
                        PasteAction::Press
                    };
                    (gesture.owner, action)
                }
                Event::Paste(_) | Event::PasteImage(_) => {
                    pending -= 1;
                    let owner = if let Some(owner) = released {
                        owner
                    } else if self.gesture.is_none() && std::mem::take(&mut self.cancelled_payload)
                    {
                        released = Some(None);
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
                            _ => self.command_owner.unwrap_or(eligible),
                        };
                        self.cancelled_payload = false;
                        self.gesture = Some(Gesture {
                            owner,
                            delivered: true,
                        });
                        delivered_here = true;
                        owner
                    };
                    let action = if has_external && matches!(event, Event::Paste(s) if s.is_empty())
                    {
                        PasteAction::Echo
                    } else {
                        PasteAction::Press
                    };
                    (owner, action)
                }
                _ => continue,
            };
            actions.push((owner.is_some() && owner == eligible).then_some(action));
        }
        actions
    }
}

fn is_payload(event: &Event) -> bool {
    matches!(event, Event::Paste(_) | Event::PasteImage(_))
}

fn is_paste_event(event: &Event) -> bool {
    matches!(event, Event::Key { key: Key::V, .. }) || is_payload(event)
}

pub(super) fn paste_actions(
    ctx: &Context,
    canvas: CanvasOwner,
    events: &[Event],
    bindings: InputBindings,
    window_focused: bool,
    keyboard_blocked: bool,
    cancel_pending: bool,
) -> Vec<(usize, PasteAction)> {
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
    let actions = ctx.input(|input| {
        // Observe raw releases even if another widget consumed them.
        let raw = &input.raw.events;
        let eligible = widget.filter(|_| !keyboard_blocked).map(|_| canvas);
        let actions = scope.observe(raw, eligible, bindings);
        let mut available = events
            .iter()
            .enumerate()
            .filter(|(_, event)| is_paste_event(event))
            .peekable();
        raw.iter()
            .filter(|event| is_paste_event(event))
            .zip(actions)
            .filter_map(|(event, action)| {
                let (index, _) = available.next_if(|(_, available)| *available == event)?;
                Some((index, action?))
            })
            .collect()
    });
    ctx.data_mut(|data| data.insert_temp(id, scope));
    actions
}

// Only a fingerprint of native content is retained. A local copy (including
// an editor copy) or a changed native payload supersedes older graph copies.
#[derive(Clone, Copy, Default)]
struct NativeClipboard {
    generation: u64,
    content: Option<u64>,
}

impl NativeClipboard {
    fn changed(&mut self, content: u64) {
        self.generation = self.generation.wrapping_add(1);
        self.content = Some(content);
    }
}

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
                data.get_temp_mut_or_default::<NativeClipboard>(Id::NULL)
                    .changed(content)
            });
        }
    }
}

fn graph_key(document: jellyflow::DocumentKey) -> Id {
    Id::unique(("jellyflow-graph-copy", document))
}

pub(crate) fn mark_graph_copy(ctx: &Context, document: jellyflow::DocumentKey) {
    ctx.plugin_or_default::<ClipboardObserver>();
    ctx.data_mut(|data| {
        let generation = data
            .get_temp_mut_or_default::<NativeClipboard>(Id::NULL)
            .generation;
        data.insert_temp(graph_key(document), generation);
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
        let owner = data.get_temp::<u64>(graph_key(document));
        let native = data.get_temp_mut_or_default::<NativeClipboard>(Id::NULL);
        if let Some(content) = content {
            if native.content.is_some_and(|old| old != content) {
                native.changed(content);
            } else {
                // The first observed payload can predate the graph copy.
                native.content = Some(content);
            }
        }
        owner == Some(native.generation)
    })
}
