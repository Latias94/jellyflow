use super::*;
use jellyflow_layout::{ContainerFitMode, ContainerFitOptions, GroupPadding};

fn placed(i: u64, parent: u64, x: f32, y: f32) -> Node {
    let mut n = card(i, parent, Auto);
    n.pos = CanvasPoint::new(x, y);
    n
}

fn right() -> MindmapPolicy {
    let mut p = MindmapPolicy::default();
    p.layout = MindmapLayout::Right;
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

fn tight_fit() -> ContainerFitOptions {
    ContainerFitOptions::new(ContainerFitMode::Tight, GroupPadding::new(0., 0., 0., 0.))
}

#[test]
fn local_slack_first_still_runs_with_a_container_fit_policy() {
    let g = graph([
        placed(1, 0, 0., 0.),
        placed(2, 1, 180., 0.),
        placed(3, 1, 180., 300.),
    ]);
    let mut store = GraphStore::new(g.clone());
    let mut policy = right().with_reflow(ReflowPolicy::LocalSlackFirst);
    policy.container_fit = Some(tight_fit());
    let insertion = Cmd::InsertSibling {
        anchor: id(2),
        position: SiblingPosition::After,
        new_node: spec(4),
        side: None,
    };
    let (plan, _) = commit(&mut store, &policy, &insertion).unwrap();
    assert!(plan.used_local_slack);
    assert_eq!(pos(&store, 2), g.nodes[&id(2)].pos);
    assert_eq!(pos(&store, 3), g.nodes[&id(3)].pos);
    assert_eq!(children(&store, 1), [id(2), id(4), id(3)]);
    undo(&mut store, &g);
}

#[test]
fn container_drops_refit_vacated_and_destination_ancestor_chains() {
    let frame = |i, x| {
        placed(i, 0, x, 0.)
            .with_is_container(true)
            .with_fixed_size(CanvasSize::new(800., 500.))
    };
    let mut policy = right();
    policy.container_fit = Some(tight_fit());
    for external in [false, true] {
        let g = graph([
            frame(10, 0.),
            frame(11, 0.).with_container(id(10)),
            frame(20, 400.),
            frame(21, 400.).with_container(id(20)),
            placed(1, 0, 50., 50.).with_container(id(11)),
            placed(2, 0, 500., 320.).with_container(id(11)),
            placed(3, 0, 800., 45.).with_container(id(21)),
        ]);
        let mut store = GraphStore::new(g.clone());
        let mut drop = request(&[2], DropIntent::InsideContainer { container: id(21) });
        if external {
            drop.external_payload_id = Some("external".into());
        } else {
            drop.default_batch = ChangeBatch::new(vec![GraphChange::SetContainer {
                node: id(2),
                container: Some(id(21)),
            }]);
        }
        let (plan, _) = commit(&mut store, &policy, &Cmd::Drop(drop)).unwrap();
        assert_eq!(store.node(id(2)).unwrap().container, Some(id(21)));
        assert_eq!(plan.affected_roots.is_empty(), external);
        let bounds = |i| {
            store
                .node(id(i))
                .unwrap()
                .bounds_checked(policy.default_card_size)
                .unwrap()
        };
        for frame in [10, 11] {
            assert_eq!(bounds(frame), bounds(1));
        }
        for frame in [20, 21] {
            assert_eq!(bounds(frame), bounds(2).union(bounds(3)).unwrap());
        }
        for frame in [10, 11, 20, 21] {
            assert_eq!(
                plan.changes
                    .iter()
                    .filter(|change| matches!(change,
                        GraphChange::ResizeNode { node, .. } if *node == id(frame)
                    ))
                    .count(),
                1
            );
        }
        undo(&mut store, &g);
    }
}

#[test]
fn tight_fit_retains_the_size_and_position_of_a_newly_empty_frame() {
    let old = placed(10, 0, 25., 40.)
        .with_is_container(true)
        .with_fixed_size(CanvasSize::new(700., 500.));
    let g = graph([
        old.clone(),
        placed(11, 0, 700., 0.).with_is_container(true),
        placed(1, 0, 100., 100.).with_container(old.id),
    ]);
    let mut store = GraphStore::new(g);
    let mut policy = right();
    policy.container_fit = Some(tight_fit());
    let mut drop = request(&[1], DropIntent::InsideContainer { container: id(11) });
    drop.external_payload_id = Some("external".into());
    let (plan, _) = commit(&mut store, &policy, &Cmd::Drop(drop)).unwrap();
    assert_eq!(store.graph().nodes[&old.id], old);
    assert_eq!(store.node(id(1)).unwrap().container, Some(id(11)));
    assert!(plan.affected_roots.is_empty());
    assert_eq!(
        store.node(id(11)).unwrap().sizing,
        store.node(id(1)).unwrap().sizing
    );
}

#[test]
fn insertion_and_wrapping_avoid_visible_collapsed_headers_only() {
    let mut policy = right().with_reflow(ReflowPolicy::LocalSlackFirst);
    policy.spacing.ranksep = 80.;
    for wrapping in [false, true] {
        let baseline = graph([placed(1, 0, 0., 0.), placed(2, 1, 180., 0.)]);
        let (command, new) = if wrapping {
            (wrap(&[2]), id(10000))
        } else {
            (
                Cmd::InsertSibling {
                    anchor: id(2),
                    position: SiblingPosition::After,
                    new_node: spec(3),
                    side: None,
                },
                id(3),
            )
        };
        let plan = |source: &dyn GraphSource, geometry: &LayoutGeometry| {
            plan_mindmap_command(
                source,
                &policy,
                geometry,
                &mut LayoutScratch::default(),
                &command,
            )
            .unwrap()
        };
        let initial = plan(&baseline, &LayoutGeometry::default()).preview_positions[&new];
        for (container, folded, hidden) in [
            (true, false, false),
            (true, true, true),
            (false, false, true),
            (true, true, false),
        ] {
            let expanded = CanvasSize::new(100., 220.);
            let expanded_anchor = initial + CanvasPoint::new(50., 110.);
            let mut g = baseline.clone();
            let obstacle = g.add_node(
                placed(9, 0, expanded_anchor.x, expanded_anchor.y)
                    .with_origin((0.5, 0.5))
                    .with_is_container(container)
                    .with_fixed_size(expanded),
            );
            let store = GraphStore::new(g);
            let mut view = CanvasView::new();
            view.sync_graph(&store);
            if folded {
                assert!(view.set_view_container_collapsed(&store, obstacle, Some(true)));
                assert!(view.set_collapsed_container_size(
                    &store,
                    obstacle,
                    Some(CanvasSize::new(100., 24.))
                ));
            }
            if hidden {
                assert!(view.set_view_node_hidden(&store, obstacle, true));
            }
            let result = plan(&store, &LayoutGeometry::from_view(&store, &view));
            assert_eq!(result.preview_positions.get(&obstacle), None);
            let actual = result.preview_positions[&new];
            if folded && !hidden {
                let header = view.node_rect(&store, obstacle).unwrap();
                let rect = CanvasRect::new(actual, spec(100).size_hint);
                assert_ne!(actual, initial);
                assert!(!rect.intersects(header), "{rect:?} overlaps {header:?}");
            } else {
                assert_eq!(actual, initial);
            }
        }
    }
}

#[test]
fn root_drop_positions_skip_view_hidden_cards_and_expanded_frames() {
    let mut store = GraphStore::new(graph([
        placed(1, 0, 50., 180.)
            .with_origin((0.5, 0.5))
            .with_is_container(true)
            .with_fixed_size(CanvasSize::new(100., 200.)),
        placed(2, 0, 0., 60.).with_fixed_size(CanvasSize::new(100., 600.)),
    ]));
    let preview = DropPreview::new(
        DropIntent::InsertSibling {
            parent: None,
            sibling_order: 0,
            before_node: None,
            after_node: None,
            side: None,
            indicator_start: CanvasPoint::new(0., 60.),
            indicator_end: CanvasPoint::new(100., 60.),
        },
        None,
        None,
    );
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    assert!(view.set_view_node_hidden(&store, id(2), true));
    let drop_position = |store: &GraphStore, view: &CanvasView| {
        let size = spec(3).size_hint;
        root_drop_position(
            store,
            &preview,
            &LayoutGeometry::from_view(store, view),
            size,
            size,
            5.,
        )
        .unwrap()
    };
    assert_eq!(drop_position(&store, &view), CanvasPoint::new(0., 65.));
    store
        .apply_changes(&[GraphChange::SetContainerCollapsed {
            node: id(1),
            collapsed: true,
        }])
        .unwrap();
    view.sync_graph(&store);
    assert!(view.set_collapsed_container_size(&store, id(1), Some(CanvasSize::new(100., 32.))));
    assert_eq!(drop_position(&store, &view), CanvasPoint::new(0., 117.));
}

#[test]
fn root_drop_positions_skip_document_folded_descendants() {
    let mut store = GraphStore::new(graph([
        placed(1, 0, 0., 0.)
            .with_is_container(true)
            .with_fixed_size(CanvasSize::new(180., 260.))
            .with_container_collapsed(true),
        placed(2, 0, 0., 50.)
            .with_is_container(true)
            .with_fixed_size(CanvasSize::new(150., 180.))
            .with_container(id(1)),
        placed(3, 0, 0., 60.).with_container(id(2)),
    ]));
    let preview = DropPreview::new(
        DropIntent::InsertSibling {
            parent: None,
            sibling_order: 0,
            before_node: None,
            after_node: None,
            side: None,
            indicator_start: CanvasPoint::new(0., 60.),
            indicator_end: CanvasPoint::new(100., 60.),
        },
        None,
        None,
    );
    let drop_position = |store: &GraphStore| {
        let size = spec(4).size_hint;
        root_drop_position(store, &preview, &LayoutGeometry::default(), size, size, 5.)
    };
    assert_eq!(drop_position(&store), Some(CanvasPoint::new(0., 65.)));
    store.set_container_collapsed(id(1), false).unwrap();
    assert_eq!(drop_position(&store), Some(CanvasPoint::new(0., 145.)));
}

#[test]
fn wrap_clearance_uses_the_expanded_top_left_of_a_folded_branch_frame() {
    let mut policy = right();
    policy.spacing.nodesep = 0.;
    let folded = placed(2, 1, 400., 200.)
        .with_origin((0.5, 0.5))
        .with_is_container(true)
        .with_container_collapsed(true)
        .with_fixed_size(CanvasSize::new(120., 400.));
    let base = graph([
        placed(1, 0, 160., 0.).with_fixed_size(CanvasSize::new(100., 16.)),
        folded,
    ]);
    let mut parent = PendingNodeSpec::new(id(10000), CanvasSize::new(100., 16.));
    parent.sizing = NodeSizing::fixed_size(parent.size_hint);
    let command = Cmd::WrapSelection {
        targets: vec![id(1)],
        parent,
        side: None,
    };
    let header = |store: &GraphStore| {
        let mut view = CanvasView::new();
        view.sync_graph(store);
        view.node_rect(store, id(2)).unwrap()
    };
    let mut baseline = GraphStore::new(base.clone());
    commit(&mut baseline, &policy, &command).unwrap();
    let baseline_header = header(&baseline);

    for (offset, blocks_header) in [(0., true), (178., false)] {
        let origin = baseline_header.origin + CanvasPoint::new(0., offset);
        let size = CanvasSize::new(100., 5.);
        let mut graph = base.clone();
        graph.add_node(placed(3, 0, origin.x, origin.y).with_fixed_size(size));
        let mut store = GraphStore::new(graph);
        commit(&mut store, &policy, &command).unwrap();
        let rect = header(&store);
        assert_eq!(rect != baseline_header, blocks_header);
        let obstacle = CanvasRect::new(origin, size);
        assert!(rect.bottom() <= obstacle.top() || rect.top() >= obstacle.bottom());
        assert_eq!(pos(&store, 3), origin);
    }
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
        let mut policy = right().with_reflow(ReflowPolicy::LocalSlackFirst);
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
        let mut policy = right().with_reflow(ReflowPolicy::LocalSlackFirst);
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
            p.layout = MindmapLayout::TopDown;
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
        let mut policy = right().with_reflow(ReflowPolicy::LocalSlackFirst);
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
