use super::*;

fn custom_events(events: &[CanvasEvent]) -> Vec<CustomPointerEvent> {
    events
        .iter()
        .filter_map(|event| match event {
            CanvasEvent::CustomPointer(sample) => Some(*sample),
            _ => None,
        })
        .collect()
}

#[test]
fn custom_strokes_sample_both_spaces_and_bypass_canvas_click_tracking() {
    let mut graph: Graph = Graph::new();
    graph.add_node(card(1, 60.0, 40.0));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    engine.sync(&store);
    engine.set_viewport(ViewportTransform::new(point(20.0, 30.0), 2.0).unwrap());
    assert_eq!(
        engine.set_tool_mode(ToolMode::Custom).cursor,
        Some(CursorHint::Crosshair)
    );
    let doc = store.document_key();
    let revisions = store.revisions();
    for time in [1.0, 1.15] {
        let down = pointer(180.0, 180.0, time);
        let mut moved = pointer(184.0, 178.0, time + 0.01);
        moved.modifiers.shift = true;
        let up = pointer(180.0, 180.0, time + 0.02);
        for (input, sample, phase, capture) in [
            (
                CanvasInput::PointerDown(down),
                down,
                CustomPointerPhase::Down,
                PointerCaptureEffect::Capture(PointerButton::Left),
            ),
            (
                CanvasInput::PointerMove(moved),
                moved,
                CustomPointerPhase::Move,
                PointerCaptureEffect::NoChange,
            ),
            (
                CanvasInput::PointerUp(up),
                up,
                CustomPointerPhase::Up,
                PointerCaptureEffect::Release,
            ),
        ] {
            let effects = send(&mut engine, &mut store, input);
            assert!(effects.consumed);
            assert_eq!(effects.capture, capture);
            assert_eq!(effects.cursor, Some(CursorHint::Crosshair));
            assert_eq!(
                effects.events,
                [CanvasEvent::CustomPointer(CustomPointerEvent::new(
                    phase,
                    doc,
                    sample.view_pos,
                    point(
                        sample.view_pos.x / 2.0 - 20.0,
                        sample.view_pos.y / 2.0 - 30.0
                    ),
                    sample.modifiers,
                ))]
            );
        }
    }
    assert_eq!(store.revisions(), revisions);
    assert!(engine.view().selection().nodes.is_empty());
    assert!(!engine.has_active_gesture());
}

#[test]
fn custom_cancellation_delivers_one_terminal_on_every_takeover_path() {
    for abort in [
        "document",
        "reload",
        "tool",
        "profile",
        "reset",
        "external-editor",
        "node-editor",
        "focus",
        "blur",
        "pointer",
        "escape",
        "external-drag",
        "invalid-release",
    ] {
        let mut engine = CanvasEngine::default();
        let mut graph: Graph = Graph::new();
        let node = graph.add_node(card(1, 200.0, 250.0));
        let mut store = GraphStore::new(graph);
        engine.set_tool_mode(ToolMode::Custom);
        let doc = store.document_key();
        let down = pointer(70.0, 85.0, 1.0);
        let moved = pointer(80.0, 95.0, 1.05);
        let effects = send(&mut engine, &mut store, CanvasInput::PointerDown(down));
        assert_eq!(
            custom_events(&effects.events)[0].phase,
            CustomPointerPhase::Down
        );
        send(&mut engine, &mut store, CanvasInput::PointerMove(moved));
        let modifiers = ModifiersState::new(false, true, false, false, false);
        send(
            &mut engine,
            &mut store,
            CanvasInput::ModifiersChanged(modifiers),
        );
        let effects = match abort {
            "document" => {
                store = GraphStore::new(Graph::new());
                engine.sync(&store);
                engine.drain_pending_events()
            }
            "reload" => {
                store.replace_graph(store.graph().clone()).unwrap();
                assert_ne!(store.document_key(), doc);
                send(&mut engine, &mut store, CanvasInput::PointerUp(moved)).events
            }
            "tool" => engine.set_tool_mode(ToolMode::Hand).events,
            "profile" => {
                let mut profile = *engine.profile();
                profile.text = TextDragPolicy::SelectText;
                engine.set_profile(profile).events
            }
            "reset" => {
                engine.reset_profile_preserving_view(CanvasProfile::workflow());
                engine.drain_pending_events()
            }
            "external-editor" => engine.set_external_text_editing(true).events,
            "node-editor" => {
                engine.set_editing_node(Some(node));
                engine.set_editing_node(Some(node));
                assert_eq!(engine.editing_node(), Some(node));
                engine.drain_pending_events()
            }
            "focus" => send(&mut engine, &mut store, CanvasInput::FocusLost).events,
            "blur" => send(&mut engine, &mut store, CanvasInput::WindowBlur).events,
            "pointer" => send(&mut engine, &mut store, CanvasInput::PointerCancel).events,
            "escape" => {
                send(
                    &mut engine,
                    &mut store,
                    CanvasInput::Key(KeySample::new(LogicalKey::Escape, modifiers)),
                )
                .events
            }
            "external-drag" => {
                send(
                    &mut engine,
                    &mut store,
                    CanvasInput::ExternalDrag(ExternalDragInput::Enter {
                        sample: moved,
                        payload_id: "external".into(),
                    }),
                )
                .events
            }
            "invalid-release" => {
                send(
                    &mut engine,
                    &mut store,
                    CanvasInput::PointerUp(pointer(f32::NAN, 0.0, 1.1)),
                )
                .events
            }
            _ => unreachable!(),
        };
        assert_eq!(
            custom_events(&effects),
            [CustomPointerEvent::new(
                CustomPointerPhase::Cancel,
                doc,
                moved.view_pos,
                point(80.0, 95.0),
                modifiers,
            )],
            "{abort}"
        );
        assert!(engine.captured_button().is_none(), "{abort}");
        let release = send(&mut engine, &mut store, CanvasInput::PointerUp(moved));
        if matches!(abort, "document" | "reset" | "node-editor") {
            assert_eq!(release.capture, PointerCaptureEffect::Release, "{abort}");
        }
        assert!(custom_events(&release.events).is_empty(), "{abort}");
        let blur_again = send(&mut engine, &mut store, CanvasInput::WindowBlur);
        assert!(custom_events(&blur_again.events).is_empty(), "{abort}");
        assert!(engine.drain_pending_events().is_empty(), "{abort}");
    }
}

#[test]
fn native_press_owners_keep_custom_from_cancelling_an_active_camera_flight() {
    let mut graph: Graph = Graph::new();
    let node = graph.add_node(card(1, 100.0, 100.0));
    for surface in [
        "child",
        "occluder",
        "overlay",
        "registered-overlay",
        "editor",
    ] {
        let mut store = GraphStore::new(graph.clone());
        let mut engine = CanvasEngine::default();
        engine.set_tool_mode(ToolMode::Custom);
        frame(&mut engine, &store);
        let mut context = focused();
        let mut sample = pointer(140.0, 130.0, 1.0);
        let panel = screen_rect(120.0, 110.0, 40.0, 40.0);
        let overlay = OverlayId::new(3);
        match surface {
            "child" => context.over_interactive_child = true,
            "occluder" => {
                engine.set_occluders(&[panel]);
            }
            "overlay" => {
                context.minimap_rect = Some(panel);
                context.over_overlay = Some(overlay);
            }
            "registered-overlay" => {
                context.minimap_rect = Some(panel);
                engine.register_overlay(overlay, panel, None);
            }
            "editor" => {
                engine.set_editing_node(Some(node));
                sample.modifiers.shift = true;
            }
            _ => unreachable!(),
        }
        let target = ViewportTransform::new(point(-400.0, -200.0), 1.5).unwrap();
        engine.animate_viewport_to(target, ViewportTransition::seconds(0.5));
        let effects = engine.dispatch(&mut store, CanvasInput::PointerDown(sample), context);
        assert!(!effects.consumed, "{surface}");
        assert!(effects.needs_tick, "{surface}");
        assert_eq!(engine.viewport_destination(), target, "{surface}");
        assert!(custom_events(&effects.events).is_empty(), "{surface}");
        assert!(engine.captured_button().is_none(), "{surface}");
        if surface == "editor" {
            assert_eq!(engine.editing_node(), Some(node));
            assert_eq!(effects.cursor, Some(CursorHint::Text));
        } else if surface.contains("overlay") || surface == "occluder" {
            assert_ne!(effects.cursor, Some(CursorHint::Crosshair), "{surface}");
        }
    }
}

#[test]
fn custom_preserves_minimap_context_menu_and_both_pan_bindings() {
    let mut graph: Graph = Graph::new();
    graph.add_node(card(1, 500.0, 350.0));
    let mut store = GraphStore::new(graph);
    let mut profile = CanvasProfile::default();
    profile.bindings.pan_button = PanButtons::MiddleOrRight;
    profile.bindings.context_menu = true;
    let mut engine = CanvasEngine::new(profile);
    engine.set_tool_mode(ToolMode::Custom);
    let plan = frame(&mut engine, &store);
    let p = plan
        .minimap_projection
        .unwrap()
        .panel_rect
        .center()
        .unwrap();
    let sample = pointer(p.x, p.y, 1.0);
    let down = send(&mut engine, &mut store, CanvasInput::PointerDown(sample));
    assert_eq!(down.cursor, Some(CursorHint::Grabbing));
    assert!(custom_events(&down.events).is_empty());
    send(&mut engine, &mut store, CanvasInput::PointerUp(sample));
    let mut right = pointer(200.0, 250.0, 1.2);
    right.button = PointerButton::Right;
    send(&mut engine, &mut store, CanvasInput::PointerDown(right));
    let up = send(&mut engine, &mut store, CanvasInput::PointerUp(right));
    assert!(
        up.events
            .iter()
            .any(|event| matches!(event, CanvasEvent::ContextMenuRequested(_)))
    );

    for button in [
        PointerButton::Left,
        PointerButton::Middle,
        PointerButton::Right,
    ] {
        if button == PointerButton::Left {
            let effects = send(
                &mut engine,
                &mut store,
                CanvasInput::Key(KeySample::new(LogicalKey::Space, ModifiersState::default())),
            );
            assert_eq!(effects.cursor, Some(CursorHint::Grab));
        }
        let mut down = pointer(200.0, 250.0, 2.0);
        down.button = button;
        let initial = engine.viewport().pan;
        assert!(
            custom_events(&send(&mut engine, &mut store, CanvasInput::PointerDown(down)).events)
                .is_empty()
        );
        let mut moved = pointer(260.0, 290.0, 2.1);
        moved.button = button;
        let effects = send(&mut engine, &mut store, CanvasInput::PointerMove(moved));
        assert!(custom_events(&effects.events).is_empty());
        assert_ne!(engine.viewport().pan, initial);
        assert!(!engine.is_minimap_dragging());
        send(&mut engine, &mut store, CanvasInput::PointerUp(moved));
    }
}

#[test]
fn external_editor_yields_canvas_keys_and_paste_while_camera_gestures_stay_live() {
    let mut graph: Graph = Graph::new();
    let node = graph.add_node(card(1, 100.0, 100.0));
    let mut store = GraphStore::new(graph);
    let mut profile = CanvasProfile::default();
    profile.bindings.wheel_mode = WheelMode::AUTO;
    let mut engine = CanvasEngine::new(profile);
    frame(&mut engine, &store);
    engine.select_node(&store, Some(node));
    let before = store.revisions();
    let space = KeySample::new(LogicalKey::Space, ModifiersState::default());
    send(&mut engine, &mut store, CanvasInput::Key(space));
    engine.set_external_text_editing(true);
    assert!(engine.is_text_editing() && engine.is_external_text_editing());
    let plain = ModifiersState::default();
    let command = ModifiersState::new(false, false, false, false, true);
    for (key, mods) in [
        (LogicalKey::Escape, plain),
        (LogicalKey::Delete, plain),
        (LogicalKey::Backspace, plain),
        (LogicalKey::ArrowLeft, plain),
        (LogicalKey::Space, plain),
        (LogicalKey::Char('a'), command),
        (LogicalKey::Char('c'), command),
        (LogicalKey::Char('x'), command),
        (LogicalKey::Char('v'), command),
        (LogicalKey::Char('y'), command),
        (LogicalKey::Char('z'), command),
    ] {
        let effects = send(
            &mut engine,
            &mut store,
            CanvasInput::Key(KeySample::new(key, mods)),
        );
        assert!(
            !effects.consumed && !effects.clear_text_selection && !effects.redraw,
            "{key:?}"
        );
    }
    let blocked = engine.dispatch_with_paste_handler(
        &mut store,
        CanvasInput::Key(KeySample::new(LogicalKey::Char('v'), command)),
        focused(),
        Some("host".into()),
        false,
        |_, _| panic!("external editor owns paste"),
    );
    assert!(!blocked.consumed);
    assert!(
        !engine
            .handle_paste(&mut store, None, false, |_, _| panic!(
                "external editor owns paste"
            ))
            .consumed
    );
    assert_eq!(store.revisions(), before);
    assert!(engine.view().selection().nodes.contains(&node));
    engine.set_tool_mode(ToolMode::Custom);
    let pos = ViewPoint::new(250.0, 250.0);
    let initial = engine.viewport();
    let wheel = WheelSample::new(pos, ViewDelta::new(0.0, 40.0), plain, SIZE)
        .with_source(WheelSource::MouseWheel);
    assert!(send(&mut engine, &mut store, CanvasInput::Wheel(wheel)).consumed);
    assert!(engine.viewport_destination().zoom > initial.zoom);
    let before_pan = engine.viewport();
    let scroll = wheel.with_source(WheelSource::Precision);
    assert!(send(&mut engine, &mut store, CanvasInput::Wheel(scroll)).consumed);
    assert_ne!(engine.viewport().pan, before_pan.pan);
    let before_pinch = engine.viewport().zoom;
    let pinch = PinchSample::new(pos, 1.2, SIZE);
    assert!(send(&mut engine, &mut store, CanvasInput::Pinch(pinch)).consumed);
    assert!(engine.viewport().zoom > before_pinch);
    engine.set_external_text_editing(false);
    assert!(!engine.is_text_editing());
    let down = send(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown(pointer(270.0, 235.0, 4.0)),
    );
    assert_eq!(
        custom_events(&down.events)[0].phase,
        CustomPointerPhase::Down
    );
}

#[test]
fn connect_handle_role_policy_avoids_branch_axes_and_keeps_free_cards_symmetric() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(card(1, 200.0, 200.0));
    let right_child = graph.add_node(
        card(2, 420.0, 200.0)
            .with_branch_parent(root, 0)
            .with_branch_side(BranchSide::Right),
    );
    let left_child = graph.add_node(
        card(3, -20.0, 200.0)
            .with_branch_parent(root, 1)
            .with_branch_side(BranchSide::Left),
    );
    let free_card = graph.add_node(card(4, 200.0, 400.0));
    let store = GraphStore::new(graph);

    let mut profile = CanvasProfile::mindmap();
    profile.connection.small_card_retreat_extent_px = 0.;
    profile.connection.node_connect_handle_visibility =
        NodeConnectHandleVisibility::HoveredOrSelected;
    let mut engine = CanvasEngine::new(profile);

    // Free card keeps all 4 sides under AvoidBranchAxes.
    engine.select_node(&store, Some(free_card));
    let sides: Vec<_> = frame(&mut engine, &store)
        .connect_handles()
        .iter()
        .map(|h| h.side)
        .collect();
    assert_eq!(
        sides,
        vec![
            HandlePosition::Top,
            HandlePosition::Right,
            HandlePosition::Bottom,
            HandlePosition::Left,
        ]
    );

    // Bilateral mindmap root omits Left/Right growth axes, keeping Top/Bottom.
    engine.select_node(&store, Some(root));
    let root_sides: Vec<_> = frame(&mut engine, &store)
        .connect_handles()
        .iter()
        .map(|h| h.side)
        .collect();
    assert_eq!(
        root_sides,
        vec![HandlePosition::Top, HandlePosition::Bottom]
    );

    // Right and left branch children omit incoming parent side AND outward growth side.
    for child in [right_child, left_child] {
        engine.select_node(&store, Some(child));
        let child_sides: Vec<_> = frame(&mut engine, &store)
            .connect_handles()
            .iter()
            .map(|h| h.side)
            .collect();
        assert_eq!(
            child_sides,
            vec![HandlePosition::Top, HandlePosition::Bottom]
        );
    }

    // FreeNodesOnly hides handles on branch nodes while keeping free cards interactive.
    profile.connection.node_connect_handle_role_policy = NodeConnectHandleRolePolicy::FreeNodesOnly;
    engine.set_profile(profile);
    engine.select_node(&store, Some(right_child));
    assert!(frame(&mut engine, &store).connect_handles().is_empty());
    engine.select_node(&store, Some(free_card));
    assert_eq!(frame(&mut engine, &store).connect_handles().len(), 4);
}

#[test]
fn connect_handle_visibility_modes_support_selected_only_and_nearest_side_proximity() {
    let mut graph: Graph = Graph::new();
    let card_a = graph.add_node(card(1, 200.0, 200.0));
    let _card_b = graph.add_node(card(2, 460.0, 200.0));
    let mut store = GraphStore::new(graph);

    // SelectedOnly ignores hover on unselected card_b.
    let mut profile = CanvasProfile::spatial_hypertext();
    profile.connection.small_card_retreat_extent_px = 0.;
    profile.connection.node_connect_handle_visibility = NodeConnectHandleVisibility::SelectedOnly;
    let mut engine = CanvasEngine::new(profile);
    frame(&mut engine, &store);
    send(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove(pointer(510.0, 230.0, 1.0)),
    );
    assert!(frame(&mut engine, &store).connect_handles().is_empty());
    engine.select_node(&store, Some(card_a));
    assert_eq!(frame(&mut engine, &store).connect_handles().len(), 4);

    // NearestSideOnHover illuminates only the single closest eligible side and updates on move.
    profile.connection.node_connect_handle_visibility =
        NodeConnectHandleVisibility::NearestSideOnHover;
    engine.set_profile(profile);
    send(&mut engine, &mut store, CanvasInput::PointerLeave);
    engine.select_node(&store, Some(card_a));
    // No pointer over the canvas -> zero visual noise.
    assert!(frame(&mut engine, &store).connect_handles().is_empty());

    // Hover near top edge of card_a (200..300, 200..260).
    let near_top = send(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove(pointer(250.0, 204.0, 2.0)),
    );
    assert!(near_top.redraw);
    let presented = frame(&mut engine, &store);
    let handles = presented.connect_handles();
    assert_eq!(handles.len(), 1);
    assert_eq!(handles[0].node, card_a);
    assert_eq!(handles[0].side, HandlePosition::Top);

    // Move near right edge of the same card_a -> switches cleanly to Right and requests redraw.
    let near_right = send(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove(pointer(296.0, 230.0, 2.1)),
    );
    assert!(near_right.redraw);
    let presented = frame(&mut engine, &store);
    let handles = presented.connect_handles();
    assert_eq!(handles.len(), 1);
    assert_eq!(handles[0].side, HandlePosition::Right);

    // Moving far away clears the proximity handle.
    send(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove(pointer(10.0, 10.0, 2.2)),
    );
    assert!(frame(&mut engine, &store).connect_handles().is_empty());
}

#[test]
fn mixed_branch_axes_reserve_the_incoming_axis_and_the_child_growth_side() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(card(1, 100.0, 200.0).with_branch_layout(BranchLayoutMode::Right));
    let vertical = graph.add_node(
        card(2, 300.0, 200.0)
            .with_branch_parent(root, 0)
            .with_branch_layout(BranchLayoutMode::TopDown),
    );
    let leaf = graph.add_node(card(3, 300.0, 350.0).with_branch_parent(vertical, 0));
    let store = GraphStore::new(graph);
    for connectors in [
        StructuralConnectorMode::ExplicitEdges,
        StructuralConnectorMode::derived(EdgeRoute::orthogonal()),
    ] {
        let mut profile = CanvasProfile::mindmap();
        profile.scene.structural_connectors = connectors;
        profile.connection.small_card_retreat_extent_px = 0.;
        profile.connection.node_connect_handle_visibility =
            NodeConnectHandleVisibility::SelectedOnly;
        let mut engine = CanvasEngine::new(profile);
        engine.select_node(&store, Some(vertical));
        let plan = frame(&mut engine, &store);
        let [top] = plan.connect_handles() else {
            panic!(
                "expected only the unoccupied top side: {:?}",
                plan.connect_handles()
            );
        };
        assert_eq!(top.side, HandlePosition::Top);
        engine.select_node(&store, Some(leaf));
        let plan = frame(&mut engine, &store);
        let sides = plan
            .connect_handles()
            .iter()
            .map(|handle| handle.side)
            .collect::<Vec<_>>();
        assert_eq!(sides, [HandlePosition::Right, HandlePosition::Left]);
    }
}

#[test]
fn pointer_leave_and_hidden_hover_owner_clear_selected_proximity_handles() {
    let mut graph: Graph = Graph::new();
    let selected = graph.add_node(card(1, 200.0, 200.0));
    let mut store = GraphStore::new(graph);
    let mut profile = CanvasProfile::spatial_hypertext();
    profile.connection.node_connect_handle_visibility =
        NodeConnectHandleVisibility::NearestSideOnHover;
    let mut engine = CanvasEngine::new(profile);
    engine.select_node(&store, Some(selected));
    frame(&mut engine, &store);
    send(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove(pointer(250.0, 170.0, 1.0)),
    );
    assert_eq!(
        engine.presentation(&store).hovered_target,
        HitTarget::Background
    );
    assert_eq!(frame(&mut engine, &store).connect_handles().len(), 1);
    let leave = send(&mut engine, &mut store, CanvasInput::PointerLeave);
    assert!(leave.redraw);
    assert!(leave.events.is_empty());
    assert!(engine.presentation(&store).pointer_view_pos.is_none());
    assert!(frame(&mut engine, &store).connect_handles().is_empty());

    send(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove(pointer(250.0, 204.0, 1.1)),
    );
    assert_eq!(engine.presentation(&store).hovered_node, Some(selected));
    assert!(engine.set_view_node_hidden(&store, selected, true));
    let pruned = engine.presentation(&store);
    assert!(pruned.hovered_node.is_none());
    assert!(pruned.pointer_view_pos.is_none());
    assert!(frame(&mut engine, &store).connect_handles().is_empty());
}

#[test]
fn backdrop_hover_moves_the_selected_handle_and_preserves_native_hits() {
    let mut graph: Graph = Graph::new();
    let backdrop = graph.add_node(Node::container_frame(
        "frame",
        rect(100.0, 100.0, 260.0, 260.0),
        (),
    ));
    let selected = graph.add_node(card(1, 200.0, 200.0));
    let neighbor = graph.add_node(card(2, 450.0, 400.0));
    let edge = graph.add_edge(
        Edge::with_anchors(
            selected,
            EdgeAnchor::side(HandlePosition::Bottom),
            neighbor,
            EdgeAnchor::side(HandlePosition::Top),
            (),
        )
        .with_label("native label"),
    );
    let mut store = GraphStore::new(graph);
    let mut profile = CanvasProfile::spatial_hypertext();
    profile.connection.node_connect_handle_visibility =
        NodeConnectHandleVisibility::NearestSideOnHover;
    let mut engine = CanvasEngine::new(profile);
    engine.select_node(&store, Some(selected));
    let mut plan = frame(&mut engine, &store);
    let label = screen_rect(380.0, 100.0, 80.0, 20.0);
    let mut hits = FrameHits::default();
    hits.push_label(edge, 0, Some(label));
    assert!(engine.publish_frame_hits(&mut plan, hits));
    let scene = engine.view().scene_rev();
    send(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove(pointer(250.0, 170.0, 1.0)),
    );
    assert_eq!(engine.presentation(&store).hovered_node, Some(backdrop));
    let side_change = send(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove(pointer(330.0, 230.0, 1.1)),
    );
    assert!(side_change.redraw);
    assert!(side_change.events.is_empty(), "{:?}", side_change.events);
    assert_eq!(engine.presentation(&store).hovered_node, Some(backdrop));
    assert_eq!(engine.view().scene_rev(), scene);

    let handle_x = 300.0 + profile.connection.node_connect_handle_offset_px;
    send(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove(pointer(handle_x, 230.0, 1.2)),
    );
    assert_eq!(
        engine.presentation(&store).hovered_target,
        HitTarget::Connect(selected, HandlePosition::Right)
    );
    assert_eq!(engine.edge_label_bounds(edge), Some(label));
    send(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove(pointer(330.0, 230.0, 1.3)),
    );
    let leave = send(&mut engine, &mut store, CanvasInput::PointerLeave);
    assert!(leave.redraw);
    assert!(engine.presentation(&store).pointer_view_pos.is_none());
    assert!(frame(&mut engine, &store).connect_handles().is_empty());

    send(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove(pointer(330.0, 230.0, 1.4)),
    );
    assert_eq!(engine.presentation(&store).hovered_node, Some(backdrop));
    assert!(engine.set_view_node_hidden(&store, selected, true));
    let pruned = engine.presentation(&store);
    assert_eq!(pruned.hovered_node, Some(backdrop));
    assert!(pruned.pointer_view_pos.is_none());
    assert!(frame(&mut engine, &store).connect_handles().is_empty());
}
