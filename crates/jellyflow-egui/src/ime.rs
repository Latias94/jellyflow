use egui::{Context, Event, ImeEvent};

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

/// Tracks raw IME input once per viewport and frame, including discard passes.
/// Editors and canvas shortcuts can call this anywhere during the frame.
pub fn ime_state(ctx: &Context) -> ImeState {
    let id = egui::Id::unique(("jellyflow-ime", ctx.viewport_id()));
    let frame = ctx.cumulative_frame_nr();
    let cached = ctx.data(|data| data.get_temp::<(u64, ImeState)>(id));
    if let Some((cached_frame, state)) = cached
        && cached_frame == frame
    {
        return state;
    }

    let active = cached.is_some_and(|(_, state)| state.active);
    let mut state = ImeState {
        active,
        blocked: active,
        ..ImeState::default()
    };
    ctx.input(|input| {
        for event in &input.raw.events {
            #[allow(
                deprecated,
                reason = "Accept legacy IME events from native integrations"
            )]
            match event {
                Event::Ime(ImeEvent::Enabled) => state.active = true,
                Event::Ime(ImeEvent::Preedit { text, .. }) => {
                    state.active = !text.is_empty();
                    state.preedit_after_commit = state.committed && state.active;
                }
                Event::Ime(ImeEvent::Commit(_)) => {
                    state.committed = true;
                    state.preedit_after_commit = false;
                    state.active = false;
                }
                Event::Ime(ImeEvent::Disabled) | Event::WindowFocused(false) => {
                    state.active = false
                }
                Event::Ime(ImeEvent::DeleteSurrounding { .. }) => (),
                _ => continue,
            }
            state.blocked = true;
        }
        if !input.focused {
            state.active = false;
            state.blocked = true;
        }
    });
    ctx.data_mut(|data| data.insert_temp(id, (frame, state)));
    state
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
