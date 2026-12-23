use jellyflow::*;

const SIZE: ViewSize = ViewSize::new(800., 600.);

fn camera(x: f32) -> ViewportTransform {
    ViewportTransform::new(CanvasPoint::new(x, 0.), 1.).unwrap()
}

fn tree() -> (Graph, [NodeId; 5]) {
    let mut graph = Graph::new();
    let card = |x| {
        Node::new("card", CanvasPoint::new(x, 120.), ()).with_fixed_size(CanvasSize::new(80., 40.))
    };
    let root = graph.add_node(card(20.));
    let child = graph.add_node(card(140.).with_branch_parent(root, 0));
    let summary = graph.add_node(card(240.).with_branch_summary(BranchSummary::new(root, [child])));
    let leaf = graph.add_node(card(360.).with_branch_parent(summary, 0));
    let outside = graph.add_node(card(560.));
    (graph, [root, child, summary, leaf, outside])
}

#[test]
fn bookmarks_restore_focus_once_and_expire_on_same_id_reload() {
    let (graph, [root, ..]) = tree();
    let mut store = GraphStore::new(graph.clone());
    let mut engine = CanvasEngine::default();
    engine.set_focus_root(&store, Some(root));
    engine.save_bookmark("root");
    engine.set_viewport(camera(30.));
    engine.save_bookmark("root");
    assert_eq!(engine.bookmarks().len(), 1);
    assert_eq!(engine.bookmark("root").unwrap().viewport, camera(30.));
    engine.set_focus_root(&store, None);
    engine.set_viewport(camera(50.));
    let effects = engine.goto_bookmark(&store, "root", None).unwrap();
    assert!(effects.redraw);
    assert!(effects.events.contains(&CanvasEvent::FocusRootChanged {
        root: Some(root),
        origin: ChangeOrigin::Programmatic
    }));
    assert_eq!(engine.viewport(), camera(30.));
    assert!(
        engine
            .goto_bookmark(&store, "root", None)
            .unwrap()
            .events
            .is_empty()
    );
    assert!(engine.remove_bookmark("root"));
    assert!(!engine.remove_bookmark("root"));
    assert!(engine.goto_bookmark(&store, "root", None).is_none());
    engine.save_bookmark("old");
    store.reload_graph(graph).unwrap();
    assert!(engine.goto_bookmark(&store, "old", None).is_none());
    assert!(engine.bookmarks().is_empty());
}

#[test]
fn camera_scrub_coalesces_preserves_forward_on_cancel_and_clears_on_reload() {
    let mut engine = CanvasEngine::default();
    let store = GraphStore::<(), (), ()>::default();
    engine.sync(&store);
    let start = engine.viewport();
    assert!(engine.begin_camera_preview());
    assert!(!engine.begin_camera_preview());
    for i in 1..=20 {
        let target = camera(i as f32);
        let effects = engine.preview_viewport(target);
        assert!(effects.redraw && !effects.needs_tick);
        assert!(
            matches!(effects.events.as_slice(),[CanvasEvent::ViewportChanged {viewport,origin:ChangeOrigin::Programmatic}, CanvasEvent::ViewportSettled(_)] if *viewport==target)
        );
        assert!(!engine.can_navigate_back());
    }
    assert!(!engine.preview_viewport(camera(20.)).redraw);
    engine.commit_camera_preview(None);
    assert!(!engine.is_camera_preview_active());
    assert!(engine.can_navigate_back());
    assert_eq!(engine.viewport(), camera(20.));
    engine.navigate_back(None);
    assert_eq!(engine.viewport(), start);
    assert!(!engine.can_navigate_back());
    engine.begin_camera_preview();
    engine.preview_viewport(camera(97.));
    assert!(engine.cancel_camera_preview(None).redraw);
    assert_eq!(engine.viewport(), start);
    assert!(engine.can_navigate_forward() && !engine.can_navigate_back());
    engine.navigate_forward(None);
    assert_eq!(engine.viewport(), camera(20.));
    engine.animate_viewport_to(camera(400.), ViewportTransition::SMOOTH);
    assert!(engine.needs_tick());
    assert!(engine.begin_camera_preview());
    assert!(!engine.needs_tick());
    engine.preview_viewport(ViewportTransform::new(CanvasPoint::default(), 1e5).unwrap());
    assert_eq!(
        engine.viewport().zoom,
        engine.profile().camera.zoom_range.max()
    );
    engine.sync(&GraphStore::new(store.graph().clone()));
    assert!(!engine.is_camera_preview_active());
    assert!(!engine.cancel_camera_preview(None).redraw);
    assert!(!engine.can_navigate_back());
}

#[test]
fn settle_detects_programmatic_moves_resizes_and_superseded_timers() {
    use ViewportSettleAction::*;
    let mut tracker = ViewportSettleTracker::default();
    let mut engine = CanvasEngine::default();
    let lod = NodeLod::Full;
    assert_eq!(tracker.delay_secs(), DEFAULT_VIEWPORT_SETTLE_DELAY_SECS);
    assert_eq!(
        tracker.reconcile(engine.viewport(), SIZE, lod, false, false),
        None
    );
    engine.set_viewport(camera(1.));
    assert!(
        matches!(tracker.reconcile(engine.viewport(),SIZE,lod,false,false),Settled(s) if s.viewport == camera(1.))
    );
    assert_eq!(tracker.reconcile(camera(1.), SIZE, lod, false, false), None);
    let resized = ViewSize::new(1000., 600.);
    assert_eq!(
        tracker.reconcile(camera(1.), resized, lod, false, false),
        ScheduleAfterSecs(0.15)
    );
    assert_eq!(
        tracker.reconcile(camera(2.), resized, lod, false, true),
        ScheduleAfterSecs(0.15)
    );
    assert_eq!(
        tracker.reconcile(camera(2.), resized, lod, false, false),
        None
    );
    assert!(tracker.is_pending() && !engine.needs_tick());
    let settled = tracker
        .on_timer_elapsed(camera(2.), resized, NodeLod::Overview, false)
        .unwrap();
    assert_eq!(
        (settled.viewport_size, settled.viewport, settled.lod),
        (resized, camera(2.), NodeLod::Overview)
    );
    assert!(
        tracker
            .on_timer_elapsed(camera(2.), resized, lod, false)
            .is_none()
    );
    tracker.set_delay_secs(0.5);
    assert_eq!(
        tracker.reconcile(camera(3.), resized, lod, false, true),
        ScheduleAfterSecs(0.5)
    );
    assert_eq!(
        tracker.reconcile(camera(4.), resized, lod, true, true),
        None
    );
    assert!(!tracker.is_pending());
    assert!(
        tracker
            .on_timer_elapsed(camera(4.), resized, lod, false)
            .is_none()
    );
    assert!(matches!(
        tracker.reconcile(camera(4.), resized, lod, false, false),
        Settled(_)
    ));
    tracker.reset(camera(0.), SIZE);
    tracker.set_delay_secs(0.);
    assert!(matches!(
        tracker.reconcile(camera(1.), SIZE, lod, false, true),
        Settled(_)
    ));
    assert!(!tracker.is_pending());
}

#[test]
fn reset_rebuilds_geometry_without_losing_document_state_or_reusing_frame_ids() {
    let (mut graph, [root, child, ..]) = tree();
    let auto = graph.add_node(Node::new("auto", CanvasPoint::new(10., 15.), ()));
    let store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    let mount = engine.begin_frame(&store, SIZE);
    let measured = CanvasSize::new(277., 133.);
    assert!(
        engine
            .finish_frame(
                &store,
                mount,
                [NodeMeasurement::new(auto, measured, PortMeasurement::Empty)]
            )
            .geometry_measured
    );
    engine.set_view_collapsed(&store, child, Some(true));
    engine.set_focus_root(&store, Some(root));
    engine.select_node(&store, Some(root));
    engine.set_tool_mode(ToolMode::Hand);
    engine.set_emphasis_mode(EmphasisMode::SelectionNeighborhood { hops: 2 });
    engine.set_viewport(camera(12.));
    engine.save_bookmark("home");
    let state = engine.view().save_state();
    let mount = engine.begin_frame(&store, SIZE);
    engine.animate_viewport_to(camera(66.), ViewportTransition::SMOOTH);
    let profile = CanvasProfile::mindmap();
    engine.reset_profile_preserving_view(profile);
    assert_eq!(engine.profile(), &profile);
    assert_eq!(engine.view().save_state(), state);
    assert_eq!(engine.tool_mode(), ToolMode::Hand);
    assert_eq!(
        engine.view().emphasis_mode(),
        &EmphasisMode::SelectionNeighborhood { hops: 2 }
    );
    assert!(!engine.needs_tick());
    let next = engine.begin_frame(&store, SIZE);
    assert_ne!(next.frame_rev(), mount.frame_rev());
    assert_ne!(engine.view().node_size(auto), Some(measured));
    assert_eq!(engine.view().save_state(), state);
    engine.reset_profile_preserving_view(profile);
    engine.sync(&GraphStore::new(store.graph().clone()));
    assert!(engine.bookmarks().is_empty());
    assert_eq!(engine.view().focus_root(), None);
}

#[test]
fn focus_uses_summary_parents_safe_center_and_programmatic_events() {
    let (mut graph, [root, _, summary, leaf, outside]) = tree();
    graph.nodes.get_mut(&root).unwrap().collapsed = true;
    graph.nodes.get_mut(&summary).unwrap().collapsed = true;
    let mut profile = CanvasProfile::mindmap();
    profile.camera.safe_insets = ViewInsets::new(80., 20., 40., 100.);
    let mut engine = CanvasEngine::new(profile);
    engine.begin_frame(&graph, SIZE);
    assert_eq!(engine.unfold_ancestors(&graph, leaf), [summary, root]);
    assert!(engine.unfold_ancestors(&graph, leaf).is_empty());
    engine.set_view_collapsed(&graph, root, Some(true));
    engine.set_focus_root(&graph, Some(outside));
    let effects = engine.focus_node(&graph, leaf, 1.5, None);
    assert!(effects.redraw);
    assert!(effects.events.contains(&CanvasEvent::FocusRootChanged {
        root: None,
        origin: ChangeOrigin::Programmatic
    }));
    assert!(effects.events.contains(&CanvasEvent::NodeFoldToggled {
        node: root,
        collapsed: false,
        view_local: true
    }));
    assert!(
        effects
            .events
            .iter()
            .any(|event| matches!(event, CanvasEvent::ViewportChanged { .. }))
    );
    assert!(engine.view().is_node_effectively_visible(leaf));
    assert_eq!(engine.viewport().zoom, 1.5);
    let center = engine
        .view()
        .node_rect(&graph, leaf)
        .unwrap()
        .center()
        .unwrap();
    let screen = engine.viewport().screen_point_for_canvas(center).unwrap();
    assert!(screen.distance_to(engine.safe_viewport_rect(SIZE).center().unwrap()) < 0.001);
    assert!(engine.can_navigate_back());
    engine.set_focus_root(&graph, Some(root));
    engine.focus_node(&graph, leaf, 0.5, None);
    assert_eq!(engine.view().focus_root(), Some(root));
    assert_eq!(engine.viewport().zoom, 1.5);
    assert!(
        !engine
            .focus_node(&graph, NodeId::from_u64(987), 1., None)
            .redraw
    );
}

#[test]
fn opt_in_reveal_restores_first_selection_pruned_after_deletion() {
    let (mut graph, [root, child, _, leaf, outside]) = tree();
    let removed = graph.add_edge(Edge::between_nodes(child, outside));
    let kept = graph.add_edge(Edge::between_nodes(root, leaf));
    let mut engine = CanvasEngine::new(CanvasProfile::mindmap_derived());
    let mut selection = Selection::default();
    selection.nodes.extend([child, outside]);
    selection.edges.extend([kept, removed]);
    selection.structural_branches.insert(child);
    engine.set_selection(&graph, selection.clone());
    let options = RevealOptions::default().with_restore_selection(true);
    let default = engine
        .plan_reveal(
            &graph,
            RevealTarget::Node(leaf),
            SIZE,
            RevealOptions::default(),
        )
        .unwrap()
        .restore;
    assert_eq!(default.previous_selection, None);
    let json = serde_json::to_string(&default).unwrap();
    assert!(!json.contains("previous_selection"));
    assert_eq!(
        serde_json::from_str::<RevealRestore>(&json).unwrap(),
        default
    );
    let mut restore = engine
        .plan_reveal(&graph, RevealTarget::Node(leaf), SIZE, options)
        .unwrap()
        .restore;
    assert_eq!(restore.previous_selection.as_ref(), Some(&selection));
    engine.select_node(&graph, Some(root));
    let next = engine
        .plan_reveal(&graph, RevealTarget::Node(root), SIZE, options)
        .unwrap()
        .restore;
    assert!(restore.merge(&next));
    assert_eq!(restore.previous_selection.as_ref(), Some(&selection));
    graph.remove_node(outside);
    selection.nodes.remove(&outside);
    selection.edges.remove(&removed);
    assert_eq!(
        restore.pruned_previous_selection(&graph),
        Some(selection.clone())
    );
    engine.restore_reveal(&graph, &default, None);
    assert_eq!(engine.view().selection().nodes.first(), Some(&root));
    let effects = engine.restore_reveal(&graph, &restore, None);
    assert!(effects.redraw);
    assert!(effects.events.contains(&CanvasEvent::SelectionChanged {
        selection: selection.clone(),
        origin: ChangeOrigin::Programmatic
    }));
    assert_eq!(engine.view().selection(), &selection);
    assert!(
        engine
            .restore_reveal(&graph, &restore, None)
            .events
            .is_empty()
    );
    let mut first = default.clone();
    assert!(first.merge(&default.with_previous_selection(selection.clone())));
    assert_eq!(first.previous_selection, Some(selection));
}

#[test]
fn chained_peeks_restore_exact_view_state_and_both_history_directions() {
    let mut graph: Graph = Graph::new();
    let card = |x| Node::new("topic", CanvasPoint::new(x, 100.), ());
    let focus = graph.add_node(card(10.));
    let first = graph.add_node(card(1100.).with_collapsed(true));
    let a = graph.add_node(card(1350.).with_branch_parent(first, 0));
    let second = graph.add_node(card(-1100.));
    let b = graph.add_node(card(-1350.).with_branch_parent(second, 0));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    let mount = engine.begin_frame(&store, SIZE);
    engine.finish_frame(&store, mount, []);
    engine.set_view_collapsed(&store, second, Some(true));
    engine.set_focus_root(&store, Some(focus));
    engine.select_node(&store, Some(focus));
    // Establish the navigation baseline independently of the focus flight.
    engine.set_viewport(camera(0.));
    engine.navigate_to(camera(45.), None);
    engine.navigate_to(camera(90.), None);
    engine.navigate_back(None);
    let before = engine.view().save_state();
    let options = RevealOptions::default()
        .with_allow_exit_focus_root(true)
        .with_restore_selection(true);
    let transition = Some(ViewportTransition::millis(100));
    let (plan, effects) = engine
        .begin_peek_reveal(&store, RevealTarget::Node(a), options, transition)
        .unwrap();
    assert!(plan.exit_focus_root && effects.needs_tick && engine.is_peek_reveal_active());
    assert_eq!(engine.view().focus_root(), None);
    assert!(engine.view().is_node_effectively_visible(a));
    engine.select_node(&store, Some(a));
    let target = RevealTarget::NodeSubRect {
        node: b,
        local_rect: CanvasRect::new(CanvasPoint::new(20., 10.), CanvasSize::new(30., 20.)),
    };
    let (next, _) = engine
        .begin_peek_reveal(&store, target, options, None)
        .unwrap();
    assert_eq!(next.start_viewport(), plan.target_viewport);
    assert_eq!(next.unfolded_ancestors, [second]);
    assert!(engine.view().is_node_effectively_visible(b));
    engine.select_node(&store, Some(b));
    assert!(!engine.needs_tick());
    assert!(engine.can_navigate_back() && engine.can_navigate_forward());
    let effects = engine.end_peek_reveal(&store, transition).unwrap();
    assert!(effects.needs_tick && !engine.is_peek_reveal_active());
    assert!(effects.events.contains(&CanvasEvent::SelectionChanged {
        selection: before.selection.clone(),
        origin: ChangeOrigin::Programmatic,
    }));
    for _ in 0..20 {
        engine.dispatch(
            &mut store,
            CanvasInput::Tick { dt_secs: 0.05 },
            InputContext::default(),
        );
    }
    assert!(!engine.needs_tick());
    assert_eq!(engine.view().save_state(), before);
    assert!(engine.end_peek_reveal(&store, None).is_none());
    assert!(!store.can_undo() && !store.can_redo());
    engine.navigate_forward(None);
    assert_eq!(engine.viewport(), camera(90.));
    assert!(!engine.can_navigate_forward());
    engine.navigate_back(None);
    assert_eq!(engine.viewport(), camera(45.));
    engine.navigate_back(None);
    assert_eq!(engine.viewport(), camera(0.));
    assert!(!engine.can_navigate_back());
}

#[test]
fn peek_commit_keeps_destination_and_document_reload_drops_pending_return() {
    let (graph, [root, child, ..]) = tree();
    let mut store = GraphStore::new(graph.clone());
    let mut engine = CanvasEngine::default();
    let mount = engine.begin_frame(&store, SIZE);
    engine.finish_frame(&store, mount, []);
    engine.set_viewport(camera(-1400.));
    engine.set_view_collapsed(&store, root, Some(true));
    let before = engine.view().save_state();
    let options = RevealOptions::default();
    let (plan, _) = engine
        .begin_peek_reveal(&store, RevealTarget::Node(child), options, None)
        .unwrap();
    assert!(
        engine
            .begin_peek_reveal(
                &store,
                RevealTarget::CanvasRect(CanvasRect::default()),
                options,
                None
            )
            .is_none()
    );
    let restore = engine.commit_peek_reveal().unwrap();
    assert_eq!(restore, plan.restore);
    assert_eq!(engine.viewport(), plan.target_viewport);
    assert!(!engine.view().is_collapsed(root));
    assert!(
        engine.commit_peek_reveal().is_none() && engine.end_peek_reveal(&store, None).is_none()
    );
    engine.restore_reveal(&store, &restore, None);
    assert_eq!(engine.view().save_state(), before);
    engine
        .begin_peek_reveal(
            &store,
            RevealTarget::Node(child),
            options,
            Some(ViewportTransition::SMOOTH),
        )
        .unwrap();
    assert!(engine.is_peek_reveal_active());
    store.reload_graph(graph).unwrap();
    engine.sync(&store);
    assert!(!engine.is_peek_reveal_active() && !engine.needs_tick());
    assert!(engine.end_peek_reveal(&store, None).is_none());
}

#[test]
fn external_drag_reenters_and_synthesizes_enter_before_drop() {
    use ExternalDragInput::*;
    let mut store = GraphStore::<(), (), ()>::default();
    let doc = store.document_key();
    let mut engine = CanvasEngine::new(CanvasProfile::mindmap());
    let mut drag = ExternalDragSession::new();
    let sample = PointerSample::new(
        ViewPoint::new(210., 210.),
        PointerButton::Left,
        ModifiersState::default(),
        SIZE,
        0.,
        1,
    );
    let enter = CanvasInput::ExternalDrag(Enter {
        payload_id: "42".into(),
        sample,
    });
    let inputs = drag.hover(doc, 42_u64, sample).collect::<Vec<_>>();
    assert_eq!(inputs, std::slice::from_ref(&enter));
    engine.dispatch(&mut store, inputs[0].clone(), InputContext::default());
    assert_eq!(
        engine.presentation(&store).external_payload_id.as_deref(),
        Some("42")
    );
    assert!(
        drag.hover(doc, 42, sample)
            .eq([CanvasInput::ExternalDrag(Move(sample))])
    );
    let leave = drag.leave().unwrap();
    assert_eq!(leave, CanvasInput::ExternalDrag(Leave));
    engine.dispatch(&mut store, leave, InputContext::default());
    assert!(engine.presentation(&store).external_payload_id.is_none());
    assert!(!engine.needs_tick());
    assert!(drag.leave().is_none());
    assert!(drag.hover(doc, 42, sample).eq([enter.clone()]));
    assert!(
        drag.drop_at(doc, 42, sample)
            .eq([CanvasInput::ExternalDrag(Drop(sample))])
    );
    assert!(drag.end().is_none());
    let inputs = drag.drop_at(doc, 42, sample).collect::<Vec<_>>();
    assert_eq!(inputs, [enter, CanvasInput::ExternalDrag(Drop(sample))]);
    let events: Vec<_> = inputs
        .into_iter()
        .flat_map(|input| {
            engine
                .dispatch(&mut store, input, InputContext::default())
                .events
        })
        .collect();
    assert!(events.iter().any(|event| matches!(
        event,
        CanvasEvent::DropRequested { external_payload_id: Some(id), .. } if id == "42"
    )));
}

#[test]
fn switched_documents_suppress_active_and_paused_drags_until_release() {
    let a = DocumentKey::new(GraphId::from_u64(1), Some(1));
    let b = DocumentKey::new(a.source_id(), Some(2));
    let mut session = ExternalDragSession::new();
    let sample = PointerSample::new(
        ViewPoint::new(210., 210.),
        PointerButton::Left,
        ModifiersState::default(),
        SIZE,
        0.,
        1,
    );
    assert_eq!(session.hover(a, "asset", sample).count(), 1);
    assert_eq!(
        session.sync_document(b),
        Some(CanvasInput::ExternalDrag(ExternalDragInput::Cancel))
    );
    assert_eq!(session.hover(b, "asset", sample).count(), 0);
    assert_eq!(session.drop_at(a, "asset", sample).count(), 0);
    session.end();
    assert_eq!(session.hover(a, "asset", sample).count(), 1);
    assert!(session.leave().is_some());
    assert_eq!(session.drop_at(b, "asset", sample).count(), 0);
    session.cancel();
    assert_eq!(session.drop_at(b, "asset", sample).count(), 2);
}

#[test]
fn animated_preview_commit_and_cancel_end_at_the_requested_destinations() {
    let mut engine = CanvasEngine::default();
    let mut store = GraphStore::<(), (), ()>::default();
    engine.sync(&store);
    let start = engine.viewport();
    let end = camera(65.);
    let settle = |engine: &mut CanvasEngine, store: &mut GraphStore| {
        for _ in 0..60 {
            if !engine.needs_tick() {
                return;
            }
            engine.dispatch(
                store,
                CanvasInput::Tick { dt_secs: 1. / 60. },
                InputContext::default(),
            );
        }
        assert!(!engine.needs_tick());
    };
    engine.begin_camera_preview();
    engine.preview_viewport(end);
    let committed = engine.commit_camera_preview(Some(ViewportTransition::FAST));
    assert!(committed.redraw && committed.needs_tick);
    assert_eq!(engine.viewport_destination(), end);
    settle(&mut engine, &mut store);
    assert_eq!(engine.viewport(), end);
    engine.navigate_back(None);
    assert_eq!(engine.viewport(), start);
    assert!(!engine.can_navigate_back());
    engine.begin_camera_preview();
    engine.preview_viewport(camera(92.));
    let cancelled = engine.cancel_camera_preview(Some(ViewportTransition::FAST));
    assert!(cancelled.needs_tick);
    settle(&mut engine, &mut store);
    assert_eq!(engine.viewport(), start);
    assert!(!engine.can_navigate_back());
    engine.navigate_forward(None);
    assert_eq!(engine.viewport(), end);
}
