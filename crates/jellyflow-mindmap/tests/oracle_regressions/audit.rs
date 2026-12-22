use super::*;
use jellyflow_layout::ContainerFitOptions;

fn plan(source: &dyn GraphSource, policy: &MindmapPolicy, cmd: &Cmd) -> MindmapPlan {
    plan_mindmap_command(
        source,
        policy,
        &LayoutGeometry::default(),
        &mut LayoutScratch::default(),
        cmd,
    )
    .unwrap()
}

fn frame(i: u64, p: u64) -> Node {
    let mut n = card(i, p, Right);
    n.is_container = true;
    n
}

#[test]
fn container_drop_carries_independent_tree_and_keeps_each_move_once() {
    let mut member = card(2, 0, Auto);
    member.container = Some(id(1));
    let original = graph([
        frame(1, 0),
        member,
        card(3, 2, Right),
        card(4, 1, Right),
        frame(5, 0),
    ]);
    let mut s = GraphStore::new(original.clone());
    let mut r = request(
        &[1],
        DropIntent::Canvas {
            pos: CanvasPoint::default(),
        },
    );
    r.drag_delta = CanvasPoint::new(84., 27.);
    r.dragging_nodes = [1, 2, 3, 4].map(id).to_vec();
    let sizing = NodeSizing::fixed(480., 350.);
    let moves = (1..=4)
        .map(|i| (id(i), pos(&s, i) + r.drag_delta))
        .collect();
    r.default_batch = ChangeBatch::new(vec![
        GraphChange::MoveNodes(moves),
        GraphChange::SetContainer {
            node: id(1),
            container: Some(id(5)),
        },
        GraphChange::ResizeNode {
            node: id(5),
            sizing,
        },
    ]);
    let plan = check(&mut s, Cmd::Drop(r.clone()));
    let mut seen = std::collections::HashSet::new();
    for change in &plan.changes {
        if let GraphChange::MoveNodes(moves) = change {
            for &(node, point) in moves {
                assert!(seen.insert(node));
                assert_eq!(plan.preview_positions[&node], point);
            }
        }
    }
    assert_eq!(seen.len(), 4);
    for i in 1..=3 {
        assert_eq!(pos(&s, i), original.nodes[&id(i)].pos + r.drag_delta);
    }
    assert_ne!(pos(&s, 4), original.nodes[&id(4)].pos + r.drag_delta);
    assert_eq!(s.node(id(1)).unwrap().container, Some(id(5)));
    assert_eq!(s.node(id(5)).unwrap().sizing, sizing);
    undo(&mut s, &original);
}

#[test]
fn external_drop_retains_checked_container_edits_in_the_transaction() {
    let original = graph([frame(1, 0), card(2, 0, Auto)]);
    let mut s = GraphStore::new(original.clone());
    let mut r = request(
        &[],
        DropIntent::AsChild {
            parent: id(2),
            side: Right,
        },
    );
    r.external_payload_id = Some("excerpt".into());
    r.default_batch = ChangeBatch::new(vec![GraphChange::SetContainer {
        node: id(3),
        container: Some(id(1)),
    }])
    .with_expected_geometry_rev(s.revisions().geometry);
    let result = handle_mindmap_drop(
        &mut s,
        &MindmapPolicy::default(),
        &LayoutGeometry::default(),
        &mut LayoutScratch::default(),
        r,
        |_, _| unreachable!(),
        |_| Some(card(3, 0, Auto)),
    );
    assert!(matches!(result, DropCommitOutcome::Committed { .. }));
    let n = s.node(id(3)).unwrap();
    assert_eq!(n.branch_parent, Some(id(2)));
    assert_eq!(n.container, Some(id(1)));
    undo(&mut s, &original);
}

#[test]
fn unconstrained_member_can_leave_frame_on_blank_drop() {
    let mut member = card(2, 0, Auto);
    member.container = Some(id(1));
    let original = graph([frame(1, 0), member]);
    let mut s = GraphStore::new(original.clone());
    let mut r = request(
        &[2],
        DropIntent::Canvas {
            pos: CanvasPoint::default(),
        },
    );
    r.drag_delta = CanvasPoint::new(500., 0.);
    let target = pos(&s, 2) + r.drag_delta;
    let release = GraphChange::SetContainer {
        node: id(2),
        container: None,
    };
    r.default_batch = ChangeBatch::new(vec![
        GraphChange::MoveNodes(vec![(id(2), target)]),
        release.clone(),
    ]);
    let p = plan(&s, &MindmapPolicy::default(), &Cmd::Drop(r.clone()));
    assert!(p.changes.contains(&release));
    assert!(matches!(
        drop_commit(&mut s, r),
        DropCommitOutcome::Committed { .. }
    ));
    assert_eq!(s.node(id(2)).unwrap().container, None);
    assert_eq!(pos(&s, 2), target);
    undo(&mut s, &original);
}

#[test]
fn deleting_nested_frames_fits_promoted_members_identically_in_both_modes() {
    let mut middle = frame(2, 1);
    middle.container = Some(id(10));
    let mut inner = frame(3, 2);
    inner.container = Some(id(2));
    let mut member = card(4, 1, Right);
    member.container = Some(id(3));
    let original = graph([
        card(1, 0, Auto),
        middle,
        inner,
        member,
        card(5, 3, Auto),
        frame(10, 0),
    ]);
    let mut policy = MindmapPolicy::default();
    policy.container_fit = Some(ContainerFitOptions::default());
    for mode in [
        BranchDeleteMode::PromoteChildren,
        BranchDeleteMode::DeleteSubtree,
    ] {
        let mut s = GraphStore::new(original.clone());
        let cmd = Cmd::Delete {
            nodes: vec![id(3), id(2)],
            mode,
        };
        let preview = plan(&s, &policy, &cmd);
        let outcome = apply_mindmap_command(
            &mut s,
            &policy,
            &LayoutGeometry::default(),
            &mut LayoutScratch::default(),
            &cmd,
            |_| unreachable!(),
        )
        .unwrap();
        assert!(matches!(outcome, ApplyOutcome::Applied(_)));
        assert_eq!(s.node(id(4)).unwrap().container, Some(id(10)));
        assert_eq!(preview.preview_positions[&id(10)], pos(&s, 10));
        assert_ne!(pos(&s, 10), original.nodes[&id(10)].pos);
        let sizing = s.node(id(10)).unwrap().sizing;
        assert!(preview.changes.contains(&GraphChange::ResizeNode {
            node: id(10),
            sizing
        }));
        for (node, point) in preview.preview_positions {
            assert_eq!(s.node(node).unwrap().pos, point);
        }
        if mode == BranchDeleteMode::PromoteChildren {
            assert_eq!(children(&s, 1), [id(5), id(4)]);
        } else {
            assert_eq!(children(&s, 1), [id(4)]);
        }
        undo(&mut s, &original);
    }
}

#[test]
fn pinned_frame_preview_uses_authored_position() {
    let mut s = GraphStore::new(graph([card(1, 0, Auto), frame(2, 1)]));
    let mut policy = MindmapPolicy::default();
    policy.container_fit = Some(ContainerFitOptions::default().with_pinned_containers([id(2)]));
    let before = pos(&s, 2);
    let preview = plan(&s, &policy, &tidy());
    assert_eq!(preview.preview_positions[&id(2)], before);
    apply_mindmap_command(
        &mut s,
        &policy,
        &LayoutGeometry::default(),
        &mut LayoutScratch::default(),
        &tidy(),
        |_| unreachable!(),
    )
    .unwrap();
    assert_eq!(pos(&s, 2), before);
}

#[test]
fn reused_template_cannot_override_pending_layout_or_visibility() {
    let mut s = GraphStore::new(graph([card(1, 0, Auto), frame(2, 0)]));
    let mut new_node = spec(3);
    new_node.origin = (0.5, 1.);
    new_node.container = Some(id(2));
    new_node.sizing = NodeSizing::fixed_width(100.);
    let cmd = Cmd::InsertChild {
        parent: id(1),
        new_node: new_node.clone(),
        side: Some(Left),
    };
    let policy = MindmapPolicy::default();
    let preview = plan(&s, &policy, &cmd);
    let expected = &preview.create_nodes[0];
    apply_mindmap_command(
        &mut s,
        &policy,
        &LayoutGeometry::default(),
        &mut LayoutScratch::default(),
        &cmd,
        |_| {
            let mut template = frame(99, 98).with_branch_layout(Mode::TopDown);
            template.branch_summary = Some(BranchSummary::new(id(98), [id(97)]));
            template.branch_connector = Some(BranchConnectorStyle::new());
            template.hidden = true;
            template.collapsed = true;
            template.extent = NodeExtent::Container;
            template.expand_container = true;
            template.branch_offset = CanvasPoint::new(78., 23.);
            template
        },
    )
    .unwrap();
    let n = s.node(id(3)).unwrap();
    assert!(!n.is_container && !n.hidden);
    assert_eq!(n.pos, expected.pos);
    assert_eq!(n.sizing, new_node.sizing);
    assert_eq!(n.origin, new_node.origin);
    assert_eq!(n.container, new_node.container);
    assert_eq!(n.collapsed, new_node.collapsed);
    assert_eq!(n.extent, new_node.extent);
    assert_eq!(n.expand_container, new_node.expand_container);
    assert_eq!(n.branch_connector, new_node.branch_connector);
    assert_eq!(n.branch_summary, new_node.branch_summary.as_ref());
    assert_eq!(n.branch_parent, expected.branch_parent);
    assert_eq!(n.sibling_order, expected.sibling_order);
    assert_eq!(n.branch_side, expected.branch_side);
    assert_eq!(n.branch_side_locked, expected.branch_side_locked);
    assert_eq!(n.branch_layout, None);
    assert_eq!(n.branch_offset, CanvasPoint::default());
}

#[test]
fn nested_bilateral_resets_wings_for_navigation_collection_indent_and_switch() {
    use ArrowDirection as D;
    let mut s = GraphStore::new(graph([
        card(1, 0, Auto).with_branch_layout(Mode::Bilateral),
        card(2, 1, Left).with_branch_layout(Mode::Bilateral),
        card(3, 2, Right),
        card(4, 2, Left),
        card(5, 2, Right),
    ]));
    let policy = MindmapPolicy::default();
    let mut view = CanvasView::default();
    view.sync_graph(&s);
    let nav = |i, dir| navigate_branch(&s, &view, &policy, id(i), dir);
    assert_eq!(nav(2, D::Right), Some(id(3)));
    assert_eq!(nav(2, D::Left), Some(id(4)));
    assert_eq!(nav(3, D::Down), Some(id(5)));
    assert_eq!(nav(3, D::Left), Some(id(2)));
    let mut target = CollectorTarget::new(id(2));
    target.side = Some(Left);
    assert_eq!(target.resolve(&s, &policy).unwrap().index, 2);
    let cmd = target.next_command(&s, &policy, spec(6)).unwrap();
    check(&mut s, cmd);
    assert!(s.node(id(6)).unwrap().branch_side_locked);
    check(&mut s, Cmd::Indent { nodes: vec![id(5)] });
    assert_eq!(children(&s, 3), [id(5)]);
    check(
        &mut s,
        Cmd::SwitchSide {
            node: id(3),
            side: Left,
        },
    );
    assert_eq!(s.node(id(3)).unwrap().branch_side, Left);
}

#[test]
fn mixed_boundary_uses_incoming_parent_and_peer_axes_and_outgoing_children() {
    use ArrowDirection as D;
    let s = GraphStore::new(graph([
        card(1, 0, Auto).with_branch_layout(Mode::Right),
        card(2, 1, Auto),
        card(3, 1, Auto).with_branch_layout(Mode::TopDown),
        card(4, 3, Auto).with_branch_layout(Mode::Left),
        card(5, 3, Auto),
        card(6, 4, Auto),
    ]));
    let mut view = CanvasView::default();
    view.sync_graph(&s);
    let nav = |i, d| navigate_branch(&s, &view, &MindmapPolicy::default(), id(i), d);
    assert_eq!(nav(3, D::Left), Some(id(1)));
    assert_eq!(nav(3, D::Up), Some(id(2)));
    assert_eq!(nav(3, D::Down), Some(id(4)));
    assert_eq!(nav(4, D::Up), Some(id(3)));
    assert_eq!(nav(4, D::Right), Some(id(5)));
    assert_eq!(nav(4, D::Left), Some(id(6)));
}

#[test]
fn auto_anchor_uses_rect_centers_and_persists_without_locking() {
    let mut anchor = card(2, 1, Auto);
    anchor.origin = (1., 0.);
    let mut s = GraphStore::new(graph([card(1, 0, Auto), anchor]));
    assert!(pos(&s, 2).x > pos(&s, 1).x);
    let mut view = CanvasView::default();
    view.sync_graph(&s);
    assert_eq!(
        navigate_branch(
            &s,
            &view,
            &MindmapPolicy::default(),
            id(1),
            ArrowDirection::Left
        ),
        Some(id(2))
    );
    assert_eq!(
        document_slot(&s, Some(id(1)), Some(Left), None, Some(id(2))),
        0
    );
    let mut target = CollectorTarget::new(id(1));
    target.after_sibling = Some(id(2));
    let cmd = target
        .next_command(&s, &MindmapPolicy::default(), spec(3))
        .unwrap();
    check(&mut s, cmd);
    for i in [2, 3] {
        let n = s.node(id(i)).unwrap();
        assert_eq!(n.branch_side, Left);
        assert!(!n.branch_side_locked);
    }
    check(
        &mut s,
        Cmd::TidySubtree {
            root: id(1),
            clear_manual_offsets: false,
            rebalance_wings: true,
        },
    );
    assert_ne!(
        s.node(id(2)).unwrap().branch_side,
        s.node(id(3)).unwrap().branch_side
    );
}

#[test]
fn measured_width_determines_unpersisted_anchor_wing() {
    let mut root = card(1, 0, Auto);
    root.sizing = NodeSizing::auto();
    let mut anchor = card(2, 1, Auto);
    anchor.pos.x = 500.;
    let s = GraphStore::new(graph([root, anchor]));
    let mut geometry = LayoutGeometry::default();
    geometry
        .node_sizes
        .insert(id(1), CanvasSize::new(700., 80.));
    let cmd = Cmd::InsertSibling {
        anchor: id(2),
        position: SiblingPosition::Before,
        new_node: spec(3),
        side: None,
    };
    let p = plan_mindmap_command(
        &s,
        &MindmapPolicy::default(),
        &geometry,
        &mut LayoutScratch::default(),
        &cmd,
    )
    .unwrap();
    assert_eq!(p.create_nodes[0].branch_side, Left);
    assert!(p.changes.iter().any(|c| matches!(c, GraphChange::ReparentBranch { node, side: Some(Left), .. } if *node == id(2))));
}

#[test]
fn fallback_collection_advances_after_the_resolved_sibling() {
    let mut s = GraphStore::new(graph([
        card(1, 0, Auto),
        card(2, 1, Right),
        card(3, 1, Left),
        card(4, 1, Left),
    ]));
    let policy = MindmapPolicy::default();
    let mut target = CollectorTarget::new(id(2));
    target.fallback_root = Some(id(1));
    check(
        &mut s,
        Cmd::Delete {
            nodes: vec![id(2)],
            mode: BranchDeleteMode::DeleteSubtree,
        },
    );
    for i in [5, 6] {
        target.after_sibling = Some(id(if i == 5 { 3 } else { 5 }));
        let slot = target.resolve(&s, &policy).unwrap();
        assert_eq!(slot.after_sibling, target.after_sibling);
        assert_eq!(slot.side, Some(Left));
        let command = target.next_command(&s, &policy, spec(i)).unwrap();
        check(&mut s, command);
        let n = s.node(id(i)).unwrap();
        assert_eq!(n.branch_side, Left);
        assert!(!n.branch_side_locked);
    }
    assert_eq!(children(&s, 1), [3, 5, 6, 4].map(id));
}

#[test]
fn ghost_slot_obeys_each_windows_fold_and_focus() {
    let mut s = GraphStore::new(graph([
        card(1, 0, Auto),
        card(2, 1, Right),
        card(3, 1, Right),
        card(4, 2, Auto),
        card(5, 2, Auto),
        card(6, 2, Auto),
        card(7, 1, Right),
        card(8, 3, Auto),
        card(9, 3, Auto),
    ]));
    apply(&mut s, &tidy());
    let mut expanded = CanvasView::default();
    expanded.sync_graph(&s);
    let mut folded = expanded.clone();
    folded.set_view_collapsed(&s, id(2), Some(true));
    let ghost = |view: &CanvasView, parent, drag| {
        let r = request(
            &[drag],
            DropIntent::AsChild {
                parent: id(parent),
                side: Right,
            },
        );
        plan_ghost_slot(
            &s,
            view,
            &MindmapPolicy::default(),
            &r.preview,
            &r.drag_roots,
            &mut LayoutScratch::default(),
        )
        .unwrap()
    };
    let a = ghost(&folded, 1, 7);
    let b = ghost(&expanded, 1, 7);
    assert!(!a.contains_key(&id(4)));
    assert!(b.contains_key(&id(4)));
    assert!(a[&id(3)].y - a[&id(2)].y < b[&id(3)].y - b[&id(2)].y);
    let compact = compact_view_for_fold(
        &s,
        &folded,
        &MindmapPolicy::default(),
        id(1),
        &mut LayoutScratch::default(),
    )
    .unwrap();
    assert_eq!(a, compact);
    expanded.set_focus_root(&s, Some(id(2)));
    let focused = ghost(&expanded, 2, 6);
    assert!(focused.contains_key(&id(2)));
    assert!(!focused.contains_key(&id(1)));
    assert!(!focused.contains_key(&id(3)));
}

#[test]
fn shift_delete_and_backspace_stay_available_to_the_host() {
    for key in [LogicalKey::Delete, LogicalKey::Backspace] {
        let mut sample = KeySample::new(key, Default::default());
        assert_eq!(
            resolve_mindmap_key(FocusScope::CanvasNode, sample),
            Some(MindmapKeyIntent::Delete)
        );
        sample.modifiers.shift = true;
        for scope in [FocusScope::CanvasNode, FocusScope::OutlineRow] {
            assert_eq!(resolve_mindmap_key(scope, sample), None);
        }
    }
}

#[test]
fn wide_batch_promotion_emits_one_final_sibling_list() {
    let mut s = GraphStore::new(graph((1..=4001).map(|i| card(i, u64::from(i != 1), Right))));
    let cmd = Cmd::Delete {
        nodes: (2..=4000).step_by(2).map(id).collect(),
        mode: BranchDeleteMode::PromoteChildren,
    };
    let preview = plan(&s, &MindmapPolicy::default(), &cmd);
    let mut unindexed = Meter::new(&s);
    unindexed.scans = Some(Cell::new(0));
    assert_eq!(plan(&unindexed, &MindmapPolicy::default(), &cmd), preview);
    assert!(unindexed.scans.unwrap().get() <= 2);
    let orders: Vec<_> = preview
        .changes
        .iter()
        .filter_map(|c| match c {
            GraphChange::ReorderSiblings { ordered_nodes, .. } => Some(ordered_nodes),
            _ => None,
        })
        .collect();
    let survivors: Vec<_> = (3..=4001).step_by(2).map(id).collect();
    assert_eq!(orders, [&survivors]);
    assert!(matches!(apply(&mut s, &cmd), ApplyOutcome::Applied(_)));
    assert_eq!(children(&s, 1), survivors);
}

#[test]
fn deep_reflow_and_tidy_reuse_ancestry_and_wide_indent_visits_peers_once() {
    let deep = GraphStore::new(graph((1..=2000).map(|i| card(i, i - 1, Right))));
    let wide = GraphStore::new(graph((1..=2000).map(|i| card(i, u64::from(i != 1), Right))));
    for (store, command) in [
        (
            &deep,
            Cmd::ReflowOnSizeChange {
                changed_nodes: (1..=2000).rev().map(id).collect(),
                anchor: None,
            },
        ),
        (
            &deep,
            Cmd::TidyAllForest {
                clear_manual_offsets: true,
                rebalance_wings: true,
            },
        ),
        (
            &wide,
            Cmd::Indent {
                nodes: (3..=2000).map(id).collect(),
            },
        ),
    ] {
        let meter = Meter::new(store);
        let preview = plan(&meter, &MindmapPolicy::default(), &command);
        assert_eq!(preview.affected_roots, [id(1)]);
        assert_eq!(preview.preview_positions.len(), 2000);
        assert!(
            meter.node_reads.get() < 2000 * 50,
            "{} node reads",
            meter.node_reads.get()
        );
    }
}

#[test]
fn external_container_drop_fits_nested_frames_in_preview_and_one_commit() {
    let mut inner = frame(2, 0).with_fixed_size(CanvasSize::new(96., 80.));
    inner.container = Some(id(1));
    let original = graph([frame(1, 0), inner, frame(4, 0)]);
    let mut store = GraphStore::new(original.clone());
    let mut excerpt = card(3, 0, Auto).with_fixed_size(CanvasSize::new(188., 150.));
    excerpt.pos = original.nodes[&id(2)].pos;
    let mut drop = request(&[], DropIntent::InsideContainer { container: id(2) });
    drop.external_payload_id = Some("excerpt".into());
    drop.drop_canvas_pos = Some(CanvasPoint::new(390., 300.));
    let mut preview = original.clone();
    preview.add_node(excerpt.clone());
    let mut pending = drop.clone();
    pending.drag_roots = vec![id(3)];
    let policy = MindmapPolicy::default();
    let plan = plan(&preview, &policy, &Cmd::Drop(pending));
    assert!(plan.affected_roots.is_empty());
    let outcome = handle_mindmap_drop(
        &mut store,
        &policy,
        &LayoutGeometry::default(),
        &mut LayoutScratch::default(),
        drop,
        |_, _| unreachable!(),
        |_| Some(excerpt),
    );
    assert!(matches!(outcome, DropCommitOutcome::Committed { .. }));
    assert_eq!(store.node(id(3)).unwrap().container, Some(id(2)));
    assert_eq!(pos(&store, 3), plan.preview_positions[&id(3)]);
    for frame in [id(1), id(2)] {
        let node = store.node(frame).unwrap();
        let size = node.sizing.resolve(None, policy.default_card_size);
        assert!(node.pos.x + size.width >= 490. && node.pos.y + size.height >= 380.);
        assert!(
            node.pos.x <= original.nodes[&frame].pos.x
                && node.pos.y <= original.nodes[&frame].pos.y
        );
        assert!(plan.changes.iter().any(|change| matches!(change,GraphChange::ResizeNode {node:target,sizing} if *target == frame && *sizing == node.sizing)));
    }
    assert_eq!(store.graph().nodes[&id(4)], original.nodes[&id(4)]);
    store.graph().validate().unwrap();
    undo(&mut store, &original);
    store.graph().validate().unwrap();
}

#[test]
fn moving_a_frame_with_a_selected_member_keeps_the_inner_container() {
    let mut member = card(2, 0, Auto);
    member.container = Some(id(1));
    let before = graph([frame(1, 0), member, frame(3, 0)]);
    let mut store = GraphStore::new(before.clone());
    let mut drop = request(&[1, 2], DropIntent::InsideContainer { container: id(3) });
    drop.drag_delta = CanvasPoint::new(100., 50.);
    drop.default_batch = ChangeBatch::new(vec![GraphChange::SetContainer {
        node: id(2),
        container: Some(id(3)),
    }]);
    check(&mut store, Cmd::Drop(drop.clone()));
    assert_eq!(store.node(id(1)).unwrap().container, Some(id(3)));
    assert_eq!(store.node(id(2)).unwrap().container, Some(id(1)));
    assert_eq!(pos(&store, 2), before.nodes[&id(2)].pos + drop.drag_delta);
    undo(&mut store, &before);
}

#[test]
fn deleting_an_independent_root_refits_its_entire_frame_chain() {
    let mut inner = frame(2, 0).with_fixed_size(CanvasSize::new(1300., 900.));
    inner.container = Some(id(1));
    let mut a = card(3, 0, Auto);
    a.container = Some(id(2));
    let mut b = card(4, 0, Auto);
    b.container = Some(id(2));
    b.pos.x += 1000.;
    let before = graph([
        frame(1, 0).with_fixed_size(CanvasSize::new(1500., 1200.)),
        inner,
        a,
        b,
    ]);
    let mut store = GraphStore::new(before.clone());
    let mut policy = MindmapPolicy::default();
    policy.container_fit = Some(ContainerFitOptions::default());
    for mode in [
        BranchDeleteMode::DeleteSubtree,
        BranchDeleteMode::PromoteChildren,
    ] {
        let cmd = Cmd::Delete {
            nodes: vec![id(4)],
            mode,
        };
        let preview = plan(&store, &policy, &cmd);
        assert!(preview.affected_roots.is_empty());
        let (committed, _) = apply_mindmap_command_with_plan(
            &mut store,
            &policy,
            &LayoutGeometry::default(),
            &mut LayoutScratch::default(),
            &cmd,
            |_| unreachable!(),
        )
        .unwrap();
        assert_eq!(preview, committed);
        for i in [1, 2] {
            assert!(
                store
                    .node(id(i))
                    .unwrap()
                    .sizing
                    .resolve(None, policy.default_card_size)
                    .width
                    < 500.
            );
        }
        undo(&mut store, &before);
    }
}

#[test]
fn pinned_frame_rejects_automatic_expansion_and_fold_preserves_anchors() {
    let mut member = card(3, 0, Auto);
    member.container = Some(id(2));
    member.expand_container = true;
    let before = graph([card(1, 0, Auto), frame(2, 1), member, frame(4, 1)]);
    let mut store = GraphStore::new(before.clone());
    let mut policy = MindmapPolicy::default();
    policy.container_fit = Some(
        ContainerFitOptions::default()
            .with_pinned_containers([id(2)])
            .with_anchor_node(id(4)),
    );
    let mut view = CanvasView::default();
    view.sync_graph(&store);
    let compact =
        compact_view_for_fold(&store, &view, &policy, id(1), &mut LayoutScratch::default())
            .unwrap();
    for i in [2, 4] {
        assert_eq!(compact[&id(i)], pos(&store, i));
    }
    let mut r = request(&[3], DropIntent::InsideContainer { container: id(2) });
    r.drag_delta = CanvasPoint::new(-200., 500.);
    r.default_batch = ChangeBatch::new(vec![
        GraphChange::MoveNodes(vec![(id(2), CanvasPoint::default())]),
        GraphChange::ResizeNode {
            node: id(2),
            sizing: NodeSizing::fixed(800., 600.),
        },
    ]);
    apply_mindmap_command(
        &mut store,
        &policy,
        &LayoutGeometry::default(),
        &mut LayoutScratch::default(),
        &Cmd::Drop(r),
        |_| unreachable!(),
    )
    .unwrap();
    assert_eq!(store.graph().nodes[&id(2)], before.nodes[&id(2)]);
    undo(&mut store, &before);
}

#[test]
fn manual_reference_waypoints_follow_only_a_shared_final_translation() {
    let mut g = graph([card(1, 0, Auto), card(2, 1, Right), card(3, 0, Auto)]);
    let point = CanvasPoint::new(360., 415.);
    for i in [2, 3] {
        g.add_edge(
            Edge::with_anchors(
                id(1),
                EdgeAnchor::default(),
                id(i),
                EdgeAnchor::default(),
                (),
            )
            .with_kind(EdgeKind::Reference)
            .with_id(EdgeId::from_u64(i))
            .with_route(EdgeRoute::polyline())
            .with_waypoints(vec![point]),
        );
    }
    let mut store = GraphStore::new(g);
    apply(&mut store, &tidy());
    let before = store.graph().clone();
    let mut r = request(
        &[1],
        DropIntent::Canvas {
            pos: CanvasPoint::default(),
        },
    );
    r.drag_delta = CanvasPoint::new(50., 25.);
    let shifted = point + r.drag_delta;
    r.default_batch = ChangeBatch::new(
        [2, 3]
            .map(|i| GraphChange::SetEdgeRoute {
                edge: EdgeId::from_u64(i),
                route: EdgeRoute::polyline(),
                waypoints: Some(vec![shifted]),
            })
            .to_vec(),
    );
    check(&mut store, Cmd::Drop(r));
    assert_eq!(
        store.graph().edges[&EdgeId::from_u64(2)].waypoints,
        [shifted]
    );
    assert_eq!(store.graph().edges[&EdgeId::from_u64(3)].waypoints, [point]);
    undo(&mut store, &before);
}

#[test]
fn nonfinite_drag_positions_and_offsets_are_rejected_before_replay() {
    for (node, x, delta) in [
        (1, 0., f32::NAN),
        (2, 0., f32::INFINITY),
        (1, f32::MAX, f32::MAX),
        (2, f32::MAX, f32::MAX),
    ] {
        let mut g = graph([card(1, 0, Auto), card(2, 1, Right)]);
        g.nodes.get_mut(&id(node)).unwrap().pos.x = x;
        let mut store = GraphStore::new(g.clone());
        let mut r = request(
            &[node],
            DropIntent::Canvas {
                pos: CanvasPoint::default(),
            },
        );
        r.drag_delta.x = delta;
        let cmd = Cmd::Drop(r);
        let policy = MindmapPolicy::default();
        let geometry = LayoutGeometry::default();
        let mut scratch = LayoutScratch::default();
        assert!(matches!(
            plan_mindmap_command(&store, &policy, &geometry, &mut scratch, &cmd),
            Err(MindmapError::Store(StoreError::InvalidGeometry))
        ));
        assert!(matches!(
            apply_mindmap_command(
                &mut store,
                &policy,
                &geometry,
                &mut scratch,
                &cmd,
                |_| unreachable!()
            ),
            Err(MindmapError::Store(StoreError::InvalidGeometry))
        ));
        assert_eq!(store.graph(), &g);
        assert!(!store.can_undo());
    }
}

#[test]
fn external_default_and_outside_positions_land_inside_the_target() {
    let mut f = frame(1, 0).with_fixed_size(CanvasSize::new(600., 400.));
    f.pos = CanvasPoint::new(1800., 900.);
    let rect = CanvasRect::new(f.pos, CanvasSize::new(600., 400.));
    let before = graph([f]);
    let mut store = GraphStore::new(before.clone());
    for initial in [CanvasPoint::default(), CanvasPoint::new(-400., 5.)] {
        let mut drop = request(&[], DropIntent::InsideContainer { container: id(1) });
        drop.preview.target_rect = Some(rect);
        drop.external_payload_id = Some("excerpt".into());
        let mut node = card(2, 0, Auto);
        node.pos = initial;
        let result = handle_mindmap_drop(
            &mut store,
            &MindmapPolicy::default(),
            &LayoutGeometry::default(),
            &mut LayoutScratch::default(),
            drop,
            |_, _| unreachable!(),
            |_| Some(node),
        );
        assert!(matches!(result, DropCommitOutcome::Committed { .. }));
        assert!(rect.contains_rect(CanvasRect::new(pos(&store, 2), CanvasSize::new(100., 80.))));
        assert_eq!(store.graph().nodes[&id(1)], before.nodes[&id(1)]);
        undo(&mut store, &before);
    }
}

#[test]
fn folded_as_child_ghost_excludes_the_incoming_expanded_tree() {
    let store = GraphStore::new(graph([
        card(1, 0, Auto),
        card(2, 1, Right),
        card(3, 1, Right),
        card(4, 0, Auto),
        card(5, 4, Right),
        card(6, 4, Right),
        card(7, 4, Right),
        card(8, 3, Right),
    ]));
    let mut view = CanvasView::default();
    view.sync_graph(&store);
    view.set_view_collapsed(&store, id(2), Some(true));
    let policy = MindmapPolicy::default();
    let mut scratch = LayoutScratch::default();
    let compact = compact_view_for_fold(&store, &view, &policy, id(1), &mut scratch).unwrap();
    let preview = DropPreview::new(
        DropIntent::AsChild {
            parent: id(2),
            side: Right,
        },
        None,
        None,
    );
    for roots in [vec![id(4)], vec![]] {
        let ghost =
            plan_ghost_slot(&store, &view, &policy, &preview, &roots, &mut scratch).unwrap();
        assert_eq!(ghost, compact);
    }
    view.set_view_collapsed(&store, id(2), Some(false));
    let ghost = plan_ghost_slot(&store, &view, &policy, &preview, &[], &mut scratch).unwrap();
    assert_ne!(ghost[&id(3)], compact[&id(3)]);
}

#[test]
fn semantic_drop_translates_canvas_labels_once_with_or_without_waypoints() {
    for routed in [false, true] {
        let mut g = graph([card(1, 0, Auto), card(2, 1, Right), card(3, 0, Auto)]);
        let point = CanvasPoint::new(310., 205.);
        let bend = CanvasPoint::new(360., 415.);
        let shift = CanvasPoint::new(50., 25.);
        let mut changes = Vec::new();
        for i in [2, 3] {
            let edge = EdgeId::from_u64(i);
            let mut reference = Edge::between_nodes(id(1), id(i))
                .with_kind(EdgeKind::Reference)
                .with_id(edge)
                .with_label_placement(EdgeLabelPlacement::CanvasPoint(point));
            if routed {
                reference = reference
                    .with_route(EdgeRoute::polyline())
                    .with_waypoints(vec![bend]);
                changes.push(GraphChange::SetEdgeRoute {
                    edge,
                    route: EdgeRoute::polyline(),
                    waypoints: Some(vec![bend + shift]),
                });
            }
            g.add_edge(reference);
            changes.push(GraphChange::SetEdgeLabelPlacement {
                edge,
                placement: EdgeLabelPlacement::CanvasPoint(point + shift),
            });
        }
        let mut store = GraphStore::new(g);
        apply(&mut store, &tidy());
        let before = store.graph().clone();
        let mut r = request(
            &[1],
            DropIntent::Canvas {
                pos: CanvasPoint::default(),
            },
        );
        r.drag_delta = shift;
        r.default_batch = ChangeBatch::new(changes);
        check(&mut store, Cmd::Drop(r));
        for (i, delta) in [(2, shift), (3, CanvasPoint::default())] {
            let e = &store.graph().edges[&EdgeId::from_u64(i)];
            assert_eq!(
                e.label_placement,
                EdgeLabelPlacement::CanvasPoint(point + delta)
            );
            if routed {
                assert_eq!(e.waypoints, [bend + delta]);
            }
        }
        undo(&mut store, &before);
    }
}

#[test]
fn extra_labels_follow_the_final_subtree_delta_in_one_semantic_drop() {
    let mut g = graph([
        card(1, 0, Auto),
        card(2, 1, Right),
        card(3, 2, Right),
        card(4, 1, Right),
    ]);
    let fixed = CanvasPoint::new(123., 456.);
    let [inside, cross] = [3, 1].map(|target| {
        g.add_edge(Edge::reference(id(2), id(target)).with_extra_label(
            EdgeLabel::new("absolute").with_placement(EdgeLabelPlacement::CanvasPoint(fixed)),
        ))
    });
    let mut fixture = GraphStore::new(g);
    apply(&mut fixture, &tidy());
    let before = fixture.graph().clone();
    let mut store = GraphStore::new(before.clone());
    let mut drop = request(
        &[2],
        DropIntent::AsChild {
            parent: id(4),
            side: Right,
        },
    );
    drop.dragging_nodes = vec![id(2), id(3)];
    drop.drag_delta = CanvasPoint::new(13., 17.);
    drop.default_batch = ChangeBatch::new(
        [inside, cross]
            .map(|edge| GraphChange::TranslateEdgeExtraLabels {
                edge,
                delta: drop.drag_delta,
            })
            .to_vec(),
    );
    let rev = store.revisions();
    let mut stale = drop.clone();
    stale.default_batch = stale
        .default_batch
        .with_expected_geometry_rev(rev.geometry + 1);
    assert!(matches!(
        drop_commit(&mut store, stale),
        DropCommitOutcome::Rejected(_)
    ));
    assert_eq!(store.graph(), &before);
    assert_eq!(store.revisions(), rev);
    assert!(!store.undo());
    let preview = plan(&store, &MindmapPolicy::default(), &Cmd::Drop(drop.clone()));
    let delta = |i| preview.preview_positions[&id(i)] - before.nodes[&id(i)].pos;
    assert_ne!(delta(2), drop.drag_delta);
    assert_ne!(delta(2), CanvasPoint::default());
    assert_eq!(delta(2), delta(3));
    assert!(matches!(
        drop_commit(&mut store, drop),
        DropCommitOutcome::Committed { .. }
    ));
    for (edge, point) in [(inside, fixed + delta(2)), (cross, fixed)] {
        assert_eq!(
            store.graph().edges[&edge].extra_labels[0].placement,
            EdgeLabelPlacement::CanvasPoint(point)
        );
    }
    undo(&mut store, &before);
    assert!(!store.undo());
}

#[test]
fn fractional_translation_of_distant_roots_preserves_route() {
    for (from, to, distance) in [(1, 2, 1024.), (1, 2, 67_108_864.), (2, 1, 67_108_864.)] {
        let mut g = graph([card(1, 0, Auto), card(2, 0, Auto)]);
        g.nodes.get_mut(&id(1)).unwrap().pos = CanvasPoint::default();
        g.nodes.get_mut(&id(2)).unwrap().pos = CanvasPoint::new(distance, 0.);
        let bend = CanvasPoint::new(300., 200.);
        let edge = g.add_edge(
            Edge::reference(id(from), id(to))
                .with_route(EdgeRoute::polyline())
                .with_waypoints(vec![bend]),
        );
        let mut store = GraphStore::new(g);
        let mut r = request(
            &[1, 2],
            DropIntent::Canvas {
                pos: CanvasPoint::default(),
            },
        );
        r.drag_delta = CanvasPoint::new(12.1, 0.);
        let expected = bend + r.drag_delta;
        r.default_batch = ChangeBatch::new(vec![GraphChange::SetEdgeRoute {
            edge,
            route: EdgeRoute::polyline(),
            waypoints: Some(vec![expected]),
        }]);
        check(&mut store, Cmd::Drop(r));
        assert_eq!(store.graph().edges[&edge].waypoints, [expected]);
    }
}

#[test]
fn edge_attachment_is_reserved_for_the_host_even_for_external_payloads() {
    let mut s = GraphStore::new(graph([card(1, 0, Auto)]));
    let mut r = request(
        &[1],
        DropIntent::AttachToEdge {
            edge: EdgeId::from_u64(3),
            label_slot: None,
            position: CanvasPoint::default(),
            progress: 0.25,
        },
    );
    assert!(matches!(
        drop_commit(&mut s, r.clone()),
        DropCommitOutcome::Unhandled
    ));
    r.external_payload_id = Some("note".into());
    let outcome = handle_mindmap_drop(
        &mut s,
        &MindmapPolicy::default(),
        &LayoutGeometry::default(),
        &mut LayoutScratch::default(),
        r,
        |_, _| unreachable!(),
        |_| unreachable!(),
    );
    assert!(matches!(outcome, DropCommitOutcome::Unhandled));
    assert!(!s.can_undo());
}

#[test]
fn connector_only_edits_skip_the_hierarchy_on_unindexed_sources() {
    let store = GraphStore::new(graph([card(1, 0, Auto), card(2, 1, Right)]));
    let mut meter = Meter::new(&store);
    meter.scans = Some(Cell::new(0));
    let cmd = Cmd::SetBranchConnector {
        node: id(2),
        connector: Some(BranchConnectorStyle::new()),
    };
    let preview = plan(&meter, &MindmapPolicy::default(), &cmd);
    assert_eq!(meter.scans.unwrap().get(), 0);
    assert_eq!(preview.changes.len(), 1);
    assert!(preview.affected_roots.is_empty());
}

#[test]
fn external_drop_with_expected_content_rev_validates_live_store_and_commits() {
    let mut store = GraphStore::new(graph([card(1, 0, Auto)]));
    let rev = store.revisions();
    let new_id = id(2);
    let mut req = request(
        &[],
        DropIntent::AsChild {
            parent: id(1),
            side: Right,
        },
    );
    req.external_payload_id = Some("excerpt-1".into());
    req.default_batch = ChangeBatch::default()
        .with_source_id(store.source_id())
        .with_expected_topology_rev(rev.topology)
        .with_expected_geometry_rev(rev.geometry)
        .with_expected_content_rev(rev.content + 1);
    let stale_outcome = handle_mindmap_drop(
        &mut store,
        &MindmapPolicy::default(),
        &LayoutGeometry::default(),
        &mut LayoutScratch::default(),
        req.clone(),
        |_, _| unreachable!(),
        |_| Some(card(2, 0, Auto)),
    );
    assert!(matches!(
        stale_outcome,
        DropCommitOutcome::Rejected(jellyflow::CommitError::StaleContent { expected, actual })
            if expected == rev.content + 1 && actual == rev.content
    ));
    assert!(!store.graph().nodes.contains_key(&new_id));

    req.default_batch = req.default_batch.with_expected_content_rev(rev.content);
    let ok_outcome = handle_mindmap_drop(
        &mut store,
        &MindmapPolicy::default(),
        &LayoutGeometry::default(),
        &mut LayoutScratch::default(),
        req,
        |_, _| unreachable!(),
        |_| Some(card(2, 0, Auto)),
    );
    assert!(matches!(
        ok_outcome,
        DropCommitOutcome::Committed {
            semantic_completed: true,
            ..
        }
    ));
    assert_eq!(store.graph().nodes[&new_id].branch_parent, Some(id(1)));
}

#[test]
fn planned_insert_uses_the_original_loading_and_one_atomic_receipt() {
    let original = graph([card(1, 0, Auto), card(2, 1, Right)]);
    let mut store = GraphStore::new(original.clone());
    let mut reload = GraphStore::new(original.clone());
    let mut node = spec(3);
    node.origin = (0.5, 0.25);
    node.collapsed = true;
    let command = Cmd::InsertSibling {
        anchor: id(2),
        position: SiblingPosition::After,
        new_node: node,
        side: Some(Right),
    };
    let planned = plan(&store, &MindmapPolicy::default(), &command);
    assert_eq!(planned.base_stamp, Some(DocumentStamp::of(&store)));
    assert_eq!(planned.base_document_key, Some(store.document_key()));
    let batch = planned.into_stamped_batch();
    assert_eq!(
        batch.expected_geometry_rev,
        Some(store.revisions().geometry)
    );
    assert!(matches!(
        apply_mindmap_plan_to(&mut reload, &planned),
        ApplyOutcome::Rejected(CommitError::StaleInstance)
    ));
    assert!(!reload.can_undo());
    let expected = planned.create_nodes[0].into_node(());
    assert!(matches!(
        apply_mindmap_plan_to(&mut store, &planned),
        ApplyOutcome::Applied(_)
    ));
    assert_eq!(store.graph().nodes[&id(3)], expected);
    assert!(matches!(
        store.commit_mindmap_plan(&planned),
        ApplyOutcome::Rejected(CommitError::StaleRevision { .. })
    ));
    undo(&mut store, &original);
}

#[test]
fn external_and_internal_drop_plans_share_placement_with_the_store_adapter() {
    let original = graph([
        card(1, 0, Auto).with_collapsed(true),
        card(2, 1, Right),
        card(3, 0, Auto),
    ]);
    let policy = MindmapPolicy::default();
    for external in [false, true] {
        let mut store = GraphStore::new(original.clone());
        let mut adapter = GraphStore::new(original.clone());
        let mut view = CanvasView::new();
        view.sync_graph(&store);
        let mut req = request(
            if external { &[] } else { &[3] },
            sibling(1, 2, 0, Some(Right)),
        );
        req.external_payload_id = external.then(|| "card".into());
        let mut pending = spec(4);
        pending.sizing = NodeSizing::fixed_size(pending.size_hint);
        let mut scratch = LayoutScratch::default();
        let source: &dyn GraphSource = &store;
        let drop = plan_external_mindmap_drop(
            source,
            &view,
            &req,
            &policy,
            &mut scratch,
            external.then_some(pending),
        )
        .unwrap();
        assert_eq!(drop.base_stamp, Some(DocumentStamp::of(&store)));
        assert_eq!(store.graph(), &original);
        assert!(matches!(
            apply_mindmap_plan_to(&mut store, &drop),
            ApplyOutcome::Applied(_)
        ));
        assert!(matches!(
            handle_mindmap_drop(
                &mut adapter,
                &policy,
                &LayoutGeometry::from_view(&original, &view),
                &mut scratch,
                req,
                |_, _| unreachable!(),
                |_| Some(card(4, 0, Auto))
            ),
            DropCommitOutcome::Committed { .. }
        ));
        let moved = if external { id(4) } else { id(3) };
        assert_eq!(store.node(moved).unwrap().branch_parent, Some(id(1)));
        assert_eq!(
            store.node(moved).unwrap().pos,
            adapter.node(moved).unwrap().pos
        );
        assert_eq!(
            store.node(moved).unwrap().sibling_order,
            adapter.node(moved).unwrap().sibling_order
        );
        undo(&mut store, &original);
    }
}

#[test]
fn controlled_drop_clamps_in_the_expanded_local_frame_and_commits_once() {
    struct Host(Graph);
    delegate_graph_source!(impl for Host => |this| &this.0;
        overrides { fn instance_id(&self) -> Option<u64> { Some(17) } }
    );
    impl GraphCommandTarget for Host {
        fn apply_change_batch(&mut self, _: &ChangeBatch) -> ApplyOutcome {
            panic!("creation and membership must share a transaction")
        }
    }
    impl MindmapCommitTarget for Host {
        fn commit_mindmap_plan(&mut self, plan: &MindmapPlan) -> ApplyOutcome {
            let batch = plan.into_stamped_batch();
            batch.validate(self).unwrap();
            let mut draft = self.0.clone();
            let mut delta = GraphDelta::default();
            for pending in &plan.create_nodes {
                delta
                    .added_nodes
                    .push(draft.add_node(pending.into_node(())));
            }
            for change in batch.changes {
                let GraphChange::SetContainer { node, container } = change else {
                    panic!("unexpected edit on collapsed frame")
                };
                draft.nodes.get_mut(&node).unwrap().container = container;
            }
            self.0 = draft;
            ApplyOutcome::Applied(
                ChangeReceipt::new(self.source_id(), GraphRevisions::default(), delta)
                    .with_instance_id(self.instance_id()),
            )
        }
    }
    let rect = CanvasRect::new(CanvasPoint::new(100., 100.), CanvasSize::new(300., 240.));
    let frame = Node::container_frame("frame", rect, ())
        .with_id(id(1))
        .with_container_collapsed(true);
    let mut host = Host(graph([frame]));
    let mut view = CanvasView::new();
    view.sync_graph(&host);
    view.set_view_layout_overrides(id(1), [(id(1), CanvasPoint::new(700., 400.))]);
    let mut req = request(&[], DropIntent::InsideContainer { container: id(1) });
    req.external_payload_id = Some("card".into());
    req.drop_canvas_pos = Some(CanvasPoint::new(705., 410.));
    let mut pending = spec(2);
    pending.origin = (0.5, 0.5);
    pending.sizing = NodeSizing::fixed_size(pending.size_hint);
    let policy = MindmapPolicy::default();
    let mut scratch = LayoutScratch::default();
    req.default_batch = ChangeBatch::default().with_expected_instance_id(16);
    assert!(matches!(
        try_plan_external_mindmap_drop(
            &host,
            &view,
            &req,
            &policy,
            &mut scratch,
            Some(pending.clone())
        ),
        Err(MindmapError::Commit(CommitError::StaleInstance))
    ));
    req.default_batch = ChangeBatch::default().with_expected_instance_id(17);
    let plan =
        try_plan_external_mindmap_drop(&host, &view, &req, &policy, &mut scratch, Some(pending))
            .unwrap()
            .unwrap();
    assert_eq!(plan.base_stamp, Some(DocumentStamp::of(&host)));
    assert_eq!(
        plan,
        serde_json::from_slice::<MindmapPlan>(&serde_json::to_vec(&plan).unwrap()).unwrap()
    );
    assert!(host.node(id(2)).is_none());
    let target: &mut dyn MindmapCommitTarget = &mut host;
    assert!(matches!(
        apply_mindmap_plan_to(target, &plan),
        ApplyOutcome::Applied(_)
    ));
    let child = host.node(id(2)).unwrap();
    assert_eq!(child.container, Some(id(1)));
    assert_eq!(child.pos, CanvasPoint::new(150., 140.));
}
