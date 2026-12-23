use super::*;

#[test]
fn pan_zoom_and_settle_are_distinct_without_idle_ticks() {
    let mut store = GraphStore::new(Graph::new());
    let mut profile = CanvasProfile::workflow();
    profile.motion.pan_inertia = None;
    profile.motion.wheel_zoom_smoothing = None;
    let mut engine = CanvasEngine::new(profile);
    let anchor = ViewPoint::new(120.0, 120.0);
    frame(&mut engine, &store);

    let mut pan = pointer(250.0, 180.0, 1.0);
    pan.button = PointerButton::Middle;
    send(&mut engine, &mut store, CanvasInput::PointerDown(pan));
    pan.view_pos.x += 50.0;
    pan.timestamp_secs += 0.025;
    send(&mut engine, &mut store, CanvasInput::PointerMove(pan));
    assert!(engine.is_panning());
    assert!(!engine.is_zooming());
    let presentation = engine.presentation(&store);
    assert!(presentation.is_panning());
    assert_eq!(presentation.zoom_scale_ratio(), 1.0);
    send(&mut engine, &mut store, CanvasInput::PointerUp(pan));
    assert_eq!(engine.viewport_motion_kind(), ViewportMotionKind::Idle);
    assert!(!engine.needs_tick());

    let wheel = WheelSample::new(
        anchor,
        ViewDelta::new(0.0, 72.0),
        ModifiersState::default(),
        SIZE,
    )
    .with_source(WheelSource::MouseWheel);
    let wheel = send(&mut engine, &mut store, CanvasInput::Wheel(wheel));
    assert_eq!(
        wheel.wake.unwrap().settle.unwrap().delay_secs,
        DEFAULT_VIEWPORT_SETTLE_DELAY_SECS
    );
    assert!(engine.is_zooming());
    assert_eq!(engine.settled_zoom(), 1.0);
    assert!(!wheel.needs_tick);

    let next = send(
        &mut engine,
        &mut store,
        CanvasInput::Pinch(PinchSample::new(anchor, 1.2, SIZE)),
    );
    assert!(matches!(
        next.viewport_timer,
        ViewportTimerAction::Schedule(_)
    ));
    let pan_only = PinchSample::new(anchor, 1.0, SIZE).with_pan_delta(ViewDelta::new(10.0, 15.0));
    send(&mut engine, &mut store, CanvasInput::Pinch(pan_only));
    assert!(engine.is_zooming());
    let presentation = engine.presentation(&store);
    assert!(presentation.is_zooming());
    assert_eq!(
        presentation.viewport_motion_kind(),
        ViewportMotionKind::Zooming
    );
    close(presentation.zoom_scale_ratio(), engine.viewport().zoom);
    close(engine.zoom_scale_ratio(), presentation.zoom_scale_ratio());
    assert_eq!(presentation.settled_zoom(), 1.0);
    let effects = engine.on_viewport_settle_timer_elapsed();
    assert!(
        effects
            .events
            .iter()
            .any(|event| matches!(event, CanvasEvent::ViewportSettled(_)))
    );
    assert!(effects.redraw);
    assert!(!effects.needs_tick);
    assert_eq!(engine.viewport_motion_kind(), ViewportMotionKind::Idle);
    assert_eq!(engine.settled_zoom(), engine.viewport().zoom);
    assert_eq!(engine.zoom_scale_ratio(), 1.0);
    assert_eq!(
        engine
            .on_viewport_settle_timer_elapsed()
            .events
            .iter()
            .find_map(|event| if let CanvasEvent::ViewportSettled(value) = event {
                Some(*value)
            } else {
                None
            }),
        None
    );

    send(&mut engine, &mut store, CanvasInput::Pinch(pan_only));
    assert!(engine.is_panning());
    assert_eq!(engine.zoom_scale_ratio(), 1.0);
    engine.on_viewport_settle_timer_elapsed();
    assert_eq!(engine.viewport_motion_kind(), ViewportMotionKind::Idle);
}

#[test]
fn camera_flights_freeze_zoom_until_the_final_frame_and_instant_moves_settle() {
    let mut graph = Graph::new();
    graph.add_node(card(1, 20.0, 20.0));
    let mut store = GraphStore::new(graph);
    for operation in ["zoom_by", "set_zoom", "fit_view", "pan_by"] {
        let mut engine = CanvasEngine::default();
        engine.sync(&store);
        engine.set_viewport_size(SIZE);
        let transition = Some(ViewportTransition::millis(80));
        match operation {
            "zoom_by" => assert!(engine.zoom_by(SIZE, 1.8, transition)),
            "set_zoom" => assert!(engine.set_zoom(SIZE, 1.8, transition)),
            "fit_view" => assert!(engine.fit_view(&store, SIZE, 24.0, transition)),
            "pan_by" => assert!(
                engine
                    .pan_by(ViewDelta::new(25.0, 10.0), transition)
                    .needs_tick
            ),
            _ => unreachable!(),
        }
        let kind = if operation == "pan_by" {
            ViewportMotionKind::Panning
        } else {
            ViewportMotionKind::Zooming
        };
        assert_eq!(engine.viewport_motion_kind(), kind, "{operation}");
        assert_eq!(engine.settled_zoom(), 1.0);
        send(&mut engine, &mut store, CanvasInput::Tick { dt_secs: 0.04 });
        assert_eq!(engine.viewport_motion_kind(), kind);
        let mut settled = false;
        for _ in 0..20 {
            if !engine.needs_tick() {
                break;
            }
            let effects = send(&mut engine, &mut store, CanvasInput::Tick { dt_secs: 0.04 });
            settled |= effects
                .events
                .iter()
                .any(|event| matches!(event, CanvasEvent::ViewportSettled(_)));
        }
        assert!(settled, "{operation}");
        assert_eq!(engine.viewport_motion_kind(), ViewportMotionKind::Idle);
        assert_eq!(engine.settled_zoom(), engine.viewport().zoom);
        assert!(!engine.needs_tick());
        assert!(engine.set_zoom(SIZE, 1.25, None));
        assert_eq!(engine.settled_zoom(), 1.25);
        assert_eq!(engine.zoom_scale_ratio(), 1.0);
        assert!(engine.back_to_content(&store, SIZE, 24.0, None));
        assert_ne!(engine.viewport().zoom, 1.25);
        assert_eq!(engine.viewport_motion_kind(), ViewportMotionKind::Idle);
        assert_eq!(engine.settled_zoom(), engine.viewport().zoom);
    }
}

#[test]
fn quantization_handles_ties_unsorted_levels_and_nonfinite_inputs() {
    assert_eq!(quantize_zoom_step(1.125, 0.25), 1.25);
    assert_eq!(quantize_zoom_step(0.02, 0.25), 0.25);
    assert_eq!(quantize_zoom_step(0.82, 0.0), 0.82);
    assert_eq!(quantize_zoom_step(f32::NAN, f32::INFINITY), 1.0);
    assert_eq!(quantize_zoom_levels(1.5, &[2.0, 0.0, f32::NAN, 1.0]), 1.0);
    assert_eq!(quantize_zoom_levels(1.6, &[f32::INFINITY, 1.0, 2.0]), 2.0);
    assert_eq!(quantize_zoom_levels(0.82, &[]), 0.82);
    assert_eq!(quantize_zoom_levels(-1.0, &[-2.0, 0.0]), 1.0);
    assert!(quantize_zoom_step(f32::MAX, 1e-20).is_finite());
}

#[test]
fn reveals_emit_programmatic_focus_transitions_and_stack_keeps_host_payloads() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(card(1, 60.0, 80.0));
    let target = graph.add_node(card(2, 440.0, 340.0));
    let store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    engine.set_viewport_size(SIZE);
    engine.set_focus_root(&store, Some(root));
    let options = RevealOptions::default().with_allow_exit_focus_root(true);
    let event = |root| CanvasEvent::FocusRootChanged {
        root,
        origin: ChangeOrigin::Programmatic,
    };
    let (plan, effects) = engine
        .begin_peek_reveal(&store, RevealTarget::Node(target), options, None)
        .unwrap();
    assert!(engine.has_active_modal_state());
    assert!(plan.exit_focus_root);
    assert_eq!(
        effects.events.iter().filter(|e| **e == event(None)).count(),
        1
    );
    let effects = engine.end_peek_reveal(&store, None).unwrap();
    assert_eq!(
        effects
            .events
            .iter()
            .filter(|e| **e == event(Some(root)))
            .count(),
        1
    );
    assert!(!engine.has_active_modal_state());
    let effects = engine.restore_reveal(&store, &plan.restore, None);
    assert!(
        effects
            .events
            .iter()
            .all(|event| !matches!(event, CanvasEvent::FocusRootChanged { .. }))
    );

    let mut stack = RevealReturnStack::with_max_len(2);
    stack.push(plan.restore.clone(), "oldest");
    stack.push(plan.restore.clone(), "kept");
    stack.push(plan.restore.clone(), "latest");
    assert_eq!(stack.max_len(), 2);
    assert_eq!(stack.len(), 2);
    assert_eq!(stack.peek().unwrap().1, "latest");
    assert_eq!(stack.pop(), Some((plan.restore.clone(), "latest")));
    assert_eq!(stack.pop().unwrap().1, "kept");
    assert!(stack.is_empty());
    stack.push(plan.restore.clone(), "clear me");
    stack.clear();
    assert!(stack.pop().is_none());
    let mut disabled = RevealReturnStack::with_max_len(0);
    disabled.push(plan.restore.clone(), ());
    assert!(disabled.is_empty());
    let mut bounded = RevealReturnStack::new();
    for _ in 0..=RevealReturnStack::<()>::MAX_LEN {
        bounded.push(plan.restore.clone(), ());
    }
    assert_eq!(bounded.len(), 64);
}
