use jellyflow::{
    ApplyOutcome, CanvasEffects, CanvasEngine, CanvasEvent, CanvasInput, CanvasPoint,
    CanvasProfile, CanvasSize, ChangeBatch, CommitError, ConnectionDecision, ConnectionRejection,
    DropCommitOutcome, Edge, EdgeAnchor, EdgeKind, EdgeRoute, EmptyWireDropPolicy,
    ExternalDragInput, FramePlan, Graph, GraphChange, GraphPolicy, GraphStore, InputContext,
    KeySample, LogicalKey, ModifiersState, Node, NodeSizing, OverlayId, PointerButton,
    PointerCaptureEffect, PointerSample, Port, PortDirection, ResizeHandle, Selection,
    SelectionMode, TextDragPolicy, ToolMode, ViewPoint, ViewRect, ViewSize, ViewportTransform,
    ViewportTransition,
};

const SIZE: ViewSize = ViewSize::new(900.0, 600.0);
const CARD: CanvasSize = CanvasSize::new(160.0, 80.0);
const CARD_POINT: ViewPoint = ViewPoint::new(150.0, 150.0);

fn card(x: f32, y: f32) -> Node {
    Node::new("card", CanvasPoint::new(x, y), ()).with_fixed_size(CARD)
}

fn sample(point: ViewPoint, time: f64) -> PointerSample {
    PointerSample::new(
        point,
        PointerButton::Left,
        ModifiersState::default(),
        SIZE,
        time,
        1,
    )
}

fn frame(engine: &mut CanvasEngine, store: &GraphStore) -> FramePlan {
    let mount = engine.begin_frame(store, SIZE);
    engine.finish_frame(store, mount, [])
}

fn dispatch(
    engine: &mut CanvasEngine,
    store: &mut GraphStore,
    input: CanvasInput,
) -> CanvasEffects {
    let mut ctx = InputContext::default();
    ctx.has_keyboard_focus = true;
    engine.dispatch(store, input, ctx)
}

fn key(
    engine: &mut CanvasEngine,
    store: &mut GraphStore,
    key: LogicalKey,
    modifiers: ModifiersState,
) -> CanvasEffects {
    dispatch(
        engine,
        store,
        CanvasInput::Key(KeySample::new(key, modifiers)),
    )
}

fn select_edge(engine: &mut CanvasEngine, store: &GraphStore, edge: jellyflow::EdgeId) {
    let mut selection = Selection::default();
    selection.select_edge(edge, SelectionMode::Replace);
    engine.set_selection(store, selection);
}

#[test]
fn geometry_conflict_rejects_a_drag_based_on_old_coordinates() {
    let mut graph = Graph::<(), (), ()>::new();
    let node = graph.add_node(card(100.0, 100.0));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::new(CanvasProfile::workflow());
    let to = ViewPoint::new(200.0, 210.0);
    dispatch(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown(sample(CARD_POINT, 0.0)),
    );
    dispatch(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove(sample(to, 0.1)),
    );
    let old = store.revisions();
    let newer_pos = CanvasPoint::new(300.0, 100.0);
    store.move_nodes([(node, newer_pos)]).unwrap();
    let new = store.revisions();
    assert_eq!(old.topology, new.topology);
    let released = dispatch(
        &mut engine,
        &mut store,
        CanvasInput::PointerUp(sample(to, 0.2)),
    );
    assert_eq!(released.capture, PointerCaptureEffect::Release);
    assert_eq!(
        released.last_apply_outcome().cloned(),
        Some(ApplyOutcome::Rejected(CommitError::StaleRevision {
            expected_topology: Some(old.topology),
            actual_topology: new.topology,
            expected_geometry: Some(old.geometry),
            actual_geometry: new.geometry,
        }))
    );
    assert_eq!(store.graph().nodes[&node].pos, newer_pos);
    assert_eq!(store.revisions(), new);
    assert!(store.undo() && !store.can_undo());
}

#[test]
fn geometry_conflict_rejects_a_cut_based_on_old_coordinates() {
    let mut graph = Graph::new();
    let a = graph.add_node(card(100.0, 100.0));
    let b = graph.add_node(card(470.0, 100.0));
    let edge = graph.add_edge(Edge::between_nodes(a, b));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::new(CanvasProfile::workflow());
    engine.set_tool_mode(ToolMode::Cut);
    let start = sample(ViewPoint::new(360.0, 120.0), 0.0);
    let end = sample(ViewPoint::new(360.0, 160.0), 0.1);
    dispatch(&mut engine, &mut store, CanvasInput::PointerDown(start));
    dispatch(&mut engine, &mut store, CanvasInput::PointerMove(end));
    assert!(engine.presentation(&store).cut_edges.contains(&edge));
    let expected = store.revisions().geometry;
    store
        .move_nodes([
            (a, CanvasPoint::new(100.0, 350.0)),
            (b, CanvasPoint::new(470.0, 350.0)),
        ])
        .unwrap();
    let release = dispatch(&mut engine, &mut store, CanvasInput::PointerUp(end));
    assert!(
        matches!(release.last_apply_outcome().cloned(), Some(ApplyOutcome::Rejected(CommitError::StaleRevision { expected_geometry: Some(rev), .. })) if rev == expected)
    );
    assert!(
        release
            .events
            .iter()
            .all(|event| !matches!(event, CanvasEvent::EdgesCut { .. }))
    );
    assert!(store.graph().edges.contains_key(&edge));
    assert!(store.undo() && !store.can_undo());
}

#[test]
fn read_only_blocks_graph_gestures_and_history_but_keeps_selection_and_camera() {
    let mut graph = Graph::<(), (), ()>::new();
    let a = graph.add_node(card(100.0, 100.0).with_resizable(true));
    let b = graph.add_node(card(470.0, 100.0));
    let out = graph.add_port(Port::new(a, "out", PortDirection::Out));
    let input = graph.add_port(Port::new(b, "in", PortDirection::In));
    let edge =
        graph.add_edge(Edge::between_ports(a, out, b, input).with_route(EdgeRoute::smooth_step()));
    let spare = graph.add_node(card(470.0, 320.0));
    graph.add_port(Port::new(spare, "spare", PortDirection::In));
    let mut store = GraphStore::new(graph).with_policy(GraphPolicy::default().with_resizable(true));
    store
        .move_nodes([(spare, CanvasPoint::new(480.0, 320.0))])
        .unwrap();
    store
        .move_nodes([(spare, CanvasPoint::new(495.0, 320.0))])
        .unwrap();
    assert!(store.undo() && store.can_undo() && store.can_redo());
    assert!(store.copy_to_clipboard([a, b]));
    let mut engine = CanvasEngine::new(CanvasProfile::shader_graph());
    let mut selection = Selection::default();
    selection.nodes.insert(a);
    selection.edges.insert(edge);
    engine.set_selection(&store, selection);
    let editable = frame(&mut engine, &store);
    let bend = editable.bend_handles()[0].screen_pos;
    let resize = editable
        .resize_handles()
        .iter()
        .find(|handle| handle.handle == ResizeHandle::BottomRight)
        .unwrap()
        .screen_pos;
    let reconnect = editable.reconnect_knobs()[0].screen_pos;

    store.set_policy(GraphPolicy::read_only());
    let snapshot = store.graph().clone();
    let revision = store.revisions();
    let frozen = frame(&mut engine, &store);
    assert!(
        frozen.bend_handles().is_empty()
            && frozen.resize_handles().is_empty()
            && frozen.reconnect_knobs().is_empty()
    );
    for (from, to) in [
        (CARD_POINT, ViewPoint::new(170.0, 240.0)),
        (bend, ViewPoint::new(bend.x + 20.0, bend.y + 50.0)),
        (resize, ViewPoint::new(resize.x + 45.0, resize.y + 45.0)),
        (reconnect, ViewPoint::new(350.0, 300.0)),
        (ViewPoint::new(260.0, 140.0), ViewPoint::new(480.0, 360.0)),
    ] {
        dispatch(
            &mut engine,
            &mut store,
            CanvasInput::PointerDown(sample(from, 0.0)),
        );
        dispatch(
            &mut engine,
            &mut store,
            CanvasInput::PointerMove(sample(to, 0.1)),
        );
        let released = dispatch(
            &mut engine,
            &mut store,
            CanvasInput::PointerUp(sample(to, 0.2)),
        );
        assert!(!matches!(
            released.last_apply_outcome().cloned(),
            Some(ApplyOutcome::Applied(_))
        ));
        assert_eq!(store.graph(), &snapshot);
    }
    let ctrl = ModifiersState::new(false, false, true, false, true);
    let cut = |y| {
        PointerSample::new(
            ViewPoint::new(350.0, y),
            PointerButton::Right,
            ctrl,
            SIZE,
            1.0,
            1,
        )
    };
    for input in [
        CanvasInput::PointerDown(cut(120.0)),
        CanvasInput::PointerMove(cut(160.0)),
        CanvasInput::PointerUp(cut(160.0)),
    ] {
        dispatch(&mut engine, &mut store, input);
    }
    engine.select_node(&store, Some(a));
    for (logical, mods) in [
        (LogicalKey::Delete, ModifiersState::default()),
        (
            LogicalKey::ArrowRight,
            ModifiersState::new(true, false, false, false, false),
        ),
        (LogicalKey::Char('v'), ctrl),
        (LogicalKey::Char('d'), ctrl),
        (LogicalKey::Char('z'), ctrl),
        (LogicalKey::Char('y'), ctrl),
    ] {
        assert_eq!(
            key(&mut engine, &mut store, logical, mods)
                .last_apply_outcome()
                .cloned(),
            Some(ApplyOutcome::Rejected(CommitError::ReadOnly))
        );
    }
    engine.set_tool_mode(ToolMode::Connect);
    let denied = dispatch(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown(sample(CARD_POINT, 2.0)),
    );
    assert_eq!(
        denied.last_apply_outcome().cloned(),
        Some(ApplyOutcome::Rejected(CommitError::ReadOnly))
    );
    engine.set_tool_mode(ToolMode::Select);
    dispatch(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown(sample(ViewPoint::new(535.0, 150.0), 3.0)),
    );
    dispatch(
        &mut engine,
        &mut store,
        CanvasInput::PointerUp(sample(ViewPoint::new(535.0, 150.0), 3.01)),
    );
    assert!(engine.view().selection().nodes.contains(&b));
    let camera = ViewportTransform::new(CanvasPoint::new(10.0, 15.0), 1.5).unwrap();
    assert!(engine.set_viewport(camera).redraw);
    assert_eq!(engine.viewport(), camera);
    assert_eq!(store.graph(), &snapshot);
    assert_eq!(store.revisions(), revision);
    assert!(store.can_undo() && store.can_redo());
}

#[test]
fn reference_cycle_preview_and_commit_share_the_same_policy() {
    let mut graph = Graph::<(), (), ()>::new();
    let a = graph.add_node(card(100.0, 100.0));
    let b = graph.add_node(card(430.0, 100.0));
    graph.add_edge(Edge::between_nodes(a, b).with_kind(EdgeKind::Reference));
    let mut policy = GraphPolicy::default().with_cycles(false);
    policy.enforce_cycles_on_reference = true;
    let mut store = GraphStore::new(graph).with_policy(policy);
    let mut engine = CanvasEngine::new(CanvasProfile::spatial_hypertext());
    engine.set_tool_mode(ToolMode::Connect);
    dispatch(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown(sample(ViewPoint::new(490.0, 140.0), 0.0)),
    );
    dispatch(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove(sample(CARD_POINT, 0.1)),
    );
    let (target, decision) = engine
        .presentation(&store)
        .connection_preview
        .unwrap()
        .target
        .unwrap();
    assert_eq!(target.node, a);
    assert_eq!(
        decision,
        ConnectionDecision::Rejected(ConnectionRejection::CycleDetected)
    );
    let released = dispatch(
        &mut engine,
        &mut store,
        CanvasInput::PointerUp(sample(CARD_POINT, 0.2)),
    );
    assert_eq!(
        released.last_apply_outcome().cloned(),
        Some(ApplyOutcome::Rejected(CommitError::ConnectionRejected(
            ConnectionRejection::CycleDetected
        )))
    );
    let direct = ChangeBatch::new(vec![GraphChange::Connect {
        source: b,
        source_anchor: EdgeAnchor::default(),
        target: a,
        target_anchor: target.anchor,
        kind: EdgeKind::Reference,
    }]);
    assert_eq!(
        store.apply_change_batch(&direct),
        ApplyOutcome::Rejected(CommitError::ConnectionRejected(
            ConnectionRejection::CycleDetected
        ))
    );
    assert_eq!(store.graph().edges.len(), 1);
    assert!(!store.can_undo());
}

#[test]
fn modifiers_and_resized_viewport_survive_auto_pan_and_release() {
    let mut graph = Graph::<(), (), ()>::new();
    let node = graph.add_node(card(100.0, 100.0));
    let mut store = GraphStore::new(graph);
    let mut profile = CanvasProfile::workflow();
    profile.gestures.grid_snap = Some(CanvasSize::new(40.0, 40.0));
    profile.gestures.alignment_snap_px = None;
    let mut engine = CanvasEngine::new(profile);
    let mut moving = sample(ViewPoint::new(494.0, 221.0), 0.1);
    moving.viewport_size = ViewSize::new(500.0, 350.0);
    moving.modifiers = ModifiersState::new(true, true, false, false, false);
    dispatch(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown(sample(CARD_POINT, 0.0)),
    );
    let moved = dispatch(&mut engine, &mut store, CanvasInput::PointerMove(moving));
    assert!(moved.needs_tick);
    let tick = dispatch(&mut engine, &mut store, CanvasInput::Tick { dt_secs: 0.05 });
    assert!(tick.needs_tick && tick.redraw && engine.viewport().pan.x < 0.0);
    let drag = engine.presentation(&store).drag_delta;
    assert_eq!(
        drag.y, 0.0,
        "Shift keeps the horizontal drag axis locked across ticks"
    );
    let expected_x = 100.0 + moving.view_pos.x - CARD_POINT.x - engine.viewport().pan.x;
    assert!(
        (100.0 + drag.x - expected_x).abs() < 1e-3,
        "Alt disables grid snapping across ticks"
    );
    moving.timestamp_secs = 0.2;
    moving.view_pos.x += 1.0;
    let released = dispatch(&mut engine, &mut store, CanvasInput::PointerUp(moving));
    assert!(matches!(
        released.last_apply_outcome().cloned(),
        Some(ApplyOutcome::Applied(_))
    ));
    let result = store.graph().nodes[&node].pos;
    assert!((result.x - expected_x - 1.0).abs() < 1e-3);
    assert_eq!(result.y, 100.0);
    assert!(!released.needs_tick);
}

#[test]
fn pointer_cancel_and_focus_loss_do_not_finish_a_reconnect() {
    let mut graph = Graph::<(), (), ()>::new();
    let a = graph.add_node(card(100.0, 100.0));
    let b = graph.add_node(card(460.0, 100.0));
    let edge = graph.add_edge(Edge::between_nodes(a, b));
    let mut store = GraphStore::new(graph);
    let mut profile = CanvasProfile::workflow();
    profile.connection.empty_wire_drop = EmptyWireDropPolicy::Disconnect;
    let mut engine = CanvasEngine::new(profile);
    select_edge(&mut engine, &store, edge);
    for cancel in [CanvasInput::PointerCancel, CanvasInput::FocusLost] {
        let knob = frame(&mut engine, &store).reconnect_knobs()[0].screen_pos;
        let outside = sample(ViewPoint::new(350.0, 300.0), 0.1);
        dispatch(
            &mut engine,
            &mut store,
            CanvasInput::PointerDown(sample(knob, 0.0)),
        );
        dispatch(&mut engine, &mut store, CanvasInput::PointerMove(outside));
        assert_eq!(
            engine
                .presentation(&store)
                .connection_preview
                .unwrap()
                .reconnecting_edge,
            Some(edge)
        );
        let canceled = dispatch(&mut engine, &mut store, cancel);
        assert_eq!(canceled.capture, PointerCaptureEffect::Release);
        assert!(canceled.last_apply_outcome().cloned().is_none());
        let stale_up = dispatch(&mut engine, &mut store, CanvasInput::PointerUp(outside));
        assert_eq!(stale_up.capture, PointerCaptureEffect::NoChange);
        assert!(stale_up.last_apply_outcome().cloned().is_none());
        assert!(store.graph().edges.contains_key(&edge) && !store.can_undo());
    }
}

#[test]
fn pending_resize_and_bend_do_not_commit_until_the_threshold_or_double_release() {
    let mut graph = Graph::<(), (), ()>::new();
    let auto =
        graph.add_node(Node::new("auto", CanvasPoint::new(100.0, 100.0), ()).with_resizable(true));
    let b = graph.add_node(card(560.0, 160.0));
    let route = EdgeRoute::orthogonal().with_center(Some(CanvasPoint::new(450.0, 153.0)));
    let edge = graph.add_edge(Edge::between_nodes(auto, b).with_route(route));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::new(CanvasProfile::workflow());
    engine.select_node(&store, Some(auto));
    let resize = frame(&mut engine, &store)
        .resize_handles()
        .iter()
        .find(|handle| handle.handle == ResizeHandle::BottomRight)
        .unwrap()
        .screen_pos;
    dispatch(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown(sample(resize, 0.0)),
    );
    dispatch(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove(sample(ViewPoint::new(resize.x + 3.0, resize.y), 0.1)),
    );
    assert!(engine.presentation(&store).resizing_node.is_none());
    dispatch(
        &mut engine,
        &mut store,
        CanvasInput::PointerUp(sample(resize, 0.2)),
    );
    assert_eq!(store.graph().nodes[&auto].sizing, NodeSizing::auto());
    assert!(!store.can_undo());

    select_edge(&mut engine, &store, edge);
    let bend = frame(&mut engine, &store).bend_handles()[0].screen_pos;
    dispatch(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown(sample(bend, 1.0)),
    );
    dispatch(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove(sample(ViewPoint::new(bend.x + 3.0, bend.y), 1.04)),
    );
    assert!(engine.presentation(&store).bending_edge.is_none());
    let first = dispatch(
        &mut engine,
        &mut store,
        CanvasInput::PointerUp(sample(bend, 1.1)),
    );
    assert!(first.last_apply_outcome().cloned().is_none());
    let second_press = dispatch(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown(sample(bend, 1.2)),
    );
    assert!(second_press.last_apply_outcome().cloned().is_none());
    assert_eq!(store.graph().edges[&edge].route, route);
    let mut overlay = InputContext::default();
    overlay.over_overlay = Some(OverlayId::new(1));
    let intercepted = engine.dispatch(
        &mut store,
        CanvasInput::PointerUp(sample(bend, 1.3)),
        overlay,
    );
    assert!(intercepted.last_apply_outcome().cloned().is_none());
    assert_eq!(store.graph().edges[&edge].route, route);
    for (time, pressed) in [(1.4, true), (1.45, false), (1.5, true)] {
        let sample = sample(bend, time);
        let input = if pressed {
            CanvasInput::PointerDown(sample)
        } else {
            CanvasInput::PointerUp(sample)
        };
        assert!(
            dispatch(&mut engine, &mut store, input)
                .last_apply_outcome()
                .cloned()
                .is_none()
        );
    }
    let second_release = dispatch(
        &mut engine,
        &mut store,
        CanvasInput::PointerUp(sample(bend, 1.55)),
    );
    assert!(matches!(
        second_release.last_apply_outcome().cloned(),
        Some(ApplyOutcome::Applied(_))
    ));
    assert_eq!(store.graph().edges[&edge].route.center(), None);
    assert!(store.undo() && !store.can_undo());
    assert_eq!(store.graph().edges[&edge].route, route);
}

#[test]
fn non_draggable_clicks_toggle_and_double_clicks_require_matching_completed_releases() {
    let mut graph = Graph::<(), (), ()>::new();
    let mut fixed = card(100.0, 100.0);
    fixed.draggable = Some(false);
    let card = graph.add_node(fixed);
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    let mut toggle = sample(CARD_POINT, 0.0);
    toggle.modifiers.secondary = true;
    let down = dispatch(&mut engine, &mut store, CanvasInput::PointerDown(toggle));
    assert_eq!(
        down.capture,
        PointerCaptureEffect::Capture(PointerButton::Left)
    );
    toggle.timestamp_secs += 0.05;
    let up = dispatch(&mut engine, &mut store, CanvasInput::PointerUp(toggle));
    assert!(
        up.events
            .iter()
            .any(|event| matches!(event, CanvasEvent::NodeClicked { node, .. } if *node == card))
    );
    assert!(engine.view().selection().nodes.contains(&card));
    toggle.timestamp_secs += 0.1;
    let down = dispatch(&mut engine, &mut store, CanvasInput::PointerDown(toggle));
    assert!(
        !down
            .events
            .iter()
            .any(|event| matches!(event, CanvasEvent::NodeDoubleClicked { .. }))
    );
    toggle.timestamp_secs += 0.05;
    let up = dispatch(&mut engine, &mut store, CanvasInput::PointerUp(toggle));
    assert!(up.events.iter().any(
        |event| matches!(event, CanvasEvent::NodeDoubleClicked { node, .. } if *node == card)
    ));
    assert!(!engine.view().selection().nodes.contains(&card));

    let background = ViewPoint::new(700.0, 280.0);
    let first = sample(background, 1.0);
    dispatch(&mut engine, &mut store, CanvasInput::PointerDown(first));
    dispatch(&mut engine, &mut store, CanvasInput::PointerUp(first));
    let mut dragged = sample(background, 1.1);
    dragged.click_count = 2;
    dispatch(&mut engine, &mut store, CanvasInput::PointerDown(dragged));
    dispatch(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove(sample(ViewPoint::new(725.0, 290.0), 1.2)),
    );
    let released = dispatch(&mut engine, &mut store, CanvasInput::PointerUp(dragged));
    assert!(
        released
            .events
            .iter()
            .all(|event| !matches!(event, CanvasEvent::CanvasDoubleClicked { .. }))
    );
    for (press, release, double) in [(2.0, 2.01, false), (2.1, 2.11, true)] {
        dispatch(
            &mut engine,
            &mut store,
            CanvasInput::PointerDown(sample(background, press)),
        );
        let released = dispatch(
            &mut engine,
            &mut store,
            CanvasInput::PointerUp(sample(background, release)),
        );
        assert_eq!(
            released
                .events
                .iter()
                .any(|event| matches!(event, CanvasEvent::CanvasDoubleClicked { .. })),
            double
        );
    }
    assert!(!store.can_undo());
}

#[test]
fn edit_request_allows_shortcuts_until_mount_and_exits_when_the_node_leaves_scope() {
    let mut graph = Graph::<(), (), ()>::new();
    let parent = graph.add_node(card(430.0, 100.0));
    let node = graph.add_node(card(100.0, 100.0).with_branch_parent(parent, 0));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::new(CanvasProfile::workflow());
    engine.select_node(&store, Some(node));
    let none = ModifiersState::default();
    let request = key(&mut engine, &mut store, LogicalKey::F2, none);
    assert_eq!(request.events, [CanvasEvent::EditRequested(node)]);
    assert_eq!(engine.editing_node(), None);
    assert!(matches!(
        key(
            &mut engine,
            &mut store,
            LogicalKey::ArrowRight,
            ModifiersState::new(true, false, false, false, false)
        )
        .last_apply_outcome()
        .cloned(),
        Some(ApplyOutcome::Applied(_))
    ));
    assert!(store.undo());
    engine.sync(&store);

    engine.set_editing_node(Some(node));
    assert_eq!(engine.editing_node(), Some(node));
    assert!(!key(&mut engine, &mut store, LogicalKey::Delete, none).consumed);
    assert!(store.graph().nodes.contains_key(&node));
    assert!(key(&mut engine, &mut store, LogicalKey::Escape, none).consumed);
    assert_eq!(engine.editing_node(), None);
    engine.set_editing_node(Some(node));
    let card_bounds = ViewRect::new(ViewPoint::new(100.0, 100.0), ViewSize::new(160.0, 80.0));
    let editor = ViewRect::new(ViewPoint::new(100.0, 200.0), ViewSize::new(160.0, 30.0));
    engine.register_overlay(OverlayId::new(1), editor, Some((node, card_bounds)));
    dispatch(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown(sample(ViewPoint::new(140.0, 215.0), 1.0)),
    );
    assert_eq!(engine.editing_node(), Some(node));
    let outside = sample(ViewPoint::new(490.0, 140.0), 0.0);
    dispatch(&mut engine, &mut store, CanvasInput::PointerDown(outside));
    dispatch(&mut engine, &mut store, CanvasInput::PointerUp(outside));
    assert_eq!(engine.editing_node(), None);

    engine.set_editing_node(Some(node));
    assert!(engine.set_focus_root(&store, Some(parent)));
    assert_eq!(engine.editing_node(), None);
    assert!(engine.set_focus_root(&store, None));
    engine.set_editing_node(Some(parent));
    assert!(engine.set_view_collapsed(&store, parent, Some(true)));
    assert_eq!(engine.editing_node(), None);
    assert!(engine.set_view_collapsed(&store, parent, Some(false)));
    engine.set_editing_node(Some(node));
    assert!(engine.set_view_collapsed(&store, parent, Some(true)));
    assert_eq!(engine.editing_node(), None);
    engine.select_node(&store, Some(node));
    assert!(
        key(&mut engine, &mut store, LogicalKey::Delete, none)
            .last_apply_outcome()
            .cloned()
            .is_none()
    );
    assert!(store.graph().nodes.contains_key(&node));

    assert!(engine.set_view_collapsed(&store, parent, None));
    engine.set_editing_node(Some(node));
    store
        .mutate(|graph| graph.nodes.get_mut(&node).unwrap().hidden = true)
        .unwrap();
    engine.sync(&store);
    assert_eq!(engine.editing_node(), None);
    assert!(store.undo());
    engine.sync(&store);
    engine.set_editing_node(Some(node));
    assert!(matches!(
        engine.command(
            &mut store,
            vec![GraphChange::Delete {
                nodes: vec![node],
                edges: vec![]
            }]
        ),
        ApplyOutcome::Applied(_)
    ));
    assert_eq!(engine.editing_node(), None);
}

#[test]
fn text_drag_policy_arbitrates_native_selection_and_canvas_capture() {
    for (text, alt, editing, tool, expected) in [
        (
            TextDragPolicy::SelectText,
            false,
            false,
            ToolMode::Select,
            false,
        ),
        (
            TextDragPolicy::DragCardUnlessEditing,
            false,
            false,
            ToolMode::Select,
            true,
        ),
        (
            TextDragPolicy::DragCardUnlessEditing,
            false,
            true,
            ToolMode::Select,
            false,
        ),
        (
            TextDragPolicy::SelectWithModifier,
            false,
            false,
            ToolMode::Select,
            true,
        ),
        (
            TextDragPolicy::SelectWithModifier,
            true,
            false,
            ToolMode::Select,
            false,
        ),
        (
            TextDragPolicy::SelectText,
            false,
            false,
            ToolMode::Hand,
            true,
        ),
    ] {
        let mut graph = Graph::<(), (), ()>::new();
        let node = graph.add_node(card(100.0, 100.0));
        let mut store = GraphStore::new(graph);
        let mut profile = CanvasProfile::spatial_hypertext();
        profile.text = text;
        let mut engine = CanvasEngine::new(profile);
        engine.sync(&store);
        engine.set_tool_mode(tool);
        if editing {
            engine.set_editing_node(Some(node));
        }
        let mut sample = sample(CARD_POINT, 0.0);
        sample.modifiers.alt = alt;
        let mut context = InputContext::default();
        context.over_selectable_text = true;
        context.has_text_selection = true;
        let effects = engine.dispatch(&mut store, CanvasInput::PointerDown(sample), context);
        assert_eq!(
            effects.suppress_text_selection, expected,
            "{text:?}, {alt}, {editing}, {tool:?}"
        );
        assert_eq!(effects.clear_text_selection, expected);
        assert_eq!(engine.captured_button().is_some(), expected);
    }
}

#[test]
fn switching_documents_clears_editor_external_drag_and_both_animations() {
    let mut a = Graph::new();
    let id = a.add_node(card(100.0, 100.0));
    let mut b = Graph::new();
    b.add_node(card(100.0, 100.0).with_id(id));
    let mut first = GraphStore::new(a);
    let mut second = GraphStore::new(b);
    let mut engine = CanvasEngine::default();
    engine.sync(&first);
    engine.set_editing_node(Some(id));
    let snapshot = engine.capture_layout_snapshot(&first);
    first
        .move_nodes([(id, CanvasPoint::new(450.0, 200.0))])
        .unwrap();
    engine.animate_layout_from(&snapshot, &first);
    let external = sample(ViewPoint::new(550.0, 230.0), 0.0);
    dispatch(
        &mut engine,
        &mut first,
        CanvasInput::ExternalDrag(ExternalDragInput::Enter {
            payload_id: "card".into(),
            sample: external,
        }),
    );
    assert!(engine.presentation(&first).drop_preview.is_some());
    engine.animate_viewport_to(
        ViewportTransform::new(CanvasPoint::new(20.0, 30.0), 2.0).unwrap(),
        ViewportTransition::FAST,
    );
    assert!(engine.needs_tick());
    let old = engine.begin_frame(&first, SIZE);
    let current = engine.begin_frame(&second, SIZE);
    assert_ne!(old.document(), current.document());
    assert_eq!(engine.editing_node(), None);
    assert!(!engine.needs_tick());
    let effects = dispatch(
        &mut engine,
        &mut second,
        CanvasInput::ExternalDrag(ExternalDragInput::Drop(external)),
    );
    assert!(effects.events.is_empty() && effects.last_apply_outcome().cloned().is_none());
    assert!(!second.can_undo());
}

#[test]
fn a_domain_drop_handler_commits_with_reparenting_and_undoes_in_one_step() {
    let mut graph = Graph::<(), (), ()>::new();
    let child = graph.add_node(card(100.0, 100.0));
    let branch_descendant = graph.add_node(card(120.0, 290.0).with_branch_parent(child, 0));
    let parent = graph.add_node(card(460.0, 100.0));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    let badge = sample(ViewPoint::new(410.0, 140.0), 0.2);
    let document = store.graph().id;
    let start_revision = store.revisions();
    dispatch(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown(sample(CARD_POINT, 0.0)),
    );
    dispatch(&mut engine, &mut store, CanvasInput::PointerMove(badge));
    let preview = engine.presentation(&store);
    assert!(!preview.dragging_nodes.contains(&branch_descendant));
    assert!(preview.drop_preview.unwrap().badge_rect.is_some());
    let effects = engine.dispatch_with_drop_handler(&mut store, CanvasInput::PointerUp(badge), InputContext::default(), |source, _, request| {
        assert!(matches!(request.preview.intent, jellyflow::DropIntent::AsChild { parent: id, .. } if id == parent));
        let mut batch = request.default_batch;
        assert_eq!(batch.source_id, Some(document));
        assert_eq!(batch.expected_topology_rev, Some(start_revision.topology));
        assert_eq!(batch.expected_geometry_rev, Some(start_revision.geometry));
        batch.changes.push(GraphChange::Connect {
            source: parent, source_anchor: EdgeAnchor::default(),
            target: child, target_anchor: EdgeAnchor::default(), kind: EdgeKind::Reference,
        });
        DropCommitOutcome::from_apply(source.apply_change_batch(&batch), true)
    });
    assert_eq!(
        effects
            .events
            .iter()
            .filter(|evt| matches!(evt, CanvasEvent::DropCommitted { .. }))
            .count(),
        1
    );
    let Some(ApplyOutcome::Applied(receipt)) = effects.last_apply_outcome().cloned() else {
        panic!("missing receipt");
    };
    assert_eq!(receipt.delta.added_edges.len(), 1);
    assert!(receipt.delta.hierarchy_changed);
    assert_eq!(store.graph().nodes[&child].branch_parent, Some(parent));
    assert_eq!(
        store.graph().nodes[&branch_descendant].pos,
        CanvasPoint::new(120.0, 290.0)
    );
    assert!(store.undo() && !store.can_undo());
    assert!(store.graph().edges.is_empty());
    assert_eq!(store.graph().nodes[&child].branch_parent, None);
    assert_eq!(
        store.graph().nodes[&child].pos,
        CanvasPoint::new(100.0, 100.0)
    );

    dispatch(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown(sample(CARD_POINT, 1.0)),
    );
    dispatch(&mut engine, &mut store, CanvasInput::PointerMove(badge));
    let rejected = engine.dispatch_with_drop_handler(
        &mut store,
        CanvasInput::PointerUp(badge),
        InputContext::default(),
        |_, _, _| {
            DropCommitOutcome::Rejected(CommitError::Validation("domain rejected drop".into()))
        },
    );
    assert!(matches!(
        rejected.last_apply_outcome().cloned(),
        Some(ApplyOutcome::Rejected(CommitError::Validation(_)))
    ));
    assert!(
        rejected
            .events
            .iter()
            .all(|evt| !matches!(evt, CanvasEvent::DropCommitted { .. }))
    );
    assert!(store.can_redo() && !store.can_undo());
}

#[test]
fn empty_paste_preserves_selection_revisions_and_redraw_state() {
    let mut graph = Graph::<(), (), ()>::new();
    let id = graph.add_node(card(100.0, 100.0));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    engine.select_node(&store, Some(id));
    let revisions = store.revisions();
    let pasted = key(
        &mut engine,
        &mut store,
        LogicalKey::Char('v'),
        ModifiersState::new(false, false, true, false, true),
    );
    assert_eq!(
        pasted.last_apply_outcome().cloned(),
        Some(ApplyOutcome::Noop)
    );
    assert!(pasted.events.is_empty() && !pasted.redraw && !pasted.needs_tick);
    assert!(engine.view().selection().nodes.contains(&id));
    assert_eq!(store.revisions(), revisions);
    assert!(!store.can_undo());
}

#[test]
fn keyboard_commands_report_clipboard_results_and_one_final_visible_selection() {
    let mut graph = Graph::new();
    let root = graph.add_node(card(100.0, 100.0));
    let child = graph.add_node(card(340.0, 100.0).with_branch_parent(root, 0));
    let grandchild = graph.add_node(card(580.0, 100.0).with_branch_parent(child, 0));
    graph.add_edge(Edge::between_nodes(child, grandchild));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    assert!(engine.set_focus_root(&store, Some(root)));
    assert!(
        matches!(engine.take_pending_effects().events.as_slice(),[CanvasEvent::FocusRootChanged {root:Some(id),origin:jellyflow::ChangeOrigin::Programmatic}] if *id==root)
    );
    let mut selection = Selection::default();
    selection.nodes.extend([child, grandchild]);
    engine.set_selection(&store, selection.clone());
    let command = ModifiersState::new(false, false, true, false, true);
    let redo = ModifiersState::new(true, false, true, false, true);
    let expect_empty_selection_event = |event: &CanvasEffects| {
        let selections: Vec<_> = event
            .events
            .iter()
            .filter_map(|event| match event {
                CanvasEvent::SelectionChanged { selection, .. } => Some(selection),
                _ => None,
            })
            .collect();
        assert_eq!(selections, [&Selection::default()]);
    };
    let copy = key(&mut engine, &mut store, LogicalKey::Char('c'), command);
    assert_eq!(copy.events, [CanvasEvent::ClipboardCopied]);
    let duplicate = key(&mut engine, &mut store, LogicalKey::Char('d'), command);
    assert_eq!(duplicate.events.iter().filter(|event| matches!(event, CanvasEvent::ClipboardPasted { nodes, edges } if nodes.len() == 2 && edges.len() == 1)).count(), 1);
    assert!(engine.view().selection().is_empty());
    expect_empty_selection_event(&duplicate);

    let paste = key(&mut engine, &mut store, LogicalKey::Char('v'), command);
    assert!(
        matches!(paste.events.as_slice(), [CanvasEvent::ClipboardPasted { nodes, edges }] if nodes.len() == 2 && edges.len() == 1)
    );
    assert!(engine.view().selection().is_empty());

    assert!(engine.set_focus_root(&store, None));
    let pasted = match &paste.events[0] {
        CanvasEvent::ClipboardPasted { nodes, .. } => nodes[0],
        event => panic!("unexpected event: {event:?}"),
    };
    engine.select_node(&store, Some(pasted));
    expect_empty_selection_event(&key(
        &mut engine,
        &mut store,
        LogicalKey::Char('z'),
        command,
    ));
    assert!(engine.view().selection().is_empty());

    engine.select_node(&store, Some(grandchild));
    expect_empty_selection_event(&key(
        &mut engine,
        &mut store,
        LogicalKey::Delete,
        ModifiersState::default(),
    ));
    assert!(!store.graph().nodes.contains_key(&grandchild));
    key(&mut engine, &mut store, LogicalKey::Char('z'), command);
    engine.select_node(&store, Some(grandchild));
    expect_empty_selection_event(&key(&mut engine, &mut store, LogicalKey::Char('z'), redo));
    assert!(!store.graph().nodes.contains_key(&grandchild));
    assert!(engine.view().selection().is_empty());
}

#[test]
fn primary_press_suppression_follows_canvas_ownership_over_native_children() {
    for (tool, use_space, child, text, point, canvas_owned) in [
        (ToolMode::Select, false, false, false, CARD_POINT, true),
        (
            ToolMode::Select,
            false,
            false,
            false,
            ViewPoint::new(60.0, 300.0),
            true,
        ),
        (ToolMode::Select, false, true, false, CARD_POINT, false),
        (ToolMode::Select, false, false, true, CARD_POINT, false),
        (ToolMode::Select, true, true, false, CARD_POINT, true),
        (ToolMode::Select, true, false, true, CARD_POINT, true),
        (ToolMode::Hand, false, true, false, CARD_POINT, true),
        (ToolMode::Hand, false, false, true, CARD_POINT, true),
        (ToolMode::Cut, false, true, false, CARD_POINT, true),
        (ToolMode::Cut, false, false, true, CARD_POINT, true),
        (ToolMode::Lasso, false, true, false, CARD_POINT, true),
        (ToolMode::Lasso, false, false, true, CARD_POINT, true),
    ] {
        let mut graph = Graph::new();
        graph.add_node(card(100.0, 100.0));
        let mut store = GraphStore::new(graph);
        let mut engine = CanvasEngine::new(CanvasProfile::workflow());
        engine.set_tool_mode(tool);
        if use_space {
            key(
                &mut engine,
                &mut store,
                LogicalKey::Space,
                ModifiersState::default(),
            );
        }
        let mut context = InputContext::default();
        context.has_text_selection = true;
        context.over_selectable_text = text;
        context.over_interactive_child = child;
        let effects = engine.dispatch(
            &mut store,
            CanvasInput::PointerDown(sample(point, 1.0)),
            context,
        );
        assert_eq!(
            effects.consumed, canvas_owned,
            "{tool:?}, space={use_space}, child={child}, text={text}"
        );
        assert_eq!(effects.suppress_text_selection, canvas_owned);
        assert_eq!(effects.clear_text_selection, canvas_owned);
        assert_eq!(engine.captured_button().is_some(), canvas_owned);
    }
}

#[test]
fn becoming_read_only_cancels_active_drag_at_frame_boundary() {
    let mut graph = Graph::<(), (), ()>::new();
    let node = graph.add_node(card(100.0, 100.0));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::new(CanvasProfile::workflow());
    dispatch(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown(sample(CARD_POINT, 0.0)),
    );
    let to = sample(ViewPoint::new(220.0, 200.0), 0.1);
    dispatch(&mut engine, &mut store, CanvasInput::PointerMove(to));
    assert!(engine.presentation(&store).dragging_nodes.contains(&node));
    store.set_policy(GraphPolicy::read_only());
    assert!(!frame(&mut engine, &store).presentation.has_active_gesture());
    let effects = dispatch(&mut engine, &mut store, CanvasInput::PointerUp(to));
    assert_eq!(effects.capture, PointerCaptureEffect::Release);
    assert!(effects.last_apply_outcome().cloned().is_none());
    assert_eq!(
        store.graph().nodes[&node].pos,
        CanvasPoint::new(100.0, 100.0)
    );
}

mod hardening;

mod audit_regressions {
    use super::*;
    use jellyflow::{CanvasRect, CanvasView, GraphSource, NodeLod};
    fn command() -> ModifiersState {
        ModifiersState::new(false, false, true, false, true)
    }
    #[test]
    fn native_text_copy_and_cut_leave_graph_and_clipboard_untouched() {
        let mut graph: Graph = Graph::new();
        let id = graph.add_node(card(100., 100.));
        let mut store = GraphStore::new(graph);
        let mut engine = CanvasEngine::default();
        engine.select_node(&store, Some(id));
        let mut ctx = InputContext::default();
        ctx.has_keyboard_focus = true;
        ctx.has_text_selection = true;
        for ch in ['c', 'x'] {
            let effects = engine.dispatch(
                &mut store,
                CanvasInput::Key(KeySample::new(LogicalKey::Char(ch), command())),
                ctx,
            );
            assert!(!effects.consumed && effects.events.is_empty());
            assert!(store.node(id).is_some() && !store.has_clipboard() && !store.can_undo());
        }
    }

    #[test]
    fn same_id_switches_clear_view_state_and_reject_old_reveal() {
        let mut graph: Graph = Graph::new();
        let a = graph.add_node(card(100., 100.).with_is_container(true));
        let b = graph.add_node(card(2000., 100.).with_container(a).with_branch_parent(a, 0));
        let measured = graph.add_node(Node::new("auto", CanvasPoint::default(), ()));
        let mut store = GraphStore::new(graph.clone());
        let other = GraphStore::new(graph.clone());
        let mut view = CanvasView::new();
        view.sync_graph(&store);
        for (from, to) in [
            (&store as &dyn GraphSource, &graph as &dyn GraphSource),
            (&graph, &other),
        ] {
            assert!(view.set_node_geometry(
                from,
                measured,
                CanvasRect::new(CanvasPoint::default(), CARD),
                None,
                jellyflow::MeasurementKind::Canonical
            ));
            view.selection_mut().select_node(a, SelectionMode::Replace);
            view.set_container_hull(a, Some(jellyflow::HullOptions::new(10., 5.)));
            view.set_view_collapsed(from, a, Some(true));
            view.sync_graph(to);
            assert!(view.selection().nodes.is_empty() && !view.is_collapsed(a));
            assert!(view.container_hull(a).is_none());
            assert!(view.node_size(measured).is_none());
        }
        let mut engine = CanvasEngine::default();
        frame(&mut engine, &store);
        let plan = engine
            .plan_reveal(
                &store,
                jellyflow::RevealTarget::Node(b),
                SIZE,
                jellyflow::RevealOptions::default(),
            )
            .unwrap();
        assert!(plan.moved);
        store.reload_graph(graph).unwrap();
        assert!(!engine.apply_reveal(&store, &plan, None).redraw);
        engine.set_viewport(plan.target_viewport);
        engine.restore_reveal(&store, &plan.restore, None);
        assert_eq!(engine.viewport(), plan.target_viewport);
    }

    #[test]
    fn published_hits_require_current_label_keys_and_native_layout() {
        let mut graph: Graph = Graph::new();
        let a = graph.add_node(card(100., 100.));
        let b = graph.add_node(card(600., 100.));
        let edge = graph.add_edge(Edge::between_nodes(a, b).with_label("text"));
        let mut store = GraphStore::new(graph);
        let rect = ViewRect::new(ViewPoint::new(315., 325.), ViewSize::new(50., 35.));
        for case in 0..4 {
            let mut engine = CanvasEngine::default();
            let mut f = frame(&mut engine, &store);
            let mut hits = jellyflow::FrameHits::default();
            hits.push_label(edge, 2, Some(rect));
            hits.push_label(edge, 1, None);
            hits.push_label(edge, 0, Some(rect));
            assert!(engine.publish_frame_hits(&mut f, hits.clone()));
            assert_eq!(f.hit_plan.all_edge_label_bounds(), &[(edge, rect)]);
            assert_eq!(engine.edge_label_bounds_at(edge, 2), None);
            assert_eq!(engine.edge_label_bounds(edge), Some(rect));
            hits.push_adornment(a, 7, rect);
            assert!(engine.publish_frame_hits(&mut f, hits));
            match case {
                0 => engine.select_node(&store, Some(a)),
                1 => engine.set_editing_node(Some(a)),
                2 => {
                    engine.set_node_lod_override(a, Some(NodeLod::Compact));
                }
                _ => {
                    let mut settings = engine.profile().scene;
                    settings.compact_zoom = Some(1.2);
                    engine.set_scene_settings(settings);
                }
            }
            let p = rect.center().unwrap();
            dispatch(
                &mut engine,
                &mut store,
                CanvasInput::PointerMove(sample(p, 0.)),
            );
            assert_eq!(engine.edge_label_bounds(edge), None);
            assert!(!matches!(
                engine.hit_plan().unwrap().pick(engine.view(), &store, p),
                jellyflow::HitTarget::NodeAdornment(..)
            ));
        }
    }

    #[test]
    fn splice_dissolve_preserves_all_labels_through_history() {
        let mut graph: Graph = Graph::new();
        let [a, b, c] = [0., 300., 600.].map(|x| graph.add_node(card(x, 100.)));
        let original = Edge::between_nodes(a, c)
            .with_label("primary")
            .with_label_progress(0.3)
            .with_extra_label(jellyflow::EdgeLabel::new("second"));
        let id = graph.add_edge(original.clone());
        let mut store = GraphStore::new(graph);
        store
            .splice_node_onto_edge(id, b, EdgeAnchor::default(), EdgeAnchor::default())
            .unwrap();
        let bridge = store.dissolve_node(b).unwrap()[0];
        for _ in 0..2 {
            let edge = &store.graph().edges[&bridge];
            assert_eq!(edge.label, original.label);
            assert_eq!(edge.label_placement, original.label_placement);
            assert_eq!(edge.extra_labels, original.extra_labels);
            assert!(store.undo() && store.redo());
        }
    }

    #[test]
    fn select_all_then_fold_targets_only_first_selected_branch() {
        let mut graph: Graph = Graph::new();
        let mut parent = None;
        for i in 1..=512 {
            let mut node = card(0., 0.).with_id(jellyflow::NodeId::from_u64(i));
            if let Some(id) = parent {
                node = node.with_branch_parent(id, 0);
            }
            parent = Some(graph.add_node(node));
        }
        let mut store = GraphStore::new(graph);
        let mut engine = CanvasEngine::new(CanvasProfile::mindmap());
        key(&mut engine, &mut store, LogicalKey::Char('a'), command());
        assert_eq!(engine.view().selection().nodes.len(), 512);
        key(
            &mut engine,
            &mut store,
            LogicalKey::Char('f'),
            ModifiersState::default(),
        );
        assert!(engine.view().is_collapsed(jellyflow::NodeId::from_u64(1)));
        assert!(!engine.view().is_collapsed(jellyflow::NodeId::from_u64(2)));
    }

    #[test]
    fn hull_offscreen_owner_is_painted_and_selected_by_contour() {
        for tool in [ToolMode::Select, ToolMode::Lasso] {
            let mut graph: Graph = Graph::new();
            let owner = graph.add_node(card(-4000., 100.).with_is_container(true).with_z_index(-1));
            graph.add_node(card(200., 200.).with_container(owner));
            let mut store = GraphStore::new(graph);
            let mut engine = CanvasEngine::new(CanvasProfile::workflow());
            engine.set_tool_mode(tool);
            frame(&mut engine, &store);
            assert!(engine.set_container_hull(owner, Some(jellyflow::HullOptions::new(30., 25.))));
            let f = frame(&mut engine, &store);
            assert!(f.backdrop_nodes.iter().any(|n| n.id == owner));
            for (end, expected) in [(173., false), (440., true)] {
                let p = |x, y| sample(ViewPoint::new(x, y), 1.);
                dispatch(
                    &mut engine,
                    &mut store,
                    CanvasInput::PointerDown(p(130., 130.)),
                );
                for (x, y) in [(end, 130.), (end, end), (130., end)] {
                    dispatch(&mut engine, &mut store, CanvasInput::PointerMove(p(x, y)));
                }
                let up = if tool == ToolMode::Lasso {
                    p(130., 130.)
                } else {
                    p(end, end)
                };
                dispatch(&mut engine, &mut store, CanvasInput::PointerUp(up));
                assert_eq!(
                    engine.view().selection().nodes.contains(&owner),
                    expected,
                    "{tool:?}"
                );
            }
        }
    }
}

#[test]
fn sideless_connect_preserves_floating_strategy_on_both_ends() {
    use jellyflow::{FloatingStrategy::*, NodeConnectAnchorMode};
    for strategy in [HorizontalAuto, VerticalAuto, RectIntersection] {
        for programmatic in [true, false] {
            let mut graph: Graph = Graph::new();
            let a = graph.add_node(card(100., 100.));
            let b = graph.add_node(card(430., 240.));
            let mut store = GraphStore::new(graph);
            let mut profile = CanvasProfile::spatial_hypertext();
            profile.connection.node_connect_anchor_mode = NodeConnectAnchorMode::Floating(strategy);
            let mut engine = CanvasEngine::new(profile);
            frame(&mut engine, &store);
            let click = |engine: &mut CanvasEngine, store: &mut GraphStore, point, time| {
                dispatch(engine, store, CanvasInput::PointerDown(sample(point, time)));
                dispatch(
                    engine,
                    store,
                    CanvasInput::PointerUp(sample(point, time + 0.01)),
                );
            };
            if programmatic {
                engine.begin_connect_from_node(&store, a, None);
            } else {
                engine.set_tool_mode(ToolMode::Connect);
                click(&mut engine, &mut store, CARD_POINT, 0.);
            }
            click(&mut engine, &mut store, ViewPoint::new(510., 280.), 1.);
            assert_eq!(store.graph().edges.len(), 1);
            let edge = store.graph().edges.values().next().unwrap();
            assert_eq!((edge.source, edge.target), (a, b));
            assert_eq!(
                [edge.source_anchor, edge.target_anchor],
                [EdgeAnchor::Floating(strategy); 2],
                "programmatic={programmatic}"
            );
        }
    }
}
