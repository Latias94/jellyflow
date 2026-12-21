use super::*;

#[test]
fn z_index_batch_is_atomic_undoable_and_resorts_the_synced_view() {
    let mut graph: Graph = Graph::new();
    let first = graph.add_node(card(1, 100.0, 100.0));
    let second = graph.add_node(card(2, 100.0, 100.0));
    let original = graph.clone();
    let mut store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    assert_eq!(
        view.pick_node(&store, ViewPoint::new(120.0, 120.0)),
        Some(second)
    );
    let ApplyOutcome::Applied(receipt) = store.apply_change_batch(&ChangeBatch::new(vec![
        GraphChange::SetNodesZIndex(vec![(first, 3), (second, 2), (first, 4)]),
    ])) else {
        panic!("z-index batch was not applied")
    };
    assert!(receipt.delta.geometry_changed);
    assert!(!receipt.delta.hierarchy_changed);
    assert_eq!(receipt.delta.dirty_nodes, vec![first, second]);
    assert_eq!(receipt.revisions.topology, 0);
    assert_eq!(receipt.revisions.geometry, 1);
    assert_eq!(receipt.revisions.content, 0);
    view.sync_delta(&store, &receipt.delta);
    assert_eq!(view.draw_order(), &[second, first]);
    assert_eq!(
        view.pick_node(&store, ViewPoint::new(120.0, 120.0)),
        Some(first)
    );
    let edited = store.graph().clone();
    assert!(store.undo());
    assert_eq!(store.graph(), &original);
    view.sync_graph(&store);
    assert_eq!(view.draw_order(), &[first, second]);
    assert!(store.redo());
    assert_eq!(store.graph(), &edited);
    assert!(
        store
            .set_nodes_z_index([(first, -3), (second, -2)])
            .unwrap()
    );
    view.sync_graph(&store);
    assert_eq!(view.draw_order(), &[first, second]);
    assert!(!store.set_nodes_z_index([(first, -3)]).unwrap());
    let before = store.graph().clone();
    let revisions = store.revisions();
    assert!(
        store
            .set_nodes_z_index([(first, 100), (NodeId::from_u64(999), 0)])
            .is_err()
    );
    assert_eq!(store.graph(), &before);
    assert_eq!(store.revisions(), revisions);
    let failure: Result<(), StoreError> = store.transaction(|tx| {
        tx.set_nodes_z_index([(first, i32::MAX)])?;
        Err(StoreError::InvalidGeometry)
    });
    assert!(failure.is_err());
    assert_eq!(store.graph(), &before);
    assert_eq!(store.revisions(), revisions);
}

#[test]
fn z_order_helpers_preserve_relative_order_and_rebase_without_integer_overflow() {
    for extreme in [false, true] {
        let mut graph: Graph = Graph::new();
        let first =
            graph.add_node(card(1, 0.0, 0.0).with_z_index(if extreme { i32::MIN } else { -1 }));
        let second = graph.add_node(card(2, 0.0, 0.0));
        let third =
            graph.add_node(card(3, 0.0, 0.0).with_z_index(if extreme { i32::MAX } else { 1 }));
        let mut store = GraphStore::new(graph.clone());
        let changes =
            bring_nodes_to_front_changes(&store, [second, first, second, NodeId::from_u64(999)]);
        store.apply_changes(&changes).unwrap();
        let mut view = CanvasView::new();
        view.sync_graph(&store);
        assert_eq!(view.draw_order(), &[third, first, second]);
        assert!(bring_nodes_to_front_changes(&store, [first, second]).is_empty());
        assert!(store.undo());
        assert_eq!(store.graph(), &graph);
        let changes = send_nodes_to_back_changes(&store, [third, second]);
        store.apply_changes(&changes).unwrap();
        view.sync_graph(&store);
        assert_eq!(view.draw_order(), &[second, third, first]);
        assert!(send_nodes_to_back_changes(&store, [third, second]).is_empty());
        assert!(store.undo());
        assert_eq!(store.graph(), &graph);
        assert!(bring_nodes_to_front_changes(&store, std::iter::empty::<NodeId>()).is_empty());
    }
}

#[test]
fn container_fold_document_command_undo_redo_restores_visibility() {
    let mut graph: Graph = Graph::new();
    let container = graph.add_node(card(1, 0.0, 0.0).with_is_container(true));
    let child = graph.add_node(card(2, 10.0, 10.0).with_container(container));
    let mut store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    store
        .apply_changes(&[GraphChange::SetContainerCollapsed {
            node: container,
            collapsed: true,
        }])
        .unwrap();
    view.sync_graph(&store);
    assert!(view.is_container_collapsed(container));
    assert!(!view.is_node_effectively_visible(child));
    assert!(store.undo());
    view.sync_graph(&store);
    assert!(!view.is_container_collapsed(container));
    assert!(view.is_node_effectively_visible(child));
    assert!(store.redo());
    view.sync_graph(&store);
    assert!(view.is_container_collapsed(container));
    view.set_view_container_collapsed(&store, container, Some(false));
    assert!(view.is_node_effectively_visible(child));
    store.undo();
    view.sync_graph(&store);
    assert!(view.is_node_effectively_visible(child));
}

#[test]
fn implicit_summary_pruning_waits_for_outer_commit_and_preserves_net_noop_and_redo() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(card(1, 0.0, 0.0));
    let target = graph.add_node(card(2, 100.0, 0.0).with_branch_parent(root, 0));
    let other = graph.add_node(card(3, 100.0, 100.0).with_branch_parent(root, 10));
    let owner = graph.add_node(
        card(4, 300.0, 100.0).with_branch_summary(BranchSummary::new(root, [target, other])),
    );
    let destination = graph.add_node(card(5, 500.0, 0.0));
    let original = graph.clone();
    let mut store = GraphStore::new(graph);
    store
        .move_nodes([(destination, point(600.0, 0.0))])
        .unwrap();
    let redone = store.graph().clone();
    store.undo();
    let revisions = store.revisions();
    store
        .transaction(|tx| {
            tx.apply_changes(&[GraphChange::ReparentBranch {
                node: target,
                parent: Some(destination),
                sibling_order: 0,
                side: None,
            }])?;
            assert_eq!(
                tx.graph().nodes[&owner].branch_summary,
                Some(BranchSummary::new(root, [target, other]))
            );
            tx.apply_changes(&[GraphChange::ReparentBranch {
                node: target,
                parent: Some(root),
                sibling_order: 0,
                side: None,
            }])?;
            Ok(())
        })
        .unwrap();
    assert_eq!(store.graph(), &original);
    assert_eq!(store.revisions(), revisions);
    assert!(!store.can_undo());
    assert!(store.redo());
    assert_eq!(store.graph(), &redone);
    store
        .transaction(|tx| {
            tx.apply_changes(&[GraphChange::ReparentBranch {
                node: target,
                parent: Some(destination),
                sibling_order: 0,
                side: None,
            }])?;
            Ok(())
        })
        .unwrap();
    assert_eq!(
        store.graph().nodes[&owner].branch_summary,
        Some(BranchSummary::new(root, [other]))
    );
    assert!(store.undo());
    assert_eq!(store.graph(), &redone);
}
