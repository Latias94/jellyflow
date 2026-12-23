use super::*;
use jellyflow::{
    CanvasRect, CustomPointerPhase, DerivedEdgeRoute, GraphSource, InputPreset, PanInertia,
    ViewDelta, ViewInsets, ViewRect,
};

#[test]
fn safe_zoom_accumulates_and_resets_midflight() {
    let ctx = egui::Context::default();
    let mut store = GraphStore::default();
    let mut canvas = FlowCanvasState::default();
    assert!(canvas.viewport_metrics().is_none());
    assert!(!canvas.set_zoom(2., None));
    canvas.set_safe_insets(ViewInsets::new(30., 60., 10., 110.));
    step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);

    let initial = canvas.viewport_metrics().unwrap();
    let center = initial.safe_view_rect().unwrap().center().unwrap();
    let anchor = initial.view_to_canvas(center).unwrap();
    let transition = Some(ViewportTransition::SPRING);
    for now in [0.016, 0.032, 0.048] {
        canvas.zoom_by(1.2, transition);
        step_canvas(&ctx, &mut canvas, &mut store, now, vec![]);
        let view = anchor.to_view_point(canvas.engine.viewport()).unwrap();
        assert!(view.distance_to(center) < 0.001);
    }
    assert!((canvas.engine.viewport_destination().zoom - 1.728).abs() < 0.000_01);
    assert!(canvas.engine.needs_tick());
    assert!(canvas.reset_zoom(transition));
    assert_eq!(canvas.engine.viewport_destination().zoom, 1.0);
    for frame in 4..=100 {
        step_canvas(
            &ctx,
            &mut canvas,
            &mut store,
            f64::from(frame) * 0.016,
            vec![],
        );
        if !canvas.engine.needs_tick() {
            break;
        }
    }
    assert!(!canvas.engine.needs_tick());
    assert_eq!(canvas.engine.viewport().zoom, 1.0);
    assert!(
        canvas
            .engine
            .viewport()
            .pan
            .distance_to(initial.viewport.pan)
            < 0.001
    );

    assert!(canvas.set_zoom(2., None));
    let before = canvas.engine.viewport();
    canvas.pan_by(ViewDelta::new(24., -14.), None);
    assert_eq!(
        canvas.engine.viewport().pan,
        before.pan + CanvasPoint::new(12., -7.)
    );
    assert!(!canvas.can_navigate_back());
}

#[test]
fn coordinates_round_trip_in_an_offset_canvas() {
    let ctx = egui::Context::default();
    let mut store = GraphStore::default();
    let mut canvas = FlowCanvasState::default();
    let origin = pos2(40., 60.);
    let bounds = Rect::from_min_size(origin, vec2(420., 320.));
    run_frame(&ctx, raw_frame(0., vec![]), |ui| {
        let mut pane = ui.new_child(egui::UiBuilder::new().max_rect(bounds));
        let response = canvas.show(
            &mut pane,
            &mut store,
            &mut FlowCanvasCallbacks::new(&mut card),
        );
        assert_eq!(response.response.rect.min, origin);
    });
    canvas.navigate_to(
        ViewportTransform::new(CanvasPoint::new(20., -10.), 2.).unwrap(),
        None,
    );
    let world = CanvasPoint::new(40., 35.);
    let local = ViewPoint::new(120., 50.);
    let screen = origin + vec2(120., 50.);
    assert_eq!(canvas.canvas_to_screen(world), Some(screen));
    assert_eq!(canvas.screen_to_canvas(screen), Some(world));
    assert_eq!(canvas.view_to_screen(local), Some(screen));
    assert_eq!(canvas.screen_to_view(screen), Some(local));
    let world_rect = CanvasRect::new(world, CanvasSize::new(12., 8.));
    let view_rect = ViewRect::new(local, ViewSize::new(24., 16.));
    let expected = Rect::from_min_size(screen, vec2(24., 16.));
    assert_eq!(canvas.canvas_rect_to_screen(world_rect), Some(expected));
    assert_eq!(canvas.view_rect_to_screen(view_rect), Some(expected));
    assert!(
        canvas
            .view_to_screen(ViewPoint::new(f32::NAN, 0.))
            .is_none()
    );
    assert!(canvas.screen_to_canvas(pos2(f32::INFINITY, 0.)).is_none());
}

#[test]
fn in_place_settings_keep_the_camera_spring() {
    let ctx = egui::Context::default();
    let mut store = GraphStore::default();
    let mut canvas = FlowCanvasState::default();
    step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
    canvas.set_zoom(1.8, Some(ViewportTransition::SPRING));
    step_canvas(&ctx, &mut canvas, &mut store, 0.02, vec![]);
    let before = canvas.engine.viewport();
    let target = canvas.engine.viewport_destination();

    canvas = canvas
        .with_preset(InputPreset::Mouse)
        .with_context_menu(true);
    assert!(canvas.engine.profile().bindings.context_menu);
    canvas = canvas.with_input_preset(InputPreset::Trackpad);
    assert!(canvas.set_input_preset(InputPreset::Auto));
    let mut bindings = canvas.engine.profile().bindings;
    bindings.space_left_pan = false;
    assert!(canvas.set_input_bindings(bindings));
    assert!(canvas.set_context_menu_enabled(true));
    assert!(canvas.set_grid_snap(Some(CanvasSize::new(20., 20.))));
    assert!(canvas.set_alignment_snap(Some(4.)));
    let show_bends = !canvas.engine.profile().scene.show_bend_handles;
    assert!(canvas.set_show_bend_handles(show_bends));
    assert!(canvas.set_resize_handle_style(jellyflow::ResizeHandleStyle::EightHandles));
    assert!(canvas.set_connect_trigger_mode(jellyflow::ConnectTriggerMode::ClickEmitOrDrag));
    assert!(canvas.set_layout_coordinate_policy(jellyflow::LayoutCoordinatePolicy::ProjectedView));
    assert!(
        canvas.set_offscreen_indicator_click_policy(
            jellyflow::OffscreenIndicatorClickPolicy::EmitEvent,
        )
    );
    canvas.set_safe_insets(ViewInsets::all(25.));

    assert!(canvas.is_camera_active());
    assert!(canvas.engine.needs_tick());
    assert_eq!(canvas.engine.viewport(), before);
    assert_eq!(canvas.engine.viewport_destination(), target);
    assert_eq!(
        canvas.viewport_metrics().unwrap().safe_insets,
        ViewInsets::all(25.)
    );
    step_canvas(&ctx, &mut canvas, &mut store, 0.04, vec![]);
    assert_ne!(canvas.engine.viewport(), before);
}

#[test]
fn inset_change_starts_auto_pan_during_the_existing_native_drag() {
    let ctx = egui::Context::default();
    let repaint = count_repaints(&ctx);
    let (mut store, node, _) = labeled_graph();
    let mut canvas = FlowCanvasState::default();
    step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
    let start = pos2(80., 150.);
    let drag = pos2(150., 150.);
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.1,
        vec![Event::PointerMoved(start), button(start, true)],
    );
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.2,
        vec![Event::PointerMoved(drag)],
    );
    assert!(
        canvas
            .engine
            .presentation(&store)
            .dragging_nodes
            .contains(&node)
    );
    assert!(!canvas.engine.needs_tick());

    let requests = repaint.load(Ordering::Relaxed);
    canvas.set_safe_insets(ViewInsets::new(0., 0., 0., 140.));
    assert!(canvas.engine.captured_button().is_some());
    assert!(canvas.engine.needs_tick());
    assert_eq!(repaint.load(Ordering::Relaxed), requests + 1);
    let before = canvas.engine.viewport();
    step_canvas(&ctx, &mut canvas, &mut store, 0.22, vec![]);
    assert!(canvas.engine.viewport().pan.x > before.pan.x);
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.23,
        vec![button(drag, false)],
    );
    assert!(canvas.engine.captured_button().is_none());
}

#[test]
fn goto_bookmark_reports_a_deleted_focus_root_without_moving() {
    let ctx = egui::Context::default();
    let (mut store, node, _) = labeled_graph();
    let mut canvas = FlowCanvasState::default();
    step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
    assert!(canvas.set_focus_root(&store, Some(node)));
    canvas.save_bookmark("focused");
    assert!(canvas.set_focus_root(&store, None));
    assert!(canvas.goto_bookmark(&store, "focused", None));
    assert!(!canvas.goto_bookmark(&store, "focused", None));
    step_canvas(&ctx, &mut canvas, &mut store, 0.1, vec![]);
    canvas.pan_by(ViewDelta::new(40., 12.), None);
    step_canvas(&ctx, &mut canvas, &mut store, 0.2, vec![]);
    let before = canvas.engine.viewport();

    store.delete([node], []);
    assert!(!canvas.goto_bookmark(&store, "focused", Some(ViewportTransition::SPRING)));
    assert_eq!(canvas.engine.viewport_destination(), before);
    assert!(!canvas.engine.needs_tick());
    let result = step_canvas(&ctx, &mut canvas, &mut store, 0.3, vec![]);
    assert!(viewport_changes(&result).is_empty());
    assert!(canvas.engine.view().focus_root().is_none());
}

#[test]
fn state_wrappers_update_layout_and_view_projection() {
    let ctx = egui::Context::default();
    let mut graph = Graph::new();
    let root =
        graph.add_node(Node::new("root", CanvasPoint::new(40., 60.), ()).with_collapsed(true));
    let container = graph.add_node(
        Node::new("frame", CanvasPoint::new(260., 80.), ())
            .with_is_container(true)
            .with_fixed_size(CanvasSize::new(250., 220.)),
    );
    let member = graph.add_node(
        Node::new("member", CanvasPoint::new(300., 140.), ())
            .with_branch_parent(root, 0)
            .with_container(container),
    );
    let edge = graph.add_edge(Edge::between_nodes(root, member).with_route(EdgeRoute::polyline()));
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default();
    step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
    assert!(!canvas.engine.view().is_node_effectively_visible(member));
    assert!(canvas.set_view_collapsed_with_animation(&store, root, Some(false), false));
    assert!(!canvas.is_layout_animating());
    canvas.spawn_layout_from(&store, root, [member]);
    assert!(canvas.is_layout_animating());

    assert!(canvas.set_view_container_collapsed_with_animation(
        &store,
        container,
        Some(true),
        false
    ));
    assert!(!canvas.is_layout_animating());
    assert!(!canvas.engine.view().is_node_effectively_visible(member));
    let folded = step_canvas(&ctx, &mut canvas, &mut store, 0.1, vec![]);
    assert!(folded.events.contains(&CanvasEvent::ContainerFoldChanged {
        node: container,
        collapsed: true
    }));
    assert!(canvas.toggle_view_container_collapsed(&store, container, true));
    assert!(canvas.is_layout_animating());
    canvas.reduce_motion = true;
    let expanded = step_canvas(&ctx, &mut canvas, &mut store, 0.2, vec![]);
    assert!(
        expanded
            .events
            .contains(&CanvasEvent::ContainerFoldChanged {
                node: container,
                collapsed: false
            })
    );
    assert!(!canvas.is_layout_animating());

    let route =
        DerivedEdgeRoute::new(edge, vec![CanvasPoint::new(210., 240.)]).with_border_radius(12.);
    assert!(canvas.set_derived_edge_routes(&store, [route]));
    assert!(canvas.engine.has_active_derived_route(edge));
    assert!(canvas.clear_derived_edge_routes(&store));
    assert!(!canvas.engine.has_active_derived_route(edge));
    assert!(canvas.set_view_hidden_nodes(&store, [member]));
    assert!(!canvas.engine.view().is_node_effectively_visible(member));
    assert!(canvas.clear_view_hidden_nodes(&store));
    assert!(canvas.engine.view().is_node_effectively_visible(member));
}

#[test]
fn layout_snapshots_animate_only_in_their_source_document() {
    let ctx = egui::Context::default();
    let (mut store, node, _) = labeled_graph();
    let mut canvas = FlowCanvasState::default();
    step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
    let positions = canvas.capture_layout_snapshot(&store);
    let rects = canvas.capture_layout_rect_snapshot(&store);
    assert_eq!(positions.document_key(), Some(store.document_key()));
    assert_eq!(rects.document_key(), Some(store.document_key()));
    store
        .move_nodes([(node, CanvasPoint::new(170., 90.))])
        .unwrap();
    assert!(canvas.animate_layout_from(&positions, &store));
    assert!(canvas.animate_layout_from_rect_snapshot(&rects, &store));
    step_canvas(&ctx, &mut canvas, &mut store, 0.01, vec![]);
    assert!(canvas.engine.needs_tick());

    store.reload_graph(store.graph().clone()).unwrap();
    assert!(!canvas.animate_layout_from(&positions, &store));
    assert!(!canvas.animate_layout_from_rect_snapshot(&rects, &store));
    step_canvas(&ctx, &mut canvas, &mut store, 0.02, vec![]);
    assert!(!canvas.engine.needs_tick());
}

#[test]
fn extra_content_bounds_fit_an_empty_document_and_clear_on_switch() {
    let ctx = egui::Context::default();
    let mut store = GraphStore::default();
    let mut canvas = FlowCanvasState::default();
    let extra = CanvasRect::new(CanvasPoint::new(1200., 700.), CanvasSize::new(250., 120.));
    assert!(canvas.set_extra_content_bounds(Some(extra)));
    step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
    assert_eq!(canvas.extra_content_bounds(), Some(extra));
    assert!(canvas.is_content_offscreen(&store));
    assert!(canvas.fit_view(&store, 20., None));
    assert!(
        canvas
            .viewport_metrics()
            .unwrap()
            .safe_canvas_rect()
            .unwrap()
            .contains_rect(extra)
    );
    step_canvas(&ctx, &mut canvas, &mut GraphStore::default(), 0.1, vec![]);
    assert_eq!(canvas.extra_content_bounds(), None);
}

#[test]
fn custom_tool_space_pans_and_delivers_strokes_in_canvas_space() {
    let ctx = egui::Context::default();
    let mut store = GraphStore::default();
    let mut canvas = FlowCanvasState::default().with_tool_mode(ToolMode::Custom);
    let initial = step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
    initial.response.request_focus();
    let start = pos2(200., 160.);
    let end = pos2(270., 210.);
    let before = canvas.engine.viewport();
    for (time, events) in [
        (
            0.1,
            vec![
                key(Key::Space, Modifiers::NONE, true),
                Event::PointerMoved(start),
                button(start, true),
            ],
        ),
        (0.2, vec![Event::PointerMoved(end)]),
        (
            0.3,
            vec![button(end, false), key(Key::Space, Modifiers::NONE, false)],
        ),
    ] {
        let result = step_canvas(&ctx, &mut canvas, &mut store, time, events);
        assert_eq!(result.custom_pointer_events().count(), 0);
    }
    assert_ne!(canvas.engine.viewport(), before);

    for (time, pos, event, phase) in [
        (0.4, start, button(start, true), CustomPointerPhase::Down),
        (0.5, end, Event::PointerMoved(end), CustomPointerPhase::Move),
        (0.6, end, button(end, false), CustomPointerPhase::Up),
    ] {
        let result = step_canvas(&ctx, &mut canvas, &mut store, time, vec![event]);
        let events = result.custom_pointer_events().collect::<Vec<_>>();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].phase, phase);
        assert_eq!(events[0].document, store.document_key());
        assert_eq!(events[0].canvas_pos, canvas.screen_to_canvas(pos).unwrap());
    }
    assert!(canvas.engine.captured_button().is_none());
}

#[derive(Debug, Clone, Copy)]
enum StrokeCancellation {
    Tool,
    Profile,
    ExternalEditor,
    Reload,
    HostSync,
    PaletteInside,
    PaletteOutside,
    Escape,
}

#[test]
fn custom_tool_delivers_one_cancel_bound_to_the_stroke_document() {
    use StrokeCancellation::*;
    for cause in [
        Tool,
        Profile,
        ExternalEditor,
        Reload,
        HostSync,
        PaletteInside,
        PaletteOutside,
        Escape,
    ] {
        let ctx = egui::Context::default();
        let mut store = GraphStore::default();
        let mut canvas = FlowCanvasState::default().with_tool_mode(ToolMode::Custom);
        let document = store.document_key();
        step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
        let start = pos2(200., 160.);
        let end = pos2(230., 185.);
        let down = step_canvas(
            &ctx,
            &mut canvas,
            &mut store,
            0.1,
            vec![Event::PointerMoved(start), button(start, true)],
        );
        assert_eq!(
            down.custom_pointer_events().next().unwrap().phase,
            CustomPointerPhase::Down
        );
        let moved = step_canvas(
            &ctx,
            &mut canvas,
            &mut store,
            0.2,
            vec![Event::PointerMoved(end)],
        );
        let last = moved.custom_pointer_events().next().unwrap();
        assert_eq!(last.phase, CustomPointerPhase::Move);
        let mut events = vec![];
        let mut release_pos = end;
        match cause {
            Tool => canvas.set_tool_mode(ToolMode::Select),
            Profile => canvas.reset_profile_preserving_view(CanvasProfile::mindmap()),
            ExternalEditor => canvas.set_external_text_editing(true),
            Reload => store.reload_graph(store.graph().clone()).unwrap(),
            HostSync => {
                store = GraphStore::default();
                assert!(!canvas.has_visible_nodes(&store));
            }
            PaletteInside | PaletteOutside => {
                canvas.begin_external_drag(ExternalDragPayload::new("item", "Item"));
                if matches!(cause, PaletteOutside) {
                    release_pos = pos2(-15., 180.);
                    events.push(Event::PointerMoved(release_pos));
                }
            }
            Escape => events.push(key(Key::Escape, Modifiers::NONE, true)),
        }
        let result = step_canvas(&ctx, &mut canvas, &mut store, 0.3, events);
        let canceled = result.custom_pointer_events().collect::<Vec<_>>();
        assert_eq!(canceled.len(), 1, "{cause:?}");
        assert_eq!(canceled[0].phase, CustomPointerPhase::Cancel, "{cause:?}");
        assert_eq!(canceled[0].document, document, "{cause:?}");
        assert_eq!(canceled[0].canvas_pos, last.canvas_pos, "{cause:?}");
        assert!(canvas.engine.captured_button().is_none(), "{cause:?}");
        assert!(ctx.dragged_id().is_none(), "{cause:?}");
        let expected_payload = matches!(cause, PaletteInside).then_some("item");
        assert_eq!(
            canvas
                .engine
                .presentation(&store)
                .external_payload_id
                .as_deref(),
            expected_payload
        );
        let release = step_canvas(
            &ctx,
            &mut canvas,
            &mut store,
            0.4,
            vec![button(release_pos, false)],
        );
        assert_eq!(release.custom_pointer_events().count(), 0, "{cause:?}");
    }
}

#[test]
fn external_editing_and_ime_leave_keyboard_events_for_the_editor() {
    for external in [false, true] {
        let ctx = egui::Context::default();
        let mut store = store_with_graph_clipboard();
        let node = *store.graph().nodes.keys().next().unwrap();
        let position = CanvasPoint::new(90., 80.);
        store.move_nodes([(node, position)]).unwrap();
        let mut canvas = FlowCanvasState::default();
        let initial = step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
        initial.response.request_focus();
        canvas.select_node(&store, Some(node));
        step_canvas(&ctx, &mut canvas, &mut store, 0.1, vec![]);

        let mut events = vec![];
        if external {
            canvas.set_external_text_editing(true);
            assert!(canvas.is_external_text_editing());
            assert!(canvas.is_text_editing());
        } else {
            events.push(Event::Ime(egui::ImeEvent::Preedit {
                text: "ka".into(),
                active_range_chars: None,
            }));
        }
        let paste = Event::Paste("editor text".into());
        let shortcuts = [
            key(Key::Delete, Modifiers::NONE, true),
            key(Key::Backspace, Modifiers::NONE, true),
            key(Key::Escape, Modifiers::NONE, true),
            key(Key::Z, Modifiers::COMMAND, true),
            Event::Copy,
            Event::Cut,
            key(Key::V, Modifiers::COMMAND, true),
            paste.clone(),
            key(Key::V, Modifiers::COMMAND, false),
        ];
        events.extend(shortcuts.iter().cloned());
        events.extend([Event::PointerMoved(pos2(240., 220.)), Event::Zoom(1.15)]);
        run_frame(&ctx, raw_frame(0.2, events), |ui| {
            let result = canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut card));
            assert!(result.response.has_focus());
            assert!(!result.changed);
            assert!(result.paste_request.is_none());
            assert!(!result.events.contains(&CanvasEvent::ClipboardCopied));
            assert!(ui.input(|input| shortcuts.iter().all(|event| input.events.contains(event))));
        });
        assert_eq!(store.graph().nodes.len(), 1);
        assert_eq!(store.node(node).unwrap().pos, position);
        assert!(canvas.engine.view().selection().nodes.contains(&node));
        assert!(canvas.engine.viewport().zoom > 1.0);

        if external {
            canvas.set_external_text_editing(false);
            assert!(!canvas.is_text_editing());
        } else {
            step_canvas(
                &ctx,
                &mut canvas,
                &mut store,
                0.3,
                vec![Event::Ime(egui::ImeEvent::Commit("か".into()))],
            );
        }
        initial.response.request_focus();
        let resumed = step_canvas(&ctx, &mut canvas, &mut store, 0.4, vec![paste]);
        assert_eq!(
            resumed.paste_request.unwrap().text.as_deref(),
            Some("editor text")
        );
    }
}

#[test]
fn a_paste_started_before_external_editing_cannot_resume_after_it() {
    let ctx = egui::Context::default();
    let mut store = store_with_graph_clipboard();
    let mut canvas = FlowCanvasState::default();
    let initial = step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
    initial.response.request_focus();
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.1,
        vec![key(Key::V, Modifiers::COMMAND, true)],
    );
    canvas.set_external_text_editing(true);
    step_canvas(&ctx, &mut canvas, &mut store, 0.2, vec![]);
    canvas.set_external_text_editing(false);
    let release = step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.3,
        vec![key(Key::V, Modifiers::COMMAND, false)],
    );
    assert!(!release.changed && release.paste_request.is_none());
    let late = step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.4,
        vec![Event::Paste("expired".into())],
    );
    assert!(!late.changed && late.paste_request.is_none());
    assert_eq!(store.graph().nodes.len(), 1);
}

#[test]
fn keyboard_camera_transition_starts_without_advancing_the_idle_interval() {
    let ctx = egui::Context::default();
    let repaint = count_repaints(&ctx);
    let mut store = GraphStore::default();
    let mut canvas = FlowCanvasState::default();
    let initial = step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
    initial.response.request_focus();
    let before = canvas.engine.viewport();
    let requests = repaint.load(Ordering::Relaxed);
    let start = step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        8.,
        vec![key(Key::Plus, Modifiers::COMMAND, true)],
    );
    assert!(start.response.has_focus());
    assert!(viewport_changes(&start).is_empty());
    assert_eq!(canvas.engine.viewport(), before);
    assert!((canvas.engine.viewport_destination().zoom - 1.2).abs() < 0.000_01);
    assert!(canvas.engine.needs_tick());
    assert!(repaint.load(Ordering::Relaxed) > requests);
    let next = step_canvas(&ctx, &mut canvas, &mut store, 8.016, vec![]);
    assert_eq!(viewport_changes(&next), [canvas.engine.viewport()]);
    assert!(canvas.engine.viewport().zoom > before.zoom);
    assert!(canvas.engine.viewport().zoom < canvas.engine.viewport_destination().zoom);
}

#[test]
fn inertia_begins_on_the_repaint_after_a_native_pan_release() {
    let ctx = egui::Context::default();
    let mut store = GraphStore::default();
    let mut canvas = FlowCanvasState::new(CanvasProfile::default().with_fluid_camera());
    assert_eq!(
        canvas.engine.profile().motion.pan_inertia,
        Some(PanInertia::crisp())
    );
    let middle = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Middle,
        pressed,
        modifiers: Modifiers::NONE,
    };
    let start = pos2(180., 220.);
    let end = pos2(246., 220.);
    step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        1.,
        vec![Event::PointerMoved(start), middle(start, true)],
    );
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        1.024,
        vec![Event::PointerMoved(pos2(218., 220.))],
    );
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        1.048,
        vec![Event::PointerMoved(end)],
    );
    let before = canvas.engine.viewport();
    let released = step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        1.064,
        vec![middle(end, false)],
    );
    assert!(viewport_changes(&released).is_empty());
    assert_eq!(canvas.engine.viewport(), before);
    assert!(canvas.engine.needs_tick());
    step_canvas(&ctx, &mut canvas, &mut store, 1.08, vec![]);
    assert!(canvas.engine.viewport().pan.x > before.pan.x);
}
