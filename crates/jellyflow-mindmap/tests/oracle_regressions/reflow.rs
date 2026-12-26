use super::*;
use ReflowPolicy::{KeepEditedNode, KeepRoot, LocalSlackFirst};
use jellyflow_layout::{ContainerFitMode, ContainerFitOptions, LayoutBudget, LayoutError};

fn policy(mode: Mode) -> MindmapPolicy {
    MindmapPolicy::default()
        .with_reflow(LocalSlackFirst)
        .with_layout(MindmapLayout::from_branch_mode(mode))
}

fn resize(i: u64) -> Cmd {
    Cmd::ReflowOnSizeChange {
        changed_nodes: vec![id(i)],
        anchor: None,
    }
}

fn preview(s: &GraphStore, p: &MindmapPolicy, sizes: &LayoutGeometry, cmd: &Cmd) -> MindmapPlan {
    plan_mindmap_command(s, p, sizes, &mut LayoutScratch::default(), cmd).unwrap()
}

fn round_trip(
    s: &mut GraphStore,
    p: &MindmapPolicy,
    sizes: &LayoutGeometry,
    cmd: &Cmd,
) -> MindmapPlan {
    let before = s.graph().clone();
    let expected = preview(s, p, sizes, cmd);
    let (actual, outcome) =
        apply_mindmap_command_with_plan(s, p, sizes, &mut LayoutScratch::default(), cmd, |_| {
            Node::new("topic", CanvasPoint::default(), ())
        })
        .unwrap();
    assert_eq!(actual, expected);
    for (&node, &position) in &actual.preview_positions {
        assert_eq!(s.node(node).unwrap().pos, position);
    }
    if before == *s.graph() {
        assert!(matches!(outcome, ApplyOutcome::Noop));
    } else {
        assert!(matches!(outcome, ApplyOutcome::Applied(_)));
        let after = s.graph().clone();
        undo(s, &before);
        assert!(s.redo());
        assert_eq!(s.graph(), &after);
    }
    actual
}

fn placed(i: u64, parent: u64, x: f32, y: f32) -> Node {
    let mut node = card(i, parent, Auto);
    node.pos = CanvasPoint::new(x, y);
    node
}

fn fixed_spec(i: u64) -> PendingNodeSpec {
    let mut node = spec(i);
    node.sizing = NodeSizing::fixed_size(node.size_hint);
    node
}

#[test]
fn local_reflow_errors_abort_preview_and_commit() {
    let g = graph([placed(1, 0, 0., 0.), placed(2, 1, 186., 0.)]);
    let mut store = GraphStore::new(g.clone());
    let rev = store.revisions();
    let command = Cmd::InsertChild {
        parent: id(1),
        new_node: fixed_spec(3),
        side: None,
    };
    let policy = policy(Mode::Right);
    assert!(preview(&store, &policy, &LayoutGeometry::default(), &command).used_local_slack);
    let mut invalid = policy.clone();
    invalid.spacing.nodesep = f32::INFINITY;
    for (policy, expected) in [
        (
            policy.with_budget(LayoutBudget::steps(8)),
            LayoutError::WorkBudgetExceeded,
        ),
        (invalid, LayoutError::InvalidGeometry),
    ] {
        let sizes = LayoutGeometry::default();
        let mut scratch = LayoutScratch::default();
        let error = MindmapError::Layout(expected);
        assert_eq!(
            plan_mindmap_command(&store, &policy, &sizes, &mut scratch, &command),
            Err(error.clone())
        );
        assert_eq!(
            apply_mindmap_command(&mut store, &policy, &sizes, &mut scratch, &command, |_| {
                card(3, 0, Auto)
            }),
            Err(error),
        );
        assert_eq!(store.graph(), &g);
        assert_eq!(store.revisions(), rev);
        assert!(!store.can_undo());
    }
}

#[test]
fn container_fit_fallback_spends_only_the_remaining_budget() {
    let frame = placed(4, 0, 0., 0.)
        .with_is_container(true)
        .with_fixed_size(CanvasSize::new(800., 500.));
    let g = graph([
        placed(1, 0, 0., 0.),
        placed(2, 1, 186., 0.).with_container(id(4)),
        frame,
    ]);
    let mut store = GraphStore::new(g.clone());
    let command = resize(2);
    let mut policy = policy(Mode::Right);
    policy.container_fit = Some(ContainerFitOptions::default());
    let full = policy.clone().with_reflow(KeepEditedNode);
    let plan = |policy: &MindmapPolicy, steps| {
        plan_mindmap_command(
            &store,
            &policy.clone().with_budget(LayoutBudget::steps(steps)),
            &LayoutGeometry::default(),
            &mut LayoutScratch::default(),
            &command,
        )
    };
    let mut fail = 0_u64;
    let mut pass = 4096_u64;
    assert!(plan(&full, pass).is_ok());
    while pass - fail > 1 {
        let steps = fail.midpoint(pass);
        match plan(&full, steps) {
            Ok(_) => pass = steps,
            Err(MindmapError::Layout(LayoutError::WorkBudgetExceeded)) => fail = steps,
            other => panic!("unexpected full solve outcome: {other:?}"),
        }
    }
    assert_eq!(
        plan(&policy, pass),
        Err(MindmapError::Layout(LayoutError::WorkBudgetExceeded))
    );
    let policy = policy.with_budget(LayoutBudget::steps(4096));
    let expected = preview(&store, &full, &LayoutGeometry::default(), &command);
    let (plan, outcome) = apply_mindmap_command_with_plan(
        &mut store,
        &policy,
        &LayoutGeometry::default(),
        &mut LayoutScratch::default(),
        &command,
        |_| unreachable!(),
    )
    .unwrap();
    assert!(!plan.used_local_slack);
    assert_eq!(plan, expected);
    assert!(matches!(outcome, ApplyOutcome::Applied(_)));
    assert_ne!(store.graph().nodes[&id(4)].sizing, g.nodes[&id(4)].sizing);
    undo(&mut store, &g);
}

#[test]
fn r03_wrap_freeform_cards_preserves_the_image_and_round_trips_once() {
    let mut image = placed(3, 0, 800.25, 65.5);
    image.kind = "image".into();
    let mut s = GraphStore::new(graph([
        placed(1, 0, 400., 300.).with_branch_offset(CanvasPoint::new(24., 42.)),
        placed(2, 0, 450., 100.),
        image.clone(),
    ]));
    let before = s.graph().clone();
    let mut parent = fixed_spec(4);
    parent.origin = (0.5, 0.5);
    let cmd = Cmd::wrap_selection(&s, [id(1), id(2), id(1)], parent, None).unwrap();
    assert!(matches!(&cmd, Cmd::WrapSelection { targets, .. } if targets == &[id(2), id(1)]));
    let plan = check(&mut s, cmd);
    assert_eq!(plan.affected_roots, [id(4)]);
    assert_eq!(plan.anchor_node, Some(id(4)));
    assert_eq!(plan.edit_target, Some(id(4)));
    assert_eq!(plan.next_selection, Some(vec![id(4)]));
    assert!(!plan.preview_positions.contains_key(&id(3)));
    assert_eq!(s.graph().nodes[&id(3)], image);
    assert_eq!(pos(&s, 4), CanvasPoint::new(264., 240.));
    assert_eq!(children(&s, 4), [id(2), id(1)]);
    for (i, order) in [(2, 0), (1, 10)] {
        let n = s.node(id(i)).unwrap();
        assert_eq!(n.branch_parent, Some(id(4)));
        assert_eq!(n.branch_side, Right);
        assert_eq!(n.branch_offset, CanvasPoint::default());
        assert_eq!(n.sibling_order, order);
    }
    assert!(pos(&s, 2).y < pos(&s, 1).y);
    check_board(&s);
    let after = s.graph().clone();
    undo(&mut s, &before);
    assert!(!s.undo());
    assert!(s.redo());
    assert_eq!(s.graph(), &after);
}

fn check_board(s: &GraphStore) {
    for (i, a) in s.graph().nodes.values().enumerate() {
        for b in s.graph().nodes.values().skip(i + 1) {
            let rect =
                |n: &Node| n.rect_with_fallback(None, MindmapPolicy::default().default_card_size);
            assert!(
                !rect(a).intersects(rect(b)),
                "{:?} overlaps {:?}",
                rect(a),
                rect(b)
            );
        }
    }
}

#[test]
fn wrapping_rechecks_raw_commands_and_keeps_selected_subtrees_intact() {
    let mut s = GraphStore::new(graph([
        placed(1, 0, 0., 0.),
        placed(2, 1, 186., 0.),
        placed(3, 2, 372., 0.),
        placed(4, 1, 186., 300.),
        placed(5, 0, 900., 0.),
    ]));
    let targets = [id(3), id(2), id(3)];
    assert!(
        matches!(Cmd::wrap_selection(&s, targets, fixed_spec(6), Some(Left)),
        Some(Cmd::WrapSelection { targets, .. }) if targets == [id(2)])
    );
    let cmd = Cmd::WrapSelection {
        targets: targets.to_vec(),
        parent: fixed_spec(6),
        side: Some(Left),
    };
    let plan = round_trip(&mut s, &MindmapPolicy::default(), &Default::default(), &cmd);
    assert_eq!(plan.affected_roots, [id(1), id(6)]);
    assert_eq!(children(&s, 6), [id(2)]);
    assert_eq!(children(&s, 2), [id(3)]);
    assert_eq!(children(&s, 1), [id(4)]);
    assert_eq!(pos(&s, 4).y, 0.);
    assert_eq!(pos(&s, 5), CanvasPoint::new(900., 0.));
    assert!(s.node(id(2)).unwrap().branch_side_locked);
    assert!(pos(&s, 6).x > pos(&s, 2).x);
    check_board(&s);
}

#[test]
fn wrapping_rejects_invalid_targets_and_parent_identity_even_when_covered() {
    let mut frame = card(4, 0, Auto);
    frame.is_container = true;
    let summary = BranchSummary::new(id(1), [id(2)]);
    let s = GraphStore::new(graph([
        card(1, 0, Auto),
        card(2, 1, Right),
        card(3, 0, Auto).with_branch_summary(summary.clone()),
        frame,
    ]));
    for (targets, parent) in [
        (vec![], spec(6)),
        (vec![id(1), id(3)], spec(6)),
        (vec![id(2), id(4)], spec(6)),
        (vec![id(1), id(99)], spec(6)),
        (vec![id(1)], spec(2)),
        (vec![id(1)], spec(6).with_branch_summary(summary)),
    ] {
        assert!(Cmd::wrap_selection(&s, targets.iter().copied(), parent.clone(), None).is_none());
        let cmd = Cmd::WrapSelection {
            targets,
            parent,
            side: None,
        };
        assert!(
            plan_mindmap_command(
                &s,
                &Default::default(),
                &Default::default(),
                &mut Default::default(),
                &cmd
            )
            .is_err()
        );
    }
}

#[test]
fn wrap_breaks_visual_ties_by_coordinate_then_id_and_rejects_cyclic_sources() {
    let mut g = graph([
        placed(1, 0, 300., 100.),
        placed(2, 0, 100., 100.),
        placed(3, 0, 100., 100.),
    ]);
    for selection in [[1, 2, 3], [3, 1, 2]] {
        let cmd = Cmd::wrap_selection(&g, selection.map(id), spec(4), None).unwrap();
        assert!(
            matches!(cmd, Cmd::WrapSelection { targets, .. } if targets == [id(2), id(3), id(1)])
        );
    }
    g.nodes.get_mut(&id(1)).unwrap().branch_parent = Some(id(2));
    g.nodes.get_mut(&id(2)).unwrap().branch_parent = Some(id(1));
    assert!(Cmd::wrap_selection(&g, [id(1), id(2)], spec(4), None).is_none());
}

#[test]
fn wrapping_uses_live_vertical_order_and_measured_bounds() {
    for mode in [Mode::TopDown, Mode::BottomUp] {
        let mut a = placed(1, 0, 400., 40.).with_sizing(NodeSizing::auto());
        a.origin = (0.5, 0.5);
        let mut s = GraphStore::new(graph([a, placed(2, 0, 100., 180.)]));
        let mut sizes = LayoutGeometry::default();
        sizes.node_sizes.insert(id(1), CanvasSize::new(140., 80.));
        let cmd = Cmd::wrap_selection(&s, [id(1), id(2)], fixed_spec(3), None).unwrap();
        let plan = round_trip(&mut s, &policy(mode), &sizes, &cmd);
        assert_eq!(children(&s, 3), [id(2), id(1)]);
        assert!(pos(&s, 2).x < pos(&s, 1).x);
        let y = if mode == Mode::TopDown { -166. } else { 346. };
        assert_eq!(pos(&s, 3), CanvasPoint::new(235., y));
        check_clearance(&s, &plan, &sizes, 34.);
    }
}

#[test]
fn wrap_clears_an_occupied_parent_slot_without_moving_freeform_neighbors() {
    let mut s = GraphStore::new(graph([
        placed(1, 0, 186., 0.),
        placed(2, 0, 186., 114.),
        placed(3, 0, 0., 57.),
        placed(4, 0, 0., 180.),
    ]));
    let cmd = Cmd::wrap_selection(&s, [id(2), id(1)], fixed_spec(5), None).unwrap();
    let plan = round_trip(&mut s, &policy(Mode::Right), &Default::default(), &cmd);
    assert_eq!(plan.affected_roots, [id(5)]);
    assert_eq!(pos(&s, 3), CanvasPoint::new(0., 57.));
    assert_eq!(pos(&s, 4), CanvasPoint::new(0., 180.));
    assert!(pos(&s, 5).y < 0.);
    check_board(&s);
}

fn insert_board(y: f32) -> GraphStore {
    GraphStore::new(graph([
        placed(1, 0, 0., 200.),
        placed(2, 1, 186., 80.),
        placed(3, 2, 372., 0.),
        placed(4, 2, 372., y),
        placed(5, 4, 558., y),
        placed(6, 1, 186., 520.),
        placed(7, 6, 372., 520.),
    ]))
}

#[test]
fn inserts_consume_only_missing_slack_and_leave_the_other_branch_stationary() {
    let p = policy(Mode::Right);
    for (cmd, y, expected, push) in [
        (
            Cmd::InsertChild {
                parent: id(2),
                new_node: fixed_spec(8),
                side: None,
            },
            160.,
            274.,
            0.,
        ),
        (
            Cmd::InsertSibling {
                anchor: id(3),
                position: SiblingPosition::After,
                new_node: fixed_spec(8),
                side: None,
            },
            240.,
            114.,
            0.,
        ),
        (
            Cmd::InsertSibling {
                anchor: id(4),
                position: SiblingPosition::Before,
                new_node: fixed_spec(8),
                side: None,
            },
            240.,
            126.,
            0.,
        ),
        (
            Cmd::InsertSibling {
                anchor: id(3),
                position: SiblingPosition::After,
                new_node: fixed_spec(8),
                side: None,
            },
            160.,
            114.,
            68.,
        ),
    ] {
        let mut s = insert_board(y);
        let before = GraphStore::new(s.graph().clone());
        let plan = round_trip(&mut s, &p, &Default::default(), &cmd);
        let impact = plan.reflow_impact(&before);
        assert!(impact.used_local_slack);
        assert_eq!(impact.focal_displacement_px, 0.);
        assert_eq!(impact.moved_unrelated_nodes, 0);
        assert_eq!(impact.moved_nodes, if push > 0. { 2 } else { 0 });
        assert_eq!(pos(&s, 8), CanvasPoint::new(372., expected));
        for i in 1..=7 {
            let dy = if matches!(i, 4 | 5) { push } else { 0. };
            assert_eq!(pos(&s, i), pos(&before, i) + CanvasPoint::new(0., dy));
        }
        check_clearance(&s, &plan, &Default::default(), p.spacing.nodesep);
    }
}

#[test]
fn first_child_uses_pending_measurement_origin_and_resolved_growth_direction() {
    for (mode, center) in [
        (Mode::Right, (216., 40.)),
        (Mode::Left, (-116., 40.)),
        (Mode::TopDown, (50., 186.)),
        (Mode::BottomUp, (50., -106.)),
        (Mode::IndentOutline, (116., 134.)),
        (Mode::Bilateral, (-116., 40.)),
    ] {
        let mut s = GraphStore::new(graph([placed(1, 0, 0., 0.)]));
        let mut new_node = PendingNodeSpec::new(id(2), CanvasSize::new(60., 40.));
        new_node.origin = (0.5, 0.5);
        let cmd = Cmd::InsertChild {
            parent: id(1),
            new_node,
            side: (mode == Mode::Bilateral).then_some(Left),
        };
        let plan = round_trip(&mut s, &policy(mode), &Default::default(), &cmd);
        assert!(plan.used_local_slack, "{mode:?}");
        assert_eq!(plan.displaced_nodes, 0);
        assert_eq!(pos(&s, 2), CanvasPoint::new(center.0, center.1));
    }
}

#[test]
fn constrained_inserts_match_the_full_anchored_solver() {
    for case in [
        "before",
        "summary",
        "container",
        "radial",
        "balance",
        "full-tree",
    ] {
        let mut p = policy(Mode::Right);
        let mut g = insert_board(114.).graph().clone();
        let mut cmd = Cmd::InsertChild {
            parent: id(2),
            new_node: fixed_spec(8),
            side: None,
        };
        match case {
            "before" => {
                cmd = Cmd::InsertSibling {
                    anchor: id(4),
                    position: SiblingPosition::Before,
                    new_node: fixed_spec(8),
                    side: None,
                }
            }
            "summary" => {
                g.add_node(
                    card(9, 0, Auto).with_branch_summary(BranchSummary::new(id(2), [id(3), id(4)])),
                );
            }
            "container" => {
                let mut frame = card(9, 0, Auto);
                frame.is_container = true;
                g.add_node(frame);
                g.nodes.get_mut(&id(3)).unwrap().container = Some(id(9));
            }
            "radial" => p.layout = MindmapLayout::Radial(Default::default()),
            "balance" => {
                p.layout = MindmapLayout::Bilateral;
                cmd = Cmd::InsertChild {
                    parent: id(1),
                    new_node: fixed_spec(8),
                    side: None,
                };
            }
            "full-tree" => p.reflow = KeepEditedNode,
            _ => unreachable!(),
        }
        let mut s = GraphStore::new(g);
        let full = preview(
            &s,
            &p.clone().with_reflow(KeepEditedNode),
            &Default::default(),
            &cmd,
        );
        let plan = round_trip(&mut s, &p, &Default::default(), &cmd);
        assert!(!plan.used_local_slack, "{case}");
        assert_eq!(plan, full);
        assert_eq!(plan.anchor_world_delta, CanvasPoint::default());
        check_clearance(&s, &plan, &Default::default(), 0.);
    }
}

fn check_clearance(s: &GraphStore, plan: &MindmapPlan, sizes: &LayoutGeometry, gap: f32) {
    let mut rects: Vec<(NodeId, CanvasRect)> = Vec::new();
    for (&node, &position) in &plan.preview_positions {
        let mut card = s.graph().nodes[&node].clone();
        if card.is_container || card.hidden {
            continue;
        }
        card.pos = position;
        let rect = card.rect_with_fallback(
            sizes.node_sizes.get(&node).copied(),
            MindmapPolicy::default().default_card_size,
        );
        for &(other, r) in &rects {
            assert!(
                rect.left() >= r.right() + gap
                    || r.left() >= rect.right() + gap
                    || rect.top() >= r.bottom() + gap
                    || r.top() >= rect.bottom() + gap,
                "{node:?} {rect:?} conflicts with {other:?} {r:?}"
            );
        }
        rects.push((node, rect));
    }
}

fn binary(n: u64) -> (GraphStore, LayoutGeometry) {
    let focus = n.div_ceil(2);
    let mut store = GraphStore::new(graph((1..=n).map(|i| {
        let mut node = card(i, i / 2, Auto);
        node.pos = CanvasPoint::default();
        node.sizing = if i == focus {
            NodeSizing::fixed_width(160.)
        } else {
            NodeSizing::fixed_size(CanvasSize::new(160., 64.))
        };
        node
    })));
    let mut sizes = LayoutGeometry::default();
    sizes
        .node_sizes
        .insert(id(focus), CanvasSize::new(160., 64.));
    apply_mindmap_command(
        &mut store,
        &policy(Mode::Right),
        &sizes,
        &mut LayoutScratch::default(),
        &tidy(),
        |_| unreachable!(),
    )
    .unwrap();
    sizes
        .node_sizes
        .insert(id(focus), CanvasSize::new(160., 240.));
    (store, sizes)
}

#[test]
fn binary_scope_probe_counts_actual_displacements_with_and_without_slack() {
    for n in [63_u64, 255, 1023, 4095] {
        let focus = n.div_ceil(2);
        let (packed, sizes) = binary(n);
        let mut spaced = packed.graph().clone();
        spaced.nodes.get_mut(&id(focus)).unwrap().pos.y -= 176.;
        let spaced = GraphStore::new(spaced);
        for (label, s) in [("packed", &packed), ("slack", &spaced)] {
            for anchor in [KeepRoot, KeepEditedNode, LocalSlackFirst] {
                let p = policy(Mode::Right).with_reflow(anchor);
                let plan = preview(s, &p, &sizes, &resize(focus));
                assert_eq!(plan.preview_positions.len(), n as usize);
                let delta = |i| plan.preview_positions[&id(i)] - pos(s, i);
                let other = (1..=n)
                    .filter(|&i| {
                        let mut top = i;
                        while top > 3 {
                            top /= 2;
                        }
                        top == 3 && delta(i).length() > 0.
                    })
                    .count();
                let impact = plan.reflow_impact(s);
                assert_eq!(
                    impact.moved_nodes,
                    (1..=n).filter(|&i| delta(i).length() > 0.).count()
                );
                assert_eq!(impact.moved_unrelated_nodes, other);
                assert_eq!(impact.focal_displacement_px, delta(focus).length());
                assert_eq!(
                    impact.max_displacement_px,
                    (1..=n).map(|i| delta(i).length()).fold(0., f32::max)
                );
                println!("{n} {label} {anchor:?} {impact:?} dy={}", delta(focus).y);
                assert_eq!(impact.used_local_slack, anchor == LocalSlackFirst);
                if anchor == KeepRoot {
                    assert_eq!(delta(1), CanvasPoint::default());
                    assert_ne!(delta(focus).y, 0.);
                } else {
                    assert_eq!(delta(focus), CanvasPoint::default());
                }
                if anchor == LocalSlackFirst {
                    check_clearance(s, &plan, &sizes, p.spacing.nodesep);
                    assert_eq!(delta(1), CanvasPoint::default());
                    if label == "slack" {
                        assert_eq!(impact.moved_nodes, 0);
                        assert_eq!(other, 0);
                        assert!(plan.changes.is_empty());
                    } else {
                        assert_eq!(delta(focus + 1).y, 176.);
                    }
                }
            }
        }
    }
}

#[test]
fn pushes_only_colliding_subtrees_until_the_next_ancestor_has_slack() {
    let (packed, sizes) = binary(63);
    let mut g = packed.graph().clone();
    // The first pair has 64px of slack before its cousins. The next group
    // has another 112px, enough to stop propagation before the next subtree.
    for i in [8, 16, 17, 32, 33, 34, 35] {
        g.nodes.get_mut(&id(i)).unwrap().pos.y -= 112.;
    }
    for i in [16, 32, 33] {
        g.nodes.get_mut(&id(i)).unwrap().pos.y -= 64.;
    }
    let mut s = GraphStore::new(g.clone());
    let p = policy(Mode::Right);
    let plan = round_trip(&mut s, &p, &sizes, &resize(32));
    let impact = plan.reflow_impact(&g);
    assert!(impact.used_local_slack);
    assert_eq!(impact.moved_nodes, 4);
    assert_eq!(impact.moved_unrelated_nodes, 0);
    assert_eq!(impact.focal_displacement_px, 0.);
    assert_eq!(impact.max_displacement_px, 176.);
    assert_eq!(impact.max_displacement_screen_px(0.5), 88.);
    assert_eq!(impact.focal_displacement_screen_px(2.0), 0.);
    assert_eq!(impact.max_displacement_screen_px(0.0), 0.);
    assert_eq!(impact.max_displacement_screen_px(-1.0), 0.);
    assert_eq!(impact.max_displacement_screen_px(f32::NAN), 0.);
    assert_eq!(impact.max_displacement_screen_px(f32::INFINITY), 0.);
    let mut bad = impact;
    bad.focal_displacement_px = f32::NAN;
    bad.max_displacement_px = -12.0;
    assert_eq!(bad.focal_displacement_screen_px(1.5), 0.);
    assert_eq!(bad.max_displacement_screen_px(1.5), 0.);
    bad.max_displacement_px = f32::MAX;
    assert_eq!(bad.max_displacement_screen_px(2.0), f32::MAX);
    for i in 1..=63 {
        let dy = match i {
            33 => 176.,
            17 | 34 | 35 => 112.,
            _ => 0.,
        };
        assert_eq!(pos(&s, i) - g.nodes[&id(i)].pos, CanvasPoint::new(0., dy));
    }
    check_clearance(&s, &plan, &sizes, p.spacing.nodesep);
}

#[test]
fn partial_slack_moves_one_subtree_and_preserves_offsets_and_other_wings() {
    let mut first = card(2, 1, Right).with_sizing(NodeSizing::fixed_width(100.));
    first.pos = CanvasPoint::new(186., 0.);
    let mut second = card(3, 1, Right).with_branch_offset(CanvasPoint::new(0., 40.));
    second.pos = CanvasPoint::new(186., 154.);
    let mut child = card(4, 3, Right);
    child.pos = CanvasPoint::new(372., 154.);
    let mut last = card(5, 1, Right);
    last.pos = CanvasPoint::new(186., 328.);
    let mut opposite = card(6, 1, Left);
    opposite.pos = CanvasPoint::new(-186., 0.);
    let mut root = card(1, 0, Auto);
    root.pos = CanvasPoint::default();
    let mut s = GraphStore::new(graph([root, first, second, child, last, opposite]));
    let p = policy(Mode::Bilateral);
    let mut sizes = LayoutGeometry::default();
    sizes.node_sizes.insert(id(2), CanvasSize::new(100., 180.));
    let plan = round_trip(&mut s, &p, &sizes, &resize(2));
    assert!(plan.used_local_slack);
    assert_eq!(plan.displaced_nodes, 2);
    assert_eq!(pos(&s, 3).y, 214.);
    assert_eq!(pos(&s, 4).y, 214.);
    assert_eq!(s.node(id(3)).unwrap().branch_offset.y, 40.);
    check_clearance(&s, &plan, &sizes, p.spacing.nodesep);
    sizes.node_sizes.insert(id(2), CanvasSize::new(100., 40.));
    let shrink = round_trip(&mut s, &p, &sizes, &resize(2));
    assert!(shrink.used_local_slack && shrink.changes.is_empty());
}

#[test]
fn sibling_axis_follows_tree_direction_and_outline_document_order() {
    for mode in [
        Mode::Left,
        Mode::Right,
        Mode::TopDown,
        Mode::BottomUp,
        Mode::IndentOutline,
    ] {
        let p = policy(mode);
        let mut s = GraphStore::new(graph([
            card(1, 0, Auto),
            card(2, 1, Auto).with_sizing(NodeSizing::auto()),
            card(3, 1, Auto),
            card(4, 3, Auto),
        ]));
        let mut sizes = LayoutGeometry::default();
        sizes.node_sizes.insert(id(2), CanvasSize::new(100., 80.));
        round_trip(&mut s, &p, &sizes, &tidy());
        let before = s.graph().clone();
        let horizontal = matches!(mode, Mode::TopDown | Mode::BottomUp);
        let (size, shift) = if horizontal {
            (CanvasSize::new(157., 80.), CanvasPoint::new(57., 0.))
        } else {
            (CanvasSize::new(100., 137.), CanvasPoint::new(0., 57.))
        };
        sizes.node_sizes.insert(id(2), size);
        let plan = round_trip(&mut s, &p, &sizes, &resize(2));
        assert!(plan.used_local_slack, "{mode:?}");
        assert_eq!(plan.displaced_nodes, 2);
        for i in [3, 4] {
            assert_eq!(pos(&s, i), before.nodes[&id(i)].pos + shift);
        }
        check_clearance(&s, &plan, &sizes, p.spacing.nodesep);
    }
}

#[test]
fn growth_pushes_descendants_only_by_missing_rank_clearance() {
    let mut root = card(1, 0, Auto);
    root.pos = CanvasPoint::default();
    let mut edit = card(2, 1, Right).with_sizing(NodeSizing::fixed_height(80.));
    edit.pos = CanvasPoint::new(186., 0.);
    let mut child = card(3, 2, Right);
    child.pos = CanvasPoint::new(412., 0.);
    let mut tip = card(4, 3, Right);
    tip.pos = CanvasPoint::new(598., 0.);
    let mut peer = card(5, 1, Right);
    peer.pos = CanvasPoint::new(186., 114.);
    let mut s = GraphStore::new(graph([root, edit, child, tip, peer]));
    let p = policy(Mode::Right);
    let mut sizes = LayoutGeometry::default();
    sizes.node_sizes.insert(id(2), CanvasSize::new(140., 80.));
    let slack = round_trip(&mut s, &p, &sizes, &resize(2));
    assert!(slack.used_local_slack && slack.changes.is_empty());
    sizes.node_sizes.insert(id(2), CanvasSize::new(200., 80.));
    let plan = round_trip(&mut s, &p, &sizes, &resize(2));
    assert!(plan.used_local_slack);
    assert_eq!(plan.displaced_nodes, 2);
    assert_eq!(pos(&s, 3).x, 472.);
    assert_eq!(pos(&s, 4).x, 658.);
    check_clearance(&s, &plan, &sizes, p.spacing.nodesep);
}

#[test]
fn overlapping_subtree_bounds_leave_disjoint_card_contours_in_place() {
    let mut g = graph([
        card(1, 0, Auto),
        card(2, 1, Right),
        card(3, 2, Right).with_sizing(NodeSizing::fixed_width(180.)),
        card(4, 1, Right),
        card(5, 4, Right),
        card(6, 1, Right),
        card(7, 6, Right),
    ]);
    // The first leaf grows below the next parent's top. Only that parent's
    // child shares its depth, and the two leaves have exactly one gap left.
    for (i, x, y) in [
        (1, 0., 100.),
        (2, 186., 0.),
        (3, 372., 0.),
        (4, 186., 114.),
        (5, 372., 274.),
        (6, 186., 228.),
        (7, 452., 388.),
    ] {
        g.nodes.get_mut(&id(i)).unwrap().pos = CanvasPoint::new(x, y);
    }
    let mut s = GraphStore::new(g);
    let p = policy(Mode::Right);
    let mut sizes = LayoutGeometry::default();
    sizes.node_sizes.insert(id(3), CanvasSize::new(180., 240.));
    let plan = round_trip(&mut s, &p, &sizes, &resize(3));
    assert!(plan.used_local_slack && plan.changes.is_empty());
    check_clearance(&s, &plan, &sizes, p.spacing.nodesep);
    sizes.node_sizes.insert(id(3), CanvasSize::new(180., 241.));
    let plan = round_trip(&mut s, &p, &sizes, &resize(3));
    assert!(plan.used_local_slack);
    assert_eq!(plan.displaced_nodes, 4);
    assert_eq!(pos(&s, 5).y, 275.);
    assert_eq!(pos(&s, 7).y, 389.);
    check_clearance(&s, &plan, &sizes, p.spacing.nodesep);
}

#[test]
fn explicit_tidy_and_anchored_reflow_always_solve_in_full() {
    let (s, sizes) = binary(63);
    let p = policy(Mode::Right);
    let root = p.clone().with_reflow(KeepRoot);
    let edited = p.clone().with_reflow(KeepEditedNode);
    let cmd = resize(32);
    let anchored = Cmd::ReflowOnSizeChange {
        changed_nodes: vec![id(32)],
        anchor: Some(id(32)),
    };
    let fixed = preview(&s, &root, &sizes, &cmd);
    assert!(!fixed.used_local_slack);
    assert_eq!(fixed.preview_positions[&id(1)], pos(&s, 1));
    let pinned = preview(&s, &edited, &sizes, &cmd);
    assert_eq!(pinned, preview(&s, &root, &sizes, &anchored));
    assert!(!pinned.used_local_slack);
    assert_eq!(pinned.preview_positions[&id(32)], pos(&s, 32));
    assert_ne!(pinned.preview_positions[&id(1)], pos(&s, 1));
    for tidy in [
        tidy(),
        Cmd::TidySubtree {
            root: id(16),
            clear_manual_offsets: false,
            rebalance_wings: false,
        },
    ] {
        let plan = preview(&s, &p, &sizes, &tidy);
        assert!(!plan.used_local_slack);
        assert_eq!(plan.preview_positions, fixed.preview_positions);
    }
}

#[test]
fn summary_container_and_upstream_collision_fall_back_atomically() {
    let mut sizes = LayoutGeometry::default();
    sizes.node_sizes.insert(id(3), CanvasSize::new(100., 240.));
    for case in [
        "summary",
        "container",
        "member",
        "upstream",
        "radial",
        "multiple",
    ] {
        let mut p = policy(Mode::Right);
        let mut cmd = resize(3);
        let mut edit = card(3, 1, Right).with_sizing(NodeSizing::fixed_width(100.));
        if case == "upstream" {
            edit.origin = (0., 0.5);
        }
        let mut g = graph([card(1, 0, Auto), card(2, 1, Right), edit, card(4, 1, Right)]);
        match case {
            "summary" => {
                g.add_node(
                    card(5, 0, Auto).with_branch_summary(BranchSummary::new(id(1), [id(2), id(3)])),
                );
            }
            "container" | "member" => {
                let mut frame = card(5, 0, Auto);
                frame.is_container = true;
                g.add_node(frame);
                for i in 1..=4 {
                    g.nodes.get_mut(&id(i)).unwrap().container = Some(id(5));
                }
                if case == "container" {
                    p.container_fit = Some(ContainerFitOptions::new(
                        ContainerFitMode::Tight,
                        jellyflow_layout::GroupPadding::default(),
                    ));
                }
            }
            "radial" => p.layout = MindmapLayout::Radial(Default::default()),
            "multiple" => {
                cmd = Cmd::ReflowOnSizeChange {
                    changed_nodes: vec![id(3), id(4)],
                    anchor: None,
                }
            }
            _ => (),
        }
        let mut s = GraphStore::new(g);
        let mut initial = LayoutGeometry::default();
        initial.node_sizes.insert(id(3), CanvasSize::new(100., 80.));
        round_trip(&mut s, &p, &initial, &tidy());
        let full = preview(&s, &p.clone().with_reflow(KeepEditedNode), &sizes, &cmd);
        let plan = round_trip(&mut s, &p, &sizes, &cmd);
        assert!(!plan.used_local_slack, "{case}");
        assert_eq!(plan, full);
        assert_eq!(plan.anchor_world_delta, CanvasPoint::default());
        check_clearance(&s, &plan, &sizes, 0.);
        if case == "container" {
            let frame = &s.graph().nodes[&id(5)];
            let bounds = frame.rect_with_fallback(None, p.default_card_size);
            for i in 1..=4 {
                let member = &s.graph().nodes[&id(i)];
                assert!(bounds.contains_rect(member.rect_with_fallback(
                    sizes.node_sizes.get(&id(i)).copied(),
                    p.default_card_size
                )));
            }
        }
    }
}

#[test]
fn density_presets_are_opt_in_and_round_trip() {
    use MindmapDensity::{Airy, Comfortable, Compact};
    let default = MindmapPolicy::default();
    assert_eq!(default.root_rank_gap, None);
    assert!(
        serde_json::to_value(&default)
            .unwrap()
            .get("root_rank_gap")
            .is_none()
    );
    for (density, nodesep, ranksep, root_gap, edgesep) in [
        (Compact, 24., 88., 112., 20.),
        (Comfortable, 36., 120., 148., 24.),
        (Airy, 48., 152., 184., 30.),
    ] {
        let p = default.clone().with_density(density);
        assert_eq!(p.spacing, density.spacing());
        assert_eq!(p.root_rank_gap, density.root_rank_gap());
        assert_eq!(
            (
                p.spacing.nodesep,
                p.spacing.ranksep,
                p.root_rank_gap,
                p.spacing.edgesep
            ),
            (nodesep, ranksep, Some(root_gap), edgesep)
        );
        let wire = serde_json::to_value(&p).unwrap();
        assert_eq!(serde_json::from_value::<MindmapPolicy>(wire).unwrap(), p);
        assert_eq!(p.with_root_rank_gap(None).root_rank_gap, None);
    }
}

#[test]
fn density_inserts_match_full_tree_depths_in_every_orientation() {
    for mode in [
        Mode::Right,
        Mode::Left,
        Mode::Bilateral,
        Mode::TopDown,
        Mode::BottomUp,
        Mode::IndentOutline,
    ] {
        let p = policy(mode).with_density(MindmapDensity::Comfortable);
        let full = p.clone().with_reflow(KeepEditedNode);
        let mut s = GraphStore::new(graph([card(1, 0, Auto)]));
        let sizes = LayoutGeometry::default();
        for (parent, rank) in [(1, 148.), (2, 120.)] {
            let cmd = Cmd::InsertChild {
                parent: id(parent),
                new_node: fixed_spec(parent + 1),
                side: (mode == Mode::Bilateral && parent == 1).then_some(Left),
            };
            let expected = preview(&s, &full, &sizes, &cmd);
            let local = round_trip(&mut s, &p, &sizes, &cmd);
            assert!(local.used_local_slack, "{mode:?} {parent}");
            assert_eq!(
                local.preview_positions, expected.preview_positions,
                "{mode:?} {parent}"
            );
            let delta = pos(&s, parent + 1) - pos(&s, parent);
            let gap = match mode {
                Mode::Left | Mode::Bilateral => -delta.x - 100.,
                Mode::TopDown => delta.y - 80.,
                Mode::BottomUp => -delta.y - 80.,
                Mode::IndentOutline => delta.x,
                _ => delta.x - 100.,
            };
            assert_eq!(gap, rank, "{mode:?} {parent}");
        }
    }
}

#[test]
fn density_resizes_clear_only_the_edited_rank_and_match_full_solve() {
    let p = policy(Mode::Right).with_density(MindmapDensity::Comfortable);
    let full = p.clone().with_reflow(KeepEditedNode);
    let mut s =
        GraphStore::new(graph((1..=4).map(|i| {
            card(i, i - 1, Right).with_sizing(NodeSizing::fixed_height(80.))
        })));
    let mut sizes = LayoutGeometry::default();
    for i in 1..=4 {
        sizes.node_sizes.insert(id(i), CanvasSize::new(100., 80.));
    }
    round_trip(&mut s, &p, &sizes, &tidy());
    for i in 1..=3 {
        sizes.node_sizes.insert(id(i), CanvasSize::new(156., 80.));
        let expected = preview(&s, &full, &sizes, &resize(i));
        let local = round_trip(&mut s, &p, &sizes, &resize(i));
        assert!(local.used_local_slack);
        assert_eq!(local.preview_positions, expected.preview_positions);
        assert_eq!(pos(&s, 2).x - pos(&s, 1).x - 156., 148.);
        assert_eq!(
            pos(&s, i + 1).x - pos(&s, i).x - 156.,
            if i == 1 { 148. } else { 120. }
        );
    }
    for gap in [-1., f32::NAN, f32::INFINITY] {
        let invalid = p.clone().with_root_rank_gap(Some(gap));
        assert_eq!(
            plan_mindmap_command(
                &s,
                &invalid,
                &sizes,
                &mut LayoutScratch::default(),
                &resize(1)
            ),
            Err(MindmapError::Layout(LayoutError::InvalidGeometry))
        );
    }
}

#[test]
fn pinned_left_card_growing_toward_the_root_preserves_the_density_gap() {
    let p = policy(Mode::Bilateral).with_density(MindmapDensity::Comfortable);
    let mut s = GraphStore::new(graph([
        card(1, 0, Auto),
        card(2, 1, Left).with_sizing(NodeSizing::fixed_height(80.)),
    ]));
    let mut sizes = LayoutGeometry::default();
    sizes.node_sizes.insert(id(2), CanvasSize::new(100., 80.));
    round_trip(&mut s, &p, &sizes, &tidy());
    let anchor = pos(&s, 2);
    sizes.node_sizes.insert(id(2), CanvasSize::new(128., 80.));
    let expected = preview(
        &s,
        &p.clone().with_reflow(KeepEditedNode),
        &sizes,
        &resize(2),
    );
    let plan = round_trip(&mut s, &p, &sizes, &resize(2));
    assert!(!plan.used_local_slack);
    assert_eq!(plan.preview_positions, expected.preview_positions);
    assert_eq!(pos(&s, 2), anchor);
    assert_eq!(pos(&s, 1).x - anchor.x - 128., 148.);
}

#[test]
fn radial_child_inherits_tree_navigation_theme_and_local_reflow() {
    use ArrowDirection::{Down, Up};
    for mode in [Mode::TopDown, Mode::Bilateral] {
        let p = policy(mode).with_density(MindmapDensity::Comfortable);
        let mut s = GraphStore::new(graph([
            card(1, 0, Auto),
            card(2, 1, Left).with_branch_layout(Mode::Radial),
        ]));
        let sizes = LayoutGeometry::default();
        round_trip(&mut s, &p, &sizes, &tidy());
        let cmd = Cmd::InsertChild {
            parent: id(2),
            new_node: fixed_spec(3),
            side: None,
        };
        let expected = preview(&s, &p.clone().with_reflow(KeepEditedNode), &sizes, &cmd);
        let local = round_trip(&mut s, &p, &sizes, &cmd);
        assert!(local.used_local_slack);
        assert_eq!(local.preview_positions, expected.preview_positions);
        let (forward, back, delta) = if mode == Mode::TopDown {
            (Down, Up, CanvasPoint::new(0., 200.))
        } else {
            (
                ArrowDirection::Left,
                ArrowDirection::Right,
                CanvasPoint::new(-220., 0.),
            )
        };
        assert_eq!(pos(&s, 3) - pos(&s, 2), delta);
        // Move the child outside the radial search cone. Tree arrows still follow topology.
        let mut g = s.graph().clone();
        g.nodes.get_mut(&id(3)).unwrap().pos = CanvasPoint::new(1000., -1000.);
        let mut view = CanvasView::default();
        view.sync_graph(&g);
        assert_eq!(navigate_branch(&g, &view, &p, id(2), forward), Some(id(3)));
        assert_eq!(navigate_branch(&g, &view, &p, id(3), back), Some(id(2)));
        let theme = MindmapTheme::organic_underline_light();
        let mut cache = BranchPaletteCache::default();
        let (style, branch) = theme.resolve_node_style_in_layout(&g, &mut cache, id(3), Some(mode));
        assert_eq!(branch, Some(id(2)));
        assert_eq!(style.underlined, mode == Mode::Bilateral);
        let (radial, _) =
            theme.resolve_node_style_in_layout(&g, &mut cache, id(3), Some(Mode::Radial));
        assert!(!radial.underlined);
    }
}

#[test]
fn pinned_outline_and_left_wing_resizes_restore_eroded_spacing() {
    for (mode, radial) in [
        (Mode::IndentOutline, false),
        (Mode::Bilateral, false),
        (Mode::Bilateral, true),
    ] {
        let p = policy(mode).with_density(MindmapDensity::Comfortable);
        let mut parent = card(2, 1, Left);
        if radial {
            parent = parent.with_branch_layout(Mode::Radial);
        }
        let mut child = card(3, 2, Left).with_sizing(NodeSizing::fixed_height(80.));
        if mode == Mode::IndentOutline {
            child.origin = (0.5, 0.);
        }
        let mut s = GraphStore::new(graph([card(1, 0, Auto), parent, child]));
        let mut sizes = LayoutGeometry::default();
        sizes.node_sizes.insert(id(3), CanvasSize::new(100., 80.));
        round_trip(&mut s, &p, &sizes, &tidy());
        let anchor = pos(&s, 3);
        sizes.node_sizes.insert(id(3), CanvasSize::new(160., 80.));
        let expected = preview(
            &s,
            &p.clone().with_reflow(KeepEditedNode),
            &sizes,
            &resize(3),
        );
        let plan = round_trip(&mut s, &p, &sizes, &resize(3));
        assert!(!plan.used_local_slack, "{mode:?} radial={radial}");
        assert_eq!(plan.preview_positions, expected.preview_positions);
        assert_eq!(pos(&s, 3), anchor);
        let gap = if mode == Mode::IndentOutline {
            anchor.x - 80. - pos(&s, 2).x
        } else {
            pos(&s, 2).x - anchor.x - 160.
        };
        assert_eq!(gap, p.spacing.ranksep);
    }
}

#[test]
fn focused_ghost_fold_and_peek_use_document_rank_spacing() {
    let p = policy(Mode::Right).with_density(MindmapDensity::Comfortable);
    let mut s = GraphStore::new(graph((1..=4).map(|i| card(i, i - 1, Right))));
    round_trip(&mut s, &p, &LayoutGeometry::default(), &tidy());
    let first = pos(&s, 2).x - pos(&s, 1).x;
    let ordinary = pos(&s, 3).x - pos(&s, 2).x;
    assert_eq!((first, ordinary), (248., 220.));
    let mut e = CanvasEngine::default();
    e.set_viewport_size(ViewSize::new(1200., 600.));
    e.set_focus_root(&s, Some(id(2)));
    e.set_view_collapsed_with_animation(&s, id(3), Some(true), false);
    let mut scratch = LayoutScratch::default();
    let fold = compact_view_for_fold(&s, e.view(), &p, id(2), &mut scratch).unwrap();
    assert_eq!(fold[&id(3)].x - fold[&id(2)].x, ordinary);
    assert!(!fold.contains_key(&id(4)));
    let drop = DropPreview::new(
        DropIntent::AsChild {
            parent: id(2),
            side: Right,
        },
        Some(id(2)),
        None,
    );
    let ghost = plan_ghost_slot(&s, e.view(), &p, &drop, &[], &mut scratch).unwrap();
    assert_eq!(ghost[&id(3)].x - ghost[&id(2)].x, ordinary);
    let compact = CompactionOptions::new(false).with_preserve_measured_roots(true);
    begin_peek_reveal_compacted(
        &s,
        &mut e,
        &p,
        &mut scratch,
        RevealTarget::Node(id(4)),
        RevealOptions::default(),
        compact,
        None,
    )
    .unwrap()
    .unwrap();
    assert!(e.view().is_node_effectively_visible(id(4)));
    let x = |i| e.view().view_resting_pos(id(i)).unwrap().x;
    assert_eq!(x(3) - x(2), ordinary);
    assert_eq!(x(4) - x(3), ordinary);
}
