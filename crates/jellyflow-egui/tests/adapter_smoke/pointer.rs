use egui::{Event, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Sense, Vec2, pos2, vec2};
use jellyflow::{CanvasEvent, CanvasPoint, CanvasSize, Graph, GraphStore, Node};
use jellyflow_egui::{
    CanvasAppearance, FlowCanvasCallbacks, FlowCanvasState, GridStyle, MiniMapPlacement,
    NodeRenderContext,
};

use super::support::{
    button, card, key, raw_frame, run_frame, step_canvas, store_with_graph_clipboard,
};

#[test]
fn lost_capture_and_window_focus_cancel_a_drag_without_committing() {
    let mut store = GraphStore::default();
    let initial = CanvasPoint::new(80.0, 100.0);
    let node = store
        .add_node(Node::new("card", initial, ()).with_fixed_size(CanvasSize::new(140.0, 80.0)))
        .unwrap();
    let mut canvas = FlowCanvasState::default();
    let egui = egui::Context::default();
    let start = pos2(120.0, 135.0);
    let end = pos2(350.0, 315.0);
    let revisions = store.revisions();
    step_canvas(&egui, &mut canvas, &mut store, 0.0, Vec::new());
    for (i, lose_focus) in [false, true].into_iter().enumerate() {
        let time = (i + 1) as f64;
        step_canvas(
            &egui,
            &mut canvas,
            &mut store,
            time,
            vec![button(start, true)],
        );
        step_canvas(
            &egui,
            &mut canvas,
            &mut store,
            time + 0.1,
            vec![Event::PointerMoved(end)],
        );
        assert!(
            canvas
                .engine
                .presentation(&store)
                .dragging_nodes
                .contains(&node)
        );
        let mut events = vec![button(end, false)];
        if lose_focus {
            events.insert(0, Event::WindowFocused(false));
        }
        run_frame(&egui, raw_frame(time + 0.2, events), |ui| {
            if !lose_focus {
                ui.ctx().set_dragged_id(egui::Id::unique("other-widget"));
            }
            let response = canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut card));
            assert!(!response.changed);
            assert!(
                !response
                    .events
                    .iter()
                    .any(|e| matches!(e, CanvasEvent::DropCommitted { .. }))
            );
        });
        egui.stop_dragging();
        assert!(canvas.engine.captured_button().is_none());
        assert_eq!(store.graph().nodes[&node].pos, initial);
        assert_eq!(store.revisions(), revisions);
    }
}

#[test]
fn only_the_focused_canvas_consumes_delete_and_undo() {
    let egui = egui::Context::default();
    let mut canvases = [FlowCanvasState::default(), FlowCanvasState::default()];
    let mut stores = [GraphStore::default(), GraphStore::default()];
    let ids: Vec<_> = stores
        .iter_mut()
        .map(|store| {
            store
                .add_node(
                    Node::new("card", CanvasPoint::new(60.0, 80.0), ())
                        .with_fixed_size(CanvasSize::new(140.0, 80.0)),
                )
                .unwrap()
        })
        .collect();
    let mut step = |time, events| {
        let mut changed = [false; 2];
        run_frame(&egui, raw_frame(time, events), |ui| {
            for (column, (canvas, store)) in canvases.iter_mut().zip(&mut stores).enumerate() {
                let min = pos2(320.0 * column as f32, 0.0);
                let mut child = ui.new_child(
                    egui::UiBuilder::new()
                        .id_salt(column)
                        .max_rect(Rect::from_min_size(min, vec2(320.0, 480.0))),
                );
                changed[column] = canvas
                    .show(&mut child, store, &mut FlowCanvasCallbacks::new(&mut card))
                    .changed;
            }
        });
        let present = [
            stores[0].graph().nodes.contains_key(&ids[0]),
            stores[1].graph().nodes.contains_key(&ids[1]),
        ];
        (changed, present)
    };
    step(0.0, Vec::new());
    let right = pos2(415.0, 110.0);
    let left = pos2(95.0, 110.0);
    for (index, click) in [right, left].into_iter().enumerate() {
        let time = f64::from(index as u32) * 0.5;
        step(
            time + 0.05,
            vec![
                Event::PointerMoved(click),
                button(click, true),
                button(click, false),
            ],
        );
    }
    let (changed, present) = step(
        0.7,
        vec![
            Event::PointerMoved(right),
            key(Key::Delete, Modifiers::NONE, true),
        ],
    );
    assert_eq!(changed, [true, false]);
    assert_eq!(present, [false, true]);
    assert!(!egui.input(|i| i.key_pressed(Key::Delete)));
    let (changed, present) = step(0.8, vec![key(Key::Z, Modifiers::COMMAND, true)]);
    assert_eq!(changed, [true, false]);
    assert_eq!(present, [true, true]);
    assert!(!egui.input(|i| i.key_pressed(Key::Z)));
    let (changed, present) = step(
        0.9,
        vec![
            button(right, true),
            key(Key::Delete, Modifiers::NONE, true),
            button(right, false),
        ],
    );
    assert_eq!(changed, [false, true]);
    assert_eq!(present, [true, false]);
}

#[test]
fn unfocused_canvas_pauses_layout_animation_without_scheduling_repaints() {
    let ctx = egui::Context::default();
    let mut store = store_with_graph_clipboard();
    let node = *store.graph().nodes.keys().next().unwrap();
    let mut canvas = FlowCanvasState::default();
    let step = |canvas: &mut FlowCanvasState, store: &mut GraphStore, time, focused| {
        let mut raw = raw_frame(time, Vec::new());
        raw.focused = focused;
        let out = run_frame(&ctx, raw, |ui| {
            canvas.show(ui, store, &mut FlowCanvasCallbacks::new(&mut card));
        });
        out.viewport_output[&egui::ViewportId::ROOT].repaint_delay
    };
    step(&mut canvas, &mut store, 0.0, true);
    let before = canvas.capture_layout_snapshot(&store);
    store
        .move_nodes([(node, CanvasPoint::new(260.0, 220.0))])
        .unwrap();
    assert!(canvas.animate_layout_from(&before, &store));
    assert!(step(&mut canvas, &mut store, 0.02, true).is_zero());
    let paused = canvas.engine.presentation(&store).node_visual_overrides[&node];
    step(&mut canvas, &mut store, 0.1, false);
    step(&mut canvas, &mut store, 0.2, false);
    let delay = step(&mut canvas, &mut store, 0.3, false);
    assert!(
        delay.as_secs_f32() > 1.0,
        "unfocused canvas repainted in {delay:?}"
    );
    assert!(canvas.engine.needs_tick());
    assert_eq!(
        canvas.engine.presentation(&store).node_visual_overrides[&node],
        paused
    );

    assert!(step(&mut canvas, &mut store, 0.4, true).is_zero());
    for frame in 1..=10 {
        step(&mut canvas, &mut store, 0.4 + f64::from(frame) * 0.05, true);
    }
    assert!(!canvas.engine.needs_tick());
}

#[test]
fn nodrag_response_fuzzy_edge_click_aligns_with_egui_interact_radius() {
    let mut graph: Graph = Graph::new();
    let _card = graph.add_node(
        Node::new("card", CanvasPoint::new(80.0, 80.0), ())
            .with_sizing(jellyflow::NodeSizing::fixed_width(220.0)),
    );
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default().with_mindmap_preset();
    let egui = egui::Context::default();

    let mut run_step = |time: f64, events: Vec<Event>| -> (Rect, bool) {
        let mut btn_rect = Rect::NOTHING;
        let mut clicked = false;
        let mut draw = |ui: &mut egui::Ui, _: &GraphStore, ctx: &mut NodeRenderContext<'_>| {
            egui::Frame::new().inner_margin(8.0).show(ui, |ui| {
                ui.set_width(200.0);
                let _ = ctx.label(ui, "Header");
                let btn = ui.small_button("− Fold");
                ctx.nodrag_response(&btn);
                btn_rect = btn.rect;
                if btn.clicked() {
                    clicked = true;
                }
                ui.add_space(12.0);
            });
        };
        let mut cb = FlowCanvasCallbacks::new(&mut draw);
        let _ = run_frame(&egui, raw_frame(time, events), |ui| {
            canvas.show(ui, &mut store, &mut cb);
        });
        (btn_rect, clicked)
    };

    let (btn_rect, _) = run_step(0.0, Vec::new());
    assert!(btn_rect.is_positive());

    // Click 3px below the visual bottom edge of `− Fold`: outside `btn_rect`,
    // yet inside egui's default 5px `interact_radius`.
    let edge_pt = pos2(btn_rect.center().x, btn_rect.bottom() + 3.0);
    assert!(!btn_rect.contains(edge_pt));
    let _ = run_step(
        0.05,
        vec![
            Event::PointerMoved(edge_pt),
            Event::PointerButton {
                pos: edge_pt,
                button: PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
        ],
    );
    let (_, clicked) = run_step(
        0.10,
        vec![Event::PointerButton {
            pos: edge_pt,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        }],
    );
    assert!(
        clicked,
        "clicking 3px below − Fold within interact_radius must trigger the button click"
    );
    assert!(
        canvas.engine.view().selection().is_empty(),
        "fuzzy edge click on − Fold must not leak selection onto the parent card"
    );
}

#[test]
fn double_click_defers_to_release_cancels_on_drag_and_minimap_hides_in_narrow_viewport() {
    let mut graph: Graph = Graph::new();
    let card = graph.add_node(
        Node::new("card", CanvasPoint::new(100.0, 100.0), ())
            .with_fixed_size(CanvasSize::new(140.0, 70.0)),
    );
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default().with_appearance(
        CanvasAppearance::default()
            .with_grid(GridStyle::None)
            .with_minimap(MiniMapPlacement::BottomRight)
            .with_minimap_style(
                jellyflow_egui::MiniMapStyle::egui_defaults()
                    .with_min_viewport(jellyflow::ViewSize::new(560.0, 300.0)),
            ),
    );
    let egui = egui::Context::default();

    let run_sized = |canvas: &mut FlowCanvasState,
                     store: &mut GraphStore,
                     time: f64,
                     size: Vec2,
                     events: Vec<Event>|
     -> Vec<CanvasEvent> {
        let mut draw = |ui: &mut egui::Ui, _: &GraphStore, ctx: &mut NodeRenderContext<'_>| {
            ui.allocate_exact_size(vec2(140.0, 70.0) * ctx.zoom, Sense::hover());
        };
        let mut out_events = Vec::new();
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            time: Some(time),
            events,
            ..Default::default()
        };
        let _ = run_frame(&egui, raw, |ui| {
            let mut cb = FlowCanvasCallbacks::new(&mut draw);
            out_events = canvas.show(ui, store, &mut cb).events;
        });
        out_events
    };

    // Frame 0 measures card in wide 640x480 viewport.
    let _ = run_sized(&mut canvas, &mut store, 0.0, vec2(640.0, 480.0), Vec::new());

    // 1. Rapid double-click followed by a drag (>= 4px) moves the card and must NOT emit NodeDoubleClicked.
    let p = pos2(150.0, 130.0);
    let _ = run_sized(
        &mut canvas,
        &mut store,
        0.05,
        vec2(640.0, 480.0),
        vec![
            Event::PointerMoved(p),
            Event::PointerButton {
                pos: p,
                button: PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
            Event::PointerButton {
                pos: p,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            },
        ],
    );
    let ev_down = run_sized(
        &mut canvas,
        &mut store,
        0.15,
        vec2(640.0, 480.0),
        vec![Event::PointerButton {
            pos: p,
            button: PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        }],
    );
    let is_card_dbl = |events: &[CanvasEvent]| {
        events
            .iter()
            .any(|e| matches!(e, CanvasEvent::NodeDoubleClicked { node, .. } if *node == card))
    };
    assert!(
        !is_card_dbl(&ev_down),
        "double-click must not fire prematurely on mouse_down"
    );
    let p_drag = pos2(180.0, 150.0);
    let ev_drag = run_sized(
        &mut canvas,
        &mut store,
        0.20,
        vec2(640.0, 480.0),
        vec![
            Event::PointerMoved(p_drag),
            Event::PointerButton {
                pos: p_drag,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            },
        ],
    );
    assert!(
        !is_card_dbl(&ev_drag),
        "double-click that transitions into a drag must cancel NodeDoubleClicked"
    );
    assert_eq!(
        store.graph().nodes[&card].pos,
        CanvasPoint::new(130.0, 120.0)
    );

    // 2. Clean non-drag double-click fires NodeDoubleClicked strictly on release.
    let p2 = pos2(180.0, 150.0);
    let _ = run_sized(
        &mut canvas,
        &mut store,
        1.00,
        vec2(640.0, 480.0),
        vec![
            Event::PointerMoved(p2),
            Event::PointerButton {
                pos: p2,
                button: PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
            Event::PointerButton {
                pos: p2,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            },
        ],
    );
    let ev_press2 = run_sized(
        &mut canvas,
        &mut store,
        1.10,
        vec2(640.0, 480.0),
        vec![Event::PointerButton {
            pos: p2,
            button: PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        }],
    );
    assert!(!is_card_dbl(&ev_press2));
    let ev_rel2 = run_sized(
        &mut canvas,
        &mut store,
        1.15,
        vec2(640.0, 480.0),
        vec![Event::PointerButton {
            pos: p2,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        }],
    );
    assert!(
        is_card_dbl(&ev_rel2),
        "clean double-click must emit NodeDoubleClicked on release: {ev_rel2:?}"
    );

    // 3. Narrow viewport (500x480 < 560x300) auto-hides the minimap so bottom-right clicks do not pan.
    let vp_before = canvas.engine.viewport();
    let mm_narrow_click = pos2(440.0, 420.0);
    let _ = run_sized(
        &mut canvas,
        &mut store,
        1.30,
        vec2(500.0, 480.0),
        vec![
            Event::PointerMoved(mm_narrow_click),
            Event::PointerButton {
                pos: mm_narrow_click,
                button: PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
            Event::PointerButton {
                pos: mm_narrow_click,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            },
        ],
    );
    assert_eq!(
        canvas.engine.viewport(),
        vp_before,
        "hidden minimap in narrow viewport must not intercept bottom-right clicks"
    );

    // Wide viewport (640x480 >= 560x300) displays minimap and intercepts bottom-right clicks to pan.
    let mm_wide_click = pos2(580.0, 430.0);
    let _ = run_sized(
        &mut canvas,
        &mut store,
        1.40,
        vec2(640.0, 480.0),
        vec![
            Event::PointerMoved(mm_wide_click),
            Event::PointerButton {
                pos: mm_wide_click,
                button: PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
            Event::PointerButton {
                pos: mm_wide_click,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            },
        ],
    );
    assert_ne!(
        canvas.engine.viewport(),
        vp_before,
        "visible minimap in wide viewport must pan on bottom-right click"
    );
}
