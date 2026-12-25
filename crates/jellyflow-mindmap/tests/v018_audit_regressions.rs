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

    // Even a fully synchronized sibling cannot consume the originating pane's plan.
    stale_sibling.sync(&store);
    assert!(stale_sibling.is_spatially_synced_with(&store));
    let returned_effects =
        MindmapCommitReport::after_drop(&mut stale_sibling, &store, &plan, *returned_effects, None)
            .expect_err("a synchronized sibling must reject after_drop");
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

#[test]
fn reveal_exiting_focus_root_frames_the_effective_collapsed_header_for_each_policy() {
    let build_scene =
        |coordinates, sizing: CollapsedContainerSizing, per_container: Option<CanvasSize>| {
            let mut rows: Graph = Graph::new();
            let root = rows.add_node(card(0., 0.));
            let focus_branch = rows.add_node(
                card(220., 0.)
                    .with_branch_parent(root, 0)
                    .with_branch_side(BranchSide::Right),
            );
            let _focus_leaf = rows.add_node(
                card(440., 0.)
                    .with_branch_parent(focus_branch, 0)
                    .with_branch_side(BranchSide::Right),
            );
            let target_frame = rows.add_node(
                Node::container_frame(
                    "target",
                    CanvasRect::new(CanvasPoint::new(220., 200.), CanvasSize::new(600., 240.)),
                    (),
                )
                .with_branch_parent(root, 1)
                .with_branch_side(BranchSide::Right)
                .with_container_collapsed(true),
            );
            let trailing_child = rows.add_node(
                card(920., 200.)
                    .with_branch_parent(target_frame, 0)
                    .with_branch_side(BranchSide::Right),
            );
            // Keep a folded sibling branch so fold compaction always runs on focus exit.
            let folded_branch = rows.add_node(
                card(220., 500.)
                    .with_branch_parent(root, 2)
                    .with_branch_side(BranchSide::Right)
                    .with_collapsed(true),
            );
            let _hidden_leaf = rows.add_node(
                card(440., 500.)
                    .with_branch_parent(folded_branch, 0)
                    .with_branch_side(BranchSide::Right),
            );

            let store = GraphStore::new(rows);
            let mut profile = CanvasProfile::mindmap();
            profile.interaction.layout_coordinate_policy = coordinates;
            profile.scene.collapsed_container_sizing = sizing;
            let mut engine = CanvasEngine::new(profile);
            let viewport = ViewSize::new(360., 240.);
            let mount = engine.begin_frame(&store, viewport);
            engine.finish_frame(&store, mount, []);

            assert!(engine.set_focus_root(&store, Some(focus_branch)));
            if let Some(custom) = per_container {
                assert!(engine.set_collapsed_container_size(&store, target_frame, Some(custom)));
            }
            // Apply a narrow 120x80 view container override while hoisted in focus_branch.
            assert!(engine.set_view_container_rect_overrides([(
                target_frame,
                CanvasRect::new(CanvasPoint::new(220., 200.), CanvasSize::new(120., 80.)),
            )]));
            (store, engine, viewport, target_frame, trailing_child)
        };

    let mut policy = MindmapPolicy::default();
    policy.layout = MindmapLayout::Right;
    let options = RevealOptions::default().with_allow_exit_focus_root(true);

    for (label, sizing, per_container, expected_size) in [
        (
            "default_header_height",
            CollapsedContainerSizing::HeaderHeight { height: 44. },
            None,
            CanvasSize::new(600., 44.),
        ),
        (
            "custom_header_height",
            CollapsedContainerSizing::HeaderHeight { height: 30. },
            None,
            CanvasSize::new(600., 30.),
        ),
        (
            "per_container_override_wins",
            CollapsedContainerSizing::HeaderHeight { height: 44. },
            Some(CanvasSize::new(150., 28.)),
            CanvasSize::new(150., 28.),
        ),
        (
            "fixed_scene_sizing_matching_overridden_width",
            CollapsedContainerSizing::Fixed {
                width: 120.,
                height: 32.,
            },
            None,
            CanvasSize::new(120., 32.),
        ),
    ] {
        for coordinates in [
            LayoutCoordinatePolicy::PersistentDocument,
            LayoutCoordinatePolicy::ProjectedView,
            LayoutCoordinatePolicy::ProjectedNodesOnly,
        ] {
            let (store, mut engine, viewport, target_frame, trailing_child) =
                build_scene(coordinates, sizing, per_container);
            let expected_size = if coordinates.is_projected()
                && per_container.is_none()
                && matches!(sizing, CollapsedContainerSizing::HeaderHeight { .. })
            {
                CanvasSize::new(120., expected_size.height)
            } else {
                expected_size
            };
            let mut scratch = LayoutScratch::default();
            let (plan, _effects) = reveal_node_compacted(
                &store,
                &mut engine,
                &policy,
                &mut scratch,
                target_frame,
                options,
                None,
            )
            .unwrap()
            .unwrap();

            assert_eq!(engine.view().focus_root(), None, "{label}");
            assert_eq!(
                engine
                    .view()
                    .view_container_rect_overrides()
                    .contains_key(&target_frame),
                coordinates.is_projected(),
                "{label}"
            );
            let actual = engine.view().node_rect(&store, target_frame).unwrap();
            assert_eq!(actual.size, expected_size, "{label}");

            // Compaction must have laid out trailing_child clear of the effective header width.
            let child_rect = engine.view().node_rect(&store, trailing_child).unwrap();
            assert!(
                child_rect.left() >= actual.right(),
                "{label}: trailing child {child_rect:?} overlaps actual header {actual:?}"
            );

            // The two-phase reveal camera must already frame the actual post-focus-exit header rect.
            let recheck = engine
                .plan_reveal(&store, RevealTarget::CanvasRect(actual), viewport, options)
                .unwrap();
            assert!(
                !recheck.moved,
                "{label}: viewport should already frame actual header {actual:?}; plan={:?}, actual_vp={:?}",
                plan.target_viewport,
                engine.viewport()
            );
        }
    }
}

#[test]
fn apply_mindmap_plan_populates_wake_on_rejected_and_noop_without_draining_pending_effects() {
    let mut rows: Graph = Graph::new();
    let root = rows.add_node(card(0., 0.));
    let child = rows.add_node(
        card(220., 0.)
            .with_branch_parent(root, 0)
            .with_branch_side(BranchSide::Right),
    );
    let mut store = GraphStore::new(rows);
    let mut engine = CanvasEngine::new(CanvasProfile::mindmap());
    let viewport = ViewSize::new(800., 600.);
    let mount = engine.begin_frame(&store, viewport);
    engine.finish_frame(&store, mount, []);
    let _ = engine.take_pending_effects();

    // Build a valid plan, then mutate store so the plan becomes stale (Rejected).
    let stale_plan = plan_mindmap_command(
        &store,
        &MindmapPolicy::default(),
        &LayoutGeometry::from_view(&store, engine.view()),
        &mut LayoutScratch::default(),
        &MindmapCommand::ToggleFold { node: root },
    )
    .unwrap();
    store
        .apply_changes(&[GraphChange::MoveNodes(vec![(
            child,
            CanvasPoint::new(260., 0.),
        )])])
        .unwrap();
    engine.sync(&store);

    // Queue an active viewport animation wake first (which drains prior pending effects), then
    // queue an undrained FocusRootChanged pending effect on the engine.
    let target_vp = ViewportTransform::new(CanvasPoint::new(120., 80.), 1.25).unwrap();
    let _ = engine.animate_viewport_to(target_vp, ViewportTransition::spring(0.25, 1.0));
    assert!(engine.set_focus_root(&store, Some(root)));
    let active_wake = engine.wake_demand();
    assert!(active_wake.needs_tick());
    assert!(active_wake.needs_visual_frame());

    // 1. Rejected plan populates wake + mirror flags without draining engine pending effects.
    let rejected = apply_mindmap_plan_to_engine(&mut engine, &mut store, &stale_plan, true);
    assert!(matches!(rejected.apply_outcome, ApplyOutcome::Rejected(_)));
    assert_eq!(rejected.effects.rejections().count(), 1);
    assert_eq!(rejected.effects.wake, Some(active_wake));
    assert_eq!(rejected.effects.needs_tick, active_wake.needs_tick());
    assert_eq!(
        rejected.effects.needs_visual_frame,
        active_wake.needs_visual_frame()
    );
    assert!(
        !rejected
            .effects
            .events
            .iter()
            .any(|event| matches!(event, CanvasEvent::FocusRootChanged { .. })),
        "Rejected commit must not drain unrelated pending effects: {:?}",
        rejected.effects.events
    );

    // 2. Noop plan populates wake + mirror flags without draining engine pending effects.
    let mut noop_plan = plan_mindmap_command(
        &store,
        &MindmapPolicy::default(),
        &LayoutGeometry::from_view(&store, engine.view()),
        &mut LayoutScratch::default(),
        &MindmapCommand::ToggleFold { node: root },
    )
    .unwrap();
    noop_plan.create_nodes.clear();
    noop_plan.changes.clear();
    let noop = apply_mindmap_plan_to_engine(&mut engine, &mut store, &noop_plan, true);
    assert_eq!(noop.apply_outcome, ApplyOutcome::Noop);
    assert!(noop.effects.events.is_empty());
    assert_eq!(noop.effects.wake, Some(active_wake));
    assert_eq!(noop.effects.needs_tick, active_wake.needs_tick());
    assert_eq!(
        noop.effects.needs_visual_frame,
        active_wake.needs_visual_frame()
    );

    // The earlier pending FocusRootChanged event must still be intact in the engine.
    let drained = engine.take_pending_effects();
    assert!(
        drained
            .events
            .iter()
            .any(|event| matches!(event, CanvasEvent::FocusRootChanged { root: Some(id), .. } if *id == root)),
        "pending FocusRootChanged should survive Rejected and Noop commits: {:?}",
        drained.events
    );

    // 3. Even when idle (no motion/redraw), Rejected and Noop still report Some(idle_wake).
    let _ = engine.settle_animations();
    let _ = engine.take_pending_effects();
    let idle_wake = engine.wake_demand();
    assert!(!idle_wake.needs_tick());
    let idle_rejected = apply_mindmap_plan_to_engine(&mut engine, &mut store, &stale_plan, false);
    assert!(matches!(
        idle_rejected.apply_outcome,
        ApplyOutcome::Rejected(_)
    ));
    assert_eq!(idle_rejected.effects.wake, Some(idle_wake));
    assert_eq!(idle_rejected.effects.needs_tick, idle_wake.needs_tick());
    assert_eq!(
        idle_rejected.effects.needs_visual_frame,
        idle_wake.needs_visual_frame()
    );
    let idle_noop = apply_mindmap_plan_to_engine(&mut engine, &mut store, &noop_plan, false);
    assert_eq!(idle_noop.apply_outcome, ApplyOutcome::Noop);
    assert_eq!(idle_noop.effects.wake, Some(idle_wake));
    assert_eq!(idle_noop.effects.needs_tick, idle_wake.needs_tick());
    assert_eq!(
        idle_noop.effects.needs_visual_frame,
        idle_wake.needs_visual_frame()
    );
}

#[test]
fn fold_compaction_does_not_teleport_hidden_members_of_pinned_collapsed_container() {
    let mut rows: Graph = Graph::new();
    let root = rows.add_node(card(0., 0.));
    let frame_rect = CanvasRect::new(CanvasPoint::new(2000., 1000.), CanvasSize::new(220., 140.));
    let frame = rows.add_node(
        Node::container_frame(
            "frame",
            CanvasRect::new(CanvasPoint::new(200., 0.), CanvasSize::new(220., 140.)),
            (),
        )
        .with_branch_parent(root, 0)
        .with_branch_side(BranchSide::Right)
        .with_container_collapsed(true),
    );
    let member_pos = CanvasPoint::new(2020., 1030.);
    let member = rows.add_node(
        Node::new("member", member_pos, ())
            .with_sizing(NodeSizing::fixed(60., 40.))
            .with_container(frame),
    );
    let projected_member = rows.add_node(
        Node::new("projected-member", CanvasPoint::new(220., 30.), ())
            .with_sizing(NodeSizing::fixed(60., 40.))
            .with_container(frame),
    );
    let projected_member_pos = CanvasPoint::new(2040., 1060.);
    let inner_frame_pos = CanvasPoint::new(2080., 1040.);
    let inner_frame = rows.add_node(
        Node::container_frame(
            "inner",
            CanvasRect::new(inner_frame_pos, CanvasSize::new(100., 70.)),
            (),
        )
        .with_container(frame),
    );
    let deep_member_pos = CanvasPoint::new(2095., 1055.);
    let deep_member = rows.add_node(
        Node::new("deep", deep_member_pos, ())
            .with_sizing(NodeSizing::fixed(40., 30.))
            .with_container(inner_frame),
    );
    let folded_sibling = rows.add_node(
        card(200., 260.)
            .with_branch_parent(root, 1)
            .with_branch_side(BranchSide::Right)
            .with_collapsed(true),
    );
    let _hidden_leaf = rows.add_node(
        card(420., 260.)
            .with_branch_parent(folded_sibling, 0)
            .with_branch_side(BranchSide::Right),
    );
    let visible_sibling = rows.add_node(
        card(200., 520.)
            .with_branch_parent(root, 2)
            .with_branch_side(BranchSide::Right),
    );

    let store = GraphStore::new(rows);
    let mut engine = CanvasEngine::new(CanvasProfile::mindmap());
    engine.sync(&store);
    assert!(engine.set_view_container_rect_overrides([(frame, frame_rect)]));
    assert!(engine.set_view_layout_overrides(
        root,
        [(projected_member, projected_member_pos)],
        false,
    ));
    assert_eq!(
        engine.view().view_resting_pos(frame),
        Some(frame_rect.origin)
    );
    assert_eq!(
        engine.view().view_resting_pos(projected_member),
        Some(projected_member_pos)
    );

    let mut policy = MindmapPolicy::default();
    policy.layout = MindmapLayout::Right;
    let mut scratch = LayoutScratch::default();
    sync_fold_compaction(&store, &mut engine, &policy, &mut scratch, false).unwrap();

    // The collapsed container remains pinned at its view_container_rect_override while visible
    // siblings still compact cleanly.
    assert_eq!(
        engine.view().view_resting_pos(frame),
        Some(frame_rect.origin)
    );
    assert!(
        engine.view().view_resting_pos(visible_sibling).unwrap().y < 520.,
        "visible sibling should still compact upward"
    );

    // Unfolding the pinned container reveals all direct, projected, and nested members right
    // where they belong inside `frame_rect`, never teleported by `placed_pos - overridden_pos`.
    assert!(engine.set_view_container_collapsed(&store, frame, Some(false)));
    assert_eq!(engine.view().view_resting_pos(member), Some(member_pos));
    assert_eq!(
        engine.view().view_resting_pos(projected_member),
        Some(projected_member_pos)
    );
    assert_eq!(
        engine.view().view_resting_pos(inner_frame),
        Some(inner_frame_pos)
    );
    assert_eq!(
        engine.view().view_resting_pos(deep_member),
        Some(deep_member_pos)
    );
    for id in [member, projected_member, inner_frame, deep_member] {
        let pos = engine.view().view_resting_pos(id).unwrap();
        assert!(
            frame_rect.contains_point(pos),
            "unfolded member {id:?} at {pos:?} must remain inside pinned frame {frame_rect:?}"
        );
    }
}

#[test]
fn fold_compaction_preserves_members_of_pinned_expanded_inner_container_inside_unpinned_collapsed_outer()
 {
    let mut rows: Graph = Graph::new();
    let root = rows.add_node(card(0., 0.));
    let folded_sibling = rows.add_node(
        card(200., 0.)
            .with_branch_parent(root, 0)
            .with_branch_side(BranchSide::Right)
            .with_collapsed(true),
    );
    let _hidden_leaf = rows.add_node(
        card(420., 0.)
            .with_branch_parent(folded_sibling, 0)
            .with_branch_side(BranchSide::Right),
    );
    let outer_origin = CanvasPoint::new(200., 460.);
    let outer = rows.add_node(
        Node::container_frame(
            "outer",
            CanvasRect::new(outer_origin, CanvasSize::new(320., 220.)),
            (),
        )
        .with_branch_parent(root, 1)
        .with_branch_side(BranchSide::Right)
        .with_container_collapsed(true),
    );
    let outer_direct_pos = CanvasPoint::new(220., 490.);
    let outer_direct = rows.add_node(
        Node::new("outer-direct", outer_direct_pos, ())
            .with_sizing(NodeSizing::fixed(60., 40.))
            .with_container(outer),
    );
    let inner_pinned_rect =
        CanvasRect::new(CanvasPoint::new(2000., 1000.), CanvasSize::new(180., 120.));
    // Inner container is EXPANDED (not container_collapsed) and pinned in view_container_rect_overrides.
    let inner = rows.add_node(
        Node::container_frame(
            "inner",
            CanvasRect::new(CanvasPoint::new(300., 500.), CanvasSize::new(180., 120.)),
            (),
        )
        .with_container(outer),
    );
    let deep_pos = CanvasPoint::new(2025., 1030.);
    let deep = rows.add_node(
        Node::new("deep", deep_pos, ())
            .with_sizing(NodeSizing::fixed(50., 36.))
            .with_container(inner),
    );
    let deep_projected = rows.add_node(
        Node::new("deep-projected", CanvasPoint::new(315., 525.), ())
            .with_sizing(NodeSizing::fixed(50., 36.))
            .with_container(inner),
    );
    let deep_projected_pos = CanvasPoint::new(2090., 1060.);

    let store = GraphStore::new(rows);
    let mut engine = CanvasEngine::new(CanvasProfile::mindmap());
    engine.sync(&store);
    assert!(engine.set_view_container_rect_overrides([(inner, inner_pinned_rect)]));
    assert!(engine.set_view_layout_overrides(root, [(deep_projected, deep_projected_pos)], false,));

    let mut policy = MindmapPolicy::default();
    policy.layout = MindmapLayout::Right;
    let mut scratch = LayoutScratch::default();
    sync_fold_compaction(&store, &mut engine, &policy, &mut scratch, false).unwrap();

    // Unpinned collapsed outer container compacts upward.
    let outer_after = engine.view().view_resting_pos(outer).unwrap();
    let outer_delta = outer_after - outer_origin;
    assert!(
        outer_delta.y < -50.,
        "expected unpinned outer container to compact upward, got delta {outer_delta:?}"
    );

    // Unfolding outer reveals `inner` pinned at `inner_pinned_rect` with both `deep` and
    // `deep_projected` anchored inside `inner_pinned_rect` (never teleported by `outer_delta`),
    // while `outer_direct` (not inside `inner`) still moved cleanly with `outer`.
    assert!(engine.set_view_container_collapsed(&store, outer, Some(false)));
    assert_eq!(
        engine.view().view_resting_pos(outer_direct),
        Some(outer_direct_pos + outer_delta)
    );
    assert_eq!(
        engine.view().view_resting_pos(inner),
        Some(inner_pinned_rect.origin)
    );
    assert_eq!(engine.view().view_resting_pos(deep), Some(deep_pos));
    assert_eq!(
        engine.view().view_resting_pos(deep_projected),
        Some(deep_projected_pos)
    );
    for id in [deep, deep_projected] {
        let pos = engine.view().view_resting_pos(id).unwrap();
        assert!(
            inner_pinned_rect.contains_point(pos),
            "unfolded member {id:?} at {pos:?} must remain anchored inside pinned inner {inner_pinned_rect:?}"
        );
    }
}

#[test]
fn focus_visibility_round_trips_scope_geometry_hulls_and_routing() {
    for coordinates in [
        LayoutCoordinatePolicy::ProjectedView,
        LayoutCoordinatePolicy::ProjectedNodesOnly,
    ] {
        let mut graph: Graph = Graph::new();
        let focus = graph.add_node(card(20., 40.));
        let root = graph.add_node(card(180., 260.));
        let owner = graph.add_node(Node::container_frame(
            "owner",
            CanvasRect::new(CanvasPoint::new(0., 500.), CanvasSize::new(240., 180.)),
            (),
        ));
        let member = graph.add_node(card(40., 540.).with_container(owner));
        let edge = graph.add_edge(Edge::between_nodes(root, member));
        let mut store = GraphStore::new(graph);
        let mut engine = CanvasEngine::new(CanvasProfile::projected_mindmap());
        engine.set_layout_coordinate_policy(coordinates);
        engine.set_reduce_motion(true);
        let size = ViewSize::new(800., 600.);
        let render = |engine: &mut CanvasEngine, store: &GraphStore| {
            let mount = engine.begin_frame(store, size);
            engine.finish_frame(store, mount, [])
        };
        render(&mut engine, &store);
        let rect = CanvasRect::new(CanvasPoint::new(440., 200.), CanvasSize::new(240., 180.));
        let position = CanvasPoint::new(480., 240.);
        let label = CanvasPoint::new(340., 270.);
        engine.apply_projected_scope_patch(
            &store,
            root,
            [(member, position)],
            [(owner, rect)],
            [DerivedEdgeRoute::new(edge, vec![label]).with_label_center(Some(label))],
            true,
            false,
        );
        let layouts = engine.view().view_layout_overrides().clone();
        let hull_bounds = engine.view().container_hull(owner).unwrap().bounds();
        let padding = CanvasPoint::new(position.x - 12., position.y + 40.);
        let options = RevealOptions::default().with_allow_exit_focus_root(true);
        for exit in ["direct", "reveal", "compacted", "delete"] {
            assert!(engine.set_focus_root(&store, Some(focus)));
            let hidden = render(&mut engine, &store);
            assert!(!hidden.foreground_nodes.iter().any(|n| n.id == member));
            assert!(!engine.has_active_derived_route(edge));
            assert_eq!(engine.view().view_layout_overrides(), &layouts);
            assert_eq!(
                engine.view().view_container_rect_overrides().get(&owner),
                Some(&rect)
            );
            assert!(engine.view().is_node_projected(root));
            match exit {
                "direct" => assert!(engine.set_focus_root(&store, None)),
                "reveal" => {
                    engine.reveal_node(&store, member, options, None).unwrap();
                }
                "compacted" => {
                    reveal_node_compacted(
                        &store,
                        &mut engine,
                        &MindmapPolicy::default(),
                        &mut LayoutScratch::default(),
                        member,
                        options,
                        None,
                    )
                    .unwrap()
                    .unwrap();
                }
                "delete" => {
                    engine.select_node(&store, Some(focus));
                    engine.delete_selection(&mut store);
                    assert!(store.node(focus).is_none());
                }
                _ => unreachable!(),
            }
            let visible = render(&mut engine, &store);
            assert_eq!(engine.view().focus_root(), None);
            assert_eq!(engine.view().view_layout_overrides(), &layouts);
            assert_eq!(engine.view().node_rect(&store, owner), Some(rect));
            let hull = engine.view().container_hull(owner).unwrap();
            assert_eq!(hull.bounds(), hull_bounds, "{exit}");
            assert!(hull.contains_point(padding), "{exit}");
            let point = engine.viewport().screen_point_for_canvas(padding).unwrap();
            assert_eq!(
                engine.view().pick_node(&store, point),
                Some(owner),
                "{exit}"
            );
            assert!(
                visible
                    .foreground_nodes
                    .iter()
                    .any(|n| n.id == member && n.pos == position)
            );
            assert!(engine.has_active_derived_route(edge), "{exit}");
            assert_eq!(
                engine.view().edge_route(edge).unwrap().path.label.point,
                label
            );
        }
        engine.clear_projected_scope(&store, root, false);
        assert!(!engine.has_active_derived_route(edge));
        assert!(engine.view().view_container_rect_overrides().is_empty());
        assert!(!engine.view().is_node_projected(member));
    }
}

#[test]
fn compacted_peeks_and_return_stack_keep_projected_sibling_locked() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(40., 40.));
    let b = graph.add_node(card(120., 300.));
    let child = graph.add_node(card(300., 300.).with_branch_parent(b, 0));
    let mut engine = CanvasEngine::new(CanvasProfile::projected_mindmap());
    engine.set_layout_coordinate_policy(LayoutCoordinatePolicy::ProjectedNodesOnly);
    engine.set_viewport_size(ViewSize::new(800., 600.));
    engine.sync(&graph);
    let pos = CanvasPoint::new(600., 200.);
    engine.set_view_layout_overrides(b, [(child, pos)], false);
    let check = |e: &CanvasEngine| {
        assert_eq!(e.view().view_resting_pos(child), Some(pos));
        assert!(e.view().locks_node_coordinates(b) && e.view().locks_node_coordinates(child));
    };
    let policy = MindmapPolicy::default();
    let mut scratch = LayoutScratch::default();
    let options = RevealOptions::default().with_allow_exit_focus_root(true);
    let compact = CompactionOptions::new(false);
    for focus in [None, Some(a)] {
        engine.set_focus_root(&graph, focus);
        begin_peek_reveal_compacted(
            &graph,
            &mut engine,
            &policy,
            &mut scratch,
            RevealTarget::Node(child),
            options,
            compact,
            None,
        )
        .unwrap()
        .unwrap();
        check(&engine);
        end_peek_reveal_compacted(&graph, &mut engine, &policy, &mut scratch, compact, None)
            .unwrap()
            .unwrap();
        assert_eq!(engine.view().focus_root(), focus);
        check(&engine);
    }
    let (plan, _) = reveal_node_compacted(
        &graph,
        &mut engine,
        &policy,
        &mut scratch,
        child,
        options,
        None,
    )
    .unwrap()
    .unwrap();
    let mut stack = RevealReturnStack::default();
    stack.push(plan.restore, ());
    pop_reveal_return_compacted(
        &mut stack,
        &graph,
        &mut engine,
        &policy,
        &mut scratch,
        compact,
        None,
    )
    .unwrap()
    .unwrap();
    assert_eq!(engine.view().focus_root(), Some(a));
    check(&engine);
    engine.set_focus_root(&graph, Some(b));
    engine.set_view_collapsed_with_animation(&graph, b, Some(true), false);
    let (same_scope, _) = reveal_node_compacted(
        &graph,
        &mut engine,
        &policy,
        &mut scratch,
        child,
        options,
        None,
    )
    .unwrap()
    .unwrap();
    assert_eq!(same_scope.unfolded_ancestors, [b]);
    assert_eq!(engine.view().focus_root(), Some(b));
    check(&engine);
}

#[test]
fn official_drop_handler_preserves_projected_roots_and_commits_free_or_structural_edits() {
    for case in ["blank", "contained", "mixed", "attach", "cleared"] {
        let attach = matches!(case, "attach" | "cleared");
        let mut graph: Graph = Graph::new();
        let original = CanvasPoint::new(10., 400.);
        let mut topic = card(original.x, original.y);
        let mut profile = CanvasProfile::projected_mindmap();
        if case == "contained" {
            let bounds = CanvasRect::new(CanvasPoint::new(0., 50.), CanvasSize::new(220., 450.));
            let owner = graph.add_node(Node::container_frame("frame", bounds, ()));
            topic = topic
                .with_container(owner)
                .with_extent(NodeExtent::Unbounded);
            profile.drop.enable_container_drop = true;
        }
        let locked = graph.add_node(topic);
        let free = graph.add_node(card(350., 100.));
        let mut store = GraphStore::new(graph);
        let original_container = store.node(locked).unwrap().container;
        let mut engine = CanvasEngine::new(profile);
        let snap_back = matches!(case, "blank" | "contained");
        if case == "mixed" {
            engine.set_layout_coordinate_policy(LayoutCoordinatePolicy::ProjectedNodesOnly);
        }
        let size = ViewSize::new(900., 640.);
        engine.sync(&store);
        let projected = CanvasPoint::new(100., 100.);
        engine.set_view_layout_overrides(locked, [(locked, projected)], false);
        if case == "mixed" {
            engine.set_selection(
                &store,
                Selection {
                    nodes: [locked, free].into_iter().collect(),
                    ..Default::default()
                },
            );
        }
        let mount = engine.begin_frame(&store, size);
        engine.finish_frame(&store, mount, []);
        let sample = |x, y| {
            PointerSample::new(
                ViewPoint::new(x, y),
                PointerButton::Left,
                ModifiersState::default(),
                size,
                1.,
                1,
            )
        };
        let start = sample(150., 140.);
        let end = if attach {
            sample(400., 140.)
        } else {
            sample(250., 340.)
        };
        let before = DocumentStamp::of(&store);
        let ctx = InputContext::default();
        engine.dispatch(&mut store, CanvasInput::PointerDown(start), ctx);
        engine.dispatch(&mut store, CanvasInput::PointerMove(end), ctx);
        let mut called = false;
        let mut committed = None;
        let effects = engine.dispatch_with_drop_handler(
            &mut store,
            CanvasInput::PointerUp(end),
            ctx,
            |store, view, request| {
                called = true;
                assert_eq!(
                    matches!(request.preview.intent, DropIntent::Canvas { .. }),
                    !attach
                );
                let (outcome, plan) = handle_mindmap_drop_detailed(
                    store,
                    &MindmapPolicy::default(),
                    view,
                    &mut LayoutScratch::default(),
                    request,
                    |_, _| unreachable!(),
                    |_| None,
                );
                assert_eq!(
                    matches!(outcome, DropCommitOutcome::Unhandled),
                    snap_back,
                    "{case} {outcome:?}"
                );
                committed = plan;
                outcome
            },
        );
        assert!(called, "{case}");
        assert_eq!(store.node(locked).unwrap().pos, original);
        let mut expected = projected;
        if snap_back {
            assert_eq!(store.node(locked).unwrap().container, original_container);
            assert!(committed.is_none());
            assert_eq!(DocumentStamp::of(&store), before);
        } else {
            let plan = committed.unwrap();
            if case == "cleared" {
                let stamp = DocumentStamp::of(&store);
                engine.clear_projected_scope(&store, locked, false);
                let camera = engine.viewport();
                assert!(!engine.view().is_node_projected(locked));
                let returned =
                    MindmapCommitReport::after_drop(&mut engine, &store, &plan, effects, None)
                        .unwrap_err();
                assert!(matches!(
                    returned.last_apply_outcome(),
                    Some(ApplyOutcome::Applied(_))
                ));
                assert!(!engine.view().is_node_projected(locked));
                assert_eq!(engine.viewport(), camera);
                assert_eq!(DocumentStamp::of(&store), stamp);
                continue;
            }
            assert!(plan.changes.iter().all(|c| !matches!(c, GraphChange::MoveNodes(moves) if moves.iter().any(|(id,_)| *id==locked))));
            MindmapCommitReport::after_drop(&mut engine, &store, &plan, effects, None).unwrap();
            if case == "mixed" {
                assert_eq!(store.node(free).unwrap().pos, CanvasPoint::new(450., 300.));
            } else {
                assert_eq!(store.node(locked).unwrap().branch_parent, Some(free));
                expected = plan.projected_positions[&locked];
                assert_ne!(expected, projected);
            }
        }
        engine.settle_animations();
        assert_eq!(engine.presented_pos(locked), Some(expected), "{case}");
        assert!(engine.view().locks_node_coordinates(locked));
    }
}

#[test]
fn projected_tidy_reflow_and_insert_preserve_locked_document_positions() {
    for policy in [
        LayoutCoordinatePolicy::ProjectedView,
        LayoutCoordinatePolicy::ProjectedNodesOnly,
    ] {
        let mut graph: Graph = Graph::new();
        let root = graph.add_node(card(10., 10.));
        let child = graph.add_node(
            card(30., 400.)
                .with_branch_parent(root, 0)
                .with_branch_side(BranchSide::Right),
        );
        let new_id = NodeId::from_u64(100);
        for command in [
            MindmapCommand::ReflowOnSizeChange {
                changed_nodes: vec![root],
                anchor: Some(root),
            },
            MindmapCommand::TidySubtree {
                root,
                clear_manual_offsets: false,
                rebalance_wings: false,
            },
            MindmapCommand::InsertChild {
                parent: root,
                new_node: PendingNodeSpec::new(new_id, CanvasSize::new(100., 80.)),
                side: Some(BranchSide::Right),
            },
        ] {
            let mut store = GraphStore::new(graph.clone());
            let mut engine = CanvasEngine::default();
            engine.set_layout_coordinate_policy(policy);
            let projected = CanvasPoint::new(200., 150.);
            let old_child = CanvasPoint::new(260., 380.);
            engine.apply_projected_scope_patch(
                &store,
                root,
                [(root, projected), (child, old_child)],
                [],
                [],
                true,
                false,
            );
            let plan = plan_mindmap_command(
                &store,
                &MindmapPolicy::default(),
                &LayoutGeometry::from_view(&store, engine.view()),
                &mut LayoutScratch::default(),
                &command,
            )
            .unwrap();
            for change in &plan.changes {
                if let GraphChange::MoveNodes(moves) = change {
                    assert!(moves.iter().all(|(id, _)| *id != root && *id != child));
                }
            }
            let next = plan.projected_positions[&child];
            assert_ne!(next, old_child);
            assert!(next.x > projected.x);
            let before = DocumentStamp::of(&store);
            let report = apply_mindmap_plan_to_engine(&mut engine, &mut store, &plan, false);
            if matches!(command, MindmapCommand::InsertChild { .. }) {
                assert!(matches!(report.apply_outcome, ApplyOutcome::Applied(_)));
                assert_eq!(store.node(new_id).unwrap().branch_parent, Some(root));
            } else {
                assert!(plan.changes.is_empty());
                assert!(matches!(report.apply_outcome, ApplyOutcome::Noop));
                assert_eq!(DocumentStamp::of(&store), before);
                assert!(report.effects.redraw);
                assert!(report.effects.committed_receipts().next().is_none());
            }
            assert_eq!(store.node(root).unwrap().pos, CanvasPoint::new(10., 10.));
            assert_eq!(store.node(child).unwrap().pos, CanvasPoint::new(30., 400.));
            assert_eq!(engine.presented_pos(root), Some(projected));
            assert_eq!(engine.presented_pos(child), Some(next));
            if plan.create_nodes.is_empty() {
                store
                    .apply_changes(&[GraphChange::MoveNodes(vec![(
                        root,
                        CanvasPoint::new(20., 10.),
                    )])])
                    .unwrap();
                engine.sync(&store);
                engine.clear_projected_scope(&store, root, false);
                let rejected = apply_mindmap_plan_to_engine(&mut engine, &mut store, &plan, false);
                assert!(matches!(rejected.apply_outcome, ApplyOutcome::Rejected(_)));
                assert_eq!(
                    engine.presented_pos(child),
                    Some(store.node(child).unwrap().pos)
                );
            }
        }
    }
}

#[test]
fn semantic_plan_installs_locked_frame_and_positions_only_in_the_originating_view() {
    let mut graph: Graph = Graph::new();
    let parent = graph.add_node(card(10., 10.));
    let child = graph.add_node(card(100., 380.));
    let bounds = CanvasRect::new(CanvasPoint::new(10., 500.), CanvasSize::new(200., 120.));
    let frame = graph.add_node(Node::container_frame("frame", bounds, ()));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::new(CanvasProfile::projected_mindmap());
    let parent_pos = CanvasPoint::new(250., 100.);
    let projected_frame = CanvasRect::new(CanvasPoint::new(120., 350.), bounds.size);
    engine.apply_projected_scope_patch(
        &store,
        parent,
        [(parent, parent_pos), (child, CanvasPoint::new(160., 370.))],
        [(frame, projected_frame)],
        [],
        true,
        false,
    );
    let request = DropRequest::new(
        DropPreview::new(
            DropIntent::AsChild {
                parent,
                side: BranchSide::Right,
            },
            None,
            None,
        ),
        vec![child],
        vec![child],
        CanvasPoint::default(),
        CanvasPoint::default(),
        None,
        ChangeBatch::new(vec![
            GraphChange::ResizeNode {
                node: frame,
                sizing: NodeSizing::fixed(300., 160.),
            },
            GraphChange::SetContainer {
                node: child,
                container: Some(frame),
            },
        ])
        .with_stamp(DocumentStamp::of(&store)),
    );
    let plan = plan_external_mindmap_drop(
        &store,
        engine.view(),
        &request,
        &MindmapPolicy::default(),
        &mut LayoutScratch::default(),
        None,
    )
    .unwrap();
    assert!(plan.changes.iter().all(|c| !matches!(
        c,
        GraphChange::MoveNodes(_) | GraphChange::ResizeNode { .. }
    )));
    let result = apply_mindmap_plan_to_engine(&mut engine, &mut store, &plan, false);
    assert!(matches!(result.apply_outcome, ApplyOutcome::Applied(_)));
    assert_eq!(store.node(child).unwrap().branch_parent, Some(parent));
    assert_eq!(store.node(child).unwrap().container, Some(frame));
    assert_eq!(store.node(child).unwrap().pos, CanvasPoint::new(100., 380.));
    assert_eq!(
        store.node(frame).unwrap().sizing,
        NodeSizing::fixed_size(bounds.size)
    );
    assert_eq!(
        engine.view().node_rect(&store, frame).unwrap().size,
        CanvasSize::new(300., 160.)
    );
    assert_eq!(engine.view().view_resting_pos(parent), Some(parent_pos));
    let position = plan.projected_positions[&child];
    assert!(position.x > parent_pos.x);
    assert_eq!(engine.view().view_resting_pos(child), Some(position));
    engine.clear_projected_scope(&store, parent, false);
    assert_eq!(
        engine.view().view_resting_pos(child),
        Some(store.node(child).unwrap().pos)
    );
    assert_eq!(engine.view().node_rect(&store, frame), Some(bounds));
}
