use jellyflow::*;

fn grid() -> GraphStore {
    let mut graph = Graph::new();
    let mut nodes = Vec::new();
    for i in 0..5000 {
        let pos = CanvasPoint::new((i % 100) as f32 * 280., (i / 100) as f32 * 160.);
        let node =
            graph.add_node(Node::new("card", pos, ()).with_fixed_size(CanvasSize::new(200., 96.)));
        let input = graph
            .add_port(Port::new(node, "i", PortDirection::In).with_capacity(PortCapacity::Multi));
        let output = graph.add_port(Port::new(node, "o", PortDirection::Out));
        nodes.push((node, input, output));
    }
    for (i, &(node, _, output)) in nodes.iter().enumerate() {
        for j in [i + 1, i + 100] {
            if j < nodes.len() && (j == i + 100 || j % 100 != 0) {
                let (next, input, _) = nodes[j];
                graph.add_edge(Edge::between_ports(node, output, next, input));
            }
        }
    }
    GraphStore::new(graph).with_policy(GraphPolicy::dag())
}

fn cached(view: &CanvasView, store: &GraphStore) -> usize {
    store
        .graph()
        .edges
        .keys()
        .filter(|&&id| view.edge_route(id).is_some())
        .count()
}

#[test]
fn cold_frame_and_panning_match_every_eager_path() {
    let store = grid();
    let mut engine = CanvasEngine::new(CanvasProfile::shader_graph());
    engine.sync(&store);
    assert_eq!(cached(engine.view(), &store), 0);
    let mut eager = engine.view().clone();
    eager.refresh_routes(&store);
    assert_eq!(cached(&eager, &store), 9850);

    let size = ViewSize::new(1440., 900.);
    let viewport = ViewRect::new(ViewPoint::default(), size);
    let mut previous = 0;
    for (x, y) in [
        (0., 0.),
        (840., 480.),
        (14000., 4000.),
        (26400., 7100.),
        (0., 0.),
    ] {
        let camera = ViewportTransform::new(CanvasPoint::new(-x, -y), 1.).unwrap();
        engine.set_viewport(camera);
        let query = viewport
            .to_canvas_rect(camera)
            .unwrap()
            .expand(32.)
            .unwrap();
        // Scan the eager cache directly so a shared index bug cannot mask a missing edge.
        let mut expected: Vec<_> = store
            .graph()
            .edges
            .keys()
            .copied()
            .filter(|&id| eager.edge_route(id).unwrap().bounds.intersects(query))
            .collect();
        expected.sort_unstable();
        let mount = engine.begin_frame(&store, size);
        assert_eq!(mount.visible_edges, expected);
        let after_begin = cached(engine.view(), &store);
        let frame = engine.finish_frame(&store, mount, []);
        let after_finish = cached(engine.view(), &store);
        assert_eq!(after_begin, after_finish);
        let mut painted = Vec::new();
        for item in frame
            .edge_plan
            .resting_edges
            .iter()
            .chain(&frame.edge_plan.elevated_edges)
        {
            let id = item.authored_edge().unwrap();
            assert_eq!(
                frame
                    .edge_plan
                    .path(item, engine.view())
                    .unwrap()
                    .to_owned(),
                eager.edge_route(id).unwrap().path
            );
            painted.push(id);
        }
        painted.sort_unstable();
        assert_eq!(painted, expected);
        eprintln!(
            "pan ({x}, {y}): begin={after_begin}, finish={after_finish}, painted={}",
            painted.len()
        );
        if previous == 0 {
            assert_eq!(frame.foreground_nodes.len(), 42);
            assert_eq!(painted.len(), 66);
        }
        if previous > 0 && x == 0. {
            assert_eq!(after_finish, previous);
        } else {
            assert!((1..400).contains(&(after_finish - previous)));
        }
        previous = after_finish;
    }
}

fn card(x: f32, y: f32) -> Node {
    Node::new("card", CanvasPoint::new(x, y), ()).with_fixed_size(CanvasSize::new(100., 60.))
}

fn synced(graph: &Graph) -> CanvasView {
    let mut view = CanvasView::new();
    view.sync_graph(graph);
    view
}

fn check_crossing(graph: &Graph, id: EdgeId, point: CanvasPoint) {
    let size = ViewSize::new(160., 120.);
    let screen = ViewPoint::new(point.x, point.y);
    let cold = synced(graph);
    assert!(
        cold.visible_nodes(graph, ViewRect::new(ViewPoint::default(), size), 0.)
            .is_empty()
    );
    assert!(cold.edge_route(id).is_none());
    assert_eq!(
        cold.pick_layer(graph, screen, 3., 4.),
        CanvasHitTarget::Edge(id)
    );
    let mut hit = cold.clone();
    assert_eq!(hit.pick_edge(graph, screen, 4.), Some(id));
    assert!(hit.edge_route(id).is_some());
    let mut marquee = cold.clone();
    let rect = CanvasRect::from_points(point, point)
        .unwrap()
        .expand(4.)
        .unwrap();
    assert_eq!(marquee.edges_in_rect(graph, rect), [id]);
    assert!(marquee.edge_route(id).is_some());
    let mut knife = cold;
    let offset = CanvasPoint::new(8., -8.);
    assert_eq!(
        knife.edges_crossing_segment(graph, point - offset, point + offset),
        [id]
    );
    assert!(knife.edge_route(id).is_some());

    let mut engine = CanvasEngine::default();
    let mount = engine.begin_frame(graph, size);
    assert_eq!(mount.visible_edges, [id]);
    let frame = engine.finish_frame(graph, mount, []);
    let item = &frame.edge_plan.resting_edges[0];
    assert_eq!(item.authored_edge(), Some(id));
    assert_eq!(
        frame.edge_plan.path(item, engine.view()),
        Some((&hit.edge_route(id).unwrap().path).into())
    );
    assert_eq!(
        frame.hit_plan.pick(engine.view(), graph, screen),
        HitTarget::Edge(id)
    );
}

#[test]
fn offscreen_endpoints_cross_view_for_each_route_family() {
    let point = CanvasPoint::new(80., 60.);
    for route in [
        EdgeRoute::Straight,
        EdgeRoute::bezier(),
        EdgeRoute::MindmapBranch {
            curvature: 2. / 3.,
            underline: true,
        },
        EdgeRoute::smooth_step(),
        EdgeRoute::orthogonal(),
        EdgeRoute::arc(0.5),
        EdgeRoute::polyline(),
    ] {
        let mut graph = Graph::new();
        let start = graph.add_node(card(-2020., -970.));
        let end_y = if matches!(route, EdgeRoute::Arc { .. } | EdgeRoute::Polyline { .. }) {
            -970.
        } else {
            1030.
        };
        let end = graph.add_node(card(2080., end_y));
        let mut edge = Edge::with_anchors(
            start,
            EdgeAnchor::side(HandlePosition::Right),
            end,
            EdgeAnchor::side(HandlePosition::Left),
            (),
        )
        .with_route(route);
        if route == EdgeRoute::polyline() {
            edge.waypoints = vec![CanvasPoint::new(-200., 60.), CanvasPoint::new(300., 60.)];
        }
        let id = graph.add_edge(edge);
        check_crossing(&graph, id, point);
    }
}

#[test]
fn bezier_controls_and_same_node_detours_reach_outside_the_endpoint_box() {
    let mut graph = Graph::new();
    let right = EdgeAnchor::side(HandlePosition::Right);
    let a = graph.add_node(card(-130., -1970.));
    let b = graph.add_node(card(-130., 2030.));
    let id = graph.add_edge(
        Edge::with_anchors(a, right, b, right, ()).with_route(EdgeRoute::bezier_with_curvature(2.)),
    );
    let midpoint = synced(&graph)
        .resolve_edge_route(&graph, id)
        .unwrap()
        .geometry_midpoint;
    assert!(midpoint.x > 100.);
    check_crossing(&graph, id, midpoint);

    let mut graph = Graph::new();
    let node = graph.add_node(card(-1020., -540.).with_fixed_size(CanvasSize::new(100., 1200.)));
    let point = CanvasPoint::new(80., 60.);
    let id = graph.add_edge(
        Edge::with_anchors(
            node,
            EdgeAnchor::side_at(HandlePosition::Right, 0.25),
            node,
            EdgeAnchor::side_at(HandlePosition::Right, 0.75),
            (),
        )
        .with_route(EdgeRoute::orthogonal().with_center(Some(point))),
    );
    check_crossing(&graph, id, point);
}

#[test]
fn movement_fold_and_focus_replace_even_unresolved_bounds() {
    let mut graph = Graph::new();
    let parent = graph.add_node(card(-5000., 30.));
    let child = graph.add_node(card(4500., 30.).with_branch_parent(parent, 0));
    let other = graph.add_node(card(6000., 30.));
    let id = graph.add_edge(Edge::reference(child, other).with_route(EdgeRoute::Straight));
    let mut view = synced(&graph);
    let viewport = ViewRect::new(ViewPoint::default(), ViewSize::new(160., 120.));
    assert!(view.visible_edge_ids(&graph, viewport, None).is_empty());
    assert!(view.edge_route(id).is_none());
    let mut delta = GraphDelta::default();
    delta.dirty_nodes.push(child);
    graph.nodes.get_mut(&child).unwrap().pos.x = -4000.;
    view.sync_delta(&graph, &delta);
    assert_eq!(view.visible_edge_ids(&graph, viewport, None), [id]);
    graph.nodes.get_mut(&child).unwrap().pos.x = 4300.;
    view.sync_delta(&graph, &delta);
    assert!(view.edge_route(id).is_none());
    assert!(view.visible_edge_ids(&graph, viewport, None).is_empty());
    assert!(view.edge_route(id).is_none());
    view.set_view_collapsed(&graph, parent, Some(true));
    assert!(view.is_edge_proxied(id));
    assert_eq!(view.visible_edge_ids(&graph, viewport, None), [id]);
    assert_eq!(view.edge_route(id).unwrap().effective_source, parent);
    view.set_focus_root(&graph, Some(parent));
    assert!(view.resolve_edge_route(&graph, id).is_none());
    view.set_focus_root(&graph, None);
    view.set_view_collapsed(&graph, parent, Some(false));
    assert!(view.visible_edge_ids(&graph, viewport, None).is_empty());
    assert!(view.edge_route(id).is_none());
    view.set_viewport(ViewportTransform::new(CanvasPoint::new(-5000., 0.), 1.).unwrap());
    assert_eq!(view.visible_edge_ids(&graph, viewport, None), [id]);
    assert_eq!(view.edge_route(id).unwrap().effective_source, child);
}

#[test]
fn distant_port_measurement_invalidates_cached_and_pending_routes() {
    let mut graph = Graph::new();
    let a = graph.add_node(card(2000., 30.));
    let b = graph.add_node(card(3000., 30.));
    let output = graph.add_port(Port::new(a, "out", PortDirection::Out));
    let input = graph.add_port(Port::new(b, "in", PortDirection::In));
    let id =
        graph.add_edge(Edge::between_ports(a, output, b, input).with_route(EdgeRoute::Straight));
    let mut view = synced(&graph);
    let bounds = view.node_rect(&graph, a).unwrap();
    let screen = ViewPoint::new(80., 60.);
    let port = MeasuredPort {
        id: output,
        side: HandlePosition::Right,
        rect_in_node: CanvasRect::new(CanvasPoint::new(-3000., 25.), CanvasSize::new(10., 10.)),
    };
    assert_eq!(view.pick_edge(&graph, screen, 4.), None);
    assert!(view.edge_route(id).is_none());
    assert!(view.set_node_geometry(&graph, a, bounds, Some(&[port]), MeasurementKind::Canonical));
    let remote = ViewPoint::new(-990., 60.);
    assert_eq!(view.pick_port(&graph, remote, 4., |_| true), Some(output));
    assert_eq!(
        view.pick_layer(&graph, screen, 3., 4.),
        CanvasHitTarget::Edge(id)
    );
    assert_eq!(
        view.pick_view_edge(&graph, screen, 4.),
        Some(ViewEdgeId::Authored(id))
    );
    assert!(view.edge_route(id).is_some());
    let viewport = ViewRect::new(ViewPoint::default(), ViewSize::new(160., 120.));
    let candidates = view.visible_edge_ids(&graph, viewport, None);
    assert_eq!(candidates, [id]);
    assert!(view.set_node_geometry(&graph, a, bounds, Some(&[]), MeasurementKind::Canonical));
    assert!(view.cached_edge_route(id).is_none());
    assert_eq!(view.pick_edge(&graph, screen, 4.), None);
    assert!(view.edge_route(id).is_none());
    assert_eq!(view.pick_port(&graph, remote, 4., |_| true), None);
    assert!(
        view.visible_edge_ids(
            &graph,
            ViewRect::new(ViewPoint::new(6000., 6000.), viewport.size),
            None
        )
        .is_empty()
    );
    let plan = view.build_edge_paint_plan_for_edges(&graph, &Default::default(), &candidates);
    assert_eq!(plan.resting_edges[0].authored_edge(), Some(id));
    assert_eq!(view.edge_route(id).unwrap().endpoints.source.point.x, 2100.);
}

#[test]
fn same_cell_hit_marquee_and_knife_skip_nonintersecting_bounds() {
    let mut graph = Graph::new();
    let mut wire = |y| {
        let a = graph.add_node(card(10., y));
        let b = graph.add_node(card(400., y));
        graph.add_edge(Edge::between_nodes(a, b).with_route(EdgeRoute::Straight))
    };
    let local = wire(30.);
    let other = wire(300.);
    let cold = synced(&graph);
    let mut hit = cold.clone();
    assert_eq!(
        hit.pick_edge(&graph, ViewPoint::new(200., 60.), 4.),
        Some(local)
    );
    let mut marquee = cold.clone();
    let start = CanvasPoint::new(180., 40.);
    let end = CanvasPoint::new(220., 80.);
    assert_eq!(
        marquee.edges_in_rect(&graph, CanvasRect::from_points(start, end).unwrap()),
        [local]
    );
    let mut knife = cold;
    assert_eq!(knife.edges_crossing_segment(&graph, start, end), [local]);
    for view in [hit, marquee, knife] {
        assert!(view.edge_route(local).is_some());
        assert!(view.edge_route(other).is_none());
    }
}

#[test]
fn outlying_labels_selected_and_active_edges_resolve_without_warming_unrelated_routes() {
    let mut graph = Graph::new();
    let mut add = |row: f32, placement| {
        let a = graph.add_node(card(-2000., row));
        let b = graph.add_node(card(2000., row));
        let id = graph.add_edge(
            Edge::between_nodes(a, b)
                .with_route(EdgeRoute::Straight)
                .with_extra_label(EdgeLabel::new("label").with_placement(placement)),
        );
        (a, id)
    };
    let (_, absolute) = add(
        1000.,
        EdgeLabelPlacement::CanvasPoint(CanvasPoint::new(60., 60.)),
    );
    let (_, displaced) = add(
        2000.,
        EdgeLabelPlacement::along_path(0.5).with_normal_offset(-2000.),
    );
    let (_, selected) = add(3000., EdgeLabelPlacement::Auto);
    let (active_node, active) = add(4000., EdgeLabelPlacement::Auto);
    let (_, unrelated) = add(5000., EdgeLabelPlacement::Auto);
    let mut view = synced(&graph);
    view.selection_mut()
        .select_edge(selected, SelectionMode::Replace);
    let viewport = ViewRect::new(ViewPoint::default(), ViewSize::new(160., 120.));
    let active_nodes = [active_node].into_iter().collect();
    let visible = view.visible_edge_ids(&graph, viewport, Some(&active_nodes));
    for id in [absolute, displaced, active] {
        assert!(visible.contains(&id));
    }
    assert!(view.edge_route(selected).is_some());
    assert!(view.edge_route(unrelated).is_none());
    assert!(view.resolve_edge_route(&graph, unrelated).is_some());
}

#[test]
fn cache_fills_preserve_the_published_hit_plan_stamp() {
    let mut graph: Graph = Graph::new();
    let mut wire = |y| {
        let a = graph.add_node(card(-600., y));
        let b = graph.add_node(card(600., y));
        graph.add_edge(Edge::between_nodes(a, b).with_route(EdgeRoute::Straight))
    };
    let local = wire(30.);
    let distant = wire(4000.);
    let mut engine = CanvasEngine::default();
    let mount = engine.begin_frame(&graph, ViewSize::new(160., 120.));
    let frame = engine.finish_frame(&graph, mount, []);
    let mut view = engine.view().clone();
    assert!(view.edge_route(distant).is_none());
    assert!(view.resolve_edge_route(&graph, distant).is_some());
    assert_eq!(
        frame.hit_plan.pick(&view, &graph, ViewPoint::new(80., 60.)),
        HitTarget::Edge(local)
    );
}

#[test]
fn parallel_lanes_and_fallbacks_are_reindexed_after_spacing_changes() {
    let mut graph = Graph::new();
    let a = graph.add_node(card(-2020., -720.));
    let b = graph.add_node(card(2080., -720.));
    let straight = || Edge::between_nodes(a, b).with_route(EdgeRoute::Straight);
    let first = graph.add_edge(straight());
    let second = graph.add_edge(straight());
    let c = graph.add_node(card(7000., 0.));
    let fallback = graph
        .add_edge(Edge::between_nodes(b, c).with_route(EdgeRoute::bezier_with_curvature(f32::NAN)));
    let mut view = synced(&graph);
    let point = ViewPoint::new(80., 60.);
    assert_eq!(view.pick_edge(&graph, point, 4.), None);
    assert!(view.edge_route(fallback).is_some());
    assert!(view.edge_route(first).is_none());
    assert!(view.edge_route(second).is_none());
    view.set_parallel_edge_spacing(2000.);
    let hit = view.pick_edge(&graph, point, 4.).unwrap();
    assert!([first, second].contains(&hit));
    view.set_parallel_edge_spacing(0.);
    assert!(view.edge_route(hit).is_none());
    assert_eq!(view.pick_edge(&graph, point, 4.), None);
}

#[test]
fn budget_limited_arc_refines_hit_knife_and_marquee_near_the_true_curve() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(-100., -30.));
    let b = graph.add_node(card(1048576., -30.));
    let id = graph.add_edge(
        Edge::with_anchors(
            a,
            EdgeAnchor::side(HandlePosition::Right),
            b,
            EdgeAnchor::side(HandlePosition::Left),
            (),
        )
        .with_route(EdgeRoute::arc(2.)),
    );
    let mut view = synced(&graph);
    let point = CanvasPoint::new(526336., 1048560.);
    assert_eq!(
        view.pick_edge(&graph, ViewPoint::new(point.x, point.y), 9.),
        Some(id)
    );
    let rect = CanvasRect::new(point, CanvasSize::default())
        .expand(2.)
        .unwrap();
    assert_eq!(view.edges_in_rect(&graph, rect), [id]);
    assert_eq!(
        view.edges_crossing_segment(
            &graph,
            CanvasPoint::new(point.x, point.y - 2.),
            CanvasPoint::new(point.x, point.y + 2.)
        ),
        [id]
    );
    assert!(
        view.edges_in_rect(&graph, rect.translated(CanvasPoint::new(0., -16.)).unwrap())
            .is_empty()
    );
}

#[test]
fn panning_before_the_next_frame_resolves_deferred_label_chrome() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(4050., 70.));
    let b = g.add_node(card(4450., 70.));
    let edge = g.add_edge(
        Edge::between_nodes(a, b)
            .with_route(EdgeRoute::Straight)
            .with_label("relation")
            .with_label_placement(EdgeLabelPlacement::CanvasPoint(CanvasPoint::new(
                4280., 230.,
            ))),
    );
    let mut s = GraphStore::new(g);
    let mut engine = CanvasEngine::default();
    let size = ViewSize::new(600., 350.);
    let mount = engine.begin_frame(&s, size);
    engine.finish_frame(&s, mount, []);
    assert!(engine.view().edge_route(edge).is_none());
    engine.set_viewport(ViewportTransform::new(CanvasPoint::new(-4000., 0.), 1.).unwrap());
    let sample = PointerSample::new(
        ViewPoint::new(280., 230.),
        PointerButton::Left,
        Default::default(),
        size,
        1.,
        1,
    );
    engine.dispatch(&mut s, CanvasInput::PointerMove(sample), Default::default());
    assert_eq!(engine.presentation(&s).hovered_edge, Some(edge));
}
