use jellyflow::*;
use jellyflow_layout::*;

fn card(x: f32, y: f32) -> Node {
    Node::new("card", CanvasPoint::new(x, y), ()).with_fixed_size(CanvasSize::new(80., 60.))
}

fn frame(x: f32) -> Node {
    Node::container_frame(
        "frame",
        CanvasRect::new(CanvasPoint::new(x, 1000.), CanvasSize::new(600., 300.)),
        (),
    )
}

fn placed(result: &LayoutResult, id: NodeId) -> LayoutNodePosition {
    *result.nodes.iter().find(|n| n.node == id).unwrap()
}

fn tree() -> (GraphStore, NodeId, NodeId) {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(card(0., 0.));
    let child = graph.add_node(card(0., 500.).with_branch_parent(root, 0));
    graph.add_edge(Edge::between_nodes(root, child));
    (GraphStore::new(graph), root, child)
}

fn solve(store: &GraphStore, engine: &CanvasEngine) -> StampedLayoutResult {
    LayoutEngine::default()
        .compute_stamped(
            store,
            &LayoutGeometry::from_view(store, engine.view()),
            Some(engine),
        )
        .unwrap()
}

#[test]
fn prepared_moves_recheck_policy_and_equal_position_membership() {
    for mixed in [false, true] {
        let (mut store, root, child) = tree();
        let mut engine = CanvasEngine::default();
        if mixed {
            engine.set_layout_coordinate_policy(LayoutCoordinatePolicy::ProjectedNodesOnly);
        }
        engine.sync(&store);
        let stamp = DocumentStamp::of(&store);
        let solved = solve(&store, &engine);
        let prepared = solved
            .prepare_apply(&engine, &store, LayoutApplyOptions::default())
            .unwrap();
        assert!(
            prepared
                .batch()
                .changes
                .iter()
                .any(|c| matches!(c,GraphChange::MoveNodes(m) if m.iter().any(|p|p.0==child)))
        );
        if mixed {
            engine.apply_projected_scope_patch(
                &store,
                root,
                [(child, store.node(child).unwrap().pos)],
                [],
                [],
                true,
                false,
            );
        } else {
            engine.set_layout_coordinate_policy(LayoutCoordinatePolicy::ProjectedView);
        }
        assert!(
            solve(&store, &engine)
                .prepare_apply(&engine, &store, LayoutApplyOptions::default())
                .is_err()
        );
        assert!(apply_stamped_layout_to_engine(&mut engine, &mut store, prepared, false).is_err());
        assert_eq!(stamp, DocumentStamp::of(&store));
    }
}

#[test]
fn prepared_batch_expires_even_if_the_lock_is_released_again() {
    let (mut store, _, _) = tree();
    let mut engine = CanvasEngine::default();
    engine.sync(&store);
    let solved = solve(&store, &engine);
    let prepared = solved
        .prepare_apply(&engine, &store, LayoutApplyOptions::default())
        .unwrap();
    engine.set_layout_coordinate_policy(LayoutCoordinatePolicy::ProjectedView);
    engine.set_layout_coordinate_policy(LayoutCoordinatePolicy::PersistentDocument);
    assert!(
        solved
            .prepare_apply(&engine, &store, LayoutApplyOptions::default())
            .is_err()
    );
    assert!(apply_stamped_layout_to_engine(&mut engine, &mut store, prepared, false).is_err());
}

#[cfg(feature = "shoal")]
#[test]
fn stamped_routes_keep_the_geometry_origin_without_an_explicit_engine() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(0., 0.));
    let b = graph.add_node(card(450., 0.));
    let edge = graph.add_edge(Edge::between_nodes(a, b));
    let store = GraphStore::new(graph);
    let mut owner = CanvasEngine::default();
    owner.sync(&store);
    let mut sibling = owner.clone();
    let request = EdgeRouteRequest::new([edge])
        .with_geometry(LayoutGeometry::from_view(&store, owner.view()));
    let routes = route_edges_stamped(&store, &request, None).unwrap();
    assert!(routes.is_fresh_for(&store, Some(&owner)));
    assert!(!routes.is_fresh_for(&store, Some(&sibling)));
    assert!(routes.try_install_routes(&mut sibling, &store).is_err());
    let mismatched = route_edges_stamped(&store, &request, Some(&sibling)).unwrap();
    assert!(!mismatched.is_fresh_for(&store, Some(&sibling)));
    assert!(mismatched.try_install_routes(&mut sibling, &store).is_err());
    let locks = owner.view().coordinate_lock_rev();
    owner.replace_fold_compaction_overrides(
        [(a, [(a, CanvasPoint::new(120., 40.))].into_iter().collect())]
            .into_iter()
            .collect(),
        false,
    );
    assert_eq!(owner.view().coordinate_lock_rev(), locks);
    assert!(!routes.is_fresh_for(&store, Some(&owner)));
    assert!(routes.try_install_routes(&mut owner, &store).is_err());
}

#[test]
fn persisting_routes_requires_matching_final_placements() {
    let (store, _, _) = tree();
    let mut engine = CanvasEngine::default();
    engine.sync(&store);
    let solved = solve(&store, &engine);
    assert!(!solved.result.edge_routes.is_empty());
    let mut options = LayoutApplyOptions::default();
    options.include_edge_routes = true;
    solved.prepare_apply(&engine, &store, &options).unwrap();
    options.position_epsilon = 10000.;
    assert!(solved.prepare_apply(&engine, &store, &options).is_err());
    options.include_edge_routes = false;
    solved.prepare_apply(&engine, &store, &options).unwrap();
}

#[test]
fn timeline_binds_only_frames_in_the_expanded_scope() {
    let mut graph: Graph = Graph::new();
    let first = graph.add_node(frame(1000.));
    let second = graph.add_node(frame(2000.).with_branch_parent(first, 0));
    let third = graph.add_node(frame(3000.));
    let options = TimelineOptions::default()
        .with_lanes([first, second, third].map(|id| TimelineLane::default().with_container(id)));
    for (scope, expected) in [
        (LayoutScope::nodes([]), vec![]),
        (LayoutScope::nodes([second]), vec![second]),
        (LayoutScope::Branches(vec![first]), vec![first, second]),
        (LayoutScope::All, vec![first, second, third]),
    ] {
        let result = layout(
            &graph,
            &LayoutRequest::timeline(options.clone()).with_scope(scope),
        )
        .unwrap();
        assert_eq!(result.timeline.unwrap().lanes.len(), 3);
        assert_eq!(
            result.nodes.iter().map(|n| n.node).collect::<Vec<_>>(),
            expected
        );
        assert_eq!(result.solved_containers, expected.into_iter().collect());
    }
}

#[test]
fn timeline_item_scopes_bind_only_their_own_lane_frames() {
    let mut graph: Graph = Graph::new();
    let first = graph.add_node(frame(1000.));
    let second = graph.add_node(frame(2000.));
    let a = graph.add_node(card(0., 0.).with_container(first));
    let b = graph.add_node(card(0., 0.).with_container(second));
    let unrelated = graph.add_node(card(0., 0.));
    let options = TimelineOptions::default()
        .with_lanes([first, second].map(|id| TimelineLane::default().with_container(id)))
        .with_items([
            TimelineItemSpec::new(a, 0, TimelinePosition::Point(0.)),
            TimelineItemSpec::new(b, 1, TimelinePosition::Point(0.)),
            TimelineItemSpec::new(unrelated, 0, TimelinePosition::Point(1.)),
        ]);
    for (scope, expected) in [
        (LayoutScope::nodes([]), vec![]),
        (LayoutScope::nodes([unrelated]), vec![]),
        (LayoutScope::nodes([b]), vec![second]),
        (LayoutScope::nodes([a, b]), vec![first, second]),
    ] {
        let result = layout(
            &graph,
            &LayoutRequest::timeline(options.clone()).with_scope(scope),
        )
        .unwrap();
        assert_eq!(result.timeline.as_ref().unwrap().lanes.len(), 2);
        for &id in &expected {
            assert!(placed(&result, id).size.is_positive_finite());
        }
        assert_eq!(result.solved_containers, expected.into_iter().collect());
    }
    let hidden = layout(
        &graph,
        &LayoutRequest::timeline(options)
            .with_scope(LayoutScope::nodes([a]))
            .with_geometry(LayoutGeometry::default().with_visible_nodes([first, second])),
    )
    .unwrap();
    assert_eq!(hidden.solved_containers, [first].into_iter().collect());
}

#[test]
fn timeline_scoped_binding_defaults_omitted_items_to_lane_zero_and_last_spec_wins() {
    let mut graph: Graph = Graph::new();
    let first = graph.add_node(frame(1000.));
    let second = graph.add_node(frame(2000.));
    let item = graph.add_node(card(0., 0.).with_container(first));
    let lanes = [first, second].map(|id| TimelineLane::default().with_container(id));
    let omitted = layout(
        &graph,
        &LayoutRequest::timeline(TimelineOptions::default().with_lanes(lanes))
            .with_scope(LayoutScope::nodes([item])),
    )
    .unwrap();
    assert_eq!(omitted.solved_containers, [first].into_iter().collect());

    // An obsolete first entry cannot pull in a frame the final lane does not own.
    let options = TimelineOptions::default().with_lanes(lanes).with_items([
        TimelineItemSpec::new(item, 0, TimelinePosition::Point(0.)),
        TimelineItemSpec::new(item, 1, TimelinePosition::Point(1.)),
    ]);
    let request = LayoutRequest::timeline(options).with_scope(LayoutScope::nodes([item]));
    assert!(
        layout(&graph, &request)
            .unwrap()
            .solved_containers
            .is_empty()
    );
    graph.nodes.get_mut(&item).unwrap().container = Some(second);
    let duplicate = layout(&graph, &request).unwrap();
    assert_eq!(duplicate.solved_containers, [second].into_iter().collect());
}

#[test]
fn radial_summary_clears_the_intervening_wing_subtree() {
    let mut g: Graph = Graph::new();
    let root = g.add_node(card(0., 0.));
    let branch = |order, side| {
        card(0., 0.)
            .with_branch_parent(root, order)
            .with_branch_side(side)
    };
    let a = g.add_node(branch(0, BranchSide::Right));
    let x = g.add_node(branch(1, BranchSide::Left));
    let y = g.add_node(card(0., 0.).with_branch_parent(x, 0));
    let b = g.add_node(branch(2, BranchSide::Right));
    let s = g.add_node(card(0., 0.).with_branch_summary(BranchSummary::new(root, [a, b])));
    let result = layout(&g, &LayoutRequest::radial()).unwrap();
    let delta = placed(&result, s).pos - placed(&result, y).pos;
    assert!(delta.x.abs() >= 80. || delta.y.abs() >= 60.);
}

#[test]
fn a_pinned_child_reserves_space_even_in_one_radial_component() {
    let mut g: Graph = Graph::new();
    let root = g.add_node(card(0., 0.));
    let child = g.add_node(card(0., 0.).with_branch_parent(root, 0));
    let result = layout(
        &g,
        &LayoutRequest::radial()
            .with_constraints(LayoutConstraints::default().with_pinned_nodes([child])),
    )
    .unwrap();
    assert_eq!(placed(&result, child).pos, CanvasPoint::default());
    assert!(placed(&result, root).pos.x.abs() >= 80.);
}

#[test]
fn scoped_flextree_inherits_through_a_radial_ancestor() {
    let mut g: Graph = Graph::new();
    let p = g.add_node(card(0., 0.).with_branch_layout(BranchLayoutMode::TopDown));
    let a = g.add_node(
        card(0., 0.)
            .with_branch_parent(p, 0)
            .with_branch_layout(BranchLayoutMode::Radial),
    );
    let b = g.add_node(card(0., 0.).with_branch_parent(a, 0));
    let c = g.add_node(card(0., 0.).with_branch_parent(b, 0));
    for scope in [
        LayoutScope::All,
        LayoutScope::Branches(vec![a]),
        LayoutScope::Branches(vec![b]),
    ] {
        let result = layout(&g, &LayoutRequest::tree(TreeMode::Right).with_scope(scope)).unwrap();
        let delta = placed(&result, c).pos - placed(&result, b).pos;
        assert_eq!(delta.x, 0.);
        assert!(delta.y > 0.);
    }
}

#[test]
fn view_alignment_keeps_locked_references_and_their_carriers_stationary() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(0., 0.));
    let b = g.add_node(card(40., 0.));
    let c = g.add_node(card(300., 0.));
    let between = g.add_node(card(90., 0.));
    let f = g.add_node(frame(500.).with_container_collapsed(true));
    let child = g.add_node(card(520., 1010.).with_container(f));
    let mut engine = CanvasEngine::default();
    engine.set_layout_coordinate_policy(LayoutCoordinatePolicy::ProjectedNodesOnly);
    engine.apply_projected_scope_patch(
        &g,
        b,
        [
            (b, CanvasPoint::new(50., 0.)),
            (child, CanvasPoint::new(520., 1010.)),
        ],
        [],
        [],
        true,
        false,
    );
    let view = engine.view();
    assert!(
        distribute_nodes_in_view(
            &g,
            view,
            [a, b, c],
            jellyflow_layout::DistributeAxis::Horizontal
        )
        .is_none()
    );
    assert_eq!(
        distribute_nodes_in_view(
            &g,
            view,
            [a, b, between, c],
            jellyflow_layout::DistributeAxis::Horizontal
        ),
        Some(GraphChange::MoveNodes(vec![(
            between,
            CanvasPoint::new(175., 0.)
        )]))
    );
    assert_eq!(
        align_nodes_in_view(&g, view, [b, c], NodeAlignment::Left),
        Some(GraphChange::MoveNodes(vec![(c, CanvasPoint::new(50., 0.))]))
    );
    assert!(align_nodes_in_view(&g, view, [a, b, f], NodeAlignment::Left).is_none());
}

#[test]
fn canonical_measurement_keeps_the_still_valid_axis() {
    let mut graph: Graph = Graph::new();
    let id = graph.add_node(Node::new("card", CanvasPoint::default(), ()).with_fixed_width(120.));
    let mut view = CanvasView::new();
    view.sync_graph(&graph);
    view.set_node_geometry(
        &graph,
        id,
        CanvasRect::new(CanvasPoint::default(), CanvasSize::new(120., 80.)),
        None,
        MeasurementKind::Canonical,
    );
    graph.nodes.get_mut(&id).unwrap().sizing = NodeSizing::default();
    view.sync_graph(&graph);
    for geometry in [
        LayoutGeometry::sizes_from_view(&view),
        LayoutGeometry::from_view(&graph, &view),
    ] {
        assert_eq!(
            geometry.node_rect(&graph, id).unwrap().size,
            CanvasSize::new(view.default_node_size().width, 80.)
        );
    }
}
#[test]
fn duplicate_roots_and_coordinate_sets_are_budgeted_before_copying() {
    let g: Graph = Graph::new();
    let id = NodeId::from_u64(1);
    let mut request = LayoutRequest::default().with_budget(LayoutBudget::steps(64));
    request.scope = LayoutScope::Branches(vec![id; 128]);
    assert_eq!(layout(&g, &request), Err(LayoutError::WorkBudgetExceeded));
    request.scope = LayoutScope::nodes([]);
    request.constraints.container_fit = Some(ContainerFitOptions::new(
        ContainerFitMode::ExpandOnly,
        GroupPadding::default(),
    ));
    layout(&g, &request).unwrap();
    request
        .geometry
        .locked_coordinates
        .extend((1..=128).map(NodeId::from_u64));
    assert_eq!(layout(&g, &request), Err(LayoutError::WorkBudgetExceeded));
}

#[test]
fn zero_budget_rejects_a_million_nodes_without_visiting_them() {
    struct Large(Graph);
    jellyflow::delegate_graph_source!(impl for Large => |this| &this.0;
        overrides {
            fn node_count(&self) -> usize { 1_000_000 }
            fn exact_node_count(&self) -> Option<usize> { Some(1_000_000) }
            fn for_each_node(&self, _: &mut dyn FnMut(NodeFacts<'_>)) { panic!("unexpected traversal") }
        }
    );
    let request = LayoutRequest::freeform().with_budget(LayoutBudget::steps(0));
    assert_eq!(
        layout(&Large(Graph::new()), &request),
        Err(LayoutError::WorkBudgetExceeded)
    );
}

#[test]
fn zero_budget_stops_an_uncounted_source_at_the_first_node() {
    use std::cell::Cell;
    use std::ops::ControlFlow;

    struct Uncounted(Graph, Cell<usize>);
    impl GraphSource for Uncounted {
        fn source_id(&self) -> GraphId {
            self.0.source_id()
        }
        fn revisions(&self) -> Option<GraphRevisions> {
            None
        }
        fn node(&self, id: NodeId) -> Option<NodeFacts<'_>> {
            self.0.node(id)
        }
        fn for_each_node(&self, visit: &mut dyn FnMut(NodeFacts<'_>)) {
            self.0.for_each_node(&mut |node| {
                self.1.set(self.1.get() + 1);
                visit(node);
            });
        }
        fn try_for_each_node(
            &self,
            visit: &mut dyn FnMut(NodeFacts<'_>) -> ControlFlow<()>,
        ) -> ControlFlow<()> {
            self.0.try_for_each_node(&mut |node| {
                self.1.set(self.1.get() + 1);
                visit(node)
            })
        }
        fn edge(&self, id: EdgeId) -> Option<EdgeFacts<'_>> {
            self.0.edge(id)
        }
        fn for_each_edge(&self, visit: &mut dyn FnMut(EdgeFacts<'_>)) {
            self.0.for_each_edge(visit);
        }
    }
    let mut graph: Graph = Graph::new();
    for _ in 0..128 {
        graph.add_node(card(0., 0.));
    }
    let source = Uncounted(graph, Cell::new(0));
    let request = LayoutRequest::freeform().with_budget(LayoutBudget::steps(0));
    assert_eq!(
        layout(&source, &request),
        Err(LayoutError::WorkBudgetExceeded)
    );
    assert_eq!(source.1.get(), 1);
}

#[test]
fn freeform_checks_rectangles_after_anchor_rounding() {
    let m = 16_777_216.;
    let mut g: Graph = Graph::new();
    let fixed = g.add_node(card(m, 0.).with_fixed_size(CanvasSize::new(2., 20.)));
    let other = g.add_node(
        card(m, 0.)
            .with_fixed_size(CanvasSize::new(6., 20.))
            .with_origin((0.5, 0.)),
    );
    let mut options = FreeformOptions::default();
    options.direction = LayoutDirection::LeftToRight;
    options.node_gap = 0.;
    let result = layout(
        &g,
        &LayoutRequest::new(LayoutAlgorithm::Freeform(options))
            .with_constraints(LayoutConstraints::default().with_pinned_nodes([fixed])),
    )
    .unwrap();
    let moved = placed(&result, other);
    assert!(moved.pos.x - 3. >= m + 2.);
}

#[test]
fn reverse_freeform_push_advances_the_rounded_edge_of_a_wide_card() {
    for direction in [LayoutDirection::RightToLeft, LayoutDirection::BottomToTop] {
        let mut graph: Graph = Graph::new();
        let fixed = graph.add_node(card(0.2, 0.2));
        let moving = graph.add_node(
            card(1., 1.)
                .with_fixed_size(CanvasSize::new(1000., 1000.))
                .with_origin((1., 1.)),
        );
        let mut options = FreeformOptions::default();
        options.direction = direction;
        options.node_gap = 0.;
        let result = layout(
            &graph,
            &LayoutRequest::new(LayoutAlgorithm::Freeform(options))
                .with_constraints(LayoutConstraints::default().with_pinned_nodes([fixed])),
        )
        .unwrap();
        let moved = placed(&result, moving);
        let rect = node_bounds_checked(moved.pos, moved.size, (1., 1.)).unwrap();
        if direction == LayoutDirection::RightToLeft {
            assert!(rect.right() <= 0.2);
        } else {
            assert!(rect.bottom() <= 0.2);
        }
    }
}

#[test]
fn matrix_uses_the_midpoint_of_the_representable_gap() {
    let graph: Graph = Graph::new();
    let mut options = MatrixOptions::default()
        .with_rows(1)
        .with_cols(2)
        .with_col_gap(5.);
    options.min_cell_size = CanvasSize::new(241., 160.);
    let mut request = LayoutRequest::matrix(options);
    request.constraints.margin.width = 16_777_216.;
    let matrix = layout(&graph, &request).unwrap().matrix.unwrap();
    let end = matrix.cols[0].track_rect.right();
    let start = matrix.cols[1].track_rect.left();
    assert_ne!(end.midpoint(start), end + 2.5);
    assert_eq!(matrix.col_dividers, [end.midpoint(start)]);
}

#[test]
fn timeline_distinguishes_touching_tracks_and_lanes_from_lost_positive_gaps() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(0., 0.));
    let b = g.add_node(card(0., 0.));
    for lane in [0, 1] {
        let mut options = TimelineOptions::default().with_items([
            TimelineItemSpec::new(a, 0, TimelinePosition::Point(0.)),
            TimelineItemSpec::new(b, lane, TimelinePosition::Point(0.)),
        ]);
        options.margin.height = 33_554_432.;
        options.track_gap = 0.;
        options.lane_gap = 0.;
        layout(&g, &LayoutRequest::timeline(options.clone())).unwrap();
        if lane == 0 {
            options.track_gap = 1.;
        } else {
            options.lane_gap = 1.;
        }
        assert_eq!(
            layout(&g, &LayoutRequest::timeline(options)),
            Err(LayoutError::InvalidBounds)
        );
    }
}

#[cfg(feature = "shoal")]
#[test]
fn compound_solvers_reserve_the_expanded_extent_and_emit_only_the_header() {
    let mut graph: Graph = Graph::new();
    let outer = graph.add_node(frame(0.));
    let inner = graph.add_node(
        frame(50.)
            .with_container(outer)
            .with_extent(NodeExtent::Container)
            .with_container_collapsed(true),
    );
    let target = graph.add_node(card(1100., 1000.));
    let edge = graph.add_edge(Edge::between_nodes(inner, target));
    for request in [LayoutRequest::shoal(), LayoutRequest::grid()] {
        let result = layout(&graph, &request).unwrap();
        let parent = placed(&result, outer);
        let child = placed(&result, inner);
        assert_eq!(child.size, CanvasSize::new(600., 44.));
        let contact = result
            .edge_routes
            .iter()
            .find(|route| route.edge == edge)
            .unwrap()
            .points[0];
        assert!(CanvasRect::new(child.pos, child.size).contains_point(contact));
        assert!(
            CanvasRect::new(parent.pos, parent.size)
                .contains_rect(CanvasRect::new(child.pos, CanvasSize::new(600., 300.)))
        );
    }
}

#[cfg(feature = "shoal")]
#[test]
fn routing_suppresses_only_proxied_self_loops() {
    let mut g: Graph = Graph::new();
    let root = g.add_node(card(0., 0.));
    let child = g.add_node(card(500., 0.).with_branch_parent(root, 0));
    let hidden = g.add_edge(Edge::between_nodes(child, child));
    let visible = g.add_edge(Edge::between_nodes(root, root));
    let geometry = LayoutGeometry::default()
        .with_visible_nodes([root])
        .with_endpoint_proxies([(child, root)]);
    let result = route_edges(
        &g,
        &EdgeRouteRequest::new([hidden, visible]).with_geometry(geometry),
    )
    .unwrap();
    assert_eq!(
        result.routes.iter().map(|r| r.edge).collect::<Vec<_>>(),
        [visible]
    );
}

#[test]
fn persisted_routes_reject_omitted_resizes_pins_and_post_solve_fitting() {
    let mut graph: Graph = Graph::new();
    let group = graph.add_node(frame(0.));
    let a = graph.add_node(card(50., 1050.).with_container(group));
    let b = graph.add_node(card(300., 1050.).with_container(group));
    let edge = graph.add_edge(Edge::between_nodes(a, b));
    let store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    engine.sync(&store);
    let geometry = LayoutGeometry::from_view(&store, engine.view());
    let mut solved = layout_stamped(
        &store,
        &LayoutRequest::freeform().with_geometry(geometry.clone()),
        Some(&engine),
    )
    .unwrap();
    solved.result.edge_routes = vec![LayoutEdgeRoute::new(
        edge,
        vec![CanvasPoint::new(130., 1080.), CanvasPoint::new(300., 1080.)],
    )];
    let fit = ContainerFitOptions::new(ContainerFitMode::Tight, GroupPadding::all(10.));
    let options = LayoutApplyOptions::fitted(&geometry, fit).with_edge_routes(true);
    assert!(solved.prepare_apply(&engine, &store, options).is_err());
    solved.result.nodes.push(LayoutNodePosition::new(
        group,
        CanvasPoint::new(20., 1000.),
        CanvasPoint::new(270., 1100.),
        CanvasSize::new(500., 200.),
    ));
    solved.result.solved_containers.insert(group);
    solved
        .prepare_apply(
            &engine,
            &store,
            LayoutApplyOptions::geometry().with_edge_routes(true),
        )
        .unwrap();
    assert!(
        solved
            .prepare_apply(
                &engine,
                &store,
                LayoutApplyOptions::moves_only().with_edge_routes(true)
            )
            .is_err()
    );
    let pinned = ContainerFitOptions::default().with_pinned_containers([group]);
    assert!(
        solved
            .prepare_apply(
                &engine,
                &store,
                LayoutApplyOptions::fitted(&geometry, pinned).with_edge_routes(true)
            )
            .is_err()
    );
}
