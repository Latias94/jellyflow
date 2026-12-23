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
    assert!(engine.set_layout_coordinate_policy(LayoutCoordinatePolicy::ProjectedView));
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

#[test]
fn projected_patch_doc_switch_clone_external_routes_and_hull_isolation() {
    let make_doc = || {
        let mut graph: Graph = Graph::new();
        let orig_a = CanvasRect::new(CanvasPoint::new(0., 0.), CanvasSize::new(400., 200.));
        let orig_b = CanvasRect::new(CanvasPoint::new(600., 0.), CanvasSize::new(400., 200.));
        let frame_a = graph.add_node(Node::container_frame("frame_a", orig_a, ()));
        let member_a = graph.add_node(card(20.).with_container(frame_a));
        let frame_b = graph.add_node(Node::container_frame("frame_b", orig_b, ()));
        let member_b = graph.add_node(card(620.).with_container(frame_b));
        let target = graph.add_node(card(1200.));
        let ext_a = graph.add_node(card(1500.));
        let ext_b = graph.add_node(card(1800.));
        let edge_a = graph.add_edge(Edge::between_nodes(member_a, target));
        let edge_b = graph.add_edge(Edge::between_nodes(member_b, target));
        let edge_ext = graph.add_edge(Edge::between_nodes(ext_a, ext_b));
        (
            GraphStore::new(graph),
            frame_a,
            member_a,
            frame_b,
            member_b,
            edge_a,
            edge_b,
            edge_ext,
            orig_a,
            orig_b,
        )
    };

    let (doc_a, frame_a, member_a, frame_b, member_b, edge_a, edge_b, edge_ext, orig_a, _orig_b) =
        make_doc();
    let (doc_b, ..) = make_doc();

    let mut profile = CanvasProfile::default();
    profile.interaction.layout_coordinate_policy = LayoutCoordinatePolicy::ProjectedView;
    let mut engine = CanvasEngine::new(profile);
    engine.sync(&doc_a);

    // Explicit host hull on frame_a and external derived route on edge_ext.
    let host_hull = HullOptions::new(15., 9.);
    assert!(engine.set_container_hull(frame_a, Some(host_hull)));
    let ext_route = DerivedEdgeRoute::new(edge_ext, vec![CanvasPoint::new(1650., 100.)]);
    assert!(engine.set_derived_edge_routes(&doc_a, [ext_route]));

    // Apply two independent projected scopes.
    let rect_a = CanvasRect::new(CanvasPoint::new(10., 20.), CanvasSize::new(140., 100.));
    let rect_b = CanvasRect::new(CanvasPoint::new(610., 20.), CanvasSize::new(140., 100.));
    let mut patch_a = ViewLayoutPatch::default();
    patch_a
        .positions
        .insert(member_a, CanvasPoint::new(30., 40.));
    patch_a.container_rects.insert(frame_a, rect_a);
    patch_a.derived_routes.push(DerivedEdgeRoute::new(
        edge_a,
        vec![CanvasPoint::new(300., 40.)],
    ));
    let mut patch_b = ViewLayoutPatch::default();
    patch_b
        .positions
        .insert(member_b, CanvasPoint::new(630., 40.));
    patch_b.container_rects.insert(frame_b, rect_b);
    patch_b.derived_routes.push(DerivedEdgeRoute::new(
        edge_b,
        vec![CanvasPoint::new(900., 40.)],
    ));
    let scope_a = ViewLayoutScope { root: frame_a };
    let scope_b = ViewLayoutScope { root: frame_b };
    patch_a.apply_to(&mut engine, &doc_a, scope_a, PatchMode::ReplaceScope, false);
    patch_b.apply_to(&mut engine, &doc_a, scope_b, PatchMode::ReplaceScope, false);

    // Synthetic projected hull on frame_b must never pollute save_view_state().container_hulls,
    // while explicit host hull on frame_a remains persisted.
    assert!(engine.view().container_hull(frame_b).is_some());
    let saved = engine.save_view_state();
    assert_eq!(saved.container_hulls.get(&frame_a), Some(&host_hull));
    assert!(!saved.container_hulls.contains_key(&frame_b));

    // Switching policy to PersistentDocument deactivates synthetic projected hulls & overrides.
    let mut doc_policy = profile;
    doc_policy.interaction.layout_coordinate_policy = LayoutCoordinatePolicy::PersistentDocument;
    engine.set_profile(doc_policy);
    assert!(engine.view().container_hull(frame_b).is_none());
    assert!(engine.view().container_hull(frame_a).is_some());
    assert!(engine.view().view_container_rect_overrides().is_empty());
    engine.set_profile(profile);
    assert!(engine.view().container_hull(frame_b).is_some());
    assert_eq!(engine.view().node_rect(&doc_a, frame_b), Some(rect_b));

    // Cloning CanvasEngine isolates ReplaceScope mutations cleanly (no shared static state).
    let mut cloned = engine.clone();
    ViewLayoutPatch::default().apply_to(
        &mut cloned,
        &doc_a,
        scope_a,
        PatchMode::ReplaceScope,
        false,
    );
    assert_eq!(cloned.view().node_rect(&doc_a, frame_a), Some(orig_a));
    assert_eq!(cloned.view().node_rect(&doc_a, frame_b), Some(rect_b));
    assert!(!cloned.has_active_derived_route(edge_a));
    assert!(cloned.has_active_derived_route(edge_b));
    assert!(cloned.has_active_derived_route(edge_ext));
    // Original engine is completely unaffected by clone's ReplaceScope.
    assert_eq!(engine.view().node_rect(&doc_a, frame_a), Some(rect_a));
    assert!(engine.has_active_derived_route(edge_a));
    assert!(engine.has_active_derived_route(edge_b));
    assert!(engine.has_active_derived_route(edge_ext));

    // Also verify external route installed via route_edges_stamped survives ReplaceScope.
    #[cfg(feature = "shoal")]
    {
        let routed = route_edges_stamped(
            &doc_a,
            &EdgeRouteRequest::new([edge_ext])
                .with_geometry(LayoutGeometry::from_view(&doc_a, engine.view())),
            Some(&engine),
        )
        .unwrap();
        assert_eq!(routed.try_install_routes(&mut engine, &doc_a), Ok(1));
        assert!(engine.has_active_derived_route(edge_ext));
    }

    // Clearing scope_a on original preserves scope_b AND external derived route edge_ext.
    ViewLayoutPatch::default().apply_to(
        &mut engine,
        &doc_a,
        scope_a,
        PatchMode::ReplaceScope,
        false,
    );
    assert_eq!(engine.view().node_rect(&doc_a, frame_a), Some(orig_a));
    assert_eq!(engine.view().node_rect(&doc_a, frame_b), Some(rect_b));
    assert!(!engine.has_active_derived_route(edge_a));
    assert!(engine.has_active_derived_route(edge_b));
    assert!(engine.has_active_derived_route(edge_ext));

    // Re-apply scope_a, then switch DocA -> DocB -> DocA: old scopes must NEVER resurrect.
    patch_a.apply_to(&mut engine, &doc_a, scope_a, PatchMode::ReplaceScope, false);
    assert_eq!(engine.view().node_rect(&doc_a, frame_a), Some(rect_a));
    assert!(engine.has_active_derived_route(edge_a));
    engine.sync(&doc_b);
    assert!(engine.view().view_container_rect_overrides().is_empty());
    engine.sync(&doc_a);
    assert!(engine.view().view_layout_overrides().is_empty());
    assert!(engine.view().view_container_rect_overrides().is_empty());
    assert!(engine.view().container_hull(frame_b).is_none());
    assert!(!engine.has_active_derived_route(edge_a));
    assert!(!engine.has_active_derived_route(edge_b));
    assert_eq!(engine.view().node_rect(&doc_a, frame_a), Some(orig_a));
    // Applying a single scope on DocA after returning must not resurrect scope_b.
    patch_a.apply_to(&mut engine, &doc_a, scope_a, PatchMode::Merge, false);
    assert_eq!(engine.view().node_rect(&doc_a, frame_a), Some(rect_a));
    assert!(
        !engine
            .view()
            .view_container_rect_overrides()
            .contains_key(&frame_b)
    );
    assert!(!engine.has_active_derived_route(edge_b));
}

#[test]
fn projected_collapsed_container_preserves_size_and_moves_under_replace_and_merge() {
    let mut graph: Graph = Graph::new();
    let original = CanvasRect::new(CanvasPoint::new(0., 0.), CanvasSize::new(500., 200.));
    let frame = graph.add_node(Node::container_frame("frame", original, ()));
    let member = graph.add_node(
        Node::new("member", CanvasPoint::new(20., 50.), ())
            .with_fixed_size(CanvasSize::new(80., 60.))
            .with_container(frame),
    );
    // Pinned blocker sits at x = 0..100, overlapping the collapsed frame header at (0, 30).
    let blocker = graph.add_node(
        Node::new("blocker", CanvasPoint::new(0., 30.), ())
            .with_fixed_size(CanvasSize::new(100., 44.)),
    );
    let store = GraphStore::new(graph);
    let mut profile = CanvasProfile::default();
    profile.interaction.layout_coordinate_policy = LayoutCoordinatePolicy::ProjectedView;
    let mut engine = CanvasEngine::new(profile);
    engine.sync(&store);

    let scope = ViewLayoutScope { root: frame };
    let projected = CanvasRect::new(CanvasPoint::new(0., 30.), CanvasSize::new(120., 100.));

    // Pass 1: Tight fit shrinks the fixed-size frame in projected view space.
    let pass1 = layout_stamped(
        &store,
        &LayoutRequest::freeform()
            .with_scope(LayoutScope::Nodes([member].into()))
            .with_geometry(LayoutGeometry::from_view(&store, engine.view()))
            .with_constraints(LayoutConstraints::default().with_container_fit(
                ContainerFitOptions::new(ContainerFitMode::Tight, GroupPadding::all(20.)),
            )),
        Some(&engine),
    )
    .unwrap();
    pass1
        .try_apply_view_patch(&mut engine, &store, scope, PatchMode::ReplaceScope, false)
        .unwrap();
    assert_eq!(engine.view().node_rect(&store, frame), Some(projected));

    // Collapse the projected container.
    assert!(engine.set_view_container_collapsed(&store, frame, Some(true)));
    let header_before = engine.view().node_rect(&store, frame).unwrap();
    assert_eq!(header_before.origin, projected.origin);
    assert_eq!(header_before.size.width, projected.size.width);

    // Pass 2: Consecutive Freeform solve with pinned blocker translates the collapsed frame.
    let mut freeform = FreeformOptions::default();
    freeform.include_containers = true;
    let solve_collapsed = |eng: &CanvasEngine| {
        let req = LayoutRequest::new(LayoutAlgorithm::Freeform(freeform))
            .with_scope(LayoutScope::Nodes([frame, blocker].into()))
            .with_geometry(LayoutGeometry::from_view(&store, eng.view()))
            .with_constraints(LayoutConstraints::default().with_pinned_nodes([blocker]));
        layout_stamped(&store, &req, Some(eng)).unwrap()
    };

    for mode in [PatchMode::ReplaceScope, PatchMode::Merge] {
        let mut eng = engine.clone();
        let pass2 = solve_collapsed(&eng);
        let patch2 = pass2.result.to_view_layout_patch(&store).unwrap();
        let expected_x = 100. + freeform.node_gap;
        let expected_expanded = CanvasRect::new(CanvasPoint::new(expected_x, 30.), projected.size);
        assert_eq!(patch2.container_rects.get(&frame), Some(&expected_expanded));

        pass2
            .try_apply_view_patch(&mut eng, &store, scope, mode, false)
            .unwrap();
        // Neither ReplaceScope reverts to authored 500x200 nor Merge freezes at old x = 0.
        assert_eq!(
            eng.view().expanded_node_rect(frame),
            Some(expected_expanded)
        );
        assert_eq!(
            eng.view().node_rect(&store, frame),
            Some(CanvasRect::new(
                expected_expanded.origin,
                header_before.size
            ))
        );
        assert_eq!(
            eng.view().view_resting_pos(member),
            Some(CanvasPoint::new(20. + expected_x, 50.))
        );

        // Expanding reveals the translated projected expanded rect with carried member inside.
        assert!(eng.set_view_container_collapsed(&store, frame, Some(false)));
        assert_eq!(eng.view().node_rect(&store, frame), Some(expected_expanded));
        assert_eq!(
            eng.view().view_resting_pos(member),
            Some(CanvasPoint::new(20. + expected_x, 50.))
        );
    }
}

#[test]
fn stationary_collapsed_container_retains_carried_hidden_members_under_replace_scope() {
    let mut graph: Graph = Graph::new();
    let frame = graph.add_node(
        Node::container_frame(
            "frame",
            CanvasRect::new(CanvasPoint::new(0., 0.), CanvasSize::new(160., 120.)),
            (),
        )
        .with_container_collapsed(true),
    );
    let member = graph.add_node(
        Node::new("member", CanvasPoint::new(20., 30.), ())
            .with_fixed_size(CanvasSize::new(80., 60.))
            .with_container(frame),
    );
    let blocker = graph.add_node(
        Node::new("blocker", CanvasPoint::new(0., 0.), ())
            .with_fixed_size(CanvasSize::new(100., 44.)),
    );
    let store = GraphStore::new(graph);
    let mut profile = CanvasProfile::default();
    profile.interaction.layout_coordinate_policy = LayoutCoordinatePolicy::ProjectedView;
    let mut engine = CanvasEngine::new(profile);
    engine.sync(&store);

    let scope = ViewLayoutScope { root: frame };
    let mut freeform = FreeformOptions::default();
    freeform.include_containers = true;

    // Pass 1: Blocker pushes collapsed frame right, carrying hidden member with it.
    let pass1 = layout_stamped(
        &store,
        &LayoutRequest::new(LayoutAlgorithm::Freeform(freeform))
            .with_scope(LayoutScope::Nodes([frame, blocker].into()))
            .with_geometry(LayoutGeometry::from_view(&store, engine.view()))
            .with_constraints(LayoutConstraints::default().with_pinned_nodes([blocker])),
        Some(&engine),
    )
    .unwrap();
    pass1
        .try_apply_view_patch(&mut engine, &store, scope, PatchMode::ReplaceScope, false)
        .unwrap();
    let shifted_frame_pos = engine.view().view_resting_pos(frame).unwrap();
    let shifted_member_pos = engine.view().view_resting_pos(member).unwrap();
    assert!(shifted_frame_pos.x > 0.);
    assert_eq!(
        shifted_member_pos,
        CanvasPoint::new(20. + shifted_frame_pos.x, 30.)
    );

    // Pass 2: Consecutive re-solve where the collapsed frame is now stationary.
    // ReplaceScope must still retain the carried hidden member at its shifted view position.
    let pass2 = layout_stamped(
        &store,
        &LayoutRequest::new(LayoutAlgorithm::Freeform(freeform))
            .with_scope(LayoutScope::Nodes([frame, blocker].into()))
            .with_geometry(LayoutGeometry::from_view(&store, engine.view()))
            .with_constraints(LayoutConstraints::default().with_pinned_nodes([blocker])),
        Some(&engine),
    )
    .unwrap();
    let view_positions = pass2.result.try_to_view_positions(&store).unwrap();
    assert_eq!(view_positions.get(&frame), Some(&shifted_frame_pos));
    assert_eq!(view_positions.get(&member), Some(&shifted_member_pos));
    pass2
        .try_apply_view_patch(&mut engine, &store, scope, PatchMode::ReplaceScope, false)
        .unwrap();
    assert_eq!(
        engine.view().view_resting_pos(frame),
        Some(shifted_frame_pos)
    );
    assert_eq!(
        engine.view().view_resting_pos(member),
        Some(shifted_member_pos)
    );

    // Expanding verifies the hidden member stayed inside the shifted container.
    assert!(engine.set_view_container_collapsed(&store, frame, Some(false)));
    assert_eq!(
        engine.view().view_resting_pos(member),
        Some(shifted_member_pos)
    );
    assert!(!store.can_undo());
}

#[test]
fn prepared_apply_rejects_pre_fit_routes_when_container_fit_changes_solved_frame() {
    let mut graph: Graph = Graph::new();
    let original = CanvasRect::new(CanvasPoint::new(0., 0.), CanvasSize::new(500., 200.));
    let frame = graph.add_node(Node::container_frame("frame", original, ()));
    let member = graph.add_node(
        Node::new("member", CanvasPoint::new(20., 50.), ())
            .with_fixed_size(CanvasSize::new(80., 60.))
            .with_container(frame),
    );
    let neighbor = graph.add_node(
        Node::new("neighbor", CanvasPoint::new(620., 50.), ())
            .with_fixed_size(CanvasSize::new(80., 60.)),
    );
    let edge = graph.add_edge(Edge::between_nodes(frame, neighbor));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    engine.sync(&store);

    let mut freeform = FreeformOptions::default();
    freeform.include_containers = true;
    let request = LayoutRequest::new(LayoutAlgorithm::Freeform(freeform))
        .with_scope(LayoutScope::Nodes([frame, member, neighbor].into()))
        .with_geometry(LayoutGeometry::from_view(&store, engine.view()))
        .with_constraints(LayoutConstraints::default().with_container_fit(
            ContainerFitOptions::new(ContainerFitMode::Tight, GroupPadding::all(20.)),
        ));
    let mut solved = layout_stamped(&store, &request, Some(&engine)).unwrap();
    // Simulate solver-computed pre-fit route anchored to the pre-fit 500x200 frame boundary.
    solved.result.edge_routes = vec![LayoutEdgeRoute::new(
        edge,
        vec![
            CanvasPoint::new(500., 100.),
            CanvasPoint::new(560., 100.),
            CanvasPoint::new(620., 80.),
        ],
    )];

    let prepared = solved
        .prepare_apply(&engine, &store, LayoutApplyOptions::geometry())
        .unwrap();
    let report = apply_stamped_layout_to_engine(&mut engine, &mut store, prepared, false).unwrap();
    assert!(matches!(report.apply_outcome, ApplyOutcome::Applied(_)));
    // The container fit committed its resized/moved bounds (0, 30, 120x100)...
    assert_eq!(store.node(frame).unwrap().pos, CanvasPoint::new(0., 30.));
    assert_eq!(
        store.node(frame).unwrap().sizing,
        NodeSizing::fixed(120., 100.)
    );
    // ...but the pre-fit route must be rejected as PostCommitGeometryMismatch and never installed.
    assert_eq!(
        report.route_installation,
        RouteInstallationStatus::PostCommitGeometryMismatch
    );
    assert!(!engine.has_active_derived_route(edge));
}

#[test]
fn expand_only_fit_fast_path_emits_fixed_sizing_for_view_container_rect() {
    let mut graph: Graph = Graph::new();
    // Authored 500x200 container centered at (250, 100) with origin (0.5, 0.5).
    let frame = graph.add_node(
        Node::new("frame", CanvasPoint::new(250., 100.), ())
            .with_is_container(true)
            .with_fixed_size(CanvasSize::new(500., 200.))
            .with_origin((0.5, 0.5)),
    );
    let member = graph.add_node(
        Node::new("member", CanvasPoint::new(40., 50.), ())
            .with_fixed_size(CanvasSize::new(60., 40.))
            .with_container(frame),
    );
    let auto_frame = graph.add_node(
        Node::new("auto", CanvasPoint::new(700., 0.), ())
            .with_is_container(true)
            .with_sizing(NodeSizing::auto()),
    );
    let auto_member = graph.add_node(
        Node::new("auto_member", CanvasPoint::new(720., 20.), ())
            .with_fixed_size(CanvasSize::new(60., 40.))
            .with_container(auto_frame),
    );
    let mut store = GraphStore::new(graph);
    let mut profile = CanvasProfile::default();
    profile.interaction.layout_coordinate_policy = LayoutCoordinatePolicy::ProjectedView;
    let mut engine = CanvasEngine::new(profile);
    engine.sync(&store);

    let projected_rect = CanvasRect::new(CanvasPoint::new(10., 20.), CanvasSize::new(180., 140.));
    assert!(engine.set_view_container_rect_overrides([(frame, projected_rect)]));

    let options = ContainerFitOptions::new(ContainerFitMode::ExpandOnly, GroupPadding::all(10.));
    let fit_geom = ContainerFitGeometry::from_view(&store, engine.view());
    let report = try_fit_containers(&store, &fit_geom, &options);
    assert!(report.skipped_containers.is_empty());
    assert!(report.changes.iter().any(|change| {
        matches!(
            change,
            GraphChange::ResizeNode { node, sizing }
                if *node == frame && *sizing == NodeSizing::fixed_size(projected_rect.size)
        )
    }));
    // Non-overridden Auto container keeps its Auto sizing on the ExpandOnly fast path.
    assert!(!report.changes.iter().any(|change| {
        matches!(change, GraphChange::ResizeNode { node, .. } if *node == auto_frame)
    }));

    // Applying LayoutResult::into_changes produces consistent (rect, pos, sizing) in the document.
    let request = LayoutRequest::freeform()
        .with_scope(LayoutScope::Nodes([member, auto_member].into()))
        .with_geometry(LayoutGeometry::from_view(&store, engine.view()))
        .with_constraints(LayoutConstraints::default().with_container_fit(options));
    let changes = layout(&store, &request)
        .unwrap()
        .try_into_changes(&store, &LayoutApplyOptions::geometry())
        .unwrap();
    store.apply_changes(&changes).unwrap();
    let updated = store.node(frame).unwrap();
    assert_eq!(updated.sizing, NodeSizing::fixed_size(projected_rect.size));
    assert_eq!(
        node_bounds_checked(
            updated.pos,
            updated.sizing.resolve(None, CanvasSize::new(1., 1.)),
            updated.origin
        ),
        Some(projected_rect)
    );
}

struct RejectingStore {
    store: GraphStore,
}
delegate_graph_source!(impl for RejectingStore => |this| &this.store;);
impl GraphCommandTarget for RejectingStore {
    fn apply_change_batch(&mut self, _: &ChangeBatch) -> ApplyOutcome {
        ApplyOutcome::Rejected(CommitError::InvalidGeometry)
    }
}

#[test]
fn apply_stamped_layout_rejection_populates_wake_and_invalid_route_is_atomic() {
    // Part A: Rejection populates wake + mirror flags on CanvasEffects.
    let (store, mut engine, _, child, edge) = scene();
    let mut rejecting = RejectingStore { store };
    let solved = solve(&rejecting, &engine, child, edge);
    let prepared = solved
        .prepare_apply(&engine, &rejecting, LayoutApplyOptions::geometry())
        .unwrap();
    let report =
        apply_stamped_layout_to_engine(&mut engine, &mut rejecting, prepared, false).unwrap();
    assert_eq!(
        report.apply_outcome,
        ApplyOutcome::Rejected(CommitError::InvalidGeometry)
    );
    assert_eq!(
        report.route_installation,
        RouteInstallationStatus::NotCommitted
    );
    let wake = engine.wake_demand();
    assert_eq!(report.effects.wake, Some(wake));
    assert_eq!(report.effects.needs_tick, wake.needs_tick());
    assert_eq!(report.effects.needs_visual_frame, wake.needs_visual_frame());
    assert_eq!(report.effects.rejections().count(), 1);
    assert!(!engine.has_active_derived_route(edge));

    // Part B: InvalidRoute pre-validates ALL eligible routes atomically (never partially installs).
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(0.));
    let b = graph.add_node(card(400.));
    let c = graph.add_node(card(800.));
    let e_ok = graph.add_edge(Edge::between_nodes(a, b));
    let mut hidden_edge = Edge::between_nodes(b, c);
    hidden_edge.hidden = true;
    let e_hidden = graph.add_edge(hidden_edge);
    let e_structural = graph.add_edge(Edge::between_nodes(a, c).with_kind(EdgeKind::Structural));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    engine.sync(&store);

    // Case B1: hidden edge mixed with valid edge e_ok.
    let mut solved_hidden = solve(&store, &engine, b, e_ok);
    solved_hidden.result.nodes.clear();
    solved_hidden.result.edge_routes = vec![
        LayoutEdgeRoute::new(
            e_ok,
            vec![
                CanvasPoint::new(80., 30.),
                CanvasPoint::new(240., 80.),
                CanvasPoint::new(400., 30.),
            ],
        ),
        LayoutEdgeRoute::new(
            e_hidden,
            vec![
                CanvasPoint::new(480., 30.),
                CanvasPoint::new(640., 80.),
                CanvasPoint::new(800., 30.),
            ],
        ),
    ];
    let prepared = solved_hidden
        .prepare_apply(&engine, &store, LayoutApplyOptions::geometry())
        .unwrap();
    let report = apply_stamped_layout_to_engine(&mut engine, &mut store, prepared, false).unwrap();
    assert_eq!(
        report.route_installation,
        RouteInstallationStatus::InvalidRoute
    );
    assert!(
        !engine.has_active_derived_route(e_ok),
        "e_ok must not be partially installed when e_hidden is invalid"
    );
    assert!(!engine.has_active_derived_route(e_hidden));

    // Case B2: suppressed structural edge under DerivedFromBranchHierarchy mixed with e_ok.
    let mut mindmap_engine = CanvasEngine::new(CanvasProfile::mindmap_derived());
    mindmap_engine.sync(&store);
    let mut solved_struct = solve(&store, &mindmap_engine, b, e_ok);
    solved_struct.result.nodes.clear();
    solved_struct.result.edge_routes = vec![
        LayoutEdgeRoute::new(
            e_ok,
            vec![
                CanvasPoint::new(80., 30.),
                CanvasPoint::new(240., 80.),
                CanvasPoint::new(400., 30.),
            ],
        ),
        LayoutEdgeRoute::new(
            e_structural,
            vec![
                CanvasPoint::new(80., 30.),
                CanvasPoint::new(440., 90.),
                CanvasPoint::new(800., 30.),
            ],
        ),
    ];
    let prepared = solved_struct
        .prepare_apply(&mindmap_engine, &store, LayoutApplyOptions::geometry())
        .unwrap();
    let report =
        apply_stamped_layout_to_engine(&mut mindmap_engine, &mut store, prepared, false).unwrap();
    assert_eq!(
        report.route_installation,
        RouteInstallationStatus::InvalidRoute
    );
    assert!(
        !mindmap_engine.has_active_derived_route(e_ok),
        "e_ok must not be partially installed when e_structural is suppressed"
    );
    assert!(!mindmap_engine.has_active_derived_route(e_structural));
}

#[test]
fn try_fit_containers_emits_move_nodes_when_view_container_rect_matches_fit_pos() {
    let projected_rect = CanvasRect::new(CanvasPoint::new(10., 20.), CanvasSize::new(180., 140.));
    let projected_center = CanvasPoint::new(100., 90.);
    let padding = GroupPadding::all(10.);

    // Member sits symmetrically inside `projected_rect` with `padding` so BOTH ExpandOnly and
    // Tight compute `fit.rect == projected_rect` and `fit.pos == (100, 90) == base.position_of`.
    // Authored frame sits at (250, 100) with origin (0.5, 0.5), so document pos != fit.pos.
    let build_scene = |authored_size: CanvasSize, member_rect: CanvasRect| {
        let mut graph: Graph = Graph::new();
        let frame = graph.add_node(
            Node::new("frame", CanvasPoint::new(250., 100.), ())
                .with_is_container(true)
                .with_fixed_size(authored_size)
                .with_origin((0.5, 0.5)),
        );
        let member = graph.add_node(
            Node::new("member", member_rect.origin, ())
                .with_fixed_size(member_rect.size)
                .with_container(frame),
        );
        let store = GraphStore::new(graph);
        let mut profile = CanvasProfile::default();
        profile.interaction.layout_coordinate_policy = LayoutCoordinatePolicy::ProjectedView;
        let mut engine = CanvasEngine::new(profile);
        engine.sync(&store);
        assert!(engine.set_view_container_rect_overrides([(frame, projected_rect)]));
        (store, engine, frame, member)
    };

    let tight_member = CanvasRect::new(CanvasPoint::new(20., 30.), CanvasSize::new(160., 120.));
    let inner_member = CanvasRect::new(CanvasPoint::new(40., 50.), CanvasSize::new(60., 40.));

    for (label, authored_size, member_rect, mode, affected_target) in [
        (
            "expand_only_all",
            CanvasSize::new(500., 200.),
            inner_member,
            ContainerFitMode::ExpandOnly,
            None,
        ),
        (
            "expand_only_same_size_move_only",
            projected_rect.size,
            inner_member,
            ContainerFitMode::ExpandOnly,
            None,
        ),
        (
            "tight_all",
            CanvasSize::new(500., 200.),
            tight_member,
            ContainerFitMode::Tight,
            None,
        ),
        (
            "expand_only_affected_frame",
            CanvasSize::new(500., 200.),
            inner_member,
            ContainerFitMode::ExpandOnly,
            Some(true),
        ),
        (
            "expand_only_affected_member",
            CanvasSize::new(500., 200.),
            inner_member,
            ContainerFitMode::ExpandOnly,
            Some(false),
        ),
        (
            "tight_affected_frame",
            CanvasSize::new(500., 200.),
            tight_member,
            ContainerFitMode::Tight,
            Some(true),
        ),
        (
            "tight_affected_member",
            CanvasSize::new(500., 200.),
            tight_member,
            ContainerFitMode::Tight,
            Some(false),
        ),
    ] {
        let (mut store, engine, frame, member) = build_scene(authored_size, member_rect);
        let mut fit_geom = ContainerFitGeometry::from_view(&store, engine.view());
        if let Some(use_frame) = affected_target {
            fit_geom =
                fit_geom.with_affected_nodes(&store, [if use_frame { frame } else { member }]);
        }
        let options = ContainerFitOptions::new(mode, padding);
        let report = try_fit_containers(&store, &fit_geom, &options);
        assert!(
            report.skipped_containers.is_empty(),
            "{label}: unexpected skipped containers {:?}",
            report.skipped_containers
        );
        assert!(
            report.changes.iter().any(|change| {
                matches!(
                    change,
                    GraphChange::MoveNodes(moves) if moves.contains(&(frame, projected_center))
                )
            }),
            "{label}: expected MoveNodes for frame to {projected_center:?}, got {:?}",
            report.changes
        );

        store.apply_changes(&report.changes).unwrap();
        let updated = store.node(frame).unwrap();
        let bounds = node_bounds_checked(
            updated.pos,
            updated.sizing.resolve(None, CanvasSize::new(1., 1.)),
            updated.origin,
        )
        .expect("updated frame bounds must be valid");
        assert_eq!(bounds, projected_rect, "{label}: document bounds mismatch");
        assert!(
            bounds.contains_rect(member_rect),
            "{label}: document bounds {bounds:?} must enclose member {member_rect:?}"
        );
    }

    // Pre-applied move via `after_moves` for `frame` itself must still avoid a duplicate MoveNodes.
    let (store, engine, frame, _) = build_scene(CanvasSize::new(500., 200.), tight_member);
    let after =
        ContainerFitGeometry::after_moves(&store, engine.view(), &[(frame, projected_center)]);
    let report = try_fit_containers(
        &store,
        &after,
        &ContainerFitOptions::new(ContainerFitMode::Tight, padding),
    );
    assert!(
        !report
            .changes
            .iter()
            .any(|change| matches!(change, GraphChange::MoveNodes(_))),
        "after_moves with frame already at fit.pos should not emit duplicate MoveNodes: {:?}",
        report.changes
    );
}
