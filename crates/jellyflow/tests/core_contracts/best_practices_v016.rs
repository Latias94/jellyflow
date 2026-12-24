use jellyflow::*;

const SIZE: ViewSize = ViewSize::new(800.0, 600.0);

fn card(x: f32, y: f32, width: f32) -> Node {
    Node::new("card", CanvasPoint::new(x, y), ())
        .with_fixed_size(CanvasSize::new(width, 60.0))
        .with_resizable(true)
}

fn frame(engine: &mut CanvasEngine, store: &GraphStore) -> FramePlan {
    let mount = engine.begin_frame(store, SIZE);
    engine.finish_frame(store, mount, [])
}

fn pointer(x: f32, y: f32, time: f64) -> PointerSample {
    PointerSample::new(
        ViewPoint::new(x, y),
        PointerButton::Left,
        ModifiersState::default(),
        SIZE,
        time,
        1,
    )
}

fn advance(
    engine: &mut CanvasEngine,
    store: &mut GraphStore,
    dt_secs: f32,
) -> Option<CanvasEffects> {
    engine.needs_visual_frame().then(|| {
        engine.dispatch(
            store,
            CanvasInput::Tick { dt_secs },
            InputContext::default(),
        )
    })
}

fn timer_fired(engine: &mut CanvasEngine, wake: ViewportSettleWake) -> CanvasEffects {
    engine.on_viewport_settle_timer_elapsed_for(wake.generation)
}

#[test]
fn motion_and_one_shot_wake() {
    assert_eq!(CanvasProfile::mindmap().motion, MotionProfile::fluid());
    for profile in [
        CanvasProfile::spatial_hypertext(),
        CanvasProfile::workflow(),
        CanvasProfile::shader_graph(),
    ] {
        assert_eq!(profile.motion.preset, MotionPreset::Snappy);
    }
    let mut graph: Graph = Graph::new();
    let id = graph.add_node(card(100.0, 100.0, 100.0));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::new(CanvasProfile::mindmap());
    frame(&mut engine, &store);
    engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(130.0, 120.0, 1.0)),
        InputContext::default(),
    );
    assert!(!engine.needs_tick());
    assert!(advance(&mut engine, &mut store, 0.016).unwrap().redraw);
    assert!(engine.set_reduce_motion_with_effects(true).redraw);
    assert_eq!(engine.effective_motion(), MotionProfile::instant());
    assert!(advance(&mut engine, &mut store, 0.016).is_none());
    engine.set_reduce_motion(false);
    assert_eq!(engine.effective_motion().preset, MotionPreset::Fluid);
    let wheel = CanvasInput::Wheel(
        WheelSample::new(
            ViewPoint::new(150.0, 120.0),
            ViewDelta::new(0.0, 40.0),
            ModifiersState::default(),
            SIZE,
        )
        .with_source(WheelSource::MouseWheel)
        .with_pre_smoothed(true),
    );
    engine.dispatch(&mut store, wheel.clone(), InputContext::default());
    let stale = engine.pending_viewport_settle_wake().unwrap();
    engine.dispatch(&mut store, wheel, InputContext::default());
    let wake = engine.pending_viewport_settle_wake().unwrap();
    assert_eq!(
        timer_fired(&mut engine, stale)
            .events
            .iter()
            .find_map(|event| if let CanvasEvent::ViewportSettled(value) = event {
                Some(*value)
            } else {
                None
            }),
        None
    );
    assert_eq!(engine.pending_viewport_settle_wake(), Some(wake));
    assert!(
        timer_fired(&mut engine, wake)
            .events
            .iter()
            .any(|event| matches!(event, CanvasEvent::ViewportSettled(_)))
    );
    assert!(engine.pending_viewport_settle_wake().is_none());
    frame(&mut engine, &store);
    store
        .apply_changes(&[GraphChange::Delete {
            nodes: vec![id],
            edges: vec![],
        }])
        .unwrap();
    let plan = frame(&mut engine, &store);
    assert!(plan.foreground_nodes.is_empty());
    assert_eq!(plan.exiting_nodes.len(), 1);
    assert!(engine.needs_visual_frame() && !engine.needs_tick());
}

fn workflow() -> CanvasProfile {
    let mut profile = CanvasProfile::workflow();
    profile.scene.resize_handle_style = jellyflow::ResizeHandleStyle::EightHandles;
    profile.scene.side_anchor_fan_out = SideAnchorFanOutPolicy::balanced();
    profile.scene.parallel_edge_spacing = 12.0;
    profile.scene.edge_crossings = EdgeCrossingPolicy::subtle();
    profile.scene.offscreen_indicators = OffscreenIndicatorPolicy::standard();
    profile.bindings.arrow_key_mode = ArrowKeyMode::SpatialOnly;
    profile.bindings.auto_reveal_keyboard_selection = true;
    profile
}

#[test]
fn readable_workflow_and_keyboard_focus() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(100.0, 100.0, 100.0));
    let b = graph.add_node(card(1400.0, 100.0, 100.0));
    graph.add_edge(Edge::between_nodes(a, b));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::new(workflow());
    engine.select_node(&store, Some(a));
    assert_eq!(frame(&mut engine, &store).offscreen_indicators().len(), 1);
    let mut context = InputContext::default();
    context.has_keyboard_focus = true;
    let mut mods = ModifiersState::default();
    mods.alt = true;
    let key = KeySample::new(LogicalKey::ArrowDown, mods);
    assert_eq!(
        engine.profile().bindings.resolve(key),
        Some(KeyBinding::Action(CanvasKeyAction::NavigateDownstream))
    );
    let bindings = engine.profile().bindings;
    assert_eq!(
        bindings.resolve(KeySample::new(LogicalKey::ArrowUp, mods)),
        Some(KeyBinding::Action(CanvasKeyAction::NavigateUpstream))
    );
    assert_eq!(
        bindings.resolve(KeySample::new(
            LogicalKey::Char(']'),
            ModifiersState::default()
        )),
        Some(KeyBinding::Action(CanvasKeyAction::CycleLineagePeer {
            reverse: false
        }))
    );
    assert!(
        engine
            .dispatch(&mut store, CanvasInput::Key(key), context)
            .consumed
    );
    assert!(engine.keyboard_focus_visible());
    assert!(engine.view().selection().nodes.contains(&b));
    assert_ne!(engine.viewport_destination(), engine.viewport());
    engine.set_viewport(engine.viewport_destination());
    let visible = frame(&mut engine, &store);
    let item = visible
        .foreground_nodes
        .iter()
        .find(|item| item.id == b)
        .unwrap();
    assert_eq!(
        default_a11y_label(CanvasA11yElement::Node {
            item,
            title: Some("Review"),
            kind_label: None
        }),
        "Review, selected"
    );
    assert_eq!(
        default_a11y_label(CanvasA11yElement::Selection {
            selection: engine.view().selection(),
            focused_title: Some("Review")
        }),
        "Review selected"
    );
    assert_eq!(
        default_a11y_label(CanvasA11yElement::Canvas {
            total_nodes: 2,
            selected_nodes: 1,
            total_edges: 1,
            zoom: 1.0
        }),
        "Canvas, 2 nodes, 1 selected, 1 edge, 100% zoom"
    );
}

#[test]
fn arrow_modes_and_shift_resize() {
    let mut bindings = workflow().bindings;
    let right = KeySample::new(LogicalKey::ArrowRight, ModifiersState::default());
    assert_eq!(
        bindings.resolve(right),
        Some(KeyBinding::Action(CanvasKeyAction::NavigateSpatial {
            dx: 1,
            dy: 0
        }))
    );
    bindings.arrow_key_mode = ArrowKeyMode::BranchOrSpatial;
    assert_eq!(
        bindings.resolve(right),
        Some(KeyBinding::Action(CanvasKeyAction::NavigateFirstChild))
    );
    bindings.arrow_key_mode = ArrowKeyMode::NudgeSelection;
    assert!(matches!(
        bindings.resolve(right),
        Some(KeyBinding::Action(CanvasKeyAction::Nudge {
            dx: 1,
            dy: 0,
            ..
        }))
    ));

    for handle in [ResizeHandle::Right, ResizeHandle::BottomRight] {
        let mut graph: Graph = Graph::new();
        let id = graph.add_node(card(200.0, 200.0, 120.0));
        let mut store = GraphStore::new(graph);
        let mut engine = CanvasEngine::new(workflow());
        engine.select_node(&store, Some(id));
        let start = frame(&mut engine, &store)
            .resize_handles()
            .iter()
            .find(|item| item.handle == handle)
            .unwrap()
            .screen_pos;
        let down = pointer(start.x, start.y, 1.0);
        let mut end = pointer(start.x + 60.0, start.y + 10.0, 1.1);
        end.modifiers.shift = true;
        for input in [
            CanvasInput::PointerDown(down),
            CanvasInput::PointerMove(end),
        ] {
            engine.dispatch(&mut store, input, InputContext::default());
        }
        let size = engine.presentation(&store).resizing_node.unwrap().rect.size;
        assert!(size.width > 120.0);
        assert_eq!(size.width, size.height * 2.0);
        engine.dispatch(
            &mut store,
            CanvasInput::PointerUp(end),
            InputContext::default(),
        );
        assert_eq!(store.node(id).unwrap().sizing, NodeSizing::fixed_size(size));
        assert_eq!(store.undo_len(), 1);
    }
}

fn apply_plan(
    store: &mut GraphStore,
    view: &mut CanvasView,
    plan: Option<ChangeBatch>,
) -> Result<(), CommitError> {
    if let Some(batch) = plan {
        if let ApplyOutcome::Rejected(error) = store.apply_change_batch(&batch) {
            return Err(error);
        }
        view.sync_graph(store);
    }
    Ok(())
}

fn arrange(
    store: &mut GraphStore,
    view: &mut CanvasView,
    ids: [NodeId; 3],
) -> Result<Option<NodeId>, Box<dyn std::error::Error>> {
    let policy = store.policy();
    view.sync_graph(store);
    let widths = plan_match_size(
        store,
        view,
        &policy,
        ids,
        MatchSizeAxis::Width,
        MatchSizeTarget::Max,
    );
    apply_plan(store, view, widths)?;
    let top = plan_align_nodes(store, view, &policy, ids, AlignAxis::Top);
    apply_plan(store, view, top)?;
    let gaps = plan_distribute_nodes(store, view, &policy, ids, DistributeAxis::Horizontal);
    apply_plan(store, view, gaps)?;
    Ok(store.group_into_container(view, ids, [12.0; 4], |plan| {
        Node::container_frame("group", plan.bounds, ())
    })?)
}

#[test]
fn arrange_group_and_ungroup() {
    let mut graph: Graph = Graph::new();
    let ids = [
        (30.0, 30.0, 60.0),
        (150.0, 80.0, 80.0),
        (450.0, 70.0, 160.0),
    ]
    .map(|(x, y, w)| graph.add_node(card(x, y, w)));
    let mut store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    let group = arrange(&mut store, &mut view, ids).unwrap().unwrap();
    assert_eq!(store.undo_len(), 4);
    assert_eq!(
        store.node(ids[1]).unwrap().pos,
        CanvasPoint::new(240.0, 30.0)
    );
    view.sync_graph(&store);
    assert_eq!(view.node_rect(&store, ids[0]).unwrap().size.width, 160.0);
    let batch = plan_ungroup_container(&store, &view, &store.policy(), group);
    apply_plan(&mut store, &mut view, batch).unwrap();
    assert!(store.node(group).is_none());
    assert!(store.undo());
    assert!(
        ids.iter()
            .all(|&id| store.node(id).unwrap().container == Some(group))
    );
}

enum RemoteDelta {
    Move(NodeId, CanvasPoint),
    Batch(ChangeBatch),
}

fn receive(
    store: &mut GraphStore,
    engine: &mut CanvasEngine,
    delta: RemoteDelta,
) -> Result<Option<CanvasEffects>, Box<dyn std::error::Error>> {
    let outcome = match delta {
        RemoteDelta::Move(id, pos) => store.try_remote_transaction_receipt::<StoreError>(|tx| {
            tx.move_nodes([(id, pos)])?;
            Ok(())
        })?,
        RemoteDelta::Batch(batch) => store.apply_remote_batch(&batch),
    };
    match outcome {
        ApplyOutcome::Applied(receipt) => {
            Ok(Some(engine.sync_remote_receipt_animated(store, &receipt)))
        }
        ApplyOutcome::Noop => Ok(None),
        ApplyOutcome::Rejected(error) => Err(error.into()),
        _ => Err("Unknown remote outcome".into()),
    }
}

fn replay(store: &mut GraphStore, engine: &mut CanvasEngine, redo: bool) -> String {
    let outcome = if redo {
        store.redo_receipt()
    } else {
        store.undo_receipt()
    };
    match outcome {
        UndoOutcome::Applied {
            skipped_conflicted, ..
        } => {
            engine.sync(store);
            format!("Replayed one edit, skipped {skipped_conflicted}")
        }
        UndoOutcome::Empty { skipped_conflicted } => {
            format!("No edits left, skipped {skipped_conflicted}")
        }
        UndoOutcome::ReadOnly => "Read-only document".into(),
        _ => "Unknown history outcome".into(),
    }
}

#[test]
fn remote_during_drag_preserves_history_and_advances_the_gesture() {
    let mut graph: Graph = Graph::new();
    let local = graph.add_node(card(100.0, 100.0, 80.0));
    let peer = graph.add_node(card(520.0, 350.0, 80.0));
    let mut store = GraphStore::new(graph);
    store
        .move_nodes([(local, CanvasPoint::new(110.0, 100.0))])
        .unwrap();
    store
        .move_nodes([(local, CanvasPoint::new(120.0, 100.0))])
        .unwrap();
    assert!(store.undo());
    let mut engine = CanvasEngine::default();
    frame(&mut engine, &store);
    let end = pointer(235.0, 160.0, 1.1);
    for input in [
        CanvasInput::PointerDown(pointer(130.0, 126.0, 1.0)),
        CanvasInput::PointerMove(end),
    ] {
        engine.dispatch(&mut store, input, InputContext::default());
    }
    assert!(engine.has_active_gesture());
    let delta = RemoteDelta::Move(peer, CanvasPoint::new(550.0, 400.0));
    assert!(
        receive(&mut store, &mut engine, delta)
            .unwrap()
            .unwrap()
            .redraw
    );
    let noop = RemoteDelta::Move(peer, CanvasPoint::new(550.0, 400.0));
    assert!(receive(&mut store, &mut engine, noop).unwrap().is_none());
    let pos = CanvasPoint::new(560.0, 410.0);
    let batch = ChangeBatch::new(vec![GraphChange::MoveNodes(vec![(peer, pos)])])
        .with_expected_geometry_rev(store.revisions().geometry);
    receive(&mut store, &mut engine, RemoteDelta::Batch(batch.clone()))
        .unwrap()
        .unwrap();
    let err = receive(&mut store, &mut engine, RemoteDelta::Batch(batch)).unwrap_err();
    assert!(matches!(
        err.downcast_ref::<CommitError>(),
        Some(CommitError::StaleRevision { .. })
    ));
    assert_eq!((store.undo_len(), store.redo_len()), (1, 1));
    assert!(engine.presentation(&store).dragging_nodes.contains(&local));
    let up = engine.dispatch(
        &mut store,
        CanvasInput::PointerUp(end),
        InputContext::default(),
    );
    assert!(matches!(
        up.last_apply_outcome().cloned(),
        Some(ApplyOutcome::Applied(_))
    ));
    assert_eq!(
        store.node(local).unwrap().pos,
        CanvasPoint::new(215.0, 134.0)
    );
    let delta = RemoteDelta::Move(peer, CanvasPoint::new(580.0, 410.0));
    receive(&mut store, &mut engine, delta).unwrap().unwrap();
    assert_eq!(
        replay(&mut store, &mut engine, false),
        "Replayed one edit, skipped 0"
    );
    assert_eq!(
        store.node(local).unwrap().pos,
        CanvasPoint::new(110.0, 100.0)
    );
    assert_eq!(
        replay(&mut store, &mut engine, true),
        "Replayed one edit, skipped 0"
    );
    let delete = ChangeBatch::new(vec![GraphChange::Delete {
        nodes: vec![local],
        edges: vec![],
    }]);
    receive(&mut store, &mut engine, RemoteDelta::Batch(delete))
        .unwrap()
        .unwrap();
    assert_eq!(
        replay(&mut store, &mut engine, false),
        "No edits left, skipped 2"
    );
    assert_eq!(
        store.node(peer).unwrap().pos,
        CanvasPoint::new(580.0, 410.0)
    );
    store.set_policy(GraphPolicy::read_only());
    assert_eq!(replay(&mut store, &mut engine, false), "Read-only document");
}

#[test]
fn diagnostics_are_pull_only() {
    let engine = CanvasEngine::default();
    let snapshot: CanvasDiagnostics = engine.diagnostics();
    assert!(snapshot.last_frame.is_none());
    assert!(!snapshot.needs_tick.needs_visual_frame());
    assert!(DebugOverlayOptions::hud().is_active());
    assert!(DebugOverlayOptions::all().is_active());
    assert!(!DebugOverlayOptions::Off.is_active());
    assert_eq!(snapshot, engine.diagnostics());
}
