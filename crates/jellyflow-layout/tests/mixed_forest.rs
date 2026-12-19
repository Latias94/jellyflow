use jellyflow::{
    BranchLayoutMode as Mode, BranchSide, CanvasPoint, CanvasSize, Edge, Graph, Node, NodeId,
};
use jellyflow_layout::{
    BilateralBalancePolicy as Balance, LayoutAlgorithm, LayoutBudget, LayoutConstraints,
    LayoutError, LayoutNodePosition, LayoutRequest, LayoutResult, LayoutScope, LayoutScratch,
    TreeForestPolicy, TreeMode, TreeOptions, layout, layout_with_scratch,
};

fn card(id: u64) -> Node {
    Node::new(
        "card",
        CanvasPoint::new(id as f32 * 217.25, id as f32 * -94.125),
        (),
    )
    .with_id(NodeId::from_u64(id))
    .with_fixed_size(CanvasSize::new(101.0, 80.0))
    .with_origin((0.25, 0.7))
}

fn placed(result: &LayoutResult, id: NodeId) -> &LayoutNodePosition {
    result.nodes.iter().find(|n| n.node == id).unwrap()
}

fn preserve(mode: TreeMode) -> LayoutRequest {
    LayoutRequest::new(LayoutAlgorithm::Tree(
        TreeOptions::new(mode).with_forest_policy(TreeForestPolicy::PreserveRootPositions),
    ))
}

#[test]
fn unrelated_tree_is_stationary_even_with_a_descendant_anchor() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(1));
    let child = graph.add_node(card(2).with_branch_parent(a, 0));
    let b = graph.add_node(card(3));
    let other = graph.add_node(card(4).with_branch_parent(b, 0));
    let edge = graph.add_edge(Edge::between_nodes(a, child));
    graph.add_edge(Edge::between_nodes(b, other));
    for mode in [
        TreeMode::Bilateral,
        TreeMode::TopDown,
        TreeMode::IndentOutline,
    ] {
        let req = preserve(mode);
        let before = layout(&graph, &req).unwrap();
        let mut edited = graph.clone();
        edited.add_node(
            card(5)
                .with_branch_parent(a, 1)
                .with_fixed_size(CanvasSize::new(500.0, 300.0)),
        );
        let after = layout(&edited, &req).unwrap();
        let anchored = layout(
            &edited,
            &req.with_constraints(LayoutConstraints::default().with_anchor_node(child)),
        )
        .unwrap();
        assert_eq!(placed(&after, a).pos, graph.nodes[&a].pos);
        assert_eq!(placed(&anchored, child).pos, graph.nodes[&child].pos);
        assert_ne!(placed(&anchored, a).pos, graph.nodes[&a].pos);
        for result in [&after, &anchored] {
            assert_eq!(placed(result, b).pos, graph.nodes[&b].pos);
            for id in [b, other] {
                assert_eq!(placed(&before, id), placed(result, id));
            }
            for route in &result.edge_routes {
                let (from, to) = if route.edge == edge {
                    (a, child)
                } else {
                    (b, other)
                };
                for (point, id) in route.points.iter().zip([from, to]) {
                    let center = placed(result, id).center;
                    assert!(
                        (point.x - center.x).abs() < 0.001 && (point.y - center.y).abs() < 0.001
                    );
                }
            }
        }
    }
}

#[test]
fn preserved_root_does_not_round_trip_its_position_through_the_center() {
    let mut graph: Graph = Graph::new();
    let mut node = card(1);
    node.pos = CanvasPoint::new(1.0e-18, -1.0e-20);
    let root = graph.add_node(node);
    graph.add_node(card(2).with_branch_parent(root, 0));
    let result = layout(&graph, &preserve(TreeMode::Right)).unwrap();
    assert_eq!(placed(&result, root).pos, graph.nodes[&root].pos);
}

#[test]
fn only_component_roots_can_be_pinned_and_anchors_are_local() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(card(1));
    let branch = graph.add_node(
        card(2)
            .with_branch_parent(root, 0)
            .with_branch_layout(Mode::TopDown),
    );
    let leaf = graph.add_node(card(3).with_branch_parent(branch, 0));
    let other = graph.add_node(card(4));
    let pin = LayoutConstraints::default().with_pinned_nodes([root]);
    for constraints in [
        pin.clone(),
        pin.clone().with_anchor_node(root),
        pin.clone().with_anchor_node(other),
    ] {
        let result = layout(
            &graph,
            &LayoutRequest::default().with_constraints(constraints),
        )
        .unwrap();
        assert_eq!(placed(&result, root).pos, graph.nodes[&root].pos);
        assert!(placed(&result, branch).center.x > placed(&result, root).center.x);
    }
    for req in [LayoutRequest::default(), preserve(TreeMode::Bilateral)] {
        assert_eq!(
            layout(
                &graph,
                &req.with_constraints(pin.clone().with_anchor_node(leaf))
            ),
            Err(LayoutError::InvalidOptions(
                "cannot pin a tree root and anchor a distinct descendant in the same component"
            ))
        );
    }
    let request = LayoutRequest::default()
        .with_constraints(LayoutConstraints::default().with_pinned_nodes([branch]));
    assert_eq!(
        layout(&graph, &request),
        Err(LayoutError::UnsupportedPin(branch))
    );
    let scoped = layout(
        &graph,
        &request.with_scope(LayoutScope::Branches(vec![branch])),
    )
    .unwrap();
    assert_eq!(placed(&scoped, branch).pos, graph.nodes[&branch].pos);
    assert!(placed(&scoped, leaf).center.y > placed(&scoped, branch).center.y);
}

#[test]
fn balance_respects_locks_and_reports_concrete_first_level_sides() {
    use BranchSide::{Left, Right};
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(card(1));
    let locked = graph.add_node(
        card(2)
            .with_branch_parent(root, 0)
            .with_branch_side(Left)
            .with_branch_side_locked(true),
    );
    let movable = graph.add_node(card(3).with_branch_parent(root, 1).with_branch_side(Left));
    let right = graph.add_node(card(4).with_branch_parent(root, 2).with_branch_side(Right));
    let auto = graph.add_node(card(5).with_branch_parent(root, 3));
    graph.add_node(card(6).with_branch_parent(movable, 0));
    let solve = |graph: &Graph, policy| {
        let opts = TreeOptions::new(TreeMode::Bilateral).with_balance_policy(policy);
        let result = layout(graph, &LayoutRequest::new(LayoutAlgorithm::Tree(opts))).unwrap();
        assert_eq!(result.resolved_sides.len(), 4);
        [locked, movable, right, auto].map(|id| {
            let side = result.resolved_sides[&id];
            assert_eq!(
                side,
                if placed(&result, id).center.x < placed(&result, root).center.x {
                    Left
                } else {
                    Right
                }
            );
            side
        })
    };
    let before = solve(&graph, Balance::KeepExistingSide);
    graph.nodes.get_mut(&locked).unwrap().sizing =
        jellyflow::NodeSizing::fixed_size(CanvasSize::new(101.0, 240.0));
    let after = solve(&graph, Balance::KeepExistingSide);
    assert_eq!(&before[..3], &[Left, Left, Right]);
    assert_eq!(&after[..3], &before[..3]);
    assert_eq!(
        solve(&graph, Balance::RebalanceUnlocked),
        [Left, Right, Right, Right]
    );
    assert_eq!(
        solve(&graph, Balance::RebalanceAll),
        [Right, Left, Left, Left]
    );
}

#[test]
fn branch_offsets_accumulate_across_modes_and_anchor_compensation() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(card(1).with_branch_offset(CanvasPoint::new(20.0, 80.0)));
    let branch = graph.add_node(
        card(2)
            .with_branch_parent(root, 0)
            .with_branch_layout(Mode::TopDown)
            .with_branch_offset(CanvasPoint::new(12.0, 30.0)),
    );
    let child = graph.add_node(
        card(3)
            .with_branch_parent(branch, 0)
            .with_branch_offset(CanvasPoint::new(10.0, -7.0)),
    );
    let leaf = graph.add_node(card(4).with_branch_parent(child, 0));
    let other = graph.add_node(card(5).with_branch_parent(root, 1));
    graph.nodes.get_mut(&other).unwrap().branch_offset = CanvasPoint::new(f32::NAN, 100.0);
    for (anchor, compensation) in [(None, (0.0, 0.0)), (Some(child), (22.0, 23.0))] {
        let solve = |enabled| {
            let options = TreeOptions::default()
                .with_apply_branch_offsets(enabled)
                .with_forest_policy(TreeForestPolicy::PreserveRootPositions);
            let mut request = LayoutRequest::new(LayoutAlgorithm::Tree(options));
            request.constraints.anchor_node = anchor;
            layout(&graph, &request).unwrap()
        };
        let tidy = solve(false);
        let manual = solve(true);
        for (id, dx, dy) in [
            (root, 0.0, 0.0),
            (branch, 12.0, 30.0),
            (child, 22.0, 23.0),
            (leaf, 22.0, 23.0),
            (other, 0.0, 0.0),
        ] {
            let a = placed(&tidy, id).pos;
            let b = placed(&manual, id).pos;
            assert_eq!(
                (b.x - a.x, b.y - a.y),
                (dx - compensation.0, dy - compensation.1)
            );
        }
    }
}

fn assert_disjoint(result: &LayoutResult) {
    for (i, a) in result.nodes.iter().enumerate() {
        for b in &result.nodes[..i] {
            assert!(
                (a.center.x - b.center.x).abs() + 0.001 >= (a.size.width + b.size.width) * 0.5
                    || (a.center.y - b.center.y).abs() + 0.001
                        >= (a.size.height + b.size.height) * 0.5,
                "{a:?} overlaps {b:?}"
            );
        }
    }
}

#[test]
fn asymmetric_envelopes_keep_their_own_orientation_on_both_wings() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(card(1).with_branch_layout(Mode::Bilateral));
    let outline = graph.add_node(
        card(2)
            .with_branch_parent(root, 0)
            .with_branch_side(BranchSide::Left)
            .with_branch_layout(Mode::IndentOutline),
    );
    let row = graph.add_node(
        card(3)
            .with_branch_parent(outline, 0)
            .with_fixed_size(CanvasSize::new(1333.0, 50.0)),
    );
    let down = graph.add_node(
        card(4)
            .with_branch_parent(root, 1)
            .with_branch_side(BranchSide::Right)
            .with_branch_layout(Mode::TopDown),
    );
    let up = graph.add_node(
        card(5)
            .with_branch_parent(down, 0)
            .with_branch_layout(Mode::BottomUp),
    );
    let nested = graph.add_node(
        card(6)
            .with_branch_parent(up, 0)
            .with_branch_layout(Mode::Bilateral),
    );
    let west = graph.add_node(
        card(7)
            .with_branch_parent(nested, 0)
            .with_branch_side(BranchSide::Left)
            .with_fixed_size(CanvasSize::new(875.0, 350.0)),
    );
    let east = graph.add_node(
        card(8)
            .with_branch_parent(nested, 1)
            .with_branch_side(BranchSide::Right),
    );
    graph.add_node(card(9).with_branch_parent(root, 2));
    let result = layout(&graph, &LayoutRequest::default()).unwrap();
    assert_disjoint(&result);
    let center = |id| placed(&result, id).center;
    assert!(center(row).y > center(outline).y && center(row).x < center(root).x);
    assert!(center(down).x > center(root).x && center(up).y > center(down).y);
    assert!(center(nested).y < center(up).y && center(nested).y > center(down).y);
    assert!(center(west).x < center(nested).x && center(east).x > center(nested).x);
    assert_eq!(result.resolved_sides[&west], BranchSide::Left);
    assert_eq!(result.resolved_sides[&east], BranchSide::Right);
}

#[test]
fn random_mixed_subtrees_are_disjoint_with_arbitrary_origins() {
    let mut seed = 719_u64;
    let mut next = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        seed >> 32
    };
    let modes = [
        Mode::Right,
        Mode::Left,
        Mode::TopDown,
        Mode::BottomUp,
        Mode::IndentOutline,
        Mode::Bilateral,
    ];
    let mut scratch = LayoutScratch::default();
    for _ in 0..64 {
        let mut graph: Graph = Graph::new();
        graph.add_node(card(1));
        for id in 2..=100 {
            let mut node = card(id)
                .with_branch_parent(NodeId::from_u64(1 + next() % (id - 1)), next() as i64)
                .with_origin(((next() % 101) as f32 / 100.0, (next() % 101) as f32 / 100.0))
                .with_fixed_size(CanvasSize::new(
                    (40 + next() % 1100) as f32,
                    (22 + next() % 390) as f32,
                ));
            if next() % 3 != 0 {
                node.branch_layout = Some(modes[next() as usize % modes.len()]);
            }
            graph.add_node(node);
        }
        for mode in [
            TreeMode::Right,
            TreeMode::TopDown,
            TreeMode::Bilateral,
            TreeMode::IndentOutline,
        ] {
            let result = layout_with_scratch(&graph, &preserve(mode), &mut scratch).unwrap();
            assert_eq!(result.nodes.len(), 100);
            assert_disjoint(&result);
        }
    }
}

#[test]
fn alternating_modes_on_a_deep_chain_share_one_linear_budget() {
    let mut graph: Graph = Graph::new();
    let mut parent = graph.add_node(card(1));
    for i in 2..=5000 {
        parent = graph.add_node(card(i).with_branch_parent(parent, 0).with_branch_layout(
            if i % 2 == 0 {
                Mode::TopDown
            } else {
                Mode::Right
            },
        ));
    }
    let request = LayoutRequest::default()
        .with_edge_routes(false)
        .with_budget(LayoutBudget::steps(5000 * 16));
    let result = layout(&graph, &request).unwrap();
    assert_eq!(result.nodes.len(), 5000);
    assert!(placed(&result, parent).center.x > 400_000.0);
    assert!(placed(&result, parent).center.y > 390_000.0);
}

#[cfg(feature = "shoal")]
#[test]
fn shoal_projects_missing_branch_links_without_fabricating_routes() {
    use jellyflow::EdgeKind;
    use jellyflow_layout::ShoalOptions;
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(card(1));
    let mid = graph.add_node(card(2).with_branch_parent(root, 0));
    let leaf = graph.add_node(card(3).with_branch_parent(mid, 0));
    let reference = graph.add_edge(Edge::between_nodes(root, leaf).with_kind(EdgeKind::Reference));
    let req = LayoutRequest::new(LayoutAlgorithm::Shoal(
        ShoalOptions::default().with_include_branch_hierarchy(true),
    ));
    let result = layout(&graph, &req).unwrap();
    assert!(placed(&result, root).center.x < placed(&result, mid).center.x);
    assert!(placed(&result, mid).center.x < placed(&result, leaf).center.x);
    assert_eq!(result.edge_routes.len(), 1);
    assert_eq!(result.edge_routes[0].edge, reference);
    let quiet = layout(&graph, &req.clone().with_edge_routes(false)).unwrap();
    assert_eq!(quiet.nodes, result.nodes);
    assert!(quiet.edge_routes.is_empty());
    graph.add_edge(Edge::between_nodes(root, mid).with_kind(EdgeKind::Structural));
    graph.add_edge(Edge::between_nodes(mid, leaf));
    assert_eq!(
        layout(&graph, &req),
        layout(&graph, &LayoutRequest::shoal())
    );
}
