use jellyflow::{
    CanvasEngine, CanvasPoint, CanvasProfile, CanvasRect, CanvasSize, CommitError, DocumentStamp,
    Edge, EdgeRoute, Graph, GraphChange, GraphSource, GraphStore, LayoutCoordinatePolicy, Node,
};
use jellyflow_layout::*;

fn card(x: f32, y: f32) -> Node {
    Node::new("card", CanvasPoint::new(x, y), ()).with_fixed_size(CanvasSize::new(80., 60.))
}

#[test]
fn stamped_solves_reject_other_loadings_and_stale_geometry_before_installing() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(0., 0.));
    let b = graph.add_node(card(300., 0.).with_branch_parent(a, 0));
    let edge = graph.add_edge(Edge::between_nodes(a, b));
    let reload = GraphStore::new(graph.clone());
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    engine.sync(&store);
    let geometry = LayoutGeometry::from_view(&store, engine.view());
    let solve = LayoutEngine::default()
        .compute_stamped(&store, &geometry, Some(&engine))
        .unwrap();
    assert!(solve.is_fresh_for(&store, Some(&engine)));
    assert!(matches!(
        solve.try_into_batch(&reload),
        Err(CommitError::StaleInstance)
    ));
    let other: Graph = Graph::new();
    assert!(matches!(
        solve.try_into_batch(&other),
        Err(CommitError::StaleDocument { .. })
    ));
    let batch = solve.try_into_batch(&store).unwrap();
    assert_eq!(
        batch.expected_geometry_rev,
        Some(store.revisions().geometry)
    );
    let mut result = EdgeRouteResult::default();
    result.routes.push(LayoutEdgeRoute::new(
        edge,
        vec![
            CanvasPoint::new(80., 30.),
            CanvasPoint::new(200., 30.),
            CanvasPoint::new(300., 30.),
        ],
    ));
    let routes = StampedEdgeRouteResult::new(
        result,
        DocumentStamp::of(&store),
        solve.view_layout_generation,
        solve.originating_pane,
    );
    assert_eq!(
        routes.try_into_batch(&store).unwrap().expected_instance_id,
        store.instance_id()
    );
    engine.set_view_layout_overrides(a, [(a, CanvasPoint::new(0., 100.))], false);
    assert!(!solve.is_fresh_for(&store, Some(&engine)));
    assert!(matches!(
        routes.try_install_routes(&mut engine, &store),
        Err(CommitError::StaleRevision { .. })
    ));
    assert!(!engine.has_active_derived_route(edge));
    store
        .apply_changes(&[GraphChange::MoveNodes(vec![(
            b,
            CanvasPoint::new(400., 50.),
        )])])
        .unwrap();
    assert!(matches!(
        routes.try_into_batch(&store),
        Err(CommitError::StaleRevision { .. })
    ));
    assert!(matches!(
        solve.try_install_routes(&mut engine, &store),
        Err(CommitError::StaleRevision { .. })
    ));
    assert!(matches!(
        batch.validate(&store),
        Err(CommitError::StaleRevision { .. })
    ));
    assert!(!engine.has_active_derived_route(edge));
}

#[test]
fn unversioned_graph_rejects_stamped_layout_and_routes() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(0., 0.));
    let b = graph.add_node(card(300., 0.).with_branch_parent(a, 0));
    let edge = graph.add_edge(Edge::between_nodes(a, b));
    assert_eq!(graph.revisions(), None);
    let mut engine = CanvasEngine::default();
    engine.sync(&graph);
    let solve = layout_stamped(&graph, &LayoutRequest::freeform(), Some(&engine)).unwrap();
    let mut result = EdgeRouteResult::default();
    result.routes.push(LayoutEdgeRoute::new(
        edge,
        vec![CanvasPoint::new(80., 30.), CanvasPoint::new(300., 30.)],
    ));
    let routes = StampedEdgeRouteResult::new(
        result,
        solve.stamp,
        solve.view_layout_generation,
        solve.originating_pane,
    );

    assert!(!solve.is_fresh_for(&graph, Some(&engine)));
    assert!(!routes.is_fresh_for(&graph, Some(&engine)));
    for error in [
        solve.try_into_batch(&graph).unwrap_err(),
        routes.try_into_batch(&graph).unwrap_err(),
        solve.try_install_routes(&mut engine, &graph).unwrap_err(),
        routes.try_install_routes(&mut engine, &graph).unwrap_err(),
    ] {
        assert!(matches!(
            error,
            CommitError::StaleRevision {
                expected_topology: None,
                expected_geometry: None,
                ..
            }
        ));
    }
    assert!(!engine.has_active_derived_route(edge));
}

#[test]
fn invalid_polyline_never_writes_a_label_and_valid_routes_honor_radius() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(0., 0.));
    let b = graph.add_node(card(200., 0.));
    let edge = graph.add_edge(Edge::between_nodes(a, b));
    let mut routed = EdgeRouteResult::default();
    routed.routes.push(
        LayoutEdgeRoute::new(edge, vec![CanvasPoint::default()])
            .with_label_center(Some(CanvasPoint::new(140., 30.))),
    );
    let report = routed.try_into_changes_strict(&graph, 8.);
    assert_eq!(report.errors, [RouteChangeError::InvalidPolyline(edge)]);
    assert!(report.changes.is_empty());
    assert!(
        LayoutResult::default()
            .with_edge_routes(routed.routes.clone())
            .into_changes(
                &graph,
                &LayoutApplyOptions::geometry().with_edge_routes(true)
            )
            .is_empty()
    );
    routed.routes[0].points.push(CanvasPoint::new(200., 30.));
    let changes = routed.into_changes_with_radius(&graph, 8.);
    assert!(
        matches!(&changes[..], [GraphChange::SetEdgeRoute { route, .. }, GraphChange::SetEdgeLabelPlacement {..}] if *route == EdgeRoute::polyline_rounded(8.))
    );
}

#[test]
fn compound_patch_preserves_measurements_and_fits_in_the_local_frame() {
    let mut graph: Graph = Graph::new();
    let frame = graph.add_node(Node::container_frame(
        "frame",
        CanvasRect::new(CanvasPoint::default(), CanvasSize::new(300., 300.)),
        (),
    ));
    let a = graph.add_node(card(10., 10.).with_container(frame));
    let store = GraphStore::new(graph);
    let mut profile = CanvasProfile::default();
    profile.interaction.layout_coordinate_policy = LayoutCoordinatePolicy::ProjectedView;
    let mut engine = CanvasEngine::new(profile);
    engine.sync(&store);
    let before = engine.view().measured_node_sizes();
    let pos = CanvasPoint::new(600., 120.);
    let size = CanvasSize::new(120., 100.);
    let patch = LayoutResult::default()
        .with_nodes([
            LayoutNodePosition::new(
                frame,
                CanvasPoint::new(580., 100.),
                CanvasPoint::new(640., 150.),
                size,
            ),
            LayoutNodePosition::new(
                a,
                pos,
                CanvasPoint::new(640., 150.),
                CanvasSize::new(80., 60.),
            ),
        ])
        .with_solved_containers([frame])
        .to_view_layout_patch(&store)
        .unwrap();
    patch.apply_to(
        &mut engine,
        &store,
        ViewLayoutScope { root: frame },
        PatchMode::Merge,
        false,
    );
    assert_eq!(patch.container_rects[&frame].size, size);
    assert!(engine.view().container_hull(frame).is_some());
    assert_eq!(engine.view().measured_node_sizes(), before);
    assert_eq!(store.node(a).unwrap().pos, CanvasPoint::new(10., 10.));
    let mut geometry = LayoutGeometry::from_view(&store, engine.view());
    assert_eq!(geometry.node_position(&store, a), Some(pos));
    assert_eq!(
        geometry.node_rect(&store, a),
        engine.view().node_rect(&store, a)
    );
    let padding = container_padding_trbl(2., 3., 4., 1.);
    assert_eq!(padding, container_padding_ltrb(1., 2., 3., 4.));
    let options = ContainerFitOptions::new(ContainerFitMode::Tight, padding);
    assert_eq!(ContainerPadding::from(options.padding), padding);
    let report = try_fit_containers(
        &store,
        &ContainerFitGeometry::from_geometry(&geometry),
        &options,
    );
    assert!(report.skipped_containers.is_empty());
    assert!(report.changes.contains(&GraphChange::MoveNodes(vec![(
        frame,
        CanvasPoint::new(599., 118.)
    )])));
    geometry
        .view_positions
        .insert(a, CanvasPoint::new(f32::NAN, 0.));
    let report = try_fit_containers(
        &store,
        &ContainerFitGeometry::from_geometry(&geometry),
        &options,
    );
    assert_eq!(report.skipped_containers, [frame]);
    assert!(report.changes.is_empty());
}

#[cfg(feature = "shoal")]
#[test]
fn pane_routes_use_local_contacts_and_local_obstacles() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(0., 0.));
    let b = graph.add_node(card(450., 0.));
    let obstacle = graph.add_node(card(690., 100.));
    let edge = graph.add_edge(Edge::between_nodes(a, b));
    let store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    engine.sync(&store);
    engine.set_view_layout_overrides(
        a,
        [
            (a, CanvasPoint::new(40., 150.)),
            (b, CanvasPoint::new(490., 150.)),
            (obstacle, CanvasPoint::new(265., 150.)),
        ],
        false,
    );
    let geometry = LayoutGeometry::from_view(&store, engine.view());
    let rects = [a, obstacle, b].map(|id| geometry.node_rect(&store, id).unwrap());
    let request = EdgeRouteRequest::new([edge]).with_geometry(geometry);
    let solve = route_edges_stamped(&store, &request, Some(&engine)).unwrap();
    let points = &solve.result.routes[0].points;
    assert_eq!(points.first().unwrap().x, rects[0].right());
    assert_eq!(points.last().unwrap().x, rects[2].left());
    assert!(
        points
            .iter()
            .any(|point| point.y < rects[1].top() || point.y > rects[1].bottom())
    );
    assert_eq!(solve.try_install_routes(&mut engine, &store), Ok(1));
}
