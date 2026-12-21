use jellyflow::{
    CanvasPoint, EdgeAnchor, EdgeKind, Graph, GraphChange, Node, PasteOutcome, Port, PortDirection,
    StoreError,
};
#[cfg(feature = "json")]
use jellyflow::{CanvasRect, CanvasSize, Edge, EdgeRoute, GraphStore};

use super::support::{MathNode, SignalKind, two_node_store};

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
