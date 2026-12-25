use super::*;
use jellyflow_layout::{LayoutBudget, LayoutError};

fn fixture() -> GraphStore {
    let mut target = card(4, 2, Right);
    target.pos = CanvasPoint::new(-2300., -1400.);
    GraphStore::new(graph([
        card(1, 0, Auto),
        card(2, 1, Right).with_collapsed(true),
        card(3, 1, Right)
            .with_collapsed(true)
            .with_sizing(NodeSizing::fixed_width(100.)),
        target,
        card(5, 3, Right),
        card(6, 0, Auto),
        card(7, 6, Right).with_collapsed(true),
        card(8, 7, Right).with_container(id(9)),
        card(9, 0, Auto).with_is_container(true),
    ]))
}

#[test]
fn exhausted_budget_preserves_live_motion_peek_and_pending_mount() {
    let s = fixture();
    let policy = MindmapPolicy::default();
    let limited = policy.clone().with_budget(LayoutBudget::steps(1));
    let options = RevealOptions::default()
        .with_allow_exit_focus_root(true)
        .with_restore_selection(true);
    let preserve = CompactionOptions::default().with_preserve_measured_roots(true);
    let transition = Some(ViewportTransition::FAST);
    let mut scratch = LayoutScratch::default();
    let mut engine = CanvasEngine::default();
    let size = ViewSize::new(800., 600.);
    engine.set_viewport_size(size);
    engine.set_view_collapsed(&s, id(2), Some(true));
    engine.set_view_container_collapsed_with_animation(&s, id(9), Some(true), false);
    engine.set_focus_root(&s, Some(id(1)));
    engine.select_node(&s, Some(id(1)));
    engine
        .begin_peek_reveal(&s, RevealTarget::Node(id(5)), options, None)
        .unwrap();
    sync_fold_compaction_with_options(&s, &mut engine, &policy, &mut scratch, preserve).unwrap();
    engine.animate_viewport_to(
        ViewportTransform::new(CanvasPoint::new(-120., -55.), 1.4).unwrap(),
        ViewportTransition::FAST,
    );
    for op in ["toggle", "reveal", "begin", "end"] {
        let mount = engine.begin_frame(&s, size);
        let state = engine.view().save_state();
        let revisions = engine.view().revisions();
        let layouts = engine.view().fold_compaction_overrides().clone();
        let peek = engine.peek_restore().unwrap().clone();
        let camera = engine.viewport();
        let destination = engine.viewport_destination();
        let probe = engine.drop_probe_pos(id(3));
        assert_ne!(camera, destination);
        assert!(engine.is_layout_animating());
        assert!(!layouts.is_empty());
        assert_eq!(state.focus_root, Some(id(1)));
        assert!(state.container_fold_overrides[&id(9)]);
        let error = match op {
            "toggle" => {
                toggle_fold_compacted(&s, &mut engine, &limited, &mut scratch, id(2), preserve)
                    .unwrap_err()
            }
            "reveal" => reveal_node_compacted_with_options(
                &s,
                &mut engine,
                &limited,
                &mut scratch,
                id(8),
                options,
                preserve,
                transition,
            )
            .unwrap_err(),
            "begin" => begin_peek_reveal_compacted(
                &s,
                &mut engine,
                &limited,
                &mut scratch,
                RevealTarget::Node(id(8)),
                options,
                preserve,
                transition,
            )
            .unwrap_err(),
            "end" => end_peek_reveal_compacted(
                &s,
                &mut engine,
                &limited,
                &mut scratch,
                preserve,
                transition,
            )
            .unwrap_err(),
            _ => unreachable!(),
        };
        assert!(
            matches!(error, MindmapError::Layout(LayoutError::BudgetExceeded)),
            "{op}: {error:?}"
        );
        assert_eq!(engine.view().save_state(), state);
        assert_eq!(engine.view().revisions(), revisions);
        assert_eq!(engine.view().fold_compaction_overrides(), &layouts);
        assert_eq!(engine.peek_restore(), Some(&peek));
        assert_eq!(engine.viewport(), camera);
        assert_eq!(engine.viewport_destination(), destination);
        assert!(engine.is_layout_animating());
        assert_eq!(engine.drop_probe_pos(id(3)), probe);
        let mut frame = engine.finish_frame(&s, mount, []);
        assert!(
            engine.publish_frame_hits(&mut frame, FrameHits::default()),
            "{op}"
        );
    }
}

#[test]
fn subrect_overflow_only_after_compaction_leaves_first_pass_unapplied() {
    let mut g = fixture().graph().clone();
    g.nodes.get_mut(&id(4)).unwrap().pos = CanvasPoint::new(-1e38, 0.);
    let s = GraphStore::new(g);
    let mut engine = CanvasEngine::default();
    engine.set_viewport(ViewportTransform::new(CanvasPoint::default(), 4.).unwrap());
    let size = ViewSize::new(800., 600.);
    let mount = engine.begin_frame(&s, size);
    let target = RevealTarget::NodeSubRect {
        node: id(4),
        local_rect: CanvasRect::new(CanvasPoint::new(1e38, 0.), CanvasSize::new(10., 10.)),
    };
    let options = RevealOptions::default();
    assert!(engine.plan_reveal(&s, target, size, options).is_some());
    let before = engine.view().save_state();
    let result = begin_peek_reveal_compacted(
        &s,
        &mut engine,
        &MindmapPolicy::default(),
        &mut LayoutScratch::default(),
        target,
        options,
        CompactionOptions::default(),
        None,
    )
    .unwrap();
    assert!(result.is_none());
    assert_eq!(engine.view().save_state(), before);
    assert!(engine.peek_restore().is_none());
    assert!(engine.view().fold_compaction_overrides().is_empty());
    let mut frame = engine.finish_frame(&s, mount, []);
    assert!(engine.publish_frame_hits(&mut frame, FrameHits::default()));
}

#[test]
fn rapid_toggles_and_reveals_match_sequential_resting_plans() {
    let s = fixture();
    let mut scratch = LayoutScratch::default();
    let policy = MindmapPolicy::default();
    let options = RevealOptions::default().with_geometry_source(RevealGeometrySource::Presented);
    for transition in [None, Some(ViewportTransition::FAST)] {
        let mut engine = CanvasEngine::default();
        let size = ViewSize::new(530., 320.);
        let mount = engine.begin_frame(&s, size);
        let measured = CanvasSize::new(100., 243.);
        engine.finish_frame(
            &s,
            mount,
            [NodeMeasurement::new(
                id(3),
                measured,
                PortMeasurement::Empty,
            )],
        );
        assert_eq!(engine.view().node_size(id(3)), Some(measured));
        engine.set_occluders(&[ViewRect::new(
            ViewPoint::new(410., 0.),
            ViewSize::new(120., 320.),
        )]);
        let compaction =
            CompactionOptions::new(transition.is_some()).with_preserve_measured_roots(true);
        let mut reference = engine.clone();
        for i in [2, 2, 3, 2, 2] {
            assert!(
                toggle_fold_compacted(&s, &mut engine, &policy, &mut scratch, id(i), compaction)
                    .unwrap()
            );
            assert!(reference.toggle_view_collapsed_with_animation(&s, id(i), false));
            sync_fold_compaction_with_options(
                &s,
                &mut reference,
                &policy,
                &mut scratch,
                compaction,
            )
            .unwrap();
            assert_eq!(
                engine.view().fold_compaction_overrides(),
                reference.view().fold_compaction_overrides()
            );
        }
        let (first, _) = reference
            .reveal_node(&s, id(4), options, transition)
            .unwrap();
        sync_fold_compaction_with_options(&s, &mut reference, &policy, &mut scratch, compaction)
            .unwrap();
        let (last, _) = reference
            .reveal_node(
                &s,
                id(4),
                options.with_geometry_source(RevealGeometrySource::Resting),
                transition,
            )
            .unwrap();
        let expected = RevealPlan::compose_two_phase(first, last);
        let (plan, _) = reveal_node_compacted_with_options(
            &s,
            &mut engine,
            &policy,
            &mut scratch,
            id(4),
            options,
            compaction,
            transition,
        )
        .unwrap()
        .unwrap();
        // `engine` runs `spawn_layout_from` during animated `toggle_fold_compacted` (which bumps
        // its private `layout_generation` counter) while `reference` passes `animate = false` to
        // `toggle_view_collapsed_with_animation`, so compare all semantic plan fields directly.
        assert_eq!(plan.document_key(), expected.document_key());
        assert_eq!(plan.start_viewport(), expected.start_viewport());
        assert_eq!(plan.target_viewport, expected.target_viewport);
        assert_eq!(plan.requested_delta_view, expected.requested_delta_view);
        assert_eq!(plan.applied_delta_view, expected.applied_delta_view);
        assert_eq!(plan.remaining_clip_px, expected.remaining_clip_px);
        assert_eq!(plan.outcome, expected.outcome);
        assert_eq!(plan.moved, expected.moved);
        assert_eq!(plan.oversized, expected.oversized);
        assert_eq!(plan.unfolded_ancestors, expected.unfolded_ancestors);
        assert_eq!(plan.unfolded_containers, expected.unfolded_containers);
        assert_eq!(plan.exit_focus_root, expected.exit_focus_root);
        assert_eq!(plan.restore, expected.restore);
        assert_eq!(
            engine.viewport_destination(),
            reference.viewport_destination()
        );
        assert_eq!(
            engine.view().fold_compaction_overrides(),
            reference.view().fold_compaction_overrides()
        );
        assert_eq!(engine.is_layout_animating(), transition.is_some());
    }
}

#[test]
fn chained_peeks_compose_and_restore_the_first_return_point() {
    let s = fixture();
    let mut engine = CanvasEngine::default();
    let mut scratch = LayoutScratch::default();
    let policy = MindmapPolicy::default();
    let options = RevealOptions::default()
        .with_allow_exit_focus_root(true)
        .with_restore_selection(true);
    let preserve = CompactionOptions::new(false).with_preserve_measured_roots(true);
    let motion = Some(ViewportTransition::FAST);
    engine.set_viewport_size(ViewSize::new(370., 240.));
    engine.set_focus_root(&s, Some(id(1)));
    engine.set_view_container_collapsed_with_animation(&s, id(9), Some(true), false);
    sync_fold_compaction_with_options(&s, &mut engine, &policy, &mut scratch, preserve).unwrap();
    let original = engine.viewport_destination();
    let resting = engine.view().fold_compaction_overrides().clone();
    let mut reference = engine.clone();
    for i in [4, 8, 5] {
        let target = RevealTarget::Node(id(i));
        let (first, _) = reference
            .begin_peek_reveal(&s, target, options, motion)
            .unwrap();
        sync_fold_compaction_with_options(&s, &mut reference, &policy, &mut scratch, preserve)
            .unwrap();
        let rect = reference.view().node_rect(&s, id(i)).unwrap();
        let (last, _) = reference
            .begin_peek_reveal(&s, RevealTarget::CanvasRect(rect), options, motion)
            .unwrap();
        let (plan, _) = begin_peek_reveal_compacted(
            &s,
            &mut engine,
            &policy,
            &mut scratch,
            target,
            options,
            preserve,
            motion,
        )
        .unwrap()
        .unwrap();
        assert_eq!(plan, RevealPlan::compose_two_phase(first, last));
        assert_eq!(engine.peek_restore(), reference.peek_restore());
        assert_eq!(
            engine.viewport_destination(),
            reference.viewport_destination()
        );
        assert_eq!(
            engine.view().fold_compaction_overrides(),
            reference.view().fold_compaction_overrides()
        );
    }
    end_peek_reveal_compacted(&s, &mut engine, &policy, &mut scratch, preserve, motion)
        .unwrap()
        .unwrap();
    assert_eq!(engine.viewport_destination(), original);
    assert_eq!(engine.view().fold_compaction_overrides(), &resting);
    assert_eq!(engine.view().focus_root(), Some(id(1)));
    assert!(engine.view().is_container_collapsed(id(9)));
    assert!(engine.peek_restore().is_none());
}

#[test]
fn failed_document_switch_keeps_the_previous_document_and_frame() {
    let old = fixture();
    let next = fixture();
    assert_ne!(old.document_key(), next.document_key());
    let mut engine = CanvasEngine::default();
    let mut scratch = LayoutScratch::default();
    let policy = MindmapPolicy::default().with_budget(LayoutBudget::steps(1));
    engine.set_view_collapsed(&old, id(2), Some(false));
    let mount = engine.begin_frame(&old, ViewSize::new(480., 360.));
    let state = engine.view().save_state();
    assert!(matches!(
        reveal_node_compacted(
            &next,
            &mut engine,
            &policy,
            &mut scratch,
            id(4),
            RevealOptions::default(),
            None
        ),
        Err(MindmapError::Layout(LayoutError::BudgetExceeded))
    ));
    assert!(matches!(
        toggle_fold_compacted(
            &next,
            &mut engine,
            &policy,
            &mut scratch,
            id(2),
            CompactionOptions::default()
        ),
        Err(MindmapError::Layout(LayoutError::BudgetExceeded))
    ));
    assert_eq!(engine.document_key(), Some(old.document_key()));
    assert_eq!(engine.view().save_state(), state);
    let mut frame = engine.finish_frame(&old, mount, []);
    assert!(engine.publish_frame_hits(&mut frame, FrameHits::default()));
}

#[test]
fn peek_return_reflows_with_current_custom_header_size() {
    let frame = card(2, 1, Right)
        .with_is_container(true)
        .with_container_collapsed(true);
    let s = GraphStore::new(graph([
        card(1, 0, Auto),
        frame,
        card(3, 1, Right).with_collapsed(true),
        card(4, 3, Right),
        card(5, 1, Right).with_container(id(2)),
    ]));
    let mut engine = CanvasEngine::default();
    engine.set_viewport_size(ViewSize::new(390., 320.));
    let policy = MindmapPolicy::default().with_layout(MindmapLayout::Right);
    let mut scratch = LayoutScratch::default();
    let settled = CompactionOptions::new(false);
    sync_fold_compaction(&s, &mut engine, &policy, &mut scratch, false).unwrap();
    let before = engine.view().view_resting_pos(id(3));
    begin_peek_reveal_compacted(
        &s,
        &mut engine,
        &policy,
        &mut scratch,
        RevealTarget::Node(id(5)),
        RevealOptions::default(),
        settled,
        None,
    )
    .unwrap()
    .unwrap();
    assert!(!engine.view().is_container_collapsed(id(2)));
    let size = CanvasSize::new(239., 123.);
    engine.set_collapsed_container_size(&s, id(2), Some(size));
    end_peek_reveal_compacted(&s, &mut engine, &policy, &mut scratch, settled, None)
        .unwrap()
        .unwrap();
    assert_eq!(engine.view().node_rect(&s, id(2)).unwrap().size, size);
    assert_ne!(engine.view().view_resting_pos(id(3)), before);
    let expected = compact_view_for_fold(&s, engine.view(), &policy, id(1), &mut scratch).unwrap();
    assert_eq!(engine.view().fold_compaction_overrides()[&id(1)], expected);
}

#[test]
fn unsynced_compaction_matches_explicit_sync_through_peek_and_restore() {
    let mut s = fixture();
    let mut actual = CanvasEngine::default();
    let mut reference = CanvasEngine::default();
    let policy = MindmapPolicy::default();
    let options = RevealOptions::default().with_allow_exit_focus_root(true);
    let compact = CompactionOptions::new(false);
    let mut scratch = LayoutScratch::default();
    for engine in [&mut actual, &mut reference] {
        engine.set_viewport_size(ViewSize::new(800., 600.));
        engine.set_view_collapsed_with_animation(&s, id(2), Some(false), false);
        engine.set_view_container_collapsed_with_animation(&s, id(9), Some(true), false);
        engine.set_view_node_hidden(&s, id(5), true);
        engine.set_focus_root(&s, Some(id(1)));
    }
    for op in 0..4 {
        s.apply_changes(&[GraphChange::MoveNodes(vec![(
            id(4),
            CanvasPoint::new(1600. + op as f32 * 100., 200.),
        )])])
        .unwrap();
        assert!(!actual.is_spatially_synced_with(&s));
        reference.sync(&s);
        for engine in [&mut actual, &mut reference] {
            match op {
                0 => assert!(
                    toggle_fold_compacted(&s, engine, &policy, &mut scratch, id(2), compact)
                        .unwrap()
                ),
                1 => {
                    let (plan, _) = reveal_node_compacted(
                        &s,
                        engine,
                        &policy,
                        &mut scratch,
                        id(4),
                        options,
                        None,
                    )
                    .unwrap()
                    .unwrap();
                    assert_eq!(plan.unfolded_ancestors, [id(2)]);
                }
                2 => {
                    let (plan, _) = begin_peek_reveal_compacted(
                        &s,
                        engine,
                        &policy,
                        &mut scratch,
                        RevealTarget::Node(id(8)),
                        options,
                        compact,
                        None,
                    )
                    .unwrap()
                    .unwrap();
                    assert_eq!(plan.unfolded_containers, [id(9)]);
                }
                _ => {
                    end_peek_reveal_compacted(&s, engine, &policy, &mut scratch, compact, None)
                        .unwrap()
                        .unwrap();
                }
            }
        }
        assert_eq!(
            actual.view().save_state(),
            reference.view().save_state(),
            "operation {op}"
        );
        assert_eq!(
            actual.view().fold_compaction_overrides(),
            reference.view().fold_compaction_overrides()
        );
        assert!(actual.view().is_view_hidden(id(5)));
    }
    assert_eq!(actual.view().focus_root(), Some(id(1)));
    assert!(actual.view().is_container_collapsed(id(9)));
}

#[test]
fn unversioned_new_child_and_failed_plan_leave_a_coherent_baseline() {
    let mut g = graph([card(1, 0, Auto), card(2, 1, Right)]);
    let mut e = CanvasEngine::default();
    e.set_viewport_size(ViewSize::new(800., 600.));
    e.sync(&g);
    g.add_node(card(3, 2, Right));
    let mut scratch = LayoutScratch::default();
    let policy = MindmapPolicy::default();
    let compact = CompactionOptions::new(false);
    let limited = policy.clone().with_budget(LayoutBudget::steps(1));
    let before = e.view().save_state();
    assert!(toggle_fold_compacted(&g, &mut e, &limited, &mut scratch, id(2), compact).is_err());
    assert_eq!(e.view().save_state(), before);
    assert!(!e.view().has_branch_children(id(2)));
    assert!(toggle_fold_compacted(&g, &mut e, &policy, &mut scratch, id(2), compact).unwrap());
    assert!(!e.view().is_node_effectively_visible(id(3)));
    g.nodes.get_mut(&id(3)).unwrap().pos.x += 900.;
    begin_peek_reveal_compacted(
        &g,
        &mut e,
        &policy,
        &mut scratch,
        RevealTarget::Node(id(3)),
        RevealOptions::default(),
        compact,
        None,
    )
    .unwrap()
    .unwrap();
    assert!(e.view().is_node_effectively_visible(id(3)));
    g.add_node(card(4, 2, Right));
    end_peek_reveal_compacted(&g, &mut e, &policy, &mut scratch, compact, None)
        .unwrap()
        .unwrap();
    assert!(e.view().is_collapsed(id(2)) && !e.view().is_node_effectively_visible(id(4)));
}
