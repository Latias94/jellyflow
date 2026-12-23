use jellyflow::{
    CanvasEngine, CanvasInput, CanvasPoint, CanvasRect, CanvasSize, CanvasView, EdgeEndpoint,
    GraphStore, HandlePosition, HierarchicalSpatialIndex, MeasuredPort, MeasurementKind, Node,
    NodeMeasurement, NodeSizing, PortMeasurement, ViewPoint, ViewSize,
};

use super::support::{VIEWPORT, frame, pointer, scene_graph, select_edge};

#[test]
fn spatial_index_covers_extreme_finite_canvas_rectangles() {
    let mut index = HierarchicalSpatialIndex::default();
    let extreme = CanvasPoint::new(f32::MAX, -f32::MAX);
    let point_bounds = CanvasRect::new(extreme, CanvasSize::default());
    let wide_bounds = CanvasRect::new(
        CanvasPoint::new(-f32::MAX, 0.0),
        CanvasSize::new(f32::MAX, f32::MAX),
    );
    index.upsert(1, point_bounds);
    index.upsert(2, wide_bounds);

    assert!(index.contains(1));
    assert!(index.query_rect(point_bounds).contains(&1));
    assert!(index.contains(2));
    let far_corner = CanvasRect::new(CanvasPoint::new(0.0, f32::MAX), CanvasSize::default());
    assert!(index.query_rect(far_corner).contains(&2));
}

#[test]
fn scene_picking_follows_all_five_paint_layers() {
    use jellyflow::CanvasHitTarget;

    let (store, group, start, end, to, edge) = scene_graph();
    let mut graph = store.graph().clone();
    let foreground = graph.add_node(
        Node::new("cover", CanvasPoint::new(210.0, 65.0), ())
            .with_fixed_size(CanvasSize::new(50.0, 50.0)),
    );
    let mut store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    let bounds = view.node_rect(&store, end).unwrap();
    view.set_node_geometry(
        &store,
        end,
        bounds,
        Some(&[MeasuredPort {
            id: to,
            rect_in_node: CanvasRect::new(
                CanvasPoint::new(12.0, 28.0),
                CanvasSize::new(12.0, 24.0),
            ),
            side: HandlePosition::Left,
        }]),
        MeasurementKind::Canonical,
    );
    let inside_handle = ViewPoint::new(422.0, 85.0);
    assert_eq!(view.pick_port(&store, inside_handle, 1.0, |_| true), None);
    assert_eq!(
        view.pick_layer(&store, inside_handle, 1.0, 8.0),
        CanvasHitTarget::ForegroundNode(end),
    );
    view.set_min_measured_port_hit_size(Some(0.0));
    for (point, expected) in [
        (inside_handle, CanvasHitTarget::Port(to)),
        (
            ViewPoint::new(220.0, 90.0),
            CanvasHitTarget::ForegroundNode(foreground),
        ),
        (ViewPoint::new(300.0, 90.0), CanvasHitTarget::Edge(edge)),
        (
            ViewPoint::new(70.0, 180.0),
            CanvasHitTarget::BackdropNode(group),
        ),
        (ViewPoint::new(700.0, 200.0), CanvasHitTarget::Background),
    ] {
        assert_eq!(view.pick_layer(&store, point, 1.0, 8.0), expected);
    }
    assert_eq!(
        view.pick_layer_with_port_filter(&store, ViewPoint::new(422.0, 85.0), 1.0, 8.0, |_| false),
        CanvasHitTarget::ForegroundNode(end),
    );
    assert_eq!(
        view.pick_node(&store, ViewPoint::new(70.0, 90.0)),
        Some(start)
    );
    let mut engine = CanvasEngine::default();
    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove,
        (220.0, 90.0),
    );
    assert_eq!(engine.presentation(&store).hovered_edge, None);
    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove,
        (300.0, 90.0),
    );
    assert_eq!(engine.presentation(&store).hovered_edge, Some(edge));
}

#[test]
fn idle_hover_refreshes_dirty_routes_and_reuses_the_cache() {
    let (mut store, _, _, end, to, edge) = scene_graph();
    let mut engine = CanvasEngine::default();
    frame(&mut engine, &store);
    let old_target = engine.view().edge_route(edge).unwrap().endpoints.target;
    let mount = engine.begin_frame(&store, VIEWPORT);
    engine.finish_frame(
        &store,
        mount,
        [NodeMeasurement::new(
            end,
            CanvasSize::new(120.0, 80.0),
            PortMeasurement::Measured(vec![MeasuredPort {
                id: to,
                rect_in_node: CanvasRect::new(
                    CanvasPoint::new(0.0, 62.0),
                    CanvasSize::new(12.0, 12.0),
                ),
                side: HandlePosition::Left,
            }]),
        )],
    );
    let target = engine.view().port_anchor(&store, to).unwrap();
    assert_ne!(target, old_target);
    for pos in [(730.0, 450.0), (735.0, 450.0)] {
        pointer(&mut engine, &mut store, CanvasInput::PointerMove, pos);
        assert_eq!(
            engine.view().edge_route(edge).unwrap().endpoints.target,
            target
        );
    }
}

#[test]
fn deleted_hover_targets_are_absent_from_presentation() {
    let (mut store, _, _, _, port, edge) = scene_graph();
    let mut engine = CanvasEngine::default();
    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove,
        (300.0, 90.0),
    );
    assert_eq!(engine.presentation(&store).hovered_edge, Some(edge));
    store.disconnect(edge).unwrap();
    engine.sync(&store);
    assert_eq!(engine.presentation(&store).hovered_edge, None);
    assert!(store.undo());
    engine.sync(&store);
    assert_eq!(engine.presentation(&store).hovered_edge, None);
    let pos = engine.view().port_anchor(&store, port).unwrap().point;
    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove,
        (pos.x, pos.y),
    );
    assert_eq!(engine.presentation(&store).hovered_port, Some(port));
    store.remove_port(port).unwrap();
    engine.sync(&store);
    assert_eq!(engine.presentation(&store).hovered_port, None);
    assert!(store.undo());
    engine.sync(&store);
    assert_eq!(engine.presentation(&store).hovered_port, None);
}

#[test]
fn layout_plan_mounts_measure_only_and_projects_drag_resize_and_knobs() {
    use jellyflow::{InteractionPresentation, NodeLayer, NodeResizePreview, RenderLayoutOptions};

    let (store, group, start, end, _, edge) = scene_graph();
    let mut graph = store.graph().clone();
    let far = graph.add_node(Node::new("auto", CanvasPoint::new(3000.0, 0.0), ()));
    graph.add_node(
        Node::new("explicit", CanvasPoint::new(3600.0, 0.0), ())
            .with_fixed_size(CanvasSize::new(120.0, 80.0)),
    );
    let store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    view.selection_mut().nodes.insert(start);
    view.selection_mut().edges.insert(edge);
    let options = {
        let mut __cfg = RenderLayoutOptions::default();
        __cfg.viewport_size = ViewSize::new(800.0, 600.0);
        __cfg.include_unmeasured_offscreen = true;
        __cfg
    };
    let mut presentation = InteractionPresentation::default();
    let plan = view.build_render_layout_plan(&store, &presentation, &store.policy(), options);
    assert_eq!(plan.backdrop_nodes[0].id, group);
    assert_eq!(plan.foreground_nodes.len(), 2);
    assert_eq!(
        (
            plan.measure_only_nodes[0].layer,
            plan.measure_only_nodes[0].id
        ),
        (NodeLayer::MeasureOnly, far)
    );
    assert_eq!(plan.measure_only_nodes.len(), 1);
    assert_eq!(plan.resize_handles.len(), 4);
    assert_eq!(plan.edge_labels[0].edge, edge);
    assert!(plan.edge_labels[0].has_bend_handle);
    assert_eq!(
        plan.reconnect_knobs[0].screen_pos,
        ViewPoint::new(154.0, 90.0)
    );
    assert_eq!(
        plan.reconnect_knobs[1].screen_pos,
        ViewPoint::new(386.0, 90.0)
    );

    presentation.dragging_nodes.insert(start);
    presentation.drag_delta = CanvasPoint::new(20.0, 25.0);
    let pos = CanvasPoint::new(410.0, 60.0);
    let size = CanvasSize::new(160.0, 100.0);
    presentation.resizing_node = Some(NodeResizePreview::new(
        end,
        CanvasRect::new(pos, size),
        pos,
        NodeSizing::fixed_size(size),
    ));
    let moved = view.build_render_layout_plan(&store, &presentation, &store.policy(), {
        let mut __cfg = RenderLayoutOptions::default();
        __cfg.min_resize_handle_extent_px = 110.0;
        __cfg
    });
    let dragging = moved
        .foreground_nodes
        .iter()
        .find(|item| item.id == start)
        .unwrap();
    assert_eq!(dragging.pos, CanvasPoint::new(60.0, 75.0));
    assert_eq!(dragging.canonical_pos, CanvasPoint::new(40.0, 50.0));
    let resized = moved
        .foreground_nodes
        .iter()
        .find(|item| item.id == end)
        .unwrap();
    assert_eq!(resized.canonical_pos, pos);
    assert_eq!(resized.known_size, size);
    assert_eq!(resized.explicit_size, Some(size));
    assert!(moved.resize_handles.is_empty());

    let overview = view.build_render_layout_plan(&store, &presentation, &store.policy(), {
        let mut __cfg = RenderLayoutOptions::default();
        __cfg.include_unmeasured_offscreen = false;
        __cfg.overview_zoom_threshold = Some(1.1);
        __cfg
    });
    assert!(overview.overview_mode);
    assert!(overview.resize_handles.is_empty());
    assert!(overview.measure_only_nodes.is_empty());
}

#[test]
fn paint_plan_uses_post_measurement_cached_paths_and_hides_reconnects() {
    use jellyflow::{EdgePathRef, InteractionPresentation};

    let (mut store, _, start, end, target, edge) = scene_graph();
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    let size = ViewSize::new(800.0, 600.0);
    let mut presentation = InteractionPresentation::default();
    view.refresh_routes(&store);
    let old_label = view.edge_route(edge).unwrap().path.label.point;
    view.set_node_geometry(
        &store,
        end,
        view.node_rect(&store, end).unwrap(),
        Some(&[MeasuredPort {
            id: target,
            rect_in_node: CanvasRect::new(
                CanvasPoint::new(12.0, 28.0),
                CanvasSize::new(12.0, 24.0),
            ),
            side: HandlePosition::Left,
        }]),
        MeasurementKind::Canonical,
    );
    let plan = view.build_edge_paint_plan(&store, size, &presentation);
    let item = &plan.resting_edges[0];
    assert_eq!(item.path, EdgePathRef::Cached(edge));
    assert_eq!(item.target_marker_backoff_px, 13.5);
    let path = plan.path(item, &view).unwrap();
    assert!(std::ptr::eq(
        path.commands,
        view.edge_route(edge).unwrap().path.commands.as_slice()
    ));
    assert_ne!(path.label.point, old_label);
    assert!(plan.elevated_edges.is_empty());

    presentation.hovered_edge = Some(edge);
    presentation.dragging_nodes.insert(start);
    presentation.drag_delta = CanvasPoint::new(10.0, 30.0);
    let elevated = view.build_edge_paint_plan(&store, size, &presentation);
    assert!(elevated.resting_edges.is_empty());
    assert!(elevated.elevated_edges[0].hovered);
    assert_eq!(elevated.elevated_edges[0].target_marker_backoff_px, 13.5);
    assert!(matches!(
        elevated.elevated_edges[0].path,
        EdgePathRef::Dynamic(_)
    ));

    let mut engine = CanvasEngine::default();
    select_edge(&mut engine, &store, edge);
    let plan = frame(&mut engine, &store);
    let knob = plan
        .reconnect_knobs()
        .iter()
        .find(|item| item.endpoint == EdgeEndpoint::Source)
        .unwrap()
        .screen_pos;
    pointer(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown,
        (knob.x, knob.y),
    );
    let hidden = frame(&mut engine, &store);
    assert_eq!(
        hidden
            .presentation
            .connection_preview
            .as_ref()
            .unwrap()
            .from
            .anchor
            .port_id(),
        Some(target)
    );
    assert!(
        hidden.edge_plan.resting_edges.is_empty() && hidden.edge_plan.elevated_edges.is_empty()
    );
}
