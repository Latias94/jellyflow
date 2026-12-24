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
        .fold_compaction_overrides()
        .keys()
        .copied()
        .collect()
}

#[test]
fn fold_compaction_carries_non_branch_members_with_their_header() {
    let folded = Node::container_frame(
        "folded branch",
        CanvasRect::new(CanvasPoint::new(970., 680.), CanvasSize::new(260., 200.)),
        (),
    )
    .with_id(id(2))
    .with_branch_parent(id(1), 0)
    .with_collapsed(true)
    .with_container_collapsed(true);
    let mut member = card(4, 0, Auto).with_container(id(2));
    member.pos = folded.pos + CanvasPoint::new(40., 80.);
    let store = GraphStore::new(graph([card(1, 0, Auto), folded, card(3, 2, Right), member]));
    let mut engine = CanvasEngine::default();
    assert!(
        sync_fold_compaction(
            &store,
            &mut engine,
            &MindmapPolicy::default().with_layout(MindmapLayout::Right),
            &mut LayoutScratch::default(),
            false,
        )
        .unwrap()
    );
    assert!(!engine.view().is_node_effectively_visible(id(4)));
    let resting = &engine.view().fold_compaction_overrides()[&id(1)];
    let delta = resting[&id(2)] - pos(&store, 2);
    assert_ne!(delta, CanvasPoint::default());
    assert_eq!(resting.get(&id(4)), Some(&(pos(&store, 4) + delta)));
    assert!(!store.can_undo());
}

fn container_reveal_fixture() -> (GraphStore, CanvasEngine, MindmapPolicy) {
    let frame = Node::container_frame(
        "frame",
        CanvasRect::new(CanvasPoint::new(-2000., -900.), CanvasSize::new(450., 300.)),
        (),
    )
    .with_id(id(9));
    let mut target = card(4, 1, Right).with_container(frame.id);
    target.pos = frame.pos + CanvasPoint::new(35., 55.);
    let store = GraphStore::new(graph([
        card(1, 0, Auto),
        card(2, 1, Right).with_collapsed(true),
        card(3, 2, Right),
        target,
        frame,
    ]));
    let mut engine = CanvasEngine::default();
    engine.begin_frame(&store, ViewSize::new(350., 240.));
    assert!(engine.set_view_container_collapsed_with_animation(&store, id(9), Some(true), false));
    let policy = MindmapPolicy::default().with_layout(MindmapLayout::Right);
    sync_fold_compaction(
        &store,
        &mut engine,
        &policy,
        &mut LayoutScratch::default(),
        false,
    )
    .unwrap();
    assert!(!engine.view().is_node_effectively_visible(id(4)));
    (store, engine, policy)
}

#[test]
fn container_only_reveal_recompacts_and_return_recomputes_restored_layout() {
    let (mut store, mut engine, policy) = container_reveal_fixture();
    let mut scratch = LayoutScratch::default();
    let options = RevealOptions::default();
    let old = engine.view().fold_compaction_overrides()[&id(1)][&id(2)];
    let mut first_pass = engine.clone();
    let (first, _) = first_pass
        .reveal_node(&store, id(4), options, None)
        .unwrap();
    let (plan, _) = reveal_node_compacted(
        &store,
        &mut engine,
        &policy,
        &mut scratch,
        id(4),
        options,
        None,
    )
    .unwrap()
    .unwrap();
    assert_eq!(plan.unfolded_containers, [id(9)]);
    assert!(plan.unfolded_ancestors.is_empty());
    assert_eq!(plan.restore.unfolded_containers, [id(9)]);
    assert_eq!(
        plan.restore.previous_container_fold_overrides,
        [(id(9), Some(true))]
    );
    assert_ne!(plan.target_viewport, first.target_viewport);
    assert_eq!(engine.viewport(), plan.target_viewport);
    assert_ne!(engine.view().view_resting_pos(id(4)), Some(pos(&store, 4)));
    assert!(engine.view().is_node_effectively_visible(id(4)));
    let mut returns = RevealReturnStack::new();
    returns.push(plan.restore, ());
    store
        .apply_changes(&[GraphChange::ResizeNode {
            node: id(1),
            sizing: NodeSizing::fixed(260., 80.),
        }])
        .unwrap();
    pop_reveal_return_compacted(
        &mut returns,
        &store,
        &mut engine,
        &policy,
        &mut scratch,
        CompactionOptions::new(false),
        None,
    )
    .unwrap()
    .unwrap();
    assert!(returns.is_empty());
    assert_eq!(engine.view().container_fold_override(id(9)), Some(true));
    assert!(!engine.view().is_node_effectively_visible(id(4)));
    let expected =
        compact_view_for_fold(&store, engine.view(), &policy, id(1), &mut scratch).unwrap();
    assert_ne!(expected[&id(2)], old);
    assert_eq!(engine.view().fold_compaction_overrides()[&id(1)], expected);
}

#[test]
fn container_only_peek_reframes_at_the_compacted_position_and_refolds_on_return() {
    let (store, mut engine, policy) = container_reveal_fixture();
    let previous_layout = engine.view().fold_compaction_overrides().clone();
    let previous_camera = engine.viewport();
    let mut scratch = LayoutScratch::default();
    let compaction = CompactionOptions::new(false);
    let options = RevealOptions::default();
    let target = RevealTarget::Node(id(4));
    let mut first_pass = engine.clone();
    let (first, _) = first_pass
        .begin_peek_reveal(&store, target, options, None)
        .unwrap();
    let (plan, _) = begin_peek_reveal_compacted(
        &store,
        &mut engine,
        &policy,
        &mut scratch,
        target,
        options,
        compaction,
        None,
    )
    .unwrap()
    .unwrap();
    assert_eq!(plan.unfolded_containers, [id(9)]);
    assert!(plan.unfolded_ancestors.is_empty());
    assert_ne!(plan.target_viewport, first.target_viewport);
    assert_eq!(plan.target_viewport, engine.viewport());
    assert!(engine.is_peek_reveal_active());
    assert!(engine.view().fold_compaction_overrides()[&id(1)].contains_key(&id(4)));
    end_peek_reveal_compacted(&store, &mut engine, &policy, &mut scratch, compaction, None)
        .unwrap()
        .unwrap();
    assert!(!engine.is_peek_reveal_active());
    assert_eq!(engine.view().container_fold_override(id(9)), Some(true));
    assert_eq!(engine.viewport(), previous_camera);
    assert_eq!(engine.view().fold_compaction_overrides(), &previous_layout);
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
fn no_op_compacted_peeks_and_reveals_publish_pending_measurements() {
    let store = GraphStore::new(graph([card(1, 0, Auto).with_sizing(NodeSizing::default())]));
    let measured = CanvasSize::new(235., 97.);
    for peek in [false, true] {
        for preserve in [false, true] {
            let mut engine = CanvasEngine::default();
            let mount = engine.begin_frame(&store, ViewSize::new(800., 600.));
            let compaction = CompactionOptions::new(false).with_preserve_measured_roots(preserve);
            let result = if peek {
                begin_peek_reveal_compacted(
                    &store,
                    &mut engine,
                    &MindmapPolicy::default(),
                    &mut LayoutScratch::default(),
                    RevealTarget::Node(id(1)),
                    RevealOptions::default(),
                    compaction,
                    None,
                )
            } else {
                reveal_node_compacted_with_options(
                    &store,
                    &mut engine,
                    &MindmapPolicy::default(),
                    &mut LayoutScratch::default(),
                    id(1),
                    RevealOptions::default(),
                    compaction,
                    None,
                )
            };
            let (plan, _) = result.unwrap().unwrap();
            assert_eq!(plan.outcome, RevealOutcome::Unchanged);
            let mut frame = engine.finish_frame(
                &store,
                mount,
                [NodeMeasurement::new(
                    id(1),
                    measured,
                    PortMeasurement::Empty,
                )],
            );
            assert!(frame.geometry_measured, "peek={peek}, preserve={preserve}");
            assert_eq!(engine.view().node_size(id(1)), Some(measured));
            assert!(engine.publish_frame_hits(&mut frame, FrameHits::default()));
            assert_eq!(engine.is_peek_reveal_active(), peek);
        }
    }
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
    assert!(!engine.view().fold_compaction_overrides()[&id(1)].contains_key(&id(4)));
    engine.set_view_collapsed(&s, id(2), Some(false));
    assert!(sync(&mut engine));
    assert!(engine.view().fold_compaction_overrides()[&id(1)].contains_key(&id(4)));
    engine.set_view_collapsed(&s, id(3), Some(false));
    assert!(sync(&mut engine));
    assert_eq!(roots(&engine), [id(6)]);
    engine.set_focus_root(&s, Some(id(7)));
    assert!(sync(&mut engine));
    assert_eq!(roots(&engine), [id(7)]);
    assert_eq!(
        engine.view().fold_compaction_overrides()[&id(7)][&id(7)],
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
    assert_eq!(engine.view().fold_compaction_overrides()[&id(1)], expected);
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
    let previous = engine.view().fold_compaction_overrides().clone();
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
    assert_eq!(engine.view().fold_compaction_overrides(), &previous);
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
    let previous = engine.view().fold_compaction_overrides().clone();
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
    returns.push(plan.restore, ());
    engine.select_node(&s, Some(id(4)));
    s.apply_changes(&[GraphChange::Delete {
        nodes: vec![id(9)],
        edges: vec![],
    }])
    .unwrap();
    let (effects, ()) = pop_reveal_return_compacted(
        &mut returns,
        &s,
        &mut engine,
        &policy,
        &mut scratch,
        CompactionOptions::new(false),
        None,
    )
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
    assert_eq!(engine.view().fold_compaction_overrides(), &previous);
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
    returns.push(plan.restore, ());
    pop_reveal_return_compacted(
        &mut returns,
        &s,
        &mut engine,
        &policy,
        &mut scratch,
        CompactionOptions::new(false),
        None,
    )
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
            let restore = if merged && let Some((mut earlier, ())) = stack.pop() {
                assert!(earlier.merge(&plan.restore));
                earlier
            } else {
                plan.restore
            };
            stack.push(restore, ());
        }
        assert_eq!(stack.len(), if merged { 1 } else { 2 });
        if !merged {
            pop_reveal_return_compacted(
                &mut stack,
                &s,
                &mut engine,
                &policy,
                &mut scratch,
                CompactionOptions::new(false),
                None,
            )
            .unwrap()
            .unwrap();
            assert!(engine.view().is_collapsed(id(3)));
            assert!(!engine.view().is_collapsed(id(2)));
            assert!(engine.view().selection().nodes.contains(&id(4)));
        }
        let (effects, ()) = pop_reveal_return_compacted(
            &mut stack,
            &s,
            &mut engine,
            &policy,
            &mut scratch,
            CompactionOptions::new(true),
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
    let mut stack: jellyflow_mindmap::RevealReturnStack<u32> = jellyflow::RevealReturnStack::new();
    for i in 0..=RevealReturnStack::<u32>::MAX_LEN as u32 {
        stack.push(first.clone(), i);
    }
    assert_eq!(stack.len(), RevealReturnStack::<u32>::MAX_LEN);
    assert_eq!(
        stack.pop().unwrap().1,
        RevealReturnStack::<u32>::MAX_LEN as u32
    );
    stack.push(other, 100);
    let policy = MindmapPolicy::default();
    let mut scratch = LayoutScratch::default();
    let mut pop = |stack: &mut RevealReturnStack<u32>| {
        pop_reveal_return_compacted(
            stack,
            &s,
            &mut engine,
            &policy,
            &mut scratch,
            CompactionOptions::new(false),
            None,
        )
        .unwrap()
    };
    assert!(pop(&mut stack).is_none());
    assert!(stack.is_empty());
    stack.push(first, 123);
    assert_eq!(pop(&mut stack).unwrap().1, 123);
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
    let mut engine =
        CanvasEngine::new(CanvasProfile::default().with_motion(MotionProfile::instant()));
    engine.begin_frame(&s, ViewSize::new(350., 240.));
    engine.set_focus_root(&s, Some(id(1)));
    engine.set_view_collapsed(&s, id(2), Some(true));
    engine.select_node(&s, Some(id(3)));
    let mut scratch = LayoutScratch::default();
    let mut policy = MindmapPolicy::default();
    sync_fold_compaction(&s, &mut engine, &policy, &mut scratch, false).unwrap();
    assert!(!engine.needs_tick());
    let state = engine.view().save_state();
    let camera = engine.viewport();
    let previous = engine.view().fold_compaction_overrides().clone();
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
    assert_eq!(engine.view().fold_compaction_overrides(), &previous);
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

#[test]
fn compacted_fold_spawns_at_the_parent_and_animates_shifted_siblings() {
    let mut tree = forest().graph().clone();
    tree.nodes.get_mut(&id(3)).unwrap().collapsed = false;
    tree.nodes.get_mut(&id(5)).unwrap().collapsed = true;
    tree.add_node(card(10, 2, Right));
    tree.add_node(card(11, 5, Right));
    let mut s = GraphStore::new(tree);
    let mut engine = CanvasEngine::default();
    let mut scratch = LayoutScratch::default();
    let policy = MindmapPolicy::default();
    let settled = CompactionOptions::new(false);
    sync_fold_compaction_with_options(&s, &mut engine, &policy, &mut scratch, settled).unwrap();
    let sibling_before = engine.drop_probe_pos(id(3));
    let animate = CompactionOptions::default();
    assert!(toggle_fold_compacted(&s, &mut engine, &policy, &mut scratch, id(2), animate).unwrap());
    assert!(!engine.view().is_collapsed(id(2)));
    assert!(engine.view().is_node_effectively_visible(id(4)));
    assert!(engine.view().is_collapsed(id(5)));
    assert_eq!(engine.drop_probe_pos(id(4)), engine.drop_probe_pos(id(2)));
    assert_eq!(engine.drop_probe_pos(id(3)), sibling_before);
    let final_pos = engine.view().view_resting_pos(id(4));
    assert_ne!(final_pos, Some(pos(&s, 4)));
    assert_ne!(engine.view().view_resting_pos(id(3)), sibling_before);
    assert!(engine.is_layout_animating());
    for _ in 0..120 {
        if !engine.needs_tick() {
            break;
        }
        engine.dispatch(
            &mut s,
            CanvasInput::Tick { dt_secs: 1. / 60. },
            InputContext::default(),
        );
    }
    assert!(!engine.needs_tick());
    assert_eq!(engine.drop_probe_pos(id(4)), final_pos);
    assert!(
        !toggle_fold_compacted(&s, &mut engine, &policy, &mut scratch, id(4), settled).unwrap()
    );
    assert!(toggle_fold_compacted(&s, &mut engine, &policy, &mut scratch, id(2), settled).unwrap());
    assert!(!engine.view().is_node_effectively_visible(id(4)));
    assert_eq!(engine.drop_probe_pos(id(3)), sibling_before);
    assert!(!engine.needs_tick());
    assert!(!s.can_undo());
}

#[test]
fn failed_fold_compaction_preserves_the_previous_visibility_and_layout() {
    let s = forest();
    let mut engine = CanvasEngine::default();
    let mut scratch = LayoutScratch::default();
    let mut policy = MindmapPolicy::default();
    sync_fold_compaction(&s, &mut engine, &policy, &mut scratch, true).unwrap();
    let before = engine.view().save_state();
    let layouts = engine.view().fold_compaction_overrides().clone();
    let presented = engine.drop_probe_pos(id(2));
    policy.spacing.nodesep = f32::NAN;
    let result = toggle_fold_compacted(
        &s,
        &mut engine,
        &policy,
        &mut scratch,
        id(2),
        CompactionOptions::default(),
    );
    assert!(matches!(result, Err(MindmapError::Layout(_))));
    assert_eq!(engine.view().save_state(), before);
    assert_eq!(engine.view().fold_compaction_overrides(), &layouts);
    assert_eq!(engine.drop_probe_pos(id(2)), presented);
    assert!(engine.is_layout_animating());
    assert!(!engine.view().is_node_effectively_visible(id(4)));
}

fn auto_height_tree() -> GraphStore {
    let mut target = card(4, 2, Right);
    target.pos = CanvasPoint::new(-2200., -650.);
    GraphStore::new(graph([
        card(1, 0, Auto),
        card(2, 1, Right).with_collapsed(true),
        card(3, 1, Right).with_sizing(NodeSizing::fixed_width(100.)),
        target,
        card(5, 0, Auto).with_collapsed(true),
        card(6, 5, Right),
    ]))
}

fn measure_auto_height(s: &GraphStore, engine: &mut CanvasEngine, height: f32) {
    let mount = engine.begin_frame(s, ViewSize::new(800., 600.));
    let size = CanvasSize::new(100., height);
    engine.finish_frame(
        s,
        mount,
        [NodeMeasurement::new(id(3), size, PortMeasurement::Empty)],
    );
    assert_eq!(engine.view().node_size(id(3)), Some(size));
}

#[test]
fn unfolding_the_last_fold_keeps_auto_height_reflow_and_omits_stationary_maps() {
    let s = auto_height_tree();
    let mut engine = CanvasEngine::default();
    let mut scratch = LayoutScratch::default();
    let policy = MindmapPolicy::default();
    let preserve = CompactionOptions::new(false).with_preserve_measured_roots(true);
    engine.set_view_collapsed_with_animation(&s, id(2), Some(false), false);
    assert!(
        sync_fold_compaction_with_options(&s, &mut engine, &policy, &mut scratch, preserve)
            .unwrap()
    );
    assert_eq!(roots(&engine), [id(1)]);
    let unmeasured = engine.view().view_resting_pos(id(4));
    assert!(
        toggle_fold_compacted(&s, &mut engine, &policy, &mut scratch, id(2), preserve).unwrap()
    );
    measure_auto_height(&s, &mut engine, 260.);
    assert!(
        toggle_fold_compacted(&s, &mut engine, &policy, &mut scratch, id(2), preserve).unwrap()
    );
    assert!(engine.view().is_node_effectively_visible(id(4)));
    assert_eq!(roots(&engine), [id(1)]);
    let measured = engine.view().view_resting_pos(id(4));
    assert_ne!(measured, unmeasured);
    assert_ne!(measured, Some(pos(&s, 4)));
    assert_eq!(engine.drop_probe_pos(id(4)), measured);
    assert!(
        !sync_fold_compaction_with_options(&s, &mut engine, &policy, &mut scratch, preserve)
            .unwrap()
    );
    assert!(!engine.needs_tick());
    assert!(!s.can_undo());
}

#[test]
fn snapshot_animation_targets_the_recompacted_folded_view() {
    let mut g = auto_height_tree().graph().clone();
    g.nodes.get_mut(&id(2)).unwrap().origin = (0.5, 0.25);
    let mut s = GraphStore::new(g);
    let mut engine = CanvasEngine::default();
    let mut scratch = LayoutScratch::default();
    let policy = MindmapPolicy::default();
    sync_fold_compaction(&s, &mut engine, &policy, &mut scratch, false).unwrap();
    let prior_pos = engine.drop_probe_pos(id(2));
    let prior_rect = engine.view().node_rect(&s, id(2)).unwrap();
    let before = engine.capture_layout_rect_snapshot(&s);
    s.move_nodes([(id(1), CanvasPoint::new(450., 320.))])
        .unwrap();
    s.resize_node(id(2), NodeSizing::fixed(140., 90.)).unwrap();
    assert!(
        sync_and_animate_from_snapshot(&s, &mut engine, &policy, &mut scratch, &before, true)
            .unwrap()
    );
    assert!(engine.view().is_collapsed(id(2)));
    assert!(!engine.view().is_node_effectively_visible(id(4)));
    let rest = engine.view().view_resting_pos(id(2));
    assert_ne!(rest, prior_pos);
    assert_ne!(rest, Some(pos(&s, 2)));
    assert_eq!(engine.drop_probe_pos(id(2)), prior_pos);
    assert_eq!(
        engine.capture_layout_rect_snapshot(&s).sizes[&id(2)],
        prior_rect.size
    );
    engine.set_reduce_motion(true);
    assert_eq!(engine.drop_probe_pos(id(2)), rest);
    assert_eq!(
        engine.capture_layout_rect_snapshot(&s).sizes[&id(2)],
        CanvasSize::new(140., 90.)
    );
}

#[test]
fn compacted_peek_frames_settled_geometry_and_returns_to_updated_measurements() {
    let s = auto_height_tree();
    let mut engine = CanvasEngine::default();
    let mut scratch = LayoutScratch::default();
    let policy = MindmapPolicy::default();
    let preserve = CompactionOptions::new(false).with_preserve_measured_roots(true);
    let size = ViewSize::new(800., 600.);
    measure_auto_height(&s, &mut engine, 180.);
    engine.select_node(&s, Some(id(1)));
    sync_fold_compaction_with_options(&s, &mut engine, &policy, &mut scratch, preserve).unwrap();
    let original = engine.viewport();
    let old_rest = engine.view().view_resting_pos(id(2));
    let target = RevealTarget::NodeSubRect {
        node: id(4),
        local_rect: CanvasRect::new(CanvasPoint::new(12., 15.), CanvasSize::new(20., 12.)),
    };
    let options = RevealOptions::default().with_restore_selection(true);
    let first = engine.plan_reveal(&s, target, size, options).unwrap();
    let (plan, effects) = begin_peek_reveal_compacted(
        &s,
        &mut engine,
        &policy,
        &mut scratch,
        target,
        options,
        CompactionOptions::default().with_preserve_measured_roots(true),
        Some(ViewportTransition::FAST),
    )
    .unwrap()
    .unwrap();
    assert!(engine.is_peek_reveal_active());
    assert!(effects.redraw && effects.needs_tick);
    assert!(!engine.is_layout_animating());
    assert_eq!(plan.unfolded_ancestors, [id(2)]);
    assert_ne!(plan.target_viewport, first.target_viewport);
    assert_eq!(engine.viewport_destination(), plan.target_viewport);
    assert!(!engine.plan_reveal(&s, target, size, options).unwrap().moved);
    assert_eq!(
        engine.drop_probe_pos(id(4)),
        engine.view().view_resting_pos(id(4))
    );

    measure_auto_height(&s, &mut engine, 280.);
    engine.select_node(&s, Some(id(4)));
    let mut invalid = policy.clone();
    invalid.spacing.nodesep = f32::NAN;
    assert!(matches!(
        end_peek_reveal_compacted(&s, &mut engine, &invalid, &mut scratch, preserve, None),
        Err(MindmapError::Layout(_))
    ));
    assert!(engine.is_peek_reveal_active());
    assert!(engine.view().is_node_effectively_visible(id(4)));
    assert_eq!(engine.viewport_destination(), plan.target_viewport);
    assert!(
        end_peek_reveal_compacted(&s, &mut engine, &policy, &mut scratch, preserve, None)
            .unwrap()
            .unwrap()
            .redraw
    );
    assert_eq!(engine.viewport(), original);
    assert!(!engine.is_peek_reveal_active());
    assert!(engine.view().is_collapsed(id(2)));
    assert!(engine.view().selection().nodes.contains(&id(1)));
    let expected = compact_view_for_fold(&s, engine.view(), &policy, id(1), &mut scratch).unwrap();
    assert_eq!(engine.view().fold_compaction_overrides()[&id(1)], expected);
    assert_ne!(engine.view().view_resting_pos(id(2)), old_rest);
    assert!(
        end_peek_reveal_compacted(&s, &mut engine, &policy, &mut scratch, preserve, None)
            .unwrap()
            .is_none()
    );
}

#[test]
fn failed_compacted_peek_leaves_the_original_view_intact() {
    let s = forest();
    let mut engine = CanvasEngine::default();
    let mut scratch = LayoutScratch::default();
    let mut policy = MindmapPolicy::default();
    engine.begin_frame(&s, ViewSize::new(350., 240.));
    sync_fold_compaction(&s, &mut engine, &policy, &mut scratch, false).unwrap();
    let state = engine.view().save_state();
    let layouts = engine.view().fold_compaction_overrides().clone();
    policy.spacing.nodesep = f32::NAN;
    let result = begin_peek_reveal_compacted(
        &s,
        &mut engine,
        &policy,
        &mut scratch,
        RevealTarget::Node(id(4)),
        RevealOptions::default(),
        CompactionOptions::default(),
        Some(ViewportTransition::FAST),
    );
    assert!(matches!(result, Err(MindmapError::Layout(_))));
    assert_eq!(engine.view().save_state(), state);
    assert_eq!(engine.view().fold_compaction_overrides(), &layouts);
    assert!(!engine.is_peek_reveal_active());
    assert!(!engine.needs_tick());
}

#[test]
fn reveal_return_recomputes_auto_height_layout_after_an_edit() {
    let s = auto_height_tree();
    let mut engine = CanvasEngine::default();
    let mut scratch = LayoutScratch::default();
    let policy = MindmapPolicy::default();
    let preserve = CompactionOptions::new(false).with_preserve_measured_roots(true);
    measure_auto_height(&s, &mut engine, 180.);
    sync_fold_compaction_with_options(&s, &mut engine, &policy, &mut scratch, preserve).unwrap();
    let previous = engine.view().fold_compaction_overrides().clone();
    let (plan, _) = reveal_node_compacted_with_options(
        &s,
        &mut engine,
        &policy,
        &mut scratch,
        id(4),
        RevealOptions::default(),
        preserve,
        None,
    )
    .unwrap()
    .unwrap();
    assert!(engine.view().is_node_effectively_visible(id(4)));
    assert_eq!(roots(&engine), [id(1)]);
    assert_ne!(engine.view().view_resting_pos(id(4)), Some(pos(&s, 4)));
    let mut returns = RevealReturnStack::default();
    returns.push(plan.restore, ());
    measure_auto_height(&s, &mut engine, 260.);
    pop_reveal_return_compacted(
        &mut returns,
        &s,
        &mut engine,
        &policy,
        &mut scratch,
        preserve,
        None,
    )
    .unwrap()
    .unwrap();
    assert!(!engine.view().is_node_effectively_visible(id(4)));
    assert_ne!(engine.view().fold_compaction_overrides(), &previous);
    assert_eq!(roots(&engine), [id(1)]);
    assert!(returns.is_empty());
}

#[test]
fn failed_compacted_return_keeps_the_stack_camera_selection_and_folds() {
    let store = forest();
    let policy = MindmapPolicy::default();
    let mut engine = CanvasEngine::default();
    let mut scratch = LayoutScratch::default();
    engine.begin_frame(&store, ViewSize::new(320., 220.));
    engine.select_node(&store, Some(id(1)));
    let (plan, _) = reveal_node_compacted(
        &store,
        &mut engine,
        &policy,
        &mut scratch,
        id(4),
        RevealOptions::default().with_restore_selection(true),
        None,
    )
    .unwrap()
    .unwrap();
    let mut stack = RevealReturnStack::default();
    stack.push(plan.restore, 42);
    engine.select_node(&store, Some(id(4)));
    let before = engine.view().save_state();
    let positions = engine.view().fold_compaction_overrides().clone();
    let camera = engine.viewport_destination();
    let limited = policy
        .clone()
        .with_budget(jellyflow_layout::LayoutBudget::steps(0));
    assert!(
        pop_reveal_return_compacted(
            &mut stack,
            &store,
            &mut engine,
            &limited,
            &mut scratch,
            CompactionOptions::new(true),
            Some(ViewportTransition::FAST)
        )
        .is_err()
    );
    assert_eq!(stack.len(), 1);
    assert_eq!(engine.view().save_state(), before);
    assert_eq!(engine.view().fold_compaction_overrides(), &positions);
    assert_eq!(engine.viewport_destination(), camera);
    let (effects, payload) = pop_reveal_return_compacted(
        &mut stack,
        &store,
        &mut engine,
        &policy,
        &mut scratch,
        CompactionOptions::new(true),
        Some(ViewportTransition::FAST),
    )
    .unwrap()
    .unwrap();
    assert_eq!(payload, 42);
    assert!(effects.redraw && effects.needs_visual_frame);
    assert!(
        effects
            .events
            .iter()
            .any(|e| matches!(e, CanvasEvent::SelectionChanged { .. }))
    );
}

#[test]
fn compact_fold_effects_report_motion_and_the_completed_fold() {
    let store = forest();
    let mut engine = CanvasEngine::default();
    let mut scratch = LayoutScratch::default();
    let policy = MindmapPolicy::default();
    engine.begin_frame(&store, ViewSize::new(500., 300.));
    let effects =
        sync_fold_compaction_with_effects(&store, &mut engine, &policy, &mut scratch, false)
            .unwrap();
    assert!(effects.redraw);
    let effects = toggle_fold_compacted_with_effects(
        &store,
        &mut engine,
        &policy,
        &mut scratch,
        id(2),
        CompactionOptions::new(true),
    )
    .unwrap();
    assert!(effects.redraw && effects.needs_visual_frame);
    assert_eq!(effects.needs_tick, engine.needs_tick());
    assert!(effects.events.iter().any(|e| matches!(e, CanvasEvent::NodeFoldToggled { node, collapsed: false, view_local: true } if *node == id(2))));
}
