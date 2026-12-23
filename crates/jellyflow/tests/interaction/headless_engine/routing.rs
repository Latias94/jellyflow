use jellyflow::{
    ApplyOutcome, CanvasEngine, CanvasInput, CanvasPoint, CanvasProfile, CanvasRect, CanvasSize,
    Edge, EdgeHitTestOptions, EdgePathAnchor, EdgeRoute, Graph, GraphStore, HandlePosition,
    LogicalKey, Node, PasteOutcome, Port, PortDirection, ViewPoint, ViewportConstraints,
    ViewportTransform, edge_path_contains_point, edge_path_distance, orthogonal_edge_path,
    resolve_edge_path, zoom_viewport,
};

use super::support::{VIEWPORT, frame, key, pointer, select_edge, two_node_store};

#[test]
fn orthogonal_route_axis_symmetry_and_high_zoom_hit_testing() {
    // 1. Axis symmetry: Right(0,0)->Top(100,100) vs 90-degree mirror Bottom(0,0)->Left(100,100)
    let r_to_t = orthogonal_edge_path(
        jellyflow::EdgeEndpointPosition {
            point: CanvasPoint::new(0.0, 0.0),
            position: HandlePosition::Right,
        },
        jellyflow::EdgeEndpointPosition {
            point: CanvasPoint::new(100.0, 100.0),
            position: HandlePosition::Top,
        },
        20.0,
        0.5,
        None,
    )
    .unwrap();
    let b_to_l = orthogonal_edge_path(
        jellyflow::EdgeEndpointPosition {
            point: CanvasPoint::new(0.0, 0.0),
            position: HandlePosition::Bottom,
        },
        jellyflow::EdgeEndpointPosition {
            point: CanvasPoint::new(100.0, 100.0),
            position: HandlePosition::Left,
        },
        20.0,
        0.5,
        None,
    )
    .unwrap();
    assert_eq!(
        r_to_t.commands.len(),
        b_to_l.commands.len(),
        "90-degree mirrored orthogonal routes must have identical bend count"
    );

    // 2. Bottom(0,0) -> Bottom(100,50) must route BELOW y = 50 (at y >= 70), never through target!
    let b_to_b = orthogonal_edge_path(
        jellyflow::EdgeEndpointPosition {
            point: CanvasPoint::new(0.0, 0.0),
            position: HandlePosition::Bottom,
        },
        jellyflow::EdgeEndpointPosition {
            point: CanvasPoint::new(100.0, 50.0),
            position: HandlePosition::Bottom,
        },
        20.0,
        0.5,
        None,
    )
    .unwrap();
    let max_y = b_to_b
        .commands
        .iter()
        .map(|c| match *c {
            jellyflow::PathCommand::MoveTo(p)
            | jellyflow::PathCommand::LineTo(p)
            | jellyflow::PathCommand::CubicTo { to: p, .. } => p.y,
        })
        .fold(f32::NEG_INFINITY, f32::max);
    assert!(
        max_y >= 69.9,
        "Bottom->Bottom route should go below both anchors (max_y={max_y})"
    );

    // 3. Long Bezier curve at 4x zoom must STILL hit-test cleanly without failing depth/segment cap!
    let long_endpoints = jellyflow::EdgePosition {
        source: jellyflow::EdgeEndpointPosition {
            point: CanvasPoint::new(0.0, 0.0),
            position: HandlePosition::Right,
        },
        target: jellyflow::EdgeEndpointPosition {
            point: CanvasPoint::new(4000.0, 2000.0),
            position: HandlePosition::Left,
        },
    };
    let long_path = resolve_edge_path(EdgeRoute::bezier(), long_endpoints).unwrap();
    let mid = long_path.sample(EdgePathAnchor::Center).unwrap();
    let zoom_opts = EdgeHitTestOptions::new(18.0, 0.75).for_zoom(4.0).unwrap();
    assert!(
        edge_path_contains_point(&long_path, mid.point, zoom_opts).unwrap(),
        "long curve at 4x zoom must remain pickable"
    );
    assert!(long_path.sample(EdgePathAnchor::Source).is_ok());
    assert!(long_path.sample(EdgePathAnchor::Target).is_ok());
}

#[test]
fn viewport_zoom_preserves_anchor_and_routes_hit_test_accurately() {
    let current = ViewportTransform::new(CanvasPoint::new(14.0, -8.0), 1.25).unwrap();
    let anchor = ViewPoint::new(160.0, 90.0);
    let before = current.canvas_point_at_screen(anchor).unwrap();
    let next = zoom_viewport(
        current,
        anchor,
        2.0,
        0.1,
        4.0,
        ViewportConstraints::unconstrained(),
    )
    .unwrap();
    let after = next.canvas_point_at_screen(anchor).unwrap();
    assert!((after.x - before.x).abs() < 1e-4);
    assert!((after.y - before.y).abs() < 1e-4);

    let endpoints = jellyflow::EdgePosition {
        source: jellyflow::EdgeEndpointPosition {
            point: CanvasPoint::new(0.0, 0.0),
            position: HandlePosition::Right,
        },
        target: jellyflow::EdgeEndpointPosition {
            point: CanvasPoint::new(200.0, 100.0),
            position: HandlePosition::Left,
        },
    };
    for route in [
        EdgeRoute::Straight,
        EdgeRoute::bezier(),
        EdgeRoute::orthogonal(),
        EdgeRoute::smooth_step(),
    ] {
        let path = resolve_edge_path(route, endpoints).expect("valid path");
        let mid = path.sample(EdgePathAnchor::Center).expect("sample center");
        assert!(mid.point.is_finite());
        let dist = edge_path_distance(&path, mid.point, EdgeHitTestOptions::default())
            .unwrap()
            .unwrap();
        assert!(dist < 1.0);
        assert!(edge_path_contains_point(&path, mid.point, EdgeHitTestOptions::default()).unwrap());
    }
}

#[test]
fn edge_bend_preview_tracks_same_side_geometry_with_a_displaced_label() {
    let (mut store, _n1, p1, _n2, p2) = two_node_store();
    let (edge, _) = store.connect_ports(p1, p2).unwrap();
    let route = EdgeRoute::orthogonal().with_center(Some(CanvasPoint::new(600.0, 200.0)));
    store
        .mutate(|graph| {
            graph.ports.get_mut(&p2).unwrap().side = Some(HandlePosition::Right);
            let edge = graph.edges.get_mut(&edge).unwrap();
            edge.route = route;
            edge.label_placement =
                jellyflow::EdgeLabelPlacement::canvas_point(CanvasPoint::new(420., 320.));
        })
        .unwrap();
    let mut engine = CanvasEngine::default();
    select_edge(&mut engine, &store, edge);
    let plan = frame(&mut engine, &store);
    assert_eq!(
        plan.bend_handles()[0].screen_pos,
        ViewPoint::new(600.0, 70.0)
    );
    let pressed = (602.0, 72.0);
    pointer(&mut engine, &mut store, CanvasInput::PointerDown, pressed);
    assert!(engine.presentation(&store).bending_edge.is_none());
    let click = pointer(&mut engine, &mut store, CanvasInput::PointerUp, pressed);
    assert!(click.last_apply_outcome().cloned().is_none());

    // Dragging the bend handle must also keep `handle_pos` pinned to the resolved
    // same-side midpoint instead of jumping to the raw cursor Y coordinate.
    let end = (620.0, 200.0);
    pointer(&mut engine, &mut store, CanvasInput::PointerDown, pressed);
    pointer(&mut engine, &mut store, CanvasInput::PointerMove, end);
    let moved = engine.presentation(&store).bending_edge.unwrap();
    assert_eq!(moved.handle_pos, CanvasPoint::new(620.0, 70.0));
    let expected = Some(CanvasPoint::new(620.0, 200.0));
    assert_eq!(moved.route.center(), expected);
    let committed = pointer(&mut engine, &mut store, CanvasInput::PointerUp, end);
    assert!(matches!(
        committed.last_apply_outcome().cloned(),
        Some(ApplyOutcome::Applied(_))
    ));
    assert_eq!(store.graph().edges[&edge].route.center(), expected);
}

#[test]
fn edge_bend_handle_drag_grid_snap_single_undo_and_fit_nodes() {
    let mut graph: Graph = Graph::new();
    let n1 = graph.add_node(
        Node::new("a", CanvasPoint::new(0.0, 0.0), ())
            .with_fixed_size(CanvasSize::new(160.0, 80.0)),
    );
    let n2 = graph.add_node(
        Node::new("b", CanvasPoint::new(400.0, 120.0), ())
            .with_fixed_size(CanvasSize::new(160.0, 80.0)),
    );
    let n3 = graph.add_node(
        Node::new("c", CanvasPoint::new(1200.0, 800.0), ())
            .with_fixed_size(CanvasSize::new(160.0, 80.0)),
    );
    let p_out = graph.add_port(Port::new(n1, "out", PortDirection::Out));
    let p_in = graph.add_port(Port::new(n2, "in", PortDirection::In));
    let edge_id = graph
        .add_edge(Edge::between_ports(n1, p_out, n2, p_in).with_route(EdgeRoute::smooth_step()));

    assert!(EdgeRoute::smooth_step().supports_bend_handle());
    assert!(EdgeRoute::orthogonal().supports_bend_handle());
    assert!(EdgeRoute::bezier().supports_bend_handle());
    assert!(EdgeRoute::arc(0.22).supports_bend_handle());
    assert!(!EdgeRoute::Straight.supports_bend_handle());

    let mut store = GraphStore::new(graph);
    let mut profile = CanvasProfile::workflow();
    profile.gestures.grid_snap = Some(CanvasSize::new(20.0, 20.0));
    let mut engine = CanvasEngine::new(profile);
    select_edge(&mut engine, &store, edge_id);
    let handle = frame(&mut engine, &store).bend_handles()[0].screen_pos;
    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown,
        (handle.x, handle.y),
    );
    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove,
        (337.0, 143.0),
    );
    let preview = engine
        .presentation(&store)
        .bending_edge
        .expect("active bend preview");
    assert_eq!(preview.edge, edge_id);
    assert_eq!(preview.handle_pos, CanvasPoint::new(340.0, 140.0));
    assert_eq!(preview.route.center(), Some(CanvasPoint::new(340.0, 140.0)));

    let facts = jellyflow::GraphSource::edge(&store, edge_id).unwrap();
    let live_route = engine
        .view()
        .resolve_edge_with_route(&store, &facts, preview.route)
        .expect("live bent route");
    assert!((live_route.path.label.point.x - 340.0).abs() < 0.01);

    let up = pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerUp,
        (337.0, 143.0),
    );
    assert!(matches!(
        up.last_apply_outcome().cloned(),
        Some(ApplyOutcome::Applied(_))
    ));
    assert_eq!(
        store.graph().edges[&edge_id].route.center(),
        Some(CanvasPoint::new(340.0, 140.0))
    );

    assert!(store.undo());
    assert_eq!(store.graph().edges[&edge_id].route.center(), None);

    assert!(engine.fit_nodes(&store, &[n3], VIEWPORT, 40.0, None));
    let n3_center = engine
        .view()
        .node_rect(&store, n3)
        .unwrap()
        .center()
        .unwrap();
    let screen_n3 = engine
        .viewport()
        .screen_point_for_canvas(n3_center)
        .unwrap();
    assert!((screen_n3.x - 500.0).abs() < 2.0 && (screen_n3.y - 350.0).abs() < 2.0);
}

#[test]
fn wave7_bent_edge_drag_nudge_paste_orthogonal_same_side_and_zoom_flatten() {
    let mut graph: Graph = Graph::new();
    let outer_group = graph.add_node(
        Node::container_frame(
            "group",
            CanvasRect::new(CanvasPoint::new(0.0, 0.0), CanvasSize::new(700.0, 400.0)),
            (),
        )
        .with_z_index(-2),
    );
    let inner_group = graph.add_node(
        Node::container_frame(
            "group",
            CanvasRect::new(CanvasPoint::new(20.0, 40.0), CanvasSize::new(620.0, 320.0)),
            (),
        )
        .with_z_index(-1),
    );
    let n1 = graph.add_node(
        Node::new("a", CanvasPoint::new(40.0, 80.0), ())
            .with_fixed_size(CanvasSize::new(160.0, 80.0)),
    );
    let n2 = graph.add_node(
        Node::new("b", CanvasPoint::new(420.0, 160.0), ())
            .with_fixed_size(CanvasSize::new(160.0, 80.0)),
    );
    let p1 = graph.add_port(Port::new(n1, "out", PortDirection::Out));
    let p2 = graph.add_port(Port::new(n2, "in", PortDirection::In));
    let bent_center = CanvasPoint::new(300.0, 190.0);
    let edge_id = graph.add_edge(
        Edge::between_ports(n1, p1, n2, p2)
            .with_route(EdgeRoute::smooth_step().with_center(Some(bent_center))),
    );

    let mut store = GraphStore::new(graph);
    let mut profile = CanvasProfile::workflow();
    profile.gestures.alignment_snap_px = None;
    profile.bindings.arrow_key_mode = jellyflow::ArrowKeyMode::NudgeSelection;
    profile.gestures.nudge_step_canvas = 10.0;
    let mut engine = CanvasEngine::new(profile);
    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown,
        (10.0, 10.0),
    );
    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove,
        (60.0, 40.0),
    );
    let pres = engine.presentation(&store);
    assert!(pres.dragging_nodes.contains(&outer_group));
    assert!(pres.dragging_nodes.contains(&inner_group));
    assert!(pres.dragging_nodes.contains(&n1));
    assert!(pres.dragging_nodes.contains(&n2));
    let facts = jellyflow::GraphSource::edge(&store, edge_id).unwrap();
    let live = engine
        .view()
        .resolve_edge_if_moved(
            &store,
            &facts,
            &pres.dragging_nodes.iter().copied().collect(),
            pres.drag_delta,
        )
        .expect("live shifted route");
    assert!((live.path.label.point.x - (bent_center.x + 50.0)).abs() < 1.0);

    let released = pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerUp,
        (60.0, 40.0),
    );
    assert!(matches!(
        released.last_apply_outcome().cloned(),
        Some(ApplyOutcome::Applied(_))
    ));
    assert_eq!(store.graph().nodes[&n1].pos, CanvasPoint::new(90.0, 110.0));
    assert_eq!(
        store.graph().edges[&edge_id].route.center(),
        Some(CanvasPoint::new(350.0, 220.0))
    );

    let nudged = key(&mut engine, &mut store, LogicalKey::ArrowRight);
    assert!(matches!(
        nudged.last_apply_outcome().cloned(),
        Some(ApplyOutcome::Applied(_))
    ));
    assert_eq!(store.graph().nodes[&n1].pos, CanvasPoint::new(100.0, 110.0));
    assert_eq!(
        store.graph().edges[&edge_id].route.center(),
        Some(CanvasPoint::new(360.0, 220.0))
    );

    // 3. Subgraph copy + paste translates bent edge center by paste offset
    assert!(store.copy_to_clipboard([n1, n2]));
    let PasteOutcome::Inserted {
        edges: pasted_edges,
        ..
    } = store.paste_from_clipboard(CanvasPoint::new(40.0, 25.0))
    else {
        panic!("expected clipboard paste");
    };
    assert_eq!(pasted_edges.len(), 1);
    assert_eq!(
        store.graph().edges[&pasted_edges[0]].route.center(),
        Some(CanvasPoint::new(400.0, 245.0))
    );

    // 4. Same-side and perpendicular Orthogonal edges honor custom center
    let same_side = jellyflow::resolve_edge_path(
        EdgeRoute::orthogonal().with_center(Some(CanvasPoint::new(310.0, 120.0))),
        jellyflow::EdgePosition {
            source: jellyflow::EdgeEndpointPosition {
                point: CanvasPoint::new(100.0, 60.0),
                position: HandlePosition::Right,
            },
            target: jellyflow::EdgeEndpointPosition {
                point: CanvasPoint::new(100.0, 180.0),
                position: HandlePosition::Right,
            },
        },
    )
    .expect("same-side bent orthogonal path");
    assert!((same_side.label.point.x - 310.0).abs() < 0.5);

    let perp = jellyflow::resolve_edge_path(
        EdgeRoute::orthogonal().with_center(Some(CanvasPoint::new(260.0, 140.0))),
        jellyflow::EdgePosition {
            source: jellyflow::EdgeEndpointPosition {
                point: CanvasPoint::new(100.0, 60.0),
                position: HandlePosition::Right,
            },
            target: jellyflow::EdgeEndpointPosition {
                point: CanvasPoint::new(400.0, 220.0),
                position: HandlePosition::Top,
            },
        },
    )
    .expect("perpendicular bent orthogonal path");
    assert!((perp.label.point.x - 260.0).abs() < 0.5);

    // 5. High-zoom long cubic bezier flattens cleanly without hitting SegmentLimitExceeded
    let long_bezier = jellyflow::resolve_edge_path(
        EdgeRoute::bezier(),
        jellyflow::EdgePosition {
            source: jellyflow::EdgeEndpointPosition {
                point: CanvasPoint::new(0.0, 0.0),
                position: HandlePosition::Right,
            },
            target: jellyflow::EdgeEndpointPosition {
                point: CanvasPoint::new(6000.0, 4500.0),
                position: HandlePosition::Left,
            },
        },
    )
    .expect("long bezier");
    let opts = jellyflow::EdgeFlattenOptions::default()
        .for_zoom(4.0)
        .expect("zoom flatten opts");
    let flattened = jellyflow::flatten_edge_path(&long_bezier, opts)
        .expect("budget-splitting flattener must not fail at 4x zoom");
    assert!(!flattened.segments.is_empty());
}
