use super::*;

fn style() -> BranchConnectorStyle {
    BranchConnectorStyle::new()
        .with_route(EdgeRoute::fork_spine())
        .with_attachment(BranchAttachment::SideCenter)
}

fn topics() -> Graph {
    graph([
        card(1, 0, Auto),
        card(2, 1, Right),
        card(3, 1, Left),
        card(4, 1, Right),
        card(5, 1, Right),
    ])
}

fn summarized() -> Graph {
    let mut g = topics();
    g.add_node(
        card(6, 0, Auto)
            .with_branch_connector(style())
            .with_branch_summary(BranchSummary::new(id(1), [id(2), id(4)])),
    );
    g.add_node(card(7, 6, Auto));
    g
}

fn rejected(store: &mut GraphStore, c: Cmd) {
    let before = store.graph().clone();
    let rev = store.revisions();
    let policy = MindmapPolicy::default();
    let geometry = LayoutGeometry::default();
    let mut scratch = LayoutScratch::default();
    assert!(plan_mindmap_command(store, &policy, &geometry, &mut scratch, &c).is_err());
    assert!(
        apply_mindmap_command(
            store,
            &policy,
            &geometry,
            &mut scratch,
            &c,
            |_| unreachable!()
        )
        .is_err()
    );
    assert_eq!(store.graph(), &before);
    assert_eq!(store.revisions(), rev);
    assert!(!store.undo());
}

fn targets(s: &GraphStore, owner: u64) -> Option<&[NodeId]> {
    s.node(id(owner))
        .unwrap()
        .branch_summary
        .map(|range| range.targets.as_slice())
}

#[test]
fn add_summary_owns_placement_and_connector() {
    let before = topics();
    let mut store = GraphStore::new(before.clone());
    let plan = check(
        &mut store,
        Cmd::AddSummary {
            parent: id(1),
            targets: vec![id(2), id(4)],
            node: spec(6).with_branch_connector(style()),
        },
    );
    let created = &plan.create_nodes[0];
    assert_eq!(created.branch_summary, created.spec.branch_summary);
    assert_eq!(created.branch_connector, Some(style()));
    assert_eq!(plan.edit_target, Some(id(6)));
    assert_eq!(plan.preview_positions[&id(6)], pos(&store, 6));
    assert_eq!(children(&store, 0), [id(1)]);
    assert_eq!(targets(&store, 6).unwrap(), [id(2), id(4)]);
    undo(&mut store, &before);
}

#[test]
fn update_and_detach_reflow_the_original_tree() {
    let mut before = summarized();
    let shape = Some(jellyflow::SummaryBracketShape::SquareBracket);
    before
        .nodes
        .get_mut(&id(6))
        .unwrap()
        .branch_summary
        .as_mut()
        .unwrap()
        .shape = shape;
    let mut store = GraphStore::new(before.clone());
    let plan = check(
        &mut store,
        Cmd::UpdateSummary {
            summary: id(6),
            targets: vec![id(4), id(5)],
        },
    );
    assert_eq!(plan.affected_roots, [id(1)]);
    assert_eq!(targets(&store, 6).unwrap(), [id(4), id(5)]);
    assert_eq!(
        store.node(id(6)).unwrap().branch_summary.unwrap().shape,
        shape
    );
    assert!(plan.preview_positions.contains_key(&id(7)));
    undo(&mut store, &before);

    let plan = check(&mut store, Cmd::DetachSummary { summary: id(6) });
    assert_eq!(plan.affected_roots, [id(1)]);
    assert!(plan.preview_positions.contains_key(&id(2)));
    assert_eq!(targets(&store, 6), None);
    assert_eq!(children(&store, 0), [id(1), id(6)]);
    assert_eq!(store.node(id(6)).unwrap().branch_connector, Some(style()));
    assert_eq!(pos(&store, 6), before.nodes[&id(6)].pos);
    assert_eq!(store.graph().nodes[&id(7)], before.nodes[&id(7)]);
    undo(&mut store, &before);
}

#[test]
fn rejects_invalid_ranges_and_enter_on_attached_summary() {
    let mut store = GraphStore::new(summarized());
    for targets in [vec![], vec![id(2), id(5)], vec![id(2), id(3)], vec![id(7)]] {
        rejected(
            &mut store,
            Cmd::UpdateSummary {
                summary: id(6),
                targets: targets.clone(),
            },
        );
        rejected(
            &mut store,
            Cmd::AddSummary {
                parent: id(1),
                targets,
                node: spec(8),
            },
        );
    }
    rejected(
        &mut store,
        Cmd::InsertSibling {
            anchor: id(6),
            position: SiblingPosition::After,
            new_node: spec(8),
            side: None,
        },
    );
    rejected(
        &mut store,
        Cmd::InsertChild {
            parent: id(1),
            new_node: spec(8).with_branch_summary(BranchSummary::new(id(1), [id(2)])),
            side: None,
        },
    );
}

#[test]
fn insert_enrolls_only_inside_each_overlapping_range_on_its_wing() {
    let mut before = summarized();
    before.add_node(
        card(9, 0, Auto).with_branch_summary(BranchSummary::new(id(1), [id(2), id(4), id(5)])),
    );
    let mut store = GraphStore::new(before.clone());
    use SiblingPosition::{After, Before};
    for (anchor, position, short, long) in [
        (2, Before, vec![2, 4], vec![2, 4, 5]),
        (2, After, vec![2, 8, 4], vec![2, 8, 4, 5]),
        (3, After, vec![2, 4], vec![2, 4, 5]),
        (4, Before, vec![2, 8, 4], vec![2, 8, 4, 5]),
        (4, After, vec![2, 4], vec![2, 4, 8, 5]),
        (5, After, vec![2, 4], vec![2, 4, 5]),
    ] {
        let command = Cmd::InsertSibling {
            anchor: id(anchor),
            position,
            new_node: spec(8),
            side: None,
        };
        let unindexed = plan_mindmap_command(
            &before,
            &MindmapPolicy::default(),
            &LayoutGeometry::default(),
            &mut LayoutScratch::default(),
            &command,
        )
        .unwrap();
        let plan = check(&mut store, command);
        assert_eq!(unindexed.preview_positions, plan.preview_positions);
        for (owner, expected) in [(6, short), (9, long)] {
            assert_eq!(
                targets(&store, owner).unwrap(),
                expected.into_iter().map(id).collect::<Vec<_>>()
            );
        }
        undo(&mut store, &before);
    }
}

#[test]
fn auto_sibling_follows_the_group_even_when_its_anchor_is_on_the_other_side() {
    let mut before = summarized();
    let anchor = before.nodes.get_mut(&id(2)).unwrap();
    anchor.branch_side = Auto;
    anchor.pos.x = -300.;
    let mut store = GraphStore::new(before.clone());
    check(
        &mut store,
        Cmd::InsertSibling {
            anchor: id(2),
            position: SiblingPosition::After,
            new_node: spec(8),
            side: None,
        },
    );
    assert_eq!(targets(&store, 6).unwrap(), [id(2), id(8), id(4)]);
    for node in [2, 4, 8] {
        assert_eq!(store.node(id(node)).unwrap().branch_side, Right);
    }
    store.graph().validate().unwrap();
    undo(&mut store, &before);
}

#[test]
fn opposite_wing_insertion_leaves_an_automatic_range_intact() {
    let mut before = summarized();
    for target in [2, 4] {
        before.nodes.get_mut(&id(target)).unwrap().branch_side = Auto;
    }
    let mut store = GraphStore::new(before.clone());
    check(
        &mut store,
        Cmd::InsertSibling {
            anchor: id(3),
            position: SiblingPosition::After,
            new_node: spec(8),
            side: None,
        },
    );
    assert_eq!(targets(&store, 6).unwrap(), [id(2), id(4)]);
    store.graph().validate().unwrap();
    undo(&mut store, &before);
}

#[test]
fn implicit_summary_cleanup_matches_transaction_and_undo() {
    let before = summarized();
    let mut store = GraphStore::new(before.clone());
    for (command, remaining) in [
        (
            Cmd::Delete {
                nodes: vec![id(2)],
                mode: BranchDeleteMode::DeleteSubtree,
            },
            Some(id(4)),
        ),
        (
            Cmd::SwitchSide {
                node: id(4),
                side: Left,
            },
            Some(id(2)),
        ),
        (Cmd::DetachToRoot { nodes: vec![id(2)] }, Some(id(4))),
        (
            Cmd::Delete {
                nodes: vec![id(2), id(4)],
                mode: BranchDeleteMode::PromoteChildren,
            },
            None,
        ),
        (
            Cmd::Delete {
                nodes: vec![id(1)],
                mode: BranchDeleteMode::PromoteChildren,
            },
            None,
        ),
        (
            Cmd::Delete {
                nodes: vec![id(1)],
                mode: BranchDeleteMode::DeleteSubtree,
            },
            None,
        ),
    ] {
        let plan = check(&mut store, command);
        assert_eq!(
            targets(&store, 6),
            remaining.as_ref().map(std::slice::from_ref)
        );
        assert_eq!(
            plan.preview_positions.contains_key(&id(7)),
            remaining.is_some()
        );
        assert_eq!(store.node(id(7)).unwrap().branch_parent, Some(id(6)));
        undo(&mut store, &before);
    }
}

#[test]
fn connector_override_and_reset_preserve_positions() {
    let before = summarized();
    let mut store = GraphStore::new(before.clone());
    for (node, connector) in [(id(2), Some(style())), (id(6), None)] {
        let plan = check(&mut store, Cmd::SetBranchConnector { node, connector });
        assert_eq!(
            plan.changes,
            [GraphChange::SetBranchConnector { node, connector }]
        );
        assert_eq!(store.node(node).unwrap().branch_connector, connector);
        undo(&mut store, &before);
    }
    rejected(
        &mut store,
        Cmd::SetBranchConnector {
            node: id(2),
            connector: Some(style().with_route(EdgeRoute::MindmapBranch {
                curvature: f32::NAN,
                underline: false,
            })),
        },
    );
}

#[test]
fn radial_summary_occupies_an_outer_ring() {
    let mut store = GraphStore::new(summarized());
    let policy = MindmapPolicy::default().with_layout(MindmapLayout::Radial(Default::default()));
    let plan = plan_mindmap_command(
        &store,
        &policy,
        &LayoutGeometry::default(),
        &mut LayoutScratch::default(),
        &tidy(),
    )
    .unwrap();
    let distance = |i| {
        let d = plan.preview_positions[&id(i)] - plan.preview_positions[&id(1)];
        d.x.hypot(d.y)
    };
    assert!(distance(6) > distance(2));
    assert!(distance(7) > distance(6));
    apply_mindmap_command(
        &mut store,
        &policy,
        &LayoutGeometry::default(),
        &mut LayoutScratch::default(),
        &tidy(),
        |_| unreachable!(),
    )
    .unwrap();
    assert_eq!(
        store.node(id(6)).unwrap().pos,
        plan.preview_positions[&id(6)]
    );
    store.graph().validate().unwrap();
}

#[test]
fn navigation_visits_visible_summaries_in_outline_order() {
    use ArrowDirection::*;
    let mut graph = summarized();
    graph.nodes.get_mut(&id(1)).unwrap().branch_layout = Some(Mode::Right);
    let mut view = CanvasView::new();
    view.sync_graph(&graph);
    let policy = MindmapPolicy::default();
    let go = |i, dir| navigate_branch(&graph, &view, &policy, id(i), dir);
    assert_eq!(go(1, Right), Some(id(2)));
    assert_eq!(go(4, Down), Some(id(6)));
    assert_eq!(go(5, Up), Some(id(6)));
    assert_eq!(go(6, Left), Some(id(1)));
    assert_eq!(go(6, Right), Some(id(7)));
    view.set_view_collapsed(&graph, id(1), Some(true));
    assert_eq!(navigate_branch(&graph, &view, &policy, id(1), Right), None);
}

fn ordered_range() -> Graph {
    let mut g = graph([
        card(1, 0, Auto),
        card(2, 1, Right),
        card(3, 1, Right),
        card(4, 1, Right),
        card(6, 0, Auto).with_branch_summary(BranchSummary::new(id(1), [id(2), id(3)])),
        card(7, 6, Auto),
    ]);
    for (node, key) in [(2, 1), (3, 2), (4, 5)] {
        g.nodes.get_mut(&id(node)).unwrap().sibling_order = key;
    }
    g
}

#[test]
fn promotion_next_to_inside_and_on_a_summary_matches_the_store() {
    for deleted in [4, 3, 6] {
        let mut before = ordered_range();
        if deleted == 3 {
            before.add_node(card(5, 3, Auto));
            before.nodes.get_mut(&id(6)).unwrap().branch_summary =
                Some(BranchSummary::new(id(1), [id(2), id(3), id(4)]));
        }
        let mut store = GraphStore::new(before.clone());
        let command = Cmd::Delete {
            nodes: vec![id(deleted)],
            mode: BranchDeleteMode::PromoteChildren,
        };
        let unindexed = plan_mindmap_command(
            &before,
            &MindmapPolicy::default(),
            &LayoutGeometry::default(),
            &mut LayoutScratch::default(),
            &command,
        )
        .unwrap();
        let plan = check(&mut store, command);
        assert_eq!(unindexed.changes, plan.changes);
        assert_eq!(unindexed.preview_positions, plan.preview_positions);
        match deleted {
            4 => {
                assert_eq!(children(&store, 1), [id(2), id(3)]);
                assert_eq!(targets(&store, 6).unwrap(), [id(2), id(3)]);
            }
            3 => {
                assert_eq!(children(&store, 1), [id(2), id(5), id(4)]);
                assert_eq!(targets(&store, 6), None);
                assert_eq!(store.node(id(7)).unwrap().branch_parent, Some(id(6)));
            }
            _ => {
                assert_eq!(store.node(id(7)).unwrap().branch_parent, None);
                assert!(children(&store, 0).contains(&id(7)));
            }
        }
        store.graph().validate().unwrap();
        undo(&mut store, &before);
        assert!(!store.can_undo());
    }
}

#[test]
fn reorder_in_range_skips_provisional_keys_and_cross_parent_appends_first() {
    let mut before = ordered_range();
    before.add_node(card(8, 0, Auto));
    before.add_node(card(9, 8, Right));
    let mut store = GraphStore::new(before.clone());
    let reorder = check(
        &mut store,
        Cmd::Drop(request(&[2], sibling(1, 3, 4, Some(Right)))),
    );
    assert_eq!(children(&store, 1), [id(3), id(2), id(4)]);
    assert_eq!(targets(&store, 6).unwrap(), [id(2), id(3)]);
    assert!(!reorder.changes.iter().any(|change| matches!(change,
        GraphChange::ReparentBranch { node, .. } if *node == id(2))));
    undo(&mut store, &before);
    let attach = check(
        &mut store,
        Cmd::Drop(request(&[9], sibling(1, 0, 2, Some(Right)))),
    );
    assert!(attach.changes.iter().any(|change| matches!(change,
        GraphChange::ReparentBranch { node, sibling_order, .. } if *node == id(9) && *sibling_order > 5)));
    assert_eq!(children(&store, 1), [id(9), id(2), id(3), id(4)]);
    assert_eq!(targets(&store, 6).unwrap(), [id(2), id(3)]);
    undo(&mut store, &before);
}

#[test]
fn explicit_auto_anchor_and_replayed_creation_follow_the_summary_wing() {
    let mut before = summarized();
    let anchor = before.nodes.get_mut(&id(2)).unwrap();
    anchor.branch_side = Auto;
    anchor.pos.x = -300.;
    let mut store = GraphStore::new(before.clone());
    let cmd = Cmd::InsertSibling {
        anchor: id(2),
        position: SiblingPosition::After,
        new_node: spec(8),
        side: Some(Right),
    };
    let (plan, outcome) = apply_mindmap_command_with_plan(
        &mut store,
        &MindmapPolicy::default(),
        &LayoutGeometry::default(),
        &mut LayoutScratch::default(),
        &cmd,
        |_| Node::new("topic", CanvasPoint::default(), ()),
    )
    .unwrap();
    assert!(matches!(outcome, ApplyOutcome::Applied(_)));
    assert_eq!(plan.edit_target, Some(id(8)));
    assert_eq!(plan.next_selection, Some(vec![id(8)]));
    assert_eq!(targets(&store, 6).unwrap(), [id(2), id(8), id(4)]);
    assert_eq!(store.node(id(2)).unwrap().branch_side, Right);
    let mut replay = GraphStore::new(before.clone());
    replay
        .transaction(|tx| {
            for p in &plan.create_nodes {
                let mut node = Node::new("topic", p.pos, ()).with_id(p.spec.id);
                node.sizing = p.spec.sizing;
                node.branch_parent = p.branch_parent;
                node.branch_side = p.branch_side;
                node.branch_side_locked = p.branch_side_locked;
                node.sibling_order = p.sibling_order;
                tx.add_node_with_ports(node, [])?;
            }
            tx.apply_changes(&plan.changes)?;
            Ok(())
        })
        .unwrap();
    assert_eq!(store.graph(), replay.graph());
    undo(&mut replay, &before);
    undo(&mut store, &before);
}

#[test]
fn external_sibling_opens_a_slot_and_enrolls_in_one_undo() {
    let before = ordered_range();
    let mut store = GraphStore::new(before.clone());
    let mut view = CanvasView::default();
    view.sync_graph(&store);
    let mut drop = request(&[], sibling(1, 2, 3, Some(Right)));
    drop.external_payload_id = Some("excerpt".into());
    let mut policy = MindmapPolicy::default();
    policy.default_card_size = CanvasSize::new(100., 80.);
    let ghost = plan_ghost_slot(
        &store,
        &view,
        &policy,
        &drop.preview,
        &[],
        &mut LayoutScratch::default(),
    )
    .unwrap();
    assert!((ghost[&id(3)].y - ghost[&id(2)].y).abs() > 200.);
    let outcome = handle_mindmap_drop(
        &mut store,
        &policy,
        &LayoutGeometry::default(),
        &mut LayoutScratch::default(),
        drop,
        |_, _| unreachable!(),
        |_| Some(card(8, 0, Auto)),
    );
    assert!(matches!(outcome, DropCommitOutcome::Committed { .. }));
    assert_eq!(targets(&store, 6).unwrap(), [id(2), id(8), id(3)]);
    for (node, point) in ghost {
        assert_eq!(store.node(node).unwrap().pos, point);
    }
    store.graph().validate().unwrap();
    undo(&mut store, &before);
    assert!(!store.can_undo());
}

#[test]
fn rebalance_keeps_interleaved_ranges_contiguous() {
    let mut before = summarized();
    for (node, wing) in [(2, Left), (3, Right), (4, Left)] {
        before.nodes.get_mut(&id(node)).unwrap().branch_side = wing;
    }
    let mut store = GraphStore::new(before.clone());
    for command in [
        Cmd::TidyAllForest {
            clear_manual_offsets: false,
            rebalance_wings: true,
        },
        Cmd::TidySubtree {
            root: id(1),
            clear_manual_offsets: true,
            rebalance_wings: true,
        },
    ] {
        check(&mut store, command);
        assert_eq!(targets(&store, 6).unwrap(), [id(2), id(4)]);
        let wing = |i| store.node(id(i)).unwrap().branch_side;
        assert_eq!(wing(2), wing(4));
        assert_ne!(wing(2), wing(3));
        store.graph().validate().unwrap();
        undo(&mut store, &before);
    }
}

#[test]
fn summary_blank_drag_preserves_offset_or_detaches_with_its_children() {
    let mut store = GraphStore::new(summarized());
    apply(&mut store, &tidy());
    let before = store.graph().clone();
    let mut drop = request(
        &[6],
        DropIntent::Canvas {
            pos: CanvasPoint::default(),
        },
    );
    drop.drag_delta = CanvasPoint::new(60., -24.);
    let target = pos(&store, 6) + drop.drag_delta;
    check(&mut store, Cmd::Drop(drop.clone()));
    assert_eq!(store.node(id(6)).unwrap().branch_offset, drop.drag_delta);
    assert_eq!(pos(&store, 6), target);
    assert!(targets(&store, 6).is_some());
    undo(&mut store, &before);
    let mut policy = MindmapPolicy::default();
    policy.blank_drag = BlankDragBehavior::DetachToRoot;
    let (plan, _) = apply_mindmap_command_with_plan(
        &mut store,
        &policy,
        &LayoutGeometry::default(),
        &mut LayoutScratch::default(),
        &Cmd::Drop(drop),
        |_| unreachable!(),
    )
    .unwrap();
    assert!(plan.changes.contains(&GraphChange::SetBranchSummary {
        node: id(6),
        summary: None
    }));
    assert_eq!(targets(&store, 6), None);
    assert_eq!(pos(&store, 6), target);
    assert_eq!(store.node(id(7)).unwrap().branch_parent, Some(id(6)));
    undo(&mut store, &before);
}

#[test]
fn automatic_wing_constraints_are_read_once_for_a_wide_range() {
    let mut before = graph((1..=501).map(|i| card(i, u64::from(i != 1), Auto)));
    before.nodes.get_mut(&id(501)).unwrap().branch_side = Left;
    before.add_node(
        card(502, 0, Auto).with_branch_summary(BranchSummary::new(id(1), (2..=501).map(id))),
    );
    let store = GraphStore::new(before);
    for indexed in [true, false] {
        let mut meter = Meter::new(&store);
        if !indexed {
            meter.scans = Some(Cell::new(0));
        }
        let plan = plan_mindmap_command(
            &meter,
            &MindmapPolicy::default(),
            &LayoutGeometry::default(),
            &mut LayoutScratch::default(),
            &Cmd::MoveSibling {
                node: id(2),
                direction: SiblingDirection::Next,
            },
        )
        .unwrap();
        assert!(plan.changes.iter().any(
            |change| matches!(change, GraphChange::ReorderSiblings { ordered_nodes, .. }
            if ordered_nodes[..2] == [id(3), id(2)])
        ));
        assert!(meter.node_reads.get() < 500 * 50);
        if let Some(scans) = meter.scans {
            assert!(scans.get() <= 2);
        }
    }
}
