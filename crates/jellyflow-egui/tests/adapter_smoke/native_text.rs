use egui::{Color32, Event, Key, Modifiers, PointerButton, Rect, Shape, pos2, vec2};
use jellyflow::{CanvasEvent, CanvasPoint, CanvasSize, Graph, GraphStore, Node, TextDragPolicy};
use jellyflow_egui::{CanvasAppearance, FlowCanvasCallbacks, FlowCanvasState, NodeRenderContext};

use super::support::{
    button, copied_text, key, raw_frame, run_frame, step_split_canvases, store_with_graph_clipboard,
};

#[test]
fn drag_card_unless_editing_lets_an_editor_select_text() {
    let mut graph: Graph = Graph::new();
    let initial = CanvasPoint::new(75.0, 110.0);
    let node = graph
        .add_node(Node::new("note", initial, ()).with_fixed_size(CanvasSize::new(280.0, 75.0)));
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default().with_spatial_preset();
    assert_eq!(
        canvas.engine.profile().text,
        TextDragPolicy::DragCardUnlessEditing
    );
    let egui = egui::Context::default();
    let step = |canvas: &mut FlowCanvasState, store: &mut GraphStore, time, events| {
        let mut extent = Rect::NOTHING;
        run_frame(&egui, raw_frame(time, events), |ui| {
            let mut draw = |ui: &mut egui::Ui, _: &GraphStore, ctx: &mut NodeRenderContext<'_>| {
                extent = ctx
                    .selectable_text(ui, "This is the selected passage from a study note.")
                    .rect;
            };
            canvas.show(ui, store, &mut FlowCanvasCallbacks::new(&mut draw));
        });
        extent
    };
    let extent = step(&mut canvas, &mut store, 0.0, Vec::new());
    let start = extent.left_center() + vec2(6.0, 0.0);
    let end = start + vec2(85.0, 40.0);
    step(
        &mut canvas,
        &mut store,
        0.1,
        vec![Event::PointerMoved(start), button(start, true)],
    );
    step(&mut canvas, &mut store, 0.2, vec![Event::PointerMoved(end)]);
    step(&mut canvas, &mut store, 0.3, vec![button(end, false)]);
    let moved = initial + CanvasPoint::new(85.0, 40.0);
    assert_eq!(store.graph().nodes[&node].pos, moved);
    let text_selection = egui.plugin::<egui::text_selection::LabelSelectionState>();
    assert!(!text_selection.lock().has_selection());

    canvas.set_editing_node(Some(node));
    let extent = step(&mut canvas, &mut store, 0.4, Vec::new());
    let start = extent.left_center() + vec2(6.0, 0.0);
    let end = start + vec2(85.0, 0.0);
    step(
        &mut canvas,
        &mut store,
        0.5,
        vec![Event::PointerMoved(start), button(start, true)],
    );
    step(&mut canvas, &mut store, 0.6, vec![Event::PointerMoved(end)]);
    step(&mut canvas, &mut store, 0.7, vec![button(end, false)]);
    assert_eq!(store.graph().nodes[&node].pos, moved);
    assert!(text_selection.lock().has_selection());
}

#[test]
fn selectable_text_and_nodrag_buttons_do_not_drag_or_select_parent_card() {
    let mut graph: Graph = Graph::new();
    let card = graph.add_node(
        Node::new("card", CanvasPoint::new(80.0, 80.0), ())
            .with_sizing(jellyflow::NodeSizing::fixed_width(240.0)),
    );
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default()
        .with_mindmap_preset()
        .with_appearance(
            CanvasAppearance::default().with_background(jellyflow::CanvasBackground::none()),
        );
    let mut profile = *canvas.engine.profile();
    profile.text = TextDragPolicy::SelectText;
    canvas.engine.set_profile(profile);
    let egui = egui::Context::default();

    struct StepOut {
        header: Rect,
        excerpt: Rect,
        btn: Rect,
        clicked: bool,
    }

    fn step_card(
        egui: &egui::Context,
        canvas: &mut FlowCanvasState,
        store: &mut GraphStore,
        time: f64,
        events: Vec<Event>,
    ) -> StepOut {
        let mut out = StepOut {
            header: Rect::NOTHING,
            excerpt: Rect::NOTHING,
            btn: Rect::NOTHING,
            clicked: false,
        };
        let mut draw = |ui: &mut egui::Ui, _: &GraphStore, ctx: &mut NodeRenderContext<'_>| {
            egui::Frame::new().inner_margin(8.0).show(ui, |ui| {
                ui.set_width(224.0);
                let h = ctx.label(ui, "Drag Header Title");
                out.header = h.rect;
                let ex = ctx.selectable_text(ui, "Selectable quote excerpt text inside card.");
                out.excerpt = ex.rect;
                let btn = ui.button("#Core");
                ctx.nodrag(btn.rect);
                out.btn = btn.rect;
                if btn.clicked() {
                    out.clicked = true;
                }
            });
        };
        let mut cb = FlowCanvasCallbacks::new(&mut draw);
        let _ = run_frame(egui, raw_frame(time, events), |ui| {
            canvas.show(ui, store, &mut cb);
        });
        out
    }

    // Frame 0 measures card and populates `last_nodrag_rects`.
    let f0 = step_card(&egui, &mut canvas, &mut store, 0.0, Vec::new());
    assert!(f0.header.is_positive());
    assert!(f0.excerpt.is_positive());
    assert!(f0.btn.is_positive());
    let initial_pos = store.graph().nodes[&card].pos;

    // 1. Clicking a `nodrag` button triggers the button WITHOUT selecting or dragging the card.
    let _ = step_card(
        &egui,
        &mut canvas,
        &mut store,
        0.05,
        vec![
            Event::PointerMoved(f0.btn.center()),
            Event::PointerButton {
                pos: f0.btn.center(),
                button: PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
        ],
    );
    let f2 = step_card(
        &egui,
        &mut canvas,
        &mut store,
        0.10,
        vec![Event::PointerButton {
            pos: f0.btn.center(),
            button: PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        }],
    );
    assert!(f2.clicked, "nodrag button must fire click");
    assert!(
        canvas.engine.view().selection().is_empty(),
        "clicking a nodrag child button must not select the parent card"
    );
    assert_eq!(store.graph().nodes[&card].pos, initial_pos);

    // 2. Dragging across `selectable_text` selects text WITHOUT dragging the card.
    let sel_start = pos2(f0.excerpt.left() + 4.0, f0.excerpt.center().y);
    let sel_end = pos2(f0.excerpt.right() - 4.0, f0.excerpt.center().y);
    let _ = step_card(
        &egui,
        &mut canvas,
        &mut store,
        0.15,
        vec![
            Event::PointerMoved(sel_start),
            Event::PointerButton {
                pos: sel_start,
                button: PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
        ],
    );
    let _ = step_card(
        &egui,
        &mut canvas,
        &mut store,
        0.20,
        vec![Event::PointerMoved(sel_end)],
    );
    let _ = step_card(
        &egui,
        &mut canvas,
        &mut store,
        0.25,
        vec![Event::PointerButton {
            pos: sel_end,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        }],
    );
    assert_eq!(
        store.graph().nodes[&card].pos,
        initial_pos,
        "dragging selectable excerpt text must not move the parent card"
    );
    assert!(
        egui.plugin::<egui::text_selection::LabelSelectionState>()
            .lock()
            .has_selection(),
        "dragging across selectable_text must produce an active egui text selection"
    );

    // 3. Pressing Escape clears the active text selection first.
    let _ = step_card(
        &egui,
        &mut canvas,
        &mut store,
        0.30,
        vec![Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
    assert!(
        !egui
            .plugin::<egui::text_selection::LabelSelectionState>()
            .lock()
            .has_selection(),
        "Escape must clear active label text selection"
    );

    // 4. Dragging the non-selectable header label moves the card cleanly.
    let drag_start = f0.header.center();
    let drag_end = drag_start + vec2(60.0, 40.0);
    let _ = step_card(
        &egui,
        &mut canvas,
        &mut store,
        0.35,
        vec![
            Event::PointerMoved(drag_start),
            Event::PointerButton {
                pos: drag_start,
                button: PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
        ],
    );
    let _ = step_card(
        &egui,
        &mut canvas,
        &mut store,
        0.40,
        vec![Event::PointerMoved(drag_end)],
    );
    let _ = step_card(
        &egui,
        &mut canvas,
        &mut store,
        0.45,
        vec![Event::PointerButton {
            pos: drag_end,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        }],
    );
    let moved_pos = store.graph().nodes[&card].pos;
    assert!(
        (moved_pos.x - (initial_pos.x + 60.0)).abs() < 2.0
            && (moved_pos.y - (initial_pos.y + 40.0)).abs() < 2.0,
        "dragging card header must move node by (60, 40), got {moved_pos:?} from {initial_pos:?}"
    );
}

#[test]
fn select_when_selected_arbitrates_stationary_hover_and_scopes_native_selection() {
    let ctx = egui::Context::default();
    let mut canvases = [FlowCanvasState::default(), FlowCanvasState::default()];
    let mut stores = [store_with_graph_clipboard(), store_with_graph_clipboard()];
    for canvas in &mut canvases {
        let mut profile = *canvas.engine.profile();
        profile.text = TextDragPolicy::SelectWhenSelected;
        canvas.engine.set_profile(profile);
    }
    let mut step = |time, events, mods| {
        let mut input = raw_frame(time, events);
        input.events.insert(0, Event::ModifiersChanged(mods));
        let mut text = Rect::NOTHING;
        let mut ids = [egui::Id::NULL; 2];
        let mut copied = [false; 2];
        let out = run_frame(&ctx, input, |ui| {
            for (i, (canvas, store)) in canvases.iter_mut().zip(&mut stores).enumerate() {
                let mut child = ui.new_child(egui::UiBuilder::new().id_salt(i).max_rect(
                    Rect::from_min_size(pos2(i as f32 * 320., 0.), vec2(320., 480.)),
                ));
                let mut draw =
                    |ui: &mut egui::Ui, _: &GraphStore, node: &mut NodeRenderContext<'_>| {
                        let r = node.selectable_text(ui, "Select this excerpt");
                        if i == 0 {
                            text = r.rect;
                        }
                    };
                let r = canvas.show(&mut child, store, &mut FlowCanvasCallbacks::new(&mut draw));
                ids[i] = r.response.id;
                copied[i] = r.events.contains(&CanvasEvent::ClipboardCopied);
            }
        });
        (
            text,
            out.platform_output.cursor_icon,
            canvases.each_ref().map(|c| c.has_text_selection(&ctx)),
            ids,
            copied,
        )
    };
    let (text, _, _, ids, _) = step(0., vec![], Modifiers::NONE);
    let start = text.left_center() + vec2(3., 0.);
    let end = text.right_center() - vec2(3., 0.);
    assert_ne!(
        step(0.1, vec![Event::PointerMoved(start)], Modifiers::NONE).1,
        egui::CursorIcon::Text
    );
    step(
        0.2,
        vec![button(start, true), button(start, false)],
        Modifiers::NONE,
    );
    assert_eq!(step(0.3, vec![], Modifiers::NONE).1, egui::CursorIcon::Text);
    for mods in [Modifiers::SHIFT, Modifiers::COMMAND] {
        assert_ne!(
            step(0.4, vec![Event::ModifiersChanged(mods)], mods).1,
            egui::CursorIcon::Text
        );
    }
    step(
        0.5,
        vec![
            Event::ModifiersChanged(Modifiers::NONE),
            button(start, true),
        ],
        Modifiers::NONE,
    );
    step(0.6, vec![Event::PointerMoved(end)], Modifiers::NONE);
    assert_eq!(
        step(0.7, vec![button(end, false)], Modifiers::NONE).2,
        [true, false]
    );
    assert_eq!(
        step(0.8, vec![Event::Copy], Modifiers::NONE).4,
        [false, false]
    );
    ctx.memory_mut(|m| m.request_focus(ids[1]));
    assert_eq!(
        step(
            0.9,
            vec![key(Key::Escape, Modifiers::NONE, true)],
            Modifiers::NONE
        )
        .2,
        [true, false]
    );
    ctx.memory_mut(|m| m.request_focus(ids[0]));
    assert_eq!(
        step(
            1.,
            vec![key(Key::Escape, Modifiers::NONE, true)],
            Modifiers::NONE
        )
        .2,
        [false, false]
    );
}

#[test]
fn drag_across_sibling_canvases_copies_only_origin_text() {
    let ctx = egui::Context::default();
    let mut canvases = [FlowCanvasState::default(), FlowCanvasState::default()];
    let mut stores = [store_with_graph_clipboard(), store_with_graph_clipboard()];
    for c in &mut canvases {
        let mut profile = *c.engine.profile();
        profile.text = TextDragPolicy::SelectText;
        c.engine.set_profile(profile);
    }
    let mut step = |time, events| {
        let mut labels = [Rect::NOTHING; 2];
        let out = run_frame(&ctx, raw_frame(time, events), |ui| {
            for (i, (canvas, store)) in canvases.iter_mut().zip(&mut stores).enumerate() {
                let mut child = ui.new_child(egui::UiBuilder::new().id_salt(i).max_rect(
                    Rect::from_min_size(pos2(i as f32 * 320., 0.), vec2(320., 480.)),
                ));
                let mut draw =
                    |ui: &mut egui::Ui, _: &GraphStore, node: &mut NodeRenderContext<'_>| {
                        labels[i] = node
                            .selectable_text(ui, ["Alpha origin", "Sibling only"][i])
                            .rect;
                    };
                canvas.show(&mut child, store, &mut FlowCanvasCallbacks::new(&mut draw));
            }
        });
        (
            labels,
            out.platform_output.commands,
            canvases.each_ref().map(|c| c.has_text_selection(&ctx)),
        )
    };
    let ([a, b], _, _) = step(0., vec![]);
    let start = a.left_center() + vec2(1., 0.);
    let end = b.right_center();
    step(0.1, vec![Event::PointerMoved(start), button(start, true)]);
    step(0.2, vec![Event::PointerMoved(a.right_center())]);
    step(0.3, vec![Event::PointerMoved(end)]);
    assert_eq!(step(0.4, vec![button(end, false)]).2, [true, false]);
    let (_, commands, _) = step(0.5, vec![Event::Copy]);
    let copied: Vec<_> = commands
        .iter()
        .filter_map(|cmd| match cmd {
            egui::OutputCommand::CopyText(text) => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(copied, ["Alpha origin"]);
}

#[test]
fn focused_sibling_observes_fresh_document_and_ime_blocks_until_release() {
    let ctx = egui::Context::default();
    let mut canvases = [FlowCanvasState::default(), FlowCanvasState::default()];
    let mut stores = [store_with_graph_clipboard(), store_with_graph_clipboard()];
    let mut step = |stores: &mut [GraphStore; 2], time, events| {
        step_split_canvases(&ctx, &mut canvases, stores, time, events)
    };
    let id = step(&mut stores, 0., vec![])[1].response.id;
    ctx.memory_mut(|m| m.request_focus(id));
    step(&mut stores, 0.1, vec![]);
    stores[1].reload_graph(stores[1].graph().clone()).unwrap();
    let node = *stores[1].graph().nodes.keys().next().unwrap();
    stores[1].copy_to_clipboard([node]);
    let fresh = step(&mut stores, 0.2, vec![Event::Paste("new".into())]);
    assert_eq!(
        fresh[1].paste_request.as_ref().unwrap().text.as_deref(),
        Some("new")
    );
    step(
        &mut stores,
        0.3,
        vec![
            Event::Ime(egui::ImeEvent::Preedit {
                text: "a".into(),
                active_range_chars: None,
            }),
            key(Key::V, Modifiers::COMMAND, true),
        ],
    );
    step(
        &mut stores,
        0.4,
        vec![Event::Ime(egui::ImeEvent::Commit("a".into()))],
    );
    let up = step(
        &mut stores,
        0.5,
        vec![key(Key::V, Modifiers::COMMAND, false)],
    );
    assert!(!up[1].changed && up[1].paste_request.is_none());
    assert!(
        step(
            &mut stores,
            0.6,
            vec![
                key(Key::V, Modifiers::COMMAND, true),
                key(Key::V, Modifiers::COMMAND, false)
            ]
        )[1]
        .changed
    );
}

#[test]
fn selectable_text_stays_behind_overlapping_button_and_reload_breaks_click() {
    let mut graph = Graph::new();
    let [back, front] = [0, 1].map(|z| {
        graph.add_node(
            Node::new("card", CanvasPoint::new(60. + z as f32 * 50., 80.), ())
                .with_z_index(z)
                .with_fixed_size(CanvasSize::new(170., 45.)),
        )
    });
    let mut store = GraphStore::new(graph);
    let ctx = egui::Context::default();
    let mut canvas = FlowCanvasState::default();
    let mut profile = *canvas.engine.profile();
    profile.text = TextDragPolicy::SelectText;
    canvas.engine.set_profile(profile);
    let mut step = |store: &mut GraphStore, time, events| {
        let mut label = Rect::NOTHING;
        let mut control = Rect::NOTHING;
        let mut clicked = false;
        let out = run_frame(&ctx, raw_frame(time, events), |ui| {
            let mut draw = |ui: &mut egui::Ui, _: &GraphStore, n: &mut NodeRenderContext<'_>| {
                if n.id() == back {
                    ui.painter().rect_filled(n.rect, 3, Color32::DARK_GRAY);
                    let text = n.selectable_text(ui, "Behind the foreground");
                    assert_eq!(text.layer_id, ui.layer_id());
                    label = text.rect;
                } else {
                    ui.painter().rect_filled(n.rect, 3, Color32::DARK_BLUE);
                    if time >= 1. {
                        control = n.rect;
                        return;
                    }
                    let button = ui.add_sized([120., 25.], egui::Button::new("Foreground"));
                    n.nodrag_response(&button);
                    control = button.rect;
                    clicked = button.clicked();
                }
            };
            canvas.show(ui, store, &mut FlowCanvasCallbacks::new(&mut draw));
        });
        let overlap = label.intersect(control);
        assert!(overlap.is_positive());
        (overlap.center(), clicked, out)
    };
    let (p, _, out) = step(&mut store, 0., vec![]);
    let lower = out
        .shapes
        .iter()
        .position(
            |s| matches!(&s.shape, Shape::Text(t) if t.galley.text() == "Behind the foreground"),
        )
        .unwrap();
    let higher = out
        .shapes
        .iter()
        .position(|s| matches!(&s.shape, Shape::Rect(r) if r.fill == Color32::DARK_BLUE))
        .unwrap();
    assert!(lower < higher);
    step(
        &mut store,
        0.1,
        vec![Event::PointerMoved(p), button(p, true)],
    );
    assert!(step(&mut store, 0.2, vec![button(p, false)]).1);
    step(&mut store, 0.6, vec![button(p, true)]);
    store.reload_graph(store.graph().clone()).unwrap();
    assert!(!step(&mut store, 0.7, vec![button(p, false)]).1);
    let p = step(&mut store, 1., vec![]).0;
    step(
        &mut store,
        1.1,
        vec![Event::PointerMoved(p), button(p, true), button(p, false)],
    );
    assert!(canvas.engine.view().selection().nodes.contains(&front));
}

#[test]
fn native_word_line_and_shift_ranges_survive_blur_and_own_cut() {
    for policy in [
        TextDragPolicy::SelectText,
        TextDragPolicy::SelectWhenSelected,
    ] {
        let mut store = store_with_graph_clipboard();
        let id = *store.graph().nodes.keys().next().unwrap();
        let ctx = egui::Context::default();
        let mut canvas = FlowCanvasState::default();
        let mut profile = *canvas.engine.profile();
        profile.text = policy;
        canvas.engine.set_profile(profile);
        canvas.select_node(&store, Some(id));
        let mut step = |time, events| {
            let mut text = Rect::NOTHING;
            let mut response = None;
            let out = run_frame(&ctx, raw_frame(time, events), |ui| {
                let mut draw =
                    |ui: &mut egui::Ui, _: &GraphStore, n: &mut NodeRenderContext<'_>| {
                        text = n.selectable_text(ui, "Alpha beta gamma").rect;
                    };
                let r = canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut draw));
                assert!(!r.events.contains(&CanvasEvent::ClipboardCopied));
                response = Some(r.response.id);
            });
            assert!(canvas.engine.view().selection().nodes.contains(&id));
            assert_eq!(store.graph().nodes.len(), 1);
            (
                text,
                canvas.has_text_selection(&ctx),
                copied_text(&out).map(str::to_owned),
                response.unwrap(),
            )
        };
        let (text, _, _, widget) = step(0., vec![]);
        let p = text.left_center() + vec2(10., 0.);
        let click = || vec![Event::PointerMoved(p), button(p, true), button(p, false)];
        step(0.1, click());
        assert!(step(0.2, click()).1);
        assert_eq!(step(0.21, vec![Event::Copy]).2.as_deref(), Some("Alpha"));
        assert!(step(0.3, click()).1);
        assert_eq!(
            step(0.31, vec![Event::Copy]).2.as_deref(),
            Some("Alpha beta gamma")
        );
        step(1., vec![button(p, true)]);
        step(1.1, vec![Event::PointerMoved(text.center())]);
        assert!(step(1.2, vec![button(text.center(), false)]).1);
        let end = text.right_bottom() - vec2(1., 2.);
        let shift = |pressed| Event::PointerButton {
            pos: end,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::SHIFT,
        };
        assert!(
            step(
                2.,
                vec![
                    Event::ModifiersChanged(Modifiers::SHIFT),
                    Event::PointerMoved(end),
                    shift(true)
                ]
            )
            .1
        );
        step(2.05, vec![shift(false)]);
        let copied = step(
            2.1,
            vec![
                Event::ModifiersChanged(Modifiers::NONE),
                key(Key::C, Modifiers::COMMAND, true),
                Event::Copy,
            ],
        )
        .2
        .unwrap();
        assert!(copied.ends_with("gamma"), "{policy:?}: {copied}");
        assert!(step(2.2, vec![Event::WindowFocused(false)]).1);
        ctx.memory_mut(|m| m.request_focus(widget));
        let cut = step(
            2.3,
            vec![
                Event::WindowFocused(true),
                key(Key::X, Modifiers::COMMAND, true),
                Event::Cut,
            ],
        );
        assert_eq!(cut.2.as_deref(), Some(copied.as_str()));
        assert!(!step(2.4, vec![key(Key::Escape, Modifiers::NONE, true)]).1);
        assert!(
            !ctx.plugin::<egui::text_selection::LabelSelectionState>()
                .lock()
                .has_selection()
        );
    }
}

#[test]
fn unfocused_escape_and_secondary_press_clear_only_local_text_ownership() {
    let ctx = egui::Context::default();
    let child = egui::ViewportId::from_hash_of("second");
    let mut canvases = [FlowCanvasState::default(), FlowCanvasState::default()];
    let mut stores = [store_with_graph_clipboard(), store_with_graph_clipboard()];
    for canvas in &mut canvases {
        let mut profile = *canvas.engine.profile();
        profile.text = TextDragPolicy::SelectText;
        canvas.engine.set_profile(profile);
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
        let mut owned = false;
        run_frame(&ctx, raw, |ui| {
            let mut draw = |ui: &mut egui::Ui, _: &GraphStore, n: &mut NodeRenderContext<'_>| {
                n.selectable_text(ui, "Native text");
            };
            let r = canvases[i].show(ui, &mut stores[i], &mut FlowCanvasCallbacks::new(&mut draw));
            r.response.surrender_focus();
            owned = canvases[i].has_text_selection(&ctx);
        });
        owned
    };
    let start = pos2(62., 87.);
    let end = pos2(111., 87.);
    for (i, time) in [(1, 0.), (0, 1.), (0, 2.)] {
        step(i, time, vec![]);
        step(
            i,
            time + 0.1,
            vec![Event::PointerMoved(start), button(start, true)],
        );
        step(i, time + 0.2, vec![Event::PointerMoved(end)]);
        assert!(step(i, time + 0.3, vec![button(end, false)]));
        if i == 0 {
            let clear = if time == 1. {
                key(Key::Escape, Modifiers::NONE, true)
            } else {
                Event::PointerButton {
                    pos: pos2(350., 300.),
                    button: PointerButton::Secondary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                }
            };
            step(0, time + 0.4, vec![clear]);
            assert!(!step(0, time + 0.5, vec![]));
            assert!(step(1, time + 0.6, vec![]));
        }
    }
}

#[test]
fn sibling_cards_keep_drag_local_and_graph_paste_clears_native_range() {
    let ctx = egui::Context::default();
    let mut graph = Graph::new();
    let [left, _] = [60., 320.].map(|x| {
        graph.add_node(
            Node::new("card", CanvasPoint::new(x, 80.), ())
                .with_fixed_size(CanvasSize::new(160., 60.)),
        )
    });
    let mut store = GraphStore::new(graph);
    assert!(store.copy_to_clipboard([left]));
    let mut canvas = FlowCanvasState::default();
    let mut profile = *canvas.engine.profile();
    profile.text = TextDragPolicy::SelectText;
    canvas.engine.set_profile(profile);
    let mut step = |time, events| {
        let mut labels = [Rect::NOTHING; 2];
        let out = run_frame(&ctx, raw_frame(time, events), |ui| {
            let mut draw = |ui: &mut egui::Ui, _: &GraphStore, n: &mut NodeRenderContext<'_>| {
                let i = usize::from(n.id() != left);
                labels[i] = n.selectable_text(ui, ["Origin", "Other"][i]).rect;
            };
            canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut draw));
        });
        (labels, copied_text(&out).map(str::to_owned))
    };
    let [a, b] = step(0., vec![]).0;
    let start = a.left_center() + vec2(1., 0.);
    step(0.1, vec![Event::PointerMoved(start), button(start, true)]);
    step(0.2, vec![Event::PointerMoved(a.right_center())]);
    step(0.3, vec![Event::PointerMoved(b.center())]);
    step(0.4, vec![button(b.center(), false)]);
    assert_eq!(step(0.5, vec![Event::Copy]).1.as_deref(), Some("Origin"));
    step(0.6, vec![Event::Paste(String::new())]);
    assert_eq!(store.graph().nodes.len(), 3);
    assert!(!canvas.has_text_selection(&ctx));
    assert!(
        !ctx.plugin::<egui::text_selection::LabelSelectionState>()
            .lock()
            .has_selection()
    );
}
