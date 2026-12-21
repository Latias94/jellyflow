use super::*;

#[test]
fn invalid_derived_input_is_rejected_and_resting_override_divergence_prunes_the_stamp() {
    let (store, mut view, [source, target], edge) = scene();
    view.set_derived_edge_routes(&store, [derived(edge)]);
    let revision = view.scene_rev();
    for invalid in [
        derived(edge).with_border_radius(-1.0),
        derived(edge).with_label_center(Some(point(f32::NAN, 0.0))),
        DerivedEdgeRoute::new(edge, vec![point(0.0, f32::INFINITY)]),
    ] {
        assert!(!view.set_derived_edge_routes(&store, [invalid]));
        assert_eq!(view.scene_rev(), revision);
        assert!(view.has_active_derived_route(edge));
    }
    let source_pos = store.graph().nodes[&source].pos;
    let target_pos = store.graph().nodes[&target].pos;
    let delta = point(20.0, 40.0);
    view.set_view_layout_overrides(
        source,
        [(source, source_pos + delta), (target, target_pos + delta)]
            .into_iter()
            .collect(),
    );
    assert!(view.has_active_derived_route(edge));
    assert_eq!(
        view.resolve_edge_route(&store, edge)
            .unwrap()
            .path
            .label
            .point,
        point(400.0, 300.0) + delta
    );
    view.set_view_layout_overrides(
        source,
        [(source, source_pos), (target, target_pos + delta)]
            .into_iter()
            .collect(),
    );
    assert!(!view.has_active_derived_route(edge));
    view.set_view_layout_overrides(
        source,
        [(source, source_pos + delta), (target, target_pos + delta)]
            .into_iter()
            .collect(),
    );
    assert!(!view.has_active_derived_route(edge));
}

#[test]
fn same_document_anchor_edits_and_measurement_resizes_invalidate_derived_routes() {
    let (mut store, mut view, [source, _], edge) = scene();
    view.set_derived_edge_routes(&store, [derived(edge)]);
    store
        .apply_changes(&[GraphChange::Reconnect {
            edge,
            endpoint: EdgeEndpoint::Source,
            node: source,
            anchor: EdgeAnchor::side(HandlePosition::Bottom),
        }])
        .unwrap();
    view.sync_graph(&store);
    assert!(!view.has_active_derived_route(edge));
    store.undo();
    view.sync_graph(&store);
    assert!(!view.has_active_derived_route(edge));
    let mut graph = store.graph().clone();
    graph.nodes.get_mut(&source).unwrap().sizing = NodeSizing::default();
    let store = GraphStore::new(graph);
    view.sync_graph(&store);
    view.set_derived_edge_routes(&store, [derived(edge)]);
    assert!(view.set_node_geometry(
        &store,
        source,
        rect(-1200.0, 100.0, 160.0, 80.0),
        None,
        MeasurementKind::Canonical
    ));
    assert!(!view.has_active_derived_route(edge));
    assert!(!view.clear_derived_edge_routes());
}

fn scene() -> (GraphStore, CanvasView, [NodeId; 2], EdgeId) {
    let mut graph: Graph = Graph::new();
    let source = graph.add_node(card(1, -1200.0, 100.0));
    let target = graph.add_node(card(2, 1500.0, 100.0));
    let edge = graph.add_edge(
        Edge::with_anchors(
            source,
            EdgeAnchor::side(HandlePosition::Right),
            target,
            EdgeAnchor::side(HandlePosition::Left),
            (),
        )
        .with_id(EdgeId::from_u64(1))
        .with_route(EdgeRoute::orthogonal())
        .with_label("route"),
    );
    let store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    (store, view, [source, target], edge)
}

fn derived(edge: EdgeId) -> DerivedEdgeRoute {
    DerivedEdgeRoute::new(
        edge,
        vec![
            point(-1000.0, 130.0),
            point(-1000.0, 300.0),
            point(400.0, 300.0),
            point(1400.0, 300.0),
            point(1400.0, 130.0),
        ],
    )
    .with_border_radius(16.0)
    .with_label_center(Some(point(400.0, 300.0)))
}

fn live_route(
    view: &mut CanvasView,
    store: &GraphStore,
    edge: EdgeId,
    changes: &[(NodeId, CanvasPoint)],
) -> EdgePath {
    let mut presentation = InteractionPresentation::default();
    presentation
        .node_visual_overrides
        .extend(changes.iter().copied());
    let plan = view.build_edge_paint_plan_for_edges(store, &presentation, &[edge]);
    plan.resting_edges
        .iter()
        .chain(&plan.elevated_edges)
        .find(|item| item.authored_edge() == Some(edge))
        .unwrap()
        .path
        .path(view)
        .unwrap()
        .clone()
}

#[test]
fn rounded_polyline_primitives_preserve_radius_and_round_both_dispatch_paths() {
    let source = EdgeEndpointPosition {
        point: point(0.0, 0.0),
        position: HandlePosition::Right,
    };
    let target = EdgeEndpointPosition {
        point: point(100.0, 100.0),
        position: HandlePosition::Left,
    };
    let endpoints = EdgePosition { source, target };
    let waypoints = [point(100.0, 0.0)];
    let plain = polyline_edge_path(source, target, &waypoints).unwrap();
    let rounded = rounded_polyline_edge_path(source, target, &waypoints, 10.0).unwrap();
    assert!(
        plain
            .commands
            .iter()
            .all(|command| !matches!(command, PathCommand::CubicTo { .. }))
    );
    assert!(
        rounded
            .commands
            .iter()
            .any(|command| matches!(command, PathCommand::CubicTo { .. }))
    );
    assert_eq!(plain.label.point, point(100.0, 0.0));
    assert_eq!(rounded.label.point, point(97.5, 2.5));
    assert_eq!(
        resolve_edge_path_ex(
            EdgeRoute::polyline_rounded(10.0),
            endpoints,
            &waypoints,
            0.0
        ),
        Some(rounded)
    );
    assert_eq!(
        resolve_edge_path_ex(EdgeRoute::polyline(), endpoints, &waypoints, 0.0),
        Some(plain)
    );
    let route = EdgeRoute::polyline_rounded(10.0);
    assert!(route.is_valid());
    assert!(!route.supports_bend_handle());
    assert_eq!(route.center(), None);
    assert_eq!(route.translated(point(10.0, 20.0)), Some(route));
    assert_eq!(route.translated(point(f32::NAN, 0.0)), None);
    for radius in [-1.0, f32::NAN, f32::INFINITY] {
        let route = EdgeRoute::polyline_rounded(radius);
        assert!(!route.is_valid());
        assert!(resolve_edge_path_ex(route, endpoints, &waypoints, 0.0).is_none());
    }
    let offset =
        resolve_edge_path_ex(EdgeRoute::polyline_rounded(10.0), endpoints, &[], 30.0).unwrap();
    assert!(
        offset
            .commands
            .iter()
            .any(|command| matches!(command, PathCommand::CubicTo { .. }))
    );
}

#[test]
fn derived_waypoints_and_labels_survive_offscreen_endpoint_broad_phase_culling() {
    let (store, mut view, _, edge) = scene();
    let viewport = ViewRect::new(ViewPoint::new(300.0, 250.0), ViewSize::new(200.0, 100.0));
    assert!(view.visible_edge_ids(&store, viewport, None).is_empty());
    assert!(view.set_derived_edge_routes(&store, [derived(edge)]));
    assert!(view.has_active_derived_route(edge));
    assert_eq!(view.visible_edge_ids(&store, viewport, None), vec![edge]);
    assert_eq!(
        view.edge_route(edge).unwrap().path.label.point,
        point(400.0, 300.0)
    );
    assert!(view.clear_derived_edge_routes());
    assert!(view.visible_edge_ids(&store, viewport, None).is_empty());
    let label = DerivedEdgeRoute::new(edge, vec![]).with_label_center(Some(point(400.0, 900.0)));
    assert!(view.set_derived_edge_routes(&store, [label]));
    let label_viewport = ViewRect::new(ViewPoint::new(350.0, 850.0), ViewSize::new(100.0, 100.0));
    assert_eq!(
        view.visible_edge_ids(&store, label_viewport, None),
        vec![edge]
    );
    assert!(
        view.edge_route(edge)
            .unwrap()
            .bounds
            .contains_point(point(400.0, 900.0))
    );
    assert!(view.replace_derived_edge_routes(&store, []));
    assert!(
        view.visible_edge_ids(&store, label_viewport, None)
            .is_empty()
    );
}

#[test]
fn derived_routes_do_not_double_offset_parallel_lanes_or_expose_bend_handles() {
    let (store, _, _, edge) = scene();
    let mut graph = store.graph().clone();
    let mut second = graph.edges[&edge].clone();
    second.id = EdgeId::from_u64(2);
    let other = graph.add_edge(second);
    let store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    assert!(view.set_derived_edge_routes(&store, [derived(edge), derived(other)]));
    let first = view.resolve_edge_route(&store, edge).unwrap().path.clone();
    let second = view.resolve_edge_route(&store, other).unwrap().path.clone();
    assert_eq!(first, second);
    let mut engine = CanvasEngine::default();
    engine.set_derived_edge_routes(&store, [derived(edge)]);
    let mut selection = Selection::default();
    selection.select_edge(edge, SelectionMode::Replace);
    engine.set_selection(&store, selection);
    let mount = engine.begin_frame(&store, SIZE);
    let frame = engine.finish_frame(&store, mount, []);
    assert!(frame.bend_handles.iter().all(|handle| handle.edge != edge));
}

#[test]
fn derived_routes_follow_only_uniform_dual_translation_and_resting_sync_prunes() {
    let (mut store, mut view, [source, target], edge) = scene();
    store
        .move_nodes([(target, point(131_072.0, 100.0))])
        .unwrap();
    view.sync_graph(&store);
    view.set_derived_edge_routes(&store, [derived(edge)]);
    let initial = view.resolve_edge_route(&store, edge).unwrap().path.clone();
    let delta = point(10.3, -3.7);
    let source_pos = store.graph().nodes[&source].pos;
    let target_pos = store.graph().nodes[&target].pos;
    let src_delta = (source_pos + delta) - source_pos;
    let dst_delta = (target_pos + delta) - target_pos;
    assert!((src_delta.x - dst_delta.x).abs() > 1e-3);
    let moved = live_route(
        &mut view,
        &store,
        edge,
        &[(source, source_pos + delta), (target, target_pos + delta)],
    );
    assert_eq!(moved.label.point, initial.label.point + src_delta);
    assert_eq!(moved.commands.len(), initial.commands.len());
    let single = live_route(&mut view, &store, edge, &[(source, source_pos + delta)]);
    assert_ne!(single.label.point, initial.label.point);
    assert_ne!(single.commands, moved.commands);
    let mut resize = InteractionPresentation::default();
    resize
        .node_size_overrides
        .insert(source, CanvasSize::new(150.0, 60.0));
    let plan = view.build_edge_paint_plan_for_edges(&store, &resize, &[edge]);
    assert_ne!(
        plan.resting_edges[0].path.path(&view).unwrap().label.point,
        initial.label.point
    );
    store
        .move_nodes([(source, source_pos + delta), (target, target_pos + delta)])
        .unwrap();
    view.sync_graph(&store);
    assert!(view.has_active_derived_route(edge));
    assert_eq!(
        view.resolve_edge_route(&store, edge)
            .unwrap()
            .path
            .label
            .point,
        initial.label.point + src_delta
    );
    store.move_nodes([(source, source_pos)]).unwrap();
    view.sync_graph(&store);
    assert!(!view.has_active_derived_route(edge));
    store.move_nodes([(source, source_pos + delta)]).unwrap();
    view.sync_graph(&store);
    assert!(!view.has_active_derived_route(edge));
}

#[test]
fn a_semantic_route_edit_and_route_overrides_take_precedence_over_derived_corridors() {
    let (mut store, mut view, _, edge) = scene();
    let set_route = |store: &mut GraphStore, route| {
        store
            .apply_changes(&[GraphChange::SetEdgeRoute {
                edge,
                route,
                waypoints: None,
            }])
            .unwrap();
    };
    set_route(&mut store, EdgeRoute::smooth_step());
    view.set_derived_edge_routes(&store, [derived(edge)]);
    let facts = store.edge(edge).unwrap();
    let resting = view
        .resolve_edge_with_route(&store, &facts, facts.route)
        .unwrap();
    assert_eq!(resting.path.label.point, point(400.0, 300.0));
    let straight = view
        .resolve_edge_with_route(&store, &facts, EdgeRoute::Straight)
        .unwrap();
    assert_eq!(straight.path.commands.len(), 2);
    let center = point(300.0, 700.0);
    let centered = view
        .resolve_edge_with_route(&store, &facts, facts.route.with_center(Some(center)))
        .unwrap();
    assert_eq!(centered.geometry_midpoint, center);
    assert!(view.has_active_derived_route(edge));

    set_route(&mut store, EdgeRoute::Straight);
    view.sync_graph(&store);
    assert!(!view.has_active_derived_route(edge));
    assert_eq!(
        view.resolve_edge_route(&store, edge).unwrap().path,
        straight.path
    );
    store.undo();
    view.sync_graph(&store);
    assert!(!view.has_active_derived_route(edge));
}

#[test]
fn derived_route_survives_port_translation_but_expires_when_the_local_anchor_moves() {
    let mut graph = Graph::<(), (), ()>::new();
    let source = graph.add_node(card(1, 100.0, 100.0));
    let target = graph.add_node(card(2, 400.0, 100.0));
    let port = graph
        .add_port(Port::new(source, "out", PortDirection::Out).with_side(HandlePosition::Right));
    let edge = graph.add_edge(Edge::with_anchors(
        source,
        EdgeAnchor::Port(port),
        target,
        EdgeAnchor::side(HandlePosition::Left),
        (),
    ));
    let mut store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    let measure = |view: &mut CanvasView, source_graph: &GraphStore, bounds, local_y| {
        assert!(view.set_node_geometry(
            source_graph,
            source,
            bounds,
            Some(&[MeasuredPort {
                id: port,
                rect_in_node: rect(94.0, local_y, 6.0, 6.0),
                side: HandlePosition::Right,
            }]),
            MeasurementKind::Canonical
        ));
    };
    measure(&mut view, &store, rect(100.0, 100.0, 100.0, 60.0), 14.3);
    view.set_derived_edge_routes(&store, [derived(edge)]);
    let delta = point(10.3, 10.3);
    store
        .move_nodes([
            (source, point(100.0, 100.0) + delta),
            (target, point(400.0, 100.0) + delta),
        ])
        .unwrap();
    view.sync_graph(&store);
    assert!(view.has_active_derived_route(edge));

    let bounds = view.node_rect(&store, source).unwrap();
    measure(&mut view, &store, bounds, 44.3);
    assert_eq!(view.node_rect(&store, source), Some(bounds));
    assert!(!view.has_active_derived_route(edge));
    let routed = view.resolve_edge_route(&store, edge).unwrap();
    close(routed.endpoints.source.point.y, bounds.top() + 47.3);
    assert!(!view.clear_derived_edge_routes());
}

#[test]
fn rounded_polyline_uses_its_path_midpoint_and_preserves_explicit_label_placement() {
    let mut graph: Graph = Graph::new();
    let source = graph.add_node(card(1, 0.0, 20.0));
    let target = graph.add_node(card(2, 200.0, 150.0));
    let pinned = point(250.0, 110.0);
    let edge = graph.add_edge(
        Edge::with_anchors(
            source,
            EdgeAnchor::side(HandlePosition::Right),
            target,
            EdgeAnchor::side_at(HandlePosition::Left, 0.0),
            (),
        )
        .with_route(EdgeRoute::polyline_rounded(40.0))
        .with_waypoints(vec![point(200.0, 50.0)])
        .with_label("auto")
        .with_extra_label(
            EdgeLabel::new("pinned").with_placement(EdgeLabelPlacement::CanvasPoint(pinned)),
        )
        .with_extra_label(
            EdgeLabel::new("progress").with_placement(EdgeLabelPlacement::along_path(0.25)),
        ),
    );
    let store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    let route = view.resolve_edge_route(&store, edge).unwrap();
    assert_eq!(route.geometry_midpoint, point(190.0, 60.0));
    assert_eq!(route.path.label.point, route.geometry_midpoint);
    assert_eq!(route.label_anchors[1].point, pinned);
    assert_eq!(
        route.label_anchors[2].point,
        route
            .path
            .sample(EdgePathAnchor::Progress(0.25))
            .unwrap()
            .point
    );
    if let Ok(path) = std::env::var("JELLYFLOW_SVG_ARTIFACT") {
        std::fs::write(
            std::path::Path::new(&path).with_file_name("rounded-polyline.svg"),
            export_svg(
                &store,
                &view,
                &SvgExportOptions::default().with_font_size(10.0),
            ),
        )
        .unwrap();
    }
}

#[test]
fn authored_bends_win_and_anchor_changes_and_document_switches_expire_routes() {
    let (mut store, mut view, _, edge) = scene();
    view.set_derived_edge_routes(&store, [derived(edge)]);
    store
        .apply_changes(&[GraphChange::SetEdgeRoute {
            edge,
            route: EdgeRoute::orthogonal().with_center(Some(point(300.0, 700.0))),
            waypoints: None,
        }])
        .unwrap();
    view.sync_graph(&store);
    assert!(!view.has_active_derived_route(edge));
    assert_ne!(
        view.resolve_edge_route(&store, edge)
            .unwrap()
            .path
            .label
            .point,
        point(400.0, 300.0)
    );
    store.undo();
    view.sync_graph(&store);
    assert!(view.has_active_derived_route(edge));
    store
        .apply_changes(&[GraphChange::SetEdgeRoute {
            edge,
            route: EdgeRoute::polyline(),
            waypoints: Some(vec![point(300.0, 800.0)]),
        }])
        .unwrap();
    view.sync_graph(&store);
    assert!(!view.has_active_derived_route(edge));
    store.undo();
    view.sync_graph(&store);
    assert!(view.has_active_derived_route(edge));
    let mut graph = store.graph().clone();
    graph.edges.get_mut(&edge).unwrap().source_anchor = EdgeAnchor::side(HandlePosition::Bottom);
    let mut changed = GraphStore::new(graph);
    view.sync_graph(&changed);
    assert!(!view.has_active_derived_route(edge));
    view.set_derived_edge_routes(&changed, [derived(edge)]);
    changed
        .apply_changes(&[GraphChange::Disconnect(edge)])
        .unwrap();
    view.sync_graph(&changed);
    assert!(!view.has_active_derived_route(edge));
    assert!(!view.clear_derived_edge_routes());
}

#[test]
fn edge_projection_uses_arc_length_unit_tangent_and_precise_distance() {
    let mut graph: Graph = Graph::new();
    let source = graph.add_node(card(1, -100.0, -30.0));
    let target = graph.add_node(card(2, 100.0, 100.0));
    let edge = graph.add_edge(
        Edge::with_anchors(
            source,
            EdgeAnchor::side(HandlePosition::Right),
            target,
            EdgeAnchor::side_at(HandlePosition::Left, 0.0),
            (),
        )
        .with_route(EdgeRoute::polyline())
        .with_waypoints(vec![point(100.0, 0.0)]),
    );
    let store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    let projected = view
        .project_point_on_edge(&store, edge, point(90.0, 60.0))
        .unwrap();
    assert_eq!(projected.point, point(100.0, 60.0));
    assert_eq!(projected.tangent, point(0.0, 1.0));
    close(projected.progress, 0.8);
    close(projected.distance, 10.0);
    assert_eq!(
        EdgePathProjection::new(point(1.0, 2.0), 0.2, point(1.0, 0.0), 4.0).distance,
        4.0
    );
    for (point, progress) in [(point(-10.0, 0.0), 0.0), (point(100.0, 200.0), 1.0)] {
        close(
            view.project_point_on_edge(&store, edge, point)
                .unwrap()
                .progress,
            progress,
        );
    }
    assert!(
        view.project_point_on_edge(&store, edge, point(f32::NAN, 0.0))
            .is_none()
    );
    assert!(
        view.project_point_on_edge(&store, EdgeId::from_u64(999), point(0.0, 0.0))
            .is_none()
    );
}

#[test]
fn edge_bendable_model_override_reaches_policy() {
    let mut graph: Graph = Graph::new();
    let source = graph.add_node(card(1, 0.0, 0.0));
    let target = graph.add_node(card(2, 200.0, 0.0));
    let edge = graph.add_edge(Edge::between_nodes(source, target).with_bendable(Some(false)));
    let store = GraphStore::new(graph);
    let facts = store.node(source).unwrap();
    assert!(!facts.container_collapsed);
    let facts = store.edge(edge).unwrap();
    assert_eq!(facts.bendable, Some(false));
    assert!(!GraphPolicy::default().edge_bendable(&facts));
}
