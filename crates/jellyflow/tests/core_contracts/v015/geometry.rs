use super::*;

#[test]
fn engine_minimap_click_and_drag_center_the_effective_safe_rectangle() {
    let mut graph: Graph = Graph::new();
    graph.add_node(card(1, 500.0, 400.0));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    let insets = ViewInsets::new(80.0, 20.0, 40.0, 160.0);
    engine.set_safe_insets(insets);
    let mount = engine.begin_frame(&store, SIZE);
    let frame = engine.finish_frame(&store, mount, []);
    let projection = frame.minimap_projection.unwrap();
    let center = projection.panel_rect.center().unwrap();
    assert!(!engine.is_minimap_dragging());
    for (index, pos) in [center, ViewPoint::new(center.x - 12.0, center.y + 8.0)]
        .into_iter()
        .enumerate()
    {
        let sample = pointer(pos.x, pos.y, 1.0 + index as f64 * 0.1);
        let input = if index == 0 {
            CanvasInput::PointerDown(sample)
        } else {
            CanvasInput::PointerMove(sample)
        };
        engine.dispatch(&mut store, input, InputContext::default());
        assert!(engine.is_minimap_dragging());
        let target = projection.minimap_to_canvas(pos);
        let actual = target.to_view_point(engine.viewport()).unwrap();
        let expected = insets.inset_rect(SIZE).unwrap().center().unwrap();
        close(actual.x, expected.x);
        close(actual.y, expected.y);
    }
    let outside = pointer(100.0, 100.0, 1.2);
    send(&mut engine, &mut store, CanvasInput::PointerMove(outside));
    assert!(engine.is_minimap_dragging());
    send(&mut engine, &mut store, CanvasInput::PointerUp(outside));
    assert!(!engine.is_minimap_dragging());
}

#[test]
fn coordinate_helpers_are_symmetric_and_reject_invalid_geometry() {
    let transform = ViewportTransform::new(point(20.0, -10.0), 2.0).unwrap();
    let world = rect(10.0, 30.0, 100.0, 60.0);
    let screen = world.to_view_rect(transform).unwrap();
    assert_eq!(
        screen,
        ViewRect::new(ViewPoint::new(60.0, 40.0), ViewSize::new(200.0, 120.0))
    );
    assert_eq!(screen.to_canvas_rect(transform), Some(world));
    assert_eq!(world.origin.to_view_point(transform), Some(screen.origin));
    assert_eq!(world.size.to_view_size(transform.zoom), Some(screen.size));
    assert_eq!(screen.size.to_canvas_size(2.0), Some(world.size));
    assert_eq!(
        ViewDelta::new(16.0, -8.0).to_canvas_delta(2.0),
        Some(point(8.0, -4.0))
    );
    assert_eq!(
        (screen.left(), screen.top(), screen.right(), screen.bottom()),
        (60.0, 40.0, 260.0, 160.0)
    );
    let overlap = rect(100.0, 80.0, 50.0, 40.0);
    assert_eq!(
        world.intersection(overlap),
        Some(rect(100.0, 80.0, 10.0, 10.0))
    );
    assert_eq!(
        screen.intersect(overlap.to_view_rect(transform).unwrap()),
        world.intersection(overlap).unwrap().to_view_rect(transform)
    );
    assert_eq!(world.inset(10.0), Some(rect(20.0, 40.0, 80.0, 40.0)));
    assert_eq!(
        screen.shrink(20.0),
        world.inset(10.0).unwrap().to_view_rect(transform)
    );
    assert_eq!(
        world.clamp_point(point(-5.0, 200.0)),
        Some(point(10.0, 90.0))
    );
    assert!(world.intersection(rect(110.0, 30.0, 20.0, 20.0)).is_none());
    assert!(world.inset(30.0).is_none());
    assert!(screen.shrink(60.0).is_none());
    for invalid in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0, 0.0] {
        assert!(world.size.to_view_size(invalid).is_none());
        assert!(screen.size.to_canvas_size(invalid).is_none());
        assert!(ViewDelta::new(1.0, 2.0).to_canvas_delta(invalid).is_none());
    }
    assert!(world.inset(-1.0).is_none());
    assert!(world.clamp_point(point(f32::NAN, 0.0)).is_none());
    assert!(CanvasRect::default().to_view_rect(transform).is_none());
    assert!(
        rect(f32::MAX, 0.0, f32::MAX, 1.0)
            .to_view_rect(transform)
            .is_none()
    );
}

#[test]
fn viewport_metrics_have_strict_and_fallback_safe_areas() {
    let viewport = ViewportTransform::new(point(-50.0, 20.0), 2.0).unwrap();
    let metrics = ViewportMetrics::new(viewport, SIZE, ViewInsets::new(40.0, 200.0, 60.0, 100.0));
    let full = ViewRect::new(ViewPoint::default(), SIZE);
    let safe = ViewRect::new(ViewPoint::new(100.0, 40.0), ViewSize::new(500.0, 500.0));
    assert_eq!(metrics.full_view_rect(), Some(full));
    assert_eq!(metrics.safe_view_rect(), Some(safe));
    assert_eq!(metrics.effective_safe_view_rect(), Some(safe));
    assert_eq!(metrics.safe_canvas_rect(), safe.to_canvas_rect(viewport));
    assert_eq!(metrics.full_canvas_rect(), full.to_canvas_rect(viewport));
    let world = rect(12.0, 23.0, 120.0, 80.0);
    assert_eq!(
        metrics
            .canvas_to_view(world.origin)
            .and_then(|point| metrics.view_to_canvas(point)),
        Some(world.origin)
    );
    assert_eq!(
        metrics
            .canvas_rect_to_view(world)
            .and_then(|rect| metrics.view_rect_to_canvas(rect)),
        Some(world)
    );
    let exhausted = ViewportMetrics::new(viewport, SIZE, ViewInsets::all(500.0));
    assert_eq!(exhausted.safe_view_rect(), None);
    assert_eq!(exhausted.safe_canvas_rect(), None);
    assert_eq!(exhausted.effective_safe_view_rect(), Some(full));
    assert_eq!(
        ViewportMetrics::new(viewport, ViewSize::default(), ViewInsets::ZERO).full_view_rect(),
        None
    );
    let mut engine = CanvasEngine::default();
    engine.set_viewport(viewport);
    engine.set_safe_insets(metrics.safe_insets);
    assert_eq!(engine.viewport_metrics(SIZE), metrics);
}

#[test]
fn empty_graph_extra_bounds_support_fit_back_and_cache_invalidation() {
    let store = GraphStore::new(Graph::<(), (), ()>::new());
    let mut engine = CanvasEngine::default();
    engine.sync(&store);
    let ink = rect(5000.0, 3000.0, 200.0, 100.0);
    assert!(engine.set_extra_content_bounds(Some(ink)));
    assert!(!engine.set_extra_content_bounds(Some(ink)));
    for invalid in [
        CanvasRect::default(),
        rect(0.0, 0.0, -1.0, 1.0),
        rect(f32::NAN, 0.0, 1.0, 1.0),
    ] {
        assert!(!engine.set_extra_content_bounds(Some(invalid)));
        assert_eq!(engine.extra_content_bounds(), Some(ink));
    }
    assert_eq!(engine.content_bounds(&store), Some(ink));
    assert!(engine.is_content_offscreen(SIZE));
    assert!(engine.fit_view(&store, SIZE, 20.0, Some(ViewportTransition::INSTANT)));
    assert!(!engine.is_content_offscreen(SIZE));
    assert!(!engine.has_visible_nodes(SIZE));
    engine.set_viewport(ViewportTransform::default());
    assert!(engine.back_to_content(&store, SIZE, 20.0, Some(ViewportTransition::INSTANT)));
    assert!(!engine.is_content_offscreen(SIZE));
    assert!(!engine.has_visible_nodes(SIZE));
    let panel = ViewRect::new(ViewPoint::new(500.0, 0.0), ViewSize::new(300.0, 600.0));
    assert!(engine.fit_content_avoiding_panel(
        &store,
        SIZE,
        Some(panel),
        20.0,
        Some(ViewportTransition::INSTANT)
    ));
    let mut view = engine.view().clone();
    assert_eq!(view.ensure_content_bounds_cached(), Some(ink));
    assert!(view.set_extra_content_bounds(Some(rect(-100.0, -200.0, 50.0, 40.0))));
    assert_eq!(
        view.ensure_content_bounds_cached(),
        Some(rect(-100.0, -200.0, 50.0, 40.0))
    );
    engine.sync(&GraphStore::new(Graph::<(), (), ()>::new()));
    assert_eq!(engine.extra_content_bounds(), None);
}

#[test]
fn minimap_and_live_content_include_extra_bounds_and_safe_center() {
    let mut graph: Graph = Graph::new();
    let node = graph.add_node(card(1, 10.0, 20.0));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    engine.sync(&store);
    let ink = rect(-2000.0, -1000.0, 100.0, 50.0);
    engine.set_extra_content_bounds(Some(ink));
    let before = engine.capture_layout_snapshot(&store);
    store.move_nodes([(node, point(4000.0, 2000.0))]).unwrap();
    assert!(engine.animate_layout_from(&before, &store));
    assert_eq!(
        engine.content_bounds(&store),
        ink.union(rect(10.0, 20.0, 100.0, 60.0))
    );
    for presentation in [
        InteractionPresentation::default(),
        engine.presentation(&store),
    ] {
        let world =
            MiniMapProjection::world_bounds(&store, engine.view(), &presentation, SIZE).unwrap();
        assert!(world.contains_rect(ink));
    }
    let panel = ViewRect::new(ViewPoint::new(600.0, 400.0), ViewSize::new(180.0, 140.0));
    let projection =
        MiniMapProjection::build(rect(-2000.0, -1000.0, 6100.0, 3100.0), panel, 8.0).unwrap();
    let insets = ViewInsets::new(160.0, 40.0, 20.0, 80.0);
    let safe = insets.inset_rect(SIZE).unwrap();
    let center = point(1200.0, 500.0);
    let viewport = ViewportTransform::new(point(12.0, 34.0), 2.0).unwrap();
    let pan = projection.viewport_pan_for_center_in_rect(center, viewport, safe);
    assert_eq!(
        center.to_view_point(ViewportTransform::new(pan, viewport.zoom).unwrap()),
        safe.center()
    );
    let scene = build_minimap_scene(
        &store,
        engine.view(),
        &engine.presentation(&store),
        SIZE,
        projection,
        MiniMapOptions::default().with_safe_insets(insets),
    );
    let expected = safe.to_canvas_rect(engine.viewport()).unwrap();
    assert_eq!(
        scene.viewport_rect,
        projection.canvas_rect_to_minimap(expected)
    );
}
