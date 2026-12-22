use jellyflow::*;

fn p(x: f32, y: f32) -> CanvasPoint {
    CanvasPoint::new(x, y)
}
fn node(x: f32, y: f32) -> Node {
    Node::new("card", p(x, y), ()).with_fixed_size(CanvasSize::new(100., 100.))
}
fn wire(a: NodeId, b: NodeId) -> Edge {
    Edge::between_nodes(a, b).with_route(EdgeRoute::Straight)
}
fn frame(engine: &mut CanvasEngine, graph: &Graph) -> FramePlan {
    let mount = engine.begin_frame(graph, ViewSize::new(900., 700.));
    engine.finish_frame(graph, mount, [])
}

#[test]
fn four_quadrants_share_one_slot_per_peer_on_every_side() {
    use HandlePosition::*;
    for side in [Right, Left, Bottom, Top] {
        let mut g: Graph = Graph::new();
        let hub = g.add_node(node(350., 300.));
        let mut edges = Vec::new();
        for (normal, tangent) in [(-210., -170.), (210., -170.), (210., 170.), (-210., 170.)] {
            let (dx, dy) = match side {
                Right => (normal, tangent),
                Left => (-normal, tangent),
                Top => (tangent, -normal),
                Bottom => (tangent, normal),
            };
            let peer = g.add_node(node(350. + dx, 300. + dy));
            let edge =
                Edge::with_anchors(hub, EdgeAnchor::side(side), peer, EdgeAnchor::default(), ())
                    .with_route(EdgeRoute::bezier());
            edges.push(g.add_edge(edge));
        }
        let peer = g.edges[&edges[1]].target;
        let parallel = g.add_edge(
            Edge::with_anchors(
                hub,
                EdgeAnchor::side_at(side, 0.500001),
                peer,
                EdgeAnchor::default(),
                (),
            )
            .with_route(EdgeRoute::bezier()),
        );
        let mut v = CanvasView::new();
        v.sync_graph(&g);
        v.refresh_routes(&g);
        let along = |v: &CanvasView, id| {
            let point = v.edge_route(id).unwrap().endpoints.source.point;
            match side {
                Right | Left => point.y - 300.,
                Top | Bottom => point.x - 350.,
            }
        };
        for &id in &edges {
            assert_eq!(along(&v, id), 50.);
        }
        v.set_side_anchor_fan_out(SideAnchorFanOutPolicy::balanced());
        v.refresh_routes(&g);
        for (&id, expected) in edges.iter().zip([23., 41., 59., 77.]) {
            assert!((along(&v, id) - expected).abs() < 1e-4);
        }
        assert_eq!(along(&v, parallel), along(&v, edges[1]));
        assert_ne!(
            v.edge_route(parallel).unwrap().path,
            v.edge_route(edges[1]).unwrap().path
        );
        v.set_parallel_edge_spacing(0.);
        v.refresh_routes(&g);
        assert_eq!(
            v.edge_route(parallel).unwrap().path,
            v.edge_route(edges[1]).unwrap().path
        );
        v.set_side_anchor_fan_out(SideAnchorFanOutPolicy::Off);
        v.refresh_routes(&g);
        for &id in &edges {
            assert_eq!(along(&v, id), 50.);
        }
    }
}

#[test]
fn only_centered_unpinned_endpoints_participate() {
    let mut g: Graph = Graph::new();
    let hub = g.add_node(node(0., 200.));
    let port =
        g.add_port(Port::new(hub, "out", PortDirection::Out).with_side(HandlePosition::Right));
    let side = EdgeAnchor::side(HandlePosition::Right);
    let mut excluded = Vec::new();
    for (i, (anchor, route)) in [
        (EdgeAnchor::Port(port), EdgeRoute::Straight),
        (
            EdgeAnchor::side_at(HandlePosition::Right, 0.2),
            EdgeRoute::Straight,
        ),
        (
            EdgeAnchor::Floating(FloatingStrategy::RectIntersection),
            EdgeRoute::Straight,
        ),
        (side, EdgeRoute::fork_spine()),
        (side, EdgeRoute::smooth_step()),
    ]
    .into_iter()
    .enumerate()
    {
        let peer = g.add_node(node(500., 110. + i as f32 * 33.));
        excluded.push(g.add_edge(
            Edge::with_anchors(hub, anchor, peer, EdgeAnchor::default(), ()).with_route(route),
        ));
    }
    excluded.push(
        g.add_edge(
            Edge::with_anchors(hub, side, hub, EdgeAnchor::side(HandlePosition::Left), ())
                .with_route(EdgeRoute::bezier()),
        ),
    );
    let a = g.add_node(node(600., 100.));
    let b = g.add_node(node(600., 300.));
    let first = g.add_edge(wire(hub, a));
    let second = g.add_edge(wire(b, hub));
    let mut v = CanvasView::new();
    v.sync_graph(&g);
    assert!(v.set_derived_edge_routes(
        &g,
        [DerivedEdgeRoute::new(excluded[4], vec![p(300., 340.)])]
    ));
    v.refresh_routes(&g);
    let original: Vec<_> = excluded
        .iter()
        .map(|&id| v.edge_route(id).unwrap().endpoints)
        .collect();
    v.set_side_anchor_fan_out(SideAnchorFanOutPolicy::balanced());
    v.refresh_routes(&g);
    for (id, expected) in excluded.into_iter().zip(original) {
        assert_eq!(v.edge_route(id).unwrap().endpoints, expected);
    }
    assert_eq!(
        v.edge_route(first).unwrap().endpoints.source.point,
        p(100., 241.)
    );
    assert_eq!(
        v.edge_route(second).unwrap().endpoints.target.point,
        p(100., 259.)
    );
}

#[test]
fn live_drag_reorders_siblings_without_poisoning_resting_cache() {
    let mut g: Graph = Graph::new();
    let hub = g.add_node(node(0., 200.));
    let a = g.add_node(node(500., 100.));
    let b = g.add_node(node(500., 250.));
    let ea = g.add_edge(wire(hub, a));
    let eb = g.add_edge(wire(hub, b));
    let mut v = CanvasView::new();
    v.set_side_anchor_fan_out(SideAnchorFanOutPolicy::balanced());
    v.sync_graph(&g);
    v.refresh_routes(&g);
    v.set_side_anchor_fan_out(SideAnchorFanOutPolicy::SpreadPeers {
        corner_inset: 0.14,
        preferred_spacing: 18.001,
    });
    assert!(v.cached_edge_route(eb).is_some());
    let mut live = InteractionPresentation::default();
    live.dragging_nodes.insert(a);
    live.drag_delta = p(0., 220.);
    let plan = v.build_edge_paint_plan(&g, ViewSize::new(800., 600.), &live);
    for (id, y) in [(ea, 259.), (eb, 241.)] {
        let path = plan
            .resting_edges
            .iter()
            .find(|item| item.authored_edge() == Some(id))
            .unwrap()
            .path
            .path(&v)
            .unwrap();
        let PathCommand::MoveTo(start) = path.commands[0] else {
            panic!("missing start")
        };
        assert!((start.y - y).abs() < 0.001);
    }
    assert_eq!(v.edge_route(eb).unwrap().endpoints.source.point.y, 259.);
    let mut resize = InteractionPresentation::default();
    let size = CanvasSize::new(100., 500.);
    resize.resizing_node = Some(NodeResizePreview::new(
        a,
        CanvasRect::new(p(500., 100.), size),
        p(500., 100.),
        NodeSizing::fixed_size(size),
    ));
    let plan = v.build_edge_paint_plan(&g, ViewSize::new(800., 600.), &resize);
    let sibling = plan
        .resting_edges
        .iter()
        .find(|edge| edge.authored_edge() == Some(eb))
        .unwrap();
    let PathCommand::MoveTo(start) = sibling.path.path(&v).unwrap().commands[0] else {
        panic!("missing start")
    };
    assert!((start.y - 241.).abs() < 0.001);
    g.nodes.get_mut(&a).unwrap().pos.y += 1.;
    v.sync_graph(&g);
    assert!(v.cached_edge_route(eb).is_some());
    g.nodes.get_mut(&a).unwrap().pos.y += 220.;
    v.sync_graph(&g);
    assert!(v.cached_edge_route(eb).is_none());
    v.refresh_routes(&g);
    assert!((v.edge_route(eb).unwrap().endpoints.source.point.y - 241.).abs() < 0.001);
    g.remove_edge(ea);
    v.sync_graph(&g);
    assert!(v.cached_edge_route(eb).is_none());
    assert_eq!(
        v.resolve_edge_route(&g, eb)
            .unwrap()
            .endpoints
            .source
            .point
            .y,
        250.
    );
}

#[test]
fn crossings_follow_paint_order_budget_and_lod() {
    let mut g: Graph = Graph::new();
    let [a, b, c, d, e, f] = [
        (0., 250.),
        (700., 250.),
        (450., 0.),
        (450., 500.),
        (150., 0.),
        (150., 500.),
    ]
    .map(|(x, y)| g.add_node(node(x, y)));
    let bottom = g.add_edge(wire(a, b).with_id(EdgeId::from_u64(1)));
    let middle = g.add_edge(wire(c, d).with_id(EdgeId::from_u64(2)));
    g.add_edge(wire(e, f).with_id(EdgeId::from_u64(3)));
    let mut engine = CanvasEngine::default();
    assert!(
        frame(&mut engine, &g)
            .edge_plan
            .resting_edges
            .iter()
            .all(|i| i.crossing_gaps.capacity() == 0)
    );
    let mut scene = SceneSettings::default();
    scene.edge_crossings = EdgeCrossingPolicy::Gap {
        width_px: 10.,
        max_crossings: 1,
    };
    engine.set_scene_settings(scene);
    let plan = frame(&mut engine, &g).edge_plan;
    let lower = &plan.resting_edges[0];
    assert_eq!(lower.authored_edge(), Some(bottom));
    assert_eq!(
        lower.crossing_gaps,
        [EdgeCrossingGap::new(p(500., 300.), 2. / 3., 10.)]
    );
    assert!(
        plan.resting_edges[1..]
            .iter()
            .all(|i| i.crossing_gaps.is_empty())
    );
    let mut sel = Selection::default();
    sel.edges.insert(bottom);
    engine.set_selection(&g, sel);
    scene.edge_crossings = EdgeCrossingPolicy::subtle();
    engine.set_scene_settings(scene);
    let plan = frame(&mut engine, &g).edge_plan;
    assert_eq!(plan.resting_edges[0].authored_edge(), Some(middle));
    assert!(
        plan.resting_edges
            .iter()
            .all(|i| i.crossing_gaps.len() == 1 && i.crossing_gaps[0].arc_fraction == 0.5)
    );
    assert!(plan.elevated_edges[0].crossing_gaps.is_empty());
    scene.edge_lod_policy = EdgeLodPolicy::adaptive();
    engine.set_scene_settings(scene);
    engine.set_viewport(ViewportTransform::new(p(0., 0.), 0.25).unwrap());
    let plan = frame(&mut engine, &g).edge_plan;
    assert!(
        plan.resting_edges
            .iter()
            .all(|i| i.simplified_lod && i.crossing_gaps.is_empty())
    );
}

#[test]
fn shared_endpoints_and_structural_forks_never_cut_each_other() {
    let mut g: Graph = Graph::new();
    let hub = g.add_node(node(0., 200.));
    let a = g.add_node(node(600., 100.).with_branch_parent(hub, 0));
    let b = g.add_node(node(600., 300.).with_branch_parent(hub, 1));
    for (peer, y) in [(a, 400.), (b, 100.)] {
        g.add_edge(wire(hub, peer).with_waypoints(vec![p(300., y)]));
    }
    let mut profile = CanvasProfile::workflow();
    profile.scene.structural_connectors = StructuralConnectorMode::derived(EdgeRoute::fork_spine());
    profile.scene.edge_crossings = EdgeCrossingPolicy::subtle();
    profile.scene.side_anchor_fan_out = SideAnchorFanOutPolicy::balanced();
    let mut engine = CanvasEngine::new(profile);
    let plan = frame(&mut engine, &g).edge_plan;
    assert_eq!(plan.resting_edges.len(), 4);
    assert!(
        plan.resting_edges
            .iter()
            .all(|i| i.crossing_gaps.is_empty())
    );
    for child in [a, b] {
        assert_eq!(
            engine
                .view()
                .structural_route(child)
                .unwrap()
                .endpoints
                .source
                .point
                .y,
            250.
        );
    }
}

#[test]
fn diagonal_gaps_merge_with_label_holes_without_losing_an_ulp() {
    let gap = |center, width| EdgeCrossingGap::new(p(0., 0.), center, width);
    assert_eq!(
        resolve_crossing_arc_gaps(
            100.,
            &[
                gap(1., 10.),
                gap(0., 10.),
                gap(0.5, 10.),
                gap(0.5, 18.),
                gap(0.4, -1.)
            ]
        ),
        [0.0..5., 41.0..59., 95.0..100.]
    );
    let point = |x| ViewPoint::new(x, x);
    let len = 100_f64.hypot(100.);
    let clip = ViewRect::new(point(-1.), ViewSize::new(102., 102.));
    let holes = [ViewRect::new(point(45.), ViewSize::new(15., 15.))];
    let ranges = resolve_crossing_arc_gaps(len, &[gap(0.5, 20.)]);
    let mut spans = Vec::new();
    assert!(walk_visible_stroke_runs_with_gaps(
        &[(point(0.), point(100.), len)],
        0.0..len,
        clip,
        &holes,
        &ranges,
        None,
        0.,
        0,
        |run| spans.push((run[0].distance_px, run.last().unwrap().distance_px))
    ));
    assert_eq!(spans, [(0., len * 0.5 - 10.), (len * 0.6, len)]);
    for cut in [len.next_down(), len, len.next_up()] {
        let mut ends = Vec::new();
        walk_visible_stroke_runs_with_gaps(
            &[
                (point(0.), point(100.), len),
                (point(100.), point(200.), len),
            ],
            0.0..2. * len,
            ViewRect::new(point(-1.), ViewSize::new(202., 202.)),
            &[],
            &[cut..cut + 10.],
            None,
            0.,
            0,
            |run| ends.push((run[0].distance_px, run.last().unwrap().distance_px)),
        );
        assert_eq!(ends.len(), 2);
        assert_eq!(ends[1].0, cut + 10.);
        assert!(ends[0].1 <= cut);
    }
}
