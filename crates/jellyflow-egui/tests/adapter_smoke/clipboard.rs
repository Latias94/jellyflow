use egui::{Color32, Event, Key, Modifiers, Rect, pos2, vec2};
use jellyflow::{CanvasEvent, CanvasPoint, CanvasSize, Graph, GraphStore, Node, TextDragPolicy};
use jellyflow_egui::{FlowCanvasCallbacks, FlowCanvasState, NodeRenderContext};

use super::support::{
    button, card, copied_text, key, raw_frame, run_frame, step_canvas, step_split_canvases,
    store_with_graph_clipboard,
};

#[test]
fn existing_image_yields_to_graph_copy_and_cut_until_pixels_change() {
    let paste = |color| {
        vec![
            Event::ModifiersChanged(Modifiers::COMMAND),
            Event::PasteImage(std::sync::Arc::new(egui::ColorImage::filled([2, 1], color))),
            key(Key::V, Modifiers::COMMAND, false),
            Event::ModifiersChanged(Modifiers::NONE),
        ]
    };
    for observed in [false, true] {
        for copy in [Event::Copy, Event::Cut] {
            let ctx = egui::Context::default();
            let mut canvas = FlowCanvasState::default();
            let mut store = store_with_graph_clipboard();
            canvas.select_all(&store);
            step_canvas(&ctx, &mut canvas, &mut store, 0., vec![])
                .response
                .request_focus();
            if observed {
                let prior = step_canvas(&ctx, &mut canvas, &mut store, 0.1, paste(Color32::WHITE));
                assert!(prior.paste_request.unwrap().has_image);
            }
            let copied = step_canvas(&ctx, &mut canvas, &mut store, 0.2, vec![copy]);
            assert!(copied.events.contains(&CanvasEvent::ClipboardCopied));
            let before = store.graph().nodes.len();
            let graph = step_canvas(&ctx, &mut canvas, &mut store, 0.3, paste(Color32::WHITE));
            assert!(
                graph.changed && graph.paste_request.is_none() && graph.paste_images.is_empty()
            );
            assert_eq!(store.graph().nodes.len(), before + 1);
            let external = step_canvas(&ctx, &mut canvas, &mut store, 0.4, paste(Color32::BLACK));
            assert!(!external.changed && external.paste_request.unwrap().has_image);
            assert_eq!(external.paste_images[0].pixels(), &[Color32::BLACK; 2]);
            assert_eq!(store.graph().nodes.len(), before + 1);
        }
    }
}

#[test]
fn clipboard_paste_uses_one_fixed_step_per_press_and_empty_keeps_selection() {
    let mut graph: Graph = Graph::new();
    let initial = CanvasPoint::new(80.0, 110.0);
    let original = graph
        .add_node(Node::new("card", initial, ()).with_fixed_size(CanvasSize::new(140.0, 80.0)));
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default();
    let egui = egui::Context::default();
    let pos = pos2(120.0, 150.0);
    step_canvas(&egui, &mut canvas, &mut store, 0.0, Vec::new());
    step_canvas(
        &egui,
        &mut canvas,
        &mut store,
        0.1,
        vec![button(pos, true), button(pos, false)],
    );
    let before = store.revisions();
    let empty = step_canvas(
        &egui,
        &mut canvas,
        &mut store,
        0.2,
        vec![
            Event::Paste(String::new()),
            key(Key::V, Modifiers::COMMAND, false),
        ],
    );
    assert!(!empty.changed);
    assert!(empty.events.is_empty());
    assert_eq!(store.revisions(), before);
    assert!(canvas.engine.view().selection().nodes.contains(&original));
    // The adapter can distinguish a changed native payload once it has observed the prior text.
    let prior = step_canvas(
        &egui,
        &mut canvas,
        &mut store,
        0.25,
        vec![Event::Paste("prior".into())],
    );
    assert!(prior.paste_request.is_some());
    step_canvas(&egui, &mut canvas, &mut store, 0.3, vec![Event::Copy]);

    let first = step_canvas(
        &egui,
        &mut canvas,
        &mut store,
        0.4,
        vec![key(Key::V, Modifiers::COMMAND, true)],
    );
    assert!(!first.changed);
    let echo = step_canvas(
        &egui,
        &mut canvas,
        &mut store,
        0.45,
        vec![Event::Paste("system clipboard".into())],
    );
    assert!(!echo.changed);
    let request = echo.paste_request.unwrap();
    assert_eq!(request.text.as_deref(), Some("system clipboard"));
    assert!(request.has_graph_clipboard);
    assert_eq!(store.graph().nodes.len(), 1);
    let released = step_canvas(
        &egui,
        &mut canvas,
        &mut store,
        0.5,
        vec![key(Key::V, Modifiers::COMMAND, false)],
    );
    assert!(!released.changed);
    let first = step_canvas(
        &egui,
        &mut canvas,
        &mut store,
        0.55,
        vec![
            key(Key::V, Modifiers::COMMAND, true),
            key(Key::V, Modifiers::COMMAND, false),
        ],
    );
    assert!(first.changed);
    let second = step_canvas(
        &egui,
        &mut canvas,
        &mut store,
        0.6,
        vec![
            Event::Paste(String::new()),
            key(Key::V, Modifiers::COMMAND, false),
        ],
    );
    assert!(second.changed);
    // egui-winit reports only the release when the OS clipboard has no contents.
    let third = step_canvas(
        &egui,
        &mut canvas,
        &mut store,
        0.7,
        vec![key(Key::V, Modifiers::COMMAND, false)],
    );
    assert!(third.changed);
    assert_eq!(store.graph().nodes.len(), 4);
    for offset in [0.0, 24.0, 48.0, 72.0] {
        assert!(
            store
                .graph()
                .nodes
                .values()
                .any(|node| node.pos == initial + CanvasPoint::new(offset, offset))
        );
    }
    let selection = &canvas.engine.view().selection().nodes;
    assert_eq!(selection.len(), 1);
    assert_eq!(
        store.graph().nodes[selection.first().unwrap()].pos,
        initial + CanvasPoint::new(72.0, 72.0)
    );
}

#[test]
fn physical_paste_release_stays_with_the_original_canvas() {
    for (press, command_start) in [
        (Some(key(Key::V, Modifiers::COMMAND, true)), true),
        (Some(Event::Paste("clipboard text".into())), true),
        (Some(Event::Paste("clipboard text".into())), false),
        (
            Some(Event::PasteImage(std::sync::Arc::new(
                egui::ColorImage::filled([1, 1], Color32::WHITE),
            ))),
            true,
        ),
        (None, true),
    ] {
        let ctx = egui::Context::default();
        let mut canvases = [FlowCanvasState::default(), FlowCanvasState::default()];
        let mut stores = [store_with_graph_clipboard(), store_with_graph_clipboard()];
        let left = pos2(90.0, 110.0);
        let right = pos2(410.0, 110.0);
        let mut step =
            |time, events| step_split_canvases(&ctx, &mut canvases, &mut stores, time, events);
        step(0.0, vec![]);
        let focus = step(
            0.1,
            vec![
                Event::PointerMoved(left),
                button(left, true),
                button(left, false),
            ],
        );
        assert!(focus[0].response.has_focus());
        let mut pressed: Vec<_> = command_start
            .then_some(Event::ModifiersChanged(Modifiers::COMMAND))
            .into_iter()
            .collect();
        pressed.extend(press.clone());
        let responses = step(0.2, pressed);
        assert_eq!(
            responses[0].paste_request.is_some(),
            matches!(press, Some(Event::Paste(_) | Event::PasteImage(_)))
        );
        assert_eq!(responses.map(|r| r.changed), [false, false]);

        let focus = step(
            0.3,
            vec![
                Event::PointerMoved(right),
                button(right, true),
                button(right, false),
            ],
        );
        assert!(focus[1].response.has_focus());
        if command_start && press.is_some() {
            let echo = step(0.4, vec![Event::Paste("clipboard echo".into())]);
            assert!(echo.iter().all(|r| !r.changed && r.paste_request.is_none()));
        } else {
            step(0.4, vec![]);
        }
        assert_eq!(
            step(0.5, vec![key(Key::V, Modifiers::COMMAND, false)]).map(|r| r.changed),
            [false, false],
        );
        assert_eq!(
            step(
                0.6,
                vec![
                    key(Key::V, Modifiers::COMMAND, true),
                    key(Key::V, Modifiers::COMMAND, false)
                ]
            )
            .map(|r| r.changed),
            [false, true],
        );
        assert_eq!(stores[0].graph().nodes.len(), 1);
        assert_eq!(stores[1].graph().nodes.len(), 2);
        assert!(stores[1].undo());
        assert!(!stores[1].can_undo());
    }
}

#[test]
fn paste_release_cannot_paste_into_a_replacement_document() {
    for (press, pasted) in [
        (Event::Paste("clipboard text".into()), true),
        (Event::ModifiersChanged(Modifiers::COMMAND), false),
    ] {
        let ctx = egui::Context::default();
        let mut canvases = [FlowCanvasState::default(), FlowCanvasState::default()];
        let mut stores = [store_with_graph_clipboard(), store_with_graph_clipboard()];
        let click = pos2(410.0, 110.0);
        let mut step = |stores: &mut [GraphStore; 2], time, events| {
            step_split_canvases(&ctx, &mut canvases, stores, time, events)
        };
        step(&mut stores, 0.0, vec![]);
        step(
            &mut stores,
            0.1,
            vec![
                Event::PointerMoved(click),
                button(click, true),
                button(click, false),
            ],
        );
        assert_eq!(
            step(&mut stores, 0.2, vec![press])[1]
                .paste_request
                .is_some(),
            pasted
        );

        // The first canvas observes the release before the focused canvas mounts its new document.
        let original = std::mem::replace(&mut stores[1], store_with_graph_clipboard());
        let before = stores[1].revisions();
        let [_, released] = step(
            &mut stores,
            0.3,
            vec![key(Key::V, Modifiers::COMMAND, false)],
        );
        assert!(released.response.has_focus());
        assert!(
            !released.changed
                && !released.events.iter().any(|event| {
                    matches!(
                        event,
                        CanvasEvent::ClipboardPasted { .. } | CanvasEvent::MutationRejected(_)
                    )
                }),
            "unexpected release events: {:?}",
            released.events,
        );
        assert_eq!(stores[1].revisions(), before);
        assert_eq!(stores[1].graph().nodes.len(), 1);
        assert!(!stores[1].can_undo());
        assert_eq!(original.graph().nodes.len(), 1);
    }
}

#[test]
fn standalone_paste_events_each_work_without_key_events() {
    let ctx = egui::Context::default();
    let mut canvas = FlowCanvasState::default();
    let mut store = store_with_graph_clipboard();
    let click = pos2(90.0, 110.0);
    let mut step = |time, events| step_canvas(&ctx, &mut canvas, &mut store, time, events);
    step(0.0, vec![]);
    step(
        0.1,
        vec![
            Event::PointerMoved(click),
            button(click, true),
            button(click, false),
        ],
    );
    step(
        0.15,
        vec![
            key(Key::V, Modifiers::NONE, true),
            key(Key::V, Modifiers::NONE, false),
        ],
    );
    let text = Event::Paste("standalone paste".into());
    let result = step(0.2, vec![text.clone(), text]);
    assert!(!result.changed);
    let request = result.paste_request.unwrap();
    assert_eq!(request.text.as_deref(), Some("standalone paste"));
    assert_eq!(result.additional_paste_requests, [request]);
    let image = Event::PasteImage(std::sync::Arc::new(egui::ColorImage::filled(
        [1, 1],
        Color32::WHITE,
    )));
    let mixed = step(
        0.3,
        vec![
            Event::ModifiersChanged(Modifiers::COMMAND),
            Event::Paste(String::new()),
            Event::Paste("caption".into()),
            image,
        ],
    );
    assert!(!mixed.changed);
    assert_eq!(
        mixed.paste_request.unwrap().text.as_deref(),
        Some("caption")
    );
    assert!(mixed.additional_paste_requests[0].has_image);
    assert_eq!(mixed.paste_images[0].pixels(), &[Color32::WHITE]);
    assert!(!step(0.4, vec![key(Key::V, Modifiers::COMMAND, false)]).changed);
    for (time, mods, text) in [
        (0.5, Modifiers::COMMAND, "keyboard paste"),
        (0.6, Modifiers::NONE, "standalone paste after Command"),
    ] {
        let response = step(
            time,
            vec![Event::ModifiersChanged(mods), Event::Paste(text.into())],
        );
        assert_eq!(response.paste_request.unwrap().text.as_deref(), Some(text));
    }
    assert_eq!(store.graph().nodes.len(), 1);
}

#[test]
fn blur_ends_paste_gesture_and_cut_round_trips_without_external_content() {
    let ctx = egui::Context::default();
    let mut canvas = FlowCanvasState::default();
    let mut store = store_with_graph_clipboard();
    let mut step = |time, events| step_canvas(&ctx, &mut canvas, &mut store, time, events);
    step(0., vec![]);
    let p = pos2(90., 110.);
    let click = || vec![Event::PointerMoved(p), button(p, true), button(p, false)];
    step(0.1, click());
    assert!(!step(0.2, vec![key(Key::V, Modifiers::COMMAND, true)]).changed);
    step(0.3, vec![Event::WindowFocused(false)]);
    step(0.4, click());
    let menu = step(0.5, vec![Event::Paste("menu".into())]);
    assert_eq!(menu.paste_request.unwrap().text.as_deref(), Some("menu"));
    assert!(!step(0.6, vec![key(Key::V, Modifiers::COMMAND, false)]).changed);
    step(0.61, vec![key(Key::V, Modifiers::COMMAND, true)]);
    step(0.62, vec![Event::WindowFocused(false)]);
    step(0.63, click());
    step(0.64, vec![]);
    assert!(!step(0.65, vec![key(Key::V, Modifiers::COMMAND, false)]).changed);
    let cut = step(0.7, vec![Event::Cut]);
    assert!(cut.changed && cut.events.contains(&CanvasEvent::ClipboardCopied));
    assert!(store.graph().nodes.is_empty());
    assert!(
        step_canvas(
            &ctx,
            &mut canvas,
            &mut store,
            0.8,
            vec![Event::Paste(String::new())]
        )
        .changed
    );
    assert_eq!(store.graph().nodes.len(), 1);
}

#[test]
fn same_graph_reload_invalidates_pending_paste_key() {
    let ctx = egui::Context::default();
    let mut canvas = FlowCanvasState::default();
    let mut store = store_with_graph_clipboard();
    step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
    let p = pos2(90., 110.);
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.1,
        vec![Event::PointerMoved(p), button(p, true), button(p, false)],
    );
    let down = step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.2,
        vec![key(Key::V, Modifiers::COMMAND, true)],
    );
    assert!(down.response.has_focus() && !down.changed);
    store.reload_graph(store.graph().clone()).unwrap();
    let id = *store.graph().nodes.keys().next().unwrap();
    assert!(store.copy_to_clipboard([id]));
    let up = step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.3,
        vec![key(Key::V, Modifiers::COMMAND, false)],
    );
    assert!(!up.changed && up.paste_request.is_none());
    let late = step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.4,
        vec![Event::Paste("late".into())],
    );
    assert!(!late.changed && late.paste_request.is_none());
    assert_eq!(store.graph().nodes.len(), 1);
}

#[test]
fn child_viewport_range_does_not_own_root_clipboard_or_escape() {
    let ctx = egui::Context::default();
    let child = egui::ViewportId::from_hash_of("child");
    let mut canvases = [FlowCanvasState::default(), FlowCanvasState::default()];
    let mut stores = [store_with_graph_clipboard(), store_with_graph_clipboard()];
    for (canvas, store) in canvases.iter_mut().zip(&stores) {
        let mut profile = *canvas.engine.profile();
        profile.text = TextDragPolicy::SelectText;
        canvas.engine.set_profile(profile);
        canvas
            .engine
            .select_node(store, store.graph().nodes.keys().next().copied());
    }
    let mut step = |i: usize, time, events| {
        let mut raw = raw_frame(time, events);
        if i == 1 {
            raw.viewport_id = child;
            raw.viewports.insert(
                child,
                egui::ViewportInfo {
                    parent: Some(egui::ViewportId::ROOT),
                    ..Default::default()
                },
            );
        }
        let mut range = false;
        let mut copied = false;
        let mut rect = Rect::NOTHING;
        run_frame(&ctx, raw, |ui| {
            let mut draw = |ui: &mut egui::Ui, _: &GraphStore, n: &mut NodeRenderContext<'_>| {
                rect = n.selectable_text(ui, "viewport label").rect;
            };
            let r = canvases[i].show(ui, &mut stores[i], &mut FlowCanvasCallbacks::new(&mut draw));
            r.response.request_focus();
            copied = r.events.contains(&CanvasEvent::ClipboardCopied);
            range = canvases[i].has_text_selection(&ctx);
        });
        (rect, range, copied)
    };
    let text = step(1, 0., vec![]).0;
    let p = text.left_center() + vec2(1., 0.);
    let end = text.right_center();
    step(1, 0.1, vec![Event::PointerMoved(p), button(p, true)]);
    step(1, 0.2, vec![Event::PointerMoved(end)]);
    assert!(step(1, 0.3, vec![button(end, false)]).1);
    step(0, 0.4, vec![]);
    step(
        0,
        0.5,
        vec![Event::PointerMoved(p), button(p, true), button(p, false)],
    );
    let (_, range, copied) = step(0, 0.6, vec![Event::Copy]);
    assert!(!range && copied);
    assert!(step(0, 0.7, vec![Event::Cut]).2);
    step(0, 0.8, vec![key(Key::Escape, Modifiers::NONE, true)]);
    assert!(step(1, 0.9, vec![]).1);
}

#[test]
fn graph_copy_and_cut_leave_native_clipboard_untouched() {
    for cut in [false, true] {
        let ctx = egui::Context::default();
        let mut canvas = FlowCanvasState::default();
        let mut store = store_with_graph_clipboard();
        let original = *store.graph().nodes.keys().next().unwrap();
        canvas.select_node(&store, Some(original));
        let mut step = |time, events| {
            let mut response = None;
            let output = run_frame(&ctx, raw_frame(time, events), |ui| {
                let r = canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut card));
                r.response.request_focus();
                response = Some(r);
            });
            (response.unwrap(), output)
        };
        step(0., vec![]);
        let os = String::from("prior");
        let (r, out) = step(0.1, vec![if cut { Event::Cut } else { Event::Copy }]);
        assert_eq!(r.changed, cut);
        assert!(copied_text(&out).is_none());
        let paste = step(0.2, vec![Event::Paste(os.clone())]).0;
        assert!(paste.changed && paste.paste_request.is_none());
        for (time, text) in [(0.3, "hello"), (0.4, os.as_str())] {
            let r = step(time, vec![Event::Paste(text.into())]).0;
            assert!(!r.changed);
            assert_eq!(r.paste_request.unwrap().text.as_deref(), Some(text));
        }
        assert_eq!(store.graph().nodes.len(), if cut { 1 } else { 2 });
    }
}

#[test]
fn cut_key_and_native_echo_are_consumed_once() {
    for reverse in [false, true] {
        let ctx = egui::Context::default();
        let mut canvas = FlowCanvasState::default();
        let mut store = store_with_graph_clipboard();
        canvas.select_node(&store, store.graph().nodes.keys().next().copied());
        let mut step = |time, events| {
            let mut copied = 0;
            run_frame(&ctx, raw_frame(time, events), |ui| {
                let r = canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut card));
                r.response.request_focus();
                copied = r
                    .events
                    .iter()
                    .filter(|e| **e == CanvasEvent::ClipboardCopied)
                    .count();
                assert!(!ui.input(|i| i.events.contains(&Event::Cut)));
            });
            copied
        };
        step(0., vec![]);
        let mut events = vec![key(Key::X, Modifiers::COMMAND, true), Event::Cut];
        if reverse {
            events.reverse();
        }
        assert_eq!(step(0.1, events), 1);
        assert_eq!(step(0.2, vec![Event::Cut]), 0);
        step(0.3, vec![key(Key::X, Modifiers::COMMAND, false)]);
        assert!(store.graph().nodes.is_empty());
    }
}

#[test]
fn paste_batch_cannot_cross_focus_or_reload_in_either_order() {
    for reload in [false, true] {
        for release_first in [false, true] {
            for payload in [
                Event::Paste("late".into()),
                Event::PasteImage(std::sync::Arc::new(egui::ColorImage::filled(
                    [1, 1],
                    Color32::WHITE,
                ))),
            ] {
                let ctx = egui::Context::default();
                let mut canvases = [FlowCanvasState::default(), FlowCanvasState::default()];
                let mut stores = [store_with_graph_clipboard(), store_with_graph_clipboard()];
                let mut step = |stores: &mut [GraphStore; 2], time, events| {
                    step_split_canvases(&ctx, &mut canvases, stores, time, events)
                };
                let ids = step(&mut stores, 0., vec![]).map(|r| r.response.id);
                ctx.memory_mut(|m| m.request_focus(ids[usize::from(reload)]));
                step(
                    &mut stores,
                    0.1,
                    vec![key(Key::V, Modifiers::COMMAND, true)],
                );
                if reload {
                    stores[1].reload_graph(stores[1].graph().clone()).unwrap();
                } else {
                    ctx.memory_mut(|m| m.request_focus(ids[1]));
                }
                let mut events = vec![payload, key(Key::V, Modifiers::COMMAND, false)];
                if release_first {
                    events.reverse();
                }
                let batch = step(&mut stores, 0.2, events);
                assert!(
                    batch.iter().all(|r| !r.changed
                        && r.paste_request.is_none()
                        && r.paste_images.is_empty())
                );
                let fresh = step(&mut stores, 0.3, vec![Event::Paste("fresh".into())]);
                assert_eq!(
                    fresh[1].paste_request.as_ref().unwrap().text.as_deref(),
                    Some("fresh")
                );
            }
        }
    }
}

#[test]
fn completed_custom_paste_is_independent_of_a_later_native_chord_in_one_batch() {
    use jellyflow::{
        HostShortcut, KeyBinding, KeyChord, KeymapOverrides, LogicalKey, ModifiersState,
    };

    let ctx = egui::Context::default();
    let mut overrides = KeymapOverrides::default();
    overrides.bind(
        KeyChord::new(
            LogicalKey::Char('y'),
            ModifiersState::new(true, false, false, false, true),
        ),
        KeyBinding::Shortcut(HostShortcut::Paste),
    );
    let mut canvas = FlowCanvasState::default().with_keymap_overrides(overrides);
    let mut store = store_with_graph_clipboard();
    step_canvas(&ctx, &mut canvas, &mut store, 0., vec![])
        .response
        .request_focus();
    let custom = Modifiers::COMMAND | Modifiers::SHIFT;
    let result = step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.1,
        vec![
            key(Key::Y, custom, true),
            key(Key::Y, custom, false),
            key(Key::V, Modifiers::COMMAND, true),
            Event::Paste("native text".into()),
            key(Key::V, Modifiers::COMMAND, false),
        ],
    );
    assert_eq!(store.graph().nodes.len(), 2);
    assert_eq!(result.committed_receipts.len(), 1);
    assert_eq!(
        result.paste_request.unwrap().text.as_deref(),
        Some("native text")
    );
    assert!(result.additional_paste_requests.is_empty());
}

#[test]
fn released_custom_paste_stays_a_press_before_native_payload_without_v_down() {
    use jellyflow::{
        HostShortcut, KeyBinding, KeyChord, KeymapOverrides, LogicalKey, ModifiersState,
    };

    let ctx = egui::Context::default();
    let mut overrides = KeymapOverrides::default();
    overrides.bind(
        KeyChord::new(
            LogicalKey::Char('y'),
            ModifiersState::new(true, false, false, false, true),
        ),
        KeyBinding::Shortcut(HostShortcut::Paste),
    );
    let mut canvas = FlowCanvasState::default().with_keymap_overrides(overrides);
    let mut store = store_with_graph_clipboard();
    step_canvas(&ctx, &mut canvas, &mut store, 0., vec![])
        .response
        .request_focus();
    let result = step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.1,
        vec![
            key(Key::Y, Modifiers::COMMAND | Modifiers::SHIFT, true),
            key(Key::Y, Modifiers::COMMAND | Modifiers::SHIFT, false),
            Event::Paste("native text".into()),
            key(Key::V, Modifiers::COMMAND, false),
        ],
    );
    assert_eq!(result.committed_receipts.len(), 1);
    assert_eq!(
        result.paste_request.unwrap().text.as_deref(),
        Some("native text")
    );
}

#[test]
fn repeated_custom_non_v_paste_key_is_consumed_without_duplicate_paste() {
    use jellyflow::{
        HostShortcut, KeyBinding, KeyChord, KeymapOverrides, LogicalKey, ModifiersState,
    };

    let ctx = egui::Context::default();
    let mut overrides = KeymapOverrides::default();
    overrides.bind(
        KeyChord::new(
            LogicalKey::Char('y'),
            ModifiersState::new(false, false, false, false, true),
        ),
        KeyBinding::Shortcut(HostShortcut::Paste),
    );
    let mut canvas = FlowCanvasState::default().with_keymap_overrides(overrides);
    let mut store = store_with_graph_clipboard();

    let press = Event::Key {
        key: Key::Y,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::COMMAND,
    };
    let repeat = Event::Key {
        key: Key::Y,
        physical_key: None,
        pressed: true,
        repeat: true,
        modifiers: Modifiers::COMMAND,
    };
    let release = Event::Key {
        key: Key::Y,
        physical_key: None,
        pressed: false,
        repeat: false,
        modifiers: Modifiers::COMMAND,
    };

    let mut step = |time, event: Option<Event>| {
        let mut response = None;
        let mut leaked = false;
        let events = event.clone().into_iter().collect();
        run_frame(&ctx, raw_frame(time, events), |ui| {
            let r = canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut card));
            r.response.request_focus();
            if let Some(ev) = &event {
                leaked = ui.input(|i| i.events.contains(ev));
            }
            response = Some(r);
        });
        (response.unwrap(), leaked, store.graph().nodes.len())
    };

    step(0.0, None);
    let (first, leaked_press, nodes_after_press) = step(0.1, Some(press));
    assert!(first.changed);
    assert!(!leaked_press, "initial custom paste key should be consumed");
    assert_eq!(nodes_after_press, 2);

    let (echo, leaked_repeat, nodes_after_repeat) = step(0.2, Some(repeat));
    assert!(!echo.changed);
    assert!(echo.paste_request.is_none());
    assert!(
        !leaked_repeat,
        "repeated custom non-V paste key must hit PasteAction::Echo and be consumed"
    );
    assert_eq!(nodes_after_repeat, 2);

    let (released, leaked_release, nodes_after_release) = step(0.3, Some(release));
    assert!(!released.changed);
    assert!(
        !leaked_release,
        "custom paste key release should be consumed"
    );
    assert_eq!(nodes_after_release, 2);
}
