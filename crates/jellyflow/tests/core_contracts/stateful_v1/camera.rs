use jellyflow::{
    CanvasEngine, CanvasEvent, CanvasInput, CanvasPoint, CanvasProfile, CanvasSize, CanvasView,
    Edge, EdgeRoute, Graph, GraphChange, GraphStore, InteractionPresentation, LogicalKey,
    ModifiersState, Node, NodeLod, PointerButton, PointerSample, RenderLayoutOptions, ToolMode,
    ViewPoint, ViewRect, ViewSize, ViewState, ViewportHistory, ViewportTransform,
    ViewportTransition,
};

use super::support::{
    VIEWPORT, card, drag_move, frame, input_context, json_roundtrip, key, press, release,
    select_nodes, start_drag, tick,
};

#[test]
fn screen_chrome_anchors_use_visible_geometry_and_hide_during_gestures() {
    let mut graph = Graph::new();
    let a = graph.add_node(card(1, 100.0, 100.0));
    let b = graph.add_node(card(2, 380.0, 100.0));
    let offscreen = graph.add_node(card(3, 1040.0, 100.0));
    let child = graph.add_node(card(4, 100.0, 180.0).with_branch_parent(a, 0));
    let edge = graph.add_edge(Edge::between_nodes(a, b).with_route(EdgeRoute::Straight));
    let proxy_edge = graph.add_edge(Edge::between_nodes(child, b));
    let mut store: GraphStore = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    select_nodes(&mut engine, &store, [a, b, offscreen]);
    let midpoint = ViewPoint::new(280.0, 120.0);
    drag_move(&mut engine, &mut store, midpoint);
    let idle = frame(&mut engine, &store, VIEWPORT);
    assert_eq!(
        idle.selection_screen_bounds,
        Some(ViewRect::new(
            ViewPoint::new(100.0, 100.0),
            ViewSize::new(360.0, 40.0),
        ))
    );
    assert_eq!(idle.hovered_edge_midpoint, Some((edge, midpoint)));
    assert!(idle.edge_labels().is_empty());

    start_drag(&mut engine, &mut store, ViewPoint::new(140.0, 120.0));
    drag_move(&mut engine, &mut store, ViewPoint::new(200.0, 120.0));
    let drag = frame(&mut engine, &store, VIEWPORT);
    assert!(drag.presentation.dragging_nodes.contains(&a));
    assert_eq!(drag.selection_screen_bounds, None);
    assert_eq!(drag.hovered_edge_midpoint, None);

    let mut presentation = drag.presentation;
    presentation.hovered_edge = Some(edge);
    let synthetic_hover = engine.view().clone().build_render_layout_plan(
        &store,
        &presentation,
        &store.policy(),
        RenderLayoutOptions::default().with_viewport_size(VIEWPORT),
    );
    assert_eq!(synthetic_hover.hovered_edge_midpoint, None);

    engine.dispatch(&mut store, CanvasInput::PointerCancel, input_context());
    engine.dispatch(&mut store, CanvasInput::PointerLeave, input_context());
    engine.set_tool_mode(ToolMode::Hand);
    let down = press(&mut engine, &mut store, midpoint);
    assert!(down.redraw && !down.needs_tick);
    let pan = frame(&mut engine, &store, VIEWPORT);
    assert_eq!(pan.selection_screen_bounds, None);
    assert_eq!(pan.hovered_edge_midpoint, None);

    let up = release(&mut engine, &mut store, midpoint);
    assert!(up.redraw && !up.needs_tick);
    let stationary = frame(&mut engine, &store, VIEWPORT);
    assert_eq!(
        stationary.selection_screen_bounds,
        idle.selection_screen_bounds
    );
    assert!(engine.toggle_view_collapsed(&store, a));
    let mut view = engine.view().clone();
    let mut presentation = InteractionPresentation::default();
    presentation.hovered_edge = Some(proxy_edge);
    let proxy = view.build_render_layout_plan(
        &store,
        &presentation,
        &store.policy(),
        RenderLayoutOptions::default().with_viewport_size(VIEWPORT),
    );
    assert!(proxy.visible_edges.contains(&proxy_edge));
    assert_eq!(proxy.hovered_edge_midpoint, None);
}

#[test]
fn viewport_history_deduplicates_valid_stops_and_bounds_backtracking() {
    let first = ViewportTransform::default();
    let second = ViewportTransform::new(CanvasPoint::new(60.0, 20.0), 1.5).unwrap();
    let third = ViewportTransform::new(CanvasPoint::new(100.0, -20.0), 2.0).unwrap();
    let mut history = ViewportHistory::default();
    assert!(!history.can_go_back() && !history.can_go_forward());
    history.push(first);
    history.push(ViewportTransform::new(CanvasPoint::new(0.000_001, 0.0), 1.0).unwrap());
    history.push(ViewportTransform {
        pan: CanvasPoint::default(),
        zoom: f32::NAN,
    });
    history.push(second);
    assert_eq!(history.go_back(third), Some(second));
    assert_eq!(history.go_back(second), Some(first));
    assert!(!history.can_go_back() && history.can_go_forward());
    assert_eq!(history.go_forward(first), Some(second));
    assert_eq!(history.go_forward(second), Some(third));
    assert!(!history.can_go_forward());
    assert_eq!(history.go_back(third), Some(second));
    history.push(second);
    assert!(!history.can_go_forward());
    history.clear();
    for x in 1..=40 {
        history.push(ViewportTransform::new(CanvasPoint::new(x as f32, 0.0), 1.0).unwrap());
    }
    let mut current = first;
    for x in (9..=40).rev() {
        current = history.go_back(current).unwrap();
        assert_eq!(current.pan.x, x as f32);
    }
    assert_eq!(history.go_back(current), None);
}

#[test]
fn camera_history_navigation_uses_the_destination_of_in_flight_motion() {
    let mut engine = CanvasEngine::default();
    let mut store = GraphStore::<(), (), ()>::new(Graph::new());
    engine.sync(&store);
    let first = engine.viewport();
    let second = ViewportTransform::new(CanvasPoint::new(180.0, 120.0), 2.0).unwrap();
    assert!(!engine.navigate_to(first, None).redraw);
    assert!(!engine.can_navigate_back());
    assert!(
        engine
            .navigate_to(second, Some(ViewportTransition::FAST))
            .needs_tick
    );
    assert_eq!(engine.viewport(), first);
    assert_eq!(engine.viewport_destination(), second);
    let alt = ModifiersState::new(false, true, false, false, false);
    let back = key(&mut engine, &mut store, LogicalKey::ArrowLeft, alt);
    assert!(!back.needs_tick);
    assert_eq!(engine.viewport(), first);
    assert!(engine.can_navigate_forward());
    let forward = key(&mut engine, &mut store, LogicalKey::ArrowRight, alt);
    assert!(forward.needs_tick);
    let settled = tick(&mut engine, &mut store, 1.0);
    assert!(!settled.needs_tick);
    assert_eq!(engine.viewport(), second);
}

#[test]
fn bookmarks_round_trip_with_the_view_and_default_in_older_states() {
    let mut graph = Graph::<(), (), ()>::new();
    let root = graph.add_node(card(1, 20.0, 30.0));
    let mut view = CanvasView::new();
    view.sync_graph(&graph);
    view.save_bookmark("overview");
    assert!(view.set_focus_root(&graph, Some(root)));
    view.set_viewport(ViewportTransform::new(CanvasPoint::new(120.0, 70.0), 1.75).unwrap());
    view.save_bookmark("detail");
    view.save_bookmark("detail");
    assert_eq!(view.bookmarks().len(), 2);
    let bookmark = view.bookmark("detail").unwrap();
    assert_eq!(bookmark.focus_root, Some(root));
    assert_eq!(bookmark.viewport, view.viewport());
    assert_eq!(json_roundtrip(bookmark), *bookmark);

    let state = view.save_state();
    let mut restored = CanvasView::new();
    restored.restore_state(json_roundtrip(&state), &graph);
    assert_eq!(restored.save_state(), state);
    assert!(restored.remove_bookmark("detail"));
    assert!(!restored.remove_bookmark("detail"));
    let mut legacy = serde_json::to_value(state).unwrap();
    legacy.as_object_mut().unwrap().remove("bookmarks");
    assert!(
        serde_json::from_value::<ViewState>(legacy)
            .unwrap()
            .bookmarks
            .is_empty()
    );
}

#[test]
fn viewport_motion_layout_animation_settled_and_lod_signals() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(
        Node::new("a", CanvasPoint::new(100.0, 100.0), ())
            .with_fixed_size(CanvasSize::new(160.0, 90.0)),
    );
    let mut store = GraphStore::new(graph);
    let mut profile = CanvasProfile::default();
    profile.motion.pan_inertia = None;
    profile.scene.compact_zoom = Some(0.55);
    profile.scene.overview_zoom = Some(0.28);
    let mut engine = CanvasEngine::new(profile);
    let mount = engine.begin_frame(&store, VIEWPORT);
    let _ = engine.finish_frame(&store, mount, []);

    // Resting state: idle camera, idle layout animation, Full LOD.
    assert!(!engine.is_viewport_moving());
    assert!(!engine.is_layout_animating());
    assert_eq!(engine.lod(), NodeLod::Full);
    let idle_pres = engine.presentation(&store);
    assert!(!idle_pres.is_viewport_moving);
    assert!(!idle_pres.is_layout_animating);

    // Middle-button pan sets is_viewport_moving until release.
    let mid_down = PointerSample::new(
        ViewPoint::new(500.0, 320.0),
        PointerButton::Middle,
        ModifiersState::default(),
        VIEWPORT,
        0.1,
        0,
    );
    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(mid_down),
        input_context(),
    );
    assert!(engine.is_viewport_moving());
    assert!(engine.presentation(&store).is_viewport_moving);

    let mid_move = PointerSample::new(
        ViewPoint::new(580.0, 350.0),
        PointerButton::Middle,
        ModifiersState::default(),
        VIEWPORT,
        0.12,
        0,
    );
    engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(mid_move),
        input_context(),
    );
    assert!(engine.is_viewport_moving());

    engine.dispatch(
        &mut store,
        CanvasInput::PointerUp(mid_move),
        input_context(),
    );
    assert!(!engine.is_viewport_moving());
    assert!(!engine.presentation(&store).is_viewport_moving);

    // Smooth camera animation reports is_viewport_moving until completion, and lod() tracks zoom.
    let target = ViewportTransform::new(CanvasPoint::default(), 0.45).unwrap();
    let _ = engine.animate_viewport_to(target, ViewportTransition::FAST);
    assert!(engine.is_viewport_moving());
    assert!(engine.presentation(&store).is_viewport_moving);
    for _ in 0..32 {
        if !engine.needs_tick() {
            break;
        }
        engine.dispatch(
            &mut store,
            CanvasInput::Tick { dt_secs: 0.03 },
            input_context(),
        );
    }
    assert!(!engine.is_viewport_moving());
    assert_eq!(engine.lod(), NodeLod::Compact);

    let _ = engine.set_viewport(ViewportTransform::new(CanvasPoint::default(), 0.2).unwrap());
    assert_eq!(engine.lod(), NodeLod::Overview);

    // Layout animation reports is_layout_animating and emits LayoutAnimationSettled exactly once.
    let before = engine.capture_layout_snapshot(&store);
    let _ = engine.command(
        &mut store,
        vec![GraphChange::MoveNodes(vec![(
            a,
            CanvasPoint::new(360.0, 220.0),
        )])],
    );
    engine.sync(&store);
    assert!(engine.animate_layout_from(&before, &store));
    assert!(engine.is_layout_animating());
    assert!(engine.presentation(&store).is_layout_animating);

    let mut settled_count = 0usize;
    for _ in 0..48 {
        if !engine.needs_tick() {
            break;
        }
        let effects = engine.dispatch(
            &mut store,
            CanvasInput::Tick { dt_secs: 0.025 },
            input_context(),
        );
        settled_count += effects
            .events
            .iter()
            .filter(|event| matches!(event, CanvasEvent::LayoutAnimationSettled))
            .count();
    }
    assert_eq!(settled_count, 1);
    assert!(!engine.is_layout_animating());
    assert!(!engine.presentation(&store).is_layout_animating);
    assert!(!engine.needs_tick());

    // Extra idle tick must not re-emit LayoutAnimationSettled.
    let idle_tick = engine.dispatch(
        &mut store,
        CanvasInput::Tick { dt_secs: 0.025 },
        input_context(),
    );
    assert!(
        !idle_tick
            .events
            .iter()
            .any(|event| matches!(event, CanvasEvent::LayoutAnimationSettled))
    );
}
