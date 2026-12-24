use jellyflow::{
    ApplyOutcome, CanvasEngine, CanvasEvent, CanvasInput, CanvasPoint, CanvasProfile, CanvasRect,
    CanvasSize, CanvasView, ConnectionDecision, ConnectionEndpoint, ConnectionMode,
    ConnectionRejection, Edge, EdgeAnchor, EdgeEndpoint, EdgeKind, EdgeReconnectable, FramePlan,
    Graph, GraphPolicy, GraphStore, HandlePosition, HierarchicalSpatialIndex, InputContext,
    MeasuredPort, MeasurementKind, Node, NodeMeasurement, PointerButton, PointerCaptureEffect,
    PointerSample, Port, PortCapacity, PortDirection, PortMeasurement, StoreError, ViewPoint,
};

use super::support::{SignalKind, VIEWPORT, frame, pointer, select_edge, two_node_store};

#[test]
fn connection_policy_and_typed_port_validator_work_cleanly() {
    let (mut store, n1, p1, n2, p2) = two_node_store();
    store.set_policy(GraphPolicy::default().with_cycles(false));

    // Reversed pair (In -> Out) is normalized to (Out -> In) in Strict mode
    let (edge1, replaced) = store.connect_ports(p2, p1).expect("strict mode normalizes");
    assert!(replaced.is_empty());
    assert_eq!(
        store.graph().edges[&edge1].source_anchor,
        EdgeAnchor::Port(p1)
    );
    assert_eq!(
        store.graph().edges[&edge1].target_anchor,
        EdgeAnchor::Port(p2)
    );

    // Adding a second output port and connecting to single-capacity input replaces edge1
    let p1_alt = store
        .add_port(Port::with_data(
            n1,
            "out_alt",
            PortDirection::Out,
            SignalKind::Float,
        ))
        .unwrap();
    let (_edge2, replaced) = store
        .connect_ports(p1_alt, p2)
        .expect("single input replaces");
    assert_eq!(replaced, vec![edge1]);

    // Reverse edge n2 -> n1 would form a cycle when allow_cycles = false
    let n2_out = store
        .add_port(Port::with_data(
            n2,
            "out",
            PortDirection::Out,
            SignalKind::Float,
        ))
        .unwrap();
    let n1_in = store
        .add_port(Port::with_data(
            n1,
            "in",
            PortDirection::In,
            SignalKind::Float,
        ))
        .unwrap();
    assert_eq!(
        store.evaluate_port_connection(n2_out, n1_in, None),
        ConnectionDecision::Rejected(ConnectionRejection::CycleDetected)
    );

    // Typed custom validator compares Port::data directly without JSON
    let mut typed = store.with_connection_validator(|g, from, to, _kind| {
        let a = from
            .anchor
            .port_id()
            .and_then(|id| g.ports.get(&id))
            .map(|p| p.data);
        let b = to
            .anchor
            .port_id()
            .and_then(|id| g.ports.get(&id))
            .map(|p| p.data);
        if a == b {
            Ok(())
        } else {
            Err("signal mismatch".into())
        }
    });
    let pa = typed
        .add_port(Port::with_data(
            n1,
            "exec_out",
            PortDirection::Out,
            SignalKind::Exec,
        ))
        .unwrap();
    let pb = typed
        .add_port(
            Port::with_data(n2, "float_in", PortDirection::In, SignalKind::Float)
                .with_capacity(PortCapacity::Multi),
        )
        .unwrap();
    assert_eq!(
        typed.evaluate_port_connection(pa, pb, None),
        ConnectionDecision::Rejected(ConnectionRejection::Custom("signal mismatch".into()))
    );
    assert!(
        typed
            .validate_custom_connection(
                ConnectionEndpoint::port(n1, p1),
                ConnectionEndpoint::port(n2, p2),
                EdgeKind::Flow
            )
            .is_ok()
    );

    // Loose mode allows In -> In
    let loose = GraphPolicy::default().with_connection_mode(ConnectionMode::Loose);
    let mut g: Graph = Graph::new();
    let a = g.add_node(Node::new("n", CanvasPoint::default(), ()));
    let b = g.add_node(Node::new("n", CanvasPoint::new(100.0, 0.0), ()));
    let ia = g.add_port(Port::new(a, "i", PortDirection::In));
    let ib = g.add_port(Port::new(b, "i", PortDirection::In));
    let loose_store = GraphStore::new(g).with_policy(loose);
    assert!(
        loose_store
            .evaluate_port_connection(ia, ib, None)
            .is_allowed()
    );
}

#[test]
fn click_to_connect_works_across_arbitrarily_distant_ports() {
    let (mut store, n1, p1, n2, p2) = two_node_store();
    store
        .move_nodes([(n2, CanvasPoint::new(640.0, 40.0))])
        .unwrap();
    let mut engine = CanvasEngine::new(CanvasProfile::workflow());
    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown,
        (200.0, 50.0),
    );
    let armed = pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerUp,
        (200.0, 50.0),
    );
    assert!(armed.last_apply_outcome().cloned().is_none());
    assert_eq!(engine.captured_button(), None);
    assert_eq!(
        engine.presentation(&store).connection_preview.unwrap().from,
        ConnectionEndpoint::port(n1, p1)
    );

    let moved = pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove,
        (640.0, 90.0),
    );
    assert!(moved.redraw && !moved.needs_tick);
    let (endpoint, decision) = engine
        .presentation(&store)
        .connection_preview
        .unwrap()
        .target
        .unwrap();
    assert_eq!(endpoint, ConnectionEndpoint::port(n2, p2));
    assert!(decision.is_allowed());
    let committed = pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown,
        (640.0, 90.0),
    );
    let Some(ApplyOutcome::Applied(receipt)) = committed.last_apply_outcome().cloned() else {
        panic!(
            "wire not committed: {:?}",
            committed.last_apply_outcome().cloned()
        );
    };
    let edge = &store.graph().edges[&receipt.summary.added_edges[0]];
    assert_eq!(
        (edge.source_anchor, edge.target_anchor),
        (EdgeAnchor::Port(p1), EdgeAnchor::Port(p2))
    );
    assert!(engine.presentation(&store).connection_preview.is_none());
}

#[test]
fn reconnect_respects_policy_multi_capacity_and_valid_target_priority() {
    let (mut store, n1, p1, n2, _p2) = two_node_store();
    let multi_in = store
        .add_port(
            Port::with_data(n2, "multi", PortDirection::In, SignalKind::Float)
                .with_side(HandlePosition::Top)
                .with_capacity(PortCapacity::Multi),
        )
        .unwrap();
    let (edge_id, _) = store.connect_ports(p1, multi_in).unwrap();

    // Policy EdgeReconnectable::None blocks GraphStore::reconnect
    let mut p_no_reconn = GraphPolicy::default();
    p_no_reconn.default_reconnectable = EdgeReconnectable::None;
    store.set_policy(p_no_reconn);
    assert!(matches!(
        store.reconnect(
            edge_id,
            EdgeEndpoint::Target,
            ConnectionEndpoint::port(n2, multi_in)
        ),
        Err(StoreError::ReconnectNotAllowed { .. })
    ));

    // Pressing an occupied Multi-capacity input port starts a NEW wire instead of detaching!
    store.set_policy(GraphPolicy::default());
    let mut engine = CanvasEngine::new(CanvasProfile::workflow());
    let first = frame(&mut engine, &store);
    let anchor = engine.view().port_anchor(&store, multi_in).unwrap();
    let pos = first
        .viewport
        .screen_point_for_canvas(anchor.point)
        .unwrap();
    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown,
        (pos.x, pos.y),
    );
    let preview = engine.presentation(&store).connection_preview.unwrap();
    assert_eq!(preview.from, ConnectionEndpoint::port(n2, multi_in));
    assert_eq!(
        preview.reconnecting_edge, None,
        "Multi-capacity port must not detach existing edges"
    );

    // Spatial index handles huge finite coordinates without i32 saturation collapse
    let mut spatial = HierarchicalSpatialIndex::default();
    let huge = CanvasRect::new(
        CanvasPoint::new(1.0e12, 1.0e12),
        CanvasSize::new(500.0, 500.0),
    );
    spatial.upsert(n1, huge);
    let hits = spatial.query_rect(CanvasRect::new(
        CanvasPoint::new(1.0e12 + 10.0, 1.0e12 + 10.0),
        CanvasSize::new(10.0, 10.0),
    ));
    assert!(hits.contains(&n1));
}

#[test]
fn selected_edge_knob_click_keeps_edge_and_drag_reconnects_or_disconnects() {
    for mut profile in [CanvasProfile::shader_graph(), CanvasProfile::workflow()] {
        let (mut store, _n1, p1, n2, p2) = two_node_store();
        let other_port = store
            .add_port(
                Port::with_data(n2, "other", PortDirection::In, SignalKind::Float)
                    .with_side(HandlePosition::Bottom),
            )
            .unwrap();
        let (edge, _) = store.connect_ports(p1, p2).unwrap();
        profile.connection.empty_wire_drop = jellyflow::EmptyWireDropPolicy::Disconnect;
        let mut engine = CanvasEngine::new(profile);
        select_edge(&mut engine, &store, edge);
        let target_knob = |plan: FramePlan| {
            let knob = plan
                .reconnect_knobs()
                .iter()
                .find(|knob| knob.endpoint == EdgeEndpoint::Target)
                .unwrap();
            (knob.screen_pos.x, knob.screen_pos.y)
        };
        let knob = target_knob(frame(&mut engine, &store));
        let pressed = pointer(&mut engine, &mut store, CanvasInput::PointerDown, knob);
        assert_eq!(
            pressed.capture,
            PointerCaptureEffect::Capture(PointerButton::Left)
        );
        let click = pointer(&mut engine, &mut store, CanvasInput::PointerUp, knob);
        assert_eq!(click.capture, PointerCaptureEffect::Release);
        assert!(click.last_apply_outcome().cloned().is_none());
        assert!(click.redraw && engine.presentation(&store).connection_preview.is_none());
        assert!(engine.view().selection().edges.contains(&edge));
        assert_eq!(
            store.graph().edges[&edge].target_anchor,
            EdgeAnchor::Port(p2)
        );

        pointer(&mut engine, &mut store, CanvasInput::PointerDown, knob);
        let target = (420.0, 140.0);
        pointer(&mut engine, &mut store, CanvasInput::PointerMove, target);
        let (endpoint, decision) = engine
            .presentation(&store)
            .connection_preview
            .unwrap()
            .target
            .unwrap();
        assert_eq!(endpoint, ConnectionEndpoint::port(n2, other_port));
        assert!(decision.is_allowed());
        let drag = pointer(&mut engine, &mut store, CanvasInput::PointerUp, target);
        assert!(matches!(
            drag.last_apply_outcome().cloned(),
            Some(ApplyOutcome::Applied(_))
        ));
        assert_eq!(
            store.graph().edges[&edge].target_anchor,
            EdgeAnchor::Port(other_port)
        );

        let knob = target_knob(frame(&mut engine, &store));
        pointer(&mut engine, &mut store, CanvasInput::PointerDown, knob);
        let empty = (700.0, 400.0);
        pointer(&mut engine, &mut store, CanvasInput::PointerMove, empty);
        let drop = pointer(&mut engine, &mut store, CanvasInput::PointerUp, empty);
        assert!(
            !drop
                .events
                .iter()
                .any(|event| matches!(event, CanvasEvent::WireDropped(_)))
        );
        let Some(ApplyOutcome::Applied(receipt)) = drop.last_apply_outcome().cloned() else {
            panic!("expected disconnect");
        };
        assert_eq!(receipt.delta.removed_edges, [edge]);
    }
}

#[test]
fn wire_drop_reports_reconnecting_edge_for_knobs_and_single_ports_and_none_for_new_wires() {
    let (mut store, _n1, p1, _n2, p2) = two_node_store();
    let (edge, _) = store.connect_ports(p1, p2).unwrap();
    let mut profile = CanvasProfile::shader_graph();
    profile.connection.empty_wire_drop = jellyflow::EmptyWireDropPolicy::EmitWireDrop;
    let mut engine = CanvasEngine::new(profile);
    select_edge(&mut engine, &store, edge);

    let extract_drop = |fx: &jellyflow::CanvasEffects| {
        fx.events
            .iter()
            .find_map(|ev| match ev {
                CanvasEvent::WireDropped(drop) => Some(*drop),
                _ => None,
            })
            .expect("expected WireDropped")
    };
    let knob_pos = |plan: FramePlan, ep: EdgeEndpoint| {
        let knob = plan
            .reconnect_knobs()
            .iter()
            .find(|k| k.endpoint == ep)
            .expect("expected reconnect knob");
        (knob.screen_pos.x, knob.screen_pos.y)
    };
    let empty = (700.0, 400.0);

    // 1. Dragging the target reconnect knob onto empty canvas identifies (edge, Target).
    let target_knob = knob_pos(frame(&mut engine, &store), EdgeEndpoint::Target);
    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown,
        target_knob,
    );
    pointer(&mut engine, &mut store, CanvasInput::PointerMove, empty);
    let drop_target = extract_drop(&pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerUp,
        empty,
    ));
    assert_eq!(
        drop_target.reconnecting_edge,
        Some((edge, EdgeEndpoint::Target))
    );
    assert!(drop_target.existing_is_source);

    // 2. Dragging the source reconnect knob onto empty canvas identifies (edge, Source).
    let source_knob = knob_pos(frame(&mut engine, &store), EdgeEndpoint::Source);
    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown,
        source_knob,
    );
    pointer(&mut engine, &mut store, CanvasInput::PointerMove, empty);
    let drop_source = extract_drop(&pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerUp,
        empty,
    ));
    assert_eq!(
        drop_source.reconnecting_edge,
        Some((edge, EdgeEndpoint::Source))
    );
    assert!(!drop_source.existing_is_source);

    // 3. Pulling an already-wired single-capacity input port onto empty canvas identifies (edge, Target).
    let p2_pos = {
        let f = frame(&mut engine, &store);
        let anchor = engine.view().port_anchor(&store, p2).unwrap();
        let screen = f.viewport.screen_point_for_canvas(anchor.point).unwrap();
        (screen.x, screen.y)
    };
    pointer(&mut engine, &mut store, CanvasInput::PointerDown, p2_pos);
    pointer(&mut engine, &mut store, CanvasInput::PointerMove, empty);
    let drop_single = extract_drop(&pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerUp,
        empty,
    ));
    assert_eq!(
        drop_single.reconnecting_edge,
        Some((edge, EdgeEndpoint::Target))
    );
    assert!(drop_single.existing_is_source);

    // 4. Dragging a brand-new wire from an output port reports reconnecting_edge == None.
    let p1_pos = {
        let f = frame(&mut engine, &store);
        let anchor = engine.view().port_anchor(&store, p1).unwrap();
        let screen = f.viewport.screen_point_for_canvas(anchor.point).unwrap();
        (screen.x, screen.y)
    };
    pointer(&mut engine, &mut store, CanvasInput::PointerDown, p1_pos);
    pointer(&mut engine, &mut store, CanvasInput::PointerMove, empty);
    let drop_new = extract_drop(&pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerUp,
        empty,
    ));
    assert_eq!(drop_new.reconnecting_edge, None);
    assert!(drop_new.existing_is_source);
}

#[test]
fn engine_port_compatibility_reflects_policy_cycles_and_custom_validator() {
    let mut graph: Graph<(), (), &str> = Graph::new();
    let n1 = graph.add_node(
        Node::new("a", CanvasPoint::new(0.0, 0.0), ())
            .with_fixed_size(CanvasSize::new(180.0, 80.0)),
    );
    let n2 = graph.add_node(
        Node::new("b", CanvasPoint::new(300.0, 0.0), ())
            .with_fixed_size(CanvasSize::new(180.0, 80.0)),
    );
    let n1_in = graph.add_port(Port::with_data(n1, "in", PortDirection::In, "float"));
    let n1_out = graph.add_port(Port::with_data(n1, "out", PortDirection::Out, "float"));
    let n2_in_ok = graph.add_port(Port::with_data(n2, "in_ok", PortDirection::In, "float"));
    let n2_in_bad = graph.add_port(Port::with_data(n2, "in_bad", PortDirection::In, "vec3"));
    let n2_out = graph.add_port(Port::with_data(n2, "out", PortDirection::Out, "float"));

    let mut store = GraphStore::new(graph)
        .with_policy(GraphPolicy::default().with_cycles(false))
        .with_connection_validator(|g, from, to, _kind| {
            let a = g.ports[&from.anchor.port_id().unwrap()].data;
            let b = g.ports[&to.anchor.port_id().unwrap()].data;
            if a == b {
                Ok(())
            } else {
                Err(format!("type mismatch: {a} -> {b}"))
            }
        });
    let mut engine = CanvasEngine::new(CanvasProfile::workflow());

    // Idle returns None for every port
    assert_eq!(engine.port_compatibility(&store, n2_in_ok), None);

    // Start wire from n1_out
    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown,
        (180.0, 40.0),
    );
    assert_eq!(
        engine.port_compatibility(&store, n1_out),
        None,
        "origin port should return None"
    );
    assert_eq!(
        engine.port_compatibility(&store, n1_in),
        Some(false),
        "self-loop must be incompatible"
    );
    assert_eq!(
        engine.port_compatibility(&store, n2_out),
        Some(false),
        "same-direction Out->Out must be incompatible"
    );
    assert_eq!(
        engine.port_compatibility(&store, n2_in_bad),
        Some(false),
        "custom type validator mismatch must be incompatible"
    );
    assert_eq!(
        engine.port_compatibility(&store, n2_in_ok),
        Some(true),
        "matching float Out->In must be compatible"
    );

    // Connect n1 -> n2, then verify n2_out -> n1_in is rejected as a cycle!
    engine.dispatch(
        &mut store,
        CanvasInput::PointerCancel,
        InputContext::default(),
    );
    store.connect_ports(n1_out, n2_in_ok).unwrap();
    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown,
        (480.0, 40.0),
    );
    assert_eq!(
        engine.port_compatibility(&store, n1_in),
        Some(false),
        "cycle-creating target must be incompatible"
    );
}

#[test]
fn wave7_loose_source_reconnect_blueprint_zero_drag_click_and_auto_pan() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(
        Node::new("a", CanvasPoint::new(0.0, 0.0), ())
            .with_fixed_size(CanvasSize::new(140.0, 60.0)),
    );
    let b = graph.add_node(
        Node::new("b", CanvasPoint::new(240.0, 0.0), ())
            .with_fixed_size(CanvasSize::new(140.0, 60.0)),
    );
    let c = graph.add_node(
        Node::new("c", CanvasPoint::new(480.0, 0.0), ())
            .with_fixed_size(CanvasSize::new(140.0, 60.0)),
    );
    let pa = graph.add_port(Port::new(a, "p", PortDirection::Out));
    let pb_in = graph.add_port(Port::new(b, "in", PortDirection::In));
    let pb_out = graph.add_port(Port::new(b, "out", PortDirection::Out));
    // Multi capacity keeps B->C in the candidate graph while evaluating C->B.
    let pc =
        graph.add_port(Port::new(c, "p", PortDirection::In).with_capacity(PortCapacity::Multi));
    let e_ab = graph.add_edge(Edge::between_ports(a, pa, b, pb_in));
    let e_bc = graph.add_edge(Edge::between_ports(b, pb_out, c, pc));

    let policy = GraphPolicy::default()
        .with_connection_mode(ConnectionMode::Loose)
        .with_cycles(false);
    let recorder = std::rc::Rc::new(std::cell::Cell::new(None));
    let record = recorder.clone();
    let mut store = GraphStore::new(graph)
        .with_policy(policy)
        .with_connection_validator(move |_, from, to, _| {
            record.set(Some((from.anchor.port_id(), to.anchor.port_id())));
            Ok(())
        });
    let mut engine = CanvasEngine::new(CanvasProfile::shader_graph());
    let source_knob = |plan: FramePlan| {
        let knob = plan
            .reconnect_knobs()
            .iter()
            .find(|knob| knob.endpoint == EdgeEndpoint::Source)
            .unwrap();
        (knob.screen_pos.x, knob.screen_pos.y)
    };
    select_edge(&mut engine, &store, e_ab);
    let knob = source_knob(frame(&mut engine, &store));
    pointer(&mut engine, &mut store, CanvasInput::PointerDown, knob);
    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove,
        (480.0, 30.0),
    );
    assert_eq!(
        engine
            .presentation(&store)
            .connection_preview
            .unwrap()
            .target,
        Some((
            ConnectionEndpoint::port(c, pc),
            ConnectionDecision::Rejected(ConnectionRejection::CycleDetected)
        )),
    );
    engine.dispatch(
        &mut store,
        CanvasInput::PointerCancel,
        InputContext::default(),
    );

    select_edge(&mut engine, &store, e_bc);
    let knob = source_knob(frame(&mut engine, &store));
    pointer(&mut engine, &mut store, CanvasInput::PointerDown, knob);
    assert_eq!(engine.port_compatibility(&store, pa), Some(true));
    assert_eq!(recorder.get(), Some((Some(pa), Some(pc))));
    engine.dispatch(
        &mut store,
        CanvasInput::PointerCancel,
        InputContext::default(),
    );

    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown,
        (240.0, 30.0),
    );
    let clicked = pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerUp,
        (240.0, 30.0),
    );
    assert!(clicked.last_apply_outcome().cloned().is_none());
    assert!(
        !clicked
            .events
            .iter()
            .any(|event| matches!(event, CanvasEvent::WireDropped(_)))
    );
    assert!(engine.presentation(&store).connection_preview.is_none());
    assert!(store.graph().edges.contains_key(&e_ab));

    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown,
        (40.0, 20.0),
    );
    let moved = pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove,
        (995.0, 350.0),
    );
    assert!(moved.needs_tick);
    let pan_before = engine.viewport().pan.x;
    let tick = engine.dispatch(
        &mut store,
        CanvasInput::Tick { dt_secs: 0.05 },
        InputContext::default(),
    );
    assert!(tick.redraw);
    assert!(engine.viewport().pan.x < pan_before);
    let invalid = engine.dispatch(
        &mut store,
        CanvasInput::Tick { dt_secs: f32::NAN },
        InputContext::default(),
    );
    assert!(!invalid.redraw);
}

#[test]
fn measured_port_hit_size_drives_ports_near_and_connection_hysteresis() {
    let (mut store, _n1, p1, n2, p2) = two_node_store();
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    let n2_rect = view.node_rect(&store, n2).unwrap();
    let p2_center = view.port_anchor(&store, p2).unwrap().point;
    // Measured port box is tiny (4x4), while the UI adapter enforces a 28px interactive hit box.
    let small_port_in_node = CanvasRect::new(
        CanvasPoint::new(
            p2_center.x - n2_rect.origin.x - 2.0,
            p2_center.y - n2_rect.origin.y - 2.0,
        ),
        CanvasSize::new(4.0, 4.0),
    );
    view.set_node_geometry(
        &store,
        n2,
        n2_rect,
        Some(&[MeasuredPort {
            id: p2,
            rect_in_node: small_port_in_node,
            side: HandlePosition::Left,
        }]),
        MeasurementKind::Canonical,
    );

    // Without the hit-size floor, a point 12px away with 0px extra radius misses the 4x4 rect.
    let inside_28px = ViewPoint::new(p2_center.x - 12.0, p2_center.y);
    assert!(
        view.ports_near(&store, inside_28px, 0.0, |_| true)
            .is_empty()
    );

    // Negative and non-finite values clear the floor (even inside the 4x4 rect with 0 radius).
    let inside_4px = ViewPoint::new(p2_center.x - 1.0, p2_center.y);
    for invalid in [-4.0, f32::NAN, f32::INFINITY] {
        view.set_min_measured_port_hit_size(Some(invalid));
        assert!(
            view.ports_near(&store, inside_4px, 0.0, |_| true)
                .is_empty()
        );
    }
    // `Some(0.0)` enables exact measured bounds without expansion.
    view.set_min_measured_port_hit_size(Some(0.0));
    assert_eq!(
        view.ports_near(&store, inside_4px, 0.0, |_| true)
            .into_iter()
            .map(|(id, _)| id)
            .collect::<Vec<_>>(),
        vec![p2]
    );
    assert!(
        view.ports_near(&store, inside_28px, 0.0, |_| true)
            .is_empty()
    );

    // With a 28px floor (+/-14px from center), the 12px probe hits p2.
    view.set_min_measured_port_hit_size(Some(28.0));
    assert_eq!(
        view.ports_near(&store, inside_28px, 0.0, |_| true)
            .into_iter()
            .map(|(id, _)| id)
            .collect::<Vec<_>>(),
        vec![p2]
    );

    // Connection target acquisition and hysteresis honor the same expanded measured box.
    let mut profile = CanvasProfile::workflow();
    profile.scene.min_measured_port_hit_size_px = Some(28.0);
    profile.connection.acquire_radius_px = 4.0;
    profile.connection.release_radius_px = 8.0;
    let mut engine = CanvasEngine::new(profile);
    let mount = engine.begin_frame(&store, VIEWPORT);
    engine.finish_frame(
        &store,
        mount,
        [NodeMeasurement::new(
            n2,
            n2_rect.size,
            PortMeasurement::Measured(vec![MeasuredPort {
                id: p2,
                rect_in_node: small_port_in_node,
                side: HandlePosition::Left,
            }]),
        )],
    );
    let p1_center = engine.view().port_anchor(&store, p1).unwrap().point;
    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown,
        (p1_center.x, p1_center.y),
    );
    for (distance, expected) in [(12.0, Some(p2)), (13.0, Some(p2)), (16.0, None)] {
        pointer(
            &mut engine,
            &mut store,
            CanvasInput::PointerMove,
            (p2_center.x - distance, p2_center.y),
        );
        let candidate = engine
            .presentation(&store)
            .connection_preview
            .unwrap()
            .target;
        assert_eq!(
            candidate.and_then(|(endpoint, decision)| {
                assert!(decision.is_allowed());
                endpoint.anchor.port_id()
            }),
            expected
        );
    }
}

#[test]
fn captured_connection_cannot_commit_through_a_transient_occluder() {
    let (mut store, ..) = two_node_store();
    let mut engine = CanvasEngine::new(CanvasProfile::workflow());
    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown,
        (200., 50.),
    );
    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove,
        (320., 90.),
    );
    assert!(
        engine
            .presentation(&store)
            .connection_preview
            .unwrap()
            .target
            .is_some()
    );
    let sample = PointerSample::new(
        ViewPoint::new(320., 90.),
        PointerButton::Left,
        Default::default(),
        VIEWPORT,
        1.,
        1,
    );
    let blocked = InputContext::default().with_over_occluder(true);
    engine.dispatch(&mut store, CanvasInput::PointerMove(sample), blocked);
    assert!(
        engine
            .presentation(&store)
            .connection_preview
            .unwrap()
            .target
            .is_none()
    );
    engine.dispatch(&mut store, CanvasInput::PointerUp(sample), blocked);
    assert!(store.graph().edges.is_empty());
}
