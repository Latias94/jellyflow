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
    let before = summarized();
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
fn radial_summary_shares_its_targets_ring() {
    let mut store = GraphStore::new(summarized());
    let policy = MindmapPolicy::default()
        .with_layout_strategy(MindmapLayoutStrategy::Radial(Default::default()));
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
    assert!((distance(6) - distance(2)).abs() < 0.001);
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
