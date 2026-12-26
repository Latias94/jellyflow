use super::*;

fn shortcut(shortcut: HostShortcut) -> CanvasInput {
    let mut modifiers = ModifiersState::default();
    modifiers.secondary = true;
    let key = match shortcut {
        HostShortcut::Undo => LogicalKey::Char('z'),
        HostShortcut::Redo => {
            modifiers.shift = true;
            LogicalKey::Char('z')
        }
        HostShortcut::Copy => LogicalKey::Char('c'),
        HostShortcut::Cut => LogicalKey::Char('x'),
        HostShortcut::Paste => LogicalKey::Char('v'),
        _ => unreachable!(),
    };
    CanvasInput::Key(KeySample::new(key, modifiers))
}

#[test]
fn delegated_shortcuts_emit_once_without_touching_store_or_clipboard() {
    for shortcut_kind in [
        HostShortcut::Undo,
        HostShortcut::Redo,
        HostShortcut::Copy,
        HostShortcut::Cut,
        HostShortcut::Paste,
    ] {
        let mut graph: Graph = Graph::new();
        let node = graph.add_node(card(1, 100.0, 100.0));
        let mut store = GraphStore::new(graph);
        store.move_nodes([(node, point(120.0, 140.0))]).unwrap();
        let mut profile = CanvasProfile::default();
        profile.bindings.host_shortcut_policy = HostShortcutPolicy::EmitEvent;
        let mut engine = CanvasEngine::new(profile);
        engine.select_node(&store, Some(node));
        let before = store.graph().clone();
        let history = (store.undo_len(), store.redo_len(), store.history_epoch());
        let effects = engine.dispatch_with_paste_handler(
            &mut store,
            shortcut(shortcut_kind),
            focused(),
            None,
            false,
            |_, _| panic!("delegated paste must not call the engine handler"),
        );
        assert!(effects.consumed, "{shortcut_kind:?}");
        assert_eq!(
            effects.events,
            vec![CanvasEvent::ShortcutRequested(shortcut_kind)]
        );
        assert_eq!(store.graph(), &before);
        assert_eq!(
            (store.undo_len(), store.redo_len(), store.history_epoch()),
            history
        );
        assert!(!store.has_graph_clipboard());
    }
    assert_eq!(
        InputBindings::default().host_shortcut_policy,
        HostShortcutPolicy::HandleInEngine
    );
}

#[test]
fn delegated_shortcuts_still_respect_focus_editing_and_native_selection() {
    let mut graph: Graph = Graph::new();
    let node = graph.add_node(card(1, 100.0, 100.0));
    let mut store = GraphStore::new(graph);
    let mut profile = CanvasProfile::default();
    profile.bindings.host_shortcut_policy = HostShortcutPolicy::EmitEvent;
    let mut engine = CanvasEngine::new(profile);
    for mode in [
        "no_focus",
        "external_editor",
        "node_editor",
        "native_selection",
        "composing",
    ] {
        engine.set_external_text_editing(mode == "external_editor");
        engine.set_editing_node((mode == "node_editor").then_some(node));
        let mut context = focused();
        context.has_keyboard_focus = mode != "no_focus";
        context.has_text_selection = mode == "native_selection";
        let mut input = shortcut(HostShortcut::Copy);
        if let CanvasInput::Key(sample) = &mut input {
            sample.composing = mode == "composing";
        }
        let effects = engine.dispatch(&mut store, input, context);
        assert!(effects.events.is_empty(), "{mode}");
        assert!(!effects.consumed, "{mode}");
    }
}

#[test]
fn default_shortcuts_still_execute_history_and_graph_clipboard_commands() {
    let mut graph = Graph::new();
    let node = graph.add_node(card(1, 100.0, 100.0));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    engine.select_node(&store, Some(node));
    store.move_nodes([(node, point(120.0, 140.0))]).unwrap();
    send(&mut engine, &mut store, shortcut(HostShortcut::Undo));
    assert_eq!(store.graph().nodes[&node].pos, point(100.0, 100.0));
    send(&mut engine, &mut store, shortcut(HostShortcut::Redo));
    assert_eq!(store.graph().nodes[&node].pos, point(120.0, 140.0));
    assert!(
        send(&mut engine, &mut store, shortcut(HostShortcut::Copy))
            .events
            .contains(&CanvasEvent::ClipboardCopied)
    );
    assert!(store.has_graph_clipboard());
    let effects = send(&mut engine, &mut store, shortcut(HostShortcut::Paste));
    let pasted = effects
        .events
        .iter()
        .find_map(|event| match event {
            CanvasEvent::ClipboardPasted { nodes, .. } => Some(nodes[0]),
            _ => None,
        })
        .unwrap();
    assert_eq!(store.graph().nodes[&pasted].pos, point(144.0, 164.0));
    send(&mut engine, &mut store, shortcut(HostShortcut::Cut));
    assert!(!store.graph().nodes.contains_key(&pasted));
    assert!(store.graph().nodes.contains_key(&node));
    assert_eq!(DEFAULT_PASTE_OFFSET, point(24.0, 24.0));
}

#[test]
fn graph_paste_placement_uses_pointer_then_viewport_center_in_both_dispatch_paths() {
    for native_handler in [false, true] {
        let mut graph = Graph::new();
        let node = graph.add_node(card(1, 100.0, 100.0));
        let mut store = GraphStore::new(graph);
        let mut profile = CanvasProfile::default();
        profile.interaction.paste_placement = PastePlacement::AtPointerOrViewportCenter;
        let mut engine = CanvasEngine::new(profile);
        engine.set_viewport_size(SIZE);
        engine.set_viewport(ViewportTransform::new(point(25.0, 30.0), 2.0).unwrap());
        engine.select_node(&store, Some(node));
        send(&mut engine, &mut store, shortcut(HostShortcut::Copy));
        send(
            &mut engine,
            &mut store,
            CanvasInput::PointerMove(pointer(250.0, 210.0, 1.0)),
        );
        for (leave, center) in [
            (false, ViewPoint::new(250.0, 210.0)),
            (true, ViewPoint::new(400.0, 300.0)),
        ] {
            if leave {
                send(&mut engine, &mut store, CanvasInput::PointerLeave);
            }
            let effects = if native_handler {
                engine.dispatch_with_paste_handler(
                    &mut store,
                    shortcut(HostShortcut::Paste),
                    focused(),
                    None,
                    false,
                    |_, _| PasteOutcome::Unhandled,
                )
            } else {
                send(&mut engine, &mut store, shortcut(HostShortcut::Paste))
            };
            let pasted = effects
                .events
                .iter()
                .find_map(|event| match event {
                    CanvasEvent::ClipboardPasted { nodes, .. } => Some(nodes[0]),
                    _ => None,
                })
                .unwrap();
            let expected = center.to_canvas_point(engine.viewport()).unwrap();
            assert_eq!(
                engine.view().node_rect(&store, pasted).unwrap().center(),
                Some(expected)
            );
        }
    }
}

#[test]
fn modal_state_covers_pointer_gestures_editors_and_external_drags() {
    let mut graph = Graph::new();
    let node = graph.add_node(card(1, 100.0, 100.0));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    frame(&mut engine, &store);
    assert!(!engine.has_active_modal_state());
    send(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown(pointer(140.0, 130.0, 1.0)),
    );
    assert!(engine.has_active_modal_state());
    send(&mut engine, &mut store, CanvasInput::PointerCancel);
    assert!(!engine.has_active_modal_state());
    engine.set_editing_node(Some(node));
    assert!(engine.has_active_modal_state());
    engine.set_editing_node(None);
    engine.set_external_text_editing(true);
    assert!(engine.has_active_modal_state());
    engine.set_external_text_editing(false);
    send(
        &mut engine,
        &mut store,
        CanvasInput::ExternalDrag(ExternalDragInput::Enter {
            payload_id: "item".into(),
            sample: pointer(300.0, 300.0, 2.0),
        }),
    );
    assert!(engine.has_active_modal_state());
    send(
        &mut engine,
        &mut store,
        CanvasInput::ExternalDrag(ExternalDragInput::Leave),
    );
    assert!(!engine.has_active_modal_state());
    send(
        &mut engine,
        &mut store,
        CanvasInput::ExternalDrag(ExternalDragInput::Cancel),
    );
    assert!(!engine.has_active_modal_state());
}

#[test]
fn hit_owner_lookup_does_not_guess_an_edge_endpoint_and_rejects_stale_contexts() {
    let mut graph = Graph::new();
    let root = graph.add_node(card(1, 100.0, 100.0));
    let child = graph.add_node(card(2, 400.0, 100.0).with_branch_parent(root, 0));
    let port = graph.add_port(Port::new(child, "out", PortDirection::Out));
    let edge = graph.add_edge(Edge::between_nodes(root, child));
    let mut store = GraphStore::new(graph);
    for target in [
        HitTarget::Node(child),
        HitTarget::Resize(child, ResizeHandle::BottomRight),
        HitTarget::Connect(child, HandlePosition::Right),
        HitTarget::NodeAdornment(child, 2),
        HitTarget::DropBadge(child, BranchSide::Right),
        HitTarget::StructuralBranch(child),
        HitTarget::Port(port),
    ] {
        assert_eq!(target.owner_node(&store), Some(child));
    }
    for target in [
        HitTarget::Edge(edge),
        HitTarget::EdgeLabel(edge, 0),
        HitTarget::Bend(edge),
        HitTarget::Reconnect(edge, EdgeEndpoint::Target),
        HitTarget::Background,
        HitTarget::MiniMap,
        HitTarget::Occluder,
        HitTarget::Overlay(OverlayId::new(1)),
        HitTarget::GroupResize(ResizeHandle::Top),
        HitTarget::Node(NodeId::from_u64(999)),
        HitTarget::StructuralBranch(root),
    ] {
        assert_eq!(target.owner_node(&store), None);
    }
    let mut profile = CanvasProfile::default();
    profile.bindings.context_menu = true;
    let mut engine = CanvasEngine::new(profile);
    let mut sample = pointer(440.0, 130.0, 1.0);
    sample.button = PointerButton::Right;
    let request = send(&mut engine, &mut store, CanvasInput::PointerDown(sample))
        .events
        .into_iter()
        .find_map(|event| match event {
            CanvasEvent::ContextMenuRequested(request) => Some(request),
            _ => None,
        })
        .unwrap();
    assert_eq!(request.owner_node(&store), Some(child));
    assert_eq!(
        request.owner_node(&GraphStore::new(store.graph().clone())),
        None
    );
    store.delete([child], []);
    assert_eq!(request.owner_node(&store), None);
}

#[test]
fn shared_hit_clipping_never_expands_beyond_the_clip() {
    let clip = screen_rect(10.0, 10.0, 100.0, 80.0);
    let cases = [
        (
            screen_rect(0.0, 25.0, 20.0, 20.0),
            screen_rect(10.0, 25.0, 10.0, 20.0),
            screen_rect(10.0, 10.0, 30.0, 50.0),
        ),
        (
            screen_rect(40.0, 35.0, 20.0, 20.0),
            screen_rect(40.0, 35.0, 20.0, 20.0),
            screen_rect(20.0, 20.0, 60.0, 50.0),
        ),
        (
            screen_rect(100.0, 80.0, 20.0, 20.0),
            screen_rect(100.0, 80.0, 10.0, 10.0),
            screen_rect(80.0, 65.0, 30.0, 25.0),
        ),
    ];
    for (visible, expected_visual, expected_hit) in cases {
        let (visual, hit) = clip_hit_rect(visible, clip, ViewSize::new(60.0, 50.0));
        assert_eq!(visual, expected_visual);
        assert_eq!(hit, expected_hit);
        assert!(visual.left() >= clip.left() && visual.right() <= clip.right());
        assert!(visual.top() >= clip.top() && visual.bottom() <= clip.bottom());
        assert!(hit.left() >= clip.left() && hit.right() <= clip.right());
        assert!(hit.top() >= clip.top() && hit.bottom() <= clip.bottom());
    }
    let corner_clip = screen_rect(0.0, 5.0, 100.0, 80.0);
    let (visual, hit) = clip_hit_rect(
        screen_rect(-2.0, 3.0, 4.0, 4.0),
        corner_clip,
        ViewSize::new(32.0, 32.0),
    );
    assert_eq!(visual, screen_rect(0.0, 5.0, 2.0, 2.0));
    assert_eq!(hit, screen_rect(0.0, 5.0, 16.0, 16.0));
    assert_eq!(
        clip_hit_rect(
            screen_rect(200.0, 200.0, 10.0, 10.0),
            clip,
            ViewSize::new(40.0, 40.0)
        ),
        (ViewRect::default(), ViewRect::default())
    );
    let (visual, hit) = clip_hit_rect(
        screen_rect(30.0, 30.0, 10.0, 10.0),
        clip,
        ViewSize::new(f32::NAN, -100.0),
    );
    assert_eq!(visual, screen_rect(30.0, 30.0, 10.0, 10.0));
    assert_eq!(hit, visual);
}

#[test]
fn active_source_handle_uses_the_same_core_offset_as_the_resting_handle() {
    for side in [
        HandlePosition::Left,
        HandlePosition::Right,
        HandlePosition::Top,
        HandlePosition::Bottom,
    ] {
        let mut graph = Graph::new();
        let node = graph.add_node(card(1, 250.0, 200.0));
        let mut store = GraphStore::new(graph);
        let mut profile = CanvasProfile::default();
        profile.connection.show_node_connect_handles = true;
        profile.connection.node_connect_handle_visibility =
            jellyflow::NodeConnectHandleVisibility::HoveredOrSelected;
        profile.connection.small_card_retreat_extent_px = 0.;
        profile.connection.node_connect_anchor_mode = NodeConnectAnchorMode::PinHandleSide;
        profile.connection.node_connect_handle_offset_px = 1.0;
        profile.connection.node_connect_handle_hit_radius_px = 14.0;
        let mut engine = CanvasEngine::new(profile);
        engine.select_node(&store, Some(node));
        let initial = frame(&mut engine, &store);
        let handle = initial
            .connect_handles()
            .iter()
            .find(|item| item.side == side)
            .copied()
            .unwrap();
        send(
            &mut engine,
            &mut store,
            CanvasInput::PointerMove(pointer(handle.screen_pos.x, handle.screen_pos.y, 1.0)),
        );
        assert_eq!(
            engine.hovered_part(),
            Some(CanvasPart::NodeConnectHandle { node, side })
        );
        send(
            &mut engine,
            &mut store,
            CanvasInput::PointerDown(pointer(handle.screen_pos.x, handle.screen_pos.y, 1.1)),
        );
        send(
            &mut engine,
            &mut store,
            CanvasInput::PointerMove(pointer(500.0, 450.0, 1.2)),
        );
        let active = frame(&mut engine, &store).active_connect_handle.unwrap();
        let mut expected = handle;
        expected.hover_progress = 1.;
        assert_eq!(active, expected);
        assert_eq!(active.hit_radius_px, 14.0);
        send(&mut engine, &mut store, CanvasInput::PointerCancel);
        assert!(frame(&mut engine, &store).active_connect_handle.is_none());
    }
}

#[test]
fn active_source_handle_follows_a_floating_wire_anchor() {
    let mut graph = Graph::new();
    let node = graph.add_node(card(1, 250.0, 200.0));
    let mut store = GraphStore::new(graph);
    let mut profile = CanvasProfile::default();
    profile.connection.show_node_connect_handles = true;
    profile.connection.node_connect_handle_visibility =
        jellyflow::NodeConnectHandleVisibility::HoveredOrSelected;
    profile.connection.small_card_retreat_extent_px = 0.;
    profile.connection.node_connect_anchor_mode =
        NodeConnectAnchorMode::Floating(jellyflow::FloatingStrategy::NearestSide);
    let mut engine = CanvasEngine::new(profile);
    engine.select_node(&store, Some(node));
    let initial = frame(&mut engine, &store);
    let handle_for = |side| {
        let mut handle = *initial
            .connect_handles()
            .iter()
            .find(|item| item.side == side)
            .unwrap();
        handle.hover_progress = 1.;
        handle
    };
    let right = handle_for(HandlePosition::Right);
    let sample = pointer(right.screen_pos.x, right.screen_pos.y, 1.0);
    send(&mut engine, &mut store, CanvasInput::PointerDown(sample));
    assert_eq!(
        frame(&mut engine, &store).active_connect_handle,
        Some(right)
    );
    send(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove(pointer(120.0, 230.0, 1.2)),
    );
    assert_eq!(
        frame(&mut engine, &store).active_connect_handle,
        Some(handle_for(HandlePosition::Left))
    );
}

#[test]
fn drop_requests_report_final_release_coordinates_for_internal_and_external_drags() {
    for external in [false, true] {
        let mut graph = Graph::new();
        graph.add_node(card(1, 80.0, 100.0));
        graph.add_node(Node::container_frame(
            "frame",
            CanvasRect::new(point(300.0, 100.0), CanvasSize::new(240.0, 180.0)),
            (),
        ));
        let mut store = GraphStore::new(graph);
        let mut engine = CanvasEngine::default();
        engine.set_viewport(ViewportTransform::new(point(15.0, 20.0), 1.2).unwrap());
        frame(&mut engine, &store);
        let start = pointer(150.0, 170.0, 1.0);
        let release = pointer(490.0, 230.0, 1.2);
        if external {
            send(
                &mut engine,
                &mut store,
                CanvasInput::ExternalDrag(ExternalDragInput::Enter {
                    payload_id: "item".into(),
                    sample: start,
                }),
            );
        } else {
            send(&mut engine, &mut store, CanvasInput::PointerDown(start));
        }
        let movement = pointer(470.0, 225.0, 1.1);
        send(
            &mut engine,
            &mut store,
            if external {
                CanvasInput::ExternalDrag(ExternalDragInput::Move(movement))
            } else {
                CanvasInput::PointerMove(movement)
            },
        );
        let mut request = None;
        engine.dispatch_with_drop_handler(
            &mut store,
            if external {
                CanvasInput::ExternalDrag(ExternalDragInput::Drop(release))
            } else {
                CanvasInput::PointerUp(release)
            },
            focused(),
            |_, _, drop| {
                request = Some(drop);
                DropCommitOutcome::Noop
            },
        );
        let request = request.unwrap();
        assert_eq!(request.drop_view_pos, Some(release.view_pos));
        assert_eq!(
            request.drop_canvas_pos,
            release.view_pos.to_canvas_point(engine.viewport())
        );
        assert_eq!(
            request.external_payload_id.as_deref(),
            external.then_some("item")
        );
    }
}

#[test]
fn external_payload_preserves_host_metadata_without_extra_runtime_types() {
    let empty = ExternalDragPayload::new("doc-1", "Document");
    assert_eq!(empty.id, "doc-1");
    assert_eq!(empty.title, "Document");
    assert_eq!(
        (
            empty.body.clone(),
            empty.source_ref.clone(),
            empty.kind.clone()
        ),
        (None, None, None)
    );
    let payload = empty
        .with_body("Text")
        .with_source_ref("document:1")
        .with_kind("note");
    assert_eq!(payload.body.as_deref(), Some("Text"));
    assert_eq!(payload.source_ref.as_deref(), Some("document:1"));
    assert_eq!(payload.kind.as_deref(), Some("note"));
    assert_eq!(payload, payload.clone());
}
