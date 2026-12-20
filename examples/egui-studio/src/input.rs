use egui::{Context, Event, ImeEvent};

#[derive(Clone, Copy, Default)]
pub(crate) struct Ime {
    pub active: bool,
    pub blocked: bool,
    pub committed: bool,
    pub preedit_after_commit: bool,
}

// Toolbar, inline editors and canvas shortcuts share one raw-input snapshot per viewport.
pub(crate) fn ime(ctx: &Context) -> Ime {
    let id = egui::Id::unique(("studio-ime", ctx.viewport_id()));
    let frame = ctx.cumulative_frame_nr();
    let cached = ctx.data(|d| d.get_temp::<(u64, Ime)>(id));
    if let Some((n, ime)) = cached
        && n == frame
    {
        return ime;
    }
    let active = cached.is_some_and(|(_, ime)| ime.active);
    let mut ime = Ime {
        active,
        blocked: active,
        committed: false,
        preedit_after_commit: false,
    };
    ctx.input(|i| {
        for e in &i.raw.events {
            #[allow(
                deprecated,
                reason = "Accept legacy IME events from native integrations"
            )]
            match e {
                Event::Ime(ImeEvent::Enabled) => ime.active = true,
                Event::Ime(ImeEvent::Preedit { text, .. }) => {
                    ime.active = !text.is_empty();
                    ime.preedit_after_commit = ime.committed && ime.active;
                }
                Event::Ime(ImeEvent::Commit(_)) => {
                    ime.committed = true;
                    ime.preedit_after_commit = false;
                    ime.active = false;
                }
                Event::Ime(ImeEvent::Disabled) | Event::WindowFocused(false) => ime.active = false,
                Event::Ime(ImeEvent::DeleteSurrounding { .. }) => (),
                _ => continue,
            }
            ime.blocked = true;
        }
        if !i.focused {
            ime.active = false;
            ime.blocked = true;
        }
    });
    ctx.data_mut(|d| d.insert_temp(id, (frame, ime)));
    ime
}
