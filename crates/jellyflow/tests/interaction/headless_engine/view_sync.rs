use jellyflow::{
    CanvasPoint, CanvasRect, CanvasSize, CanvasView, EdgeAnchor, EdgeEndpoint, GraphChange,
    HandlePosition, MeasuredPort, MeasurementKind, Node, NodeId, NodeSizing, Port, PortDirection,
    StoreError, ViewPoint, ViewRect, ViewSize,
};

use super::support::{MathNode, SignalKind, two_node_store};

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
