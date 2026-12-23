use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, Sense, Vec2, pos2, vec2};
use jellyflow::{
    ApplyOutcome, BranchSide, CanvasEvent, CanvasPoint, CanvasSize, Edge, EdgeAnchor, EdgeKind,
    EmphasisMode, Graph, GraphStore, Node, ViewportTransform, ViewportTransition,
};
use jellyflow_egui::{FlowCanvasCallbacks, FlowCanvasState, NodeRenderContext, ScreenOverlay};

use super::support::{
    assert_point, card, raw_frame, run_frame, step_canvas, store_with_graph_clipboard,
    viewport_changes,
};

#[test]
fn back_to_content_finds_a_visible_card_when_a_full_fit_would_land_in_a_gap() {
    let mut graph: Graph = Graph::new();
    let near = CanvasPoint::new(12_000.0, 1_500.0);
    for pos in [near, CanvasPoint::new(50_000.0, 1_500.0)] {
        graph.add_node(Node::new("card", pos, ()).with_fixed_size(CanvasSize::new(140.0, 80.0)));
    }
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default();
    let egui = egui::Context::default();
    step_canvas(&egui, &mut canvas, &mut store, 0.0, Vec::new());
    assert!(!canvas.has_visible_nodes(&store));
    assert!(canvas.is_content_offscreen(&store));
    assert!(canvas.back_to_content(&store, 32.0, None));
    assert!(canvas.has_visible_nodes(&store));
    assert!(!canvas.is_content_offscreen(&store));
    let point = canvas
        .engine
        .viewport()
        .screen_point_for_canvas(near)
        .unwrap();
    assert!(point.x > 0.0 && point.x < 640.0 && point.y > 0.0 && point.y < 480.0);

    let empty: GraphStore = GraphStore::default();
    assert!(!canvas.has_visible_nodes(&empty));
    assert!(!canvas.is_content_offscreen(&empty));
    assert!(!canvas.back_to_content(&empty, 32.0, None));
}

#[test]
fn layer_2c_chrome_f2_edit_history_bookmarks_and_branch_unfold() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(
        Node::new("card", CanvasPoint::new(80.0, 80.0), ())
            .with_fixed_size(CanvasSize::new(140.0, 60.0)),
    );
    let mut child_node = Node::new("card", CanvasPoint::new(300.0, 80.0), ())
        .with_fixed_size(CanvasSize::new(140.0, 60.0));
    child_node.branch_parent = Some(root);
    child_node.branch_side = BranchSide::Right;
    let child = graph.add_node(child_node);
    let edge = graph.add_edge(Edge::between_nodes(root, child).with_kind(EdgeKind::Structural));

    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default().with_mindmap_preset();
    canvas.select_node(&store, Some(root));

    let egui = egui::Context::default();
    let mut saw_selection_overlay = false;
    let mut clamped_overlay_rect = None;
    let mut saw_edge_action = false;
    let mut draw = |ui: &mut egui::Ui, _: &GraphStore, ctx: &mut NodeRenderContext<'_>| {
        ui.allocate_exact_size(vec2(140.0, 60.0) * ctx.zoom, Sense::hover());
    };
    let mut sel_render =
        |_ui: &mut egui::Ui, _: &GraphStore, ctx: jellyflow_egui::SelectionOverlayContext| {
            saw_selection_overlay = !ctx.selected_nodes.is_empty();
            clamped_overlay_rect = Some(ctx.rect);
        };
    let mut edge_render =
        |_ui: &mut egui::Ui, _: &GraphStore, ctx: jellyflow_egui::EdgeHoverActionContext| {
            if ctx.edge == edge {
                saw_edge_action = true;
            }
        };

    let _ = run_frame(&egui, raw_frame(0.0, Vec::new()), |ui| {
        let mut cb = FlowCanvasCallbacks::new(&mut draw);
        cb.selection_overlay = Some(ScreenOverlay::new(vec2(160.0, 28.0), &mut sel_render));
        cb.edge_hover_action = Some(ScreenOverlay::new(vec2(24.0, 24.0), &mut edge_render));
        canvas.show(ui, &mut store, &mut cb);
    });
    assert!(saw_selection_overlay);
    let r = clamped_overlay_rect.expect("selection overlay rect");
    assert!(r.left() >= 0.0 && r.top() >= 0.0 && r.right() <= 640.0 && r.bottom() <= 480.0);

    // Hover midpoint of edge -> Layer 2C edge_hover_action renders.
    let _ = run_frame(
        &egui,
        raw_frame(0.05, vec![Event::PointerMoved(pos2(260.0, 110.0))]),
        |ui| {
            let mut cb = FlowCanvasCallbacks::new(&mut draw);
            cb.edge_hover_action = Some(ScreenOverlay::new(vec2(24.0, 24.0), &mut edge_render));
            canvas.show(ui, &mut store, &mut cb);
        },
    );
    assert!(saw_edge_action);

    // F2 requests an editor. Only mounting it pauses canvas shortcuts.
    let mut edit_events = Vec::new();
    let _ = run_frame(
        &egui,
        raw_frame(
            0.10,
            vec![
                Event::PointerButton {
                    pos: pos2(120.0, 100.0),
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
                Event::PointerButton {
                    pos: pos2(120.0, 100.0),
                    button: PointerButton::Primary,
                    pressed: false,
                    modifiers: Modifiers::NONE,
                },
                Event::Key {
                    key: Key::F2,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                },
            ],
        ),
        |ui| {
            let mut cb = FlowCanvasCallbacks::new(&mut draw);
            edit_events = canvas.show(ui, &mut store, &mut cb).events;
        },
    );
    assert!(edit_events.contains(&CanvasEvent::EditRequested(root)));
    assert_eq!(canvas.editing_node(), None);
    canvas.set_editing_node(Some(root));
    assert_eq!(canvas.editing_node(), Some(root));

    // Delete while inline editing must NOT delete the node.
    let _ = run_frame(
        &egui,
        raw_frame(
            0.15,
            vec![Event::Key {
                key: Key::Delete,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
        ),
        |ui| {
            let mut cb = FlowCanvasCallbacks::new(&mut draw);
            canvas.show(ui, &mut store, &mut cb);
        },
    );
    assert!(store.graph().nodes.contains_key(&root));

    // Escape ends inline edit cleanly.
    let _ = run_frame(
        &egui,
        raw_frame(
            0.20,
            vec![Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
        ),
        |ui| {
            let mut cb = FlowCanvasCallbacks::new(&mut draw);
            canvas.show(ui, &mut store, &mut cb);
        },
    );
    assert_eq!(canvas.editing_node(), None);

    // Camera history & bookmarks + Alt+Left navigation.
    let bm = canvas.capture_bookmark("Start");
    let shifted = ViewportTransform::new(CanvasPoint::new(150.0, 60.0), 1.25).unwrap();
    canvas.navigate_to(shifted, Some(ViewportTransition::millis(180)));
    assert!(canvas.can_navigate_back());
    assert!(canvas.navigate_back(None));
    assert!(canvas.can_navigate_forward());
    canvas.restore_bookmark(&store, &bm, None);
    assert_eq!(canvas.engine.viewport(), bm.viewport);

    // Branch fold + unfold triggers spawn animation.
    assert!(canvas.toggle_view_collapsed(&store, root));
    assert!(!canvas.engine.view().is_node_effectively_visible(child));
    assert!(canvas.diagnostics().needs_tick.exit_ghost_animation);
    for i in 1..=8 {
        super::support::step_canvas(&egui, &mut canvas, &mut store, 0.5 + i as f64 * 0.1, vec![]);
    }
    assert!(!canvas.diagnostics().needs_tick.exit_ghost_animation);
    assert!(canvas.toggle_view_collapsed(&store, root));
    assert!(canvas.engine.view().is_node_effectively_visible(child));
    assert!(canvas.engine.needs_tick());

    // Emphasis + atomic Mute/Lock + DissolveNode helpers.
    canvas.set_emphasis_mode(EmphasisMode::custom_nodes([root]));
    assert!(matches!(
        canvas.set_nodes_muted(&mut store, [child], true),
        ApplyOutcome::Applied(_)
    ));
    assert!(store.graph().nodes[&child].muted);
    assert!(matches!(
        canvas.set_nodes_locked(&mut store, [child], true),
        ApplyOutcome::Applied(_)
    ));
    assert!(store.graph().nodes[&child].locked);
    assert_eq!(store.graph().nodes[&child].draggable, None);
    assert!(store.undo());
    assert!(store.undo());
    assert!(!store.graph().nodes[&child].muted);

    // Splice & Dissolve roundtrip.
    let mid = store
        .add_node(
            Node::new("mid", CanvasPoint::new(190.0, 80.0), ())
                .with_fixed_size(CanvasSize::new(60.0, 40.0)),
        )
        .unwrap();
    store
        .splice_node_onto_edge(
            edge,
            mid,
            EdgeAnchor::Floating(Default::default()),
            EdgeAnchor::Floating(Default::default()),
        )
        .unwrap();
    assert_eq!(store.graph().edges.len(), 2);
    assert!(matches!(
        canvas.dissolve_node(&mut store, mid),
        ApplyOutcome::Applied(_)
    ));
    assert!(!store.graph().nodes.contains_key(&mid));
    assert_eq!(store.graph().edges.len(), 1);
}

#[test]
fn viewport_settled_and_moving_signals_cover_pan_wheel_resize_and_zero_idle_repaint() {
    let mut graph: Graph = Graph::new();
    graph.add_node(
        Node::new("card", CanvasPoint::new(120.0, 100.0), ())
            .with_fixed_size(CanvasSize::new(160.0, 90.0)),
    );
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default()
        .with_viewport_settle_delay(std::time::Duration::from_millis(150));
    let egui = egui::Context::default();

    let run_sized = |canvas: &mut FlowCanvasState,
                     store: &mut GraphStore,
                     time: f64,
                     size: Vec2,
                     events: Vec<Event>| {
        let mut raw = raw_frame(time, events);
        raw.screen_rect = Some(Rect::from_min_size(Pos2::ZERO, size));
        let mut settled = None;
        let mut card_saw_moving = None;
        let out = run_frame(&egui, raw, |ui| {
            let mut draw = |_: &mut egui::Ui, _: &GraphStore, ctx: &mut NodeRenderContext<'_>| {
                card_saw_moving = Some(ctx.is_viewport_moving());
            };
            let mut cb = FlowCanvasCallbacks::new(&mut draw);
            settled = canvas.show(ui, store, &mut cb).viewport_settled();
        });
        let repaint_delay = out.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
        (settled, card_saw_moving, repaint_delay)
    };

    let size_a = vec2(640.0, 480.0);

    // 1. Initial mount is quiet: no settle, not moving, zero idle repaint after egui warm-up.
    let (settled, card_moving, _) = run_sized(&mut canvas, &mut store, 0.0, size_a, vec![]);
    assert_eq!(settled, None);
    assert_eq!(card_moving, Some(false));
    let (settled, _, _) = run_sized(&mut canvas, &mut store, 0.02, size_a, vec![]);
    assert_eq!(settled, None);
    let (settled, card_moving, delay) = run_sized(&mut canvas, &mut store, 0.05, size_a, vec![]);
    assert_eq!(settled, None);
    assert_eq!(card_moving, Some(false));
    assert!(!canvas.is_viewport_moving());
    assert_eq!(canvas.lod(), jellyflow::NodeLod::Full);
    assert!(
        delay.as_secs_f32() > 1.0,
        "resting idle frame must not request repaint, got {delay:?}"
    );

    // 2. Core reports the end of a pan gesture even when its displacement is zero.
    let pan_start = pos2(420.0, 300.0);
    let (settled, _, _) = run_sized(
        &mut canvas,
        &mut store,
        0.10,
        size_a,
        vec![
            Event::PointerButton {
                pos: pan_start,
                button: PointerButton::Middle,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
            Event::PointerButton {
                pos: pan_start,
                button: PointerButton::Middle,
                pressed: false,
                modifiers: Modifiers::NONE,
            },
        ],
    );
    assert_eq!(settled.unwrap().viewport, canvas.engine.viewport());

    // 3. Real pan drag marks moving during drag and settles at 0ms on release.
    let (settled, card_moving, _) = run_sized(
        &mut canvas,
        &mut store,
        0.20,
        size_a,
        vec![
            Event::PointerButton {
                pos: pan_start,
                button: PointerButton::Middle,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
            Event::PointerMoved(pos2(500.0, 340.0)),
        ],
    );
    assert_eq!(settled, None);
    assert!(canvas.is_viewport_moving());
    assert_eq!(card_moving, Some(true));

    let (settled, card_moving, _) = run_sized(
        &mut canvas,
        &mut store,
        0.25,
        size_a,
        vec![Event::PointerButton {
            pos: pos2(500.0, 340.0),
            button: PointerButton::Middle,
            pressed: false,
            modifiers: Modifiers::NONE,
        }],
    );
    let settled = settled.expect("pan release must emit ViewportSettled immediately");
    assert_eq!(settled.viewport, canvas.engine.viewport());
    assert_eq!(
        settled.viewport_size,
        jellyflow::ViewSize::new(640.0, 480.0)
    );
    assert_eq!(settled.lod, jellyflow::NodeLod::Full);
    assert!(!canvas.is_viewport_moving());
    assert!(!canvas.engine.needs_tick());
    assert_eq!(card_moving, Some(false));
    let (settled_1, _, _) = run_sized(&mut canvas, &mut store, 0.30, size_a, vec![]);
    let (settled_2, _, delay) = run_sized(&mut canvas, &mut store, 0.35, size_a, vec![]);
    assert_eq!(settled_1, None);
    assert_eq!(settled_2, None);
    assert!(
        delay.as_secs_f32() > 1.0,
        "resting canvas after pan settle must be idle, got {delay:?}"
    );

    // 4. Wheel burst debounces via request_repaint_after; unrelated hover does not fire early.
    let wheel_event = Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: vec2(0.0, -6.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        modifiers: Modifiers::NONE,
    };
    let (settled, card_moving, delay) = run_sized(
        &mut canvas,
        &mut store,
        1.00,
        size_a,
        vec![Event::PointerMoved(pos2(320.0, 240.0)), wheel_event.clone()],
    );
    assert_eq!(settled, None);
    assert!(canvas.is_viewport_moving());
    assert_eq!(card_moving, Some(true));
    assert!(
        delay.as_secs_f32() <= 0.20,
        "wheel debounce must schedule a delayed repaint, got {delay:?}"
    );

    let (settled, _, _) = run_sized(
        &mut canvas,
        &mut store,
        1.05,
        size_a,
        vec![Event::PointerMoved(pos2(330.0, 245.0))],
    );
    assert_eq!(settled, None);
    assert!(canvas.is_viewport_moving());

    // Second wheel event resets the 150ms deadline to 1.23.
    let (settled, _, _) = run_sized(&mut canvas, &mut store, 1.08, size_a, vec![wheel_event]);
    assert_eq!(settled, None);
    let (settled, _, _) = run_sized(&mut canvas, &mut store, 1.18, size_a, vec![]);
    assert_eq!(settled, None);
    assert!(canvas.is_viewport_moving());

    // At 1.23s the debounce expires, emits ViewportSettled once, and returns to zero idle repaint.
    let (settled, card_moving, _) = run_sized(&mut canvas, &mut store, 1.23, size_a, vec![]);
    let settled = settled.expect("wheel debounce expiry must emit ViewportSettled");
    assert_eq!(settled.viewport, canvas.engine.viewport());
    assert!(!canvas.is_viewport_moving());
    assert!(!canvas.engine.needs_tick());
    assert_eq!(card_moving, Some(false));
    let (settled_1, _, _) = run_sized(&mut canvas, &mut store, 1.28, size_a, vec![]);
    let (settled_2, _, delay) = run_sized(&mut canvas, &mut store, 1.33, size_a, vec![]);
    assert_eq!(settled_1, None);
    assert_eq!(settled_2, None);
    assert!(
        delay.as_secs_f32() > 1.0,
        "settled frame must return to zero idle repaint, got {delay:?}"
    );

    // 5. Viewport resize debounces and settles with the new viewport_size.
    let size_b = vec2(800.0, 520.0);
    let (settled, _, delay) = run_sized(&mut canvas, &mut store, 2.00, size_b, vec![]);
    assert_eq!(settled, None);
    assert!(canvas.is_viewport_moving());
    assert!(delay.as_secs_f32() <= 0.20);

    let (settled, _, _) = run_sized(&mut canvas, &mut store, 2.16, size_b, vec![]);
    let settled = settled.expect("viewport resize must settle after debounce delay");
    assert_eq!(
        settled.viewport_size,
        jellyflow::ViewSize::new(800.0, 520.0)
    );
    assert!(!canvas.is_viewport_moving());
    assert!(!canvas.engine.needs_tick());
    let (settled_1, _, _) = run_sized(&mut canvas, &mut store, 2.20, size_b, vec![]);
    let (settled_2, _, delay) = run_sized(&mut canvas, &mut store, 2.25, size_b, vec![]);
    assert_eq!(settled_1, None);
    assert_eq!(settled_2, None);
    assert!(delay.as_secs_f32() > 1.0);

    // 6. Programmatic immediate fit_view settles at 0ms on the next frame.
    assert!(canvas.fit_view(&store, 24.0, None));
    let (settled, _, _) = run_sized(&mut canvas, &mut store, 3.00, size_b, vec![]);
    let settled = settled.expect("immediate programmatic fit_view must settle on next frame");
    assert_eq!(settled.viewport, canvas.engine.viewport());
    assert!(!canvas.is_viewport_moving());
    assert!(!canvas.engine.needs_tick());
    let (settled_1, _, _) = run_sized(&mut canvas, &mut store, 3.05, size_b, vec![]);
    for i in 1..=12 {
        let (settled, _, _) = run_sized(
            &mut canvas,
            &mut store,
            3.05 + i as f64 * 0.05,
            size_b,
            vec![],
        );
        assert_eq!(settled, None);
    }
    let (settled_2, _, delay) = run_sized(&mut canvas, &mut store, 3.75, size_b, vec![]);
    assert_eq!(settled_1, None);
    assert_eq!(settled_2, None);
    assert!(
        delay.as_secs_f32() > 1.0,
        "frame after programmatic fit_view settle must be idle, got {delay:?}"
    );
}

#[test]
fn safe_camera_spring_and_inertia_settle_on_last_tick() {
    use jellyflow::{CanvasRect, PanInertia, ViewInsets};
    let ctx = egui::Context::default();
    let mut profile = jellyflow::CanvasProfile::default();
    profile.motion.pan_inertia = Some(PanInertia::crisp());
    let mut canvas = FlowCanvasState::new(profile);
    let mut store = store_with_graph_clipboard();
    let bounds = CanvasRect::new(
        CanvasPoint::new(100.0, 100.0),
        CanvasSize::new(300.0, 200.0),
    );
    assert!(!canvas.fit_bounds(bounds, 0.0, None));
    let safe = ViewInsets::new(70.0, 20.0, 10.0, 120.0);
    canvas.set_safe_insets(safe);
    assert_eq!(canvas.safe_insets(), safe);
    step_canvas(&ctx, &mut canvas, &mut store, 0.0, vec![]);
    let check_motion = |canvas: &mut FlowCanvasState, store: &mut GraphStore, start: f64| {
        assert!(canvas.engine.needs_tick());
        for n in 1..=180 {
            let mut settled = None;
            let now = start + n as f64 / 60.0;
            let out = run_frame(&ctx, raw_frame(now, vec![]), |ui| {
                settled = canvas
                    .show(ui, store, &mut FlowCanvasCallbacks::new(&mut card))
                    .viewport_settled();
            });
            if canvas.engine.needs_tick() {
                assert!(canvas.is_viewport_moving());
                assert_eq!(settled, None);
                assert!(
                    out.viewport_output[&egui::ViewportId::ROOT]
                        .repaint_delay
                        .is_zero()
                );
            } else {
                assert_eq!(settled.unwrap().viewport, canvas.engine.viewport());
                assert!(!canvas.is_viewport_moving());
                for i in 1..=3 {
                    let out = run_frame(&ctx, raw_frame(now + i as f64 / 60.0, vec![]), |ui| {
                        assert!(
                            canvas
                                .show(ui, store, &mut FlowCanvasCallbacks::new(&mut card))
                                .viewport_settled()
                                .is_none()
                        );
                    });
                    if i == 3 {
                        assert!(
                            out.viewport_output[&egui::ViewportId::ROOT]
                                .repaint_delay
                                .as_secs_f32()
                                > 1.0
                        );
                    }
                }
                return;
            }
        }
        panic!("camera failed to settle");
    };
    assert!(canvas.fit_bounds_with_insets(bounds, safe, Some(ViewportTransition::SPRING)));
    check_motion(&mut canvas, &mut store, 0.0);
    let point = canvas
        .engine
        .viewport()
        .screen_point_for_canvas(CanvasPoint::new(250.0, 200.0))
        .unwrap();
    assert_point(pos2(point.x, point.y), pos2(370.0, 270.0));
    assert!(canvas.center_on_with_insets(CanvasPoint::default(), 1.0, ViewInsets::ZERO, None));
    assert_eq!(canvas.safe_insets(), safe);
    let pan = |x, pressed| Event::PointerButton {
        pos: pos2(x, 240.0),
        button: PointerButton::Middle,
        pressed,
        modifiers: Modifiers::NONE,
    };
    step_canvas(&ctx, &mut canvas, &mut store, 4.0, vec![pan(200.0, true)]);
    for i in 1..=4 {
        step_canvas(
            &ctx,
            &mut canvas,
            &mut store,
            4.0 + i as f64 * 0.016,
            vec![Event::PointerMoved(pos2(200.0 + i as f32 * 20.0, 240.0))],
        );
    }
    let release = step_canvas(&ctx, &mut canvas, &mut store, 4.08, vec![pan(300.0, false)]);
    assert_eq!(release.viewport_settled(), None);
    let pan = canvas.engine.viewport().pan;
    check_motion(&mut canvas, &mut store, 4.08);
    assert_ne!(canvas.engine.viewport().pan, pan);
}

#[test]
fn reduce_motion_snap_reaches_the_next_response_once() {
    for sync_between_frames in [false, true] {
        let mut canvas = FlowCanvasState::default();
        let ctx = egui::Context::default();
        let mut store = store_with_graph_clipboard();
        step_canvas(&ctx, &mut canvas, &mut store, 0.0, vec![]);
        let target = ViewportTransform {
            pan: CanvasPoint::new(90.0, 25.0),
            zoom: 1.5,
        };
        canvas.navigate_to(target, Some(ViewportTransition::millis(500)));
        assert!(canvas.engine.needs_tick());
        canvas.reduce_motion = true;
        if sync_between_frames {
            canvas.navigate_forward(None);
        }
        let response = step_canvas(&ctx, &mut canvas, &mut store, 0.1, vec![]);
        assert_eq!(viewport_changes(&response), [target]);
        assert_eq!(canvas.engine.viewport(), target);
        assert!(!canvas.engine.needs_tick());
        assert!(
            viewport_changes(&step_canvas(&ctx, &mut canvas, &mut store, 0.2, vec![])).is_empty()
        );
    }
}

#[test]
fn resize_ten_ms_before_wheel_settle_replaces_the_wake() {
    let ctx = egui::Context::default();
    let mut store = store_with_graph_clipboard();
    let mut canvas = FlowCanvasState::default()
        .with_viewport_settle_delay(std::time::Duration::from_millis(150));
    let mut step = |canvas: &mut FlowCanvasState, time, width, events| {
        let mut raw = raw_frame(time, events);
        raw.screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 480.)));
        let mut settled = None;
        run_frame(&ctx, raw, |ui| {
            settled = canvas
                .show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut card))
                .viewport_settled();
        });
        settled
    };
    assert_eq!(step(&mut canvas, 0., 640., vec![]), None);
    let wheel = Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: vec2(0., -6.),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        modifiers: Modifiers::NONE,
    };
    assert_eq!(
        step(
            &mut canvas,
            0.10,
            640.,
            vec![Event::PointerMoved(pos2(320., 240.)), wheel]
        ),
        None
    );
    let first = canvas.engine.pending_viewport_settle_wake().unwrap();
    assert_eq!(step(&mut canvas, 0.24, 720., vec![]), None);
    let next = canvas.engine.pending_viewport_settle_wake().unwrap();
    assert_ne!(first.generation, next.generation);
    for time in [0.25, 0.38] {
        assert_eq!(step(&mut canvas, time, 720., vec![]), None);
        assert!(canvas.is_viewport_moving());
        assert_eq!(canvas.engine.pending_viewport_settle_wake(), Some(next));
    }
    let settled = step(&mut canvas, 0.39, 720., vec![]).unwrap();
    assert_eq!(settled.viewport_size.width, 720.);
    assert!(!canvas.is_viewport_moving());
    assert_eq!(step(&mut canvas, 0.4, 720., vec![]), None);
    canvas.set_viewport_settle_delay(std::time::Duration::ZERO);
    assert_eq!(
        step(&mut canvas, 0.41, 640., vec![])
            .unwrap()
            .viewport_size
            .width,
        640.
    );
    assert!(!canvas.is_viewport_moving());
    assert_eq!(step(&mut canvas, 0.42, 640., vec![]), None);
}

#[test]
fn instant_motion_mid_flight_reports_one_camera_change_and_settlement() {
    let ctx = egui::Context::default();
    let mut store = store_with_graph_clipboard();
    let mut canvas = FlowCanvasState::default();
    step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
    assert!(canvas.set_zoom(1.8, Some(ViewportTransition::SPRING)));
    let target = canvas.engine.viewport_destination();
    step_canvas(&ctx, &mut canvas, &mut store, 0.5, vec![]);
    step_canvas(&ctx, &mut canvas, &mut store, 0.52, vec![]);
    assert_ne!(canvas.engine.viewport(), target);
    assert!(canvas.is_viewport_moving());
    canvas.set_motion_profile(jellyflow::MotionProfile::instant());
    assert_eq!(canvas.engine.viewport(), target);
    assert!(!canvas.is_viewport_moving());
    let response = step_canvas(&ctx, &mut canvas, &mut store, 0.54, vec![]);
    assert_eq!(viewport_changes(&response), [target]);
    assert_eq!(response.viewport_settled().unwrap().viewport, target);
    let next = step_canvas(&ctx, &mut canvas, &mut store, 0.56, vec![]);
    assert!(viewport_changes(&next).is_empty());
    assert_eq!(next.viewport_settled(), None);
}
