use jellyflow::*;
use jellyflow_layout::*;

fn card(x: f32) -> Node {
    Node::new("card", CanvasPoint::new(x, 0.), ()).with_fixed_size(CanvasSize::new(80., 60.))
}

fn scene() -> (GraphStore, CanvasEngine, NodeId, NodeId, EdgeId) {
    let mut rows = Graph::new();
    let root = rows.add_node(card(0.));
    let child = rows.add_node(card(400.).with_branch_parent(root, 0));
    let edge = rows.add_edge(Edge::between_nodes(root, child));
    let store = GraphStore::new(rows);
    let mut engine = CanvasEngine::default();
    engine.sync(&store);
    (store, engine, root, child, edge)
}

fn solve<S: GraphSource>(
    store: &S,
    engine: &CanvasEngine,
    child: NodeId,
    edge: EdgeId,
) -> StampedLayoutResult {
    let geometry = LayoutGeometry::from_view(store, engine.view());
    let request = LayoutRequest::freeform().with_geometry(geometry);
    let mut scratch = LayoutScratch::default();
    let mut result =
        layout_stamped_with_scratch(store, &request, Some(engine), &mut scratch).unwrap();
    let again = layout_stamped_with_scratch(store, &request, Some(engine), &mut scratch).unwrap();
    assert_eq!(result.result, again.result);
    result.result.nodes = vec![LayoutNodePosition::new(
        child,
        CanvasPoint::new(300., 0.),
        CanvasPoint::new(340., 30.),
        CanvasSize::new(80., 60.),
    )];
    result.result.edge_routes = vec![
        LayoutEdgeRoute::new(
            edge,
            vec![
                CanvasPoint::new(80., 30.),
                CanvasPoint::new(170., 72.),
                CanvasPoint::new(300., 30.),
            ],
        )
        .with_label_center(Some(CanvasPoint::new(170., 72.))),
    ];
    result
}

#[test]
fn identical_generations_never_authorize_another_pane_or_a_clone() {
    let (mut store, engine, root, child, edge) = scene();
    let mut other = engine.clone();
    let solved = solve(&store, &engine, child, edge);
    assert_eq!(solved.originating_pane, Some(engine.pane_id()));
    assert_eq!(
        solved.view_layout_generation,
        Some(other.view().revisions().geometry)
    );
    assert_ne!(engine.pane_id(), other.pane_id());
    assert!(!solved.is_fresh_for(&store, Some(&other)));
    let scope = ViewLayoutScope { root };
    assert!(
        solved
            .try_apply_view_patch(&mut other, &store, scope, PatchMode::Merge, false)
            .is_err()
    );
    assert!(
        solved
            .prepare_apply(&other, &store, LayoutApplyOptions::default())
            .is_err()
    );
    let prepared = solved
        .prepare_apply(&engine, &store, LayoutApplyOptions::default())
        .unwrap();
    assert!(apply_stamped_layout_to_engine(&mut other, &mut store, prepared, true).is_err());
    assert!(solved.try_install_routes(&mut other, &store).is_err());
    let mut routes = EdgeRouteResult::default();
    routes.routes = solved.result.edge_routes;
    let stamped = StampedEdgeRouteResult::new(
        routes,
        solved.stamp,
        solved.view_layout_generation,
        solved.originating_pane,
    );
    assert!(stamped.try_install_routes(&mut other, &store).is_err());
    assert!(other.view().view_layout_overrides().is_empty());
    assert!(!other.has_active_derived_route(edge));
    assert!(!store.can_undo());
}

#[test]
fn preflight_rejects_bad_geometry_and_revalidates_before_writing() {
    let (mut store, mut engine, root, child, edge) = scene();
    let solved = solve(&store, &engine, child, edge);
    let options = LayoutApplyOptions::geometry();
    let mut malformed = solved.clone();
    malformed.result.edge_routes[0].label_center = Some(CanvasPoint::new(f32::NAN, 1.));
    assert!(matches!(
        malformed.prepare_apply(&engine, &store, &options),
        Err(LayoutError::Route(RouteChangeError::InvalidLabelCenter(_)))
    ));
    assert!(
        malformed
            .try_apply_view_patch(
                &mut engine,
                &store,
                ViewLayoutScope { root },
                PatchMode::Merge,
                false
            )
            .is_err()
    );
    let mut malformed = solved.clone();
    malformed.result.edge_routes[0].points.truncate(1);
    assert!(malformed.prepare_apply(&engine, &store, &options).is_err());
    let mut malformed = solved.clone();
    malformed.result.solved_containers.insert(child);
    assert!(malformed.prepare_apply(&engine, &store, &options).is_err());
    let geometry = LayoutGeometry::from_view(&store, engine.view()).with_visible_nodes([root]);
    let stale = layout_stamped(
        &store,
        &LayoutRequest::freeform().with_geometry(geometry),
        Some(&engine),
    )
    .unwrap();
    assert!(matches!(
        stale.prepare_apply(&engine, &store, &options),
        Err(LayoutError::StaleView)
    ));
    let prepared = solved.prepare_apply(&engine, &store, &options).unwrap();
    engine.set_view_collapsed(&store, root, Some(true));
    assert!(apply_stamped_layout_to_engine(&mut engine, &mut store, prepared, false).is_err());
    assert!(!store.can_undo());
    assert!(!engine.has_active_derived_route(edge));
}

#[test]
fn prepared_commit_installs_routes_after_the_geometry_revision_advances() {
    let (mut store, mut engine, _, child, edge) = scene();
    let solved = solve(&store, &engine, child, edge);
    let prepared = solved
        .prepare_apply(&engine, &store, LayoutApplyOptions::default())
        .unwrap();
    assert_eq!(
        prepared.batch().expected_geometry_rev,
        Some(store.revisions().geometry)
    );
    assert_eq!(prepared.batch().expected_instance_id, store.instance_id());
    let report = apply_stamped_layout_to_engine(&mut engine, &mut store, prepared, true).unwrap();
    assert_eq!(
        report.route_installation,
        RouteInstallationStatus::Installed
    );
    assert!(matches!(report.apply_outcome, ApplyOutcome::Applied(_)));
    assert_eq!(report.effects.apply_outcomes, [report.apply_outcome]);
    assert_eq!(report.effects.wake, Some(engine.wake_demand()));
    assert!(engine.has_active_derived_route(edge));
    assert!(engine.is_layout_animating());
    assert!(store.edge(edge).unwrap().waypoints.is_empty());
    assert_eq!(store.node(child).unwrap().pos.x, 300.);
    assert!(!solved.is_fresh_for(&store, Some(&engine)));
    assert!(store.undo());
    assert!(!store.can_undo());
}

struct DivergentStore {
    store: GraphStore,
    child: NodeId,
}
delegate_graph_source!(impl for DivergentStore => |this| &this.store;);
impl GraphCommandTarget for DivergentStore {
    fn apply_change_batch(&mut self, batch: &ChangeBatch) -> ApplyOutcome {
        batch.validate(self).unwrap();
        let mut wrong = batch.clone();
        wrong.changes = vec![GraphChange::MoveNodes(vec![(
            self.child,
            CanvasPoint::new(830., 0.),
        )])];
        self.store.apply_change_batch(&wrong)
    }
}

#[test]
fn same_base_wrong_receipt_keeps_committed_outcome_but_never_attaches_routes() {
    let (store, mut engine, _, child, edge) = scene();
    let mut target = DivergentStore { store, child };
    let solved = solve(&target, &engine, child, edge);
    let prepared = solved
        .prepare_apply(&engine, &target, LayoutApplyOptions::default())
        .unwrap();
    let report = apply_stamped_layout_to_engine(&mut engine, &mut target, prepared, false).unwrap();
    assert_eq!(
        report.route_installation,
        RouteInstallationStatus::PostCommitGeometryMismatch
    );
    let ApplyOutcome::Applied(receipt) = &report.apply_outcome else {
        panic!("{report:?}")
    };
    assert_eq!(receipt.base_revisions, solved.stamp.known_revisions());
    assert_eq!(report.effects.committed_receipts().next(), Some(receipt));
    assert_eq!(target.node(child).unwrap().pos.x, 830.);
    assert!(!engine.has_active_derived_route(edge));
}

#[test]
fn replace_scope_preserves_other_frames_routes_and_host_rounding() {
    let mut graph: Graph = Graph::new();
    let original = CanvasRect::new(CanvasPoint::default(), CanvasSize::new(500., 200.));
    let scopes = [0., 800.].map(|x| {
        let frame = graph.add_node(Node::container_frame("frame", original, ()));
        let member = graph.add_node(card(x).with_container(frame));
        let target = graph.add_node(card(x + 400.));
        let edge = graph.add_edge(Edge::between_nodes(member, target));
        (frame, member, edge)
    });
    let store = GraphStore::new(graph);
    let mut profile = CanvasProfile::default();
    profile.interaction.layout_coordinate_policy = LayoutCoordinatePolicy::ProjectedView;
    let mut engine = CanvasEngine::new(profile);
    engine.sync(&store);
    let host = HullOptions::new(23., 11.);
    engine.set_container_hull(scopes[0].0, Some(host));
    for ((frame, member, edge), x) in scopes.into_iter().zip([0., 800.]) {
        let mut patch = ViewLayoutPatch::default();
        let rect = CanvasRect::new(CanvasPoint::new(x, 50.), CanvasSize::new(140., 120.));
        patch
            .positions
            .insert(member, CanvasPoint::new(x + 30., 80.));
        patch.container_rects.insert(frame, rect);
        patch.derived_routes.push(DerivedEdgeRoute::new(
            edge,
            vec![CanvasPoint::new(x + 240., 80.)],
        ));
        let scope = ViewLayoutScope { root: frame };
        let effects = patch.apply_to(&mut engine, &store, scope, PatchMode::ReplaceScope, false);
        assert_eq!(effects.wake, Some(engine.wake_demand()));
        assert!(effects.redraw);
        ViewLayoutPatch::default().apply_to(&mut engine, &store, scope, PatchMode::Merge, false);
        assert_eq!(engine.view().node_rect(&store, frame), Some(rect));
        let captured = LayoutGeometry::from_view(&store, engine.view());
        assert_eq!(captured.node_rect(&store, frame), Some(rect));
        assert_eq!(engine.view().view_container_rect_overrides()[&frame], rect);
        assert!(engine.view().view_layout_overrides()[&frame].contains_key(&member));
        assert!(engine.has_active_derived_route(edge));
    }
    let [(a, _, ea), (b, _, eb)] = scopes;
    assert_eq!(engine.save_view_state().container_hulls[&a], host);
    for root in [a, b] {
        ViewLayoutPatch::default().apply_to(
            &mut engine,
            &store,
            ViewLayoutScope { root },
            PatchMode::ReplaceScope,
            false,
        );
        assert!(!engine.view().view_layout_overrides().contains_key(&root));
        assert_eq!(engine.view().node_rect(&store, root), Some(original));
        assert!(!engine.has_active_derived_route(ea));
        assert_eq!(engine.has_active_derived_route(eb), root == a);
        assert_eq!(engine.save_view_state().container_hulls[&a], host);
        assert_eq!(engine.view().container_hull(b).is_some(), root == a);
    }
    assert!(engine.view().view_container_rect_overrides().is_empty());
    assert!(!store.can_undo());
}

#[test]
fn stamped_patch_uses_the_declared_scope_and_consumes_its_generation() {
    let (store, mut engine, root, child, edge) = scene();
    let solved = solve(&store, &engine, child, edge);
    let scope = ViewLayoutScope { root };
    let effects = solved
        .try_apply_view_patch(&mut engine, &store, scope, PatchMode::ReplaceScope, true)
        .unwrap();
    assert_eq!(effects.wake, Some(engine.wake_demand()));
    assert!(effects.redraw);
    assert_eq!(engine.view().view_layout_overrides()[&root][&child].x, 300.);
    assert!(engine.has_active_derived_route(edge));
    assert!(!solved.is_fresh_for(&store, Some(&engine)));
    assert!(!store.can_undo());
    ViewLayoutPatch::default().apply_to(&mut engine, &store, scope, PatchMode::ReplaceScope, false);
    assert!(!engine.has_active_derived_route(edge));
}

#[test]
fn authored_routes_and_route_free_solves_have_distinct_reports() {
    let (mut store, mut engine, _, child, edge) = scene();
    let solved = solve(&store, &engine, child, edge);
    let prepared = solved
        .prepare_apply(
            &engine,
            &store,
            LayoutApplyOptions::geometry().with_edge_routes(true),
        )
        .unwrap();
    let report = apply_stamped_layout_to_engine(&mut engine, &mut store, prepared, false).unwrap();
    assert_eq!(
        report.route_installation,
        RouteInstallationStatus::SkippedAuthoredRoute
    );
    assert_eq!(report.effects.committed_receipts().count(), 1);
    assert!(!engine.has_active_derived_route(edge));
    assert_eq!(store.edge(edge).unwrap().waypoints.len(), 1);
    let mut solved = solve(&store, &engine, child, edge);
    let report = apply_stamped_layout_to_engine(&mut engine, &mut store, &solved, false).unwrap();
    assert_eq!(
        report.route_installation,
        RouteInstallationStatus::SkippedAuthoredRoute
    );
    assert_eq!(report.apply_outcome, ApplyOutcome::Noop);
    solved.result.edge_routes.clear();
    let report = apply_stamped_layout_to_engine(&mut engine, &mut store, solved, false).unwrap();
    assert_eq!(
        report.route_installation,
        RouteInstallationStatus::SkippedNoRoutes
    );
    assert_eq!(report.apply_outcome, ApplyOutcome::Noop);
}

#[test]
fn unrelated_geometry_write_invalidates_a_prepared_transaction() {
    let (mut store, mut engine, root, child, edge) = scene();
    let prepared = solve(&store, &engine, child, edge)
        .prepare_apply(&engine, &store, LayoutApplyOptions::geometry())
        .unwrap();
    store
        .apply_changes(&[GraphChange::MoveNodes(vec![(
            root,
            CanvasPoint::new(-10., 0.),
        )])])
        .unwrap();
    assert!(matches!(
        apply_stamped_layout_to_engine(&mut engine, &mut store, prepared, true),
        Err(LayoutError::Commit(CommitError::StaleRevision { .. }))
    ));
    assert_eq!(store.node(child).unwrap().pos.x, 400.);
    assert!(!engine.has_active_derived_route(edge));
}

#[test]
fn omitted_move_does_not_install_routes_for_an_unapplied_placement() {
    let (mut store, mut engine, _, child, edge) = scene();
    let solved = solve(&store, &engine, child, edge);
    assert!(solved.try_install_routes(&mut engine, &store).is_err());
    let prepared = solved
        .prepare_apply(
            &engine,
            &store,
            LayoutApplyOptions::geometry().with_moves(false),
        )
        .unwrap();
    let report = apply_stamped_layout_to_engine(&mut engine, &mut store, prepared, false).unwrap();
    assert_eq!(
        report.route_installation,
        RouteInstallationStatus::PostCommitGeometryMismatch
    );
    assert_eq!(report.apply_outcome, ApplyOutcome::Noop);
    assert!(!engine.has_active_derived_route(edge));
}

#[test]
fn projected_fixed_size_container_preserves_rect_across_consecutive_resolves() {
    let mut graph: Graph = Graph::new();
    let original = CanvasRect::new(CanvasPoint::default(), CanvasSize::new(500., 200.));
    let frame = graph.add_node(Node::container_frame("frame", original, ()));
    let member = graph.add_node(
        Node::new("member", CanvasPoint::new(20., 50.), ())
            .with_fixed_size(CanvasSize::new(80., 60.))
            .with_container(frame),
    );
    // Neighbor sits at x = 160: well inside the authored 500px width, outside the projected 120px width.
    let neighbor = graph.add_node(
        Node::new("neighbor", CanvasPoint::new(160., 50.), ())
            .with_fixed_size(CanvasSize::new(80., 60.)),
    );
    let edge = graph.add_edge(Edge::between_nodes(frame, neighbor));
    let other_original = CanvasRect::new(CanvasPoint::new(900., 0.), CanvasSize::new(400., 180.));
    let other_frame = graph.add_node(Node::container_frame("other", other_original, ()));
    let other_member = graph.add_node(
        Node::new("other_member", CanvasPoint::new(920., 40.), ())
            .with_fixed_size(CanvasSize::new(80., 60.))
            .with_container(other_frame),
    );
    let store = GraphStore::new(graph);
    let mut profile = CanvasProfile::default();
    profile.interaction.layout_coordinate_policy = LayoutCoordinatePolicy::ProjectedView;
    let mut engine = CanvasEngine::new(profile);
    engine.sync(&store);

    // Seed an independent second projected scope to verify consecutive solves stay scoped.
    let other_rect = CanvasRect::new(CanvasPoint::new(900., 20.), CanvasSize::new(120., 100.));
    let mut other_patch = ViewLayoutPatch::default();
    other_patch
        .positions
        .insert(other_member, CanvasPoint::new(920., 40.));
    other_patch.container_rects.insert(other_frame, other_rect);
    other_patch.apply_to(
        &mut engine,
        &store,
        ViewLayoutScope { root: other_frame },
        PatchMode::ReplaceScope,
        false,
    );

    let scope = ViewLayoutScope { root: frame };
    let padding = GroupPadding::all(20.);
    let expected = CanvasRect::new(CanvasPoint::new(0., 30.), CanvasSize::new(120., 100.));

    // Pass 1: Tight fit shrinks the fixed-size frame in view space without editing the document.
    let pass1_request = LayoutRequest::freeform()
        .with_scope(LayoutScope::Nodes([member].into()))
        .with_geometry(LayoutGeometry::from_view(&store, engine.view()))
        .with_constraints(
            LayoutConstraints::default()
                .with_container_fit(ContainerFitOptions::new(ContainerFitMode::Tight, padding)),
        );
    let pass1 = layout_stamped(&store, &pass1_request, Some(&engine)).unwrap();
    pass1
        .try_apply_view_patch(&mut engine, &store, scope, PatchMode::ReplaceScope, false)
        .unwrap();
    assert_eq!(engine.view().node_rect(&store, frame), Some(expected));
    assert_eq!(
        store.node(frame).unwrap().sizing,
        NodeSizing::fixed_size(original.size)
    );

    // Pass 2: Consecutive ExpandOnly re-solve must start from the projected 120x100 rect,
    // never snapping back to the authored 500x200 document size.
    let geom2 = LayoutGeometry::from_view(&store, engine.view());
    assert_eq!(geom2.node_rect(&store, frame), Some(expected));
    let pass2_request = LayoutRequest::freeform()
        .with_scope(LayoutScope::Nodes([member].into()))
        .with_geometry(geom2)
        .with_constraints(LayoutConstraints::default().with_container_fit(
            ContainerFitOptions::new(ContainerFitMode::ExpandOnly, padding),
        ));
    let pass2 = layout_stamped(&store, &pass2_request, Some(&engine)).unwrap();
    pass2
        .try_apply_view_patch(&mut engine, &store, scope, PatchMode::ReplaceScope, false)
        .unwrap();
    assert_eq!(engine.view().node_rect(&store, frame), Some(expected));
    assert_eq!(
        engine.view().node_rect(&store, other_frame),
        Some(other_rect)
    );

    // Pass 3: Consecutive pinned ContainerFit with include_containers=false must preserve
    // the projected 120x100 frame rect across ReplaceScope.
    let pass3_request = LayoutRequest::freeform()
        .with_scope(LayoutScope::Nodes([member].into()))
        .with_geometry(LayoutGeometry::from_view(&store, engine.view()))
        .with_constraints(
            LayoutConstraints::default().with_container_fit(
                ContainerFitOptions::new(ContainerFitMode::Tight, GroupPadding::all(50.))
                    .with_pinned_containers([frame]),
            ),
        );
    let pass3 = layout_stamped(&store, &pass3_request, Some(&engine)).unwrap();
    pass3
        .try_apply_view_patch(&mut engine, &store, scope, PatchMode::ReplaceScope, false)
        .unwrap();
    assert_eq!(engine.view().node_rect(&store, frame), Some(expected));

    // Pass 4: Consecutive Freeform with include_containers=true must collide against the
    // projected 120x100 rect (so neighbor at x=160 does not move) and keep the projected rect.
    let mut freeform = FreeformOptions::default();
    freeform.include_containers = true;
    let pass4_request = LayoutRequest::new(LayoutAlgorithm::Freeform(freeform))
        .with_scope(LayoutScope::Nodes([frame, neighbor].into()))
        .with_geometry(LayoutGeometry::from_view(&store, engine.view()));
    let pass4 = layout_stamped(&store, &pass4_request, Some(&engine)).unwrap();
    let placed_frame = pass4.result.nodes.iter().find(|n| n.node == frame).unwrap();
    let placed_neighbor = pass4
        .result
        .nodes
        .iter()
        .find(|n| n.node == neighbor)
        .unwrap();
    assert_eq!(placed_frame.size, expected.size);
    let expected_neighbor_x = expected.right() + freeform.node_gap;
    assert!(expected_neighbor_x < original.right());
    assert_eq!(
        placed_neighbor.pos,
        CanvasPoint::new(expected_neighbor_x, 50.)
    );
    pass4
        .try_apply_view_patch(&mut engine, &store, scope, PatchMode::ReplaceScope, false)
        .unwrap();
    assert_eq!(engine.view().node_rect(&store, frame), Some(expected));
    assert_eq!(
        engine.view().node_rect(&store, other_frame),
        Some(other_rect)
    );

    // Pass 5: Consecutive obstacle routing must anchor to the projected container boundary
    // (x=120), not the authored 500px edge.
    #[cfg(feature = "shoal")]
    {
        let route_req = EdgeRouteRequest::new([edge])
            .with_geometry(LayoutGeometry::from_view(&store, engine.view()));
        let routed = route_edges_stamped(&store, &route_req, Some(&engine)).unwrap();
        let points = &routed.result.routes[0].points;
        assert_eq!(points.first().unwrap().x, expected.right());
        assert_eq!(points.last().unwrap().x, expected_neighbor_x);
        assert_eq!(routed.try_install_routes(&mut engine, &store), Ok(1));
        assert!(engine.has_active_derived_route(edge));
    }
    let _ = edge;
    assert!(!store.can_undo());
}
