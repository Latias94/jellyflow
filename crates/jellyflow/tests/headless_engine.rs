use serde::{Deserialize, Serialize};

use jellyflow::{
    CanvasController, CanvasKeyAction, CanvasPoint, CanvasPressAction, CanvasRect, CanvasSize,
    CanvasView, ConnectionDecision, ConnectionMode, ConnectionRejection, Edge, EdgeEndpoint,
    EdgeHitTestOptions, EdgePathAnchor, EdgeReconnectable, EdgeRoute, Graph, GraphChange,
    GraphPolicy, GraphStore, HandlePosition, HierarchicalSpatialIndex, InteractionConfig,
    MeasuredPort, Node, Port, PortCapacity, PortDirection, ResizeHandle, SelectionMode, StoreError,
    ViewPoint, ViewRect, ViewSize, ViewportConstraints, ViewportTransform,
    edge_path_contains_point, edge_path_distance, orthogonal_edge_path, resolve_edge_path,
    zoom_viewport,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct MathNode {
    factor: f32,
    label: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
enum SignalKind {
    #[default]
    Float,
    Exec,
}

fn two_node_store() -> (
    GraphStore<MathNode, (), SignalKind>,
    jellyflow::NodeId,
    jellyflow::PortId,
    jellyflow::NodeId,
    jellyflow::PortId,
) {
    let mut g: Graph<MathNode, (), SignalKind> = Graph::new();
    let n1 = g.add_node(
        Node::new(
            "math.const",
            CanvasPoint::new(0.0, 0.0),
            MathNode {
                factor: 2.0,
                label: "A".into(),
            },
        )
        .with_size(CanvasSize::new(200.0, 100.0)),
    );
    let p1 = g.add_port(Port::with_data(
        n1,
        "out",
        PortDirection::Out,
        SignalKind::Float,
    ));

    let n2 = g.add_node(
        Node::new(
            "math.mul",
            CanvasPoint::new(320.0, 40.0),
            MathNode {
                factor: 1.5,
                label: "B".into(),
            },
        )
        .with_size(CanvasSize::new(200.0, 100.0)),
    );
    let p2 = g.add_port(Port::with_data(
        n2,
        "in",
        PortDirection::In,
        SignalKind::Float,
    ));
    (GraphStore::new(g), n1, p1, n2, p2)
}

#[test]
fn graph_validate_and_serde_roundtrip_work_without_json_value() {
    let (mut store, _n1, p1, _n2, p2) = two_node_store();
    store.connect(p1, p2).expect("valid connection");
    store.graph().validate().expect("graph should validate");

    let json = serde_json::to_string_pretty(store.graph()).expect("serialize");
    let restored: Graph<MathNode, (), SignalKind> =
        serde_json::from_str(&json).expect("deserialize");
    assert_eq!(&restored, store.graph());
}

#[test]
fn graph_validate_catches_invalid_origin_and_duplicate_port_keys() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(Node::new("box", CanvasPoint::new(0.0, 0.0), ()).with_origin((1.5, 0.0)));
    g.add_port(Port::new(a, "dup", PortDirection::Out));
    g.add_port(Port::new(a, "dup", PortDirection::Out));

    let errs = g.validate().expect_err("should fail validation");
    assert!(errs.len() >= 2);
}

#[test]
fn store_delta_undo_redo_coalescing_and_seal_group_work_synchronously() {
    let (mut store, n1, _p1, _n2, _p2) = two_node_store();

    store
        .update_node_data_coalesced(n1, "factor_drag", |d| d.factor = 3.0)
        .unwrap();
    store
        .update_node_data_coalesced(n1, "factor_drag", |d| d.factor = 4.0)
        .unwrap();
    store
        .update_node_data_coalesced(n1, "factor_drag", |d| d.factor = 5.0)
        .unwrap();
    assert_eq!(store.graph().nodes[&n1].data.factor, 5.0);

    // Sealing splits the next gesture into a separate undo group even with the same key.
    store.seal_undo_group();
    store
        .update_node_data_coalesced(n1, "factor_drag", |d| d.factor = 9.0)
        .unwrap();
    assert_eq!(store.graph().nodes[&n1].data.factor, 9.0);

    assert!(store.undo());
    assert_eq!(store.graph().nodes[&n1].data.factor, 5.0);
    assert!(store.undo());
    assert_eq!(store.graph().nodes[&n1].data.factor, 2.0);
    assert!(!store.undo());

    assert!(store.redo());
    assert_eq!(store.graph().nodes[&n1].data.factor, 5.0);
    assert!(store.redo());
    assert_eq!(store.graph().nodes[&n1].data.factor, 9.0);
}

#[test]
fn apply_changes_is_atomic_single_undo_and_rolls_back_on_error() {
    let (mut store, n1, p1, n2, p2) = two_node_store();
    let bogus_node = jellyflow::NodeId::new();

    // Batch with valid move + invalid move -> rolls back completely!
    let err = store.apply_changes(&[
        GraphChange::MoveNodes(vec![(n1, CanvasPoint::new(50.0, 50.0))]),
        GraphChange::MoveNodes(vec![(bogus_node, CanvasPoint::new(10.0, 10.0))]),
    ]);
    assert!(matches!(err, Err(StoreError::MissingNode(id)) if id == bogus_node));
    assert_eq!(store.graph().nodes[&n1].pos, CanvasPoint::new(0.0, 0.0));
    assert!(!store.can_undo());

    // Valid multi-change batch commits as ONE single undo step.
    let summary = store
        .apply_changes(&[
            GraphChange::MoveNodes(vec![(n1, CanvasPoint::new(25.0, 15.0))]),
            GraphChange::Connect { from: p1, to: p2 },
        ])
        .unwrap();
    assert!(summary.changed);
    assert_eq!(summary.added_edges.len(), 1);
    assert_eq!(store.graph().nodes[&n1].pos, CanvasPoint::new(25.0, 15.0));
    assert_eq!(store.graph().edges.len(), 1);

    // One undo reverts BOTH the connection and the move.
    assert!(store.undo());
    assert_eq!(store.graph().nodes[&n1].pos, CanvasPoint::new(0.0, 0.0));
    assert!(store.graph().edges.is_empty());
    assert!(!store.undo());

    // Redo restores both cleanly.
    assert!(store.redo());
    assert_eq!(store.graph().nodes[&n1].pos, CanvasPoint::new(25.0, 15.0));
    assert_eq!(store.graph().edges.len(), 1);

    // Duplicate nodes copies internal edges atomically in one undo step.
    let (new_nodes, new_edges) = store
        .duplicate_nodes([n1, n2], CanvasPoint::new(40.0, 40.0))
        .unwrap();
    assert_eq!(new_nodes.len(), 2);
    assert_eq!(new_edges.len(), 1);
    assert_eq!(store.graph().nodes.len(), 4);
    assert_eq!(store.graph().edges.len(), 2);
    assert!(store.undo());
    assert_eq!(store.graph().nodes.len(), 2);
    assert_eq!(store.graph().edges.len(), 1);
}

#[test]
fn connection_policy_and_typed_port_validator_work_cleanly() {
    let (mut store, n1, p1, n2, p2) = two_node_store();
    store.set_policy(GraphPolicy::default().with_cycles(false));

    // Reversed pair (In -> Out) is normalized to (Out -> In) in Strict mode
    let (edge1, replaced) = store.connect(p2, p1).expect("strict mode normalizes");
    assert!(replaced.is_empty());
    assert_eq!(store.graph().edges[&edge1].from, p1);
    assert_eq!(store.graph().edges[&edge1].to, p2);

    // Adding a second output port and connecting to single-capacity input replaces edge1
    let p1_alt = store
        .add_port(Port::with_data(
            n1,
            "out_alt",
            PortDirection::Out,
            SignalKind::Float,
        ))
        .unwrap();
    let (_edge2, replaced) = store.connect(p1_alt, p2).expect("single input replaces");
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
        store.evaluate_connection(n2_out, n1_in, None),
        ConnectionDecision::Rejected(ConnectionRejection::CycleDetected)
    );

    // Typed custom validator compares Port::data directly without JSON
    let mut typed = store.with_connection_validator(|g, from, to| {
        let a = g.ports.get(&from).map(|p| p.data);
        let b = g.ports.get(&to).map(|p| p.data);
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
        typed.evaluate_connection(pa, pb, None),
        ConnectionDecision::Rejected(ConnectionRejection::Custom("signal mismatch".into()))
    );
    assert!(typed.validate_custom_connection(p1, p2).is_ok());

    // Loose mode allows In -> In
    let loose = GraphPolicy::default().with_connection_mode(ConnectionMode::Loose);
    let mut g: Graph = Graph::new();
    let a = g.add_node(Node::new("n", CanvasPoint::default(), ()));
    let b = g.add_node(Node::new("n", CanvasPoint::new(100.0, 0.0), ()));
    let ia = g.add_port(Port::new(a, "i", PortDirection::In));
    let ib = g.add_port(Port::new(b, "i", PortDirection::In));
    let loose_store = GraphStore::new(g).with_policy(loose);
    assert!(loose_store.evaluate_connection(ia, ib, None).is_allowed());
}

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
fn click_to_connect_works_across_arbitrarily_distant_ports() {
    let (mut store, n1, p1, n2, p2) = two_node_store();
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    let vp_size = ViewSize::new(1000.0, 700.0);
    let policy = store.policy();

    view.set_node_geometry(
        &store,
        n1,
        CanvasRect::new(CanvasPoint::new(0.0, 0.0), CanvasSize::new(200.0, 100.0)),
        Some(&[MeasuredPort {
            id: p1,
            rect_in_node: CanvasRect::new(
                CanvasPoint::new(194.0, 44.0),
                CanvasSize::new(12.0, 12.0),
            ),
            side: HandlePosition::Right,
        }]),
    );
    view.set_node_geometry(
        &store,
        n2,
        CanvasRect::new(CanvasPoint::new(320.0, 40.0), CanvasSize::new(200.0, 100.0)),
        Some(&[MeasuredPort {
            id: p2,
            rect_in_node: CanvasRect::new(
                CanvasPoint::new(-6.0, 44.0),
                CanvasSize::new(12.0, 12.0),
            ),
            side: HandlePosition::Left,
        }]),
    );

    let mut ctrl = CanvasController::new(InteractionConfig {
        connect_on_click: true,
        ..InteractionConfig::default()
    });

    // Step 1: click (down + up) on p1
    ctrl.on_port_pointer_down(
        &store,
        &mut view,
        p1,
        ViewPoint::new(206.0, 50.0),
        &policy,
        None,
    );
    let arm_out = ctrl.on_pointer_up(
        &store,
        &mut view,
        ViewPoint::new(206.0, 50.0),
        &policy,
        None,
    );
    assert!(arm_out.changes.is_empty());
    assert!(ctrl.is_connecting());
    assert!(
        !ctrl.is_pointer_captured(),
        "ClickArmed does not capture pointer"
    );

    // Step 2: move mouse > 100px across canvas toward p2 (must stay ClickArmed!)
    let move_out = ctrl.on_pointer_move(
        &store,
        &mut view,
        ViewPoint::new(314.0, 90.0),
        vp_size,
        &policy,
        None,
    );
    assert!(move_out.needs_redraw);
    assert!(!move_out.needs_tick, "ClickArmed must not auto-pan");
    assert_eq!(ctrl.connection_preview_target(), Some((p2, true)));

    // Step 3: click p2 -> commits the connection!
    let commit_out = ctrl.on_port_pointer_down(
        &store,
        &mut view,
        p2,
        ViewPoint::new(314.0, 90.0),
        &policy,
        None,
    );
    assert_eq!(
        commit_out.changes,
        vec![GraphChange::Connect { from: p1, to: p2 }]
    );
    assert!(ctrl.is_idle());
    store.apply_changes(&commit_out.changes).unwrap();
    assert_eq!(store.graph().edges.len(), 1);
}

#[test]
fn view_caches_invalidate_on_reconnect_unhide_and_preserve_ports_in_overview() {
    let (mut store, n1, p1, n2, p2) = two_node_store();
    let p2_alt = store
        .add_port(Port::with_data(
            n2,
            "in_alt",
            PortDirection::In,
            SignalKind::Float,
        ))
        .unwrap();
    let (edge_id, _) = store.connect(p1, p2).unwrap();

    let mut view = CanvasView::new();
    view.sync_graph(&store);
    view.set_node_geometry(
        &store,
        n2,
        CanvasRect::new(CanvasPoint::new(320.0, 40.0), CanvasSize::new(200.0, 100.0)),
        Some(&[
            MeasuredPort {
                id: p2,
                rect_in_node: CanvasRect::new(
                    CanvasPoint::new(0.0, 20.0),
                    CanvasSize::new(12.0, 12.0),
                ),
                side: HandlePosition::Left,
            },
            MeasuredPort {
                id: p2_alt,
                rect_in_node: CanvasRect::new(
                    CanvasPoint::new(0.0, 80.0),
                    CanvasSize::new(12.0, 12.0),
                ),
                side: HandlePosition::Left,
            },
        ]),
    );
    let vp = ViewRect::new(ViewPoint::default(), ViewSize::new(1000.0, 700.0));
    let before_y = view.visible_edges(&store, vp)[0].endpoints.target.point.y;
    assert!((before_y - 66.0).abs() < 1.0);

    // Reconnect edge from p2 to p2_alt without moving either node -> route MUST refresh!
    store
        .apply_changes(&[GraphChange::Reconnect {
            edge: edge_id,
            endpoint: EdgeEndpoint::Target,
            to: p2_alt,
        }])
        .unwrap();
    view.sync_graph(&store);
    let after_y = view.visible_edges(&store, vp)[0].endpoints.target.point.y;
    assert!(
        (after_y - 126.0).abs() < 1.0,
        "reconnected edge must refresh cached target anchor (got {after_y})"
    );

    // Overview update (ports: None) moves node & preserves port reprojection!
    view.set_node_geometry(
        &store,
        n2,
        CanvasRect::new(
            CanvasPoint::new(320.0, 140.0),
            CanvasSize::new(200.0, 100.0),
        ),
        None,
    );
    let reprojected_y = view.port_anchor(&store, p2_alt).unwrap().point.y;
    assert!(
        (reprojected_y - 226.0).abs() < 1.0,
        "overview mode must reproject preserved ports (got {reprojected_y})"
    );

    // Hide then unhide node n1 at same position -> must return to node_index & restore edge!
    store
        .mutate(|g| {
            g.nodes.get_mut(&n1).unwrap().hidden = true;
        })
        .unwrap();
    view.sync_graph(&store);
    assert!(view.pick_node(&store, ViewPoint::new(50.0, 50.0)).is_none());
    assert!(
        view.visible_edges(&store, vp).is_empty(),
        "edges of hidden nodes must not be visible"
    );

    store
        .mutate(|g| {
            g.nodes.get_mut(&n1).unwrap().hidden = false;
        })
        .unwrap();
    view.sync_graph(&store);
    assert_eq!(view.pick_node(&store, ViewPoint::new(50.0, 50.0)), Some(n1));
    assert_eq!(view.visible_edges(&store, vp).len(), 1);
}

#[test]
fn reconnect_respects_policy_multi_capacity_and_valid_target_priority() {
    let (mut store, n1, p1, n2, _p2) = two_node_store();
    let multi_in = store
        .add_port(
            Port::with_data(n2, "multi", PortDirection::In, SignalKind::Float)
                .with_capacity(PortCapacity::Multi),
        )
        .unwrap();
    let (edge_id, _) = store.connect(p1, multi_in).unwrap();

    // Policy EdgeReconnectable::None blocks GraphStore::reconnect
    store.set_policy(GraphPolicy {
        default_reconnectable: EdgeReconnectable::None,
        ..GraphPolicy::default()
    });
    assert!(matches!(
        store.reconnect(edge_id, EdgeEndpoint::Target, multi_in),
        Err(StoreError::ReconnectNotAllowed { .. })
    ));

    // Pressing an occupied Multi-capacity input port starts a NEW wire instead of detaching!
    store.set_policy(GraphPolicy::default());
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    let mut ctrl = CanvasController::default();
    let policy = store.policy();
    ctrl.on_port_pointer_down(
        &store,
        &mut view,
        multi_in,
        ViewPoint::new(320.0, 90.0),
        &policy,
        None,
    );
    let preview = ctrl.presentation(&store, &view).connection_preview.unwrap();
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
fn canvas_view_and_controller_handle_drag_snap_connect_marquee_and_delete() {
    let (mut store, n1, p1, n2, p2) = two_node_store();
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    let vp_size = ViewSize::new(1000.0, 700.0);
    let policy = store.policy();

    view.set_node_geometry(
        &store,
        n1,
        CanvasRect::new(CanvasPoint::new(0.0, 0.0), CanvasSize::new(200.0, 100.0)),
        Some(&[MeasuredPort {
            id: p1,
            rect_in_node: CanvasRect::new(
                CanvasPoint::new(192.0, 44.0),
                CanvasSize::new(12.0, 12.0),
            ),
            side: HandlePosition::Right,
        }]),
    );
    view.set_node_geometry(
        &store,
        n2,
        CanvasRect::new(CanvasPoint::new(320.0, 40.0), CanvasSize::new(200.0, 100.0)),
        Some(&[MeasuredPort {
            id: p2,
            rect_in_node: CanvasRect::new(
                CanvasPoint::new(-4.0, 44.0),
                CanvasSize::new(12.0, 12.0),
            ),
            side: HandlePosition::Left,
        }]),
    );

    let mut ctrl = CanvasController::new(InteractionConfig {
        alignment_snap_px: Some(8.0),
        ..InteractionConfig::default()
    });

    // 1. Drag node 2 vertically by -37px so its top snaps to node 1's top (0)
    ctrl.on_node_pointer_down(
        &store,
        &mut view,
        n2,
        ViewPoint::new(400.0, 80.0),
        SelectionMode::Replace,
        &policy,
    );
    let move_out = ctrl.on_pointer_move(
        &store,
        &mut view,
        ViewPoint::new(400.0, 43.0),
        vp_size,
        &policy,
        None,
    );
    assert!(move_out.needs_redraw);
    let pres = ctrl.presentation(&store, &view);
    assert!(pres.dragging_nodes.contains(&n2));
    assert!((pres.drag_delta.y - (-40.0)).abs() < 0.01);
    assert!(!pres.alignment_guides.is_empty());

    let up_out = ctrl.on_pointer_up(
        &store,
        &mut view,
        ViewPoint::new(400.0, 43.0),
        &policy,
        None,
    );
    store.apply_changes(&up_out.changes).unwrap();
    view.sync_graph(&store);
    assert!((store.graph().nodes[&n2].pos.y - 0.0).abs() < 0.01);

    // 2. Drag wire from p1 to p2
    ctrl.on_port_pointer_down(
        &store,
        &mut view,
        p1,
        ViewPoint::new(204.0, 50.0),
        &policy,
        None,
    );
    ctrl.on_pointer_move(
        &store,
        &mut view,
        ViewPoint::new(316.0, 50.0),
        vp_size,
        &policy,
        None,
    );
    let conn_out = ctrl.on_pointer_up(
        &store,
        &mut view,
        ViewPoint::new(316.0, 50.0),
        &policy,
        None,
    );
    let summary = store.apply_changes(&conn_out.changes).unwrap();
    assert_eq!(summary.added_edges.len(), 1);
    let edge_id = summary.added_edges[0];
    view.sync_graph(&store);

    // 3. Marquee selects BOTH nodes AND the connecting edge!
    ctrl.on_canvas_pointer_down(
        &store,
        &mut view,
        ViewPoint::new(-20.0, -20.0),
        CanvasPressAction::SelectOrMarquee,
        SelectionMode::Replace,
        &policy,
    );
    ctrl.on_pointer_move(
        &store,
        &mut view,
        ViewPoint::new(600.0, 200.0),
        vp_size,
        &policy,
        None,
    );
    ctrl.on_pointer_up(
        &store,
        &mut view,
        ViewPoint::new(600.0, 200.0),
        &policy,
        None,
    );
    assert_eq!(view.selection.nodes.len(), 2);
    assert!(view.selection.edges.contains(&edge_id));

    // 4. DeleteSelection removes nodes and edges cleanly
    let del_out = ctrl.on_key(&store, &mut view, CanvasKeyAction::DeleteSelection, &policy);
    store.apply_changes(&del_out.changes).unwrap();
    view.sync_graph(&store);
    assert!(store.graph().nodes.is_empty());
    assert!(view.selection.is_empty());

    let _ = Edge::<()>::new(p1, p2);
}

#[test]
fn node_resize_handles_clamping_top_left_origin_and_single_undo() {
    let (mut store, n1, _p1, _n2, _p2) = two_node_store();
    store.set_policy(GraphPolicy::default().with_resizable(true));
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    let policy = store.policy();
    let vp_size = ViewSize::new(1000.0, 700.0);

    let mut ctrl = CanvasController::new(InteractionConfig {
        min_node_size: CanvasSize::new(120.0, 64.0),
        ..InteractionConfig::default()
    });

    // 1. Resize TopLeft corner inward by (+40, +20) -> opposite bottom-right (200, 100) stays pinned!
    ctrl.on_resize_handle_pointer_down(
        &store,
        &mut view,
        n1,
        ResizeHandle::TopLeft,
        ViewPoint::new(0.0, 0.0),
        &policy,
    );
    ctrl.on_pointer_move(
        &store,
        &mut view,
        ViewPoint::new(40.0, 20.0),
        vp_size,
        &policy,
        None,
    );
    let preview = ctrl.resizing_node().expect("active resize preview");
    assert_eq!(preview.size, CanvasSize::new(160.0, 80.0));
    assert_eq!(preview.pos, CanvasPoint::new(40.0, 20.0));

    let up_out = ctrl.on_pointer_up(&store, &mut view, ViewPoint::new(40.0, 20.0), &policy, None);
    store.apply_changes(&up_out.changes).unwrap();
    assert_eq!(store.graph().nodes[&n1].pos, CanvasPoint::new(40.0, 20.0));
    assert_eq!(
        store.graph().nodes[&n1].size,
        Some(CanvasSize::new(160.0, 80.0))
    );

    // Move + Resize committed atomically -> ONE undo reverts both!
    assert!(store.undo());
    assert_eq!(store.graph().nodes[&n1].pos, CanvasPoint::new(0.0, 0.0));
    assert_eq!(
        store.graph().nodes[&n1].size,
        Some(CanvasSize::new(200.0, 100.0))
    );

    // 2. Clamping to min_node_size when shrinking past minimum
    ctrl.on_resize_handle_pointer_down(
        &store,
        &mut view,
        n1,
        ResizeHandle::BottomRight,
        ViewPoint::new(200.0, 100.0),
        &policy,
    );
    ctrl.on_pointer_move(
        &store,
        &mut view,
        ViewPoint::new(20.0, 10.0),
        vp_size,
        &policy,
        None,
    );
    let clamped = ctrl.resizing_node().unwrap();
    assert_eq!(clamped.size, CanvasSize::new(120.0, 64.0));
}

#[test]
fn subgraph_clipboard_copy_cascading_paste_and_single_undo() {
    let (mut store, n1, p1, n2, p2) = two_node_store();
    store.connect(p1, p2).unwrap();

    assert!(store.copy_to_clipboard([n1, n2]));
    assert!(store.has_clipboard());

    let (nodes_a, edges_a) = store
        .paste_from_clipboard(CanvasPoint::new(30.0, 20.0))
        .unwrap();
    assert_eq!(nodes_a.len(), 2);
    assert_eq!(edges_a.len(), 1);
    assert_eq!(store.graph().nodes.len(), 4);
    assert_eq!(store.graph().edges.len(), 2);

    // Second paste cascades by 2x offset!
    let (nodes_b, edges_b) = store
        .paste_from_clipboard(CanvasPoint::new(30.0, 20.0))
        .unwrap();
    assert_eq!(nodes_b.len(), 2);
    assert_eq!(edges_b.len(), 1);
    assert_eq!(store.graph().nodes.len(), 6);

    let min_x_a = nodes_a
        .iter()
        .map(|id| store.graph().nodes[id].pos.x)
        .fold(f32::INFINITY, f32::min);
    let min_x_b = nodes_b
        .iter()
        .map(|id| store.graph().nodes[id].pos.x)
        .fold(f32::INFINITY, f32::min);
    assert!((min_x_a - 30.0).abs() < 0.01);
    assert!((min_x_b - 60.0).abs() < 0.01);

    // Single undo removes entire pasted subgraph
    assert!(store.undo());
    assert_eq!(store.graph().nodes.len(), 4);
    assert_eq!(store.graph().edges.len(), 2);
}

#[test]
fn resize_alignment_snap_emits_guides_and_snaps_edges_flush_to_neighbor() {
    let mut graph: Graph = Graph::new();
    let n1 = graph.add_node(
        Node::new("box", CanvasPoint::new(0.0, 0.0), ()).with_size(CanvasSize::new(200.0, 100.0)),
    );
    // Neighbor right edge sits at x = 320.0, bottom edge at y = 240.0
    let _neighbor = graph.add_node(
        Node::new("box", CanvasPoint::new(120.0, 140.0), ())
            .with_size(CanvasSize::new(200.0, 100.0)),
    );
    let store = GraphStore::new(graph).with_policy(GraphPolicy::default().with_resizable(true));
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    let policy = store.policy();
    let vp_size = ViewSize::new(1000.0, 700.0);

    let mut ctrl = CanvasController::new(InteractionConfig {
        alignment_snap_px: Some(8.0),
        ..InteractionConfig::default()
    });
    ctrl.on_resize_handle_pointer_down(
        &store,
        &mut view,
        n1,
        ResizeHandle::BottomRight,
        ViewPoint::new(200.0, 100.0),
        &policy,
    );
    // Drag near neighbor's right edge (320) and bottom edge (240) within 4px tolerance
    ctrl.on_pointer_move(
        &store,
        &mut view,
        ViewPoint::new(317.0, 236.0),
        vp_size,
        &policy,
        None,
    );
    let pres = ctrl.presentation(&store, &view);
    let resize = pres.resizing_node.expect("active resize preview");
    assert_eq!(resize.size, CanvasSize::new(320.0, 240.0));
    assert!(pres.alignment_guides.iter().any(|g| {
        g.axis == jellyflow::AlignmentAxis::Vertical && (g.coordinate - 320.0).abs() < 0.01
    }));
    assert!(pres.alignment_guides.iter().any(|g| {
        g.axis == jellyflow::AlignmentAxis::Horizontal && (g.coordinate - 240.0).abs() < 0.01
    }));
}

#[test]
fn controller_port_compatibility_reflects_policy_cycles_and_custom_validator() {
    let mut graph: Graph<(), (), &str> = Graph::new();
    let n1 = graph.add_node(
        Node::new("a", CanvasPoint::new(0.0, 0.0), ()).with_size(CanvasSize::new(180.0, 80.0)),
    );
    let n2 = graph.add_node(
        Node::new("b", CanvasPoint::new(300.0, 0.0), ()).with_size(CanvasSize::new(180.0, 80.0)),
    );
    let n1_in = graph.add_port(Port::with_data(n1, "in", PortDirection::In, "float"));
    let n1_out = graph.add_port(Port::with_data(n1, "out", PortDirection::Out, "float"));
    let n2_in_ok = graph.add_port(Port::with_data(n2, "in_ok", PortDirection::In, "float"));
    let n2_in_bad = graph.add_port(Port::with_data(n2, "in_bad", PortDirection::In, "vec3"));
    let n2_out = graph.add_port(Port::with_data(n2, "out", PortDirection::Out, "float"));

    let mut store = GraphStore::new(graph)
        .with_policy(GraphPolicy::default().with_cycles(false))
        .with_connection_validator(|g, from, to| {
            let a = g.ports[&from].data;
            let b = g.ports[&to].data;
            if a == b {
                Ok(())
            } else {
                Err(format!("type mismatch: {a} -> {b}"))
            }
        });
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    let policy = store.policy();
    let validator = |a, b| store.validate_custom_connection(a, b);
    let mut ctrl = CanvasController::default();

    // Idle returns None for every port
    assert_eq!(
        ctrl.port_compatibility(&store, n2_in_ok, &policy, Some(&validator)),
        None
    );

    // Start wire from n1_out
    ctrl.on_port_pointer_down(
        &store,
        &mut view,
        n1_out,
        ViewPoint::new(180.0, 40.0),
        &policy,
        Some(&validator),
    );
    assert_eq!(
        ctrl.port_compatibility(&store, n1_out, &policy, Some(&validator)),
        None,
        "origin port should return None"
    );
    assert_eq!(
        ctrl.port_compatibility(&store, n1_in, &policy, Some(&validator)),
        Some(false),
        "self-loop must be incompatible"
    );
    assert_eq!(
        ctrl.port_compatibility(&store, n2_out, &policy, Some(&validator)),
        Some(false),
        "same-direction Out->Out must be incompatible"
    );
    assert_eq!(
        ctrl.port_compatibility(&store, n2_in_bad, &policy, Some(&validator)),
        Some(false),
        "custom type validator mismatch must be incompatible"
    );
    assert_eq!(
        ctrl.port_compatibility(&store, n2_in_ok, &policy, Some(&validator)),
        Some(true),
        "matching float Out->In must be compatible"
    );

    // Connect n1 -> n2, then verify n2_out -> n1_in is rejected as a cycle!
    ctrl.cancel();
    store.connect(n1_out, n2_in_ok).unwrap();
    view.sync_graph(&store);
    let validator = |a, b| store.validate_custom_connection(a, b);
    ctrl.on_port_pointer_down(
        &store,
        &mut view,
        n2_out,
        ViewPoint::new(480.0, 40.0),
        &policy,
        Some(&validator),
    );
    assert_eq!(
        ctrl.port_compatibility(&store, n1_in, &policy, Some(&validator)),
        Some(false),
        "cycle-creating target must be incompatible"
    );
}

#[test]
fn group_frame_z_index_layering_spatial_drag_alt_detach_and_set_edge_route() {
    let mut graph: Graph = Graph::new();
    let group_id = graph.add_node(Node::group_frame(
        "group",
        CanvasRect::new(CanvasPoint::new(0.0, 0.0), CanvasSize::new(360.0, 220.0)),
        (),
    ));
    let inner_id = graph.add_node(
        Node::new("op", CanvasPoint::new(40.0, 60.0), ()).with_size(CanvasSize::new(160.0, 80.0)),
    );
    let outer_id = graph.add_node(
        Node::new("op", CanvasPoint::new(500.0, 60.0), ()).with_size(CanvasSize::new(160.0, 80.0)),
    );
    let p_out = graph.add_port(Port::new(inner_id, "out", PortDirection::Out));
    let p_in = graph.add_port(Port::new(outer_id, "in", PortDirection::In));
    let edge_id = graph.add_edge(Edge::new(p_out, p_in));

    let mut store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    let policy = store.policy();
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
    let mut ctrl = CanvasController::new(InteractionConfig {
        alignment_snap_px: None,
        ..InteractionConfig::default()
    });
    ctrl.on_node_pointer_down(
        &store,
        &mut view,
        group_id,
        ViewPoint::new(20.0, 12.0),
        SelectionMode::Replace,
        &policy,
    );
    ctrl.on_pointer_move(
        &store,
        &mut view,
        ViewPoint::new(70.0, 42.0),
        vp_rect.size,
        &policy,
        None,
    );
    let up = ctrl.on_pointer_up(&store, &mut view, ViewPoint::new(70.0, 42.0), &policy, None);
    store.apply_changes(&up.changes).unwrap();
    view.sync_graph(&store);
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
    view.sync_graph(&store);
    assert_eq!(
        store.graph().nodes[&group_id].pos,
        CanvasPoint::new(0.0, 0.0)
    );
    assert_eq!(
        store.graph().nodes[&inner_id].pos,
        CanvasPoint::new(40.0, 60.0)
    );

    // 3. Alt-detached drag (`carry_group_members = false`) moves ONLY the group frame!
    ctrl.on_node_pointer_down_with_carry(
        &store,
        &mut view,
        group_id,
        ViewPoint::new(20.0, 12.0),
        SelectionMode::Replace,
        &policy,
        false,
    );
    ctrl.on_pointer_move(
        &store,
        &mut view,
        ViewPoint::new(45.0, 22.0),
        vp_rect.size,
        &policy,
        None,
    );
    let up_alt = ctrl.on_pointer_up(&store, &mut view, ViewPoint::new(45.0, 22.0), &policy, None);
    store.apply_changes(&up_alt.changes).unwrap();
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
fn edge_bend_handle_drag_grid_snap_single_undo_and_fit_nodes() {
    let mut graph: Graph = Graph::new();
    let n1 = graph.add_node(
        Node::new("a", CanvasPoint::new(0.0, 0.0), ()).with_size(CanvasSize::new(160.0, 80.0)),
    );
    let n2 = graph.add_node(
        Node::new("b", CanvasPoint::new(400.0, 120.0), ()).with_size(CanvasSize::new(160.0, 80.0)),
    );
    let n3 = graph.add_node(
        Node::new("c", CanvasPoint::new(1200.0, 800.0), ()).with_size(CanvasSize::new(160.0, 80.0)),
    );
    let p_out = graph.add_port(Port::new(n1, "out", PortDirection::Out));
    let p_in = graph.add_port(Port::new(n2, "in", PortDirection::In));
    let edge_id = graph.add_edge(Edge::new(p_out, p_in).with_route(EdgeRoute::smooth_step()));

    assert!(EdgeRoute::smooth_step().supports_bend_handle());
    assert!(EdgeRoute::orthogonal().supports_bend_handle());
    assert!(!EdgeRoute::bezier().supports_bend_handle());
    assert!(!EdgeRoute::Straight.supports_bend_handle());

    let mut store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    view.refresh_routes(&store);
    let policy = store.policy();
    let vp_size = ViewSize::new(1000.0, 700.0);

    let mut ctrl = CanvasController::new(InteractionConfig {
        grid_snap: Some(CanvasSize::new(20.0, 20.0)),
        ..InteractionConfig::default()
    });
    ctrl.on_edge_bend_pointer_down(
        &store,
        &mut view,
        edge_id,
        ViewPoint::new(280.0, 100.0),
        &policy,
    );
    ctrl.on_pointer_move(
        &store,
        &mut view,
        ViewPoint::new(337.0, 143.0),
        vp_size,
        &policy,
        None,
    );
    let preview = ctrl.bending_edge().expect("active bend preview");
    assert_eq!(preview.edge, edge_id);
    assert_eq!(preview.handle_pos, CanvasPoint::new(340.0, 140.0));
    assert_eq!(preview.route.center(), Some(CanvasPoint::new(340.0, 140.0)));

    let facts = jellyflow::GraphSource::edge(&store, edge_id).unwrap();
    let live_route = view
        .resolve_edge_with_route(&store, &facts, preview.route)
        .expect("live bent route");
    assert!((live_route.path.label.point.x - 340.0).abs() < 0.01);

    let up = ctrl.on_pointer_up(
        &store,
        &mut view,
        ViewPoint::new(337.0, 143.0),
        &policy,
        None,
    );
    store.apply_changes(&up.changes).unwrap();
    assert_eq!(
        store.graph().edges[&edge_id].route.center(),
        Some(CanvasPoint::new(340.0, 140.0))
    );

    assert!(store.undo());
    assert_eq!(store.graph().edges[&edge_id].route.center(), None);

    assert!(view.fit_nodes(&store, &[n3], vp_size, 40.0, 0.1, 2.0));
    let n3_center = view.node_rect(&store, n3).unwrap().center().unwrap();
    let screen_n3 = view.viewport.screen_point_for_canvas(n3_center).unwrap();
    assert!((screen_n3.x - 500.0).abs() < 2.0 && (screen_n3.y - 350.0).abs() < 2.0);
}
