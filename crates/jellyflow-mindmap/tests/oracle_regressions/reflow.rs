use super::*;
use ReflowAnchorPolicy::{Auto as Legacy, KeepEditedNode, KeepRoot, LocalSlackFirst};
use jellyflow_layout::{ContainerFitMode, ContainerFitOptions};

fn policy(mode: Mode) -> MindmapPolicy {
    let mut policy = MindmapPolicy::default().with_reflow_anchor(LocalSlackFirst);
    policy.default_layout = mode;
    policy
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
    let (actual, outcome) = apply_mindmap_command_with_plan(
        s,
        p,
        sizes,
        &mut LayoutScratch::default(),
        cmd,
        |_| unreachable!(),
    )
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
            for anchor in [Legacy, KeepRoot, KeepEditedNode, LocalSlackFirst] {
                let p = policy(Mode::Right).with_reflow_anchor(anchor);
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
                if matches!(anchor, Legacy | KeepRoot) {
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
fn explicit_tidy_and_scope_override_always_solve_in_full() {
    let (s, sizes) = binary(63);
    let p = policy(Mode::Right);
    let root = p.clone().with_reflow_anchor(KeepRoot);
    let edited = p.clone().with_reflow_anchor(KeepEditedNode);
    let full = p.clone().with_reflow_scope(ReflowScopePolicy::FullTree);
    let cmd = resize(32);
    let anchored = Cmd::ReflowOnSizeChange {
        changed_nodes: vec![id(32)],
        anchor: Some(id(32)),
    };
    let legacy = p.clone().with_reflow_anchor(Legacy);
    let fixed = preview(&s, &root, &sizes, &anchored);
    assert_eq!(fixed, preview(&s, &legacy, &sizes, &cmd));
    assert_eq!(fixed.preview_positions[&id(1)], pos(&s, 1));
    let pinned = preview(&s, &edited, &sizes, &cmd);
    assert_eq!(pinned, preview(&s, &legacy, &sizes, &anchored));
    assert_eq!(pinned, preview(&s, &full, &sizes, &cmd));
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
                        Default::default(),
                    ));
                }
            }
            "radial" => p.layout_strategy = MindmapLayoutStrategy::Radial(Default::default()),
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
        let full = preview(
            &s,
            &p.clone().with_reflow_anchor(KeepEditedNode),
            &sizes,
            &cmd,
        );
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
