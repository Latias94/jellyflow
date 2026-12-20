use super::*;
use jellyflow_layout::ContainerFitOptions;

fn forest() -> GraphStore {
    let mut target = card(4, 2, Right);
    target.pos = CanvasPoint::new(-2000., -900.);
    GraphStore::new(graph([
        card(1, 0, Auto),
        card(2, 1, Right).with_collapsed(true),
        card(3, 1, Right).with_collapsed(true),
        target,
        card(5, 3, Right),
        card(6, 0, Auto),
        card(7, 6, Right).with_collapsed(true),
        card(8, 7, Right),
        card(9, 0, Auto).with_collapsed(true),
    ]))
}

fn roots(engine: &CanvasEngine) -> Vec<NodeId> {
    engine
        .view()
        .view_layout_overrides()
        .keys()
        .copied()
        .collect()
}

#[test]
fn revealing_a_visible_node_preserves_the_pending_mount() {
    let s = GraphStore::new(graph([card(1, 0, Auto)]));
    let mut engine = CanvasEngine::default();
    let mount = engine.begin_frame(&s, ViewSize::new(800., 600.));
    let (plan, _) = reveal_node_compacted(
        &s,
        &mut engine,
        &MindmapPolicy::default(),
        &mut LayoutScratch::default(),
        id(1),
        RevealOptions::default(),
        None,
    )
    .unwrap()
    .unwrap();
    assert_eq!(plan.outcome, RevealOutcome::Unchanged);
    let mut frame = engine.finish_frame(&s, mount, []);
    assert!(engine.publish_frame_hits(&mut frame, FrameHits::default()));
}

#[test]
fn sync_tracks_only_active_roots_and_reports_even_stationary_maps() {
    let s = forest();
    let mut engine = CanvasEngine::default();
    let mut scratch = LayoutScratch::default();
    let policy = MindmapPolicy::default();
    let mut sync = |e: &mut CanvasEngine| {
        sync_fold_compaction(&s as &dyn GraphSource, e, &policy, &mut scratch, false).unwrap()
    };
    assert!(sync(&mut engine));
    assert_eq!(roots(&engine), [id(1), id(6)]);
    assert!(!sync(&mut engine));
    assert!(!engine.view().view_layout_overrides()[&id(1)].contains_key(&id(4)));
    engine.set_view_collapsed(&s, id(2), Some(false));
    assert!(sync(&mut engine));
    assert!(engine.view().view_layout_overrides()[&id(1)].contains_key(&id(4)));
    engine.set_view_collapsed(&s, id(3), Some(false));
    assert!(sync(&mut engine));
    assert_eq!(roots(&engine), [id(6)]);
    engine.set_focus_root(&s, Some(id(7)));
    assert!(sync(&mut engine));
    assert_eq!(roots(&engine), [id(7)]);
    assert_eq!(
        engine.view().view_layout_overrides()[&id(7)][&id(7)],
        s.node(id(7)).unwrap().pos
    );
    assert!(!sync(&mut engine));
    engine.set_view_collapsed(&s, id(7), Some(false));
    assert!(sync(&mut engine));
    assert!(roots(&engine).is_empty());
    assert!(!sync(&mut engine));
    assert!(!s.can_undo());
}

#[test]
fn sync_ignores_container_fit_without_changing_the_callers_policy() {
    let s = GraphStore::new(graph([
        card(1, 0, Auto),
        card(2, 1, Right).with_is_container(true),
        card(3, 1, Right).with_collapsed(true),
        card(4, 3, Right),
        card(5, 0, Auto).with_container(id(2)),
    ]));
    let mut engine = CanvasEngine::default();
    let mut scratch = LayoutScratch::default();
    let mut policy = MindmapPolicy::default();
    engine.sync(&s);
    let expected = compact_view_for_fold(&s, engine.view(), &policy, id(1), &mut scratch).unwrap();
    policy.container_fit = Some(ContainerFitOptions::default().with_pinned_containers([id(2)]));
    let pinned = compact_view_for_fold(&s, engine.view(), &policy, id(1), &mut scratch).unwrap();
    assert_ne!(expected[&id(2)], pinned[&id(2)]);
    assert!(sync_fold_compaction(&s, &mut engine, &policy, &mut scratch, true).unwrap());
    assert_eq!(engine.view().view_layout_overrides()[&id(1)], expected);
    assert!(policy.container_fit.is_some());
    assert!(engine.is_layout_animating());
    assert!(!s.can_undo());
}

#[test]
fn solve_failure_preserves_other_roots_and_the_previous_camera() {
    let s = forest();
    let mut engine = CanvasEngine::default();
    engine.begin_frame(&s, ViewSize::new(320., 220.));
    let mut scratch = LayoutScratch::default();
    let mut policy = MindmapPolicy::default();
    sync_fold_compaction(&s, &mut engine, &policy, &mut scratch, false).unwrap();
    let previous = engine.view().view_layout_overrides().clone();
    let state = engine.view().save_state();
    policy.spacing.nodesep = f32::NAN;
    assert!(matches!(
        reveal_node_compacted(
            &s,
            &mut engine,
            &policy,
            &mut scratch,
            id(4),
            RevealOptions::default(),
            None
        ),
        Err(MindmapError::Layout(_))
    ));
    assert_eq!(engine.view().save_state(), state);
    assert_eq!(engine.view().view_layout_overrides(), &previous);
}

#[test]
fn two_pass_reveal_reframes_then_restores_folds_camera_and_surviving_selection() {
    let mut s = forest();
    let mut engine = CanvasEngine::new(CanvasProfile::mindmap_derived());
    let size = ViewSize::new(350., 240.);
    engine.begin_frame(&s, size);
    let policy = MindmapPolicy::default();
    let mut scratch = LayoutScratch::default();
    let mut returns = RevealReturnStack::default();
    engine.set_view_collapsed(&s, id(2), Some(true));
    sync_fold_compaction(&s, &mut engine, &policy, &mut scratch, false).unwrap();
    let previous = engine.view().view_layout_overrides().clone();
    let mut selection = Selection::default();
    selection.nodes.extend([id(1), id(9)]);
    selection.structural_branches.insert(id(2));
    engine.set_selection(&s, selection.clone());
    let initial = engine.viewport();
    let options = RevealOptions::default().with_restore_selection(true);
    for node in [id(99), id(4)] {
        assert!(
            reveal_node_compacted(
                &s,
                &mut engine,
                &policy,
                &mut scratch,
                node,
                options.with_allow_unfold(false),
                None
            )
            .unwrap()
            .is_none()
        );
    }
    let first = engine
        .plan_reveal(&s, RevealTarget::Node(id(4)), size, options)
        .unwrap();
    let mut reference = engine.clone();
    let (initial_plan, _) = reference.reveal_node(&s, id(4), options, None).unwrap();
    sync_fold_compaction(&s, &mut reference, &policy, &mut scratch, false).unwrap();
    let (second, _) = reference.reveal_node(&s, id(4), options, None).unwrap();
    let expected = RevealPlan::compose_two_phase(initial_plan, second);
    let (plan, effects) =
        reveal_node_compacted(&s, &mut engine, &policy, &mut scratch, id(4), options, None)
            .unwrap()
            .unwrap();
    assert_eq!(plan, expected);
    assert_eq!(plan.unfolded_ancestors, [id(2)]);
    assert_eq!(plan.restore, first.restore);
    assert_eq!(plan.restore.previous_selection, Some(selection.clone()));
    assert_eq!(plan.restore.previous_fold_overrides, [(id(2), Some(true))]);
    assert_ne!(first.target_viewport, plan.target_viewport);
    assert_eq!(plan.target_viewport, engine.viewport());
    assert!(effects.redraw && plan.moved);
    assert_eq!(
        effects
            .events
            .iter()
            .filter(|e| matches!(e, CanvasEvent::ViewportChanged { .. }))
            .count(),
        2
    );
    assert!(
        !engine
            .plan_reveal(&s, RevealTarget::Node(id(4)), size, options)
            .unwrap()
            .moved
    );
    assert!(engine.view().is_node_effectively_visible(id(4)));
    assert!(engine.view().is_collapsed(id(3)));
    returns.push(plan.restore);
    engine.select_node(&s, Some(id(4)));
    s.apply_changes(&[GraphChange::Delete {
        nodes: vec![id(9)],
        edges: vec![],
    }])
    .unwrap();
    let effects = returns
        .pop_and_restore(&s, &mut engine, &policy, &mut scratch, None)
        .unwrap()
        .unwrap();
    assert!(effects.redraw);
    assert!(
        effects
            .events
            .iter()
            .any(|e| matches!(e, CanvasEvent::SelectionChanged { .. }))
    );
    assert_eq!(engine.viewport(), initial);
    selection.nodes.remove(&id(9));
    assert_eq!(engine.view().selection(), &selection);
    assert_eq!(
        engine.view().save_state().fold_overrides.get(&id(2)),
        Some(&true)
    );
    assert!(!engine.view().is_node_effectively_visible(id(4)));
    assert_eq!(engine.view().view_layout_overrides(), &previous);
    assert!(returns.is_empty());
}

#[test]
fn animated_reveal_ends_at_the_compacted_card_instead_of_its_start_position() {
    let s = forest();
    let mut engine = CanvasEngine::default();
    let size = ViewSize::new(350., 240.);
    engine.begin_frame(&s, size);
    let policy = MindmapPolicy::default();
    let mut scratch = LayoutScratch::default();
    sync_fold_compaction(&s, &mut engine, &policy, &mut scratch, false).unwrap();
    let options = RevealOptions::default();
    let (plan, effects) = reveal_node_compacted(
        &s,
        &mut engine,
        &policy,
        &mut scratch,
        id(4),
        options,
        Some(ViewportTransition::FAST),
    )
    .unwrap()
    .unwrap();
    assert!(effects.needs_tick && engine.is_layout_animating());
    assert_eq!(plan.target_viewport, engine.viewport_destination());
    engine.set_reduce_motion(true);
    assert!(
        !engine
            .plan_reveal(&s, RevealTarget::Node(id(4)), size, options)
            .unwrap()
            .moved
    );
    assert!(!engine.needs_tick());
}

#[test]
fn focus_only_reveals_and_returns_rebuild_hoisted_compaction() {
    let s = forest();
    let mut engine = CanvasEngine::default();
    engine.begin_frame(&s, ViewSize::new(320., 220.));
    let policy = MindmapPolicy::default();
    let mut scratch = LayoutScratch::default();
    engine.set_focus_root(&s, Some(id(2)));
    sync_fold_compaction(&s, &mut engine, &policy, &mut scratch, false).unwrap();
    let mut returns = RevealReturnStack::default();
    let options = RevealOptions::default().with_allow_exit_focus_root(true);
    let (plan, effects) = reveal_node_compacted(
        &s,
        &mut engine,
        &policy,
        &mut scratch,
        id(6),
        options,
        Some(ViewportTransition::FAST),
    )
    .unwrap()
    .unwrap();
    assert!(plan.exit_focus_root && plan.unfolded_ancestors.is_empty());
    assert!(effects.needs_tick && effects.redraw);
    assert_eq!(roots(&engine), [id(1), id(6)]);
    returns.push(plan.restore);
    returns
        .pop_and_restore(&s, &mut engine, &policy, &mut scratch, None)
        .unwrap()
        .unwrap();
    assert_eq!(engine.view().focus_root(), Some(id(2)));
    assert_eq!(roots(&engine), [id(2)]);
}

#[test]
fn nested_and_merged_returns_keep_the_earliest_state_and_schedule_motion() {
    let s = forest();
    let policy = MindmapPolicy::default();
    let mut scratch = LayoutScratch::default();
    for merged in [false, true] {
        let mut engine = CanvasEngine::default();
        engine.begin_frame(&s, ViewSize::new(320., 220.));
        let mut stack = RevealReturnStack::default();
        for (old, target) in [(1, 4), (4, 5)] {
            engine.select_node(&s, Some(id(old)));
            let (plan, _) = reveal_node_compacted(
                &s,
                &mut engine,
                &policy,
                &mut scratch,
                id(target),
                RevealOptions::default().with_restore_selection(true),
                None,
            )
            .unwrap()
            .unwrap();
            if merged {
                stack.push_merged(plan.restore)
            } else {
                stack.push(plan.restore)
            }
        }
        assert_eq!(stack.len(), if merged { 1 } else { 2 });
        if !merged {
            stack
                .pop_and_restore(&s, &mut engine, &policy, &mut scratch, None)
                .unwrap()
                .unwrap();
            assert!(engine.view().is_collapsed(id(3)));
            assert!(!engine.view().is_collapsed(id(2)));
            assert!(engine.view().selection().nodes.contains(&id(4)));
        }
        let effects = stack
            .pop_and_restore(
                &s,
                &mut engine,
                &policy,
                &mut scratch,
                Some(ViewportTransition::FAST),
            )
            .unwrap()
            .unwrap();
        assert!(effects.redraw && effects.needs_tick);
        assert!(engine.view().is_collapsed(id(2)) && engine.view().is_collapsed(id(3)));
        assert!(engine.view().selection().nodes.contains(&id(1)));
        assert_eq!(engine.viewport_destination(), ViewportTransform::default());
    }
}

#[test]
fn returns_are_bounded_and_cannot_cross_reloads() {
    let s = forest();
    let reload = forest();
    let mut engine = CanvasEngine::default();
    let restore = |source: &GraphStore| {
        engine
            .plan_reveal(
                source,
                RevealTarget::Node(id(4)),
                ViewSize::new(320., 220.),
                RevealOptions::default(),
            )
            .unwrap()
            .restore
    };
    let first = restore(&s);
    let other = restore(&reload);
    let mut stack = RevealReturnStack::default();
    for _ in 0..=RevealReturnStack::MAX_LEN {
        stack.push(first.clone());
    }
    assert_eq!(stack.len(), RevealReturnStack::MAX_LEN);
    stack.push_merged(other.clone());
    assert_eq!(stack.len(), 1);
    stack.sync_document(s.document_key());
    assert!(stack.is_empty());
    stack.push(first.clone());
    stack.push(other);
    assert_eq!(stack.len(), 1);
    assert!(
        stack
            .pop_and_restore(
                &s,
                &mut engine,
                &MindmapPolicy::default(),
                &mut LayoutScratch::default(),
                None
            )
            .unwrap()
            .is_none()
    );
    assert!(stack.is_empty());
    stack.push(first);
    stack.clear();
    assert!(stack.is_empty());
}

#[test]
fn resetting_theme_preserves_local_state_but_drops_resting_overrides() {
    let s = forest();
    let mut engine = CanvasEngine::default();
    engine.select_node(&s, Some(id(7)));
    engine.set_focus_root(&s, Some(id(6)));
    engine.set_view_collapsed(&s, id(7), Some(true));
    sync_fold_compaction(
        &s,
        &mut engine,
        &MindmapPolicy::default(),
        &mut LayoutScratch::default(),
        false,
    )
    .unwrap();
    let state = engine.view().save_state();
    reset_theme(&mut engine, &s, CanvasProfile::default());
    assert_eq!(engine.view().save_state(), state);
    assert!(roots(&engine).is_empty());
}

#[test]
fn failed_cross_focus_reveal_preserves_the_entire_resting_layout() {
    let s = forest();
    let mut engine = CanvasEngine::default();
    engine.begin_frame(&s, ViewSize::new(350., 240.));
    engine.set_focus_root(&s, Some(id(1)));
    engine.set_view_collapsed(&s, id(2), Some(true));
    engine.select_node(&s, Some(id(3)));
    let mut scratch = LayoutScratch::default();
    let mut policy = MindmapPolicy::default();
    sync_fold_compaction(&s, &mut engine, &policy, &mut scratch, false).unwrap();
    let state = engine.view().save_state();
    let camera = engine.viewport();
    let previous = engine.view().view_layout_overrides().clone();
    assert_eq!(roots(&engine), [id(1)]);
    let resting = engine.view().view_resting_pos(id(3));
    assert_ne!(resting, Some(pos(&s, 3)));
    policy.spacing.nodesep = f32::NAN;
    let options = RevealOptions::default().with_allow_exit_focus_root(true);
    assert!(matches!(
        reveal_node_compacted(
            &s,
            &mut engine,
            &policy,
            &mut scratch,
            id(8),
            options,
            Some(ViewportTransition::FAST)
        ),
        Err(MindmapError::Layout(_))
    ));
    assert_eq!(engine.viewport(), camera);
    assert_eq!(engine.view().save_state(), state);
    assert_eq!(engine.view().focus_root(), Some(id(1)));
    assert!(engine.view().is_collapsed(id(2)));
    assert_eq!(engine.view().view_layout_overrides(), &previous);
    assert_eq!(engine.view().view_resting_pos(id(3)), resting);
    assert!(!engine.needs_tick());
}

#[test]
fn unindexed_forest_builds_one_shared_hierarchy_per_sync() {
    let store = GraphStore::new(graph((1..=100).flat_map(|i| {
        [
            card(i, 0, Auto).with_collapsed(true),
            card(i + 100, i, Right),
        ]
    })));
    let mut meter = Meter::new(&store);
    meter.scans = Some(Cell::new(0));
    let mut engine = CanvasEngine::default();
    let mut scratch = LayoutScratch::default();
    let policy = MindmapPolicy::default();
    assert!(sync_fold_compaction(&meter, &mut engine, &policy, &mut scratch, false).unwrap());
    assert_eq!(roots(&engine).len(), 100);
    assert!(!sync_fold_compaction(&meter, &mut engine, &policy, &mut scratch, false).unwrap());
    assert!(meter.scans.unwrap().get() < 12);
}
