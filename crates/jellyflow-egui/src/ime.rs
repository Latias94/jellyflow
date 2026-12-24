use egui::{Context, Event, ImeEvent, RawInput, ViewportIdMap};

use crate::input::window_focused;

/// Input method state for one frame of an egui viewport.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ImeState {
    /// Whether composition is active after processing this frame's input.
    pub active: bool,
    /// Whether canvas shortcuts should be suppressed for this frame.
    pub blocked: bool,
    /// Whether the input method committed text during this frame.
    pub committed: bool,
    /// Whether a new nonempty preedit followed a commit in the same frame.
    pub preedit_after_commit: bool,
}

/// Returns the raw IME state shared by editors and canvas shortcuts in this viewport.
/// After the first call, input is tracked even while the canvas is unmounted.
/// Discard passes reuse the same state as the first pass of the frame.
pub fn ime_state(ctx: &Context) -> ImeState {
    let plugin = ctx.plugin_or_default::<ImeTracker>();
    let mut tracker = plugin.lock();
    let pass = ctx.cumulative_pass_nr();
    tracker.release_closed_editor(ctx.viewport_id());
    if let Some(&(cached_pass, state)) = tracker.viewports.get(&ctx.viewport_id())
        && cached_pass == pass
    {
        return state.into();
    }
    // The tracker can be installed after egui has already begun this pass.
    let repeat = ctx.current_pass_index() > 0;
    ctx.input(|input| tracker.record(&input.raw, pass, repeat).into())
}

/// A fresh token distinguishes edits even when egui reuses the same widget id.
/// Dropping the canvas invalidates the token without locking egui during Drop.
pub(crate) struct EditOwner {
    viewport: egui::ViewportId,
    widget: egui::Id,
    generation: std::sync::Arc<()>,
}

impl EditOwner {
    pub(crate) fn focused(&self, ctx: &Context) -> bool {
        self.viewport == ctx.viewport_id()
            && ctx.memory(|m| m.has_focus(self.widget))
            && ctx
                .plugin_or_default::<ImeTracker>()
                .lock()
                .owners
                .get(&self.viewport)
                .is_some_and(|(widget, generation)| {
                    *widget == self.widget
                        && generation.ptr_eq(&std::sync::Arc::downgrade(&self.generation))
                })
    }

    pub(crate) fn claim(slot: &mut Option<Self>, ctx: &Context, widget: egui::Id) {
        if !ctx.memory(|m| m.has_focus(widget)) {
            return;
        }
        let viewport = ctx.viewport_id();
        let plugin = ctx.plugin_or_default::<ImeTracker>();
        let mut tracker = plugin.lock();
        tracker.release_closed_editor(viewport);
        if !slot
            .as_ref()
            .is_some_and(|s| s.widget == widget && s.viewport == viewport)
        {
            *slot = Some(Self {
                viewport,
                widget,
                generation: std::sync::Arc::new(()),
            });
        }
        if let Some(owner) = slot {
            tracker.owners.insert(
                viewport,
                (widget, std::sync::Arc::downgrade(&owner.generation)),
            );
        }
    }
}

#[derive(Default)]
struct ImeTracker {
    owners: ViewportIdMap<(egui::Id, std::sync::Weak<()>)>,
    viewports: ViewportIdMap<(u64, jellyflow::ImeState)>,
}

impl egui::Plugin for ImeTracker {
    fn debug_name(&self) -> &'static str {
        "Jellyflow IME"
    }

    fn input_hook(&mut self, ctx: &Context, input: &mut RawInput) {
        let pass = ctx.cumulative_pass_nr_for(input.viewport_id);
        let repeat = ctx.viewport_for(input.viewport_id, |vp| vp.output.num_completed_passes > 0);
        self.release_closed_editor(input.viewport_id);
        self.record(input, pass, repeat);
    }

    fn on_begin_pass(&mut self, ui: &mut egui::Ui) {
        // Only now does egui's memory refer to the incoming viewport.
        let viewport = ui.ctx().viewport_id();
        if let Some((widget, _)) = self.owners.get(&viewport)
            && ui.memory(|m| m.focused().is_some_and(|id| id != *widget))
            && ui.input(|input| {
                input
                    .raw
                    .events
                    .iter()
                    .any(|e| matches!(e, Event::Ime(ImeEvent::Preedit { .. })))
            })
        {
            self.owners.remove(&viewport);
        }
    }
}

impl ImeTracker {
    fn release_closed_editor(&mut self, viewport: egui::ViewportId) {
        if self
            .owners
            .get(&viewport)
            .is_some_and(|(_, token)| token.upgrade().is_none())
        {
            self.owners.remove(&viewport);
            if let Some((_, state)) = self.viewports.get_mut(&viewport)
                && state.is_composing()
            {
                // Keep the triggering batch blocked, including discard passes.
                state.focus_lost();
            }
        }
    }

    fn record(&mut self, input: &RawInput, pass: u64, repeat: bool) -> jellyflow::ImeState {
        let entry = self
            .viewports
            .entry(input.viewport_id)
            .or_insert_with(|| (pass, jellyflow::ImeState::default()));
        if repeat && entry.0 < pass {
            entry.0 = pass;
            return entry.1;
        }
        entry.0 = pass;
        let state = &mut entry.1;
        state.begin_input_batch();
        for event in &input.events {
            #[allow(
                deprecated,
                reason = "Accept legacy IME events from native integrations"
            )]
            match event {
                Event::Ime(ImeEvent::Enabled) => state.observe_enabled(),
                Event::Ime(ImeEvent::Preedit { text, .. }) => state.observe_preedit(text),
                Event::Ime(ImeEvent::Commit(text)) => state.observe_commit(text),
                Event::Ime(ImeEvent::Disabled) => state.observe_disabled(),
                Event::Ime(ImeEvent::DeleteSurrounding { .. }) => state.block_current_batch(),
                _ => {}
            }
        }
        if !window_focused(input) {
            state.focus_lost();
        }
        *state
    }
}

impl From<jellyflow::ImeState> for ImeState {
    fn from(state: jellyflow::ImeState) -> Self {
        Self {
            active: state.is_composing(),
            blocked: state.blocks_canvas_shortcuts(),
            committed: state.committed_this_batch(),
            preedit_after_commit: state.preedit_after_commit(),
        }
    }
}

#[test]
fn ime_commit_is_shared_across_discard_passes() {
    let ctx = Context::default();
    let input = egui::RawInput {
        events: vec![Event::Ime(ImeEvent::Commit("漢".into()))],
        ..egui::RawInput::default()
    };
    let mut passes = 0;
    ctx.run_ui(input, |_| {
        assert_eq!(
            ime_state(&ctx),
            ImeState {
                blocked: true,
                committed: true,
                ..ImeState::default()
            }
        );
        passes += 1;
        if passes == 1 {
            ctx.request_discard("Measure IME frame");
        }
    })
    .textures_delta
    .clear();
    assert_eq!(passes, 2);
    ctx.run_ui(egui::RawInput::default(), |_| {
        assert_eq!(ime_state(&ctx), ImeState::default());
    })
    .textures_delta
    .clear();
}

#[test]
#[allow(deprecated, reason = "Exercise legacy native IME dismissal")]
fn host_guard_and_canvas_shortcuts_share_ime_lifecycle() {
    use egui::{Key, Modifiers, Rect, pos2, vec2};
    use jellyflow::{CanvasEvent, CanvasPoint, Graph, GraphStore, Node};

    use crate::{FlowCanvasCallbacks, FlowCanvasState, NodeRenderContext};

    let ctx = Context::default();
    let mut graph: Graph = Graph::new();
    let node = graph.add_node(Node::new("card", CanvasPoint::new(30.0, 30.0), ()));
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default();
    canvas.select_node(&store, Some(node));
    let mut card = |_: &mut egui::Ui, _: &GraphStore, _: &mut NodeRenderContext<'_>| {};
    let mut canvas_id = None;
    let screen_rect = Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(640.0, 480.0)));
    ctx.run_ui(
        RawInput {
            screen_rect,
            ..RawInput::default()
        },
        |ui| {
            let response = canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut card));
            canvas_id = Some(response.response.id);
        },
    )
    .drop_without_applying_deltas();
    let canvas_id = canvas_id.unwrap();

    let preedit = |text: &str| ImeEvent::Preedit {
        text: text.into(),
        active_range_chars: None,
    };
    let commit = || ImeEvent::Commit("漢".into());
    let idle = ImeState::default();
    let dismissed = ImeState {
        blocked: true,
        ..idle
    };
    let composing = ImeState {
        active: true,
        ..dismissed
    };
    let committed = ImeState {
        committed: true,
        ..dismissed
    };
    for (event, focused, expected) in [
        (Some(preedit("")), true, Some(dismissed)),
        (None, true, Some(idle)),
        (Some(ImeEvent::Disabled), true, Some(dismissed)),
        (Some(commit()), true, Some(committed)),
        (Some(preedit("ka")), true, Some(composing)),
        (None, true, Some(composing)),
        (Some(commit()), true, None),
        (None, true, Some(idle)),
        (Some(preedit("ka")), true, Some(composing)),
        (None, false, Some(dismissed)),
        (None, true, Some(idle)),
        (Some(preedit("ka")), true, Some(composing)),
        (None, false, None),
        (None, true, Some(idle)),
    ] {
        let mut events: Vec<_> = event.into_iter().map(Event::Ime).collect();
        events.extend([true, false].map(|pressed| Event::Key {
            key: Key::F2,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        }));
        let input = RawInput {
            screen_rect,
            events,
            focused,
            ..RawInput::default()
        };
        ctx.run_ui(input, |ui| {
            let Some(expected) = expected else {
                return;
            };
            ui.memory_mut(|memory| memory.request_focus(canvas_id));
            let host = ime_state(ui.ctx());
            assert_eq!(host, expected);
            let response = canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut card));
            assert_eq!(
                response.events.contains(&CanvasEvent::EditRequested(node)),
                !host.blocked,
                "host IME state: {host:?}"
            );
        })
        .drop_without_applying_deltas();
    }
}
