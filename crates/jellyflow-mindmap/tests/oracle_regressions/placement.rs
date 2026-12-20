use super::*;
use jellyflow_layout::{ContainerFitMode, ContainerFitOptions};

fn placed(i: u64, parent: u64, x: f32, y: f32) -> Node {
    let mut n = card(i, parent, Auto);
    n.pos = CanvasPoint::new(x, y);
    n
}

fn right() -> MindmapPolicy {
    let mut p = MindmapPolicy::default();
    p.default_layout = Mode::Right;
    p
}

fn wrap(targets: &[u64]) -> Cmd {
    Cmd::WrapSelection {
        targets: targets.iter().copied().map(id).collect(),
        parent: spec(10000),
        side: None,
    }
}

fn commit(
    s: &mut GraphStore,
    policy: &MindmapPolicy,
    cmd: &Cmd,
) -> Result<(MindmapPlan, ApplyOutcome), MindmapError> {
    apply_mindmap_command_with_plan(
        s,
        policy,
        &LayoutGeometry::default(),
        &mut LayoutScratch::default(),
        cmd,
        |_| card(9999, 0, Auto),
    )
}

#[test]
fn wide_wrap_has_linear_edits_and_one_reversible_summary_change() {
    const N: usize = 1024;
    let targets: Vec<_> = (2..N as u64 + 2).collect();
    let owner = card(5000, 0, Auto)
        .with_branch_summary(BranchSummary::new(id(1), targets.iter().copied().map(id)));
    let g = graph(
        [card(1, 0, Auto), owner]
            .into_iter()
            .chain(targets.iter().map(|&i| placed(i, 1, 186., i as f32 * 114.))),
    );
    let mut store = GraphStore::new(g.clone());
    let (plan, ApplyOutcome::Applied(receipt)) =
        commit(&mut store, &right(), &wrap(&targets)).unwrap()
    else {
        panic!()
    };
    assert!(plan.changes.len() <= 2 * N + 2);
    assert_eq!(
        plan.changes
            .iter()
            .filter(|c| matches!(c, GraphChange::ReparentBranch { .. }))
            .count(),
        N
    );
    // The transaction prunes the owner once. No intermediate range is replayed.
    assert!(
        !plan
            .changes
            .iter()
            .any(|c| matches!(c, GraphChange::SetBranchSummary { .. }))
    );
    assert!(receipt.delta.dirty_nodes.len() <= N + 3);
    assert_eq!(
        receipt
            .delta
            .dirty_nodes
            .iter()
            .filter(|&&n| n == id(5000))
            .count(),
        1
    );
    assert!(store.node(id(5000)).unwrap().branch_summary.is_none());
    undo(&mut store, &g);
    assert!(!store.can_undo());
    assert!(store.redo());
    assert_eq!(children(&store, 10000).len(), N);
    assert!(store.node(id(5000)).unwrap().branch_summary.is_none());
}

#[test]
fn wrapping_across_opposing_trees_preserves_their_staggered_children() {
    let g = graph([
        placed(1, 0, 0., 0.).with_branch_layout(Mode::Right),
        placed(2, 1, 186., -300.),
        placed(3, 1, 186., -100.),
        placed(4, 0, 372., 0.).with_branch_layout(Mode::Left),
        placed(5, 4, 186., 100.),
        placed(6, 4, 186., 300.),
    ]);
    let mut s = GraphStore::new(g.clone());
    let mut policy = right();
    policy.spacing.ranksep = 86.;
    commit(&mut s, &policy, &wrap(&[2, 6])).unwrap();
    for i in [1, 3, 4, 5] {
        assert_eq!(pos(&s, i), g.nodes[&id(i)].pos);
    }
    assert_eq!(children(&s, 10000), [id(2), id(6)]);
    undo(&mut s, &g);
}

#[test]
fn obstacle_in_the_only_local_gap_cannot_invert_sibling_order() {
    for before in [false, true] {
        let g = graph([
            placed(1, 0, 0., 0.),
            placed(2, 1, 186., 0.),
            placed(3, 1, 186., 228.),
            placed(4, 0, 186., 114.),
            placed(5, 3, 372., 228.),
        ]);
        let mut s = GraphStore::new(g.clone());
        let mut policy = right().with_reflow_anchor(ReflowAnchorPolicy::LocalSlackFirst);
        policy.spacing.nodesep = 34.;
        policy.spacing.ranksep = 86.;
        let cmd = Cmd::InsertSibling {
            anchor: id(if before { 3 } else { 2 }),
            position: if before {
                SiblingPosition::Before
            } else {
                SiblingPosition::After
            },
            new_node: spec(6),
            side: None,
        };
        commit(&mut s, &policy, &cmd).unwrap();
        assert_eq!(children(&s, 1), [id(2), id(6), id(3)]);
        assert!(pos(&s, 2).y + 114. <= pos(&s, 6).y);
        assert!(pos(&s, 6).y + 114. <= pos(&s, 3).y);
        assert_eq!(pos(&s, 3).y, pos(&s, 5).y);
        assert_eq!(pos(&s, 4), CanvasPoint::new(186., 114.));
        assert!((pos(&s, 6).y - pos(&s, 4).y).abs() >= 114.);
        undo(&mut s, &g);
    }
}

#[test]
fn mixed_wrap_keeps_old_tree_clear_of_unselected_freeform_card() {
    let g = graph([
        placed(1, 0, 0., 0.),
        placed(2, 1, 186., -200.),
        placed(3, 1, 186., 200.),
        placed(4, 0, 186., 0.),
        placed(5, 0, 400., -100.),
    ]);
    let mut s = GraphStore::new(g.clone());
    commit(&mut s, &right(), &wrap(&[2, 5])).unwrap();
    assert_eq!(pos(&s, 3), CanvasPoint::new(186., 200.));
    assert_eq!(pos(&s, 4), CanvasPoint::new(186., 0.));
    let obstacle = s
        .node(id(4))
        .unwrap()
        .bounds_checked(spec(4).size_hint)
        .unwrap();
    for i in [1, 2, 3, 5, 10000] {
        assert!(
            !s.node(id(i))
                .unwrap()
                .bounds_checked(spec(i).size_hint)
                .unwrap()
                .intersects(obstacle)
        );
    }
    undo(&mut s, &g);
}

#[test]
fn wrap_and_full_reflow_reject_out_of_bounds_moves_atomically() {
    for wrapping in [true, false] {
        let mut n = placed(2, if wrapping { 0 } else { 1 }, 600., 300.);
        n.extent = NodeExtent::Rect(CanvasRect::new(n.pos, spec(2).size_hint));
        let g = graph([placed(1, 0, 0., 0.), n]);
        let mut s = GraphStore::new(g.clone());
        let cmd = if wrapping { wrap(&[1, 2]) } else { tidy() };
        let revisions = s.revisions();
        assert!(matches!(
            commit(&mut s, &right(), &cmd),
            Err(MindmapError::Invalid("layout exceeds node extent"))
        ));
        assert_eq!(s.graph(), &g);
        assert_eq!(s.revisions(), revisions);
        assert!(!s.can_undo());
    }
}

#[test]
fn wrap_checks_both_container_extents_after_fitting_frames() {
    let mut g = graph([]);
    for (i, x) in [(1, 0.), (2, 800.)] {
        let frame = placed(i + 2, 0, x, 0.).with_is_container(true);
        let mut member = placed(i, 0, x, 0.).with_container(frame.id);
        member.extent = NodeExtent::Container;
        member.expand_container = true;
        g.add_node(frame);
        g.add_node(member);
    }
    let mut s = GraphStore::new(g.clone());
    let cmd = wrap(&[1, 2]);
    let mut policy = right();
    assert!(matches!(
        commit(&mut s, &policy, &cmd),
        Err(MindmapError::Invalid("layout exceeds node extent"))
    ));
    assert_eq!(s.graph(), &g);
    assert!(!s.can_undo());
    policy.container_fit = Some(ContainerFitOptions::new(
        ContainerFitMode::ExpandOnly,
        Default::default(),
    ));
    commit(&mut s, &policy, &cmd).unwrap();
    let rect = |i| {
        s.node(id(i))
            .unwrap()
            .bounds_checked(policy.default_card_size)
            .unwrap()
    };
    for i in [1, 2] {
        assert!(rect(i + 2).contains_rect(rect(i)));
    }
    undo(&mut s, &g);
}

#[test]
fn manual_offset_cannot_cover_a_new_sibling_or_child_on_full_fallback() {
    for child in [false, true] {
        let offset = CanvasPoint::new(0., 114.);
        let mut s = GraphStore::new(graph([
            placed(1, 0, 0., 0.),
            placed(2, 1, 186., 114.).with_branch_offset(offset),
        ]));
        let mut policy = right().with_reflow_anchor(ReflowAnchorPolicy::LocalSlackFirst);
        policy.spacing.nodesep = 34.;
        policy.compute_edge_routes = true;
        let cmd = if child {
            Cmd::InsertChild {
                parent: id(1),
                new_node: spec(3),
                side: None,
            }
        } else {
            Cmd::InsertSibling {
                anchor: id(2),
                position: SiblingPosition::After,
                new_node: spec(3),
                side: None,
            }
        };
        let (plan, _) = commit(&mut s, &policy, &cmd).unwrap();
        assert!(!plan.used_local_slack);
        assert_eq!(s.node(id(2)).unwrap().branch_offset, offset);
        assert!(pos(&s, 3).y >= pos(&s, 2).y + 114.);
        assert_eq!(plan.create_nodes[0].pos, pos(&s, 3));
    }
}

#[test]
fn wrap_uses_measured_leading_edges_on_both_axes() {
    for horizontal in [false, true] {
        let mut p = right();
        if horizontal {
            p.default_layout = Mode::TopDown;
        }
        let mut a = placed(1, 0, 100., 100.).with_sizing(NodeSizing::auto());
        a.origin = (1., 1.);
        let b = placed(2, 0, 50., 50.);
        let mut store = GraphStore::new(graph([a, b]));
        let mut geometry = LayoutGeometry::default();
        geometry
            .node_sizes
            .insert(id(1), CanvasSize::new(100., 100.));
        p.default_card_size = CanvasSize::new(10., 10.);
        apply_mindmap_command(
            &mut store,
            &p,
            &geometry,
            &mut LayoutScratch::default(),
            &wrap(&[2, 1]),
            |_| card(3, 0, Auto),
        )
        .unwrap();
        assert_eq!(children(&store, 10000), [id(1), id(2)]);
    }
}

#[test]
fn root_insert_respects_center_origins_and_rejects_nonfinite_or_overflowed_geometry() {
    for horizontal in [false, true] {
        let point = |cross, along| {
            if horizontal {
                CanvasPoint::new(along, cross)
            } else {
                CanvasPoint::new(cross, along)
            }
        };
        let size = CanvasSize::new(20., 20.);
        let mut n = card(1, 0, Auto).with_sizing(NodeSizing::auto());
        n.pos = point(10., 135.);
        n.origin = (0.5, 0.5);
        let g = graph([n]);
        let mut geometry = LayoutGeometry::default();
        geometry.node_sizes.insert(
            id(1),
            if horizontal {
                CanvasSize::new(50., 20.)
            } else {
                CanvasSize::new(20., 50.)
            },
        );
        let position = |before: bool, line, end, gap, fallback, size| {
            let preview = DropPreview::new(
                DropIntent::InsertSibling {
                    parent: None,
                    side: None,
                    before_node: None,
                    after_node: before.then(|| id(1)),
                    sibling_order: 0,
                    indicator_start: point(0., line),
                    indicator_end: point(end, line),
                },
                None,
                None,
            );
            root_drop_position(&g, &preview, &geometry, fallback, size, gap)
        };
        assert_eq!(
            position(false, 100., 20., 5., size, size),
            Some(point(0., 165.))
        );
        assert_eq!(
            position(true, 130., 20., 5., size, size),
            Some(point(0., 85.))
        );
        for before in [false, true] {
            for bad in [f32::NAN, f32::INFINITY] {
                let bad_size = CanvasSize::new(bad, 20.);
                assert!(position(before, 100., 20., bad, size, size).is_none());
                assert!(position(before, bad, 20., 5., size, size).is_none());
                assert!(position(before, 100., bad, 5., size, size).is_none());
                assert!(position(before, 100., 20., 5., bad_size, size).is_none());
                assert!(position(before, 100., 20., 5., size, bad_size).is_none());
            }
            let line = if before { -f32::MAX } else { f32::MAX };
            assert!(position(before, line, 20., f32::MAX, size, size).is_none());
        }
    }
}

#[test]
fn insertion_checks_measured_cards_outside_the_edited_tree() {
    for routes in [false, true] {
        let mut policy = right().with_reflow_anchor(ReflowAnchorPolicy::LocalSlackFirst);
        policy.compute_edge_routes = routes;
        let mut other = placed(4, 0, 236., 40.).with_sizing(NodeSizing::auto());
        other.origin = (0.5, 0.5);
        let mut store = GraphStore::new(graph([placed(1, 0, 0., 0.), other]));
        let mut geometry = LayoutGeometry::default();
        geometry
            .node_sizes
            .insert(id(4), CanvasSize::new(100., 80.));
        let cmd = Cmd::InsertChild {
            parent: id(1),
            new_node: spec(2),
            side: None,
        };
        apply_mindmap_command(
            &mut store,
            &policy,
            &geometry,
            &mut LayoutScratch::default(),
            &cmd,
            |_| card(2, 0, Auto),
        )
        .unwrap();
        assert_eq!(pos(&store, 4), CanvasPoint::new(236., 40.));
        assert_eq!(pos(&store, 2), CanvasPoint::new(186., 114.));
    }
}
