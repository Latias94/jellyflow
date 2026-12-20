use jellyflow::*;

fn card(id: u64) -> Node {
    Node::new("card", CanvasPoint::default(), ()).with_id(NodeId::from_u64(id))
}

fn fixture() -> (Graph, [NodeId; 4]) {
    let mut graph = Graph::new();
    let root = graph.add_node(card(1));
    let a = graph.add_node(card(2).with_branch_parent(root, 1));
    let c = graph.add_node(card(3).with_branch_parent(root, 3));
    let owner = graph.add_node(card(4).with_branch_summary(BranchSummary::new(root, [a, c])));
    (graph, [root, a, c, owner])
}

#[test]
fn wing_and_order_edits_preserve_valid_ranges_and_undo() {
    use BranchSide::*;
    for (gap_order, gap_side, new_order, new_side) in [(2, Left, 1, Left), (4, Auto, 5, Auto)] {
        let (mut graph, [root, a, c, owner]) = fixture();
        if gap_side == Left {
            graph.nodes.get_mut(&c).unwrap().branch_side = Right;
        }
        let b = graph.add_node(
            card(6)
                .with_branch_parent(root, gap_order)
                .with_branch_side(gap_side),
        );
        let mut store = GraphStore::new(graph.clone());
        store.graph().validate().unwrap();
        store
            .reparent_branch(a, Some(root), new_order, Some(new_side))
            .unwrap();
        store.graph().validate().unwrap();
        assert_eq!(
            store.node(owner).unwrap().branch_summary.unwrap().targets,
            [c]
        );
        assert!(store.undo());
        store.graph().validate().unwrap();
        assert_eq!(store.graph(), &graph);
        assert_eq!(
            store.reparent_branch(b, Some(root), 2, Some(Auto)),
            Err(StoreError::InvalidSummary(owner))
        );
        store.graph().validate().unwrap();
        assert_eq!(store.graph(), &graph);
    }
}

#[test]
fn splitting_a_summary_rolls_back_the_whole_transaction() {
    let (mut graph, [root, a, c, owner]) = fixture();
    let d = graph.add_node(card(6).with_branch_parent(root, 4));
    let mut store = GraphStore::new(graph.clone());
    let revisions = store.revisions();
    let result = store.transaction(|tx| {
        tx.reparent_branch(a, Some(root), 0, None)?;
        tx.reorder_siblings(Some(root), vec![a, d, c])
    });
    assert_eq!(result, Err(StoreError::InvalidSummary(owner)));
    assert_eq!(
        store.add_node(card(7).with_branch_parent(root, 2)),
        Err(StoreError::InvalidSummary(owner))
    );
    assert_eq!(store.graph(), &graph);
    assert_eq!(store.revisions(), revisions);
    store.graph().validate().unwrap();
    assert!(!store.undo());
}

#[test]
fn deleting_a_parent_that_promotes_a_gap_is_reversible() {
    let (mut graph, [root, _, _, owner]) = fixture();
    let parent = graph.add_node(card(6).with_branch_parent(root, 4));
    graph.add_node(card(7).with_branch_parent(parent, 2));
    let mut store = GraphStore::new(graph.clone());
    store.delete([parent], []);
    store.graph().validate().unwrap();
    assert_eq!(store.node(owner).unwrap().branch_summary, None);
    assert!(store.undo());
    store.graph().validate().unwrap();
    assert_eq!(store.graph(), &graph);
}

#[test]
fn moving_a_non_target_onto_the_summarized_wing_is_atomic() {
    let (mut graph, [root, a, c, owner]) = fixture();
    graph.nodes.get_mut(&a).unwrap().branch_side = BranchSide::Left;
    graph.nodes.get_mut(&c).unwrap().branch_side = BranchSide::Left;
    let b = graph.add_node(card(6).with_branch_parent(root, 4));
    let mut store = GraphStore::new(graph.clone());
    assert_eq!(
        store.reparent_branch(b, Some(root), 2, Some(BranchSide::Left)),
        Err(StoreError::InvalidSummary(owner))
    );
    assert_eq!(store.graph(), &graph);
    store.graph().validate().unwrap();
    assert!(!store.undo());
}
