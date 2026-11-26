use serde::{Deserialize, Serialize};
use serde_json::json;

use jellyflow::{
    CanvasController, CanvasKeyAction, CanvasPoint, CanvasPressAction, CanvasRect, CanvasSize,
    CanvasView, ConnectionDecision, ConnectionMode, ConnectionRejection, Edge, EdgeEndpoint,
    EdgeHitTestOptions, EdgePathAnchor, EdgeRoute, Graph, GraphChange, GraphPolicy, GraphSource,
    GraphStore, HandlePosition, InteractionConfig, MeasuredPort, Node, Port, PortCapacity,
    PortDirection, SelectionMode, ViewPoint, ViewRect, ViewSize, ViewportConstraints,
    ViewportTransform, edge_path_contains_point, edge_path_distance, resolve_edge_path,
    zoom_viewport,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct MathNode {
    factor: f32,
    label: String,
}

fn two_node_store() -> (
    GraphStore<MathNode>,
    jellyflow::NodeId,
    jellyflow::PortId,
    jellyflow::NodeId,
    jellyflow::PortId,
) {
    let mut g: Graph<MathNode> = Graph::new();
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
    let p1 = g.add_port(Port::new(n1, "out", PortDirection::Out));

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
    let p2 = g.add_port(Port::new(n2, "in", PortDirection::In));
    (GraphStore::new(g), n1, p1, n2, p2)
}

#[test]
fn graph_validate_and_json_roundtrip_work_directly() {
    let (mut store, _n1, p1, _n2, p2) = two_node_store();
    store.connect(p1, p2).expect("valid connection");
    store.graph().validate().expect("graph should validate");

    let json = store.to_json_pretty().expect("serialize");
    let restored: GraphStore<MathNode> = GraphStore::from_json(&json).expect("deserialize");
    assert_eq!(restored.graph(), store.graph());
}

#[test]
fn graph_validate_catches_parent_cycles_and_duplicate_port_keys() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(Node::new("box", CanvasPoint::new(0.0, 0.0), json!({})));
    let b = g.add_node(Node::new("box", CanvasPoint::new(10.0, 0.0), json!({})).with_parent(a));
    g.nodes.get_mut(&a).unwrap().parent = Some(b);
    g.add_port(Port::new(a, "dup", PortDirection::Out));
    g.add_port(Port::new(a, "dup", PortDirection::Out));

    let errs = g.validate().expect_err("should fail validation");
    assert!(errs.len() >= 2);
}

#[test]
fn store_undo_redo_and_coalescing_work_synchronously() {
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

    // Coalesced edits undo in a single step!
    assert!(store.undo());
    assert_eq!(store.graph().nodes[&n1].data.factor, 2.0);
    assert!(!store.undo());

    assert!(store.redo());
    assert_eq!(store.graph().nodes[&n1].data.factor, 5.0);
}

#[test]
fn connection_policy_handles_direction_capacity_cycles_and_custom_validator() {
    let (mut store, n1, p1, n2, p2) = two_node_store();
    store.set_policy(GraphPolicy::default().with_cycles(false));

    // Reversed pair (In -> Out) is normalized to (Out -> In) in Strict mode
    let (edge1, replaced) = store.connect(p2, p1).expect("strict mode normalizes");
    assert!(replaced.is_empty());
    assert_eq!(store.graph().edges[&edge1].from, p1);
    assert_eq!(store.graph().edges[&edge1].to, p2);

    // Adding a second output port and connecting to single-capacity input replaces edge1
    let p1_alt = store
        .add_port(Port::new(n1, "out_alt", PortDirection::Out))
        .unwrap();
    let (_edge2, replaced) = store.connect(p1_alt, p2).expect("single input replaces");
    assert_eq!(replaced, vec![edge1]);

    // Reverse edge n2 -> n1 would form a cycle when allow_cycles = false
    let n2_out = store
        .add_port(Port::new(n2, "out", PortDirection::Out))
        .unwrap();
    let n1_in = store
        .add_port(Port::new(n1, "in", PortDirection::In))
        .unwrap();
    assert_eq!(
        store.evaluate_connection(n2_out, n1_in, None),
        ConnectionDecision::Rejected(ConnectionRejection::CycleDetected)
    );

    // Custom validator rejects incompatible types
    let typed = store.with_connection_validator(|_, _, _| Err("float != string".into()));
    let n3 = typed.graph().nodes.keys().next().copied().unwrap();
    let _ = n3;
    let p_a = Port::new(n1, "s_out", PortDirection::Out);
    let p_b = Port::new(n2, "s_in", PortDirection::In).with_capacity(PortCapacity::Multi);
    let mut typed = typed;
    let pa = typed.add_port(p_a).unwrap();
    let pb = typed.add_port(p_b).unwrap();
    assert_eq!(
        typed.evaluate_connection(pa, pb, None),
        ConnectionDecision::Rejected(ConnectionRejection::Custom("float != string".into()))
    );

    // Loose mode allows In -> In
    let loose = GraphPolicy::default().with_connection_mode(ConnectionMode::Loose);
    let mut g: Graph = Graph::new();
    let a = g.add_node(Node::new("n", CanvasPoint::default(), json!({})));
    let b = g.add_node(Node::new("n", CanvasPoint::new(100.0, 0.0), json!({})));
    let ia = g.add_port(Port::new(a, "i", PortDirection::In));
    let ib = g.add_port(Port::new(b, "i", PortDirection::In));
    let loose_store = GraphStore::new(g).with_policy(loose);
    assert!(loose_store.evaluate_connection(ia, ib, None).is_allowed());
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

    // Report measured geometry for both nodes & ports
    view.set_node_geometry(
        &store,
        n1,
        CanvasRect::new(CanvasPoint::new(0.0, 0.0), CanvasSize::new(200.0, 100.0)),
        &[MeasuredPort {
            id: p1,
            rect_in_node: CanvasRect::new(
                CanvasPoint::new(192.0, 44.0),
                CanvasSize::new(12.0, 12.0),
            ),
            side: HandlePosition::Right,
        }],
    );
    view.set_node_geometry(
        &store,
        n2,
        CanvasRect::new(CanvasPoint::new(320.0, 40.0), CanvasSize::new(200.0, 100.0)),
        &[MeasuredPort {
            id: p2,
            rect_in_node: CanvasRect::new(
                CanvasPoint::new(-4.0, 44.0),
                CanvasSize::new(12.0, 12.0),
            ),
            side: HandlePosition::Left,
        }],
    );

    let mut ctrl = CanvasController::new(InteractionConfig {
        alignment_snap_px: Some(8.0),
        ..InteractionConfig::default()
    });

    // 1. Drag node 2 vertically by -37px so its top (40 - 37 = 3) snaps to node 1's top (0)!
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

    // 2. Drag wire from p1 to p2 (now p2 anchor is at (316, 50))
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
    let preview = ctrl
        .presentation(&store, &view)
        .connection_preview
        .expect("active preview");
    assert_eq!(preview.target_port, Some(p2));
    assert_eq!(preview.valid, Some(true));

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
    assert!(
        !view
            .visible_edges(&store, ViewRect::new(ViewPoint::new(0.0, 0.0), vp_size))
            .is_empty()
    );

    // 3. Pulling occupied input port p2 and dropping on empty canvas disconnects edge
    ctrl.on_port_pointer_down(
        &store,
        &mut view,
        p2,
        ViewPoint::new(316.0, 50.0),
        &policy,
        None,
    );
    ctrl.on_pointer_move(
        &store,
        &mut view,
        ViewPoint::new(600.0, 300.0),
        vp_size,
        &policy,
        None,
    );
    let drop_out = ctrl.on_pointer_up(
        &store,
        &mut view,
        ViewPoint::new(600.0, 300.0),
        &policy,
        None,
    );
    assert_eq!(drop_out.changes, vec![GraphChange::Disconnect(edge_id)]);
    store.apply_changes(&drop_out.changes).unwrap();
    view.sync_graph(&store);
    assert!(store.graph().edges.is_empty());

    // 4. Dragging a fresh wire from p1 onto empty canvas emits WireDrop!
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
        ViewPoint::new(500.0, 260.0),
        vp_size,
        &policy,
        None,
    );
    let wire_drop_out = ctrl.on_pointer_up(
        &store,
        &mut view,
        ViewPoint::new(500.0, 260.0),
        &policy,
        None,
    );
    let drop = wire_drop_out.dropped_wire.expect("should emit WireDrop");
    assert_eq!(drop.from_port, p1);

    // 5. Marquee selects both nodes, DeleteSelection removes them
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

    let del_out = ctrl.on_key(&store, &mut view, CanvasKeyAction::DeleteSelection, &policy);
    store.apply_changes(&del_out.changes).unwrap();
    view.sync_graph(&store);
    assert!(store.graph().nodes.is_empty());
    assert!(view.selection.is_empty());
}

#[test]
fn reconnect_edge_preserves_id_and_updates_target() {
    let (mut store, _n1, p1, n2, p2) = two_node_store();
    let p2_alt = store
        .add_port(Port::new(n2, "in_b", PortDirection::In))
        .unwrap();
    let (edge_id, _) = store.connect(p1, p2).unwrap();

    store
        .apply_changes(&[GraphChange::Reconnect {
            edge: edge_id,
            endpoint: EdgeEndpoint::Target,
            to: p2_alt,
        }])
        .unwrap();
    assert_eq!(store.graph().edges[&edge_id].to, p2_alt);
    assert_eq!(store.graph().edges.len(), 1);
    assert!(store.is_port_connected(p2_alt));
    assert!(!store.is_port_connected(p2));
    let _ = Edge::new(p1, p2);
}
