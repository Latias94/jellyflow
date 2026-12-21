use serde::{Deserialize, Serialize};

use jellyflow::{
    ApplyOutcome, CanvasEffects, CanvasEngine, CanvasEvent, CanvasInput, CanvasPoint,
    CanvasProfile, CanvasRect, CanvasSize, CanvasView, ConnectionDecision, ConnectionEndpoint,
    ConnectionMode, ConnectionRejection, Edge, EdgeAnchor, EdgeEndpoint, EdgeHitTestOptions,
    EdgeKind, EdgePathAnchor, EdgeReconnectable, EdgeRoute, FramePlan, Graph, GraphChange,
    GraphCommandTarget, GraphPolicy, GraphSource, GraphStore, HandlePosition,
    HierarchicalSpatialIndex, HitTarget, InputContext, KeySample, LogicalKey, MeasuredPort,
    MeasurementKind, ModifiersState, Node, NodeId, NodeMeasurement, NodeSizing, PasteOutcome,
    PinchSample, PointerButton, PointerCaptureEffect, PointerSample, Port, PortCapacity,
    PortDirection, PortId, PortMeasurement, Selection, SelectionMode, StoreError, ViewDelta,
    ViewPoint, ViewRect, ViewSize, ViewportConstraints, ViewportTransform, ViewportTransition,
    WheelSample, edge_path_contains_point, edge_path_distance, orthogonal_edge_path,
    resolve_edge_path, zoom_viewport,
};

const VIEWPORT: ViewSize = ViewSize::new(1000.0, 700.0);

fn pointer(
    engine: &mut CanvasEngine,
    target: &mut impl GraphCommandTarget,
    input: fn(PointerSample) -> CanvasInput,
    pos: (f32, f32),
) -> CanvasEffects {
    engine.dispatch(
        target,
        input(PointerSample::new(
            ViewPoint::new(pos.0, pos.1),
            engine.captured_button().unwrap_or(PointerButton::Left),
            ModifiersState::default(),
            VIEWPORT,
            f64::NAN,
            1,
        )),
        InputContext::default(),
    )
}

fn frame(engine: &mut CanvasEngine, source: &impl GraphSource) -> FramePlan {
    let mount = engine.begin_frame(source, VIEWPORT);
    engine.finish_frame(source, mount, [])
}

fn select_edge(engine: &mut CanvasEngine, source: &impl GraphSource, edge: jellyflow::EdgeId) {
    let mut selection = Selection::default();
    selection.select_edge(edge, SelectionMode::Replace);
    engine.set_selection(source, selection);
}

fn key(
    engine: &mut CanvasEngine,
    target: &mut impl GraphCommandTarget,
    key: LogicalKey,
) -> CanvasEffects {
    let mut context = InputContext::default();
    context.has_keyboard_focus = true;
    engine.dispatch(
        target,
        CanvasInput::Key(KeySample::new(key, ModifiersState::default())),
        context,
    )
}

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
    assert!(armed.apply_outcome.is_none());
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
    let Some(ApplyOutcome::Applied(receipt)) = committed.apply_outcome else {
        panic!("wire not committed: {:?}", committed.apply_outcome);
    };
    let edge = &store.graph().edges[&receipt.summary.added_edges[0]];
    assert_eq!(
        (edge.source_anchor, edge.target_anchor),
        (EdgeAnchor::Port(p1), EdgeAnchor::Port(p2))
    );
    assert!(engine.presentation(&store).connection_preview.is_none());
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
                .reconnect_knobs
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
        assert!(click.apply_outcome.is_none());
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
        assert!(matches!(drag.apply_outcome, Some(ApplyOutcome::Applied(_))));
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
        let Some(ApplyOutcome::Applied(receipt)) = drop.apply_outcome else {
            panic!("expected disconnect");
        };
        assert_eq!(receipt.delta.removed_edges, [edge]);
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
fn engine_handles_drag_snap_connect_marquee_and_delete() {
    let (mut store, n1, p1, n2, p2) = two_node_store();
    let mut profile = CanvasProfile::workflow();
    profile.gestures.alignment_snap_px = Some(8.0);
    let mut engine = CanvasEngine::new(profile);
    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown,
        (400.0, 80.0),
    );
    let move_out = pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove,
        (400.0, 43.0),
    );
    assert!(move_out.redraw);
    let pres = engine.presentation(&store);
    assert!(pres.dragging_nodes.contains(&n2));
    assert!((pres.drag_delta.y - (-40.0)).abs() < 0.01);
    assert!(!pres.alignment_guides.is_empty());

    let released = pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerUp,
        (400.0, 43.0),
    );
    assert!(matches!(
        released.apply_outcome,
        Some(ApplyOutcome::Applied(_))
    ));
    assert_eq!(store.graph().nodes[&n2].pos.y, 0.0);

    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown,
        (200.0, 50.0),
    );
    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove,
        (320.0, 50.0),
    );
    let connection = pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerUp,
        (320.0, 50.0),
    );
    let Some(ApplyOutcome::Applied(receipt)) = connection.apply_outcome else {
        panic!("expected a connected edge");
    };
    let edge_id = receipt.delta.added_edges[0];
    let edge = &store.graph().edges[&edge_id];
    assert_eq!(
        (edge.source, edge.source_anchor, edge.target_anchor),
        (n1, EdgeAnchor::Port(p1), EdgeAnchor::Port(p2))
    );

    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown,
        (-20.0, -20.0),
    );
    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove,
        (600.0, 200.0),
    );
    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerUp,
        (600.0, 200.0),
    );
    assert_eq!(engine.view().selection().nodes.len(), 2);
    assert!(engine.view().selection().edges.contains(&edge_id));

    let deleted = key(&mut engine, &mut store, LogicalKey::Delete);
    assert!(matches!(
        deleted.apply_outcome,
        Some(ApplyOutcome::Applied(_))
    ));
    assert!(store.graph().nodes.is_empty());
    assert!(engine.view().selection().is_empty());
}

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
        up_out.apply_outcome,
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
fn subgraph_clipboard_copy_cascading_paste_and_single_undo() {
    let (mut store, n1, p1, n2, p2) = two_node_store();
    store.connect_ports(p1, p2).unwrap();

    assert!(store.copy_to_clipboard([n1, n2]));
    assert!(store.has_clipboard());

    let PasteOutcome::Inserted {
        nodes: nodes_a,
        edges: edges_a,
    } = store.paste_from_clipboard(CanvasPoint::new(30.0, 20.0))
    else {
        panic!("expected first paste");
    };
    assert_eq!(nodes_a.len(), 2);
    assert_eq!(edges_a.len(), 1);
    assert_eq!(store.graph().nodes.len(), 4);
    assert_eq!(store.graph().edges.len(), 2);

    // Second paste cascades by 2x offset!
    let PasteOutcome::Inserted {
        nodes: nodes_b,
        edges: edges_b,
    } = store.paste_from_clipboard(CanvasPoint::new(30.0, 20.0))
    else {
        panic!("expected second paste");
    };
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
        released.apply_outcome,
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
    let mut store = GraphStore::new(graph);
    let mut profile = CanvasProfile::workflow();
    profile.gestures.container_drag_border_px = 0.0;
    profile.scene.handle_hit_radius_px = 1.0;
    let mut engine = CanvasEngine::new(profile);
    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown,
        (40.0, 12.0),
    );
    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerUp,
        (40.0, 12.0),
    );
    engine.select_node(&store, Some(right));

    for (selected, draw_order) in [(false, [right, left]), (true, [left, right])] {
        let toggle = |x| {
            PointerSample::new(
                ViewPoint::new(x, 50.0),
                PointerButton::Left,
                ModifiersState::new(false, false, false, false, true),
                VIEWPORT,
                f64::NAN,
                1,
            )
        };
        engine.dispatch(
            &mut store,
            CanvasInput::PointerDown(toggle(98.0)),
            InputContext::default(),
        );
        let click = engine.dispatch(
            &mut store,
            CanvasInput::PointerUp(toggle(102.0)),
            InputContext::default(),
        );
        assert!(click.redraw);
        assert!(!engine.view().selection().nodes.contains(&left));
        assert_eq!(engine.view().selection().nodes.contains(&right), selected);
        assert_eq!(engine.view().draw_order(), draw_order);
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
    assert_eq!(plan.bend_handles[0].screen_pos, ViewPoint::new(600.0, 70.0));
    let pressed = (602.0, 72.0);
    pointer(&mut engine, &mut store, CanvasInput::PointerDown, pressed);
    assert!(engine.presentation(&store).bending_edge.is_none());
    let click = pointer(&mut engine, &mut store, CanvasInput::PointerUp, pressed);
    assert!(click.apply_outcome.is_none());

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
        committed.apply_outcome,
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
    let handle = frame(&mut engine, &store).bend_handles[0].screen_pos;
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
    assert!(matches!(up.apply_outcome, Some(ApplyOutcome::Applied(_))));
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
        view.default_node_size()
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
        CanvasRect::new(CanvasPoint::new(0.0, 0.0), view.default_node_size()),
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
    view.selection_mut().nodes.insert(n1);
    view.selection_mut().nodes.insert(n2);
    view.selection_mut().edges.insert(edge_id);
    store
        .mutate(|g| {
            g.nodes.get_mut(&n1).unwrap().hidden = true;
        })
        .unwrap();
    view.sync_graph(&store);
    assert!(!view.selection().nodes.contains(&n1));
    assert!(view.selection().nodes.contains(&n2));
    assert!(
        !view.selection().edges.contains(&edge_id),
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
    let mut profile = CanvasProfile::workflow();
    profile.gestures.alignment_snap_px = None;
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
        .resolve_edge_if_moved(&store, &facts, &pres.dragging_nodes, pres.drag_delta)
        .expect("live shifted route");
    assert!((live.path.label.point.x - (bent_center.x + 50.0)).abs() < 1.0);

    let released = pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerUp,
        (60.0, 40.0),
    );
    assert!(matches!(
        released.apply_outcome,
        Some(ApplyOutcome::Applied(_))
    ));
    assert_eq!(store.graph().nodes[&n1].pos, CanvasPoint::new(90.0, 110.0));
    assert_eq!(
        store.graph().edges[&edge_id].route.center(),
        Some(CanvasPoint::new(350.0, 220.0))
    );

    let nudged = key(&mut engine, &mut store, LogicalKey::ArrowRight);
    assert!(matches!(
        nudged.apply_outcome,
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
            .reconnect_knobs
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
    assert!(clicked.apply_outcome.is_none());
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
        released.apply_outcome,
        Some(ApplyOutcome::Applied(_))
    ));
    assert_eq!(store.graph().nodes[&n1].pos, CanvasPoint::new(0.0, 38.0));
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
    let mut store = GraphStore::new(graph);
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
    let mut engine = CanvasEngine::default();
    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove,
        (220.0, 90.0),
    );
    assert_eq!(engine.presentation(&store).hovered_edge, None);
    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove,
        (300.0, 90.0),
    );
    assert_eq!(engine.presentation(&store).hovered_edge, Some(edge));
}

#[test]
fn idle_hover_refreshes_dirty_routes_and_reuses_the_cache() {
    let (mut store, _, _, end, to, edge) = scene_graph();
    let mut engine = CanvasEngine::default();
    frame(&mut engine, &store);
    let old_target = engine.view().edge_route(edge).unwrap().endpoints.target;
    let mount = engine.begin_frame(&store, VIEWPORT);
    engine.finish_frame(
        &store,
        mount,
        [NodeMeasurement::new(
            end,
            CanvasSize::new(120.0, 80.0),
            PortMeasurement::Measured(vec![MeasuredPort {
                id: to,
                rect_in_node: CanvasRect::new(
                    CanvasPoint::new(0.0, 62.0),
                    CanvasSize::new(12.0, 12.0),
                ),
                side: HandlePosition::Left,
            }]),
        )],
    );
    let target = engine.view().port_anchor(&store, to).unwrap();
    assert_ne!(target, old_target);
    for pos in [(730.0, 450.0), (735.0, 450.0)] {
        pointer(&mut engine, &mut store, CanvasInput::PointerMove, pos);
        assert_eq!(
            engine.view().edge_route(edge).unwrap().endpoints.target,
            target
        );
    }
}

#[test]
fn deleted_hover_targets_are_absent_from_presentation() {
    let (mut store, _, _, _, port, edge) = scene_graph();
    let mut engine = CanvasEngine::default();
    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove,
        (300.0, 90.0),
    );
    assert_eq!(engine.presentation(&store).hovered_edge, Some(edge));
    store.disconnect(edge).unwrap();
    engine.sync(&store);
    assert_eq!(engine.presentation(&store).hovered_edge, None);
    assert!(store.undo());
    engine.sync(&store);
    assert_eq!(engine.presentation(&store).hovered_edge, None);
    let pos = engine.view().port_anchor(&store, port).unwrap().point;
    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove,
        (pos.x, pos.y),
    );
    assert_eq!(engine.presentation(&store).hovered_port, Some(port));
    store.remove_port(port).unwrap();
    engine.sync(&store);
    assert_eq!(engine.presentation(&store).hovered_port, None);
    assert!(store.undo());
    engine.sync(&store);
    assert_eq!(engine.presentation(&store).hovered_port, None);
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
    view.selection_mut().nodes.insert(start);
    view.selection_mut().edges.insert(edge);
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
    presentation.resizing_node = Some(NodeResizePreview::new(
        end,
        CanvasRect::new(pos, size),
        pos,
        NodeSizing::fixed_size(size),
    ));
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

    let (mut store, _, start, end, target, edge) = scene_graph();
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
    assert_eq!(elevated.elevated_edges[0].target_marker_backoff_px, 13.5);
    assert!(matches!(
        elevated.elevated_edges[0].path,
        EdgePathRef::Dynamic(_)
    ));

    let mut engine = CanvasEngine::default();
    select_edge(&mut engine, &store, edge);
    let plan = frame(&mut engine, &store);
    let knob = plan
        .reconnect_knobs
        .iter()
        .find(|item| item.endpoint == EdgeEndpoint::Source)
        .unwrap()
        .screen_pos;
    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown,
        (knob.x, knob.y),
    );
    let hidden = frame(&mut engine, &store);
    assert_eq!(
        hidden
            .presentation
            .connection_preview
            .as_ref()
            .unwrap()
            .from
            .anchor
            .port_id(),
        Some(target)
    );
    assert!(
        hidden.edge_plan.resting_edges.is_empty() && hidden.edge_plan.elevated_edges.is_empty()
    );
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
    let pan = projection.viewport_pan_for_center(target, view.viewport(), size);
    assert_eq!(pan, CanvasPoint::new(-220.0, -80.0));
    view.set_viewport(ViewportTransform::new(pan, view.viewport().zoom).unwrap());
    assert_eq!(
        view.viewport().screen_point_for_canvas(target),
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
    view.selection_mut().nodes.extend(ids);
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
    view.selection_mut()
        .select_node(node, SelectionMode::Replace);
    let pres = jellyflow::InteractionPresentation::default();
    let plan = view.build_render_layout_plan(&store, &pres, &store.policy(), {
        let mut __cfg = jellyflow::RenderLayoutOptions::default();
        __cfg.viewport_size = ViewSize::new(800.0, 600.0);
        __cfg.min_resize_handle_extent_px = -10.0;
        __cfg
    });
    assert_eq!(plan.resize_handles.len(), 8);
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
                assert!(effects.apply_outcome.is_none());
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
fn engine_camera_snaps_or_interrupts_without_scheduling_idle_ticks() {
    let (mut store, _, _, _, _, _) = scene_graph();
    let mut engine = CanvasEngine::new(CanvasProfile::workflow());
    frame(&mut engine, &store);
    let point = ViewPoint::new(700.0, 350.0);
    let from = engine.viewport();
    let target = ViewportTransform::new(CanvasPoint::new(-200.0, -100.0), 2.0).unwrap();
    let ctx = InputContext::default();
    let mods = ModifiersState::default();
    for duration_secs in [0.0, -1.0, f32::NAN, f32::INFINITY] {
        engine.set_viewport(from);
        let mut transition = ViewportTransition::INSTANT;
        transition.duration_secs = duration_secs;
        let effects = engine.animate_viewport_to(target, transition);
        assert_eq!(engine.viewport(), target);
        assert!(!effects.needs_tick);
    }
    assert!(
        !engine
            .animate_viewport_to(target, ViewportTransition::FAST)
            .needs_tick
    );
    for interrupt in 0..6 {
        engine.set_viewport(from);
        assert!(
            engine
                .animate_viewport_to(target, ViewportTransition::FAST)
                .needs_tick
        );
        let first = engine.dispatch(&mut store, CanvasInput::Tick { dt_secs: 0.04 }, ctx);
        assert!(first.needs_tick && first.redraw);
        assert!(engine.viewport().zoom > from.zoom && engine.viewport().zoom < target.zoom);
        let stop = match interrupt {
            0 => engine.dispatch(
                &mut store,
                CanvasInput::Wheel(WheelSample::new(
                    point,
                    ViewDelta::new(0.0, 20.0),
                    mods,
                    VIEWPORT,
                )),
                ctx,
            ),
            1 => engine.dispatch(
                &mut store,
                CanvasInput::Pinch(PinchSample::new(point, 1.1, VIEWPORT)),
                ctx,
            ),
            2 => engine.dispatch(
                &mut store,
                CanvasInput::PointerDown(PointerSample::new(
                    point,
                    PointerButton::Middle,
                    mods,
                    VIEWPORT,
                    0.0,
                    1,
                )),
                ctx,
            ),
            3 => {
                let node = CanvasPoint::new(80.0, 75.0);
                let point = engine.viewport().screen_point_for_canvas(node).unwrap();
                engine.dispatch(
                    &mut store,
                    CanvasInput::PointerDown(PointerSample::new(
                        point,
                        PointerButton::Left,
                        mods,
                        VIEWPORT,
                        0.0,
                        1,
                    )),
                    ctx,
                )
            }
            4 => engine.set_viewport(target),
            _ => key(&mut engine, &mut store, LogicalKey::Escape),
        };
        assert!(!stop.needs_tick);
        let idle = engine.dispatch(&mut store, CanvasInput::Tick { dt_secs: 1.0 }, ctx);
        assert!(!idle.needs_tick && !idle.redraw);
        engine.dispatch(&mut store, CanvasInput::PointerCancel, ctx);
    }
    engine.set_viewport(from);
    engine.animate_viewport_to(target, ViewportTransition::FAST);
    let final_step = engine.dispatch(&mut store, CanvasInput::Tick { dt_secs: 0.3 }, ctx);
    assert_eq!(engine.viewport(), target);
    assert!(!final_step.needs_tick);
}

#[test]
fn native_cancel_preserves_camera_motion_and_releases_only_owned_capture() {
    let (mut store, _, _, _, _, _) = scene_graph();
    let mut profile = CanvasProfile::shader_graph();
    profile.bindings.context_menu = true;
    let mut engine = CanvasEngine::new(profile);
    let target = ViewportTransform::new(CanvasPoint::new(-200.0, -100.0), 2.0).unwrap();
    let ctx = InputContext::default();
    let point = PointerSample::new(
        ViewPoint::new(700.0, 350.0),
        PointerButton::Right,
        ModifiersState::default(),
        VIEWPORT,
        0.0,
        1,
    );
    assert!(key(&mut engine, &mut store, LogicalKey::Space).consumed);
    engine.dispatch(&mut store, CanvasInput::PointerDown(point), ctx);
    engine.animate_viewport_to(target, ViewportTransition::FAST);
    let canceled = engine.dispatch(&mut store, CanvasInput::PointerCancel, ctx);
    assert!(canceled.needs_tick);
    assert_eq!(canceled.capture, PointerCaptureEffect::Release);
    assert_eq!(engine.captured_button(), None);
    assert!(!engine.presentation(&store).has_active_gesture());
    let finished = engine.dispatch(&mut store, CanvasInput::Tick { dt_secs: 1.0 }, ctx);
    assert!(!finished.needs_tick);
    assert_eq!(engine.viewport(), target);

    let from = ViewportTransform::default();
    engine.set_viewport(from);
    engine.animate_viewport_to(target, ViewportTransition::FAST);
    let escaped = key(&mut engine, &mut store, LogicalKey::Escape);
    assert_eq!(escaped.capture, PointerCaptureEffect::NoChange);
    assert!(!escaped.needs_tick);
    assert_eq!(engine.viewport(), from);
}

#[test]
fn camera_ignores_empty_or_invalid_scroll_input_and_clamps_large_wheel_deltas() {
    use jellyflow::{InputBindings, InputPreset};

    let mut store = GraphStore::<(), (), ()>::default();
    let target = ViewportTransform::new(CanvasPoint::new(-200.0, -100.0), 2.0).unwrap();
    let point = ViewPoint::new(500.0, 350.0);
    let invalid_pos = ViewPoint::new(f32::NAN, 350.0);
    let mods = ModifiersState::default();
    let ctx = InputContext::default();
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
        let mut profile = CanvasProfile::workflow();
        profile.bindings = InputBindings::for_preset(preset);
        let mut engine = CanvasEngine::new(profile);
        engine.sync(&store);
        let start = engine.viewport();
        engine.animate_viewport_to(target, ViewportTransition::FAST);
        let effects = engine.dispatch(
            &mut store,
            CanvasInput::Wheel(WheelSample::new(pos, delta, mods, VIEWPORT)),
            ctx,
        );
        assert!(
            effects.needs_tick && !effects.redraw,
            "{preset:?} {delta:?} {pos:?}"
        );
        assert_eq!(engine.viewport(), start);
    }
    let mut profile = CanvasProfile::shader_graph();
    profile.bindings = InputBindings::for_preset(InputPreset::Mouse);
    let mut engine = CanvasEngine::new(profile);
    engine.sync(&store);
    engine.animate_viewport_to(target, ViewportTransition::FAST);
    for (scale, pos) in [(1.0, point), (1.1, invalid_pos)] {
        let effects = engine.dispatch(
            &mut store,
            CanvasInput::Pinch(PinchSample::new(pos, scale, VIEWPORT)),
            ctx,
        );
        assert!(effects.needs_tick && !effects.redraw);
    }
    let range = profile.camera.zoom_range;
    for (delta, zoom) in [(f32::MAX, range.max()), (-f32::MAX, range.min())] {
        let effects = engine.dispatch(
            &mut store,
            CanvasInput::Wheel(WheelSample::new(
                point,
                ViewDelta::new(0.0, delta),
                mods,
                VIEWPORT,
            )),
            ctx,
        );
        assert!(effects.redraw && !effects.needs_tick);
        assert_eq!(engine.viewport().zoom, zoom);
    }
}

#[test]
fn canvas_profile_keeps_bindings_and_connection_triggers_independent() {
    use jellyflow::{ConnectTriggerMode, InputBindings, InputPreset};

    let mut profile = CanvasProfile::shader_graph();
    assert_eq!(
        profile.connection.port_trigger,
        ConnectTriggerMode::DragOnly
    );
    profile.bindings = InputBindings::for_preset(InputPreset::Mouse);
    let mut engine = CanvasEngine::new(profile);
    assert_eq!(
        engine.profile().connection.port_trigger,
        ConnectTriggerMode::DragOnly
    );
    profile.connection.port_trigger = ConnectTriggerMode::ClickOrDrag;
    engine.set_profile(profile);
    assert_eq!(
        engine.profile().bindings,
        InputBindings::for_preset(InputPreset::Mouse)
    );
    assert_eq!(
        engine.profile().connection.port_trigger,
        ConnectTriggerMode::ClickOrDrag
    );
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
        view.selection_mut().clear();
        for expected in order {
            assert_eq!(
                view.focus_next_node(&store, &policy, reverse),
                Some(expected)
            );
            view.selection_mut()
                .select_node(expected, SelectionMode::Replace);
        }
    }
    view.selection_mut()
        .select_node(center, SelectionMode::Replace);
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
