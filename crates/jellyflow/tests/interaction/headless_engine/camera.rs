use jellyflow::{
    CanvasEngine, CanvasInput, CanvasPoint, CanvasProfile, CanvasRect, CanvasSize, CanvasView,
    Graph, GraphStore, InputContext, LogicalKey, ModifiersState, Node, NodeId, PinchSample,
    PointerButton, PointerCaptureEffect, PointerSample, SelectionMode, ViewDelta, ViewPoint,
    ViewRect, ViewSize, ViewportConstraints, ViewportTransform, ViewportTransition, WheelSample,
};

use super::support::{VIEWPORT, frame, key, scene_graph};

#[test]
fn minimap_round_trip_and_frozen_drag_use_the_same_projection() {
    use jellyflow::{InteractionPresentation, MiniMapProjection, build_minimap_scene};

    let (store, group, start, _, _, _) = scene_graph();
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    let size = ViewSize::new(800.0, 600.0);
    let panel = ViewRect::new(ViewPoint::new(500.0, 400.0), ViewSize::new(200.0, 130.0));
    let mut presentation = InteractionPresentation::default();
    presentation.dragging_nodes.insert(start);
    presentation.drag_delta = CanvasPoint::new(40.0, 30.0);
    let world = MiniMapProjection::world_bounds(&store, &view, &presentation, size).unwrap();
    let projection = MiniMapProjection::build(world, panel, 10.0).unwrap();
    let scene = build_minimap_scene(
        &store,
        &view,
        &presentation,
        size,
        projection,
        jellyflow::MiniMapOptions::with_edges(true),
    );
    assert_eq!(scene.containers[0].node, group);
    assert_eq!(scene.nodes.len(), 2);
    assert_eq!(
        scene.edges[0].0,
        projection.canvas_to_minimap(CanvasPoint::new(130.0, 120.0))
    );
    let target = CanvasPoint::new(620.0, 380.0);
    let cursor = projection.canvas_to_minimap(target);
    assert!(target.distance_to(projection.minimap_to_canvas(cursor)) < 1e-3);
    let pan = projection.viewport_pan_for_center(target, view.viewport(), size);
    assert_eq!(pan, CanvasPoint::new(-220.0, -80.0));
    view.set_viewport(ViewportTransform::new(pan, view.viewport().zoom).unwrap());
    assert_eq!(
        view.viewport().screen_point_for_canvas(target),
        Some(ViewPoint::new(400.0, 300.0)),
    );
    let moved = build_minimap_scene(
        &store,
        &view,
        &presentation,
        size,
        projection,
        jellyflow::MiniMapOptions::with_edges(false),
    );
    assert_ne!(moved.viewport_rect, scene.viewport_rect);
    assert_eq!(moved.nodes, scene.nodes);
    assert!(moved.edges.is_empty());
    assert!(target.distance_to(projection.minimap_to_canvas(cursor)) < 1e-3);
}

#[test]
fn malformed_nodes_do_not_hide_valid_content_bounds_or_minimap() {
    use jellyflow::{InteractionPresentation, MiniMapProjection, build_minimap_scene};

    let mut graph = Graph::<(), (), ()>::new();
    let ids = [
        (CanvasPoint::new(f32::NAN, 0.0), CanvasSize::new(80.0, 80.0)),
        (
            CanvasPoint::new(-900.0, 800.0),
            CanvasSize::new(-10.0, 20.0),
        ),
        (CanvasPoint::new(20.0, 40.0), CanvasSize::new(60.0, 100.0)),
        (CanvasPoint::new(300.0, 200.0), CanvasSize::new(0.0, 0.0)),
    ];
    let ids = std::array::from_fn::<_, 4, _>(|index| {
        let (pos, size) = ids[index];
        let mut node = Node::new("external", pos, ()).with_fixed_size(size);
        node.id = NodeId::from_u128(index as u128 + 1);
        graph.add_node(node)
    });
    let mut view = CanvasView::new();
    view.sync_graph(&graph);
    view.selection_mut().nodes.extend(ids);
    let expected = CanvasRect::new(CanvasPoint::new(20.0, 40.0), CanvasSize::new(280.0, 160.0));
    assert_eq!(view.bounds_for_nodes(&graph, &ids), Some(expected));
    assert_eq!(view.content_bounds(&graph, false), Some(expected));
    assert_eq!(view.content_bounds(&graph, true), Some(expected));
    assert_eq!(view.bounds_for_nodes(&graph, &ids[..2]), None);

    let size = ViewSize::new(100.0, 100.0);
    let presentation = InteractionPresentation::default();
    let visible = CanvasRect::new(CanvasPoint::default(), CanvasSize::new(100.0, 100.0));
    let world = MiniMapProjection::world_bounds(&graph, &view, &presentation, size).unwrap();
    assert_eq!(Some(world), expected.union(visible).unwrap().expand(60.0));
    let panel = ViewRect::new(ViewPoint::new(1.0, 2.0), ViewSize::new(160.0, 110.0));
    let projection = MiniMapProjection::build(world, panel, 8.0).unwrap();
    let scene = build_minimap_scene(
        &graph,
        &view,
        &presentation,
        size,
        projection,
        jellyflow::MiniMapOptions::with_edges(false),
    );
    assert_eq!(
        scene.nodes.iter().map(|item| item.node).collect::<Vec<_>>(),
        ids[2..]
    );
}

#[test]
fn minimap_world_projection_stays_inside_tiny_panels() {
    use jellyflow::MiniMapProjection;

    let world = CanvasRect::new(CanvasPoint::default(), CanvasSize::new(100.0, 100.0));
    for size in [ViewSize::new(4.0, 7.0), ViewSize::new(1.0, 3.0)] {
        let origin = ViewPoint::new(20.0, 30.0);
        let panel = ViewRect::new(origin, size);
        let projection = MiniMapProjection::build(world, panel, 8.0).unwrap();
        let projected = projection.canvas_rect_to_minimap(world);
        assert!(projected.origin.x >= origin.x && projected.origin.y >= origin.y);
        assert!(projected.origin.x + projected.size.width <= origin.x + size.width);
        assert!(projected.origin.y + projected.size.height <= origin.y + size.height);

        // Invalid or extreme zoom / non-finite center falls back cleanly to finite pan.
        let zero_vp = ViewportTransform {
            pan: CanvasPoint::new(12.0, -8.0),
            zoom: 0.0,
        };
        assert_eq!(
            projection.viewport_pan_for_center(CanvasPoint::new(50.0, 50.0), zero_vp, size),
            zero_vp.pan
        );
        let huge_vp = ViewportTransform::new(CanvasPoint::new(1.0, 2.0), f32::MAX * 0.75).unwrap();
        let huge_pan = projection.viewport_pan_for_center(
            CanvasPoint::new(50.0, 50.0),
            huge_vp,
            ViewSize::new(800.0, 600.0),
        );
        assert!(huge_pan.is_finite());
        assert!((huge_pan.x + 50.0).abs() < 1e-3);
        assert!((huge_pan.y + 50.0).abs() < 1e-3);
    }

    // Negative finite `min_resize_handle_extent_px` clamps to 0.0 (matching sibling options).
    let (store, _, node, _, _, _) = scene_graph();
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    view.selection_mut()
        .select_node(node, SelectionMode::Replace);
    let pres = jellyflow::InteractionPresentation::default();
    let plan = view.build_render_layout_plan(&store, &pres, &store.policy(), {
        let mut __cfg = jellyflow::RenderLayoutOptions::default();
        __cfg.viewport_size = ViewSize::new(800.0, 600.0);
        __cfg.min_resize_handle_extent_px = -10.0;
        __cfg
    });
    assert_eq!(plan.resize_handles.len(), 8);
}

#[test]
fn viewport_animator_interpolates_log_zoom_and_straight_canvas_center() {
    use jellyflow::{ViewportAnimator, ViewportTransition, constrain_viewport};

    let mut animator = ViewportAnimator::default();
    let size = ViewSize::new(800.0, 600.0);
    let screen_center = ViewPoint::new(400.0, 300.0);
    let from = ViewportTransform::default();
    let target = ViewportTransform::new(CanvasPoint::new(-500.0, -250.0), 4.0).unwrap();
    let transition = ViewportTransition::millis(1000);
    let unconstrained = ViewportConstraints::unconstrained();
    assert_eq!(
        animator.start(from, target, transition, unconstrained),
        Some(from)
    );
    let start_center = from.canvas_point_at_screen(screen_center).unwrap();
    let end_center = target.canvas_point_at_screen(screen_center).unwrap();
    let mut last = from;
    for step in 1..=4 {
        let next = animator.advance(0.25, size, unconstrained).unwrap();
        let eased = 1.0 - (1.0_f32 - step as f32 / 4.0).powi(3);
        assert!((next.zoom - 4.0_f32.powf(eased)).abs() < 1e-5);
        assert!(next.zoom >= last.zoom);
        let center = next.canvas_point_at_screen(screen_center).unwrap();
        assert!(
            (center.x - (start_center.x + (end_center.x - start_center.x) * eased)).abs() < 1e-3
        );
        assert!(
            (center.y - (start_center.y + (end_center.y - start_center.y) * eased)).abs() < 1e-3
        );
        last = next;
    }
    assert_eq!(last, target);
    assert!(!animator.is_active());
    assert_eq!(animator.advance(0.25, size, unconstrained), None);

    let constraints = ViewportConstraints::with_translate_extent(
        size,
        CanvasRect::new(
            CanvasPoint::new(-300.0, -250.0),
            CanvasSize::new(1600.0, 1200.0),
        ),
    );
    let outside = ViewportTransform::new(CanvasPoint::new(2900.0, -3100.0), 0.5).unwrap();
    animator
        .start(from, outside, transition, constraints)
        .unwrap();
    for _ in 0..8 {
        let frame = animator.advance(0.125, size, constraints).unwrap();
        assert_eq!(Some(frame), constrain_viewport(frame, constraints));
        last = frame;
    }
    assert_eq!(Some(last), constrain_viewport(outside, constraints));
    assert!(!animator.is_active());
}

#[test]
fn engine_camera_snaps_or_interrupts_without_scheduling_idle_ticks() {
    let (mut store, _, _, _, _, _) = scene_graph();
    let mut engine = CanvasEngine::new(CanvasProfile::workflow());
    frame(&mut engine, &store);
    let point = ViewPoint::new(700.0, 350.0);
    let from = engine.viewport();
    let target = ViewportTransform::new(CanvasPoint::new(-200.0, -100.0), 2.0).unwrap();
    let ctx = InputContext::default();
    let mods = ModifiersState::default();
    for duration_secs in [0.0, -1.0, f32::NAN, f32::INFINITY] {
        engine.set_viewport(from);
        let mut transition = ViewportTransition::INSTANT;
        transition.duration_secs = duration_secs;
        let effects = engine.animate_viewport_to(target, transition);
        assert_eq!(engine.viewport(), target);
        assert!(!effects.needs_tick);
    }
    assert!(
        !engine
            .animate_viewport_to(target, ViewportTransition::FAST)
            .needs_tick
    );
    for interrupt in 0..6 {
        engine.set_viewport(from);
        assert!(
            engine
                .animate_viewport_to(target, ViewportTransition::FAST)
                .needs_tick
        );
        let first = engine.dispatch(&mut store, CanvasInput::Tick { dt_secs: 0.04 }, ctx);
        assert!(first.needs_tick && first.redraw);
        assert!(engine.viewport().zoom > from.zoom && engine.viewport().zoom < target.zoom);
        let stop = match interrupt {
            0 => engine.dispatch(
                &mut store,
                CanvasInput::Wheel(WheelSample::new(
                    point,
                    ViewDelta::new(0.0, 20.0),
                    mods,
                    VIEWPORT,
                )),
                ctx,
            ),
            1 => engine.dispatch(
                &mut store,
                CanvasInput::Pinch(PinchSample::new(point, 1.1, VIEWPORT)),
                ctx,
            ),
            2 => engine.dispatch(
                &mut store,
                CanvasInput::PointerDown(PointerSample::new(
                    point,
                    PointerButton::Middle,
                    mods,
                    VIEWPORT,
                    0.0,
                    1,
                )),
                ctx,
            ),
            3 => {
                let node = CanvasPoint::new(80.0, 75.0);
                let point = engine.viewport().screen_point_for_canvas(node).unwrap();
                engine.dispatch(
                    &mut store,
                    CanvasInput::PointerDown(PointerSample::new(
                        point,
                        PointerButton::Left,
                        mods,
                        VIEWPORT,
                        0.0,
                        1,
                    )),
                    ctx,
                )
            }
            4 => engine.set_viewport(target),
            _ => key(&mut engine, &mut store, LogicalKey::Escape),
        };
        assert!(!stop.needs_tick);
        let idle = engine.dispatch(&mut store, CanvasInput::Tick { dt_secs: 1.0 }, ctx);
        assert!(!idle.needs_tick && !idle.redraw);
        engine.dispatch(&mut store, CanvasInput::PointerCancel, ctx);
    }
    engine.set_viewport(from);
    engine.animate_viewport_to(target, ViewportTransition::FAST);
    for _ in 0..3 {
        assert!(
            engine
                .dispatch(&mut store, CanvasInput::Tick { dt_secs: 0.05 }, ctx)
                .needs_tick
        );
    }
    let final_step = engine.dispatch(&mut store, CanvasInput::Tick { dt_secs: 0.05 }, ctx);
    assert_eq!(engine.viewport(), target);
    assert!(!final_step.needs_tick);
}

#[test]
fn native_cancel_preserves_camera_motion_and_releases_only_owned_capture() {
    let (mut store, _, _, _, _, _) = scene_graph();
    let mut profile = CanvasProfile::shader_graph();
    profile.bindings.context_menu = true;
    let mut engine = CanvasEngine::new(profile);
    let target = ViewportTransform::new(CanvasPoint::new(-200.0, -100.0), 2.0).unwrap();
    let ctx = InputContext::default();
    let point = PointerSample::new(
        ViewPoint::new(700.0, 350.0),
        PointerButton::Right,
        ModifiersState::default(),
        VIEWPORT,
        0.0,
        1,
    );
    assert!(key(&mut engine, &mut store, LogicalKey::Space).consumed);
    engine.dispatch(&mut store, CanvasInput::PointerDown(point), ctx);
    engine.animate_viewport_to(target, ViewportTransition::FAST);
    let canceled = engine.dispatch(&mut store, CanvasInput::PointerCancel, ctx);
    assert!(canceled.needs_tick);
    assert_eq!(canceled.capture, PointerCaptureEffect::Release);
    assert_eq!(engine.captured_button(), None);
    assert!(!engine.presentation(&store).has_active_gesture());
    for _ in 0..3 {
        assert!(
            engine
                .dispatch(&mut store, CanvasInput::Tick { dt_secs: 0.05 }, ctx)
                .needs_tick
        );
    }
    let finished = engine.dispatch(&mut store, CanvasInput::Tick { dt_secs: 0.05 }, ctx);
    assert!(!finished.needs_tick);
    assert_eq!(engine.viewport(), target);

    let from = ViewportTransform::default();
    engine.set_viewport(from);
    engine.animate_viewport_to(target, ViewportTransition::FAST);
    let escaped = key(&mut engine, &mut store, LogicalKey::Escape);
    assert_eq!(escaped.capture, PointerCaptureEffect::NoChange);
    assert!(!escaped.needs_tick);
    assert_eq!(engine.viewport(), from);
}

#[test]
fn camera_ignores_empty_or_invalid_scroll_input_and_clamps_large_wheel_deltas() {
    use jellyflow::{InputBindings, InputPreset};

    let mut store = GraphStore::<(), (), ()>::default();
    let target = ViewportTransform::new(CanvasPoint::new(-200.0, -100.0), 2.0).unwrap();
    let point = ViewPoint::new(500.0, 350.0);
    let invalid_pos = ViewPoint::new(f32::NAN, 350.0);
    let mods = ModifiersState::default();
    let ctx = InputContext::default();
    for (preset, delta, pos) in [
        (InputPreset::Mouse, ViewDelta::default(), point),
        (InputPreset::Mouse, ViewDelta::new(20.0, 0.0), point),
        (InputPreset::Mouse, ViewDelta::new(0.0, 20.0), invalid_pos),
        (
            InputPreset::Trackpad,
            ViewDelta::new(0.0, 20.0),
            invalid_pos,
        ),
        (InputPreset::Trackpad, ViewDelta::default(), point),
    ] {
        let mut profile = CanvasProfile::workflow();
        profile.bindings = InputBindings::for_preset(preset);
        let mut engine = CanvasEngine::new(profile);
        engine.sync(&store);
        let start = engine.viewport();
        engine.animate_viewport_to(target, ViewportTransition::FAST);
        let effects = engine.dispatch(
            &mut store,
            CanvasInput::Wheel(WheelSample::new(pos, delta, mods, VIEWPORT)),
            ctx,
        );
        assert!(
            effects.needs_tick && !effects.redraw,
            "{preset:?} {delta:?} {pos:?}"
        );
        assert_eq!(engine.viewport(), start);
    }
    let mut profile = CanvasProfile::shader_graph();
    profile.bindings = InputBindings::for_preset(InputPreset::Mouse);
    profile.motion.wheel_zoom_smoothing = None;
    let mut engine = CanvasEngine::new(profile);
    engine.sync(&store);
    engine.animate_viewport_to(target, ViewportTransition::FAST);
    for (scale, pos) in [(1.0, point), (1.1, invalid_pos)] {
        let effects = engine.dispatch(
            &mut store,
            CanvasInput::Pinch(PinchSample::new(pos, scale, VIEWPORT)),
            ctx,
        );
        assert!(effects.needs_tick && !effects.redraw);
    }
    let range = profile.camera.zoom_range;
    for (delta, zoom) in [(f32::MAX, range.max()), (-f32::MAX, range.min())] {
        let effects = engine.dispatch(
            &mut store,
            CanvasInput::Wheel(WheelSample::new(
                point,
                ViewDelta::new(0.0, delta),
                mods,
                VIEWPORT,
            )),
            ctx,
        );
        assert!(effects.redraw && !effects.needs_tick);
        assert_eq!(engine.viewport().zoom, zoom);
    }
}

#[test]
fn canvas_profile_keeps_bindings_and_connection_triggers_independent() {
    use jellyflow::{ConnectTriggerMode, InputBindings, InputPreset};

    let mut profile = CanvasProfile::shader_graph();
    assert_eq!(
        profile.connection.port_trigger,
        ConnectTriggerMode::DragOnly
    );
    profile.bindings = InputBindings::for_preset(InputPreset::Mouse);
    let mut engine = CanvasEngine::new(profile);
    assert_eq!(
        engine.profile().connection.port_trigger,
        ConnectTriggerMode::DragOnly
    );
    profile.connection.port_trigger = ConnectTriggerMode::ClickOrDrag;
    engine.set_profile(profile);
    assert_eq!(
        engine.profile().bindings,
        InputBindings::for_preset(InputPreset::Mouse)
    );
    assert_eq!(
        engine.profile().connection.port_trigger,
        ConnectTriggerMode::ClickOrDrag
    );
}
