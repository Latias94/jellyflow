use jellyflow::*;

fn card(id: u64) -> Node {
    Node::new("card", CanvasPoint::default(), ())
        .with_id(NodeId::from_u64(id))
        .with_fixed_size(CanvasSize::new(80., 40.))
}

fn fixture() -> (Graph, [NodeId; 4]) {
    let mut graph = Graph::new();
    let root = graph.add_node(card(1));
    let a = graph.add_node(card(2).with_branch_parent(root, 0));
    let c = graph.add_node(card(3).with_branch_parent(root, 20));
    let owner = graph.add_node(card(4).with_branch_summary(BranchSummary::new(root, [a, c])));
    (graph, [root, a, c, owner])
}

#[test]
fn explicit_range_after_detach_validates_even_for_a_previous_member() {
    for original in [vec![3], vec![2, 3], vec![2]] {
        let (mut graph, [root, a, c, owner]) = fixture();
        let dest = graph.add_node(card(5));
        graph.nodes.get_mut(&owner).unwrap().branch_summary = Some(BranchSummary::new(
            root,
            original.into_iter().map(NodeId::from_u64),
        ));
        let mut store = GraphStore::new(graph.clone());
        store.reparent_branch(a, Some(dest), 0, None).unwrap();
        let moved = store.graph().clone();
        assert!(store.undo());
        let revisions = store.revisions();
        let result = store.transaction(|tx| {
            tx.reparent_branch(a, Some(dest), 0, None)?;
            tx.set_branch_summary(owner, Some(BranchSummary::new(root, [a])))?;
            Ok(())
        });
        assert_eq!(result, Err(StoreError::InvalidSummary(owner)));
        assert_eq!(store.revisions(), revisions);
        assert_eq!(store.graph(), &graph);
        assert!(store.redo());
        assert_eq!(store.graph(), &moved);
        assert!(store.undo());
        store
            .transaction(|tx| {
                tx.reparent_branch(a, Some(dest), 0, None)?;
                tx.set_branch_summary(owner, Some(BranchSummary::new(root, [c])))?;
                Ok(())
            })
            .unwrap();
        let edited = store.graph().clone();
        assert_eq!(
            edited.nodes[&owner].branch_summary,
            Some(BranchSummary::new(root, [c]))
        );
        assert!(store.undo());
        assert_eq!(store.graph(), &graph);
        assert!(store.redo());
        assert_eq!(store.graph(), &edited);
    }
}

#[test]
fn rejected_inner_batch_restores_pending_detachments() {
    let (mut graph, [root, a, c, owner]) = fixture();
    let dest = graph.add_node(card(5));
    let mut store = GraphStore::new(graph.clone());
    store
        .transaction(|tx| {
            tx.reparent_branch(a, Some(dest), 0, None)?;
            let rejected = tx.apply_changes(&[
                GraphChange::SetBranchSummary {
                    node: owner,
                    summary: Some(BranchSummary::new(root, [a])),
                },
                GraphChange::ReparentBranch {
                    node: c,
                    parent: Some(c),
                    sibling_order: 1,
                    side: None,
                },
            ]);
            assert!(rejected.is_err());
            Ok(())
        })
        .unwrap();
    assert_eq!(
        store.graph().nodes[&owner].branch_summary,
        Some(BranchSummary::new(root, [c]))
    );
    assert!(store.undo());
    assert_eq!(store.graph(), &graph);
}

#[test]
fn moving_the_last_member_frees_the_owner_in_the_same_transaction() {
    let (mut graph, [_, a, c, owner]) = fixture();
    let dest = graph.add_node(card(5));
    let mut store = GraphStore::new(graph.clone());
    store
        .transaction(|tx| {
            tx.reparent_branch(a, Some(dest), 0, None)?;
            tx.reparent_branch(c, Some(dest), 1, None)?;
            tx.reparent_branch(owner, Some(dest), 2, None)?;
            Ok(())
        })
        .unwrap();
    let moved = store.graph().clone();
    assert_eq!(moved.nodes[&owner].branch_parent, Some(dest));
    assert!(moved.nodes[&owner].branch_summary.is_none());
    moved.validate().unwrap();
    assert!(store.undo());
    assert_eq!(store.graph(), &graph);
    assert!(!store.can_undo());
    assert!(store.redo());
    assert_eq!(store.graph(), &moved);
}

#[test]
fn auto_range_excludes_concrete_gaps() {
    let (mut graph, [root, _, _, owner]) = fixture();
    graph.add_node(
        card(5)
            .with_branch_parent(root, 10)
            .with_branch_side(BranchSide::Right),
    );
    assert!(
        !graph.nodes[&owner]
            .branch_summary
            .as_ref()
            .unwrap()
            .valid_range(owner, &graph)
    );
    assert!(graph.validate().is_err());
}

#[test]
fn range_checks_only_observe_the_final_order_and_wings() {
    let (mut graph, [root, a, c, owner]) = fixture();
    let outside = graph.add_node(card(5).with_branch_parent(root, 30));
    let mut store = GraphStore::new(graph.clone());
    store
        .transaction(|tx| {
            tx.reparent_branch(a, Some(root), 40, Some(BranchSide::Right))?;
            assert_eq!(
                tx.graph().nodes[&owner]
                    .branch_summary
                    .as_ref()
                    .unwrap()
                    .targets,
                [a, c]
            );
            tx.reorder_siblings(Some(root), vec![c, a, outside])?;
            tx.reparent_branch(c, Some(root), 0, Some(BranchSide::Right))?;
            Ok(())
        })
        .unwrap();
    store
        .transaction(|tx| {
            for (id, order) in [(a, 10), (c, 0)] {
                tx.reparent_branch(id, Some(root), order, Some(BranchSide::Left))?;
            }
            Ok(())
        })
        .unwrap();
    assert_eq!(
        store.graph().nodes[&owner].branch_summary,
        graph.nodes[&owner].branch_summary
    );
    store
        .transaction(|tx| {
            let b = tx.add_node_with_ports(card(6).with_branch_parent(root, 5), [])?;
            tx.set_branch_summary(owner, Some(BranchSummary::new(root, [c, b, a])))?;
            Ok(())
        })
        .unwrap();
    store.graph().validate().unwrap();
    for _ in 0..3 {
        assert!(store.undo());
    }
    assert_eq!(store.graph(), &graph);
    let before = store.revisions();
    let error = store.transaction(|tx| {
        tx.set_branch_summary(owner, Some(BranchSummary::new(root, [a, outside])))?;
        Ok(())
    });
    assert_eq!(error, Err(StoreError::InvalidSummary(owner)));
    assert_eq!(store.graph(), &graph);
    assert_eq!(store.revisions(), before);
    assert!(store.can_redo());
}

#[test]
fn promoted_gaps_are_repaired_after_reordering_in_either_direction() {
    let (mut graph, [root, a, c, owner]) = fixture();
    let parent = graph.add_node(card(5).with_branch_parent(root, 30));
    let child = graph.add_node(card(6).with_branch_parent(parent, 10));
    let mut raw = graph.clone();
    raw.remove_node(parent);
    raw.validate().unwrap();
    assert!(raw.nodes[&owner].branch_summary.is_none());
    for delete_first in [false, true] {
        let mut store = GraphStore::new(graph.clone());
        store
            .transaction(|tx| {
                if delete_first {
                    tx.delete([parent], []);
                }
                tx.reorder_siblings(Some(root), vec![a, c, child])?;
                if !delete_first {
                    tx.delete([parent], []);
                }
                Ok(())
            })
            .unwrap();
        store.graph().validate().unwrap();
        assert_eq!(
            store.graph().nodes[&owner].branch_summary,
            graph.nodes[&owner].branch_summary
        );
        assert!(store.undo());
        assert_eq!(store.graph(), &graph);
    }
}

#[test]
fn merge_appends_after_source_even_at_order_overflow() {
    for order in [20, i64::MAX] {
        let (mut graph, [root, a, source, owner]) = fixture();
        graph.nodes.get_mut(&source).unwrap().sibling_order = order;
        let child = graph.add_node(card(5).with_branch_parent(source, 1));
        let mut store = GraphStore::new(graph.clone());
        store
            .transaction(|tx| tx.merge_node_topology(source, root, Default::default()))
            .unwrap();
        assert!(store.graph().nodes[&child].sibling_order > if order == 20 { 20 } else { 10 });
        assert_eq!(
            store.graph().nodes[&owner].branch_summary,
            Some(BranchSummary::new(root, [a]))
        );
        assert!(store.undo());
        assert_eq!(store.graph(), &graph);
    }
}

#[test]
fn unwinding_rewinds_indexes_data_and_history() {
    let (graph, [root, a, c, owner]) = fixture();
    let mut store = GraphStore::new(graph.clone());
    store.delete([a], []);
    assert!(store.undo());
    let revisions = store.revisions();
    let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _: Result<(), StoreError> = store.transaction(|tx| {
            tx.delete([a], []);
            tx.reparent_branch(c, None, 1, None)?;
            tx.add_node_with_ports(card(6).with_branch_parent(root, 7), [])?;
            panic!("host aborted the edit")
        });
    }));
    assert!(panic.is_err());
    assert_eq!(store.graph(), &graph);
    assert_eq!(store.revisions(), revisions);
    let mut ids = Vec::new();
    store.for_each_summary_for_target(a, &mut |id| ids.push(id));
    assert_eq!(ids, [owner]);
    assert!(!store.can_undo());
    assert!(store.redo());
    store.graph().validate().unwrap();
}

#[test]
fn disabling_history_cannot_replay_stale_summary_indexes() {
    let (graph, [root, a, c, owner]) = fixture();
    let mut store = GraphStore::new(graph);
    store.set_branch_summary(owner, None).unwrap();
    store
        .set_branch_summary(owner, Some(BranchSummary::new(root, [a])))
        .unwrap();
    assert!(store.undo());
    assert!(store.can_undo() && store.can_redo());
    let mut store = store.with_max_history(0);
    assert!(!store.can_undo() && !store.can_redo());
    store.delete([owner], []);
    assert!(!store.undo() && !store.redo());
    store.reparent_branch(c, Some(root), 1, None).unwrap();
    store.graph().validate().unwrap();
    let mut store = store.with_max_history(3);
    for order in 2..=4 {
        store.reparent_branch(c, Some(root), order, None).unwrap();
    }
    let mut store = store.with_max_history(1);
    assert!(store.undo());
    assert!(!store.undo());
    assert_eq!(store.graph().nodes[&c].sibling_order, 3);
}

#[test]
fn clone_only_port_replacement_is_undoable_and_invalidates_redo() {
    let mut graph: Graph<(), (), u32> = Graph::new();
    let node = graph.add_node(card(1));
    let id = graph.add_port(Port::with_data(node, "value", PortDirection::Out, 5));
    let mut store = GraphStore::new(graph);
    store.add_node(card(2)).unwrap();
    assert!(store.undo());
    let before = store.revisions();
    store
        .transaction(|tx| {
            let mut port = tx.remove_port(id)?;
            port.data = 9;
            tx.add_port(port)?;
            Ok(())
        })
        .unwrap();
    assert!(store.revisions().content > before.content);
    assert!(!store.can_redo());
    assert_eq!(store.graph().ports[&id].data, 9);
    assert!(store.undo());
    assert_eq!(store.graph().ports[&id].data, 5);
    assert!(store.redo());
    assert_eq!(store.graph().ports[&id].data, 9);
}

#[test]
fn paste_preserves_ties_and_validates_remapped_endpoints() {
    let (mut graph, [root, a, c, owner]) = fixture();
    graph.nodes.get_mut(&c).unwrap().sibling_order = 0;
    let next = graph.add_node(card(5).with_branch_parent(root, 0));
    let port = graph.add_port(Port::new(next, "out", PortDirection::Out));
    graph.add_edge(Edge::between_nodes(a, c));
    let mut store = GraphStore::new(graph.clone());
    let mut clip = store.copy_subgraph([root, a, c, owner, next]);
    let original = clip.edges[0].source_anchor;
    for bad in [
        EdgeAnchor::Port(port),
        EdgeAnchor::side_at(HandlePosition::Left, 2.),
    ] {
        clip.edges[0].source_anchor = bad;
        assert!(
            store
                .paste_subgraph(&mut clip, CanvasPoint::default())
                .is_err()
        );
        assert_eq!(store.graph(), &graph);
        assert!(!store.can_undo());
    }
    clip.edges[0].source_anchor = original;
    clip.nodes.reverse();
    for _ in 0..12 {
        let (ids, _) = store
            .paste_subgraph(&mut clip, CanvasPoint::default())
            .unwrap();
        assert!(ids[3] < ids[2] && ids[2] < ids[0]);
        store.graph().validate().unwrap();
        assert!(store.undo());
    }
}

#[test]
fn invalid_default_route_is_rejected_before_insertion() {
    let (graph, [_, a, c, _]) = fixture();
    let mut store = GraphStore::new(graph.clone());
    store.set_default_edge_route(Some(EdgeRoute::ForkSpine {
        spine_offset: -1.,
        border_radius: 0.,
    }));
    assert_eq!(
        store.connect_nodes(a, c, EdgeKind::Flow),
        Err(StoreError::InvalidGeometry)
    );
    assert_eq!(store.graph(), &graph);
    assert!(!store.can_undo());
}

#[test]
fn moving_one_member_out_of_a_valid_range_prunes_only_that_member() {
    use BranchSide::{Auto, Left, Right};
    for (gap_order, gap_side, order, side) in [(10, Left, 0, Left), (30, Auto, 40, Auto)] {
        let (mut graph, [root, a, c, owner]) = fixture();
        if gap_side == Left {
            graph.nodes.get_mut(&c).unwrap().branch_side = Right;
        }
        let gap = graph.add_node(
            card(5)
                .with_branch_parent(root, gap_order)
                .with_branch_side(gap_side),
        );
        graph.validate().unwrap();
        let mut store = GraphStore::new(graph.clone());
        store
            .reparent_branch(a, Some(root), order, Some(side))
            .unwrap();
        store.graph().validate().unwrap();
        assert_eq!(
            store.graph().nodes[&owner].branch_summary,
            Some(BranchSummary::new(root, [c]))
        );
        assert!(store.undo());
        assert_eq!(store.graph(), &graph);
        assert_eq!(
            store.reparent_branch(gap, Some(root), 10, Some(Auto)),
            Err(StoreError::InvalidSummary(owner))
        );
        assert_eq!(store.graph(), &graph);
    }
}

#[test]
fn panic_inside_payload_edit_leaves_the_original_record_intact() {
    let mut graph: Graph<String> = Graph::new();
    let id = graph.add_node(Node::new("card", CanvasPoint::default(), "old".to_owned()));
    let mut store = GraphStore::new(graph.clone());
    let before = store.revisions();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _: Result<(), StoreError> = store.transaction(|tx| {
            tx.update_node_data(id, |text| {
                text.clear();
                panic!("payload callback failed")
            })
        });
    }));
    assert!(result.is_err());
    assert_eq!(store.graph(), &graph);
    assert_eq!(store.revisions(), before);
    assert!(!store.can_undo());
}

#[test]
fn creating_a_summary_before_or_after_reparent_has_the_same_history() {
    let (mut graph, [_, a, c, owner]) = fixture();
    let dest = graph.add_node(card(8));
    for first in [false, true] {
        let mut store = GraphStore::new(graph.clone());
        let range = Some(BranchSummary::new(dest, [a, c]));
        store
            .transaction(|tx| {
                if first {
                    tx.set_branch_summary(owner, range.clone())?;
                }
                tx.reparent_branch(a, Some(dest), 0, None)?;
                tx.reparent_branch(c, Some(dest), 1, None)?;
                if !first {
                    tx.set_branch_summary(owner, range.clone())?;
                }
                Ok(())
            })
            .unwrap();
        assert_eq!(store.graph().nodes[&owner].branch_summary, range);
        assert!(store.undo());
        assert_eq!(store.graph(), &graph);
        assert!(store.redo());
        assert_eq!(store.graph().nodes[&owner].branch_summary, range);
        store.graph().validate().unwrap();
    }
}

#[test]
fn cut_repairs_a_range_that_loses_its_only_concrete_wing() {
    let (mut graph, [root, a, c, owner]) = fixture();
    let b = graph.add_node(
        card(5)
            .with_branch_parent(root, 10)
            .with_branch_side(BranchSide::Left),
    );
    let d = graph.add_node(
        card(6)
            .with_branch_parent(root, 30)
            .with_branch_side(BranchSide::Right),
    );
    graph.nodes.get_mut(&owner).unwrap().branch_summary = Some(BranchSummary::new(root, [a, c, d]));
    graph.validate().unwrap();
    let mut store = GraphStore::new(graph.clone());
    let cut = ChangeBatch::new(vec![GraphChange::Delete {
        nodes: vec![root, a, b, c, owner],
        edges: vec![],
    }]);
    assert!(matches!(
        store.cut_selection(&cut),
        ApplyOutcome::Applied(_)
    ));
    assert!(
        matches!(store.paste_from_clipboard(CanvasPoint::default()),PasteOutcome::Inserted{nodes,..} if nodes.len()==5)
    );
    store.graph().validate().unwrap();
    assert!(store.undo() && store.undo());
    assert_eq!(store.graph(), &graph);
}
