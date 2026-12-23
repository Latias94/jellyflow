use super::*;

#[test]
fn safe_camera_helpers_center_contain_and_pan_from_the_destination() {
    let mut engine = CanvasEngine::default();
    engine.set_viewport_size(SIZE);
    engine.set_safe_insets(ViewInsets::new(20.0, 80.0, 40.0, 160.0));
    let original = engine.viewport();
    let world = point(900.0, 700.0);
    let centered = engine.viewport_centered_on(SIZE, world, 2.0).unwrap();
    let safe = engine
        .viewport_metrics(SIZE)
        .effective_safe_view_rect()
        .unwrap();
    assert_eq!(world.to_view_point(centered), safe.center());
    assert_eq!(engine.viewport(), original);
    assert!(
        engine
            .viewport_centered_on(SIZE, point(f32::NAN, 0.0), 2.0)
            .is_none()
    );
    assert!(engine.viewport_centered_on(SIZE, world, 0.0).is_none());
    engine.animate_viewport_to(centered, ViewportTransition::SMOOTH);
    let shift = ViewDelta::new(40.0, -60.0);
    assert!(
        engine
            .pan_by(shift, Some(ViewportTransition::SMOOTH))
            .needs_tick
    );
    let shifted = ViewportTransform::new(centered.pan + point(20.0, -30.0), 2.0).unwrap();
    assert_eq!(engine.viewport_destination(), shifted);
    assert_eq!(engine.viewport(), original);
    let instant = engine.pan_by(ViewDelta::new(-40.0, 60.0), None);
    assert_eq!(engine.viewport(), centered);
    assert_eq!(engine.viewport_destination(), centered);
    assert!(!instant.needs_tick);
    assert!(engine.is_rect_in_safe_viewport(rect(850.0, 680.0, 100.0, 40.0), SIZE));
    assert!(!engine.is_rect_in_safe_viewport(rect(850.0, 680.0, 400.0, 40.0), SIZE));
    assert!(!engine.is_rect_in_safe_viewport(CanvasRect::default(), SIZE));
}

#[test]
fn repeating_set_zoom_preserves_ease_and_spring_motion_samples() {
    for transition in [ViewportTransition::SMOOTH, ViewportTransition::SPRING] {
        let mut store = GraphStore::new(Graph::new());
        let mut control = CanvasEngine::default();
        let mut repeating = CanvasEngine::default();
        for engine in [&mut control, &mut repeating] {
            engine.sync(&store);
            engine.set_safe_insets(ViewInsets::new(20.0, 40.0, 50.0, 200.0));
            assert!(engine.set_zoom(SIZE, 1.75, Some(transition)));
        }
        for _ in 0..60 {
            let previous = repeating.viewport();
            assert!(repeating.set_zoom(SIZE, 1.75, Some(transition)));
            assert_eq!(repeating.viewport(), previous);
            let tick = CanvasInput::Tick {
                dt_secs: 1.0 / 60.0,
            };
            send(&mut control, &mut store, tick.clone());
            send(&mut repeating, &mut store, tick);
            assert_eq!(control.viewport(), repeating.viewport());
        }
        assert!(!repeating.needs_tick());
        close(repeating.viewport().zoom, 1.75);
    }
}

#[test]
fn dynamic_world_extent_reclamps_viewport_flight_and_coasting_velocity() {
    let extent = rect(0.0, 0.0, 1000.0, 800.0);
    let small = ViewSize::new(300.0, 250.0);
    let large = ViewSize::new(750.0, 620.0);
    let mut profile = CanvasProfile::default();
    profile.camera.constraints = ViewportConstraints::with_world_extent(extent);
    let mut store = GraphStore::new(Graph::new());
    let mut engine = CanvasEngine::new(profile);
    engine.sync(&store);
    engine.set_viewport_size(small);
    engine.set_viewport(ViewportTransform::new(point(-400.0, -100.0), 1.0).unwrap());
    let goal = ViewportTransform::new(point(-680.0, -500.0), 1.0).unwrap();
    engine.animate_viewport_to(goal, ViewportTransition::SMOOTH);
    send(&mut engine, &mut store, CanvasInput::Tick { dt_secs: 0.02 });
    engine.set_viewport_size(large);
    assert_eq!(engine.viewport().pan.x, -250.0);
    assert_eq!(engine.viewport_destination().pan, point(-250.0, -180.0));
    let before = engine.viewport();
    send(
        &mut engine,
        &mut store,
        CanvasInput::Tick { dt_secs: 0.00001 },
    );
    assert!(before.pan.distance_to(engine.viewport().pan) < 0.1);
    for _ in 0..20 {
        send(&mut engine, &mut store, CanvasInput::Tick { dt_secs: 0.02 });
        assert!(engine.viewport().pan.x >= -250.0 && engine.viewport().pan.y >= -180.0);
    }
    assert_eq!(engine.viewport().pan, point(-250.0, -180.0));
    assert!(!engine.needs_tick());

    profile.motion.pan_inertia = Some(PanInertia::default());
    let mut engine = CanvasEngine::new(profile);
    engine.sync(&store);
    engine.set_viewport_size(small);
    engine.set_viewport(ViewportTransform::new(point(-400.0, -100.0), 1.0).unwrap());
    let pan = |x, time| {
        let mut sample = pointer(x, 100.0, time);
        sample.button = PointerButton::Middle;
        sample.viewport_size = small;
        sample
    };
    send(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown(pan(170.0, 1.0)),
    );
    send(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove(pan(110.0, 1.02)),
    );
    send(
        &mut engine,
        &mut store,
        CanvasInput::PointerUp(pan(90.0, 1.04)),
    );
    assert!(engine.needs_tick());
    engine.set_viewport_size(large);
    assert_eq!(engine.viewport().pan, point(-250.0, -100.0));
    assert!(!engine.needs_tick());
}

#[test]
fn back_to_content_fallback_chooses_the_card_near_the_pending_destination() {
    let mut graph: Graph = Graph::new();
    graph.add_node(card(1, -4000.0, 200.0));
    graph.add_node(card(2, 4000.0, 200.0));
    let store = GraphStore::new(graph);
    let mut profile = CanvasProfile::default();
    profile.camera.zoom_range = ZoomRange::new(1.0, 4.0);
    let mut engine = CanvasEngine::new(profile);
    frame(&mut engine, &store);
    engine.set_viewport(ViewportTransform::new(point(4000.0, 0.0), 1.0).unwrap());
    let right = rect(4000.0, 200.0, 100.0, 60.0);
    let target = engine
        .viewport_centered_on(SIZE, right.center().unwrap(), 1.0)
        .unwrap();
    engine.animate_viewport_to(target, ViewportTransition::SMOOTH);
    assert!(engine.back_to_content(&store, SIZE, 20.0, None));
    assert!(engine.is_rect_in_safe_viewport(right, SIZE));
}

#[test]
fn focus_refuses_hidden_nodes_and_reveal_defaults_to_resting_motion_geometry() {
    let mut graph: Graph = Graph::new();
    let node = graph.add_node(card(1, 100.0, 200.0));
    let mut hidden = card(2, 650.0, 100.0);
    hidden.hidden = true;
    let hidden = graph.add_node(hidden);
    let view_hidden = graph.add_node(card(3, 1100.0, 600.0));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    frame(&mut engine, &store);
    engine.set_view_node_hidden(&store, view_hidden, true);
    let before = engine.viewport_destination();
    for id in [hidden, view_hidden] {
        let effects = engine.focus_node(&store, id, 1.5, Some(ViewportTransition::SMOOTH));
        assert!(!effects.redraw && effects.events.is_empty());
        assert_eq!(engine.viewport_destination(), before);
    }
    let capture = engine.capture_layout_position_snapshot(&store);
    store.move_nodes([(node, point(1400.0, 200.0))]).unwrap();
    assert!(engine.animate_layout_from(&capture, &store));
    let options = RevealOptions::default()
        .with_margin_px(0.0)
        .with_respect_occluders(false);
    let resting = engine
        .plan_reveal(&store, RevealTarget::Node(node), SIZE, options)
        .unwrap();
    let presented = engine
        .plan_reveal(
            &store,
            RevealTarget::Node(node),
            SIZE,
            options.with_geometry_source(RevealGeometrySource::Presented),
        )
        .unwrap();
    assert_eq!(presented.outcome, RevealOutcome::Unchanged);
    assert_eq!(resting.outcome, RevealOutcome::Revealed);
    close(resting.target_viewport.pan.x, -700.0);
    let live = engine.capture_layout_position_snapshot(&store);
    assert_eq!(live.positions[&node], point(100.0, 200.0));
}

#[test]
fn layout_snapshots_stamp_documents_and_read_the_collapsed_rect() {
    let mut graph: Graph = Graph::new();
    let folded = graph.add_node(
        card(1, 250.0, 220.0)
            .with_origin((0.5, 0.5))
            .with_is_container(true)
            .with_container_collapsed(true),
    );
    let mut store = GraphStore::new(graph);
    let mut other_graph: Graph = Graph::new();
    other_graph.add_node(card(1, 500.0, 400.0));
    let other = GraphStore::new(other_graph);
    let mut engine = CanvasEngine::default();
    let cold = engine.capture_layout_rect_snapshot(&store);
    assert_eq!(cold.sizes[&folded], CanvasSize::new(100.0, 44.0));
    frame(&mut engine, &store);
    let old_doc = store.document_key();
    let position = engine.capture_layout_position_snapshot(&store);
    let legacy = engine.capture_layout_snapshot(&store);
    let rects = engine.capture_layout_rect_snapshot(&store);
    for snapshot in [&position, &legacy, &rects] {
        assert_eq!(snapshot.document_key(), Some(old_doc));
        assert_eq!(snapshot.positions[&folded], point(250.0, 220.0));
    }
    assert_eq!(rects.sizes[&folded], CanvasSize::new(100.0, 44.0));
    assert!(LayoutSnapshot::default().document_key().is_none());
    let goal = ViewportTransform::new(point(70.0, 100.0), 2.0).unwrap();
    engine.animate_viewport_to(goal, ViewportTransition::SMOOTH);
    assert!(!engine.animate_layout_from(&position, &other));
    assert!(!engine.animate_layout_from_rect_snapshot(&rects, &other));
    assert_eq!(engine.document_key(), Some(old_doc));
    assert_eq!(engine.viewport_destination(), goal);
    store.replace_graph(store.graph().clone()).unwrap();
    assert_eq!(store.document_key().source_id(), old_doc.source_id());
    assert_ne!(store.document_key(), old_doc);
    assert!(!engine.animate_layout_from(&legacy, &store));
    assert!(!engine.animate_layout_from_rect_snapshot(&rects, &store));
    assert_eq!(engine.document_key(), Some(old_doc));
    assert_eq!(engine.viewport_destination(), goal);
    assert!(!engine.is_layout_animating());
}

#[test]
fn bend_policy_revocation_during_move_or_before_release_discards_the_preview() {
    for move_again in [true, false] {
        let mut graph: Graph = Graph::new();
        let a = graph.add_node(card(1, 100.0, 220.0));
        let b = graph.add_node(card(2, 550.0, 220.0));
        let edge = graph.add_edge(Edge::between_nodes(a, b).with_route(EdgeRoute::arc(0.2)));
        let mut store = GraphStore::new(graph.clone());
        let mut engine = CanvasEngine::default();
        let mut selection = Selection::default();
        selection.edges.insert(edge);
        engine.set_selection(&store, selection);
        let plan = frame(&mut engine, &store);
        let at = plan.bend_handles()[0].screen_pos;
        let down = pointer(at.x, at.y, 1.0);
        let end = pointer(at.x, at.y - 42.0, 1.1);
        send(&mut engine, &mut store, CanvasInput::PointerDown(down));
        send(&mut engine, &mut store, CanvasInput::PointerMove(end));
        assert!(engine.presentation(&store).bending_edge.is_some());
        store.set_policy(GraphPolicy::default().with_bendable(false));
        if move_again {
            let result = send(&mut engine, &mut store, CanvasInput::PointerMove(end));
            assert_eq!(result.capture, PointerCaptureEffect::Release);
            assert!(engine.presentation(&store).bending_edge.is_none());
        }
        let result = send(&mut engine, &mut store, CanvasInput::PointerUp(end));
        assert!(!matches!(
            result.last_apply_outcome().cloned(),
            Some(ApplyOutcome::Applied(_))
        ));
        assert_eq!(store.graph(), &graph);
        assert!(!engine.has_active_gesture());
        assert!(!store.undo());
    }
}

#[test]
fn equal_setters_keep_pending_frames_and_disabling_space_pan_releases_the_latch() {
    let mut graph: Graph = Graph::new();
    let node = graph.add_node(card(1, 100.0, 100.0));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    engine.set_tool_mode(ToolMode::Custom);
    engine.select_node(&store, Some(node));
    let down = pointer(140.0, 140.0, 1.0);
    send(&mut engine, &mut store, CanvasInput::PointerDown(down));
    let profile = *engine.profile();
    let equal = engine.set_profile(profile);
    assert!(equal.events.is_empty() && !equal.redraw);
    assert_eq!(engine.captured_button(), Some(PointerButton::Left));
    send(&mut engine, &mut store, CanvasInput::PointerUp(down));
    let mount = engine.begin_frame(&store, SIZE);
    engine.set_selection(&store, engine.view().selection().clone());
    let plan = engine.finish_frame(&store, mount, []);
    assert_eq!(plan.foreground_nodes[0].id, node);
    assert!(engine.hit_plan().is_some());
    let space = CanvasInput::Key(KeySample::new(LogicalKey::Space, ModifiersState::default()));
    assert_eq!(
        send(&mut engine, &mut store, space).cursor,
        Some(CursorHint::Grab)
    );
    let mut bindings = profile.bindings;
    bindings.space_left_pan = false;
    assert!(engine.set_input_bindings(bindings));
    let effects = send(&mut engine, &mut store, CanvasInput::PointerDown(down));
    assert!(effects.events.iter().any(|event| matches!(
        event,
        CanvasEvent::CustomPointer(CustomPointerEvent {
            phase: CustomPointerPhase::Down,
            ..
        })
    )));
}
