use jellyflow::{
    ApplyOutcome, CanvasEngine, CanvasEvent, CanvasInput, CanvasPoint, CanvasProfile, CanvasRect,
    CanvasSize, CanvasView, Edge, EdgeRoute, Graph, GraphChange, GraphPolicy, GraphStore,
    HitTarget, InputContext, KeySample, LogicalKey, ModifiersState, Node, PinchSample,
    PointerButton, PointerCaptureEffect, PointerSample, Port, PortDirection, ViewDelta, ViewPoint,
    ViewRect, ViewSize, ViewportTransition, WheelSample,
};

use super::support::{VIEWPORT, key, pointer, scene_graph, two_node_store};

#[test]
fn node_resize_handles_clamping_top_left_origin_and_single_undo() {
    let (mut store, n1, _p1, _n2, _p2) = two_node_store();
    store.set_policy(GraphPolicy::default().with_resizable(true));
    let mut engine = CanvasEngine::default();
    engine.select_node(&store, Some(n1));

    // 1. Resize TopLeft corner inward by (+40, +20) -> opposite bottom-right (200, 100) stays pinned!
    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown,
        (0.0, 0.0),
    );
    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove,
        (40.0, 20.0),
    );
    let preview = engine
        .presentation(&store)
        .resizing_node
        .expect("active resize preview");
    assert_eq!(preview.size(), CanvasSize::new(160.0, 80.0));
    assert_eq!(preview.pos, CanvasPoint::new(40.0, 20.0));

    let up_out = pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerUp,
        (40.0, 20.0),
    );
    assert!(matches!(
        up_out.last_apply_outcome().cloned(),
        Some(ApplyOutcome::Applied(_))
    ));
    assert_eq!(store.graph().nodes[&n1].pos, CanvasPoint::new(40.0, 20.0));
    assert_eq!(
        store.graph().nodes[&n1].sizing.explicit_size(),
        Some(CanvasSize::new(160.0, 80.0))
    );

    // Move + Resize committed atomically -> ONE undo reverts both!
    assert!(store.undo());
    assert_eq!(store.graph().nodes[&n1].pos, CanvasPoint::new(0.0, 0.0));
    assert_eq!(
        store.graph().nodes[&n1].sizing.explicit_size(),
        Some(CanvasSize::new(200.0, 100.0))
    );

    // 2. Clamping to min_node_size when shrinking past minimum
    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown,
        (200.0, 100.0),
    );
    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove,
        (20.0, 10.0),
    );
    let clamped = engine.presentation(&store).resizing_node.unwrap();
    assert_eq!(clamped.size(), CanvasSize::new(120.0, 64.0));
}

#[test]
fn resize_alignment_snap_emits_guides_and_snaps_edges_flush_to_neighbor() {
    let mut graph: Graph = Graph::new();
    let n1 = graph.add_node(
        Node::new("box", CanvasPoint::new(0.0, 0.0), ())
            .with_fixed_size(CanvasSize::new(200.0, 100.0)),
    );
    // Neighbor right edge sits at x = 320.0, bottom edge at y = 240.0
    let _neighbor = graph.add_node(
        Node::new("box", CanvasPoint::new(120.0, 140.0), ())
            .with_fixed_size(CanvasSize::new(200.0, 100.0)),
    );
    let mut store = GraphStore::new(graph).with_policy(GraphPolicy::default().with_resizable(true));
    let mut profile = CanvasProfile::workflow();
    profile.gestures.alignment_snap_px = Some(8.0);
    let mut engine = CanvasEngine::new(profile);
    engine.select_node(&store, Some(n1));
    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown,
        (200.0, 100.0),
    );
    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove,
        (317.0, 236.0),
    );
    let pres = engine.presentation(&store);
    let resize = pres.resizing_node.expect("active resize preview");
    assert_eq!(resize.size(), CanvasSize::new(320.0, 240.0));
    assert!(pres.alignment_guides.iter().any(|g| {
        g.axis == jellyflow::AlignmentAxis::Vertical && (g.coordinate - 320.0).abs() < 0.01
    }));
    assert!(pres.alignment_guides.iter().any(|g| {
        g.axis == jellyflow::AlignmentAxis::Horizontal && (g.coordinate - 240.0).abs() < 0.01
    }));
}

#[test]
fn group_frame_z_index_layering_spatial_drag_alt_detach_and_set_edge_route() {
    let mut graph: Graph = Graph::new();
    let group_id = graph.add_node(Node::container_frame(
        "group",
        CanvasRect::new(CanvasPoint::new(0.0, 0.0), CanvasSize::new(360.0, 220.0)),
        (),
    ));
    let inner_id = graph.add_node(
        Node::new("op", CanvasPoint::new(40.0, 60.0), ())
            .with_fixed_size(CanvasSize::new(160.0, 80.0)),
    );
    let outer_id = graph.add_node(
        Node::new("op", CanvasPoint::new(500.0, 60.0), ())
            .with_fixed_size(CanvasSize::new(160.0, 80.0)),
    );
    let p_out = graph.add_port(Port::new(inner_id, "out", PortDirection::Out));
    let p_in = graph.add_port(Port::new(outer_id, "in", PortDirection::In));
    let edge_id = graph.add_edge(Edge::between_ports(inner_id, p_out, outer_id, p_in));

    let mut store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    let vp_rect = ViewRect::new(ViewPoint::default(), ViewSize::new(1000.0, 700.0));

    // 1. Even after bringing backdrop group_id to front, inner_id (z=0) stays strictly above group_id (z=-1)!
    view.bring_to_front(group_id);
    let vis = view.visible_nodes(&store, vp_rect, 0.0);
    assert_eq!(vis.first(), Some(&group_id));
    assert_eq!(
        view.pick_node(&store, ViewPoint::new(80.0, 90.0)),
        Some(inner_id),
        "higher z_index inner node must win pick_node over backdrop group frame"
    );
    assert_eq!(
        view.pick_node(&store, ViewPoint::new(320.0, 180.0)),
        Some(group_id),
        "empty interior of group frame still picks the group frame"
    );
    assert_eq!(view.nodes_contained_in(&store, group_id), vec![inner_id]);

    // 2. Dragging group_id carries inner_id atomically (1 Undo reverts both!), outer_id untouched
    let mut profile = CanvasProfile::workflow();
    profile.gestures.alignment_snap_px = None;
    let mut engine = CanvasEngine::new(profile);
    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown,
        (20.0, 12.0),
    );
    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove,
        (70.0, 42.0),
    );
    let released = pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerUp,
        (70.0, 42.0),
    );
    assert!(matches!(
        released.last_apply_outcome().cloned(),
        Some(ApplyOutcome::Applied(_))
    ));
    assert_eq!(
        store.graph().nodes[&group_id].pos,
        CanvasPoint::new(50.0, 30.0)
    );
    assert_eq!(
        store.graph().nodes[&inner_id].pos,
        CanvasPoint::new(90.0, 90.0)
    );
    assert_eq!(
        store.graph().nodes[&outer_id].pos,
        CanvasPoint::new(500.0, 60.0)
    );

    assert!(store.undo());
    assert_eq!(
        store.graph().nodes[&group_id].pos,
        CanvasPoint::new(0.0, 0.0)
    );
    assert_eq!(
        store.graph().nodes[&inner_id].pos,
        CanvasPoint::new(40.0, 60.0)
    );

    // 3. Alt-detached drag (`carry_group_members = false`) moves ONLY the group frame!
    let alt = |pos| {
        PointerSample::new(
            pos,
            PointerButton::Left,
            ModifiersState::new(false, true, false, false, false),
            VIEWPORT,
            f64::NAN,
            1,
        )
    };
    for input in [
        CanvasInput::PointerDown(alt(ViewPoint::new(20.0, 12.0))),
        CanvasInput::PointerMove(alt(ViewPoint::new(45.0, 22.0))),
        CanvasInput::PointerUp(alt(ViewPoint::new(45.0, 22.0))),
    ] {
        engine.dispatch(&mut store, input, InputContext::default());
    }
    assert_eq!(
        store.graph().nodes[&group_id].pos,
        CanvasPoint::new(25.0, 10.0)
    );
    assert_eq!(
        store.graph().nodes[&inner_id].pos,
        CanvasPoint::new(40.0, 60.0)
    );

    // 4. GraphChange::SetEdgeRoute updates route atomically and undoes in 1 step
    store
        .apply_changes(&[GraphChange::SetEdgeRoute {
            edge: edge_id,
            route: EdgeRoute::smooth_step(),
            waypoints: None,
        }])
        .unwrap();
    assert_eq!(
        store.graph().edges[&edge_id].route,
        EdgeRoute::smooth_step()
    );
    assert!(store.undo());
    assert_eq!(store.graph().edges[&edge_id].route, EdgeRoute::bezier());
}

#[test]
fn nan_snap_tolerance_never_produces_spurious_snap() {
    let (mut store, n1, _, _, _) = two_node_store();
    let mut profile = CanvasProfile::workflow();
    profile.gestures.alignment_snap_px = Some(f32::NAN);
    let mut engine = CanvasEngine::new(profile);
    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown,
        (40.0, 40.0),
    );
    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove,
        (40.0, 78.0),
    );
    assert!(engine.presentation(&store).alignment_guides.is_empty());
    let released = pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerUp,
        (40.0, 78.0),
    );
    assert!(matches!(
        released.last_apply_outcome().cloned(),
        Some(ApplyOutcome::Applied(_))
    ));
    assert_eq!(store.graph().nodes[&n1].pos, CanvasPoint::new(0.0, 38.0));
}

#[test]
fn dispatch_preserves_chords_and_distinguishes_blueprint_pan_from_menu() {
    use PointerButton::{Left, Right};
    use PointerCaptureEffect::{Capture, NoChange, Release};

    let (mut store, _, _, _, port, _) = scene_graph();
    let mut profile = CanvasProfile::shader_graph();
    profile.bindings.context_menu = true;
    let mut engine = CanvasEngine::new(profile);
    let context = InputContext::default();
    let sample = |button, x, y| {
        PointerSample::new(
            ViewPoint::new(x, y),
            button,
            ModifiersState::default(),
            VIEWPORT,
            f64::NAN,
            1,
        )
    };
    let node = sample(Left, 80.0, 70.0);
    let right = sample(Right, 600.0, 400.0);
    assert_eq!(
        engine
            .dispatch(&mut store, CanvasInput::PointerDown(node), context)
            .capture,
        Capture(Left)
    );
    for input in [
        CanvasInput::PointerDown(right),
        CanvasInput::PointerUp(right),
    ] {
        assert_eq!(
            engine.dispatch(&mut store, input, context).capture,
            NoChange
        );
        assert_eq!(engine.captured_button(), Some(Left));
    }
    assert_eq!(
        engine
            .dispatch(&mut store, CanvasInput::PointerUp(node), context)
            .capture,
        Release
    );
    assert_eq!(
        engine
            .dispatch(&mut store, CanvasInput::PointerDown(right), context)
            .capture,
        Capture(Right)
    );
    for input in [CanvasInput::PointerDown(node), CanvasInput::PointerUp(node)] {
        assert_eq!(
            engine.dispatch(&mut store, input, context).capture,
            NoChange
        );
        assert_eq!(engine.captured_button(), Some(Right));
    }
    let pan = sample(Right, 603.0, 404.0);
    engine.dispatch(&mut store, CanvasInput::PointerMove(pan), context);
    assert_eq!(engine.viewport().pan, CanvasPoint::new(3.0, 4.0));
    let released = engine.dispatch(&mut store, CanvasInput::PointerUp(pan), context);
    assert_eq!(released.capture, Release);
    assert!(
        released
            .events
            .iter()
            .all(|event| !matches!(event, CanvasEvent::ContextMenuRequested(_)))
    );

    let anchor = engine.view().port_anchor(&store, port).unwrap().point;
    let pos = engine.viewport().screen_point_for_canvas(anchor).unwrap();
    let click = sample(Right, pos.x, pos.y);
    engine.dispatch(&mut store, CanvasInput::PointerDown(click), context);
    let released = engine.dispatch(&mut store, CanvasInput::PointerUp(click), context);
    assert_eq!(released.capture, Release);
    let [CanvasEvent::ContextMenuRequested(menu)] = released.events.as_slice() else {
        panic!("expected context menu");
    };
    assert_eq!(menu.target, HitTarget::Port(port));
    assert_eq!(menu.canvas_pos, anchor);
    assert_eq!(menu.view_pos, pos);

    let mut focused = context;
    focused.has_keyboard_focus = true;
    let alt = ModifiersState::new(false, true, false, false, false);
    assert!(
        !engine
            .dispatch(
                &mut store,
                CanvasInput::Key(KeySample::new(LogicalKey::Space, alt)),
                focused
            )
            .consumed
    );
    assert!(key(&mut engine, &mut store, LogicalKey::Space).consumed);
    engine.dispatch(&mut store, CanvasInput::PointerDown(right), context);
    assert_eq!(
        key(&mut engine, &mut store, LogicalKey::Escape).capture,
        Release
    );
    assert!(
        !engine
            .dispatch(
                &mut store,
                CanvasInput::Key(
                    KeySample::new(LogicalKey::Space, ModifiersState::default())
                        .with_pressed(false)
                ),
                focused
            )
            .consumed
    );

    let mut profile = CanvasProfile::workflow();
    profile.bindings.context_menu = true;
    engine.set_profile(profile);
    let port_click = sample(Left, pos.x, pos.y);
    engine.dispatch(&mut store, CanvasInput::PointerDown(port_click), context);
    engine.dispatch(&mut store, CanvasInput::PointerUp(port_click), context);
    assert!(engine.presentation(&store).connection_preview.is_some());
    assert_eq!(engine.captured_button(), None);
    let menu = engine.dispatch(&mut store, CanvasInput::PointerDown(right), context);
    assert!(
        menu.events
            .iter()
            .any(|event| matches!(event, CanvasEvent::ContextMenuRequested(_)))
    );
    assert!(engine.presentation(&store).connection_preview.is_none());
}

#[test]
fn engine_capture_remains_consistent_across_adversarial_event_sequences() {
    use PointerButton::{Left, Middle, Right};
    use PointerCaptureEffect::{Capture, NoChange, Release};
    use jellyflow::{InputBindings, InputPreset};

    let (store, _, _, _, _, _) = scene_graph();
    let mut rng = 0x8675_309d_u32;
    let mut ctx = InputContext::default();
    ctx.has_keyboard_focus = true;
    for preset in [
        InputPreset::Mouse,
        InputPreset::Trackpad,
        InputPreset::Dify,
        InputPreset::Blueprint,
    ] {
        let mut store = GraphStore::new(store.graph().clone());
        let mut profile = CanvasProfile::workflow();
        profile.bindings = InputBindings::for_preset(preset);
        profile.bindings.context_menu = true;
        let mut engine = CanvasEngine::new(profile);
        for step in 0..1000 {
            rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
            let pos = ViewPoint::new(((rng >> 9) % 810) as f32, ((rng >> 19) % 620) as f32);
            let button = [Left, Middle, Right][((rng >> 24) % 3) as usize];
            let mods = ModifiersState::new(
                rng & 8 != 0,
                rng & 16 != 0,
                rng & 32 != 0,
                false,
                rng & 32 != 0,
            );
            let sample =
                PointerSample::new(pos, button, mods, VIEWPORT, f64::from(step) * 0.016, 1);
            let before = engine.captured_button();
            let input = match (rng >> 5) % 20 {
                0..=4 => CanvasInput::PointerDown(sample),
                5..=7 => CanvasInput::PointerMove(sample),
                8..=10 => CanvasInput::PointerUp(sample),
                11 => CanvasInput::PointerLeave,
                12 => CanvasInput::Key(KeySample::new(LogicalKey::Escape, mods)),
                13 => CanvasInput::Tick {
                    dt_secs: 1.0 / 60.0,
                },
                14 => {
                    CanvasInput::Key(KeySample::new(LogicalKey::Space, ModifiersState::default()))
                }
                15 => CanvasInput::Key(KeySample::new(LogicalKey::Space, mods).with_pressed(false)),
                16 => CanvasInput::Wheel(WheelSample::new(
                    pos,
                    ViewDelta::new(5.0, -12.0),
                    mods,
                    VIEWPORT,
                )),
                17 => CanvasInput::Pinch(PinchSample::new(pos, 1.1, VIEWPORT)),
                18 => CanvasInput::PointerCancel,
                _ => CanvasInput::FocusLost,
            };
            let must_cancel = matches!(input, CanvasInput::PointerCancel | CanvasInput::FocusLost);
            let effects = engine.dispatch(&mut store, input, ctx);
            let after = engine.captured_button();
            match effects.capture {
                Capture(owner) => assert_eq!(
                    (before, after),
                    (None, Some(owner)),
                    "{preset:?}, step {step}"
                ),
                Release => assert!(
                    before.is_some() && after.is_none(),
                    "{preset:?}, step {step}"
                ),
                NoChange => assert_eq!(before, after, "{preset:?}, step {step}"),
                _ => panic!("unknown capture effect"),
            }
            if must_cancel {
                assert_eq!(after, None);
                assert!(effects.last_apply_outcome().cloned().is_none());
                assert!(!engine.presentation(&store).has_active_gesture());
            }
            assert_eq!(effects.needs_tick, engine.needs_tick());
        }
        let settled = engine.viewport();
        engine.set_viewport(settled);
        let noop = engine.animate_viewport_to(settled, ViewportTransition::FAST);
        assert!(!noop.redraw && !noop.needs_tick);
    }
}
