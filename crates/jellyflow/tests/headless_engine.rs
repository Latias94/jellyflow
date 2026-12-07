use serde::{Deserialize, Serialize};

use jellyflow::{
    CanvasController, CanvasKeyAction, CanvasPoint, CanvasPressAction, CanvasRect, CanvasSize,
    CanvasView, ConnectionDecision, ConnectionEndpoint, ConnectionMode, ConnectionRejection, Edge,
    EdgeAnchor, EdgeEndpoint, EdgeHitTestOptions, EdgeKind, EdgePathAnchor, EdgeReconnectable,
    EdgeRoute, Graph, GraphChange, GraphPolicy, GraphStore, HandlePosition,
    HierarchicalSpatialIndex, InteractionConfig, MeasuredPort, MeasurementKind, Node, NodeId,
    NodeSizing, Port, PortCapacity, PortDirection, PortId, ResizeHandle, SelectionMode, StoreError,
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
        .with_fixed_size(CanvasSize::new(200.0, 100.0)),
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
        .with_fixed_size(CanvasSize::new(200.0, 100.0)),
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
    store.connect_ports(p1, p2).expect("valid connection");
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
            GraphChange::Connect {
                source: n1,
                source_anchor: EdgeAnchor::Port(p1),
                target: n2,
                target_anchor: EdgeAnchor::Port(p2),
                kind: EdgeKind::Flow,
            },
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
        MeasurementKind::Canonical,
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
        MeasurementKind::Canonical,
    );

    let mut ctrl = CanvasController::new({
        let mut __cfg = InteractionConfig::default();
        __cfg.connect_on_click = true;
        __cfg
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
    assert!(arm_out.changes().is_empty());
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
    assert_eq!(
        ctrl.connection_preview_target(),
        Some((ConnectionEndpoint::port(n2, p2), true))
    );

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
        commit_out.changes(),
        vec![GraphChange::Connect {
            source: n1,
            source_anchor: EdgeAnchor::Port(p1),
            target: n2,
            target_anchor: EdgeAnchor::Port(p2),
            kind: EdgeKind::Flow
        }]
    );
    assert!(ctrl.is_idle());
    store.apply_changes(commit_out.changes()).unwrap();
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
    let (edge_id, _) = store.connect_ports(p1, p2).unwrap();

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
        MeasurementKind::Canonical,
    );
    let vp = ViewRect::new(ViewPoint::default(), ViewSize::new(1000.0, 700.0));
    let before_y = view.visible_edges(&store, vp)[0].endpoints.target.point.y;
    assert!((before_y - 66.0).abs() < 1.0);

    // Reconnect edge from p2 to p2_alt without moving either node -> route MUST refresh!
    store
        .apply_changes(&[GraphChange::Reconnect {
            edge: edge_id,
            endpoint: EdgeEndpoint::Target,
            node: n2,
            anchor: EdgeAnchor::Port(p2_alt),
        }])
        .unwrap();
    view.sync_graph(&store);
    let after_y = view.visible_edges(&store, vp)[0].endpoints.target.point.y;
    assert!(
        (after_y - 126.0).abs() < 1.0,
        "reconnected edge must refresh cached target anchor (got {after_y})"
    );

    // Overview update (ports: None) moves node & preserves port reprojection!
    store
        .move_nodes([(n2, CanvasPoint::new(320.0, 140.0))])
        .unwrap();
    view.sync_graph(&store);
    view.set_node_geometry(
        &store,
        n2,
        CanvasRect::new(
            CanvasPoint::new(320.0, 140.0),
            CanvasSize::new(200.0, 100.0),
        ),
        None,
        MeasurementKind::Canonical,
    );
    let reprojected_y = view.port_anchor(&store, p2_alt).unwrap().point.y;
    assert!(
        (reprojected_y - 226.0).abs() < 1.0,
        "overview mode must reproject preserved ports (got {reprojected_y})"
    );

    store
        .apply_changes(&[GraphChange::ResizeNode {
            node: n2,
            sizing: NodeSizing::auto(),
        }])
        .unwrap();
    view.sync_graph(&store);
    assert!(view.set_node_geometry(
        &store,
        n2,
        CanvasRect::new(
            CanvasPoint::new(320.0, 140.0),
            CanvasSize::new(240.0, 120.0),
        ),
        None,
        MeasurementKind::Canonical
    ));
    assert_eq!(view.port_geometry(p2_alt), None);
    view.refresh_routes(&store);
    assert_eq!(
        view.edge_route(edge_id).unwrap().endpoints.target.point,
        CanvasPoint::new(320.0, 200.0)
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
fn port_measurement_survives_unrelated_sync_until_graph_side_changes() {
    let (mut store, n1, p1, n2, p2) = two_node_store();
    let (edge, _) = store.connect_ports(p1, p2).unwrap();
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    let bounds = view.node_rect(&store, n2).unwrap();
    view.set_node_geometry(
        &store,
        n2,
        bounds,
        Some(&[MeasuredPort {
            id: p2,
            rect_in_node: CanvasRect::new(
                CanvasPoint::new(94.0, -6.0),
                CanvasSize::new(12.0, 12.0),
            ),
            side: HandlePosition::Top,
        }]),
        MeasurementKind::Canonical,
    );
    let measured = view.port_geometry(p2).unwrap();
    view.refresh_routes(&store);

    store
        .update_node_data(n1, |data| data.factor = 3.0)
        .unwrap();
    view.sync_graph(&store);
    view.refresh_routes(&store);
    assert_eq!(view.port_geometry(p2), Some(measured));
    assert_eq!(
        view.edge_route(edge).unwrap().endpoints.target,
        measured.anchor
    );

    // Authoring the fallback side explicitly overrides the adapter's previously measured side.
    store
        .mutate(|graph| graph.ports.get_mut(&p2).unwrap().side = Some(HandlePosition::Left))
        .unwrap();
    view.sync_graph(&store);
    view.refresh_routes(&store);
    assert_eq!(view.port_geometry(p2), None);
    let anchor = view.edge_route(edge).unwrap().endpoints.target;
    assert_eq!(anchor.position, HandlePosition::Left);
    assert_eq!(anchor.point, CanvasPoint::new(320.0, 90.0));
}

#[test]
fn moving_a_port_between_existing_nodes_refreshes_measured_and_fallback_routes() {
    let (mut store, _n1, p1, n2, p2) = two_node_store();
    let new_owner = store
        .mutate(|graph| {
            let data = graph.nodes[&n2].data.clone();
            graph.add_node(
                Node::new("box", CanvasPoint::new(640.0, 40.0), data)
                    .with_fixed_size(CanvasSize::new(200.0, 100.0)),
            )
        })
        .unwrap();
    let (edge, _) = store.connect_ports(p1, p2).unwrap();
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    let bounds = view.node_rect(&store, n2).unwrap();
    let measured = [MeasuredPort {
        id: p2,
        rect_in_node: CanvasRect::new(CanvasPoint::new(-6.0, 20.0), CanvasSize::new(12.0, 12.0)),
        side: HandlePosition::Left,
    }];
    view.set_node_geometry(
        &store,
        n2,
        bounds,
        Some(&measured),
        MeasurementKind::Canonical,
    );
    view.refresh_routes(&store);
    assert_eq!(
        view.edge_route(edge).unwrap().endpoints.target.point,
        CanvasPoint::new(314.0, 66.0)
    );

    for (owner, expected_x) in [(new_owner, 640.0), (n2, 320.0)] {
        store
            .mutate(|graph| {
                graph.ports.get_mut(&p2).unwrap().node = owner;
                graph.edges.get_mut(&edge).unwrap().target = owner;
            })
            .unwrap();
        view.sync_graph(&store);
        view.refresh_routes(&store);
        assert_eq!(view.port_geometry(p2), None);
        assert_eq!(
            view.edge_route(edge).unwrap().endpoints.target.point,
            CanvasPoint::new(expected_x, 90.0)
        );
    }

    view.set_node_geometry(
        &store,
        n2,
        bounds,
        Some(&measured),
        MeasurementKind::Canonical,
    );
    store
        .mutate(|graph| {
            graph.ports.get_mut(&p2).unwrap().node = new_owner;
            graph.edges.get_mut(&edge).unwrap().target = new_owner;
            graph.nodes.get_mut(&n2).unwrap().sizing =
                NodeSizing::fixed_size(CanvasSize::new(240.0, 120.0));
        })
        .unwrap();
    let new_bounds = view.node_rect(&store, new_owner).unwrap();
    view.set_node_geometry(
        &store,
        new_owner,
        new_bounds,
        Some(&measured),
        MeasurementKind::Canonical,
    );
    view.sync_graph(&store);
    view.refresh_routes(&store);
    assert_eq!(view.port_geometry(p2).unwrap().node, new_owner);
    assert_eq!(
        view.edge_route(edge).unwrap().endpoints.target.point,
        CanvasPoint::new(634.0, 66.0)
    );
}

#[test]
fn auto_size_measured_before_sync_survives_explicit_size_reset() {
    let (mut store, n1, p1, _n2, _p2) = two_node_store();
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    store
        .apply_changes(&[GraphChange::ResizeNode {
            node: n1,
            sizing: NodeSizing::auto(),
        }])
        .unwrap();

    let bounds = CanvasRect::new(CanvasPoint::default(), CanvasSize::new(260.0, 160.0));
    assert!(view.set_node_geometry(
        &store,
        n1,
        bounds,
        Some(&[MeasuredPort {
            id: p1,
            rect_in_node: CanvasRect::new(
                CanvasPoint::new(254.0, 74.0),
                CanvasSize::new(12.0, 12.0)
            ),
            side: HandlePosition::Right,
        }]),
        MeasurementKind::Canonical
    ));
    view.sync_graph(&store);
    assert_eq!(view.node_size(n1), Some(bounds.size));
    assert_eq!(view.node_rect(&store, n1), Some(bounds));
    assert_eq!(
        view.port_geometry(p1).unwrap().anchor.point,
        CanvasPoint::new(266.0, 80.0)
    );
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
fn spatial_index_covers_extreme_finite_canvas_rectangles() {
    let mut index = HierarchicalSpatialIndex::default();
    let extreme = CanvasPoint::new(f32::MAX, -f32::MAX);
    let point_bounds = CanvasRect::new(extreme, CanvasSize::default());
    let wide_bounds = CanvasRect::new(
        CanvasPoint::new(-f32::MAX, 0.0),
        CanvasSize::new(f32::MAX, f32::MAX),
    );
    index.upsert(1, point_bounds);
    index.upsert(2, wide_bounds);

    assert!(index.contains(1));
    assert!(index.query_rect(point_bounds).contains(&1));
    assert!(index.contains(2));
    let far_corner = CanvasRect::new(CanvasPoint::new(0.0, f32::MAX), CanvasSize::default());
    assert!(index.query_rect(far_corner).contains(&2));
}

#[test]
fn selected_edge_knob_click_keeps_edge_and_drag_reconnects_or_disconnects() {
    for connect_on_click in [false, true] {
        let (mut store, _n1, p1, n2, p2) = two_node_store();
        let other_port = store
            .add_port(
                Port::with_data(n2, "other", PortDirection::In, SignalKind::Float)
                    .with_side(HandlePosition::Bottom),
            )
            .unwrap();
        let (edge, _) = store.connect_ports(p1, p2).unwrap();
        let policy = store.policy();
        let mut view = CanvasView::new();
        view.sync_graph(&store);
        view.selection.select_edge(edge, SelectionMode::Replace);
        let mut ctrl = CanvasController::new({
            let mut __cfg = InteractionConfig::default();
            __cfg.connect_on_click = connect_on_click;
            __cfg
        });
        let knob = ViewPoint::new(306.0, 90.0);
        let viewport = ViewSize::new(1000.0, 700.0);

        ctrl.begin_edge_reconnect(&store, &view, edge, EdgeEndpoint::Target, knob, &policy);
        assert!(ctrl.is_pointer_captured());
        let click = ctrl.on_pointer_up(&store, &mut view, knob, &policy, None);
        assert!(click.changes().is_empty());
        assert!(click.dropped_wire.is_none());
        assert!(click.needs_redraw && ctrl.is_idle());
        assert!(view.selection.edges.contains(&edge));
        assert_eq!(
            store.graph().edges[&edge].target_anchor,
            EdgeAnchor::Port(p2)
        );

        ctrl.begin_edge_reconnect(&store, &view, edge, EdgeEndpoint::Target, knob, &policy);
        let target = ViewPoint::new(420.0, 140.0);
        ctrl.on_pointer_move(&store, &mut view, target, viewport, &policy, None);
        assert_eq!(
            ctrl.connection_preview_target(),
            Some((ConnectionEndpoint::port(n2, other_port), true))
        );
        let drag = ctrl.on_pointer_up(&store, &mut view, target, &policy, None);
        assert_eq!(
            drag.changes(),
            [GraphChange::Reconnect {
                edge,
                endpoint: EdgeEndpoint::Target,
                node: n2,
                anchor: EdgeAnchor::Port(other_port),
            }]
        );
        store.apply_changes(drag.changes()).unwrap();
        assert_eq!(
            store.graph().edges[&edge].target_anchor,
            EdgeAnchor::Port(other_port)
        );

        view.sync_graph(&store);
        ctrl.begin_edge_reconnect(
            &store,
            &view,
            edge,
            EdgeEndpoint::Target,
            ViewPoint::new(420.0, 154.0),
            &policy,
        );
        let empty = ViewPoint::new(700.0, 400.0);
        ctrl.on_pointer_move(&store, &mut view, empty, viewport, &policy, None);
        let drop = ctrl.on_pointer_up(&store, &mut view, empty, &policy, None);
        assert_eq!(drop.changes(), [GraphChange::Disconnect(edge)]);
        assert!(drop.dropped_wire.is_none());
    }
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
        MeasurementKind::Canonical,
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
        MeasurementKind::Canonical,
    );

    let mut ctrl = CanvasController::new({
        let mut __cfg = InteractionConfig::default();
        __cfg.alignment_snap_px = Some(8.0);
        __cfg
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
    store.apply_changes(up_out.changes()).unwrap();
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
    let summary = store.apply_changes(conn_out.changes()).unwrap();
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
    store.apply_changes(del_out.changes()).unwrap();
    view.sync_graph(&store);
    assert!(store.graph().nodes.is_empty());
    assert!(view.selection.is_empty());

    let _ = Edge::<()>::between_ports(n1, p1, n2, p2);
}

#[test]
fn node_resize_handles_clamping_top_left_origin_and_single_undo() {
    let (mut store, n1, _p1, _n2, _p2) = two_node_store();
    store.set_policy(GraphPolicy::default().with_resizable(true));
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    let policy = store.policy();
    let vp_size = ViewSize::new(1000.0, 700.0);

    let mut ctrl = CanvasController::new({
        let mut __cfg = InteractionConfig::default();
        __cfg.min_node_size = CanvasSize::new(120.0, 64.0);
        __cfg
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
    assert_eq!(preview.size(), CanvasSize::new(160.0, 80.0));
    assert_eq!(preview.pos, CanvasPoint::new(40.0, 20.0));

    let up_out = ctrl.on_pointer_up(&store, &mut view, ViewPoint::new(40.0, 20.0), &policy, None);
    store.apply_changes(up_out.changes()).unwrap();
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
    assert_eq!(clamped.size(), CanvasSize::new(120.0, 64.0));
}

#[test]
fn subgraph_clipboard_copy_cascading_paste_and_single_undo() {
    let (mut store, n1, p1, n2, p2) = two_node_store();
    store.connect_ports(p1, p2).unwrap();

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
        Node::new("box", CanvasPoint::new(0.0, 0.0), ())
            .with_fixed_size(CanvasSize::new(200.0, 100.0)),
    );
    // Neighbor right edge sits at x = 320.0, bottom edge at y = 240.0
    let _neighbor = graph.add_node(
        Node::new("box", CanvasPoint::new(120.0, 140.0), ())
            .with_fixed_size(CanvasSize::new(200.0, 100.0)),
    );
    let store = GraphStore::new(graph).with_policy(GraphPolicy::default().with_resizable(true));
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    let policy = store.policy();
    let vp_size = ViewSize::new(1000.0, 700.0);

    let mut ctrl = CanvasController::new({
        let mut __cfg = InteractionConfig::default();
        __cfg.alignment_snap_px = Some(8.0);
        __cfg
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
    assert_eq!(resize.size(), CanvasSize::new(320.0, 240.0));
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
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    let policy = store.policy();
    let validator = |a, b, k| store.validate_custom_connection(a, b, k);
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
    store.connect_ports(n1_out, n2_in_ok).unwrap();
    view.sync_graph(&store);
    let validator = |a, b, k| store.validate_custom_connection(a, b, k);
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
    let mut ctrl = CanvasController::new({
        let mut __cfg = InteractionConfig::default();
        __cfg.alignment_snap_px = None;
        __cfg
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
    store.apply_changes(up.changes()).unwrap();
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
    store.apply_changes(up_alt.changes()).unwrap();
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
fn backdrop_click_uses_release_position_and_only_raises_selected_group() {
    let mut graph: Graph = Graph::new();
    let size = CanvasSize::new(100.0, 100.0);
    let left = graph.add_node(Node::container_frame(
        "left",
        CanvasRect::new(CanvasPoint::default(), size),
        (),
    ));
    let right = graph.add_node(Node::container_frame(
        "right",
        CanvasRect::new(CanvasPoint::new(100.0, 0.0), size),
        (),
    ));
    let store = GraphStore::new(graph);
    let policy = store.policy();
    let mut view = CanvasView::new();
    view.draw_order = vec![right, left];
    view.sync_graph(&store);
    view.selection.nodes.insert(right);
    let mut ctrl = CanvasController::default();

    for (selected, draw_order) in [(false, [right, left]), (true, [left, right])] {
        ctrl.on_canvas_pointer_down(
            &store,
            &mut view,
            ViewPoint::new(99.0, 50.0),
            CanvasPressAction::SelectOrMarquee,
            SelectionMode::Toggle,
            &policy,
        );
        let click = ctrl.on_pointer_up(
            &store,
            &mut view,
            ViewPoint::new(101.0, 50.0),
            &policy,
            None,
        );
        assert!(click.needs_redraw);
        assert!(!view.selection.nodes.contains(&left));
        assert_eq!(view.selection.nodes.contains(&right), selected);
        assert_eq!(view.draw_order, draw_order);
    }
}

#[test]
fn edge_bend_preview_starts_at_the_resolved_same_side_label() {
    let (mut store, _n1, p1, _n2, p2) = two_node_store();
    let (edge, _) = store.connect_ports(p1, p2).unwrap();
    let route = EdgeRoute::orthogonal().with_center(Some(CanvasPoint::new(600.0, 200.0)));
    store
        .mutate(|graph| {
            graph.ports.get_mut(&p2).unwrap().side = Some(HandlePosition::Right);
            graph.edges.get_mut(&edge).unwrap().route = route;
        })
        .unwrap();
    let policy = store.policy();
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    let mut ctrl = CanvasController::default();

    let pointer = ViewPoint::new(602.0, 72.0);
    ctrl.on_edge_bend_pointer_down(&store, &mut view, edge, pointer, &policy);
    let preview = ctrl.bending_edge().unwrap();
    assert_eq!(preview.handle_pos, CanvasPoint::new(600.0, 70.0));
    assert_eq!(preview.route, route);
    let click = ctrl.on_pointer_up(&store, &mut view, pointer, &policy, None);
    assert!(click.changes().is_empty());

    // Dragging the bend handle must also keep `handle_pos` pinned to the resolved
    // same-side midpoint instead of jumping to the raw cursor Y coordinate.
    ctrl.on_edge_bend_pointer_down(&store, &mut view, edge, pointer, &policy);
    ctrl.on_pointer_move(
        &store,
        &mut view,
        ViewPoint::new(620.0, 200.0),
        ViewSize::new(1000.0, 700.0),
        &policy,
        None,
    );
    let moved = ctrl.bending_edge().unwrap();
    assert_eq!(moved.handle_pos, CanvasPoint::new(620.0, 70.0));
    assert_eq!(moved.route.center(), Some(CanvasPoint::new(620.0, 200.0)));
    let committed = ctrl.on_pointer_up(
        &store,
        &mut view,
        ViewPoint::new(620.0, 200.0),
        &policy,
        None,
    );
    assert_eq!(committed.changes().len(), 1);
    store.apply_changes(committed.changes()).unwrap();
    assert_eq!(
        store.graph().edges[&edge].route.center(),
        Some(CanvasPoint::new(620.0, 200.0))
    );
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
    assert!(!EdgeRoute::bezier().supports_bend_handle());
    assert!(!EdgeRoute::Straight.supports_bend_handle());

    let mut store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    view.refresh_routes(&store);
    let policy = store.policy();
    let vp_size = ViewSize::new(1000.0, 700.0);

    let mut ctrl = CanvasController::new({
        let mut __cfg = InteractionConfig::default();
        __cfg.grid_snap = Some(CanvasSize::new(20.0, 20.0));
        __cfg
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
    store.apply_changes(up.changes()).unwrap();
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

#[test]
fn wave7_view_size_reset_dead_node_port_side_hidden_selection_and_spatial_desktop() {
    let (mut store, n1, p1, n2, p2) = two_node_store();
    let (edge_id, _) = store.connect_ports(p1, p2).unwrap();
    let mut view = CanvasView::new();
    view.sync_graph(&store);

    // 1. Explicit size -> measured_sizes -> ResizeNode(None) drops stale measured size!
    let explicit_bounds =
        CanvasRect::new(CanvasPoint::new(0.0, 0.0), CanvasSize::new(200.0, 100.0));
    let _ = view.set_node_geometry(
        &store,
        n1,
        explicit_bounds,
        Some(&[]),
        MeasurementKind::Canonical,
    );
    assert_eq!(view.node_size(n1), Some(CanvasSize::new(200.0, 100.0)));
    store
        .apply_changes(&[GraphChange::ResizeNode {
            node: n1,
            sizing: NodeSizing::auto(),
        }])
        .unwrap();
    view.sync_graph(&store);
    assert_eq!(
        view.node_size(n1),
        None,
        "resetting Node::size from Some to None must drop stale measured_sizes"
    );
    assert_eq!(
        view.node_rect(&store, n1).unwrap().size,
        view.default_node_size
    );

    // 2. set_node_geometry on a dead/unknown NodeId is ignored without polluting measured_sizes
    let ghost = NodeId::new();
    assert!(!view.set_node_geometry(
        &store,
        ghost,
        explicit_bounds,
        Some(&[]),
        MeasurementKind::Canonical
    ));
    assert_eq!(view.node_size(ghost), None);

    // 3. Changing Port::side invalidates stale port_geometry and refreshes anchor side
    let measured_port = MeasuredPort {
        id: p1,
        rect_in_node: CanvasRect::new(CanvasPoint::new(190.0, 44.0), CanvasSize::new(12.0, 12.0)),
        side: HandlePosition::Right,
    };
    view.set_node_geometry(
        &store,
        n1,
        CanvasRect::new(CanvasPoint::new(0.0, 0.0), view.default_node_size),
        Some(&[measured_port]),
        MeasurementKind::Canonical,
    );
    assert_eq!(
        view.port_anchor(&store, p1).unwrap().position,
        HandlePosition::Right
    );
    store
        .mutate(|g| {
            g.ports.get_mut(&p1).unwrap().side = Some(HandlePosition::Bottom);
        })
        .unwrap();
    view.sync_graph(&store);
    assert_eq!(view.port_geometry(p1), None);
    assert_eq!(
        view.port_anchor(&store, p1).unwrap().position,
        HandlePosition::Bottom
    );

    // 4. Hiding a selected node prunes both that node and its effectively-hidden edge from selection
    view.selection.nodes.insert(n1);
    view.selection.nodes.insert(n2);
    view.selection.edges.insert(edge_id);
    store
        .mutate(|g| {
            g.nodes.get_mut(&n1).unwrap().hidden = true;
        })
        .unwrap();
    view.sync_graph(&store);
    assert!(!view.selection.nodes.contains(&n1));
    assert!(view.selection.nodes.contains(&n2));
    assert!(
        !view.selection.edges.contains(&edge_id),
        "effectively hidden edge must be pruned from selection"
    );

    // 5. DuplicateNode and DuplicatePort are rejected cleanly
    let dup_node = Node::new(
        "dup",
        CanvasPoint::default(),
        MathNode {
            factor: 1.0,
            label: "Dup".into(),
        },
    )
    .with_id(n2);
    assert!(matches!(
        store.add_node_with_ports(dup_node, []),
        Err(StoreError::DuplicateNode(id)) if id == n2
    ));
    let mut dup_port = Port::with_data(n2, "fresh_key", PortDirection::Out, SignalKind::Float);
    dup_port.id = p2;
    assert!(matches!(
        store.add_port(dup_port),
        Err(StoreError::DuplicatePort(id)) if id == p2
    ));

    // 6. Desktop 2560x1440 at 0.5x zoom (5120x2880 canvas rect) stays spatially selective (no O(N) fallback)
    let mut index = jellyflow::HierarchicalSpatialIndex::default();
    let local_id = NodeId::new();
    let far_id = NodeId::new();
    index.upsert(
        local_id,
        CanvasRect::new(
            CanvasPoint::new(500.0, 500.0),
            CanvasSize::new(220.0, 120.0),
        ),
    );
    index.upsert(
        far_id,
        CanvasRect::new(
            CanvasPoint::new(25_000.0, 25_000.0),
            CanvasSize::new(220.0, 120.0),
        ),
    );
    let desktop_half_zoom =
        CanvasRect::new(CanvasPoint::new(0.0, 0.0), CanvasSize::new(5120.0, 2880.0));
    let hits = index.query_rect(desktop_half_zoom);
    assert!(hits.contains(&local_id));
    assert!(
        !hits.contains(&far_id),
        "desktop 2560x1440 @ 0.5x zoom must not collapse spatial query into O(N) full-level dump"
    );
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
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    let policy = store.policy();
    let vp_size = ViewSize::new(1000.0, 700.0);
    let mut ctrl = CanvasController::new({
        let mut __cfg = InteractionConfig::default();
        __cfg.alignment_snap_px = None;
        __cfg.nudge_step_canvas = 10.0;
        __cfg
    });

    // 1. Live drag preview & commit of outer_group transitively carries inner_group, n1, n2 AND translates bent edge center!
    ctrl.on_node_pointer_down(
        &store,
        &mut view,
        outer_group,
        ViewPoint::new(10.0, 10.0),
        SelectionMode::Replace,
        &policy,
    );
    ctrl.on_pointer_move(
        &store,
        &mut view,
        ViewPoint::new(60.0, 40.0),
        vp_size,
        &policy,
        None,
    );
    let pres = ctrl.presentation(&store, &view);
    assert!(pres.dragging_nodes.contains(&outer_group));
    assert!(pres.dragging_nodes.contains(&inner_group));
    assert!(pres.dragging_nodes.contains(&n1));
    assert!(pres.dragging_nodes.contains(&n2));
    let facts = jellyflow::GraphSource::edge(&store, edge_id).unwrap();
    let live = view
        .resolve_edge_if_moved(&store, &facts, &pres.dragging_nodes, pres.drag_delta)
        .expect("live shifted route");
    assert!(
        (live.path.label.point.x - (bent_center.x + 50.0)).abs() < 1.0,
        "live preview must translate bent center"
    );

    let up = ctrl.on_pointer_up(&store, &mut view, ViewPoint::new(60.0, 40.0), &policy, None);
    store.apply_changes(up.changes()).unwrap();
    view.sync_graph(&store);
    assert_eq!(
        store.graph().nodes[&n1].pos,
        CanvasPoint::new(90.0, 110.0),
        "transitive nested group drag must carry leaf nodes"
    );
    assert_eq!(
        store.graph().edges[&edge_id].route.center(),
        Some(CanvasPoint::new(350.0, 220.0)),
        "dragging both endpoints must translate EdgeRoute::center"
    );

    // 2. Keyboard Nudge on outer_group also carries members and translates bent edge center
    let nudge_out = ctrl.on_key(
        &store,
        &mut view,
        CanvasKeyAction::Nudge {
            dx: 1,
            dy: 0,
            fast: false,
        },
        &policy,
    );
    store.apply_changes(nudge_out.changes()).unwrap();
    view.sync_graph(&store);
    assert_eq!(store.graph().nodes[&n1].pos, CanvasPoint::new(100.0, 110.0));
    assert_eq!(
        store.graph().edges[&edge_id].route.center(),
        Some(CanvasPoint::new(360.0, 220.0))
    );

    // 3. Subgraph copy + paste translates bent edge center by paste offset
    assert!(store.copy_to_clipboard([n1, n2]));
    let (_, pasted_edges) = store
        .paste_from_clipboard(CanvasPoint::new(40.0, 25.0))
        .unwrap();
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
    let store = GraphStore::new(graph).with_policy(policy);
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    let vp_size = ViewSize::new(1000.0, 700.0);

    // 1. Loose + !allow_cycles + EdgeEndpoint::Source reconnect checks direction (new_source -> anchor_target)
    let mut ctrl = CanvasController::default();
    ctrl.begin_edge_reconnect(
        &store,
        &view,
        e_ab,
        EdgeEndpoint::Source,
        ViewPoint::new(140.0, 30.0),
        &policy,
    );
    ctrl.on_pointer_move(
        &store,
        &mut view,
        ViewPoint::new(480.0, 30.0),
        vp_size,
        &policy,
        None,
    );
    let preview = ctrl.presentation(&store, &view).connection_preview.unwrap();
    assert_eq!(preview.target_port, Some(pc));
    assert_eq!(
        preview.rejection,
        Some(ConnectionRejection::CycleDetected),
        "reconnecting Source of A->B onto C creates C->B->C cycle and must be rejected"
    );
    ctrl.cancel();

    ctrl.begin_edge_reconnect(
        &store,
        &view,
        e_bc,
        EdgeEndpoint::Source,
        ViewPoint::new(380.0, 30.0),
        &policy,
    );
    let recorder = std::cell::Cell::new(None);
    let record_validator = |from: ConnectionEndpoint, to: ConnectionEndpoint, _k: EdgeKind| {
        recorder.set(Some((
            from.anchor.port_id().unwrap(),
            to.anchor.port_id().unwrap(),
        )));
        Ok(())
    };
    assert_eq!(
        ctrl.port_compatibility(&store, pa, &policy, Some(&record_validator)),
        Some(true),
        "reconnecting Source of B->C onto A yields acyclic A->C"
    );
    let seen_pair = recorder.get();
    assert_eq!(
        seen_pair,
        Some((pa, pc)),
        "validator must receive (new_source, anchor_target) in Loose Source reconnect"
    );
    ctrl.cancel();

    // 2. connect_on_click: false (Blueprint mode) zero-drag click cancels cleanly without disconnecting or firing WireDrop
    let mut bp_ctrl = CanvasController::new({
        let mut __cfg = InteractionConfig::default();
        __cfg.connect_on_click = false;
        __cfg
    });
    bp_ctrl.on_port_pointer_down(
        &store,
        &mut view,
        pb_in,
        ViewPoint::new(240.0, 30.0),
        &policy,
        None,
    );
    let click_up = bp_ctrl.on_pointer_up(
        &store,
        &mut view,
        ViewPoint::new(240.0, 30.0),
        &policy,
        None,
    );
    assert!(
        click_up.changes().is_empty(),
        "zero-drag click must not disconnect edge"
    );
    assert!(
        click_up.dropped_wire.is_none(),
        "zero-drag click must not emit WireDrop"
    );
    assert!(bp_ctrl.is_idle());

    // 3. Auto-panning via on_tick near right viewport edge shifts pan left
    ctrl.on_node_pointer_down(
        &store,
        &mut view,
        a,
        ViewPoint::new(40.0, 20.0),
        SelectionMode::Replace,
        &policy,
    );
    let move_out = ctrl.on_pointer_move(
        &store,
        &mut view,
        ViewPoint::new(995.0, 350.0),
        vp_size,
        &policy,
        None,
    );
    assert!(move_out.needs_tick);
    let pan_before = view.viewport.pan.x;
    let tick_out = ctrl.on_tick(&store, &mut view, 0.05, vp_size, &policy, None);
    assert!(tick_out.needs_redraw);
    assert!(view.viewport.pan.x < pan_before);
    // Invalid dt_secs is a clean no-op
    let bad_tick = ctrl.on_tick(&store, &mut view, f32::NAN, vp_size, &policy, None);
    assert!(!bad_tick.needs_redraw);
}

#[cfg(feature = "json")]
#[test]
fn wave7_json_roundtrip_and_invalid_route_validation() {
    let mut graph: Graph = Graph::new();
    let g_id = graph.add_node(Node::container_frame(
        "group",
        CanvasRect::new(CanvasPoint::new(10.0, 20.0), CanvasSize::new(400.0, 220.0)),
        (),
    ));
    let n1 = graph.add_node(Node::new("a", CanvasPoint::new(30.0, 60.0), ()));
    let n2 = graph.add_node(Node::new("b", CanvasPoint::new(260.0, 60.0), ()));
    let p1 = graph.add_port(Port::new(n1, "out", PortDirection::Out));
    let p2 = graph.add_port(Port::new(n2, "in", PortDirection::In));
    let eid = graph.add_edge(
        Edge::between_ports(n1, p1, n2, p2)
            .with_route(EdgeRoute::smooth_step().with_center(Some(CanvasPoint::new(150.0, 90.0)))),
    );

    let store = GraphStore::new(graph);
    let json = store.to_json_pretty().expect("serialize json");
    let loaded: GraphStore = GraphStore::from_json(&json).expect("deserialize json");
    assert_eq!(loaded.graph().nodes.len(), 3);
    assert!(loaded.graph().nodes[&g_id].is_container);
    assert_eq!(loaded.graph().nodes[&g_id].z_index, -1);
    assert_eq!(
        loaded.graph().edges[&eid].route.center(),
        Some(CanvasPoint::new(150.0, 90.0))
    );

    // Negative CanvasRect dimensions fail is_finite()
    assert!(!CanvasRect::new(CanvasPoint::default(), CanvasSize::new(-10.0, 20.0)).is_finite());

    // Non-finite EdgeRoute::center fails Graph::validate
    let mut bad_graph = loaded.graph().clone();
    bad_graph.edges.get_mut(&eid).unwrap().route =
        EdgeRoute::smooth_step().with_center(Some(CanvasPoint::new(f32::NAN, 0.0)));
    let errs = bad_graph.validate().unwrap_err();
    assert!(
        errs.iter().any(
            |e| matches!(e, jellyflow::GraphValidationError::InvalidEdgeRoute(id) if *id == eid)
        )
    );
}

#[test]
fn measured_port_hit_size_drives_ports_near_and_connection_hysteresis() {
    let (store, _n1, p1, n2, p2) = two_node_store();
    let policy = store.policy();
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
    let mut ctrl = CanvasController::new({
        let mut __cfg = InteractionConfig::default();
        __cfg.connection_acquire_radius_px = 4.0;
        __cfg.connection_release_radius_px = 8.0;
        __cfg
    });
    let p1_center = view.port_anchor(&store, p1).unwrap().point;
    ctrl.on_port_pointer_down(
        &store,
        &mut view,
        p1,
        ViewPoint::new(p1_center.x, p1_center.y),
        &policy,
        None,
    );
    // 12px from anchor (> acquire 4px, > release 8px) yet inside 28px box -> acquires p2.
    ctrl.on_pointer_move(
        &store,
        &mut view,
        ViewPoint::new(p2_center.x - 12.0, p2_center.y),
        ViewSize::new(1000.0, 700.0),
        &policy,
        None,
    );
    assert_eq!(
        ctrl.connection_preview_target(),
        Some((ConnectionEndpoint::port(n2, p2), true))
    );

    // 13px from anchor (still inside 28px box, outside release 8px) -> retains p2 via hysteresis.
    ctrl.on_pointer_move(
        &store,
        &mut view,
        ViewPoint::new(p2_center.x - 13.0, p2_center.y),
        ViewSize::new(1000.0, 700.0),
        &policy,
        None,
    );
    assert_eq!(
        ctrl.connection_preview_target(),
        Some((ConnectionEndpoint::port(n2, p2), true))
    );

    // 16px from anchor (outside both 28px box and release 8px) -> releases p2.
    ctrl.on_pointer_move(
        &store,
        &mut view,
        ViewPoint::new(p2_center.x - 16.0, p2_center.y),
        ViewSize::new(1000.0, 700.0),
        &policy,
        None,
    );
    assert_eq!(ctrl.connection_preview_target(), None);
}

#[test]
fn nan_snap_tolerance_never_produces_spurious_snap() {
    let (store, n1, _p1, _n2, _p2) = two_node_store();
    let policy = store.policy();
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    let mut ctrl = CanvasController::new({
        let mut __cfg = InteractionConfig::default();
        __cfg.alignment_snap_px = Some(f32::NAN);
        __cfg
    });
    ctrl.on_node_pointer_down(
        &store,
        &mut view,
        n1,
        ViewPoint::new(40.0, 40.0),
        SelectionMode::Replace,
        &policy,
    );
    // Drag n1 by (0, +38) so its top edge is 2px from n2's top edge (y=40).
    ctrl.on_pointer_move(
        &store,
        &mut view,
        ViewPoint::new(40.0, 78.0),
        ViewSize::new(1000.0, 700.0),
        &policy,
        None,
    );
    assert!(ctrl.presentation(&store, &view).alignment_guides.is_empty());
    let up = ctrl.on_pointer_up(&store, &mut view, ViewPoint::new(40.0, 78.0), &policy, None);
    assert_eq!(
        up.changes(),
        vec![GraphChange::MoveNodes(vec![(
            n1,
            CanvasPoint::new(0.0, 38.0)
        )])]
    );
}

fn scene_graph() -> (
    GraphStore,
    NodeId,
    NodeId,
    NodeId,
    PortId,
    jellyflow::EdgeId,
) {
    let mut graph = Graph::new();
    let group = graph.add_node(Node::container_frame(
        "group",
        CanvasRect::new(CanvasPoint::default(), CanvasSize::new(620.0, 300.0)),
        (),
    ));
    let start = graph.add_node(
        Node::new("source", CanvasPoint::new(40.0, 50.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 80.0))
            .with_resizable(true),
    );
    let end = graph.add_node(
        Node::new("target", CanvasPoint::new(400.0, 50.0), ())
            .with_fixed_size(CanvasSize::new(120.0, 80.0)),
    );
    let from = graph.add_port(Port::new(start, "out", PortDirection::Out));
    let to = graph.add_port(Port::new(end, "in", PortDirection::In));
    let edge = graph.add_edge(
        Edge::between_ports(start, from, end, to)
            .with_label("condition")
            .with_route(EdgeRoute::smooth_step()),
    );
    (GraphStore::new(graph), group, start, end, to, edge)
}

#[test]
fn scene_picking_follows_all_five_paint_layers() {
    use jellyflow::CanvasHitTarget;

    let (store, group, start, end, to, edge) = scene_graph();
    let mut graph = store.graph().clone();
    let foreground = graph.add_node(
        Node::new("cover", CanvasPoint::new(210.0, 65.0), ())
            .with_fixed_size(CanvasSize::new(50.0, 50.0)),
    );
    let store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    let bounds = view.node_rect(&store, end).unwrap();
    view.set_node_geometry(
        &store,
        end,
        bounds,
        Some(&[MeasuredPort {
            id: to,
            rect_in_node: CanvasRect::new(
                CanvasPoint::new(12.0, 28.0),
                CanvasSize::new(12.0, 24.0),
            ),
            side: HandlePosition::Left,
        }]),
        MeasurementKind::Canonical,
    );
    let inside_handle = ViewPoint::new(422.0, 85.0);
    assert_eq!(view.pick_port(&store, inside_handle, 1.0, |_| true), None);
    assert_eq!(
        view.pick_layer(&store, inside_handle, 1.0, 8.0),
        CanvasHitTarget::ForegroundNode(end),
    );
    view.set_min_measured_port_hit_size(Some(0.0));
    for (point, expected) in [
        (inside_handle, CanvasHitTarget::Port(to)),
        (
            ViewPoint::new(220.0, 90.0),
            CanvasHitTarget::ForegroundNode(foreground),
        ),
        (ViewPoint::new(300.0, 90.0), CanvasHitTarget::Edge(edge)),
        (
            ViewPoint::new(70.0, 180.0),
            CanvasHitTarget::BackdropNode(group),
        ),
        (ViewPoint::new(700.0, 200.0), CanvasHitTarget::Background),
    ] {
        assert_eq!(view.pick_layer(&store, point, 1.0, 8.0), expected);
    }
    assert_eq!(
        view.pick_layer_with_port_filter(&store, ViewPoint::new(422.0, 85.0), 1.0, 8.0, |_| false),
        CanvasHitTarget::ForegroundNode(end),
    );
    assert_eq!(
        view.pick_node(&store, ViewPoint::new(70.0, 90.0)),
        Some(start)
    );
    let mut controller = CanvasController::default();
    controller.on_pointer_move(
        &store,
        &mut view,
        ViewPoint::new(220.0, 90.0),
        ViewSize::new(800.0, 600.0),
        &store.policy(),
        None,
    );
    assert_eq!(controller.hovered_edge(), None);
    controller.on_pointer_move(
        &store,
        &mut view,
        ViewPoint::new(300.0, 90.0),
        ViewSize::new(800.0, 600.0),
        &store.policy(),
        None,
    );
    assert_eq!(controller.hovered_edge(), Some(edge));
}

#[test]
fn idle_hover_refreshes_dirty_routes_and_reuses_the_cache() {
    let (store, _, _, end, to, edge) = scene_graph();
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    view.refresh_routes(&store);
    let old_target = view.edge_route(edge).unwrap().endpoints.target;
    let bounds = view.node_rect(&store, end).unwrap();
    view.set_node_geometry(
        &store,
        end,
        bounds,
        Some(&[MeasuredPort {
            id: to,
            rect_in_node: CanvasRect::new(CanvasPoint::new(0.0, 62.0), CanvasSize::new(12.0, 12.0)),
            side: HandlePosition::Left,
        }]),
        MeasurementKind::Canonical,
    );
    let target = view.port_anchor(&store, to).unwrap();
    assert_ne!(target, old_target);
    let mut controller = CanvasController::default();
    let size = ViewSize::new(800.0, 600.0);
    let policy = store.policy();
    for pos in [ViewPoint::new(730.0, 450.0), ViewPoint::new(735.0, 450.0)] {
        controller.on_pointer_move(&store, &mut view, pos, size, &policy, None);
        assert_eq!(view.edge_route(edge).unwrap().endpoints.target, target);
    }
}

#[test]
fn deleted_hover_targets_are_absent_from_presentation() {
    let (mut store, _, _, _, port, edge) = scene_graph();
    let policy = store.policy();
    let size = ViewSize::new(800.0, 600.0);
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    let mut controller = CanvasController::default();
    controller.on_pointer_move(
        &store,
        &mut view,
        ViewPoint::new(300.0, 90.0),
        size,
        &policy,
        None,
    );
    assert_eq!(
        controller.presentation(&store, &view).hovered_edge,
        Some(edge)
    );
    store.disconnect(edge).unwrap();
    assert_eq!(controller.presentation(&store, &view).hovered_edge, None);
    controller.prune_hover(&store, &view);
    assert!(store.undo());
    assert_eq!(controller.presentation(&store, &view).hovered_edge, None);
    view.sync_graph(&store);
    let port_pos = view
        .viewport
        .screen_point_for_canvas(view.port_anchor(&store, port).unwrap().point)
        .unwrap();
    controller.on_pointer_move(&store, &mut view, port_pos, size, &policy, None);
    assert_eq!(
        controller.presentation(&store, &view).hovered_port,
        Some(port)
    );
    store.remove_port(port).unwrap();
    assert_eq!(controller.presentation(&store, &view).hovered_port, None);
    controller.prune_hover(&store, &view);
    assert!(store.undo());
    assert_eq!(controller.presentation(&store, &view).hovered_port, None);
}

#[test]
fn layout_plan_mounts_measure_only_and_projects_drag_resize_and_knobs() {
    use jellyflow::{InteractionPresentation, NodeLayer, NodeResizePreview, RenderLayoutOptions};

    let (store, group, start, end, _, edge) = scene_graph();
    let mut graph = store.graph().clone();
    let far = graph.add_node(Node::new("auto", CanvasPoint::new(3000.0, 0.0), ()));
    graph.add_node(
        Node::new("explicit", CanvasPoint::new(3600.0, 0.0), ())
            .with_fixed_size(CanvasSize::new(120.0, 80.0)),
    );
    let store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    view.selection.nodes.insert(start);
    view.selection.edges.insert(edge);
    let options = {
        let mut __cfg = RenderLayoutOptions::default();
        __cfg.viewport_size = ViewSize::new(800.0, 600.0);
        __cfg.include_unmeasured_offscreen = true;
        __cfg
    };
    let mut presentation = InteractionPresentation::default();
    let plan = view.build_render_layout_plan(&store, &presentation, &store.policy(), options);
    assert_eq!(plan.backdrop_nodes[0].id, group);
    assert_eq!(plan.foreground_nodes.len(), 2);
    assert_eq!(
        (
            plan.measure_only_nodes[0].layer,
            plan.measure_only_nodes[0].id
        ),
        (NodeLayer::MeasureOnly, far)
    );
    assert_eq!(plan.measure_only_nodes.len(), 1);
    assert_eq!(plan.resize_handles.len(), 8);
    assert_eq!(plan.edge_labels[0].edge, edge);
    assert!(plan.edge_labels[0].has_bend_handle);
    assert_eq!(
        plan.reconnect_knobs[0].screen_pos,
        ViewPoint::new(154.0, 90.0)
    );
    assert_eq!(
        plan.reconnect_knobs[1].screen_pos,
        ViewPoint::new(386.0, 90.0)
    );

    presentation.dragging_nodes.insert(start);
    presentation.drag_delta = CanvasPoint::new(20.0, 25.0);
    let pos = CanvasPoint::new(410.0, 60.0);
    let size = CanvasSize::new(160.0, 100.0);
    presentation.resizing_node = Some(NodeResizePreview {
        node: end,
        rect: CanvasRect::new(pos, size),
        pos,
        sizing: NodeSizing::fixed_size(size),
    });
    let moved = view.build_render_layout_plan(&store, &presentation, &store.policy(), {
        let mut __cfg = RenderLayoutOptions::default();
        __cfg.min_resize_handle_extent_px = 110.0;
        __cfg
    });
    let dragging = moved
        .foreground_nodes
        .iter()
        .find(|item| item.id == start)
        .unwrap();
    assert_eq!(dragging.pos, CanvasPoint::new(60.0, 75.0));
    assert_eq!(dragging.canonical_pos, CanvasPoint::new(40.0, 50.0));
    let resized = moved
        .foreground_nodes
        .iter()
        .find(|item| item.id == end)
        .unwrap();
    assert_eq!(resized.canonical_pos, pos);
    assert_eq!(resized.known_size, size);
    assert_eq!(resized.explicit_size, Some(size));
    assert!(moved.resize_handles.is_empty());

    let overview = view.build_render_layout_plan(&store, &presentation, &store.policy(), {
        let mut __cfg = RenderLayoutOptions::default();
        __cfg.include_unmeasured_offscreen = false;
        __cfg.overview_zoom_threshold = Some(1.1);
        __cfg
    });
    assert!(overview.overview_mode);
    assert!(overview.resize_handles.is_empty());
    assert!(overview.measure_only_nodes.is_empty());
}

#[test]
fn paint_plan_uses_post_measurement_cached_paths_and_hides_reconnects() {
    use jellyflow::{EdgePathRef, InteractionPresentation};

    let (store, _, start, end, target, edge) = scene_graph();
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    let size = ViewSize::new(800.0, 600.0);
    let mut presentation = InteractionPresentation::default();
    view.refresh_routes(&store);
    let old_label = view.edge_route(edge).unwrap().path.label.point;
    view.set_node_geometry(
        &store,
        end,
        view.node_rect(&store, end).unwrap(),
        Some(&[MeasuredPort {
            id: target,
            rect_in_node: CanvasRect::new(
                CanvasPoint::new(12.0, 28.0),
                CanvasSize::new(12.0, 24.0),
            ),
            side: HandlePosition::Left,
        }]),
        MeasurementKind::Canonical,
    );
    let plan = view.build_edge_paint_plan(&store, size, &presentation);
    let item = &plan.resting_edges[0];
    assert_eq!(item.path, EdgePathRef::Cached(edge));
    assert_eq!(item.target_marker_backoff_px, 13.5);
    let path = item.path.path(&view).unwrap();
    assert!(std::ptr::eq(path, &view.edge_route(edge).unwrap().path));
    assert_ne!(path.label.point, old_label);
    assert!(plan.elevated_edges.is_empty());

    presentation.hovered_edge = Some(edge);
    presentation.dragging_nodes.insert(start);
    presentation.drag_delta = CanvasPoint::new(10.0, 30.0);
    let elevated = view.build_edge_paint_plan(&store, size, &presentation);
    assert!(elevated.resting_edges.is_empty());
    assert!(elevated.elevated_edges[0].hovered);
    assert_eq!(elevated.elevated_edges[0].target_marker_backoff_px, 0.0);
    assert!(matches!(
        elevated.elevated_edges[0].path,
        EdgePathRef::Dynamic(_)
    ));

    let mut controller = CanvasController::default();
    let mouse = ViewPoint::new(140.0, 90.0);
    controller.begin_edge_reconnect(
        &store,
        &view,
        edge,
        EdgeEndpoint::Source,
        mouse,
        &store.policy(),
    );
    let reconnecting = controller.presentation(&store, &view);
    assert_eq!(
        reconnecting.connection_preview.as_ref().unwrap().from_port,
        Some(target)
    );
    let hidden = view.build_edge_paint_plan(&store, size, &reconnecting);
    assert!(hidden.resting_edges.is_empty() && hidden.elevated_edges.is_empty());
}

#[test]
fn minimap_round_trip_and_frozen_drag_use_the_same_projection() {
    use jellyflow::{InteractionPresentation, MiniMapProjection, build_minimap_scene};

    let (store, group, start, _, _, _) = scene_graph();
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    let size = ViewSize::new(800.0, 600.0);
    let panel = ViewRect::new(ViewPoint::new(500.0, 400.0), ViewSize::new(200.0, 130.0));
    let mut presentation = InteractionPresentation::default();
    presentation.dragging_nodes.insert(start);
    presentation.drag_delta = CanvasPoint::new(40.0, 30.0);
    let world = MiniMapProjection::world_bounds(&store, &view, &presentation, size).unwrap();
    let projection = MiniMapProjection::build(world, panel, 10.0).unwrap();
    let scene = build_minimap_scene(
        &store,
        &view,
        &presentation,
        size,
        projection,
        jellyflow::MiniMapOptions::with_edges(true),
    );
    assert_eq!(scene.containers[0].node, group);
    assert_eq!(scene.nodes.len(), 2);
    assert_eq!(
        scene.edges[0].0,
        projection.canvas_to_minimap(CanvasPoint::new(130.0, 120.0))
    );
    let target = CanvasPoint::new(620.0, 380.0);
    let cursor = projection.canvas_to_minimap(target);
    assert!(target.distance_to(projection.minimap_to_canvas(cursor)) < 1e-3);
    let pan = projection.viewport_pan_for_center(target, view.viewport, size);
    assert_eq!(pan, CanvasPoint::new(-220.0, -80.0));
    view.viewport.pan = pan;
    assert_eq!(
        view.viewport.screen_point_for_canvas(target),
        Some(ViewPoint::new(400.0, 300.0)),
    );
    let moved = build_minimap_scene(
        &store,
        &view,
        &presentation,
        size,
        projection,
        jellyflow::MiniMapOptions::with_edges(false),
    );
    assert_ne!(moved.viewport_rect, scene.viewport_rect);
    assert_eq!(moved.nodes, scene.nodes);
    assert!(moved.edges.is_empty());
    assert!(target.distance_to(projection.minimap_to_canvas(cursor)) < 1e-3);
}

#[test]
fn malformed_nodes_do_not_hide_valid_content_bounds_or_minimap() {
    use jellyflow::{InteractionPresentation, MiniMapProjection, build_minimap_scene};

    let mut graph = Graph::<(), (), ()>::new();
    let ids = [
        (CanvasPoint::new(f32::NAN, 0.0), CanvasSize::new(80.0, 80.0)),
        (
            CanvasPoint::new(-900.0, 800.0),
            CanvasSize::new(-10.0, 20.0),
        ),
        (CanvasPoint::new(20.0, 40.0), CanvasSize::new(60.0, 100.0)),
        (CanvasPoint::new(300.0, 200.0), CanvasSize::new(0.0, 0.0)),
    ];
    let ids = std::array::from_fn::<_, 4, _>(|index| {
        let (pos, size) = ids[index];
        let mut node = Node::new("external", pos, ()).with_fixed_size(size);
        node.id = NodeId::from_u128(index as u128 + 1);
        graph.add_node(node)
    });
    let mut view = CanvasView::new();
    view.sync_graph(&graph);
    view.selection.nodes.extend(ids);
    let expected = CanvasRect::new(CanvasPoint::new(20.0, 40.0), CanvasSize::new(280.0, 160.0));
    assert_eq!(view.bounds_for_nodes(&graph, &ids), Some(expected));
    assert_eq!(view.content_bounds(&graph, false), Some(expected));
    assert_eq!(view.content_bounds(&graph, true), Some(expected));
    assert_eq!(view.bounds_for_nodes(&graph, &ids[..2]), None);

    let size = ViewSize::new(100.0, 100.0);
    let presentation = InteractionPresentation::default();
    let visible = CanvasRect::new(CanvasPoint::default(), CanvasSize::new(100.0, 100.0));
    let world = MiniMapProjection::world_bounds(&graph, &view, &presentation, size).unwrap();
    assert_eq!(Some(world), expected.union(visible).unwrap().expand(60.0));
    let panel = ViewRect::new(ViewPoint::new(1.0, 2.0), ViewSize::new(160.0, 110.0));
    let projection = MiniMapProjection::build(world, panel, 8.0).unwrap();
    let scene = build_minimap_scene(
        &graph,
        &view,
        &presentation,
        size,
        projection,
        jellyflow::MiniMapOptions::with_edges(false),
    );
    assert_eq!(
        scene.nodes.iter().map(|item| item.node).collect::<Vec<_>>(),
        ids[2..]
    );
}

#[test]
fn minimap_world_projection_stays_inside_tiny_panels() {
    use jellyflow::MiniMapProjection;

    let world = CanvasRect::new(CanvasPoint::default(), CanvasSize::new(100.0, 100.0));
    for size in [ViewSize::new(4.0, 7.0), ViewSize::new(1.0, 3.0)] {
        let origin = ViewPoint::new(20.0, 30.0);
        let panel = ViewRect::new(origin, size);
        let projection = MiniMapProjection::build(world, panel, 8.0).unwrap();
        let projected = projection.canvas_rect_to_minimap(world);
        assert!(projected.origin.x >= origin.x && projected.origin.y >= origin.y);
        assert!(projected.origin.x + projected.size.width <= origin.x + size.width);
        assert!(projected.origin.y + projected.size.height <= origin.y + size.height);

        // Invalid or extreme zoom / non-finite center falls back cleanly to finite pan.
        let zero_vp = ViewportTransform {
            pan: CanvasPoint::new(12.0, -8.0),
            zoom: 0.0,
        };
        assert_eq!(
            projection.viewport_pan_for_center(CanvasPoint::new(50.0, 50.0), zero_vp, size),
            zero_vp.pan
        );
        let huge_vp = ViewportTransform::new(CanvasPoint::new(1.0, 2.0), f32::MAX * 0.75).unwrap();
        let huge_pan = projection.viewport_pan_for_center(
            CanvasPoint::new(50.0, 50.0),
            huge_vp,
            ViewSize::new(800.0, 600.0),
        );
        assert!(huge_pan.is_finite());
        assert!((huge_pan.x + 50.0).abs() < 1e-3);
        assert!((huge_pan.y + 50.0).abs() < 1e-3);
    }

    // Negative finite `min_resize_handle_extent_px` clamps to 0.0 (matching sibling options).
    let (store, _, node, _, _, _) = scene_graph();
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    view.selection.select_node(node, SelectionMode::Replace);
    let pres = CanvasController::default().presentation(&store, &view);
    let plan = view.build_render_layout_plan(&store, &pres, &store.policy(), {
        let mut __cfg = jellyflow::RenderLayoutOptions::default();
        __cfg.viewport_size = ViewSize::new(800.0, 600.0);
        __cfg.min_resize_handle_extent_px = -10.0;
        __cfg
    });
    assert_eq!(plan.resize_handles.len(), 8);
}

#[test]
fn input_session_preserves_chords_and_distinguishes_blueprint_pan_from_menu() {
    use jellyflow::{
        CanvasHitTarget, CanvasInputSession, InputPreset, ModifiersState, PointerButton,
        PointerCaptureEffect,
    };

    let (store, _, node, _, port, _) = scene_graph();
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    let mut session = CanvasInputSession::default();
    let policy = store.policy();
    let mods = ModifiersState::default();
    let size = ViewSize::new(800.0, 600.0);
    let point = ViewPoint::new(600.0, 400.0);
    session.set_preset(InputPreset::Blueprint);
    session.set_context_menu_enabled(true);
    session.set_interaction_config(InteractionConfig::default());
    assert!(!session.controller().config.connect_on_click);
    assert_eq!(
        session
            .on_node_drag_down(&store, &mut view, node, point, mods, &policy)
            .capture,
        PointerCaptureEffect::Capture(PointerButton::Left)
    );
    assert_eq!(
        session
            .on_canvas_pointer_down(
                &store,
                &mut view,
                PointerButton::Right,
                point,
                mods,
                &policy
            )
            .capture,
        PointerCaptureEffect::NoChange
    );
    session.on_pointer_up(
        &store,
        &mut view,
        Some(PointerButton::Right),
        point,
        &policy,
        None,
    );
    assert_eq!(session.captured_button(), Some(PointerButton::Left));
    session.on_pointer_up(
        &store,
        &mut view,
        Some(PointerButton::Left),
        point,
        &policy,
        None,
    );
    assert!(session.controller().is_idle());

    session.on_canvas_pointer_down(
        &store,
        &mut view,
        PointerButton::Right,
        point,
        mods,
        &policy,
    );
    assert!(session.has_pending_right_click());
    session.on_node_select_down(&store, &mut view, node, mods, &policy);
    session.on_pointer_up(
        &store,
        &mut view,
        Some(PointerButton::Left),
        point,
        &policy,
        None,
    );
    assert_eq!(session.captured_button(), Some(PointerButton::Right));
    let moved = ViewPoint::new(point.x + 3.0, point.y + 4.0);
    session.on_pointer_move(&store, &mut view, moved, size, &policy, None);
    assert_eq!(view.viewport.pan, CanvasPoint::new(3.0, 4.0));
    assert!(!session.has_pending_right_click());
    let release = session.on_pointer_up(&store, &mut view, None, moved, &policy, None);
    assert_eq!(release.capture, PointerCaptureEffect::Release);
    assert!(release.context_menu.is_none());

    let anchor = view.port_anchor(&store, port).unwrap();
    let port_screen = view.viewport.screen_point_for_canvas(anchor.point).unwrap();
    session.on_canvas_pointer_down(
        &store,
        &mut view,
        PointerButton::Right,
        port_screen,
        mods,
        &policy,
    );
    let click = session.on_pointer_up(
        &store,
        &mut view,
        Some(PointerButton::Right),
        port_screen,
        &policy,
        None,
    );
    assert_eq!(click.capture, PointerCaptureEffect::Release);
    let menu = click.context_menu.unwrap();
    assert_eq!(menu.target, CanvasHitTarget::Port(port));
    assert_eq!(menu.canvas_pos, anchor.point);
    assert_eq!(menu.view_pos, port_screen);

    assert!(!session.on_space_key_down(ModifiersState { alt: true, ..mods }));
    session.on_space_key_up();
    assert!(!session.should_intercept_canvas_left_down());
    assert!(session.on_space_key_down(mods));
    assert!(session.should_intercept_canvas_left_down());
    session.on_canvas_pointer_down(
        &store,
        &mut view,
        PointerButton::Right,
        point,
        mods,
        &policy,
    );
    let escape = session.on_key_action(&store, &mut view, CanvasKeyAction::Escape, &policy);
    assert_eq!(escape.capture, PointerCaptureEffect::Release);
    assert!(session.controller().is_idle() && !session.space_held());

    session.set_preset(InputPreset::Mouse);
    session.on_port_pointer_down(&store, &mut view, port, port_screen, &policy, None);
    session.on_pointer_up(
        &store,
        &mut view,
        Some(PointerButton::Left),
        port_screen,
        &policy,
        None,
    );
    assert!(session.controller().is_connecting());
    assert_eq!(session.captured_button(), None);
    let right = session.on_canvas_pointer_down(
        &store,
        &mut view,
        PointerButton::Right,
        point,
        mods,
        &policy,
    );
    assert!(right.context_menu.is_some());
    assert!(session.controller().is_idle());
}

#[test]
fn input_session_capture_remains_consistent_across_adversarial_event_sequences() {
    use jellyflow::{
        CanvasInputSession, InputPreset, ModifiersState, PointerButton, PointerCaptureEffect,
    };

    let (store, _, node, _, port, edge) = scene_graph();
    let mut rng = 0x8675_309d_u32;
    let policy = store.policy();
    let viewport = ViewSize::new(800.0, 600.0);
    let buttons = [
        PointerButton::Left,
        PointerButton::Middle,
        PointerButton::Right,
    ];
    for preset in [
        InputPreset::Mouse,
        InputPreset::Trackpad,
        InputPreset::Dify,
        InputPreset::Blueprint,
    ] {
        let mut view = CanvasView::new();
        view.sync_graph(&store);
        let mut session = CanvasInputSession::default();
        session.set_preset(preset);
        session.set_context_menu_enabled(true);
        let mut space_pan_count = 0;
        for step in 0..1000 {
            rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
            let pos = ViewPoint::new(((rng >> 9) % 810) as f32, ((rng >> 19) % 620) as f32);
            let button = buttons[((rng >> 24) % 3) as usize];
            let mods = ModifiersState {
                shift: rng & 8 != 0,
                alt: rng & 16 != 0,
                secondary: rng & 32 != 0,
                ..ModifiersState::default()
            };
            let before = session.captured_button();
            let effects = match (rng >> 5) % 23 {
                0..=2 => {
                    let space_pan = before.is_none()
                        && button == PointerButton::Left
                        && session.should_intercept_canvas_left_down();
                    let effects = session
                        .on_canvas_pointer_down(&store, &mut view, button, pos, mods, &policy);
                    if space_pan {
                        assert_eq!(effects.capture, PointerCaptureEffect::Capture(button));
                        space_pan_count += 1;
                    }
                    effects
                }
                3 => session.on_node_drag_down(&store, &mut view, node, pos, mods, &policy),
                4 => session.on_node_select_down(&store, &mut view, node, mods, &policy),
                5 => session.on_port_pointer_down(&store, &mut view, port, pos, &policy, None),
                6 => session.on_resize_handle_down(
                    &store,
                    &mut view,
                    node,
                    ResizeHandle::BottomRight,
                    pos,
                    &policy,
                ),
                7 => session.on_edge_reconnect_down(
                    &store,
                    &view,
                    edge,
                    EdgeEndpoint::Target,
                    pos,
                    &policy,
                ),
                8 => session.on_edge_bend_down(&store, &mut view, edge, pos, &policy),
                9 | 10 => session.on_pointer_move(&store, &mut view, pos, viewport, &policy, None),
                11 => session.on_pointer_up(&store, &mut view, Some(button), pos, &policy, None),
                12 => session.on_pointer_up(&store, &mut view, None, pos, &policy, None),
                13 => session.on_pointer_leave(),
                14 => session.on_key_action(&store, &mut view, CanvasKeyAction::Escape, &policy),
                15 => session.on_tick(&store, &mut view, 1.0 / 60.0, viewport, &policy, None),
                16 | 18 => {
                    let space_mods = if rng & 0x100 == 0 {
                        ModifiersState::default()
                    } else {
                        mods
                    };
                    assert_eq!(session.on_space_key_down(space_mods), !space_mods.any());
                    {
                        let mut __e = jellyflow::SessionEffects::default();
                        __e.needs_tick = session.needs_tick();
                        __e
                    }
                }
                17 => {
                    session.on_space_key_up();
                    {
                        let mut __e = jellyflow::SessionEffects::default();
                        __e.needs_tick = session.needs_tick();
                        __e
                    }
                }
                19 => session.on_wheel(
                    &mut view,
                    jellyflow::ViewDelta::new(
                        (((rng >> 11) % 41) as f32) - 20.0,
                        (((rng >> 17) % 41) as f32) - 20.0,
                    ),
                    pos,
                    mods,
                ),
                20 => session.on_pinch(&mut view, 0.85 + (((rng >> 13) % 31) as f32) * 0.01, pos),
                21 => {
                    let target = ViewportTransform::new(
                        CanvasPoint::new(
                            (((rng >> 10) % 200) as f32) - 100.0,
                            (((rng >> 18) % 200) as f32) - 100.0,
                        ),
                        0.75 + (((rng >> 25) % 10) as f32) * 0.1,
                    )
                    .unwrap();
                    session.animate_viewport_to(
                        &mut view,
                        target,
                        jellyflow::ViewportTransition::FAST,
                    )
                }
                _ => {
                    let effect = session.on_cancel();
                    assert_eq!(session.captured_button(), None);
                    assert!(!session.space_held());
                    assert!(session.controller().is_idle());
                    assert_eq!(effect.needs_tick, session.viewport_animator().is_active());
                    effect
                }
            };
            let after = session.captured_button();
            assert_eq!(
                after.is_some(),
                session.has_pending_right_click() || session.controller().is_pointer_captured(),
                "{preset:?}, step {step}"
            );
            match effects.capture {
                PointerCaptureEffect::Capture(owner) => {
                    assert_eq!((before, after), (None, Some(owner)))
                }
                PointerCaptureEffect::Release => {
                    assert!(before.is_some());
                    assert_eq!(after, None);
                }
                PointerCaptureEffect::NoChange => assert_eq!(before, after),
            }
            assert_eq!(effects.needs_tick, session.needs_tick());
        }
        assert!(
            space_pan_count > 0,
            "{preset:?} did not exercise Space+Left"
        );

        // No-op `animate_viewport_to` onto the already-active viewport emits `needs_redraw == false`.
        let settled = view.viewport;
        session.set_viewport(&mut view, settled);
        let noop =
            session.animate_viewport_to(&mut view, settled, jellyflow::ViewportTransition::FAST);
        assert!(!noop.needs_redraw);
        assert!(!noop.needs_tick);
    }
}

#[test]
fn viewport_animator_interpolates_log_zoom_and_straight_canvas_center() {
    use jellyflow::{ViewportAnimator, ViewportTransition, constrain_viewport};

    let mut animator = ViewportAnimator::default();
    let size = ViewSize::new(800.0, 600.0);
    let screen_center = ViewPoint::new(400.0, 300.0);
    let from = ViewportTransform::default();
    let target = ViewportTransform::new(CanvasPoint::new(-500.0, -250.0), 4.0).unwrap();
    let transition = ViewportTransition::millis(1000);
    let unconstrained = ViewportConstraints::unconstrained();
    assert_eq!(
        animator.start(from, target, transition, unconstrained),
        Some(from)
    );
    let start_center = from.canvas_point_at_screen(screen_center).unwrap();
    let end_center = target.canvas_point_at_screen(screen_center).unwrap();
    let mut last = from;
    for step in 1..=4 {
        let next = animator.advance(0.25, size, unconstrained).unwrap();
        let eased = 1.0 - (1.0_f32 - step as f32 / 4.0).powi(3);
        assert!((next.zoom - 4.0_f32.powf(eased)).abs() < 1e-5);
        assert!(next.zoom >= last.zoom);
        let center = next.canvas_point_at_screen(screen_center).unwrap();
        assert!(
            (center.x - (start_center.x + (end_center.x - start_center.x) * eased)).abs() < 1e-3
        );
        assert!(
            (center.y - (start_center.y + (end_center.y - start_center.y) * eased)).abs() < 1e-3
        );
        last = next;
    }
    assert_eq!(last, target);
    assert!(!animator.is_active());
    assert_eq!(animator.advance(0.25, size, unconstrained), None);

    let constraints = ViewportConstraints::with_translate_extent(
        size,
        CanvasRect::new(
            CanvasPoint::new(-300.0, -250.0),
            CanvasSize::new(1600.0, 1200.0),
        ),
    );
    let outside = ViewportTransform::new(CanvasPoint::new(2900.0, -3100.0), 0.5).unwrap();
    animator
        .start(from, outside, transition, constraints)
        .unwrap();
    for _ in 0..8 {
        let frame = animator.advance(0.125, size, constraints).unwrap();
        assert_eq!(Some(frame), constrain_viewport(frame, constraints));
        last = frame;
    }
    assert_eq!(Some(last), constrain_viewport(outside, constraints));
    assert!(!animator.is_active());
}

#[test]
fn input_session_camera_snaps_or_interrupts_without_scheduling_idle_ticks() {
    use jellyflow::{
        CanvasInputSession, ModifiersState, PointerButton, ViewDelta, ViewportTransition,
    };

    let (store, _, node, _, _, _) = scene_graph();
    let policy = store.policy();
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    let mut session = CanvasInputSession::default();
    let point = ViewPoint::new(500.0, 350.0);
    let size = ViewSize::new(800.0, 600.0);
    let from = view.viewport;
    let target = ViewportTransform::new(CanvasPoint::new(-200.0, -100.0), 2.0).unwrap();
    let mods = ModifiersState::default();
    for duration_secs in [0.0, -1.0, f32::NAN, f32::INFINITY] {
        session.set_viewport(&mut view, from);
        let effects =
            session.animate_viewport_to(&mut view, target, ViewportTransition { duration_secs });
        assert_eq!(view.viewport, target);
        assert!(!effects.needs_tick && !session.needs_tick());
    }
    assert!(
        !session
            .animate_viewport_to(&mut view, target, ViewportTransition::FAST)
            .needs_tick
    );
    for interrupt in 0..6 {
        session.set_viewport(&mut view, from);
        assert!(
            session
                .animate_viewport_to(&mut view, target, ViewportTransition::FAST)
                .needs_tick
        );
        let first = session.on_tick(&store, &mut view, 0.04, size, &policy, None);
        assert!(first.needs_tick && first.needs_redraw);
        assert!(view.viewport.zoom > from.zoom && view.viewport.zoom < target.zoom);
        let stop = match interrupt {
            0 => session.on_wheel(&mut view, ViewDelta::new(0.0, 20.0), point, mods),
            1 => session.on_pinch(&mut view, 1.1, point),
            2 => session.on_canvas_pointer_down(
                &store,
                &mut view,
                PointerButton::Middle,
                point,
                mods,
                &policy,
            ),
            3 => session.on_node_drag_down(&store, &mut view, node, point, mods, &policy),
            4 => session.set_viewport(&mut view, target),
            _ => session.on_key_action(&store, &mut view, CanvasKeyAction::Escape, &policy),
        };
        assert!(!stop.needs_tick && !session.viewport_animator().is_active());
        let idle = session.on_tick(&store, &mut view, 1.0, size, &policy, None);
        assert!(!idle.needs_tick && !idle.needs_redraw);
        session.on_cancel();
    }
    session.set_viewport(&mut view, from);
    session.animate_viewport_to(&mut view, target, ViewportTransition::FAST);
    let final_step = session.on_tick(&store, &mut view, 0.3, size, &policy, None);
    assert_eq!(view.viewport, target);
    assert!(!final_step.needs_tick);
}

#[test]
fn native_cancel_preserves_camera_motion_and_releases_only_owned_capture() {
    use jellyflow::{
        CanvasInputSession, InputPreset, ModifiersState, PointerButton, PointerCaptureEffect,
        ViewportTransition,
    };

    let (store, _, _, _, _, _) = scene_graph();
    let policy = store.policy();
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    let mut session = CanvasInputSession::default();
    session.set_preset(InputPreset::Blueprint);
    session.set_context_menu_enabled(true);
    let target = ViewportTransform::new(CanvasPoint::new(-200.0, -100.0), 2.0).unwrap();
    let point = ViewPoint::new(700.0, 350.0);
    let size = ViewSize::new(800.0, 600.0);
    assert!(session.on_space_key_down(ModifiersState::default()));
    session.on_canvas_pointer_down(
        &store,
        &mut view,
        PointerButton::Right,
        point,
        ModifiersState::default(),
        &policy,
    );
    assert!(session.has_pending_right_click());
    session.animate_viewport_to(&mut view, target, ViewportTransition::FAST);
    let canceled = session.on_cancel();
    assert!(canceled.needs_tick);
    assert_eq!(canceled.capture, PointerCaptureEffect::Release);
    assert!(session.captured_button().is_none() && !session.space_held());
    assert!(session.controller().is_idle());
    let finished = session.on_tick(&store, &mut view, 1.0, size, &policy, None);
    assert!(!finished.needs_tick);
    assert_eq!(view.viewport, target);

    let from = ViewportTransform::default();
    session.set_viewport(&mut view, from);
    session.animate_viewport_to(&mut view, target, ViewportTransition::FAST);
    let escaped = session.on_key_action(&store, &mut view, CanvasKeyAction::Escape, &policy);
    assert_eq!(escaped.capture, PointerCaptureEffect::NoChange);
    assert!(!escaped.needs_tick);
    assert_eq!(view.viewport, from);
}

#[test]
fn camera_ignores_empty_or_invalid_scroll_input_and_clamps_large_wheel_deltas() {
    use jellyflow::{
        CanvasInputSession, InputPreset, ModifiersState, ViewDelta, ViewportTransition,
    };

    let mut view = CanvasView::new();
    let mut session = CanvasInputSession::default();
    let target = ViewportTransform::new(CanvasPoint::new(-200.0, -100.0), 2.0).unwrap();
    let point = ViewPoint::new(500.0, 350.0);
    let invalid_pos = ViewPoint::new(f32::NAN, 350.0);
    let mods = ModifiersState::default();
    let start = view.viewport;
    session.animate_viewport_to(&mut view, target, ViewportTransition::FAST);
    for (preset, delta, pos) in [
        (InputPreset::Mouse, ViewDelta::default(), point),
        (InputPreset::Mouse, ViewDelta::new(20.0, 0.0), point),
        (InputPreset::Mouse, ViewDelta::new(0.0, 20.0), invalid_pos),
        (
            InputPreset::Trackpad,
            ViewDelta::new(0.0, 20.0),
            invalid_pos,
        ),
        (InputPreset::Trackpad, ViewDelta::default(), point),
    ] {
        session.set_preset(preset);
        let effects = session.on_wheel(&mut view, delta, pos, mods);
        assert!(
            effects.needs_tick && !effects.needs_redraw,
            "{preset:?} {delta:?} {pos:?}"
        );
        assert_eq!(view.viewport, start);
    }
    assert!(session.on_pinch(&mut view, 1.0, point).needs_tick);
    assert!(session.on_pinch(&mut view, 1.1, invalid_pos).needs_tick);
    session.set_preset(InputPreset::Mouse);
    let config = session.controller().config;
    assert!(
        session
            .on_wheel(&mut view, ViewDelta::new(0.0, f32::MAX), point, mods)
            .needs_redraw
    );
    assert_eq!(view.viewport.zoom, config.max_zoom);
    assert!(!session.needs_tick());
    assert!(
        session
            .on_wheel(&mut view, ViewDelta::new(0.0, -f32::MAX), point, mods)
            .needs_redraw
    );
    assert_eq!(view.viewport.zoom, config.min_zoom);
}

#[test]
fn default_bindings_follow_interaction_config_until_a_profile_is_selected() {
    use jellyflow::{CanvasInputSession, InputPreset};

    let mut session = CanvasInputSession::new({
        let mut __cfg = InteractionConfig::default();
        __cfg.connect_on_click = false;
        __cfg
    });
    assert!(!session.bindings().connect_on_click);
    session.set_interaction_config(InteractionConfig::default());
    assert!(session.bindings().connect_on_click);
    session.set_preset(InputPreset::Blueprint);
    session.set_interaction_config(InteractionConfig::default());
    assert!(!session.bindings().connect_on_click);
    assert!(!session.controller().config.connect_on_click);
}

#[test]
fn node_focus_traverses_reading_order_and_cardinal_neighbors() {
    let mut graph = Graph::<(), (), ()>::new();
    let group = graph.add_node(Node::container_frame(
        "group",
        CanvasRect::new(CanvasPoint::default(), CanvasSize::new(600.0, 400.0)),
        (),
    ));
    let [up, left, center, right, down] = [
        (100.0, 0.0),
        (0.0, 101.0),
        (100.0, 105.0),
        (200.0, 101.0),
        (100.0, 200.0),
    ]
    .map(|(x, y)| graph.add_node(Node::new("focus", CanvasPoint::new(x, y), ())));
    let mut hidden = Node::new("hidden", CanvasPoint::new(102.0, 103.0), ());
    hidden.hidden = true;
    graph.add_node(hidden);
    let mut inert = Node::new("inert", CanvasPoint::new(99.0, 106.0), ());
    inert.selectable = Some(false);
    graph.add_node(inert);
    let store = GraphStore::new(graph);
    let policy = store.policy();
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    for (reverse, order) in [
        (false, [up, left, center, right, down, up]),
        (true, [down, right, center, left, up, down]),
    ] {
        view.selection.clear();
        for expected in order {
            assert_eq!(
                view.focus_next_node(&store, &policy, reverse),
                Some(expected)
            );
            view.selection.select_node(expected, SelectionMode::Replace);
        }
    }
    view.selection.select_node(center, SelectionMode::Replace);
    for (dx, dy, expected) in [
        (1.0, 0.0, right),
        (-1.0, 0.0, left),
        (0.0, -1.0, up),
        (0.0, 1.0, down),
    ] {
        assert_eq!(
            view.focus_directional_node(&store, &policy, dx, dy),
            Some(expected)
        );
    }
    assert_eq!(
        view.focus_directional_node(&store, &policy, f32::NAN, 1.0),
        None
    );

    let mut graph = store.graph().clone();
    for node in graph.nodes.values_mut() {
        node.hidden |= node.id != group;
    }
    let groups = GraphStore::new(graph);
    assert_eq!(view.focus_next_node(&groups, &policy, false), Some(group));
}
