use jellyflow::*;
use jellyflow_layout::{LayoutGeometry, LayoutScratch};
use jellyflow_mindmap::*;

fn card(x: f32, y: f32) -> Node {
    Node::new("topic", CanvasPoint::new(x, y), ()).with_sizing(NodeSizing::fixed(100., 80.))
}

#[test]
fn apply_mindmap_plan_uses_local_origin_and_emits_single_selection_changed() {
    let mut rows: Graph = Graph::new();
    let root = rows.add_node(card(0., 0.));
    let child = rows.add_node(
        card(220., 0.)
            .with_branch_parent(root, 0)
            .with_branch_side(BranchSide::Right),
    );
    let grandchild = rows.add_node(
        card(440., 0.)
            .with_branch_parent(child, 0)
            .with_branch_side(BranchSide::Right),
    );
    let mut store = GraphStore::new(rows);
    let mut engine = CanvasEngine::new(CanvasProfile::mindmap());
    engine.sync(&store);

    // Select `child`, then fold `root` via MindmapCommand::ToggleFold with next_selection = [root].
    engine.select_node(&store, Some(child));
    let mut plan = plan_mindmap_command(
        &store,
        &MindmapPolicy::default(),
        &LayoutGeometry::from_view(&store, engine.view()),
        &mut LayoutScratch::default(),
        &MindmapCommand::ToggleFold { node: root },
    )
    .unwrap();
    plan.next_selection = Some(vec![root]);

    let report = apply_mindmap_plan_to_engine(&mut engine, &mut store, &plan, false);
    assert!(matches!(report.apply_outcome, ApplyOutcome::Applied(_)));
    let selection_events: Vec<_> = report
        .effects
        .events
        .iter()
        .filter_map(|event| match event {
            CanvasEvent::SelectionChanged { selection, origin } => Some((selection, *origin)),
            _ => None,
        })
        .collect();
    assert_eq!(
        selection_events.len(),
        1,
        "expected exactly one SelectionChanged, got {:?}",
        report.effects.events
    );
    assert_eq!(selection_events[0].1, ChangeOrigin::Programmatic);
    assert!(selection_events[0].0.nodes.contains(&root));
    assert!(!selection_events[0].0.nodes.contains(&child));
    assert!(
        !report.effects.events.iter().any(|event| matches!(
            event,
            CanvasEvent::SelectionChanged {
                origin: ChangeOrigin::Remote,
                ..
            } | CanvasEvent::FocusRootChanged {
                origin: ChangeOrigin::Remote,
                ..
            }
        )),
        "local mindmap commit must never attribute events to ChangeOrigin::Remote: {:?}",
        report.effects.events
    );

    // Unfold, hoist focus_root onto `child` and select `grandchild`, then delete `child`.
    // Focus exit and selection pruning must be attributed to ChangeOrigin::Programmatic, not Remote.
    assert!(store.undo());
    engine.sync(&store);
    assert!(engine.set_focus_root(&store, Some(child)));
    let _ = engine.take_pending_effects();
    engine.select_node(&store, Some(grandchild));
    let mut focus_plan = plan_mindmap_command(
        &store,
        &MindmapPolicy::default(),
        &LayoutGeometry::from_view(&store, engine.view()),
        &mut LayoutScratch::default(),
        &MindmapCommand::Delete {
            nodes: vec![child],
            mode: BranchDeleteMode::DeleteSubtree,
        },
    )
    .unwrap();
    focus_plan.next_selection = None;
    let focus_report = apply_mindmap_plan_to_engine(&mut engine, &mut store, &focus_plan, false);
    assert!(matches!(
        focus_report.apply_outcome,
        ApplyOutcome::Applied(_)
    ));
    let focus_events: Vec<_> = focus_report
        .effects
        .events
        .iter()
        .filter_map(|event| match event {
            CanvasEvent::FocusRootChanged { root, origin } => Some((*root, *origin)),
            _ => None,
        })
        .collect();
    assert_eq!(focus_events, [(None, ChangeOrigin::Programmatic)]);
    let pruned_selection_events: Vec<_> = focus_report
        .effects
        .events
        .iter()
        .filter_map(|event| match event {
            CanvasEvent::SelectionChanged { origin, .. } => Some(*origin),
            _ => None,
        })
        .collect();
    assert_eq!(pruned_selection_events, [ChangeOrigin::Programmatic]);
}

#[test]
fn after_drop_requires_spatial_sync_and_ignores_cross_document_snapshot() {
    let mut rows: Graph = Graph::new();
    let root = rows.add_node(card(0., 0.));
    let child = rows.add_node(
        card(220., 0.)
            .with_branch_parent(root, 0)
            .with_branch_side(BranchSide::Right),
    );
    let dragged = rows.add_node(card(0., 220.));
    let mut store = GraphStore::new(rows);

    let mut engine = CanvasEngine::new(CanvasProfile::mindmap());
    let viewport = ViewSize::new(900., 640.);
    let mount = engine.begin_frame(&store, viewport);
    engine.finish_frame(&store, mount, []);

    // Sibling pane synced to the same document BEFORE the drop commit.
    let mut stale_sibling = CanvasEngine::new(CanvasProfile::mindmap());
    stale_sibling.sync(&store);
    assert_eq!(stale_sibling.document_key(), Some(store.document_key()));

    // Build a separate document that happens to reuse the exact same NodeIds at wild positions.
    let mut other_rows: Graph = Graph::new();
    other_rows.add_node(card(9000., 9000.).with_id(root));
    other_rows.add_node(card(9220., 9000.).with_id(child));
    other_rows.add_node(card(9000., 9220.).with_id(dragged));
    let other_store = GraphStore::new(other_rows);
    let mut other_engine = CanvasEngine::new(CanvasProfile::mindmap());
    other_engine.sync(&other_store);
    let wrong_doc_snapshot = other_engine.capture_layout_rect_snapshot(&other_store);
    assert_ne!(
        wrong_doc_snapshot.document_key(),
        Some(store.document_key())
    );

    let mut ctx = InputContext::default();
    ctx.has_keyboard_focus = true;
    let sample = |p: CanvasPoint| {
        PointerSample::new(
            engine.viewport().screen_point_for_canvas(p).unwrap(),
            PointerButton::Left,
            ModifiersState::default(),
            viewport,
            1.0,
            1,
        )
    };
    let start = sample(CanvasPoint::new(50., 260.));
    let end = sample(CanvasPoint::new(50., 40.));

    engine.dispatch(&mut store, CanvasInput::PointerDown(start), ctx);
    engine.dispatch(&mut store, CanvasInput::PointerMove(end), ctx);
    let mut committed_plan = None;
    let effects = engine.dispatch_with_drop_handler(
        &mut store,
        CanvasInput::PointerUp(end),
        ctx,
        |store, view, request| {
            let (outcome, plan) = handle_mindmap_drop_detailed(
                store,
                &MindmapPolicy::default(),
                view,
                &mut LayoutScratch::default(),
                request,
                |_, _| unreachable!(),
                |_| None,
            );
            committed_plan = plan;
            outcome
        },
    );
    let mut plan = committed_plan.expect("drop should commit a mindmap plan");
    plan.anchor_node = Some(root);
    plan.anchor_world_delta = CanvasPoint::new(12., -7.);

    // Part A: Stale sibling pane (same DocumentKey, not spatially synced to post-drop revisions)
    // must be rejected without modifying the effects or pane.
    assert!(!stale_sibling.is_spatially_synced_with(&store));
    let stale_cam = stale_sibling.viewport();
    let returned_effects = MindmapCommitReport::after_drop(
        &mut stale_sibling,
        &store,
        &plan,
        effects,
        Some(wrong_doc_snapshot.clone()),
    )
    .expect_err("unsynced pane must reject after_drop");
    assert_eq!(stale_sibling.viewport(), stale_cam);
    assert!(!stale_sibling.is_layout_animating());

    // Part B: Synced pane ignores wrong-document `before` snapshot for BOTH anchor & animation,
    // falling back cleanly to plan.anchor_world_delta instead of shifting by ~9000px.
    assert!(engine.is_spatially_synced_with(&store));
    let _ = engine.settle_animations();
    assert!(!engine.is_layout_animating());
    let cam_before = engine.viewport();
    let report = MindmapCommitReport::after_drop(
        &mut engine,
        &store,
        &plan,
        *returned_effects,
        Some(wrong_doc_snapshot),
    )
    .expect("synced pane should complete after_drop while ignoring mismatched snapshot");
    assert_eq!(
        engine.viewport().pan,
        cam_before.pan - plan.anchor_world_delta
    );
    assert!(!engine.is_layout_animating());
    assert_eq!(engine.presented_pos(root), store.node(root).map(|n| n.pos));
    assert_eq!(report.anchor_world_delta, plan.anchor_world_delta);
}

#[test]
fn compaction_and_reveal_respect_view_container_rect_overrides() {
    // Part A: visible_geometry copies view_container_rect_overrides so fold compaction uses the
    // container's projected size (120x60) rather than its authored fixed size (500x300).
    let mut rows: Graph = Graph::new();
    let root = rows.add_node(card(0., 0.));
    let frame = rows.add_node(
        Node::container_frame(
            "frame",
            CanvasRect::new(CanvasPoint::new(200., 0.), CanvasSize::new(500., 300.)),
            (),
        )
        .with_branch_parent(root, 0)
        .with_branch_side(BranchSide::Right),
    );
    let sibling = rows.add_node(
        card(200., 400.)
            .with_branch_parent(root, 1)
            .with_branch_side(BranchSide::Right),
    );
    let folded_branch = rows.add_node(
        card(200., 600.)
            .with_branch_parent(root, 2)
            .with_branch_side(BranchSide::Right)
            .with_collapsed(true),
    );
    let _hidden_leaf = rows.add_node(
        card(420., 600.)
            .with_branch_parent(folded_branch, 0)
            .with_branch_side(BranchSide::Right),
    );
    let store = GraphStore::new(rows);
    let mut policy = MindmapPolicy::default();
    policy.layout = MindmapLayout::Right;

    let mut baseline_view = CanvasView::new();
    baseline_view.sync_graph(&store);
    let mut scratch = LayoutScratch::default();
    let baseline =
        compact_view_for_fold(&store, &baseline_view, &policy, root, &mut scratch).unwrap();

    let mut projected_view = CanvasView::new();
    projected_view.sync_graph(&store);
    let small_rect = CanvasRect::new(CanvasPoint::new(200., 0.), CanvasSize::new(120., 60.));
    assert!(projected_view.set_view_container_rect_overrides([(frame, small_rect)]));
    let projected =
        compact_view_for_fold(&store, &projected_view, &policy, root, &mut scratch).unwrap();

    let baseline_gap = baseline[&sibling].y - baseline[&frame].y;
    let projected_gap = projected[&sibling].y - projected[&frame].y;
    assert!(
        projected_gap + 150. < baseline_gap,
        "compaction should use projected 60px container height ({projected_gap}) instead of authored 300px ({baseline_gap})"
    );

    // Part B: SpeculativeView::resting_target consults view_container_rect_overrides during
    // two-phase compacted reveal so the final camera frames the projected container rectangle.
    let mut rows2: Graph = Graph::new();
    let root2 = rows2.add_node(card(0., 0.));
    let branch_to_unfold = rows2.add_node(
        card(220., 0.)
            .with_branch_parent(root2, 0)
            .with_branch_side(BranchSide::Right)
            .with_collapsed(true),
    );
    let target_frame = rows2.add_node(
        Node::container_frame(
            "target",
            CanvasRect::new(CanvasPoint::new(0., 0.), CanvasSize::new(500., 200.)),
            (),
        )
        .with_branch_parent(branch_to_unfold, 0)
        .with_branch_side(BranchSide::Right),
    );
    // Keep a second folded branch so fold compaction runs after unfolding `branch_to_unfold`.
    let other_folded = rows2.add_node(
        card(220., 300.)
            .with_branch_parent(root2, 1)
            .with_branch_side(BranchSide::Right)
            .with_collapsed(true),
    );
    let _other_leaf = rows2.add_node(
        card(440., 300.)
            .with_branch_parent(other_folded, 0)
            .with_branch_side(BranchSide::Right),
    );
    let store2 = GraphStore::new(rows2);
    let mut profile = CanvasProfile::mindmap();
    profile.interaction.layout_coordinate_policy = LayoutCoordinatePolicy::ProjectedView;
    let mut engine = CanvasEngine::new(profile);
    let size = ViewSize::new(360., 240.);
    let mount = engine.begin_frame(&store2, size);
    engine.finish_frame(&store2, mount, []);

    let overridden_rect =
        CanvasRect::new(CanvasPoint::new(1400., 800.), CanvasSize::new(140., 100.));
    assert!(engine.set_view_container_rect_overrides([(target_frame, overridden_rect)]));

    let options = RevealOptions::default();
    let (plan, _effects) = reveal_node_compacted(
        &store2,
        &mut engine,
        &policy,
        &mut scratch,
        target_frame,
        options,
        None,
    )
    .unwrap()
    .unwrap();

    // Actual node rect after reveal + compaction is the overridden_rect.
    assert_eq!(
        engine.view().node_rect(&store2, target_frame),
        Some(overridden_rect)
    );
    // The camera chosen by reveal_node_compacted must frame `overridden_rect`, not authored (0, 0).
    let expected = engine
        .plan_reveal(
            &store2,
            RevealTarget::CanvasRect(overridden_rect),
            size,
            options,
        )
        .unwrap();
    assert!(
        !expected.moved,
        "viewport should already frame overridden_rect: plan={:?}, actual={:?}",
        plan.target_viewport,
        engine.viewport()
    );
    let screen_center = engine
        .viewport()
        .screen_point_for_canvas(overridden_rect.center().unwrap())
        .unwrap();
    assert!(
        screen_center.x > 0.
            && screen_center.x < size.width
            && screen_center.y > 0.
            && screen_center.y < size.height,
        "projected container center {screen_center:?} must lie inside viewport {size:?}"
    );
}
