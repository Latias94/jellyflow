use jellyflow::*;
use jellyflow_layout::*;

struct ControlledHostDoc {
    rows: Graph,
    rev: GraphRevisions,
    instance: u64,
}

delegate_graph_source!(impl for ControlledHostDoc => |this| &this.rows;
    overrides {
        fn instance_id(&self) -> Option<u64> { Some(self.instance) }
        fn revisions(&self) -> Option<GraphRevisions> { Some(self.rev) }
    }
);

fn card(x: f32) -> Node {
    Node::new("card", CanvasPoint::new(x, 0.), ()).with_sizing(NodeSizing::fixed(80., 60.))
}

#[test]
fn each_concurrent_write_invalidates_both_worker_products_before_installation() {
    let mut rows = Graph::new();
    let a = rows.add_node(card(0.));
    let b = rows.add_node(card(400.).with_branch_parent(a, 0));
    let edge = rows.add_edge(Edge::between_nodes(a, b));
    let doc = ControlledHostDoc {
        rows,
        instance: 4,
        rev: GraphRevisions::default(),
    };
    let mut pane = CanvasEngine::default();
    pane.sync(&doc);
    let geometry = LayoutGeometry::from_view(&doc, pane.view());
    let solved: StampedLayoutResult = LayoutEngine::default()
        .compute_stamped(&doc, &geometry, Some(&pane))
        .unwrap();
    let mut result = EdgeRouteResult::default();
    result.routes.push(LayoutEdgeRoute::new(
        edge,
        vec![
            CanvasPoint::new(80., 30.),
            CanvasPoint::new(240., 30.),
            CanvasPoint::new(400., 30.),
        ],
    ));
    let routes = StampedEdgeRouteResult::new(
        result,
        DocumentStamp::of(&doc),
        solved.view_layout_generation,
        solved.originating_pane,
    );
    let commands = [
        solved.try_into_batch(&doc).unwrap(),
        routes.try_into_batch(&doc).unwrap(),
    ];
    for edit in ["topology", "geometry", "reload"] {
        let mut updated = ControlledHostDoc {
            rows: doc.rows.clone(),
            instance: doc.instance,
            rev: doc.rev,
        };
        match edit {
            "topology" => {
                updated.rows.add_node(card(800.));
                updated.rev.topology += 1;
            }
            "geometry" => {
                updated.rows.nodes.get_mut(&b).unwrap().pos.x += 30.;
                updated.rev.geometry += 1;
            }
            _ => updated.instance += 1,
        }
        let expected = commands[0].validate(&updated).unwrap_err();
        if edit == "reload" {
            assert_eq!(expected, CommitError::StaleInstance);
        } else {
            assert!(matches!(expected, CommitError::StaleRevision { .. }));
        }
        assert_eq!(commands[1].validate(&updated), Err(expected.clone()));
        assert_eq!(solved.try_into_batch(&updated).unwrap_err(), expected);
        assert_eq!(routes.try_into_batch(&updated).unwrap_err(), expected);
        assert_eq!(
            solved.try_install_routes(&mut pane, &updated).unwrap_err(),
            expected
        );
        assert_eq!(
            routes.try_install_routes(&mut pane, &updated).unwrap_err(),
            expected
        );
        assert!(!pane.has_active_derived_route(edge));
    }
}

#[test]
fn independent_patches_supply_pane_geometry_without_persisting_positions() {
    let mut doc: Graph = Graph::new();
    let a = doc.add_node(card(0.));
    let b = doc.add_node(card(450.));
    let obstacle = doc.add_node(card(800.));
    let edge = doc.add_edge(Edge::between_nodes(a, b));
    let before = doc.clone();
    let doc = GraphStore::new(doc);
    let mut panes = [CanvasEngine::default(), CanvasEngine::default()];
    for (pane, y) in panes.iter_mut().zip([150., 410.]) {
        pane.sync(&doc);
        let positions = [(a, 40.), (obstacle, 265.), (b, 490.)].map(|(id, x)| {
            LayoutNodePosition::new(
                id,
                CanvasPoint::new(x, y),
                CanvasPoint::new(x + 40., y + 30.),
                CanvasSize::new(80., 60.),
            )
        });
        let patch: ViewLayoutPatch = LayoutResult::default()
            .with_nodes(positions)
            .to_view_layout_patch(&doc)
            .unwrap();
        patch.apply_to(
            pane,
            &doc,
            ViewLayoutScope { root: a },
            PatchMode::Merge,
            false,
        );
    }
    for (pane, y) in panes.iter_mut().zip([150., 410.]) {
        assert_eq!(
            pane.view().view_resting_pos(a),
            Some(doc.node(a).unwrap().pos)
        );
        pane.set_layout_coordinate_policy(LayoutCoordinatePolicy::ProjectedNodesOnly);
        let geometry = LayoutGeometry::from_view(&doc, pane.view());
        assert_eq!(
            geometry.node_position(&doc, a),
            Some(CanvasPoint::new(40., y))
        );
        assert_eq!(
            geometry.node_position(&doc, b),
            Some(CanvasPoint::new(490., y))
        );
        #[cfg(feature = "shoal")]
        {
            let request = EdgeRouteRequest::new([edge]).with_geometry(geometry);
            let routed = route_edges_stamped(&doc, &request, Some(pane)).unwrap();
            let points = &routed.result.routes[0].points;
            assert_eq!(points.first().unwrap().x, 120.);
            assert_eq!(points.last().unwrap().x, 490.);
            assert!(points.iter().any(|p| p.y < y || p.y > y + 60.));
            assert_eq!(routed.try_install_routes(pane, &doc), Ok(1));
            assert!(pane.has_active_derived_route(edge));
        }
    }
    assert!(doc.graph().edges.contains_key(&edge));
    assert_eq!(doc.graph(), &before);
}

#[test]
fn bad_geometry_reports_affected_records_without_partial_writes() {
    let mut doc: Graph = Graph::new();
    let frame = doc.add_node(Node::container_frame(
        "frame",
        CanvasRect::new(CanvasPoint::default(), CanvasSize::new(500., 300.)),
        (),
    ));
    let a = doc.add_node(card(30.).with_container(frame));
    let b = doc.add_node(card(640.));
    let edge = doc.add_edge(Edge::between_nodes(a, b));
    let mut geometry = LayoutGeometry::default();
    geometry
        .view_positions
        .insert(a, CanvasPoint::new(f32::NAN, 0.));
    let fit = try_fit_containers(
        &doc,
        &ContainerFitGeometry::from_geometry(&geometry),
        &ContainerFitOptions::new(ContainerFitMode::Tight, container_padding_all(8.)),
    );
    assert_eq!(fit.skipped_containers, [frame]);
    assert!(fit.changes.is_empty());
    let mut result = EdgeRouteResult::default();
    result.routes.push(
        LayoutEdgeRoute::new(edge, vec![CanvasPoint::default()])
            .with_label_center(Some(CanvasPoint::new(350., 60.))),
    );
    let invalid = result.try_into_changes_strict(&doc, 6.);
    assert!(invalid.changes.is_empty());
    assert_eq!(invalid.errors, [RouteChangeError::InvalidPolyline(edge)]);
    result.routes[0].points.push(CanvasPoint::new(640., 30.));
    let valid = result.try_into_changes_strict(&doc, 6.);
    assert!(valid.errors.is_empty());
    assert!(matches!(
        valid.changes.as_slice(),
        [
            GraphChange::SetEdgeRoute { .. },
            GraphChange::SetEdgeLabelPlacement { .. }
        ]
    ));
}

#[test]
fn specialized_geometry_is_borrowed_only_for_the_requested_layout() {
    let mut doc: Graph = Graph::new();
    let id = doc.add_node(card(0.));
    let lanes = TimelineOptions::default()
        .with_lanes([TimelineLane::default()])
        .with_items([TimelineItemSpec::new(id, 0, TimelinePosition::Point(2.))]);
    let grid = MatrixOptions::comparison(1, 1).with_items([(id, MatrixCellSpec::new(0, 0))]);
    let timeline = layout(&doc, &LayoutRequest::timeline(lanes)).unwrap();
    let matrix = layout(&doc, &LayoutRequest::matrix(grid)).unwrap();
    let bands = timeline.timeline_bands().unwrap();
    let cells: &MatrixGeometry = matrix.matrix_geometry().unwrap();
    assert_eq!(bands.len(), 1);
    assert!(std::ptr::eq(bands, timeline.timeline_bands().unwrap()));
    assert!(std::ptr::eq(cells, matrix.matrix_geometry().unwrap()));
    assert!(matrix.timeline_bands().is_none() && timeline.matrix_geometry().is_none());
}
