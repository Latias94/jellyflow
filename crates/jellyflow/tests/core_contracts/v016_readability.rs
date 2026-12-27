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
        max_span_ratio: None,
    });
    assert!(v.cached_edge_route(eb).is_some());
    let mut live = InteractionPresentation::default();
    live.dragging_nodes.insert(a);
    live.drag_delta = p(0., 220.);
    let plan = v.build_edge_paint_plan(&g, ViewSize::new(800., 600.), &live);
    for (id, y) in [(ea, 259.), (eb, 241.)] {
        let item = plan
            .resting_edges
            .iter()
            .find(|item| item.authored_edge() == Some(id))
            .unwrap();
        let path = plan.path(item, &v).unwrap();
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
    let PathCommand::MoveTo(start) = plan.path(sibling, &v).unwrap().commands[0] else {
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
    let plan = frame(&mut engine, &g).edge_plan;
    assert!(
        plan.resting_edges
            .iter()
            .all(|i| plan.crossing_gaps(i).is_empty())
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
        plan.crossing_gaps(lower),
        [EdgeCrossingGap::new(p(500., 300.), 2. / 3., 10.)]
    );
    assert!(
        plan.resting_edges[1..]
            .iter()
            .all(|i| plan.crossing_gaps(i).is_empty())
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
            .all(|i| plan.crossing_gaps(i).len() == 1
                && plan.crossing_gaps(i)[0].arc_fraction == 0.5)
    );
    assert!(plan.crossing_gaps(&plan.elevated_edges[0]).is_empty());
    scene.edge_lod_policy = EdgeLodPolicy::adaptive();
    engine.set_scene_settings(scene);
    engine.set_viewport(ViewportTransform::new(p(0., 0.), 0.25).unwrap());
    let plan = frame(&mut engine, &g).edge_plan;
    assert!(
        plan.resting_edges
            .iter()
            .all(|i| i.simplified_lod && plan.crossing_gaps(i).is_empty())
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
            .all(|i| plan.crossing_gaps(i).is_empty())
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

#[test]
fn accessible_items_include_both_folds_status_and_structural_selection() {
    let mut g: Graph = Graph::new();
    let id = g.add_node(node(30., 30.));
    let mut item = frame(&mut CanvasEngine::default(), &g)
        .foreground_nodes
        .remove(0);
    item.muted = true;
    item.locked = true;
    item.selected = true;
    item.container_collapsed = true;
    item.collapsed_descendant_count = 2;
    item.collapsed_member_count = 1;
    for title in [None, Some("  ")] {
        assert_eq!(
            default_a11y_label(CanvasA11yElement::Node {
                item: &item,
                title,
                kind_label: Some(" card ")
            }),
            format!("Node {id}, card, selected, collapsed, 3 nodes hidden, muted, locked")
        );
    }
    assert!(
        default_a11y_label(CanvasA11yElement::Node {
            item: &item,
            title: Some(" Name "),
            kind_label: None
        })
        .starts_with("Name, selected")
    );
    let mut selected = Selection::default();
    selected.structural_branches.insert(id);
    assert_eq!(
        default_a11y_label(CanvasA11yElement::Selection {
            selection: &selected,
            focused_title: None
        }),
        "1 edge selected"
    );
}

fn crossing_engine() -> CanvasEngine {
    let mut profile = CanvasProfile::default();
    profile.scene.edge_crossings = EdgeCrossingPolicy::Gap {
        width_px: 10.,
        max_crossings: 1,
    };
    CanvasEngine::new(profile)
}

#[test]
fn symmetric_beziers_and_waypoints_cross_once_but_grazing_does_not() {
    for style in 0..3 {
        let mut g: Graph = Graph::new();
        let [a, b, c, d] = [(0., 100.), (700., 400.), (0., 400.), (700., 100.)]
            .map(|(x, y)| g.add_node(node(x, y)));
        if style == 2 {
            g.nodes.get_mut(&d).unwrap().pos.y = 500.;
        }
        for (from, to) in [(a, b), (c, d)] {
            let edge = if style == 0 {
                Edge::between_nodes(from, to).with_route(EdgeRoute::workflow_bezier())
            } else {
                wire(from, to).with_waypoints(vec![p(400., 300.)])
            };
            g.add_edge(edge);
        }
        let mut e = crossing_engine();
        let mut settings = e.profile().scene;
        settings.edge_crossings = EdgeCrossingPolicy::subtle();
        e.set_scene_settings(settings);
        let plan = frame(&mut e, &g).edge_plan;
        let gaps = plan.crossing_gaps(&plan.resting_edges[0]);
        if style == 2 {
            assert!(gaps.is_empty());
        } else {
            assert_eq!(gaps.len(), 1, "style {style}");
            assert!((gaps[0].arc_fraction - 0.5).abs() < 0.0001);
        }
    }
}

#[test]
fn offscreen_intersections_do_not_consume_the_visible_budget() {
    let mut g: Graph = Graph::new();
    let [a, b, c, d, e, f] = [
        (-500., 250.),
        (700., 250.),
        (-62., 0.),
        (-62., 500.),
        (350., 0.),
        (350., 500.),
    ]
    .map(|(x, y)| g.add_node(node(x, y)));
    for (index, (from, to)) in [(a, b), (c, d), (e, f)].into_iter().enumerate() {
        g.add_edge(wire(from, to).with_id(EdgeId::from_u64(index as u64 + 1)));
    }
    let plan = frame(&mut crossing_engine(), &g).edge_plan;
    assert_eq!(plan.resting_edges.len(), 3);
    let gaps = plan.crossing_gaps(&plan.resting_edges[0]);
    assert_eq!(gaps.len(), 1);
    assert!((gaps[0].arc_fraction - 800. / 1100.).abs() < 0.0001);
}

#[test]
fn bottom_underline_crossing_uses_the_full_painted_length() {
    let mut g: Graph = Graph::new();
    let parent = g.add_node(node(0., 200.));
    let child = g.add_node(node(500., 200.).with_branch_parent(parent, 0));
    let a = g.add_node(node(500., 0.));
    let b = g.add_node(node(500., 500.));
    let top = g.add_edge(wire(a, b));
    let mut e = crossing_engine();
    let mut scene = e.profile().scene;
    scene.structural_connectors = StructuralConnectorMode::derived_with_attachment(
        EdgeRoute::Straight,
        BranchAttachment::BottomUnderline {
            baseline_ratio: None,
            min_depth: 0,
            inset_px: 0.,
        },
    );
    e.set_scene_settings(scene);
    let mut selection = Selection::default();
    selection.edges.insert(top);
    e.set_selection(&g, selection);
    let plan = frame(&mut e, &g).edge_plan;
    let item = &plan.resting_edges[0];
    assert_eq!(item.view_edge, ViewEdgeId::Structural(child));
    let route = e.view().structural_route(child).unwrap();
    let length = route
        .endpoints
        .source
        .point
        .distance_to(route.endpoints.target.point);
    assert_eq!(plan.crossing_gaps(item).len(), 1);
    assert!(
        (plan.crossing_gaps(item)[0].arc_fraction - (length + 50.) / (length + 100.)).abs()
            < 0.0001
    );
}

#[test]
fn custom_dimming_never_erases_interaction_feedback() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(node(0., 120.));
    let b = g.add_node(node(600., 120.));
    let edge = g.add_edge(wire(a, b));
    let mut view = CanvasView::new();
    view.sync_graph(&g);
    view.set_emphasis_mode(EmphasisMode::custom_nodes([a]));
    for mode in 0..4 {
        let mut live = InteractionPresentation::default();
        match mode {
            1 => live.hovered_edge = Some(edge),
            2 => {
                live.cut_edges.insert(edge);
            }
            3 => {
                view.selection_mut().edges.insert(edge);
            }
            _ => (),
        }
        let plan = view.build_edge_paint_plan(&g, ViewSize::new(900., 700.), &live);
        let item = plan
            .resting_edges
            .iter()
            .chain(&plan.elevated_edges)
            .next()
            .unwrap();
        assert_eq!(item.emphasis_dim, f32::from(mode == 0));
    }
}

#[test]
fn keyboard_reveal_redirects_in_flight_and_avoids_panels() {
    for panel in [false, true] {
        let mut g: Graph = Graph::new();
        let a = g.add_node(node(100., 200.));
        let b = g.add_node(node(if panel { 550. } else { 1600. }, 200.));
        let mut store = GraphStore::new(g);
        let mut e = CanvasEngine::new(CanvasProfile::workflow());
        let size = ViewSize::new(800., 600.);
        e.set_viewport_size(size);
        let obstacle = ViewRect::new(ViewPoint::new(510., 150.), ViewSize::new(240., 230.));
        e.set_minimap_override(Some(panel.then_some(obstacle)), None);
        e.select_node(&store, Some(a));
        let mut ctx = InputContext::default();
        ctx.has_keyboard_focus = true;
        let arrow = |key| CanvasInput::Key(KeySample::new(key, ModifiersState::default()));
        e.dispatch(&mut store, arrow(LogicalKey::ArrowRight), ctx);
        assert_eq!(e.view().selection().nodes.first(), Some(&b));
        let far = e.viewport_destination();
        assert_ne!(far, e.viewport());
        if panel {
            assert!(
                !obstacle.intersects(
                    e.view()
                        .node_rect(&store, b)
                        .unwrap()
                        .to_view_rect(far)
                        .unwrap()
                )
            );
        } else {
            e.dispatch(&mut store, arrow(LogicalKey::ArrowLeft), ctx);
            assert_eq!(e.view().selection().nodes.first(), Some(&a));
            assert_ne!(e.viewport_destination(), far);
            assert!(
                !e.plan_reveal(
                    &store,
                    RevealTarget::Node(a),
                    size,
                    RevealOptions::default()
                )
                .unwrap()
                .moved
            );
        }
    }
}

#[test]
fn indicator_representatives_keep_minimum_spacing_after_priority_changes() {
    let mut g: Graph = Graph::new();
    let mut e = CanvasEngine::default();
    let mut scene = e.profile().scene;
    scene.offscreen_indicators = OffscreenIndicatorPolicy::Active {
        max_indicators: 20,
        cluster_distance_px: 36.,
        selected_only: false,
        include_containers: false,
    };
    e.set_scene_settings(scene);
    let [_, _, selected] = [200., 340., 270.].map(|y| g.add_node(node(1500., y)));
    e.select_node(&g, Some(selected));
    let presented = frame(&mut e, &g);
    let items = presented.offscreen_indicators();
    assert_eq!(items.iter().map(|item| item.count).sum::<usize>(), 3);
    assert_eq!(items[0].representative, selected);
    for (i, item) in items.iter().enumerate() {
        assert!(
            items[..i]
                .iter()
                .all(|peer| peer.screen_pos.distance_to(item.screen_pos) >= 36.)
        );
    }
}

#[test]
fn formatter_covers_all_surfaces_and_exposes_independent_node_capabilities() {
    let mut g: Graph = Graph::new();
    let mut n = node(40., 30.).with_resizable(true);
    n.draggable = Some(false);
    let a = g.add_node(n);
    let b = g.add_node(node(300., 30.).with_resizable(false));
    let c = g.add_node(node(550., 30.).with_resizable(true).with_locked(true));
    let port = g.add_port(Port::new(a, "out", PortDirection::Out));
    let mut engine = CanvasEngine::default();
    engine.select_node(&g, Some(a));
    let f = frame(&mut engine, &g);
    let item = f.foreground_nodes.iter().find(|i| i.id == a).unwrap();
    let other = f.foreground_nodes.iter().find(|i| i.id == b).unwrap();
    let locked = f.foreground_nodes.iter().find(|i| i.id == c).unwrap();
    assert!(!item.can_drag && item.can_resize && !item.locked);
    assert!(other.can_drag && !other.can_resize && !other.locked);
    assert!(!locked.can_drag && !locked.can_resize && locked.locked);
    use CanvasA11yElement as E;
    let partial = |element: E<'_>| match element {
        E::Port {
            label: Some(label),
            enabled,
            ..
        } => Some(format!("{label} {enabled}")),
        E::Connection {
            structural: true, ..
        } => Some("Lineage".into()),
        _ => None,
    };
    let fmt: std::rc::Rc<dyn CanvasA11yFormatter> = std::rc::Rc::new(partial);
    assert_eq!(
        fmt.format(E::Canvas {
            total_nodes: 2,
            selected_nodes: 1,
            total_edges: 0,
            zoom: 1.25
        }),
        "Canvas, 2 nodes, 1 selected, 0 edges, 125% zoom"
    );
    assert_eq!(
        fmt.format(E::Node {
            item,
            title: Some("A"),
            kind_label: Some("task")
        }),
        "A, task, selected"
    );
    assert_eq!(
        fmt.format(E::Selection {
            selection: engine.view().selection(),
            focused_title: Some("A")
        }),
        "A selected"
    );
    assert_eq!(
        fmt.format(E::MiniMap {
            visible_nodes: 1,
            total_nodes: 2,
            zoom: 1.25
        }),
        "Canvas minimap, 2 nodes, 1 node displayed, 125% zoom"
    );
    let connection = |structural| E::Connection {
        structural,
        source: a,
        target: b,
        source_title: Some(" Branch A "),
        target_title: None,
        selected: false,
    };
    assert_eq!(
        default_a11y_label(connection(true)),
        format!("Branch from Branch A to Node {b}")
    );
    assert_eq!(fmt.format(connection(true)), "Lineage");
    assert_eq!(
        fmt.format(connection(false)),
        format!("Edge from Branch A to Node {b}")
    );
    assert_eq!(
        fmt.format(E::Port {
            side: None,
            port,
            label: None,
            enabled: true
        }),
        format!("Port {port}")
    );
    assert_eq!(
        fmt.format(E::Port {
            side: None,
            port,
            label: Some("Send"),
            enabled: false
        }),
        "Send false"
    );
}

#[test]
fn public_builders_scratch_types_and_map_inputs_are_available_at_root() {
    use std::collections::BTreeMap;
    let mut g: Graph = Graph::new();
    let a = g.add_node(node(30., 30.));
    let pos = p(160., 100.);
    let screen = ViewPoint::new(160., 100.);
    let menu = ContextMenuRequest::new(&g, HitTarget::Node(a), CanvasPart::Node(a), pos, screen);
    assert_eq!(menu.owner_node(&g), Some(a));
    let paste = PasteRequest::new(g.id, pos, screen, Some("text".into()), false, true);
    assert_eq!(paste.canvas_pos, pos);
    assert_eq!(paste.text.as_deref(), Some("text"));
    let restore = RevealRestore::new(g.id, ViewportTransform::default());
    assert_eq!(restore.source_id, g.id);
    assert!(restore.previous_fold_overrides.is_empty());
    let _: Option<(EdgePathSampleError, EdgePathFlattenError)> = None;
    let _: SpatialQueryScratch<NodeId> = Default::default();
    let _: LabelLayoutScratch = Default::default();
    let _: FxHashSet<_> = [a].into_iter().collect();
    let tree = BTreeMap::from([(a, pos)]);
    let hash: FxHashMap<_, _> = [(a, p(180., 110.))].into_iter().collect();
    let mut view = CanvasView::new();
    view.sync_graph(&g);
    view.set_view_layout_overrides(a, tree.clone());
    assert_eq!(view.view_resting_pos(a), Some(pos));
    view.replace_all_resting_overrides([(a, hash.clone())]);
    assert_eq!(view.view_resting_pos(a), Some(hash[&a]));
    assert!(view.set_drag_preview_overrides(tree.clone()));
    assert_eq!(view.drag_preview_overrides()[&a], pos);
    let mut e = CanvasEngine::default();
    e.sync(&g);
    assert!(e.set_view_layout_overrides(a, hash.clone(), false));
    assert!(e.replace_all_resting_overrides(BTreeMap::from([(a, tree.clone())]), false));
    assert!(e.set_drag_preview_overrides(hash, false));
    assert!(e.set_drag_preview_overrides(tree, false));
    assert_eq!(e.presented_pos(a), Some(pos));
}

#[path = "branch_fan_out.rs"]
mod branch_fan_out;
