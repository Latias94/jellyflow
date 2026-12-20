use jellyflow::{BranchSide, BranchSummary, CanvasPoint, CanvasSize, Graph, Node, NodeId};
use jellyflow_layout::{
    BilateralBalancePolicy, LayoutAlgorithm, LayoutError, LayoutRequest, LayoutScope, TreeMode,
    TreeOptions, layout,
};

fn card(id: u64) -> Node {
    Node::new("card", CanvasPoint::default(), ())
        .with_id(NodeId::from_u64(id))
        .with_fixed_size(CanvasSize::new(80., 40.))
}

fn fixture() -> (Graph, [NodeId; 4]) {
    let mut graph = Graph::new();
    let root = graph.add_node(card(1));
    let first = graph.add_node(card(2).with_branch_parent(root, 1));
    let middle = graph.add_node(card(3).with_branch_parent(root, 2));
    let last = graph.add_node(card(4).with_branch_parent(root, 3));
    (graph, [root, first, middle, last])
}

#[test]
fn tall_subtrees_reserve_their_entire_span_in_all_directions() {
    let (mut graph, [root, _, middle, _]) = fixture();
    let owner = graph.add_node(card(5).with_branch_summary(BranchSummary::new(root, [middle])));
    for id in 6..11 {
        graph.add_node(card(id).with_branch_parent(owner, id as i64));
    }
    for mode in [
        TreeMode::Left,
        TreeMode::Right,
        TreeMode::TopDown,
        TreeMode::BottomUp,
        TreeMode::Bilateral,
    ] {
        let request = LayoutRequest::tree(mode).with_scope(LayoutScope::Branches(vec![owner]));
        let result = layout(&graph, &request).unwrap();
        assert_eq!(result.nodes.len(), 10);
        for (index, first) in result.nodes.iter().enumerate() {
            for second in &result.nodes[index + 1..] {
                assert!(
                    (first.center.x - second.center.x).abs() >= 80.
                        || (first.center.y - second.center.y).abs() >= 40.,
                    "{mode:?} {first:?} {second:?}"
                );
            }
        }
    }
}

#[test]
fn intersecting_ranges_stack_outward_and_move_together() {
    let (mut graph, [root, first, middle, last]) = fixture();
    let inner =
        graph.add_node(card(5).with_branch_summary(BranchSummary::new(root, [first, middle])));
    let outer = graph
        .add_node(card(6).with_branch_summary(BranchSummary::new(root, [first, middle, last])));
    let overlap =
        graph.add_node(card(7).with_branch_summary(BranchSummary::new(root, [middle, last])));
    let leaf = graph.add_node(card(8).with_branch_parent(inner, 1));
    for policy in [
        BilateralBalancePolicy::RebalanceAll,
        BilateralBalancePolicy::RebalanceUnlocked,
    ] {
        let options = TreeOptions::new(TreeMode::Bilateral)
            .with_summary_gap(52.)
            .with_balance_policy(policy);
        let request = LayoutRequest::new(LayoutAlgorithm::Tree(options));
        let result = layout(&graph, &request).unwrap();
        let distance = |id| {
            let x = |node| {
                result
                    .nodes
                    .iter()
                    .find(|entry| entry.node == node)
                    .unwrap()
                    .center
                    .x
            };
            (x(id) - x(root)).abs()
        };
        assert!(distance(outer) >= distance(leaf) + 132.);
        assert!(distance(overlap) >= distance(outer) + 132.);
        assert_eq!(result.resolved_sides[&first], result.resolved_sides[&last]);
        let mut conflict = graph.clone();
        for (id, wing) in [(first, BranchSide::Left), (last, BranchSide::Right)] {
            let node = conflict.nodes.get_mut(&id).unwrap();
            node.branch_side = wing;
            node.branch_side_locked = true;
        }
        assert!(matches!(
            layout(&conflict, &request),
            Err(LayoutError::InvalidOptions(_))
        ));
    }
    for gap in [-1., f32::NAN, f32::INFINITY] {
        let request = LayoutRequest::new(LayoutAlgorithm::Tree(
            TreeOptions::default().with_summary_gap(gap),
        ));
        assert!(matches!(
            layout(&graph, &request),
            Err(LayoutError::InvalidOptions(_))
        ));
    }
}

#[test]
fn summary_owner_cannot_also_be_an_ordinary_child() {
    let (mut graph, [p, a, _, _]) = fixture();
    let q = graph.add_node(card(5));
    let owner = graph.add_node(card(6).with_branch_summary(BranchSummary::new(p, [a])));
    for parent in [q, p] {
        graph.nodes.get_mut(&owner).unwrap().branch_parent = Some(parent);
        assert!(matches!(
            layout(&graph, &LayoutRequest::tree(TreeMode::Right)),
            Err(LayoutError::InvalidOptions(_))
        ));
    }
}

#[test]
fn unlocked_owner_with_only_omitted_targets_can_change_wings() {
    let (mut graph, [p, a, x, b]) = fixture();
    for id in [a, x, b] {
        graph.nodes.get_mut(&id).unwrap().branch_side = if id == x {
            BranchSide::Left
        } else {
            BranchSide::Right
        };
    }
    let owner = graph.add_node(card(5).with_branch_summary(BranchSummary::new(p, [a, b])));
    graph.nodes.get_mut(&owner).unwrap().branch_side = BranchSide::Left;
    graph.validate().unwrap();
    let request = LayoutRequest::new(LayoutAlgorithm::Tree(
        TreeOptions::new(TreeMode::Bilateral)
            .with_balance_policy(BilateralBalancePolicy::KeepExistingSide),
    ))
    .with_scope(LayoutScope::nodes([p, x, owner]));
    let result = layout(&graph, &request).unwrap();
    assert_eq!(result.resolved_sides[&x], BranchSide::Left);
    assert_eq!(result.resolved_sides[&owner], BranchSide::Right);
    graph.nodes.get_mut(&owner).unwrap().branch_side_locked = true;
    assert!(layout(&graph, &request).is_err());
}

#[test]
fn scoped_rebalance_preserves_the_gap_between_two_omitted_targets() {
    let (mut graph, [p, a, x, b]) = fixture();
    for id in [a, x, b] {
        graph.nodes.get_mut(&id).unwrap().branch_side = if id == x {
            BranchSide::Left
        } else {
            BranchSide::Right
        };
    }
    graph.add_node(card(5).with_branch_summary(BranchSummary::new(p, [a, b])));
    graph.validate().unwrap();
    let store = jellyflow::GraphStore::new(graph);
    let request = LayoutRequest::new(LayoutAlgorithm::Tree(
        TreeOptions::new(TreeMode::Bilateral)
            .with_balance_policy(BilateralBalancePolicy::RebalanceAll),
    ))
    .with_scope(LayoutScope::nodes([p, x]));
    for source in [store.graph() as &dyn jellyflow::GraphSource, &store] {
        let result = layout(source, &request).unwrap();
        assert_eq!(result.resolved_sides[&x], BranchSide::Left);
    }
}

#[test]
fn repeated_summary_ranges_fit_a_linear_constraint_and_outline_budget() {
    use jellyflow_layout::LayoutBudget;
    for n in [128, 1024] {
        let (mut graph, [p, a, x, b]) = fixture();
        for id in [a, b] {
            graph.nodes.get_mut(&id).unwrap().branch_side = BranchSide::Right;
        }
        graph.nodes.get_mut(&x).unwrap().branch_side = BranchSide::Left;
        for i in 0..n {
            graph.add_node(
                card(10 + i)
                    .with_branch_parent(p, 2)
                    .with_branch_side(BranchSide::Left),
            );
            graph.add_node(card(10 + n + i).with_branch_summary(BranchSummary::new(p, [a, b])));
        }
        for mode in [TreeMode::Bilateral, TreeMode::IndentOutline] {
            let request = LayoutRequest::tree(mode)
                .with_edge_routes(false)
                .with_budget(LayoutBudget::steps(96 * n));
            let result = layout(&graph, &request).unwrap();
            assert_eq!(result.nodes.len(), (2 * n + 4) as usize);
            if mode == TreeMode::Bilateral {
                assert_ne!(result.resolved_sides[&x], result.resolved_sides[&a]);
            }
        }
    }
}
