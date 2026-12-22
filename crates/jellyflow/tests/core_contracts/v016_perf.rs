use jellyflow::*;

const SIZE: ViewSize = ViewSize::new(800., 600.);
fn card(x: f32, y: f32) -> Node {
    Node::new("card", CanvasPoint::new(x, y), ()).with_fixed_size(CanvasSize::new(100., 60.))
}
fn camera(x: f32) -> ViewportTransform {
    ViewportTransform::new(CanvasPoint::new(x, 0.), 1.).unwrap()
}
fn panel() -> ViewRect {
    ViewRect::new(ViewPoint::new(20., 20.), ViewSize::new(200., 140.))
}

#[test]
fn set_viewport_keeps_geometry_revision_and_content_bounds_hot() {
    let mut graph: Graph = Graph::new();
    graph.add_node(card(50., 60.));
    let mut engine = CanvasEngine::default();
    engine.set_minimap_override(Some(Some(panel())), None);
    let mount = engine.begin_frame(&graph, SIZE);
    engine.finish_frame(&graph, mount, []);
    let before = engine.diagnostics();
    assert!(before.content_bounds_cached);
    engine.set_viewport(camera(-50.));
    let after = engine.diagnostics();
    assert!(after.content_bounds_cached && after.scene_rev > before.scene_rev);
    let mut expected = before.revisions;
    expected.camera += 1;
    assert_eq!(after.revisions, expected);
    let mut view = CanvasView::new();
    view.sync_graph(&graph);
    let bounds = view.ensure_content_bounds_cached();
    let rev = view.revisions();
    assert!(view.set_viewport(camera(20.)));
    assert_eq!(view.revisions().geometry, rev.geometry);
    assert_eq!(view.content_bounds(&graph, false), bounds);
}

#[test]
fn live_edge_culling_keeps_offscreen_endpoint_curve_and_pinned_label_visible() {
    for route in [
        EdgeRoute::bezier(),
        EdgeRoute::arc(0.4),
        EdgeRoute::Straight,
    ] {
        let mut graph: Graph = Graph::new();
        let a = graph.add_node(card(2400., 30.));
        let b = graph.add_node(card(2400., 500.));
        let center = CanvasPoint::new(300., 220.);
        let pinned = route == EdgeRoute::Straight;
        let mut edge = Edge::between_nodes(a, b)
            .with_route(if pinned {
                route
            } else {
                route.with_center(Some(center))
            })
            .with_label("inside");
        if pinned {
            edge.label_placement = EdgeLabelPlacement::canvas_point(center);
        }
        let id = graph.add_edge(edge);
        let mut view = CanvasView::new();
        view.sync_graph(&graph);
        let mut p = InteractionPresentation::default();
        p.dragging_nodes.extend([a, b]);
        p.drag_delta = CanvasPoint::new(10., 15.);
        let exact = view.build_edge_paint_plan_for_edges(&graph, &p, &[id]);
        let bounded = view.build_edge_paint_plan(&graph, SIZE, &p);
        assert_eq!(bounded, exact);
        let path = bounded.resting_edges[0].path.path(&view).unwrap();
        if pinned {
            assert_eq!(path.label.point, center + p.drag_delta);
        } else {
            assert!(path.label.point.distance_to(center + p.drag_delta) < 0.001);
        }
        if !pinned {
            let flat = flatten_edge_path(path, Default::default()).unwrap();
            assert!(
                flat.segments
                    .iter()
                    .any(|s| s.to.x < SIZE.width && s.to.y > 0. && s.to.y < SIZE.height)
            );
        }
        let layout = view.build_render_layout_plan(
            &graph,
            &p,
            &graph.policy(),
            RenderLayoutOptions::default().with_viewport_size(SIZE),
        );
        assert_eq!(layout.edge_labels[0].edge, id);
    }
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(20., 20.));
    let b = graph.add_node(card(300., 20.));
    let id = graph.add_edge(Edge::between_nodes(a, b));
    let mut view = CanvasView::new();
    view.sync_graph(&graph);
    view.refresh_routes(&graph);
    let mut p = InteractionPresentation::default();
    p.dragging_nodes.extend([a, b]);
    p.drag_delta = CanvasPoint::new(8000., 0.);
    assert!(view.edge_route(id).is_some());
    assert!(
        view.build_edge_paint_plan(&graph, SIZE, &p)
            .resting_edges
            .is_empty()
    );
}

#[test]
fn phase_a_reuse_refreshes_zoom_frozen_when_first_canonical_measurement_matches_fallback() {
    let mut graph: Graph = Graph::new();
    let id = graph.add_node(Node::new("auto", CanvasPoint::new(20., 20.), ()));
    let other = graph.add_node(card(420., 40.));
    graph.add_edge(Edge::between_nodes(id, other));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    engine.begin_frame(&store, SIZE);
    engine.dispatch(
        &mut store,
        CanvasInput::Pinch(PinchSample::new(ViewPoint::default(), 1.15, SIZE)),
        InputContext::default(),
    );
    let mount = engine.begin_frame(&store, SIZE);
    assert!(mount.presentation.is_zooming());
    assert!(
        mount
            .foreground_nodes
            .iter()
            .find(|n| n.id == id)
            .unwrap()
            .accepts_canonical_measurement()
    );
    let size = engine.view().default_node_size();
    let frame = engine.finish_frame(
        &store,
        mount,
        [NodeMeasurement::new(id, size, PortMeasurement::Unreported)],
    );
    assert_eq!(frame.measurement_delta.nodes, [id]);
    assert!(frame.measurement_delta.ports.is_empty());
    assert!(!frame.geometry_measured);
    let item = frame.foreground_nodes.iter().find(|n| n.id == id).unwrap();
    assert!(item.zoom_measurement_frozen && !item.accepts_canonical_measurement());
    assert_eq!(frame.stats.zoom_frozen_nodes, 1);
    assert_eq!(frame.stats.edges_reused_from_mount, 0);
    let mount = engine.begin_frame(&store, SIZE);
    assert_eq!(
        engine
            .finish_frame(&store, mount, [])
            .stats
            .edges_reused_from_mount,
        1
    );
}

#[test]
fn unchanged_port_measurements_keep_canonical_state_and_tri_state_contract() {
    let mut graph: Graph = Graph::new();
    let id = graph.add_node(card(80., 90.));
    let pid = graph.add_port(Port::new(id, "out", PortDirection::Out));
    let mut view = CanvasView::new();
    view.sync_graph(&graph);
    let mut port = MeasuredPort {
        id: pid,
        side: HandlePosition::Right,
        rect_in_node: CanvasRect::new(CanvasPoint::new(90., 32.), CanvasSize::new(10., 8.)),
    };
    let bounds = view.node_rect(&graph, id).unwrap();
    let update = |view: &mut CanvasView, ports: Option<&[MeasuredPort]>| {
        view.set_node_geometry(&graph, id, bounds, ports, MeasurementKind::Canonical)
    };
    assert!(update(&mut view, Some(&[port])));
    let revision = view.revisions();
    let old = view.port_geometry(pid).unwrap();
    port.rect_in_node.origin.x += 0.1;
    assert!(!update(&mut view, Some(&[port])));
    assert!(!update(&mut view, None));
    assert_eq!(view.node_size(id), Some(bounds.size));
    assert_eq!(view.port_geometry(pid), Some(old));
    assert_eq!(view.revisions(), revision);
    assert!(update(&mut view, Some(&[])));
    assert!(!update(&mut view, Some(&[])));
    assert!(view.port_geometry(pid).is_none());
}

#[test]
fn zero_clone_plan_reveal_handles_summaries_containers_focus_and_unversioned_stale() {
    let mut graph: Graph = Graph::new();
    let focus = graph.add_node(card(0., 0.));
    let root = graph.add_node(card(50., 100.).with_collapsed(true));
    let owner = graph.add_node(
        card(240., 60.)
            .with_is_container(true)
            .with_container_collapsed(true),
    );
    let member = graph.add_node(
        card(280., 80.)
            .with_container(owner)
            .with_branch_parent(root, 0),
    );
    let summary =
        graph.add_node(card(500., 80.).with_branch_summary(BranchSummary::new(root, [member])));
    let unrelated = graph.add_node(card(30., 200.));
    let edge = graph.add_edge(Edge::between_nodes(focus, unrelated));
    let mut engine = CanvasEngine::default();
    engine.begin_frame(&graph, SIZE);
    engine.set_focus_root(&graph, Some(focus));
    let options = RevealOptions::default().with_allow_exit_focus_root(true);
    let plan = engine
        .plan_reveal(&graph, RevealTarget::Node(summary), SIZE, options)
        .unwrap();
    assert!(plan.exit_focus_root);
    assert_eq!(plan.unfolded_ancestors, [root]);
    assert_eq!(plan.unfolded_containers, [owner]);
    assert!(engine.is_reveal_plan_fresh(&graph, &plan));
    assert_eq!(engine.view().focus_root(), Some(focus));
    let old = graph.edges.remove(&edge).unwrap();
    assert_eq!(
        engine.apply_reveal_checked(&graph, &plan, None).0,
        RevealOutcome::Stale
    );
    graph.edges.insert(edge, old);
    let route = graph.edges[&edge].route;
    graph.edges.get_mut(&edge).unwrap().route = EdgeRoute::arc(0.61);
    assert!(!engine.is_reveal_plan_fresh(&graph, &plan));
    graph.edges.get_mut(&edge).unwrap().route = route;
    graph.nodes.get_mut(&unrelated).unwrap().pos.x += 1.;
    assert!(!engine.is_reveal_plan_fresh(&graph, &plan));
    let prior = graph.nodes.remove(&unrelated).unwrap();
    assert!(!engine.is_reveal_plan_fresh(&graph, &plan));
    graph.nodes.insert(unrelated, prior);
    engine.set_view_hidden_nodes(&graph, [member]);
    assert!(
        engine
            .plan_reveal(&graph, RevealTarget::Node(summary), SIZE, options)
            .is_none()
    );
}

#[test]
fn minimap_cache_updates_lens_on_pan_and_invalidates_on_geometry_or_selection() {
    let mut graph: Graph = Graph::new();
    graph.add_node(card(90., 100.).with_is_container(true));
    let id = graph.add_node(card(30., 30.));
    let other = graph.add_node(card(1100., 200.));
    graph.add_edge(Edge::between_nodes(id, other));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    engine.begin_frame(&store, SIZE);
    let p = InteractionPresentation::default();
    let projection = MiniMapProjection::build(
        engine.view().content_bounds(&store, false).unwrap(),
        panel(),
        8.,
    )
    .unwrap();
    let options = MiniMapOptions::default();
    let first = engine.build_minimap_scene_cached(&store, &p, SIZE, projection, options);
    let ptr = first.nodes.as_ptr();
    let initial = first.clone();
    engine.set_viewport(camera(-40.));
    let expected = build_minimap_scene(&store, engine.view(), &p, SIZE, projection, options);
    let next = engine.build_minimap_scene_cached(&store, &p, SIZE, projection, options);
    assert_eq!(*next, expected);
    assert_eq!(next.nodes.as_ptr(), ptr);
    assert_ne!(next.viewport_rect, initial.viewport_rect);
    engine.select_node(&store, Some(id));
    assert!(
        engine
            .build_minimap_scene_cached(&store, &p, SIZE, projection, options)
            .nodes
            .iter()
            .any(|n| n.node == id && n.selected)
    );
    store
        .move_nodes([(id, CanvasPoint::new(120., 120.))])
        .unwrap();
    engine.sync(&store);
    let expected = build_minimap_scene(&store, engine.view(), &p, SIZE, projection, options);
    assert_ne!(expected.edges, initial.edges);
    assert_eq!(
        engine.build_minimap_scene_cached(&store, &p, SIZE, projection, options),
        &expected
    );
    let mut moving = p;
    moving
        .node_visual_overrides
        .insert(id, CanvasPoint::new(-50., 200.));
    for cap in [Some(0), Some(1), None] {
        let mut options = options;
        options.max_edges = cap;
        for show in [true, false] {
            options.show_edges = show;
            let expected =
                build_minimap_scene(&store, engine.view(), &moving, SIZE, projection, options);
            assert_eq!(
                engine.build_minimap_scene_cached(&store, &moving, SIZE, projection, options),
                &expected
            );
        }
    }
}

#[test]
fn sparse_parallel_ranks_removes_zero_entries_when_parallel_pair_dissolves() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(0., 0.));
    let b = graph.add_node(card(500., 50.));
    let first = graph.add_edge(Edge::between_nodes(a, b));
    let second = graph.add_edge(Edge::between_nodes(a, b));
    let mut engine = CanvasEngine::default();
    engine.sync(&graph);
    assert_eq!(engine.diagnostics().parallel_ranks, 2);
    graph.edges.remove(&second);
    engine.sync(&graph);
    assert_eq!(engine.diagnostics().parallel_ranks, 0);
    let mount = engine.begin_frame(&graph, SIZE);
    assert_eq!(mount.visible_edges, [first]);
}

#[test]
fn diagnostics_and_debug_overlay_options_report_accurate_counts() {
    assert!(!DebugOverlayOptions::Off.is_active());
    assert!(
        matches!(DebugOverlayOptions::hud(),DebugOverlayOptions::Active(l) if l.stats_hud && !l.hit_rects)
    );
    assert!(
        matches!(DebugOverlayOptions::all(),DebugOverlayOptions::Active(l) if l.lod_badges && l.port_anchors && l.hit_rects && l.label_obstacles && l.spatial_bounds)
    );
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(10., 10.));
    let b = graph.add_node(card(300., 60.));
    graph.add_node(card(7000., 80.));
    let edge = graph.add_edge(Edge::between_nodes(a, b).with_label("label"));
    let store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    let mount = engine.begin_frame(&store, SIZE);
    assert_eq!(engine.diagnostics().last_sync_kind, SyncKind::Full);
    let mut frame = engine.finish_frame(&store, mount, []);
    let stats = frame.stats;
    assert_eq!(
        (stats.total_nodes, stats.visible_nodes, stats.culled_nodes),
        (3, 2, 1)
    );
    assert_eq!(
        (
            stats.total_edges,
            stats.visible_edges,
            stats.culled_edges,
            stats.dirty_edges_resolved
        ),
        (1, 1, 0, 1)
    );
    let d = engine.diagnostics();
    assert_eq!(d.last_frame, Some(stats));
    assert_eq!(d.last_sync_kind, SyncKind::Noop);
    assert_eq!(d.needs_tick.needs_tick(), engine.needs_tick());
    assert!(d.spatial_cells > 0);
    let mut hits = FrameHits::default();
    hits.push_label(edge, 0, Some(panel()));
    hits.push_adornment(a, 3, panel());
    hits.push_host_part(HostPartId(7), panel(), CanvasPaintLayer::AboveForeground);
    assert!(engine.publish_frame_hits(&mut frame, hits));
    assert_eq!(frame.hit_plan.label_debug_rects().next(), Some(panel()));
    assert_eq!(frame.hit_plan.adornment_debug_rects().next(), Some(panel()));
    assert_eq!(frame.hit_plan.host_part_debug_rects().next(), Some(panel()));
    frame
        .hit_plan
        .register_overlay(OverlayId::new(2), panel(), None);
    assert_eq!(frame.hit_plan.overlay_debug_rects().next(), Some(panel()));
    let mut grid = HierarchicalSpatialIndex::default();
    grid.upsert(a, engine.view().node_rect(&store, a).unwrap());
    let mut cells = 0;
    grid.visit_active_cells(|_, _, n| {
        assert_eq!(n, 1);
        cells += 1
    });
    assert_eq!(grid.cell_count(), cells);
    assert_eq!(grid.entry_count(), 1);
    assert_eq!(grid.level_count(), 1);
}

#[test]
fn live_envelope_matches_exact_measured_port_and_translated_corridor() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(3200., 10.));
    let b = graph.add_node(card(3300., 360.));
    let out = graph.add_port(Port::new(a, "out", PortDirection::Out));
    let input = graph.add_port(Port::new(b, "in", PortDirection::In));
    let port_edge =
        graph.add_edge(Edge::between_ports(a, out, b, input).with_route(EdgeRoute::Straight));
    let corridor = graph.add_edge(Edge::between_nodes(a, b).with_route(EdgeRoute::orthogonal()));
    let mut view = CanvasView::new();
    view.sync_graph(&graph);
    let port = MeasuredPort {
        id: out,
        side: HandlePosition::Right,
        rect_in_node: CanvasRect::new(CanvasPoint::new(-2900., 50.), CanvasSize::new(10., 8.)),
    };
    assert!(view.set_node_geometry(
        &graph,
        a,
        view.node_rect(&graph, a).unwrap(),
        Some(&[port]),
        MeasurementKind::Canonical
    ));
    assert!(
        view.set_derived_edge_routes(
            &graph,
            [DerivedEdgeRoute::new(
                corridor,
                vec![CanvasPoint::new(250., 40.), CanvasPoint::new(250., 380.)]
            )
            .with_border_radius(11.)]
        )
    );
    let mut p = InteractionPresentation::default();
    p.dragging_nodes.extend([a, b]);
    p.drag_delta = CanvasPoint::new(20., 5.);
    let mut ids = [port_edge, corridor];
    ids.sort_unstable();
    let eager = view.build_edge_paint_plan_for_edges(&graph, &p, &ids);
    assert_eq!(eager.resting_edges.len(), 2);
    assert_eq!(view.build_edge_paint_plan(&graph, SIZE, &p), eager);
    for edge in &eager.resting_edges {
        let path = edge.path.path(&view).unwrap();
        assert!(
            flatten_edge_path(path, Default::default())
                .unwrap()
                .segments
                .iter()
                .any(|s| s.from.x < SIZE.width)
        );
    }
}

#[test]
fn scratch_reuse_preserves_spatial_label_and_ribbon_results() {
    let mut index = HierarchicalSpatialIndex::default();
    let area = CanvasRect::new(CanvasPoint::default(), CanvasSize::new(1300., 1200.));
    index.upsert(7, area);
    let mut scratch = spatial::SpatialQueryScratch::default();
    for _ in 0..2 {
        assert_eq!(index.query_rect_into_with_scratch(area, &mut scratch), [7]);
    }
    index.remove(7);
    assert!(
        index
            .query_rect_into_with_scratch(area, &mut scratch)
            .is_empty()
    );
    let mut labels = spatial::LabelLayoutScratch::default();
    let label = EdgeLabelCandidate::new(ViewPoint::new(90., 90.), ViewSize::new(32., 15.));
    let candidates = [label, label.with_pinned(true)];
    let cards = [
        ViewRect::new(ViewPoint::new(40., 75.), ViewSize::new(100., 30.)),
        ViewRect::new(ViewPoint::new(60., 38.), ViewSize::new(80., 30.)),
    ];
    for obstacles in [&cards[..], &[], &cards[..1]] {
        assert_eq!(
            labels.resolve(panel(), &candidates, obstacles),
            resolve_edge_label_rects(panel(), &candidates, obstacles)
        );
        assert!(labels.resolve(panel(), &[], obstacles).is_empty());
    }
    let run = [
        (0., 0., 0.),
        (20., 0., 20.),
        (20., 20., 40.),
        (40., 20., 60.),
    ]
    .map(|(x, y, distance_px)| StrokeSample {
        point: ViewPoint::new(x, y),
        distance_px,
    });
    let mut ribbon = RibbonScratch::default();
    for samples in [&run[..], &run[..2], &run[1..]] {
        let mut expected = Vec::new();
        let mut actual = Vec::new();
        solve_ribbon_sections(
            samples,
            StrokeCap::Round,
            |_| 3.,
            |s| expected.extend_from_slice(s),
        );
        stroke::ribbon::solve_ribbon_sections_with_scratch(
            samples,
            StrokeCap::Round,
            |_| 3.,
            |s| actual.extend_from_slice(s),
            &mut ribbon,
        );
        assert_eq!(actual, expected);
        assert!(!actual.is_empty());
    }
}

#[test]
fn debug_layers_use_published_hits_and_collect_all_handle_types() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(100., 100.).with_resizable(true));
    let b = graph.add_node(card(510., 220.).with_resizable(true));
    graph.add_port(Port::new(a, "out", PortDirection::Out));
    let edge = graph.add_edge(Edge::between_nodes(a, b).with_route(EdgeRoute::workflow_bezier()));
    let mut profile = CanvasProfile::workflow();
    profile.connection.show_node_connect_handles = true;
    profile.scene.show_resize_handles = true;
    profile.scene.show_reconnect_knobs = true;
    profile.scene.show_bend_handles = true;
    let mut engine = CanvasEngine::new(profile);
    let extra = CanvasRect::new(CanvasPoint::new(10., 12.), CanvasSize::new(300., 300.));
    engine.set_extra_content_bounds(Some(extra));
    engine.select_node(&graph, Some(a));
    let mount = engine.begin_frame(&graph, SIZE);
    let nodes = engine.finish_frame(&graph, mount, []);
    assert!(!nodes.resize_handles.is_empty() && !nodes.connect_handles.is_empty());
    let mut selection = Selection::default();
    selection.edges.insert(edge);
    engine.set_selection(&graph, selection);
    let mount = engine.begin_frame(&graph, SIZE);
    let mut f = engine.finish_frame(&graph, mount, []);
    assert!(!f.bend_handles.is_empty() && !f.reconnect_knobs.is_empty());
    f.resize_handles = nodes.resize_handles;
    f.group_resize_handles.push(f.resize_handles[0]);
    f.connect_handles = nodes.connect_handles;
    f.active_connect_handle = Some(f.connect_handles[0]);
    f.branch_reconnect_knobs
        .push((b, ViewPoint::new(470., 150.)));
    f.foreground_nodes[0].zoom_measurement_frozen = true;
    engine.register_overlay(OverlayId::new(9), panel(), None);
    assert_eq!(f.hit_plan.overlay_debug_rects().count(), 0);
    let DebugOverlayOptions::Active(layers) = DebugOverlayOptions::all() else {
        unreachable!()
    };
    let scene = engine.build_debug_overlay_scene(&graph, &f, layers, [panel()]);
    assert_eq!(scene.diagnostics, Some(engine.diagnostics()));
    assert_eq!(scene.frame_stats, Some(f.stats));
    assert_eq!(scene.spatial_bounds.len(), 3);
    assert!(
        scene
            .spatial_bounds
            .contains(&extra.to_view_rect(f.viewport).unwrap())
    );
    assert_eq!(scene.label_obstacles.len(), 3);
    assert!(scene.label_obstacles.contains(&panel()));
    assert!(scene.hit_rects.contains(&panel()));
    assert_eq!(scene.port_anchors.len(), 3);
    assert_eq!(scene.lod_badges[0].label, "FROZEN");
    assert_eq!(scene.stats_lines.len(), 4);
    assert_eq!(
        scene.hit_circles.len(),
        f.connect_handles.len()
            + 1
            + f.resize_handles.len()
            + 1
            + f.bend_handles.len()
            + f.reconnect_knobs.len()
            + 1
    );
    assert_eq!(
        scene.hit_circles[0].radius_px,
        f.connect_handles[0].hit_radius_px
    );
    assert_eq!(
        scene.hit_circles.last().unwrap().center,
        ViewPoint::new(470., 150.)
    );
    assert_eq!(
        engine.build_debug_overlay_scene(
            &graph,
            &f,
            DebugOverlayLayers::default(),
            std::iter::from_fn(|| panic!("disabled layer visited"))
        ),
        DebugOverlayScene::default()
    );
}

#[test]
fn spatial_freshness_requires_a_known_matching_document_and_revision() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(10., 20.));
    let mut e = CanvasEngine::default();
    e.sync(&graph);
    assert!(!e.is_spatially_synced_with(&graph) && !e.view().is_spatially_synced_with(&graph));
    let mut store = GraphStore::new(graph);
    e.sync(&store);
    assert!(e.is_spatially_synced_with(&store) && e.view().is_spatially_synced_with(&store));
    assert!(!e.is_spatially_synced_with(&GraphStore::new(Graph::<()>::new())));
    store
        .apply_changes(&[GraphChange::MoveNodes(vec![(
            a,
            CanvasPoint::new(90., 80.),
        )])])
        .unwrap();
    assert!(!e.is_spatially_synced_with(&store) && !e.view().is_spatially_synced_with(&store));
}

#[test]
fn unversioned_sizing_and_origin_changes_invalidate_equal_pixel_mounts() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(Node::new("card", CanvasPoint::new(50., 50.), ()));
    let mut e = CanvasEngine::default();
    let mount = e.begin_frame(&g, SIZE);
    let size = e.view().default_node_size();
    let node = g.nodes.get_mut(&a).unwrap();
    node.sizing = NodeSizing::fixed_size(size);
    let f = e.finish_frame(&g, mount, []);
    assert_eq!(f.foreground_nodes[0].sizing, NodeSizing::fixed_size(size));
    assert_eq!(f.foreground_nodes[0].explicit_size, Some(size));
    let mount = e.begin_frame(&g, SIZE);
    let node = g.nodes.get_mut(&a).unwrap();
    node.origin = (0.5, 0.5);
    node.pos = CanvasPoint::new(50. + size.width / 2., 50. + size.height / 2.);
    let f = e.finish_frame(&g, mount, []);
    assert_eq!(f.foreground_nodes[0].pos, g.nodes[&a].pos);
    let mount = e.begin_frame(&g, SIZE);
    g.nodes.get_mut(&a).unwrap().is_container = true;
    assert!(e.finish_frame(&g, mount, []).foreground_nodes[0].is_container);
}

#[test]
fn selection_revision_tracks_visibility_and_structural_pruning() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(10., 20.));
    let b = g.add_node(card(250., 20.).with_branch_parent(a, 0));
    let mut view = CanvasView::new();
    view.set_structural_connectors(StructuralConnectorMode::derived(EdgeRoute::Straight));
    view.sync_graph(&g);
    view.selection_mut().nodes.insert(b);
    let before = view.revisions().selection;
    view.set_view_collapsed(&g, a, Some(true));
    assert!(view.selection().nodes.is_empty() && view.revisions().selection > before);
    view.set_view_collapsed(&g, a, Some(false));
    view.selection_mut().structural_branches.insert(b);
    let before = view.revisions().selection;
    view.set_structural_connectors(StructuralConnectorMode::ExplicitEdges);
    assert!(view.selection().structural_branches.is_empty() && view.revisions().selection > before);
}

#[test]
fn shared_bends_follow_displayed_positions_relative_to_resting_overrides() {
    let mut g: Graph = Graph::new();
    let p = CanvasPoint::new;
    let a = g.add_node(card(10., 10.));
    let b = g.add_node(card(410., 10.));
    g.add_edge(
        Edge::between_nodes(a, b)
            .with_route(EdgeRoute::Straight)
            .with_waypoints(vec![p(240., 220.)]),
    );
    let mut view = CanvasView::new();
    view.sync_graph(&g);
    view.set_view_layout_overrides(a, [(a, p(60., 40.)), (b, p(460., 40.))]);
    for dragging in [false, true] {
        let mut live = InteractionPresentation::default();
        if dragging {
            live.dragging_nodes.extend([a, b]);
            live.drag_delta = p(300., 300.);
        }
        live.node_visual_overrides
            .extend([(a, p(80., 50.)), (b, p(480., 50.))]);
        let plan = view.build_edge_paint_plan(&g, SIZE, &live);
        let path = plan.resting_edges[0].path.path(&view).unwrap();
        assert!(
            path.commands.contains(&PathCommand::LineTo(p(260., 230.))),
            "{:?}",
            path.commands
        );
    }
}

#[test]
fn measurement_reindexes_stationary_fan_peers_before_computing_live_slots() {
    let mut g: Graph = Graph::new();
    let hub = g.add_node(card(0., 200.));
    let a = g.add_node(Node::new("auto", CanvasPoint::new(500., 100.), ()));
    let b = g.add_node(card(500., 380.));
    for peer in [a, b] {
        g.add_edge(Edge::between_nodes(hub, peer).with_route(EdgeRoute::Straight));
    }
    let mut e = CanvasEngine::default();
    let mut scene = e.profile().scene;
    scene.side_anchor_fan_out = SideAnchorFanOutPolicy::balanced();
    e.set_scene_settings(scene);
    let mount = e.begin_frame(&g, SIZE);
    e.finish_frame(&g, mount, []);
    e.set_view_layout_overrides(hub, [(b, CanvasPoint::new(500., 250.))], true);
    let mount = e.begin_frame(&g, SIZE);
    let first = e.finish_frame(
        &g,
        mount,
        [NodeMeasurement::new(
            a,
            CanvasSize::new(100., 500.),
            PortMeasurement::Unreported,
        )],
    );
    assert!(first.geometry_measured);
    let slots = |f: &FramePlan, e: &CanvasEngine| {
        let mut result = Vec::new();
        for item in &f.edge_plan.resting_edges {
            let PathCommand::MoveTo(start) = item.path.path(e.view()).unwrap().commands[0] else {
                unreachable!()
            };
            result.push((item.target, start.y));
        }
        result.sort_by_key(|pair| pair.0);
        result
    };
    let initial = slots(&first, &e);
    assert_eq!(initial.len(), 2);
    assert_ne!(initial[0].1, initial[1].1);
    let mount = e.begin_frame(&g, SIZE);
    assert_eq!(initial, slots(&e.finish_frame(&g, mount, []), &e));
}

#[test]
fn canonical_deltas_distinguish_sizes_and_ports_and_reject_stale_reports() {
    let mut g: Graph = Graph::new();
    let id = g.add_node(Node::new("card", CanvasPoint::default(), ()));
    let pid = g.add_port(Port::new(id, "out", PortDirection::Out));
    let mut e = CanvasEngine::default();
    let size = CanvasSize::new(160., 84.);
    let report = |y| {
        PortMeasurement::Measured(vec![MeasuredPort {
            id: pid,
            side: HandlePosition::Right,
            rect_in_node: CanvasRect::new(CanvasPoint::new(150., y), CanvasSize::new(10., 8.)),
        }])
    };
    let measure = |e: &mut CanvasEngine, ports| {
        let m = e.begin_frame(&g, SIZE);
        e.finish_frame(&g, m, [NodeMeasurement::new(id, size, ports)])
            .measurement_delta
    };
    let delta = measure(&mut e, report(10.));
    assert_eq!(delta.nodes, [id]);
    assert_eq!(delta.ports, [id]);
    assert!(measure(&mut e, report(10.1)).is_empty());
    assert!(measure(&mut e, PortMeasurement::Unreported).is_empty());
    let ports = measure(&mut e, report(13.));
    assert_eq!(ports.ports, [id]);
    assert!(ports.nodes.is_empty());
    assert_eq!(measure(&mut e, PortMeasurement::Empty), ports);
    assert!(measure(&mut e, PortMeasurement::Empty).is_empty());
    measure(&mut e, report(12.));
    let mount = e.begin_frame(&g, SIZE);
    e.invalidate_measurements([id, id]);
    assert!(e.view().node_size(id).is_none() && e.view().port_geometry(pid).is_none());
    assert!(
        e.finish_frame(&g, mount, [NodeMeasurement::new(id, size, report(10.))])
            .measurement_delta
            .is_empty()
    );
    assert_eq!(measure(&mut e, report(12.)), delta);
    e.invalidate_all_measurements();
    assert!(e.view().measured_node_sizes().is_empty());
    assert_eq!(e.diagnostics().measured_ports, 0);
}

#[test]
fn releasing_one_fixed_axis_remounts_offscreen_without_exporting_fallbacks() {
    for width in [true, false] {
        let mut g: Graph = Graph::new();
        let mut n = Node::new("auto", CanvasPoint::new(3000., 200.), ());
        n.sizing = if width {
            NodeSizing::fixed_width(100.)
        } else {
            NodeSizing::fixed_height(80.)
        };
        let id = g.add_node(n);
        let mut profile = CanvasProfile::default();
        profile.scene.include_unmeasured_offscreen = true;
        let mut e = CanvasEngine::new(profile);
        let mount = e.begin_frame(&g, SIZE);
        let size = CanvasSize::new(100., 80.);
        e.finish_frame(
            &g,
            mount,
            [NodeMeasurement::new(id, size, PortMeasurement::Unreported)],
        );
        assert_eq!(e.view().node_size(id), Some(size));
        assert!(e.begin_frame(&g, SIZE).measure_only_nodes.is_empty());
        g.nodes.get_mut(&id).unwrap().sizing = NodeSizing::default();
        let mount = e.begin_frame(&g, SIZE);
        assert_eq!(mount.measure_only_nodes[0].id, id);
        assert!(
            e.view().node_size(id).is_none() && !e.view().measured_node_sizes().contains_key(&id)
        );
        let rect = e.view().node_rect(&g, id).unwrap();
        if width {
            assert_eq!(rect.size.height, 80.);
        } else {
            assert_eq!(rect.size.width, 100.);
        }
        let f = e.finish_frame(
            &g,
            mount,
            [NodeMeasurement::new(id, size, PortMeasurement::Unreported)],
        );
        assert_eq!(f.measurement_delta.nodes, [id]);
        assert_eq!(e.view().node_size(id), Some(size));
    }
}

#[test]
fn frozen_view_state_compatibility_and_projection_settings_round_trip() {
    let old: ViewState = serde_json::from_str(
        r#"{
        "viewport":{"pan":{"x":5.0,"y":-7.0},"zoom":1.25},
        "selection":{"nodes":[],"edges":[]},"draw_order":[],
        "container_fold_overrides":{},"view_hidden_nodes":[],"bookmarks":[]
    }"#,
    )
    .unwrap();
    assert_eq!(old.emphasis_mode, EmphasisMode::None);
    assert!(
        old.node_lod_overrides.is_empty()
            && old.collapsed_container_sizes.is_empty()
            && old.container_hulls.is_empty()
    );
    let mut g: Graph = Graph::new();
    let root = g.add_node(card(0., 0.).with_is_container(true));
    let member = g.add_node(card(60., 50.).with_container(root));
    let mut e = CanvasEngine::default();
    e.try_restore_view_state(&g, &old).unwrap();
    assert_eq!(e.viewport(), old.viewport);
    let pos = CanvasPoint::new(150., 120.);
    e.set_view_layout_overrides(root, [(member, pos)], false);
    assert!(e.set_container_hull(root, Some(HullOptions::new(12., 5.))));
    e.set_emphasis_mode(EmphasisMode::selection_neighborhood(2));
    e.set_node_lod_override(member, Some(NodeLod::Compact));
    e.set_collapsed_container_size(&g, root, Some(CanvasSize::new(77., 33.)));
    let state = e.save_view_state();
    let json = serde_json::to_string(&state).unwrap();
    let saved: ViewState = serde_json::from_str(&json).unwrap();
    assert_eq!(saved, state);
    assert_eq!(saved.node_lod_overrides[&member], NodeLod::Compact);
    assert_eq!(saved.container_hulls[&root], HullOptions::new(12., 5.));
    e.reset_profile_preserving_view(*e.profile());
    e.sync(&g);
    assert_eq!(e.view().view_resting_pos(member), Some(pos));
    assert!(e.view().container_hull(root).is_some());
    assert_eq!(e.save_view_state(), saved);
    let mut fresh = CanvasEngine::default();
    fresh.restore_view_state(&g, saved.clone());
    assert_eq!(fresh.save_view_state(), saved);
    assert!(fresh.view().container_hull(root).is_some());
    assert!(fresh.view().view_layout_overrides().is_empty());
    let mut folded = saved.clone();
    folded.container_fold_overrides.insert(root, true);
    e.try_restore_view_state(&g, &folded).unwrap();
    assert!(e.view().view_layout_overrides().is_empty());
    assert_eq!(
        e.view().node_rect(&g, root).unwrap().size,
        CanvasSize::new(77., 33.)
    );
}

#[test]
fn failed_restore_leaves_editor_camera_gesture_and_queued_events_intact() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(10., 10.));
    let b = g.add_node(card(300., 10.).with_branch_parent(a, 0));
    let mut s = GraphStore::new(g);
    let mut e = CanvasEngine::default();
    e.sync(&s);
    e.set_tool_mode(ToolMode::Hand);
    let down = PointerSample::new(
        ViewPoint::new(600., 410.),
        PointerButton::Left,
        ModifiersState::default(),
        SIZE,
        1.,
        1,
    );
    e.dispatch(
        &mut s,
        CanvasInput::PointerDown(down),
        InputContext::default(),
    );
    e.animate_viewport_to(camera(-250.), ViewportTransition::SPRING);
    e.set_editing_node(Some(a));
    let before = e.save_view_state();
    let mut bad = before.clone();
    let foreign = GraphId::new();
    bad.source_id = Some(foreign);
    let err = e.try_restore_view_state(&s, &bad).unwrap_err();
    assert_eq!((err.expected, err.actual), (s.source_id(), foreign));
    assert!(err.to_string().contains(&foreign.to_string()));
    assert_eq!(e.restore_view_state(&s, bad), CanvasEffects::default());
    assert_eq!(e.save_view_state(), before);
    assert_eq!(e.captured_button(), Some(PointerButton::Left));
    assert_eq!(e.viewport_destination(), camera(-250.));
    assert_eq!(e.editing_node(), Some(a));
    assert_eq!(e.drain_pending_events().len(), 1);
    e.set_view_layout_overrides(a, [(b, CanvasPoint::new(380., 20.))], true);
    let mut valid = before;
    valid.focus_root = Some(a);
    valid.selection.nodes.insert(b);
    let fx = e.try_restore_view_state(&s, &valid).unwrap();
    assert!(fx.redraw && !e.has_active_gesture() && !e.is_layout_animating());
    assert_eq!(fx.capture, PointerCaptureEffect::Release);
    assert!(fx.events.contains(&CanvasEvent::EditingNodeChanged {
        previous: Some(a),
        current: None,
        reason: EditEndReason::ViewRestored
    }));
    assert!(fx.events.contains(&CanvasEvent::SelectionChanged {
        selection: valid.selection.clone(),
        origin: ChangeOrigin::Programmatic
    }));
    assert!(fx.events.contains(&CanvasEvent::FocusRootChanged {
        root: Some(a),
        origin: ChangeOrigin::Programmatic
    }));
    assert!(e.view().view_layout_overrides().is_empty());
    e.set_view_layout_overrides(a, [(b, CanvasPoint::new(380., 20.))], false);
    valid.fold_overrides.insert(a, true);
    e.try_restore_view_state(&s, &valid).unwrap();
    assert!(e.view().view_layout_overrides().is_empty());
}

#[test]
fn cold_profile_sync_prunes_removed_roots_and_hulls() {
    let mut g: Graph = Graph::new();
    let root = g.add_node(card(10., 10.).with_is_container(true));
    let a = g.add_node(card(240., 100.));
    let mut e = CanvasEngine::default();
    e.sync(&g);
    e.set_container_hull(root, Some(HullOptions::new(20., 4.)));
    e.set_view_layout_overrides(root, [(a, CanvasPoint::new(100., 20.))], false);
    e.reset_profile_preserving_view(*e.profile());
    g.nodes.remove(&root);
    e.sync(&g);
    assert!(e.save_view_state().container_hulls.is_empty());
    assert!(e.view().view_layout_overrides().is_empty());
    assert_eq!(e.view().view_resting_pos(a), Some(g.nodes[&a].pos));
}

#[test]
fn selective_view_invalidation_preserves_unrelated_geometry() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(Node::new("a", CanvasPoint::default(), ()));
    let b = g.add_node(Node::new("b", CanvasPoint::new(300., 50.), ()));
    let mut view = CanvasView::new();
    view.sync_graph(&g);
    let size = CanvasSize::new(150., 43.);
    for id in [a, b] {
        assert!(view.set_node_geometry(
            &g,
            id,
            CanvasRect::new(CanvasPoint::default(), size),
            None,
            MeasurementKind::Canonical
        ));
    }
    view.invalidate_measurements([a, NodeId::new()]);
    assert_eq!(
        view.node_rect(&g, a).unwrap().size,
        view.default_node_size()
    );
    assert_eq!(view.node_size(b), Some(size));
    assert_eq!(view.measured_node_sizes().len(), 1);
    let revisions = view.revisions();
    view.invalidate_measurements([a]);
    assert_eq!(view.revisions(), revisions);
    view.invalidate_all_measurements();
    assert!(view.measured_node_sizes().is_empty());
}
