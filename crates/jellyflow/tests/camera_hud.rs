use jellyflow::{
    CanvasEffects, CanvasEngine, CanvasEvent, CanvasInput, CanvasPoint, CanvasProfile, CanvasRect,
    CanvasSize, Edge, EdgeId, EdgeKind, EdgeRoute, ExternalDragInput, FramePlan, Graph, GraphStore,
    HandlePosition, HitTarget, InputContext, ModifiersState, Node, NodeId, OverlayId, PanInertia,
    PointerButton, PointerSample, Selection, SelectionMode, SideMask, ViewDelta, ViewInsets,
    ViewPoint, ViewRect, ViewSize, ViewportAnimator, ViewportConstraints, ViewportTransform,
    ViewportTransition, WheelMode, WheelSample, fit_viewport, fit_viewport_with_insets,
};

const SIZE: ViewSize = ViewSize::new(1000.0, 700.0);
const HUD: ViewInsets = ViewInsets::new(90.0, 40.0, 30.0, 200.0);
const SAFE_CENTER: ViewPoint = ViewPoint::new(580.0, 380.0);
const FREE: ViewportConstraints = ViewportConstraints::unconstrained();

fn scene() -> (GraphStore, NodeId, EdgeId) {
    let mut graph = Graph::new();
    let node = |x| {
        Node::new("node", CanvasPoint::new(x, 120.0), ())
            .with_fixed_size(CanvasSize::new(160.0, 80.0))
            .with_resizable(true)
    };
    let a = graph.add_node(node(100.0));
    let b = graph.add_node(node(500.0));
    let edge = graph.add_edge(
        Edge::between_nodes(a, b)
            .with_kind(EdgeKind::Reference)
            .with_label("reference")
            .with_route(EdgeRoute::smooth_step()),
    );
    (GraphStore::new(graph), a, edge)
}

fn frame(engine: &mut CanvasEngine, store: &GraphStore) -> FramePlan {
    let mount = engine.begin_frame(store, SIZE);
    engine.finish_frame(store, mount, [])
}

fn send(engine: &mut CanvasEngine, store: &mut GraphStore, input: CanvasInput) -> CanvasEffects {
    engine.dispatch(store, input, InputContext::default())
}

fn sample(pos: ViewPoint, time: f64) -> PointerSample {
    PointerSample::new(
        pos,
        PointerButton::Left,
        ModifiersState::default(),
        SIZE,
        time,
        1,
    )
}

fn settle(engine: &mut CanvasEngine, store: &mut GraphStore) {
    for _ in 0..240 {
        if !engine.needs_tick() {
            break;
        }
        send(
            engine,
            store,
            CanvasInput::Tick {
                dt_secs: 1.0 / 120.0,
            },
        );
    }
    assert!(!engine.needs_tick() && !engine.is_viewport_moving());
    let idle = send(engine, store, CanvasInput::Tick { dt_secs: 0.1 });
    assert!(!idle.needs_tick && !idle.redraw && idle.events.is_empty());
}

#[test]
fn insets_sanitize_each_side_and_reject_exhausted_rects() {
    let bad = ViewInsets::new(f32::NAN, -3.0, 10.0, f32::INFINITY);
    assert!(!bad.is_finite());
    assert_eq!(bad.sanitized(), ViewInsets::new(0.0, 0.0, 10.0, 0.0));
    assert_eq!(
        ViewInsets::symmetric(20.0, 10.0).expanded(2.0),
        ViewInsets::new(12.0, 22.0, 12.0, 22.0)
    );
    let rect = HUD.inset_rect(SIZE).unwrap();
    assert_eq!(rect.size, ViewSize::new(760.0, 580.0));
    assert_eq!(rect.center(), Some(SAFE_CENTER));
    assert!(rect.contains_point(ViewPoint::new(960.0, 670.0)));
    assert!(!rect.contains_point(ViewPoint::new(199.0, 90.0)));
    assert!(!rect.contains_point(ViewPoint::new(f32::NAN, 90.0)));
    assert!(ViewRect::default().center().is_none());
    assert!(ViewInsets::all(350.0).inset_rect(SIZE).is_none());
    assert!(HUD.inset_rect(ViewSize::new(f32::NAN, 700.0)).is_none());
    let bounds = CanvasRect::new(CanvasPoint::default(), CanvasSize::new(50.0, 40.0));
    assert!(fit_viewport_with_insets(bounds, SIZE, ViewInsets::all(501.0), 0.1, 4.0).is_none());
    for padding in [f32::NAN, -0.1, f32::INFINITY] {
        assert!(fit_viewport(bounds, SIZE, padding, 0.1, 4.0).is_none());
    }
}

#[test]
fn profile_padding_and_explicit_insets_center_the_same_content() {
    let (store, a, _) = scene();
    let mut profile = CanvasProfile::default();
    profile.camera = profile.camera.with_safe_insets(HUD);
    profile.scene.minimap_insets = Some(HUD);
    let mut engine = CanvasEngine::new(profile);
    let bounds = CanvasRect::new(CanvasPoint::new(100.0, 120.0), CanvasSize::new(560.0, 80.0));
    let padded = HUD.expanded(30.0);
    let expected = fit_viewport_with_insets(bounds, SIZE, padded, 0.1, 4.0).unwrap();
    assert_eq!(expected.zoom, 1.25);
    assert_eq!(engine.safe_viewport_rect(SIZE).center(), Some(SAFE_CENTER));
    assert!(engine.fit_view(&store, SIZE, 30.0, None));
    assert_eq!(engine.viewport(), expected);
    let plan = frame(&mut engine, &store);
    let mut nodes: Vec<_> = plan
        .foreground_nodes
        .iter()
        .map(|n| n.screen_rect())
        .collect();
    nodes.sort_by(|a, b| a.origin.x.total_cmp(&b.origin.x));
    assert_eq!(
        nodes,
        [
            ViewRect::new(ViewPoint::new(230.0, 330.0), ViewSize::new(200.0, 100.0)),
            ViewRect::new(ViewPoint::new(730.0, 330.0), ViewSize::new(200.0, 100.0))
        ]
    );
    let panel = plan.minimap_projection.unwrap().panel_rect;
    assert_eq!(
        panel,
        ViewRect::new(ViewPoint::new(764.0, 544.0), ViewSize::new(196.0, 126.0))
    );
    assert!(nodes.iter().all(|rect| !rect.intersects(panel)));
    assert!(engine.fit_bounds_with_insets(bounds, SIZE, padded, None));
    assert_eq!(engine.viewport(), expected);
    assert!(engine.back_to_content(&store, SIZE, 30.0, None));
    assert_eq!(engine.viewport(), expected);
    assert!(engine.fit_nodes(&store, &[a], SIZE, 5.0, None));
    let center = CanvasPoint::new(180.0, 160.0);
    assert_eq!(
        engine.viewport().screen_point_for_canvas(center),
        Some(SAFE_CENTER)
    );
    assert!(engine.center_on(SIZE, center, 2.0, None));
    assert_eq!(
        engine.viewport().screen_point_for_canvas(center),
        Some(SAFE_CENTER)
    );
    assert!(engine.center_on_with_insets(SIZE, center, 2.0, ViewInsets::ZERO, None));
    assert_eq!(
        engine.viewport().screen_point_for_canvas(center),
        Some(ViewPoint::new(500.0, 350.0))
    );
    assert!(!engine.fit_bounds(bounds, SIZE, -1.0, None));
}

#[test]
fn safe_area_anchor_stays_fixed_through_easing_and_spring_zoom() {
    let (mut store, _, _) = scene();
    let mut engine = CanvasEngine::default();
    frame(&mut engine, &store);
    let pinned = CanvasPoint::new(125.0, 75.0);
    for transition in [ViewportTransition::FAST, ViewportTransition::SPRING] {
        assert!(engine.center_on_with_insets(SIZE, pinned, 0.75, HUD, None));
        assert!(engine.center_on_with_insets(SIZE, pinned, 2.5, HUD, Some(transition)));
        for _ in 0..15 {
            send(&mut engine, &mut store, CanvasInput::Tick { dt_secs: 0.01 });
            let screen = engine.viewport().screen_point_for_canvas(pinned).unwrap();
            assert!(screen.distance_to(SAFE_CENTER) < 0.001);
        }
        settle(&mut engine, &mut store);
    }
}

#[test]
fn spring_retargets_with_incoming_velocity_from_every_motion() {
    for initial in [
        Some(ViewportTransition::SPRING),
        Some(ViewportTransition::SMOOTH),
        None,
    ] {
        let mut animator = ViewportAnimator::default();
        let start = ViewportTransform::default();
        let goal = ViewportTransform::new(CanvasPoint::new(450.0, 120.0), 1.4).unwrap();
        if let Some(transition) = initial {
            animator
                .start_anchored(start, goal, SAFE_CENTER, transition, FREE)
                .unwrap();
        } else {
            animator
                .start_coast(
                    start,
                    ViewDelta::new(1600.0, 240.0),
                    PanInertia::default(),
                    FREE,
                )
                .unwrap();
        }
        let dt = 0.0001;
        let before = animator.advance(0.06, SIZE, FREE).unwrap();
        let from = animator.advance(dt, SIZE, FREE).unwrap();
        let target = ViewportTransform::new(CanvasPoint::new(-200.0, -100.0), 0.7).unwrap();
        assert_eq!(
            animator.start_anchored(
                from,
                target,
                ViewPoint::new(80.0, 150.0),
                ViewportTransition::spring(0.24, 1.0),
                FREE
            ),
            Some(from)
        );
        let after = animator.advance(dt, SIZE, FREE).unwrap();
        let incoming = from.pan - before.pan;
        let outgoing = after.pan - from.pan;
        assert!(incoming.x > 0.0 && (outgoing - incoming).length() < incoming.length() * 0.05);
        assert!(((after.zoom / from.zoom).ln() - (from.zoom / before.zoom).ln()).abs() < 0.00001);
        assert_eq!(animator.advance(30.0, SIZE, FREE), Some(target));
        assert!(!animator.is_active());
    }
}

#[test]
fn spring_converges_exactly_and_reduced_motion_snaps() {
    let (mut store, _, _) = scene();
    let mut engine = CanvasEngine::default();
    frame(&mut engine, &store);
    for damping in [0.65, 1.0, 1.6] {
        let transition = ViewportTransition::spring(0.24, damping);
        assert!(engine.center_on_with_insets(
            SIZE,
            CanvasPoint::new(321.0, 290.0),
            damping,
            HUD,
            Some(transition)
        ));
        let dest = engine.viewport_destination();
        assert!(engine.needs_tick());
        settle(&mut engine, &mut store);
        assert_eq!(engine.viewport(), dest);
    }
    engine.animate_viewport_to(ViewportTransform::default(), ViewportTransition::SPRING);
    engine.set_reduce_motion(true);
    assert_eq!(engine.viewport(), ViewportTransform::default());
    assert!(engine.fit_view(&store, SIZE, 12.0, Some(ViewportTransition::SPRING)));
    assert_ne!(engine.viewport(), ViewportTransform::default());
    assert!(!engine.needs_tick());
}

fn flick(engine: &mut CanvasEngine, store: &mut GraphStore, release: f64) -> CanvasEffects {
    let pan = |x, t| {
        PointerSample::new(
            ViewPoint::new(x, 250.0),
            PointerButton::Middle,
            ModifiersState::default(),
            SIZE,
            t,
            1,
        )
    };
    send(engine, store, CanvasInput::PointerDown(pan(100.0, 0.0)));
    send(engine, store, CanvasInput::PointerMove(pan(145.0, 0.02)));
    send(engine, store, CanvasInput::PointerMove(pan(190.0, 0.04)));
    send(engine, store, CanvasInput::PointerUp(pan(190.0, release)))
}

fn wheel(anchor: ViewPoint) -> CanvasInput {
    CanvasInput::Wheel(WheelSample::new(
        anchor,
        ViewDelta::new(0.0, 40.0),
        ModifiersState::default(),
        SIZE,
    ))
}

#[test]
fn flick_coasts_until_settled_or_interrupted_and_ignores_pauses() {
    let (mut store, _, _) = scene();
    let mut profile = CanvasProfile::default();
    profile.camera = profile.camera.with_pan_inertia(PanInertia::smooth());
    let mut engine = CanvasEngine::new(profile);
    assert!(!flick(&mut engine, &mut store, 0.14).needs_tick);
    assert!(flick(&mut engine, &mut store, 0.045).needs_tick);
    let start = engine.viewport();
    assert!(engine.is_viewport_moving());
    settle(&mut engine, &mut store);
    assert!(engine.viewport().pan.x > start.pan.x + 100.0);
    let pos = ViewPoint::new(300.0, 350.0);
    for interrupt in [wheel(pos), CanvasInput::PointerDown(sample(pos, 1.0))] {
        assert!(flick(&mut engine, &mut store, 0.04).needs_tick);
        assert!(!send(&mut engine, &mut store, interrupt).needs_tick);
        send(&mut engine, &mut store, CanvasInput::PointerCancel);
    }
    assert!(flick(&mut engine, &mut store, 0.04).needs_tick);
    engine.set_reduce_motion(true);
    assert!(!engine.needs_tick());
    assert!(!flick(&mut engine, &mut store, 0.04).needs_tick);
}

#[test]
fn coast_is_exponential_capped_and_stops_at_translate_extent() {
    let mut animator = ViewportAnimator::default();
    let mut inertia = PanInertia::crisp();
    inertia.max_speed_px_per_sec = 500.0;
    animator.start_coast(
        ViewportTransform::default(),
        ViewDelta::new(800.0, 0.0),
        inertia,
        FREE,
    );
    let mut split = animator.clone();
    let one = animator.advance(0.1, SIZE, FREE).unwrap();
    split.advance(0.04, SIZE, FREE);
    let two = split.advance(0.06, SIZE, FREE).unwrap();
    assert!((one.pan.x - two.pan.x).abs() < 0.0001);
    assert!((one.pan.x - 500.0 * (1.0 - (-1.1_f32).exp()) / 11.0).abs() < 0.0001);
    let limit = ViewportConstraints::with_translate_extent(
        SIZE,
        CanvasRect::new(CanvasPoint::default(), CanvasSize::new(1200.0, 750.0)),
    );
    assert_eq!(
        animator.advance(0.01, SIZE, limit),
        Some(ViewportTransform::default())
    );
    assert!(!animator.is_active());
}

#[test]
fn smooth_wheel_accumulates_at_the_cursor_and_press_cancels() {
    let (mut store, _, _) = scene();
    let mut profile = CanvasProfile::default();
    profile.bindings.wheel_mode = WheelMode::Zoom;
    profile.camera = profile.camera.with_wheel_zoom_smoothing(0.16);
    let mut engine = CanvasEngine::new(profile);
    let cursor = ViewPoint::new(275.0, 185.0);
    let pinned = engine.viewport().canvas_point_at_screen(cursor).unwrap();
    assert!(send(&mut engine, &mut store, wheel(cursor)).needs_tick);
    let goal = engine.viewport_destination().zoom;
    assert_eq!(engine.viewport().zoom, 1.0);
    send(&mut engine, &mut store, CanvasInput::Tick { dt_secs: 0.03 });
    assert!(engine.viewport().zoom > 1.0 && engine.viewport().zoom < goal);
    send(&mut engine, &mut store, wheel(cursor));
    assert!((engine.viewport_destination().zoom - goal * goal).abs() < 1e-5);
    for _ in 0..10 {
        send(&mut engine, &mut store, CanvasInput::Tick { dt_secs: 0.02 });
        assert!(
            engine
                .viewport()
                .screen_point_for_canvas(pinned)
                .unwrap()
                .distance_to(cursor)
                < 0.001
        );
    }
    assert!(!engine.needs_tick());
    send(&mut engine, &mut store, wheel(cursor));
    assert!(
        !send(
            &mut engine,
            &mut store,
            CanvasInput::PointerDown(sample(cursor, 1.0))
        )
        .needs_tick
    );
    engine.set_reduce_motion(true);
    assert!(!send(&mut engine, &mut store, wheel(cursor)).needs_tick);
}

#[test]
fn handles_report_exact_hover_and_labels_follow_the_route() {
    use HandlePosition::{Bottom, Left, Right, Top};
    assert_eq!(SideMask::from_sides([Left, Right]), SideMask::HORIZONTAL);
    assert_eq!(
        SideMask::ALL.with(Left, false).with(Right, false),
        SideMask::VERTICAL
    );
    assert!(SideMask::VERTICAL.contains(Top) && SideMask::VERTICAL.contains(Bottom));
    let (mut store, a, edge) = scene();
    let mut profile = CanvasProfile::default();
    profile.connection.node_connect_handle_sides = SideMask::HORIZONTAL;
    let mut engine = CanvasEngine::new(profile);
    engine.select_node(&store, Some(a));
    let plan = frame(&mut engine, &store);
    let label = plan.edge_labels[0];
    assert_eq!(label.kind, EdgeKind::Reference);
    assert_eq!(label.tangent, CanvasPoint::new(1.0, 0.0));
    assert_eq!(plan.connect_handles.len(), 2);
    let hover = |engine: &mut CanvasEngine, store: &mut GraphStore, pos, target| {
        assert!(send(engine, store, CanvasInput::PointerMove(sample(pos, 1.0))).redraw);
        assert_eq!(engine.presentation(store).hovered_target, target);
        assert!(!send(engine, store, CanvasInput::PointerMove(sample(pos, 1.1))).redraw);
    };
    hover(
        &mut engine,
        &mut store,
        ViewPoint::new(180.0, 160.0),
        HitTarget::Node(a),
    );
    for handle in &plan.resize_handles[..2] {
        hover(
            &mut engine,
            &mut store,
            handle.screen_pos,
            HitTarget::Resize(a, handle.handle),
        );
    }
    for handle in plan.connect_handles {
        assert!(matches!(handle.side, Left | Right));
        hover(
            &mut engine,
            &mut store,
            handle.screen_pos,
            HitTarget::Connect(a, handle.side),
        );
    }
    let mut selection = Selection::default();
    selection.select_edge(edge, SelectionMode::Replace);
    engine.set_selection(&store, selection);
    let plan = frame(&mut engine, &store);
    hover(
        &mut engine,
        &mut store,
        plan.bend_handles[0].screen_pos,
        HitTarget::Bend(edge),
    );
    assert_eq!(plan.reconnect_knobs.len(), 2);
    for knob in plan.reconnect_knobs {
        hover(
            &mut engine,
            &mut store,
            knob.screen_pos,
            HitTarget::Reconnect(edge, knob.endpoint),
        );
    }
    store.disconnect(edge).unwrap();
    engine.sync(&store);
    assert_eq!(
        engine.presentation(&store).hovered_target,
        HitTarget::Background
    );
    hover(
        &mut engine,
        &mut store,
        ViewPoint::new(180.0, 160.0),
        HitTarget::Node(a),
    );
    assert!(send(&mut engine, &mut store, CanvasInput::PointerLeave).redraw);
    assert_eq!(
        engine.presentation(&store).hovered_target,
        HitTarget::Background
    );
}

#[test]
fn persistent_occluders_win_over_nodes_background_and_minimap() {
    let (mut store, a, _) = scene();
    let mut profile = CanvasProfile::default();
    profile.scene.minimap_insets = Some(HUD);
    profile.scene.minimap_margin_px = f32::NAN;
    let mut engine = CanvasEngine::new(profile);
    let card = ViewPoint::new(180.0, 160.0);
    let bg = ViewPoint::new(420.0, 390.0);
    let first = frame(&mut engine, &store);
    assert_eq!(
        first.hit_plan.pick(engine.view(), &store, card),
        HitTarget::Node(a)
    );
    let panel = engine.minimap_panel_rect().unwrap();
    assert_eq!(panel, first.minimap_projection.unwrap().panel_rect);
    assert_eq!(panel.origin, ViewPoint::new(764.0, 544.0));
    let dock = ViewRect::new(ViewPoint::new(80.0, 100.0), ViewSize::new(360.0, 320.0));
    engine.set_occluders(vec![dock, panel]);
    assert_eq!(engine.occluders(), &[dock, panel]);
    let blocked = HitTarget::Overlay(OverlayId::OCCLUDER);
    assert_eq!(
        engine.hit_plan().unwrap().pick(engine.view(), &store, card),
        blocked
    );
    let plan = frame(&mut engine, &store);
    for pos in [card, bg, panel.center().unwrap()] {
        assert_eq!(plan.hit_plan.pick(engine.view(), &store, pos), blocked);
        send(
            &mut engine,
            &mut store,
            CanvasInput::PointerMove(sample(pos, 1.0)),
        );
        let hover = engine.presentation(&store);
        assert_eq!(hover.hovered_target, blocked);
        assert!(hover.hovered_node.is_none());
        assert!(
            !send(
                &mut engine,
                &mut store,
                CanvasInput::PointerDown(sample(pos, 1.0))
            )
            .consumed
        );
        assert_eq!(engine.captured_button(), None);
    }
    engine.set_occluders(Vec::new());
    send(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove(sample(card, 2.0)),
    );
    assert_eq!(engine.presentation(&store).hovered_node, Some(a));
}

#[test]
fn external_drag_pauses_resumes_and_never_drops_through_a_hud() {
    let (mut store, _, _) = scene();
    let mut engine = CanvasEngine::default();
    frame(&mut engine, &store);
    let panel = engine.minimap_panel_rect().unwrap();
    let dock = ViewRect::new(ViewPoint::default(), ViewSize::new(270.0, 240.0));
    engine.set_occluders(vec![dock]);
    let clear = sample(ViewPoint::new(550.0, 150.0), 1.0);
    for pos in [
        dock.center().unwrap(),
        panel.center().unwrap(),
        ViewPoint::new(3.0, 80.0),
    ] {
        let blocked = sample(pos, 1.0);
        send(
            &mut engine,
            &mut store,
            CanvasInput::ExternalDrag(ExternalDragInput::Enter {
                payload_id: "card".into(),
                sample: blocked,
            }),
        );
        assert!(!engine.needs_tick());

        assert!(engine.presentation(&store).drop_preview.is_none());
        send(
            &mut engine,
            &mut store,
            CanvasInput::ExternalDrag(ExternalDragInput::Move(clear)),
        );
        assert!(engine.presentation(&store).drop_preview.is_some());
        let paused = send(
            &mut engine,
            &mut store,
            CanvasInput::ExternalDrag(ExternalDragInput::Move(blocked)),
        );
        assert!(paused.redraw && !paused.needs_tick);
        assert!(engine.presentation(&store).drop_preview.is_none());
        send(
            &mut engine,
            &mut store,
            CanvasInput::ExternalDrag(ExternalDragInput::Move(clear)),
        );
        assert_eq!(
            engine.presentation(&store).external_payload_id.as_deref(),
            Some("card")
        );
        let result = send(
            &mut engine,
            &mut store,
            CanvasInput::ExternalDrag(ExternalDragInput::Drop(blocked)),
        );
        assert!(
            !result
                .events
                .iter()
                .any(|e| matches!(e, CanvasEvent::DropRequested { .. }))
        );
        assert!(engine.presentation(&store).drop_preview.is_none());
    }
}

#[test]
fn auto_pan_bands_follow_the_safe_edges() {
    let (mut store, _, _) = scene();
    let mut profile = CanvasProfile::default();
    profile.camera.safe_insets = HUD;
    let mut engine = CanvasEngine::new(profile);
    let enter = ExternalDragInput::Enter {
        payload_id: "card".into(),
        sample: sample(ViewPoint::new(205.0, 300.0), 0.0),
    };
    assert!(send(&mut engine, &mut store, CanvasInput::ExternalDrag(enter)).needs_tick);
    send(&mut engine, &mut store, CanvasInput::Tick { dt_secs: 0.02 });
    assert!(engine.viewport().pan.x > 0.0);
    assert_eq!(engine.viewport().pan.y, 0.0);
    let away = ExternalDragInput::Move(sample(SAFE_CENTER, 0.1));
    assert!(!send(&mut engine, &mut store, CanvasInput::ExternalDrag(away)).needs_tick);
}
