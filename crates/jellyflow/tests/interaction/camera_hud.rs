use jellyflow::{
    CanvasEffects, CanvasEngine, CanvasEvent, CanvasInput, CanvasPoint, CanvasProfile, CanvasRect,
    CanvasSize, DropIntent, Edge, EdgeId, EdgeKind, EdgeRoute, EmptyWireDropPolicy,
    ExternalDragInput, FramePlan, Graph, GraphStore, HandlePosition, HitTarget, InputContext,
    MiniMapProjection, ModifiersState, Node, NodeId, OverlayId, PanInertia, PinchSample,
    PointerButton, PointerSample, Selection, SelectionMode, SideMask, ToolMode, ViewDelta,
    ViewInsets, ViewPoint, ViewRect, ViewSize, ViewportAnimator, ViewportConstraints,
    ViewportTransform, ViewportTransition, WheelMode, WheelSample, ZoomRange, fit_viewport,
    fit_viewport_with_insets,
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
    profile.motion.pan_inertia = Some(PanInertia::smooth());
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
    profile.motion.wheel_zoom_smoothing = Some(ViewportTransition::seconds(0.16));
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
    profile.connection.node_connect_handle_visibility =
        jellyflow::NodeConnectHandleVisibility::HoveredOrSelected;
    let mut engine = CanvasEngine::new(profile);
    engine.select_node(&store, Some(a));
    let plan = frame(&mut engine, &store);
    let label = plan.edge_labels()[0];
    assert_eq!(label.kind, EdgeKind::Reference);
    assert_eq!(label.tangent, CanvasPoint::new(1.0, 0.0));
    assert_eq!(plan.connect_handles().len(), 2);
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
    for handle in &plan.resize_handles()[..2] {
        hover(
            &mut engine,
            &mut store,
            handle.screen_pos,
            HitTarget::Resize(a, handle.handle),
        );
    }
    for handle in plan.connect_handles() {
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
        plan.bend_handles()[0].screen_pos,
        HitTarget::Bend(edge),
    );
    assert_eq!(plan.reconnect_knobs().len(), 2);
    for knob in plan.reconnect_knobs() {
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
    engine.set_occluders(&[dock, panel]);
    assert_eq!(engine.occluders(), &[dock, panel]);
    let blocked = HitTarget::Occluder;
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
    engine.set_occluders(&[]);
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
    engine.set_occluders(&[dock]);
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

#[test]
fn maximum_overlay_id_retains_its_owner_behind_a_distinct_occluder() {
    let (mut store, a, _) = scene();
    let mut engine = CanvasEngine::default();
    let plan = frame(&mut engine, &store);
    let owner = plan
        .foreground_nodes
        .iter()
        .find(|n| n.screen_rect().origin.x == 100.0)
        .unwrap()
        .screen_rect();
    let rect = ViewRect::new(ViewPoint::new(300.0, 140.0), ViewSize::new(40.0, 40.0));
    let pos = rect.center().unwrap();
    let id = OverlayId::new(u64::MAX);

    for (occluders, expected, node) in [
        (vec![], HitTarget::Overlay(id), Some(a)),
        (vec![rect], HitTarget::Occluder, None),
        (vec![], HitTarget::Overlay(id), Some(a)),
    ] {
        engine.set_occluders(&occluders);
        frame(&mut engine, &store);
        engine.register_overlay(id, rect, Some((a, owner)));
        assert_eq!(
            engine.hit_plan().unwrap().pick(engine.view(), &store, pos),
            expected
        );
        send(
            &mut engine,
            &mut store,
            CanvasInput::PointerMove(sample(pos, 0.0)),
        );
        let hover = engine.presentation(&store);
        assert_eq!((hover.hovered_target, hover.hovered_node), (expected, node));
    }
}

#[test]
fn minimap_override_controls_frames_rebuilt_hits_and_captured_projection() {
    let (mut store, _, _) = scene();
    let mut engine = CanvasEngine::default();
    let scene = engine.profile().scene;
    let initial = frame(&mut engine, &store).minimap_projection.unwrap();
    let panel = ViewRect::new(ViewPoint::new(30.0, 375.0), ViewSize::new(220.0, 150.0));
    let pos = ViewPoint::new(90.0, 425.0);
    let old = initial.panel_rect.center().unwrap();
    let expected = MiniMapProjection::build(initial.world, panel, 27.0).unwrap();
    let mount = engine.begin_frame(&store, SIZE);
    engine.set_minimap_override(Some(Some(panel)), Some(27.0));
    let plan = engine.finish_frame(&store, mount, []);
    assert_eq!(plan.minimap_projection, Some(expected));
    assert_eq!(engine.minimap_panel_rect(), Some(panel));
    assert_eq!(plan.hit_plan.minimap_panel_rect(), Some(panel));
    assert_eq!(
        plan.hit_plan.pick(engine.view(), &store, pos),
        HitTarget::MiniMap
    );
    assert_eq!(
        plan.hit_plan.pick(engine.view(), &store, old),
        HitTarget::Background
    );
    let mut ctx = InputContext::default();
    ctx.minimap_rect = Some(initial.panel_rect);
    let pan =
        expected.viewport_pan_for_center(expected.minimap_to_canvas(pos), engine.viewport(), SIZE);
    engine.dispatch(&mut store, CanvasInput::PointerDown(sample(pos, 1.0)), ctx);
    assert_eq!(engine.viewport().pan, pan);
    assert_eq!(
        frame(&mut engine, &store).minimap_projection,
        Some(expected)
    );
    engine.set_minimap_override(Some(None), None);
    assert_eq!(engine.captured_button(), None);
    assert_eq!(engine.minimap_panel_rect(), None);
    for point in [pos, old] {
        engine.dispatch(
            &mut store,
            CanvasInput::PointerMove(sample(point, 1.1)),
            ctx,
        );
        assert_ne!(
            engine.presentation(&store).hovered_target,
            HitTarget::MiniMap
        );
    }
    let hidden = frame(&mut engine, &store);
    assert!(hidden.minimap_projection.is_none());
    assert_eq!(hidden.hit_plan.minimap_panel_rect(), None);
    for (setting, rect) in [(Some(Some(panel)), panel), (None, initial.panel_rect)] {
        engine.set_minimap_override(setting, None);
        send(
            &mut engine,
            &mut store,
            CanvasInput::PointerMove(sample(rect.origin, 2.0)),
        );
        let hits = engine.hit_plan().unwrap();
        assert_eq!(hits.minimap_panel_rect(), Some(rect));
        assert_eq!(
            hits.pick(engine.view(), &store, rect.origin),
            HitTarget::MiniMap
        );
        let projection = frame(&mut engine, &store).minimap_projection.unwrap();
        assert_eq!(
            Some(projection),
            MiniMapProjection::build(projection.world, rect, 8.0)
        );
    }
    assert_eq!(engine.profile().scene, scene);
}

#[test]
fn paused_external_enter_is_consumed_and_cancel_releases_the_session() {
    let (mut store, _, _) = scene();
    let mut engine = CanvasEngine::default();
    frame(&mut engine, &store);
    let hud = ViewRect::new(ViewPoint::default(), ViewSize::new(280.0, 240.0));
    engine.set_occluders(&[hud]);
    for panel in [hud, engine.minimap_panel_rect().unwrap()] {
        let enter = ExternalDragInput::Enter {
            payload_id: "card".into(),
            sample: sample(panel.origin, 1.0),
        };
        let effects = send(&mut engine, &mut store, CanvasInput::ExternalDrag(enter));
        assert!(effects.consumed && !effects.needs_tick);
        let cancel = send(
            &mut engine,
            &mut store,
            CanvasInput::ExternalDrag(ExternalDragInput::Cancel),
        );
        assert!(cancel.consumed && !cancel.needs_tick);
        let stale = ExternalDragInput::Move(sample(SAFE_CENTER, 1.1));
        assert!(!send(&mut engine, &mut store, CanvasInput::ExternalDrag(stale)).consumed);
        assert!(engine.presentation(&store).external_payload_id.is_none());
    }
}

#[test]
fn blocked_camera_inputs_preserve_editing_and_in_flight_motion() {
    let (mut store, a, _) = scene();
    let mut engine = CanvasEngine::default();
    frame(&mut engine, &store);
    engine.set_editing_node(Some(a));
    let hud = ViewRect::new(ViewPoint::default(), ViewSize::new(260.0, 200.0));
    engine.set_occluders(&[hud]);
    let target = ViewportTransform::new(CanvasPoint::new(200.0, 0.0), 2.0).unwrap();
    engine.animate_viewport_to(target, ViewportTransition::SMOOTH);
    let mut inputs = vec![CanvasInput::PointerDown(sample(hud.origin, 0.0))];
    for pos in [hud.origin, engine.minimap_panel_rect().unwrap().origin] {
        inputs.extend([
            wheel(pos),
            CanvasInput::Pinch(PinchSample::new(pos, 1.2, SIZE)),
        ]);
    }
    for input in inputs {
        let effects = send(&mut engine, &mut store, input);
        assert!(!effects.consumed && !effects.redraw && effects.events.is_empty());
        assert_eq!(engine.viewport(), ViewportTransform::default());
        assert_eq!(engine.editing_node(), Some(a));
        assert!(engine.needs_tick());
    }
    settle(&mut engine, &mut store);
    assert_eq!(engine.viewport(), target);
}

fn cover_drop_area(engine: &mut CanvasEngine, minimap: bool) {
    let rect = ViewRect::new(ViewPoint::new(570.0, 120.0), ViewSize::new(80.0, 80.0));
    if minimap {
        engine.set_minimap_override(Some(Some(rect)), None);
    } else {
        engine.set_occluders(&[rect]);
    }
}

#[test]
fn covered_wire_clears_sticky_snap_resumes_and_cancels_without_empty_drop() {
    for minimap in [false, true] {
        let (mut store, _, edge) = scene();
        store.disconnect(edge).unwrap();
        let mut profile = CanvasProfile::default();
        profile.connection.empty_wire_drop = EmptyWireDropPolicy::EmitWireDrop;
        let mut engine = CanvasEngine::new(profile);
        engine.set_tool_mode(ToolMode::Connect);
        cover_drop_area(&mut engine, minimap);
        let start = sample(ViewPoint::new(180.0, 160.0), 1.0);
        let exposed = sample(ViewPoint::new(569.0, 160.0), 1.1);
        let covered = sample(ViewPoint::new(571.0, 160.0), 1.2);
        send(&mut engine, &mut store, CanvasInput::PointerDown(start));
        for (point, snapped) in [(exposed, true), (covered, false), (exposed, true)] {
            send(&mut engine, &mut store, CanvasInput::PointerMove(point));
            let preview = engine.presentation(&store).connection_preview.unwrap();
            assert_eq!(preview.target.is_some(), snapped);
        }
        let release = send(&mut engine, &mut store, CanvasInput::PointerUp(covered));
        assert!(release.last_apply_outcome().cloned().is_none());
        assert!(
            !release
                .events
                .iter()
                .any(|e| matches!(e, CanvasEvent::WireDropped(_)))
        );
        assert!(store.graph().edges.is_empty());
        assert!(engine.presentation(&store).connection_preview.is_none());
        assert!(engine.captured_button().is_none() && !engine.needs_tick());
    }
}

#[test]
fn covered_reconnect_does_not_disconnect_the_original_edge() {
    let (mut store, _, edge) = scene();
    let mut profile = CanvasProfile::default();
    profile.connection.empty_wire_drop = EmptyWireDropPolicy::Disconnect;
    let mut engine = CanvasEngine::new(profile);
    let mut selection = Selection::default();
    selection.select_edge(edge, SelectionMode::Replace);
    engine.set_selection(&store, selection);
    let plan = frame(&mut engine, &store);
    let knob = plan.reconnect_knobs()[0].screen_pos;
    let hidden = sample(plan.minimap_projection.unwrap().panel_rect.origin, 1.1);
    send(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown(sample(knob, 1.0)),
    );
    send(&mut engine, &mut store, CanvasInput::PointerMove(hidden));
    assert_eq!(
        engine
            .presentation(&store)
            .connection_preview
            .unwrap()
            .reconnecting_edge,
        Some(edge)
    );
    let release = send(&mut engine, &mut store, CanvasInput::PointerUp(hidden));
    assert!(
        release.last_apply_outcome().cloned().is_none() && store.graph().edges.contains_key(&edge)
    );
    assert!(engine.presentation(&store).connection_preview.is_none());
}

#[test]
fn covered_node_drag_keeps_only_the_position_change() {
    for minimap in [false, true] {
        let mut graph: Graph<()> = Graph::new();
        let node = graph.add_node(
            Node::new("node", CanvasPoint::new(100.0, 120.0), ())
                .with_fixed_size(CanvasSize::new(100.0, 80.0)),
        );
        let container = graph.add_node(
            Node::new("group", CanvasPoint::new(400.0, 50.0), ())
                .with_fixed_size(CanvasSize::new(350.0, 300.0))
                .with_is_container(true),
        );
        let mut store = GraphStore::new(graph);
        let mut profile = CanvasProfile::default();
        profile.drop.enable_container_drop = true;
        let mut engine = CanvasEngine::new(profile);
        cover_drop_area(&mut engine, minimap);
        let start = sample(ViewPoint::new(150.0, 160.0), 1.0);
        let exposed = sample(ViewPoint::new(550.0, 160.0), 1.1);
        let covered = sample(ViewPoint::new(580.0, 160.0), 1.2);
        send(&mut engine, &mut store, CanvasInput::PointerDown(start));
        send(&mut engine, &mut store, CanvasInput::PointerMove(exposed));
        assert_eq!(
            engine.presentation(&store).drop_preview.unwrap().intent,
            DropIntent::InsideContainer { container }
        );
        send(&mut engine, &mut store, CanvasInput::PointerMove(covered));
        assert!(engine.presentation(&store).drop_preview.is_none());
        let mut mods = ModifiersState::default();
        mods.shift = true;
        send(&mut engine, &mut store, CanvasInput::ModifiersChanged(mods));
        assert!(engine.presentation(&store).drop_preview.is_none());
        let release = send(&mut engine, &mut store, CanvasInput::PointerUp(covered));
        assert!(
            !release
                .events
                .iter()
                .any(|e| matches!(e, CanvasEvent::DropRequested { .. }))
        );
        let moved = &store.graph().nodes[&node];
        assert_eq!(moved.container, None);
        assert!(moved.pos.x > 400.0);
    }
}

#[test]
fn underdamped_zoom_clamps_before_projecting_the_anchor_and_reverses_immediately() {
    let (mut store, _, _) = scene();
    let mut profile = CanvasProfile::default();
    let range = ZoomRange::new(0.6, 2.5);
    profile.camera.zoom_range = range;
    let mut engine = CanvasEngine::new(profile);
    frame(&mut engine, &store);
    let world = CanvasPoint::new(125.0, 75.0);
    let spring = ViewportTransition::spring(0.24, 0.2);
    for (start, end) in [(range.min(), range.max()), (range.max(), range.min())] {
        assert!(engine.center_on_with_insets(SIZE, world, start, HUD, None));
        assert!(engine.center_on_with_insets(SIZE, world, end, HUD, Some(spring)));
        for _ in 0..20 {
            send(
                &mut engine,
                &mut store,
                CanvasInput::Tick { dt_secs: 0.005 },
            );
            let current = engine.viewport();
            assert!(
                current
                    .screen_point_for_canvas(world)
                    .unwrap()
                    .distance_to(SAFE_CENTER)
                    < 0.5
            );
            if current.zoom == end {
                break;
            }
        }
        assert_eq!(engine.viewport().zoom, end);
        assert!(engine.needs_tick());
        assert!(engine.center_on_with_insets(SIZE, world, start, HUD, Some(spring)));
        send(
            &mut engine,
            &mut store,
            CanvasInput::Tick { dt_secs: 0.001 },
        );
        assert!((engine.viewport().zoom - end) * (start - end) > 0.0);
    }
}

#[test]
fn extreme_springs_are_bounded_invalid_parameters_snap_and_seconds_preserve_precision() {
    const DURATION: ViewportTransition = ViewportTransition::seconds(0.01234);
    assert_eq!(DURATION.duration_secs, 0.01234);
    assert_eq!(DURATION.curve(), ViewportTransition::FAST.curve());
    let (mut store, _, _) = scene();
    let mut engine = CanvasEngine::default();
    frame(&mut engine, &store);
    let target = ViewportTransform::new(CanvasPoint::new(300.0, 50.0), 2.0).unwrap();
    let transition = ViewportTransition::spring(0.24, 1e20);
    assert!(engine.animate_viewport_to(target, transition).needs_tick);
    for _ in 0..610 {
        if !engine.needs_tick() {
            break;
        }
        send(&mut engine, &mut store, CanvasInput::Tick { dt_secs: 0.01 });
    }
    assert!(!engine.needs_tick());
    assert_eq!(engine.viewport(), target);
    let mut animator = ViewportAnimator::default();
    let from = ViewportTransform::default();
    for bad in [f32::NAN, f32::INFINITY, 0.0, -1.0] {
        for spring in [
            ViewportTransition::spring(bad, 1.0),
            ViewportTransition::spring(0.24, bad),
        ] {
            assert_eq!(animator.start(from, target, spring, FREE), Some(target));
            assert!(!animator.is_active());
        }
    }
    for (response, damping, bounded_response, bounded_damping) in
        [(1e-9, 1e-9, 0.01, 0.15), (1e20, 1e20, 5.0, 4.0)]
    {
        animator.cancel();
        let mut bounded = ViewportAnimator::default();
        animator.start(
            from,
            target,
            ViewportTransition::spring(response, damping),
            FREE,
        );
        bounded.start(
            from,
            target,
            ViewportTransition::spring(bounded_response, bounded_damping),
            FREE,
        );
        assert_eq!(
            animator.advance(0.001, SIZE, FREE),
            bounded.advance(0.001, SIZE, FREE)
        );
    }
    // Even a displacement far above the settling tolerance has a finite deadline.
    let huge = ViewportTransform::new(CanvasPoint::new(1e25, 0.0), 1.0).unwrap();
    animator.cancel();
    animator.start(from, huge, transition, FREE);
    assert_eq!(animator.advance(6.0, SIZE, FREE), Some(huge));
    assert!(!animator.is_active());
}

#[test]
fn spring_retarget_at_current_position_brakes_instead_of_stopping_abruptly() {
    let mut animator = ViewportAnimator::default();
    let from = ViewportTransform::default();
    for transition in [
        ViewportTransition::SPRING,
        ViewportTransition::FAST,
        ViewportTransition::INSTANT,
    ] {
        animator.start_coast(
            from,
            ViewDelta::new(2000.0, 0.0),
            PanInertia::default(),
            FREE,
        );
        assert_eq!(animator.start(from, from, transition, FREE), Some(from));
        if transition == ViewportTransition::SPRING {
            assert!(animator.advance(0.01, SIZE, FREE).unwrap().pan.x > 0.0);
            assert_eq!(animator.advance(2.0, SIZE, FREE), Some(from));
        }
        assert!(!animator.is_active());
    }
    animator.start(from, from, ViewportTransition::SPRING, FREE);
    assert!(!animator.is_active());
}

#[test]
fn wall_contact_removes_only_outward_momentum() {
    let mut animator = ViewportAnimator::default();
    let bounds = ViewportConstraints::with_translate_extent(
        SIZE,
        CanvasRect::new(CanvasPoint::default(), CanvasSize::new(1500.0, 1200.0)),
    );
    let from = ViewportTransform::new(CanvasPoint::new(-180.0, -320.0), 1.0).unwrap();
    let target = ViewportTransform::new(CanvasPoint::new(0.0, -500.0), 1.0).unwrap();
    let spring = ViewportTransition::spring(0.24, 0.2);
    animator.start(from, target, spring, bounds);
    let wall = animator.advance(0.08, SIZE, bounds).unwrap();
    assert_eq!(wall, target);
    animator.start(wall, from, spring, bounds);
    let reversed = animator.advance(0.001, SIZE, bounds).unwrap();
    assert!(reversed.pan.x < wall.pan.x && reversed.pan.y > wall.pan.y);
    animator.start_coast(
        from,
        ViewDelta::new(3000.0, 500.0),
        PanInertia::default(),
        bounds,
    );
    let wall = animator.advance(0.15, SIZE, bounds).unwrap();
    assert_eq!(wall.pan.x, 0.0);
    let slide = animator.advance(0.03, SIZE, bounds).unwrap();
    assert_eq!(slide.pan.x, wall.pan.x);
    assert!(slide.pan.y > wall.pan.y);
}

#[test]
fn coast_accumulates_subpixel_steps_at_large_pan() {
    let mut animator = ViewportAnimator::default();
    let from = ViewportTransform::new(CanvasPoint::new(100_000.0, 0.0), 1.0).unwrap();
    animator.start_coast(
        from,
        ViewDelta::new(3000.0, 0.0),
        PanInertia::default(),
        FREE,
    );
    let mut single = animator.clone();
    let mut last = from;
    for _ in 0..1000 {
        last = animator.advance(1e-7, SIZE, FREE).unwrap();
        assert!(animator.is_active());
    }
    assert!(last.pan.x > from.pan.x);
    assert_eq!(Some(last), single.advance(1e-4, SIZE, FREE));
}

#[test]
fn flick_history_coalesces_frame_bursts_and_rejects_reversed_or_invalid_time() {
    let pan = |x, time| {
        let mut p = sample(ViewPoint::new(x, 300.0), time);
        p.button = PointerButton::Middle;
        p
    };
    for time in [0.02, 0.005, f64::NAN, f64::INFINITY] {
        let (mut store, _, _) = scene();
        let mut profile = CanvasProfile::default();
        profile.motion.pan_inertia = Some(PanInertia::default());
        let mut engine = CanvasEngine::new(profile);
        send(
            &mut engine,
            &mut store,
            CanvasInput::PointerDown(pan(100.0, 0.0)),
        );
        send(
            &mut engine,
            &mut store,
            CanvasInput::PointerMove(pan(120.0, 0.01)),
        );
        if time == 0.02 {
            for x in 121..140 {
                send(
                    &mut engine,
                    &mut store,
                    CanvasInput::PointerMove(pan(x as f32, time)),
                );
            }
        }
        send(
            &mut engine,
            &mut store,
            CanvasInput::PointerMove(pan(140.0, time)),
        );
        let release = send(
            &mut engine,
            &mut store,
            CanvasInput::PointerUp(pan(140.0, 0.02)),
        );
        assert_eq!(release.needs_tick, time == 0.02);
        if release.needs_tick {
            send(&mut engine, &mut store, CanvasInput::Tick { dt_secs: 0.01 });
            assert!(engine.viewport().pan.x > 58.0);
        }
    }
}

#[test]
fn smooth_wheel_interrupts_fit_from_rendered_zoom_with_continuous_velocity() {
    let (mut store, _, _) = scene();
    let mut profile = CanvasProfile::default();
    profile.bindings.wheel_mode = WheelMode::Zoom;
    profile.motion.wheel_zoom_smoothing = Some(jellyflow::ViewportTransition::seconds(0.16));
    let mut engine = CanvasEngine::new(profile);
    assert!(engine.fit_view(&store, SIZE, 0.0, Some(ViewportTransition::SMOOTH)));
    send(&mut engine, &mut store, CanvasInput::Tick { dt_secs: 0.01 });
    let zoom = engine.viewport().zoom;
    assert!(zoom > 1.0 && engine.viewport_destination().zoom > zoom);
    let out = WheelSample::new(
        SAFE_CENTER,
        ViewDelta::new(0.0, -40.0),
        ModifiersState::default(),
        SIZE,
    );
    assert!(send(&mut engine, &mut store, CanvasInput::Wheel(out)).needs_tick);
    assert!(engine.viewport_destination().zoom < zoom);
    send(
        &mut engine,
        &mut store,
        CanvasInput::Tick { dt_secs: 0.001 },
    );
    assert!(engine.viewport().zoom > zoom);
    let goal = engine.viewport_destination();
    settle(&mut engine, &mut store);
    assert_eq!(engine.viewport(), goal);
}

#[test]
fn launch_floor_and_stop_speed_are_independent() {
    let inertia = PanInertia::default()
        .with_launch_speed(260.)
        .with_stop_speed(12.);
    let launch = |policy, speed| {
        let mut animator = ViewportAnimator::default();
        animator.start_coast(
            ViewportTransform::default(),
            ViewDelta::new(speed, 0.),
            policy,
            FREE,
        );
        animator
    };
    assert_eq!(PanInertia::default().launch_speed_px_per_sec, 180.);
    assert_eq!(PanInertia::smooth().launch_speed_px_per_sec, 140.);
    assert_eq!(PanInertia::crisp().launch_speed_px_per_sec, 200.);
    for speed in [120., 260_f32.next_down()] {
        assert!(!launch(inertia, speed).is_active());
    }
    assert!(launch(inertia, 260.).is_active());
    assert!(launch(inertia.with_launch_speed(0.), 12.).is_active());
    assert!(!launch(inertia.with_launch_speed(0.), 12_f32.next_down()).is_active());
    for policy in [
        inertia.with_launch_speed(f32::NAN),
        inertia.with_launch_speed(-1.),
        inertia.with_max_speed(259.),
        inertia.with_stop_speed(0.),
        inertia.with_decay_rate(f32::INFINITY),
    ] {
        let mut motion = jellyflow::MotionProfile::instant();
        motion.pan_inertia = Some(policy);
        assert!(motion.is_instant());
        assert!(!launch(policy, 800.).is_active());
    }
    let mut animator = launch(inertia, 800.);
    let dt = 0.005;
    let mut last = 0.;
    for step in 1..=120 {
        let pos = animator.advance(dt, SIZE, FREE).unwrap().pan.x;
        let speed = 800. * (-inertia.decay_rate * step as f32 * dt).exp();
        assert!(((pos - last) / dt - speed).abs() < 0.03 * speed);
        assert_eq!(animator.is_active(), speed >= 12.);
        if !animator.is_active() {
            assert!(speed > 11.);
            return;
        }
        last = pos;
    }
    panic!("the coast did not settle");
}

#[test]
fn smooth_wheel_brakes_a_flick_or_flight_without_reversing() {
    for smoothing in [
        ViewportTransition::spring(0.1, 1.),
        ViewportTransition::FAST,
    ] {
        for (coast, capped) in [(true, false), (false, false), (true, true), (false, true)] {
            let (mut store, _, _) = scene();
            let mut profile = CanvasProfile::default();
            profile.bindings.wheel_mode = WheelMode::Zoom;
            profile.motion.wheel_zoom_smoothing = Some(smoothing);
            if capped {
                profile.motion.pan_inertia = Some(PanInertia::default().with_decay_rate(80.));
            }
            let mut engine = CanvasEngine::new(profile);
            frame(&mut engine, &store);
            if coast {
                assert!(flick(&mut engine, &mut store, 0.04).needs_tick);
            } else {
                let flight = if capped {
                    ViewportTransition::seconds(0.06)
                } else {
                    ViewportTransition::SPRING
                };
                engine.pan_by(ViewDelta::new(400., 0.), Some(flight));
            }
            let tick = |engine: &mut CanvasEngine, store: &mut GraphStore, dt_secs| {
                send(engine, store, CanvasInput::Tick { dt_secs });
                engine.viewport().pan.x
            };
            let before = tick(&mut engine, &mut store, 0.025);
            let start = tick(&mut engine, &mut store, 0.0001);
            // The left edge isolates forward pan from the anchor's zoom translation.
            assert!(send(&mut engine, &mut store, wheel(ViewPoint::new(0., 250.))).needs_tick);
            let mut goal = engine.viewport_destination();
            assert!(goal.zoom > 1. && goal.pan.x > start);
            if !coast {
                assert!(goal.pan.x <= 400.);
                if capped {
                    assert_eq!(goal.pan.x, 400.);
                }
            }
            let mut last = tick(&mut engine, &mut store, 0.0001);
            assert!(last > start && ((last - start) / (start - before) - 1.).abs() < 0.02);
            for step in 0..160 {
                if (1..=3).contains(&step) {
                    assert!(
                        send(&mut engine, &mut store, wheel(ViewPoint::new(0., 250.))).needs_tick
                    );
                    let next = engine.viewport_destination();
                    assert!(next.zoom > goal.zoom && next.pan.x > last);
                    goal = next;
                }
                let x = tick(&mut engine, &mut store, 0.005);
                assert!(
                    x <= goal.pan.x && (x > last || x == goal.pan.x),
                    "{last} -> {x}, goal {goal:?}"
                );
                last = x;
                if !engine.needs_tick() {
                    break;
                }
            }
            assert!(!engine.is_viewport_moving());
            assert_eq!(engine.viewport(), goal);
        }
    }
}

#[test]
fn direct_zoom_cancels_coasting_without_carry() {
    let anchor = ViewPoint::new(0., 120.);
    let mut direct = WheelSample::new(
        anchor,
        ViewDelta::new(0., 40.),
        ModifiersState::default(),
        SIZE,
    );
    direct.pre_smoothed = true;
    for input in [
        CanvasInput::Pinch(PinchSample::new(anchor, 1.2, SIZE)),
        CanvasInput::Wheel(direct),
    ] {
        let (mut store, _, _) = scene();
        let mut profile = CanvasProfile::default();
        profile.bindings.wheel_mode = WheelMode::Zoom;
        let mut engine = CanvasEngine::new(profile);
        assert!(flick(&mut engine, &mut store, 0.04).needs_tick);
        let before = engine.viewport();
        let effects = send(&mut engine, &mut store, input);
        assert!(effects.consumed && !effects.needs_tick);
        assert_eq!(engine.viewport().pan.x, before.pan.x);
        assert!(engine.viewport().zoom > before.zoom);
        assert!(!engine.is_camera_active());
        let snapped = engine.viewport();
        engine.on_viewport_settle_timer_elapsed();
        assert!(!engine.is_viewport_moving());
        assert_eq!(engine.viewport(), snapped);
    }
}

#[test]
fn reduced_motion_reports_camera_and_layout_snaps_and_then_stays_idle() {
    let (store, a, _) = scene();
    let mut engine = CanvasEngine::default();
    frame(&mut engine, &store);
    let target = ViewportTransform::new(CanvasPoint::new(123.0, 456.0), 1.5).unwrap();
    engine.animate_viewport_to(target, ViewportTransition::SPRING);
    let snap = engine.set_reduce_motion_with_effects(true);
    assert!(snap.redraw && !snap.needs_tick);
    assert!(
        matches!(snap.events.as_slice(), [CanvasEvent::ViewportChanged {viewport, ..},CanvasEvent::ViewportSettled(_)] if *viewport == target)
    );
    assert!(!engine.set_reduce_motion_with_effects(true).redraw);
    engine.set_reduce_motion(false);
    let mut before = engine.capture_layout_snapshot(&store);
    before.insert(a, CanvasPoint::default());
    assert!(engine.animate_layout_from(&before, &store));
    let snap = engine.set_reduce_motion_with_effects(true);
    assert!(
        snap.redraw && snap.events == [CanvasEvent::LayoutAnimationSettled] && !snap.needs_tick
    );
}

#[test]
fn legacy_minimap_keeps_stationary_drag_blocked_across_modifiers_and_ticks() {
    let (mut store, _, _) = scene();
    let mut engine = CanvasEngine::default();
    let mut ctx = InputContext::default();
    ctx.minimap_rect = Some(ViewRect::new(
        ViewPoint::default(),
        ViewSize::new(90.0, 200.0),
    ));
    let start = sample(ViewPoint::new(180.0, 160.0), 0.0);
    let hidden = sample(ViewPoint::new(3.0, 160.0), 0.1);
    engine.dispatch(&mut store, CanvasInput::PointerDown(start), ctx);
    engine.dispatch(&mut store, CanvasInput::PointerMove(hidden), ctx);
    let mut mods = ModifiersState::default();
    mods.alt = true;
    for input in [
        CanvasInput::ModifiersChanged(mods),
        CanvasInput::Tick { dt_secs: 0.02 },
    ] {
        let effects = send(&mut engine, &mut store, input);
        let state = engine.presentation(&store);
        assert!(!state.dragging_nodes.is_empty());
        assert!(!effects.needs_tick && state.drop_preview.is_none());
        assert_eq!(engine.viewport(), ViewportTransform::default());
    }
}
