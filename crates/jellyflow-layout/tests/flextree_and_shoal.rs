use std::collections::BTreeMap;

use jellyflow::{
    BranchSide, CanvasPoint, CanvasRect, CanvasSize, Edge, EdgeKind, Graph, GraphStore, Node,
    NodeId,
};
use jellyflow_layout::{
    ContainerFitGeometry, ContainerFitMode, ContainerFitOptions, EdgeRouteRequest, GroupPadding,
    LayoutAlgorithm, LayoutApplyOptions, LayoutBudget, LayoutConstraints, LayoutError,
    LayoutGeometry, LayoutNodePosition, LayoutRequest, LayoutResult, LayoutScope, LayoutScratch,
    TreeMode, TreeOptions, TreeSource, fit_containers, layout, layout_with_scratch, route_edges,
};

fn node(id: u64, width: f32, height: f32) -> Node {
    Node::new("card", CanvasPoint::default(), ())
        .with_id(NodeId::from_u64(id))
        .with_fixed_size(CanvasSize::new(width, height))
}

fn placed(result: &LayoutResult, id: NodeId) -> &LayoutNodePosition {
    result.nodes.iter().find(|node| node.node == id).unwrap()
}

fn rect(result: &LayoutResult, id: NodeId) -> CanvasRect {
    let node = placed(result, id);
    CanvasRect::new(
        CanvasPoint::new(
            node.center.x - node.size.width * 0.5,
            node.center.y - node.size.height * 0.5,
        ),
        node.size,
    )
}

fn assert_no_overlap(result: &LayoutResult, ids: impl IntoIterator<Item = NodeId>) {
    let rects: Vec<_> = ids.into_iter().map(|id| (id, rect(result, id))).collect();
    for (index, &(a, first)) in rects.iter().enumerate() {
        for &(b, second) in &rects[..index] {
            let width = first.right().min(second.right()) - first.left().max(second.left());
            let height = first.bottom().min(second.bottom()) - first.top().max(second.top());
            assert!(
                width <= 1e-3 || height <= 1e-3,
                "{a} {first:?} overlaps {b} {second:?}"
            );
        }
    }
}

#[test]
fn flextree_packs_500_variable_size_cards_and_preserves_authored_order() {
    let mut graph: Graph = Graph::new();
    let mut ids = vec![graph.add_node(node(500, 160.0, 80.0))];
    let mut leaf_count = 500;
    let mut children: BTreeMap<NodeId, Vec<NodeId>> = BTreeMap::new();
    for index in 1..500_u64 {
        let parent = ids[((index - 1) / 5) as usize];
        let size = if index % 11 == 0 {
            (280.0, 420.0)
        } else {
            (
                72.0 + (index % 5) as f32 * 36.0,
                36.0 + (index % 4) as f32 * 18.0,
            )
        };
        let id = graph.add_node(
            node(500 - index, size.0, size.1).with_branch_parent(parent, index as i64 - 250),
        );
        ids.push(id);
        let siblings = children.entry(parent).or_default();
        if siblings.is_empty() {
            leaf_count -= 1;
        }
        siblings.push(id);
    }
    let options = TreeOptions::default();
    let result = layout(&graph, &LayoutRequest::new(LayoutAlgorithm::Tree(options))).unwrap();
    assert_eq!(result.nodes.len(), 500);
    assert_no_overlap(&result, ids);
    for siblings in children.values() {
        for pair in siblings.windows(2) {
            assert!(placed(&result, pair[0]).center.y < placed(&result, pair[1]).center.y);
        }
    }
    let uniform_height = (leaf_count - 1) as f32 * (420.0 + options.node_gap) + 36.0;
    let height = result.bounds.unwrap().size.height;
    assert!(
        height < 0.55 * uniform_height,
        "FlexTree height {height}, uniform-stride height {uniform_height}"
    );
}

#[test]
fn flextree_threads_preserve_separation_on_asymmetric_trees() {
    let mut random = 621_u64;
    let mut next = || {
        random = random.wrapping_mul(6364136223846793005).wrapping_add(1);
        random >> 32
    };
    let mut scratch = LayoutScratch::default();
    for _ in 0..32 {
        let mut graph: Graph = Graph::new();
        let mut ids = vec![graph.add_node(node(96, 100.0, 60.0))];
        for index in 1..96 {
            let parent = ids[(next() % index) as usize];
            let width = (next() % 360 + 36) as f32;
            let height = (next() % 385 + 36) as f32;
            let order = (next() % 17) as i64 - 8;
            ids.push(
                graph.add_node(node(96 - index, width, height).with_branch_parent(parent, order)),
            );
        }
        for mode in [TreeMode::Right, TreeMode::TopDown, TreeMode::Bilateral] {
            let result =
                layout_with_scratch(&graph, &LayoutRequest::tree(mode), &mut scratch).unwrap();
            assert_no_overlap(&result, ids.iter().copied());
        }
    }
}

#[test]
fn all_tree_modes_follow_direction_and_bilateral_balances_subtree_weights() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(node(10, 100.0, 72.0));
    let left = graph.add_node(
        node(9, 140.0, 100.0)
            .with_branch_parent(root, 0)
            .with_branch_side(BranchSide::Left),
    );
    let right = graph.add_node(
        node(3, 130.0, 36.0)
            .with_branch_parent(root, 1)
            .with_branch_side(BranchSide::Right),
    );
    let heavy = graph.add_node(node(2, 90.0, 36.0).with_branch_parent(root, 2));
    let light = graph.add_node(node(1, 90.0, 36.0).with_branch_parent(root, 3));
    let leaf = graph.add_node(
        node(8, 120.0, 420.0)
            .with_branch_parent(heavy, 0)
            .with_branch_side(BranchSide::Left),
    );
    for mode in [
        TreeMode::Right,
        TreeMode::Left,
        TreeMode::Bilateral,
        TreeMode::TopDown,
        TreeMode::BottomUp,
        TreeMode::IndentOutline,
    ] {
        let options = TreeOptions::new(mode);
        let result = layout(&graph, &LayoutRequest::tree(mode)).unwrap();
        assert_no_overlap(&result, [root, left, right, heavy, light, leaf]);
        let root_box = rect(&result, root);
        let children = [left, right, heavy, light].map(|id| rect(&result, id));
        match mode {
            TreeMode::Right => {
                assert!(children.iter().all(|child| child.left() > root_box.right()))
            }
            TreeMode::Left => {
                assert!(children.iter().all(|child| child.right() < root_box.left()))
            }
            TreeMode::TopDown => {
                assert!(children.iter().all(|child| child.top() > root_box.bottom()))
            }
            TreeMode::BottomUp => {
                assert!(children.iter().all(|child| child.bottom() < root_box.top()))
            }
            TreeMode::Bilateral => {
                assert!(children[0].right() < root_box.left());
                assert!(children[1].left() > root_box.right());
                assert!(children[2].left() > root_box.right());
                assert!(children[3].right() < root_box.left());
                assert!(rect(&result, leaf).left() > children[2].right());
                assert!(placed(&result, left).center.y < placed(&result, light).center.y);
                assert!(placed(&result, right).center.y < placed(&result, heavy).center.y);
            }
            TreeMode::IndentOutline => {
                assert!(
                    children
                        .iter()
                        .all(|child| child.left() == root_box.left() + options.rank_gap)
                );
                let outline = [root, left, right, heavy, leaf, light].map(|id| rect(&result, id));
                for pair in outline.windows(2) {
                    assert_eq!(pair[1].top() - pair[0].bottom(), options.node_gap);
                }
                assert_eq!(outline[4].left() - outline[3].left(), options.rank_gap);
            }
            _ => unreachable!(),
        }
    }
}

#[test]
fn tree_uses_branch_hierarchy_by_default_and_flow_fallback_is_explicit() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(node(1, 120.0, 80.0));
    let child = graph.add_node(node(2, 120.0, 80.0).with_branch_parent(root, 0));
    let leaf = graph.add_node(node(3, 120.0, 80.0).with_branch_parent(child, 0));
    let free = graph.add_node(node(4, 120.0, 80.0));
    let legacy = graph.add_node(node(5, 120.0, 80.0));
    let legacy_child = graph.add_node(node(6, 120.0, 80.0));
    graph.add_edge(Edge::between_nodes(root, free));
    graph.add_edge(Edge::between_nodes(leaf, root).with_kind(EdgeKind::Structural));
    graph.add_edge(Edge::between_nodes(legacy, legacy_child));
    let default = layout(&graph, &LayoutRequest::tree(TreeMode::Right)).unwrap();
    assert!(placed(&default, child).center.x > placed(&default, root).center.x);
    assert_eq!(
        placed(&default, legacy_child).center.x,
        placed(&default, legacy).center.x
    );
    let tree = TreeOptions::default().with_source(TreeSource::BranchWithFlowFallback);
    let options = LayoutRequest::new(LayoutAlgorithm::Tree(tree));
    let original = layout(&graph, &options).unwrap();
    assert!(placed(&original, child).center.x > placed(&original, root).center.x);
    assert!(placed(&original, leaf).center.x > placed(&original, child).center.x);
    assert_eq!(
        placed(&original, free).center.x,
        placed(&original, root).center.x
    );
    assert!(placed(&original, legacy_child).center.x > placed(&original, legacy).center.x);
    for (from, to) in [
        (root, leaf),
        (leaf, root),
        (legacy_child, child),
        (free, legacy),
    ] {
        graph.add_edge(Edge::between_nodes(from, to).with_kind(EdgeKind::Reference));
    }
    assert_eq!(layout(&graph, &options).unwrap(), original);

    let mut view = jellyflow::CanvasView::new();
    view.sync_graph(&graph);
    assert!(view.set_view_collapsed(&graph, root, Some(true)));
    let folded = layout(
        &graph,
        &options
            .clone()
            .with_geometry(LayoutGeometry::from_view(&graph, &view)),
    )
    .unwrap();
    assert_eq!(
        placed(&folded, root).center.x,
        placed(&folded, free).center.x
    );
    assert!(
        folded
            .nodes
            .iter()
            .all(|node| node.node != child && node.node != leaf)
    );

    let mut legacy_only: Graph = Graph::new();
    legacy_only.add_node(node(5, 120.0, 80.0));
    legacy_only.add_node(node(6, 120.0, 80.0));
    legacy_only.add_edge(Edge::between_nodes(legacy_child, legacy).with_kind(EdgeKind::Reference));
    let result = layout(&legacy_only, &options).unwrap();
    assert_eq!(
        placed(&result, legacy).center.x,
        placed(&result, legacy_child).center.x
    );
    assert!(result.edge_routes.is_empty());
}

#[test]
fn incremental_reflow_preserves_exact_authored_anchor_and_moves_neighbors() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(node(1, 164.0, 80.0));
    let mut card =
        Node::new("edited card", CanvasPoint::default(), ()).with_id(NodeId::from_u64(2));
    card.origin = (0.25, 0.3);
    let first = graph.add_node(node(3, 120.0, 60.0).with_branch_parent(root, 0));
    let anchor = graph.add_node(card.with_branch_parent(root, 1));
    let last = graph.add_node(node(4, 120.0, 90.0).with_branch_parent(root, 2));
    let mut store = GraphStore::new(graph);
    let sizes = |height| BTreeMap::from([(anchor, CanvasSize::new(150.0, height))]);
    let before = layout(
        &store,
        &LayoutRequest::default()
            .with_geometry(LayoutGeometry::default().with_node_sizes(sizes(80.0))),
    )
    .unwrap();
    store
        .apply_changes(
            &before
                .clone()
                .into_changes(&store, &LayoutApplyOptions::moves_only()),
        )
        .unwrap();
    let pos = store.graph().nodes[&anchor].pos;
    let result = layout(
        &store,
        &LayoutRequest::default()
            .with_geometry(LayoutGeometry::default().with_node_sizes(sizes(360.0)))
            .with_constraints(LayoutConstraints::default().with_anchor_node(anchor)),
    )
    .unwrap();
    assert_eq!(placed(&result, anchor).pos, pos);
    assert!(placed(&result, first).pos.y < placed(&before, first).pos.y);
    assert!(placed(&result, last).pos.y > placed(&before, last).pos.y);
    assert_no_overlap(&result, [root, first, anchor, last]);
}

#[test]
fn scoped_island_keeps_its_bounds_origin_and_leaves_other_islands_in_place() {
    let mut graph: Graph = Graph::new();
    let mut first = node(1, 140.0, 80.0);
    first.pos = CanvasPoint::new(-980.0, 2020.0);
    let root = graph.add_node(first);
    let mut second = node(2, 80.0, 100.0)
        .with_branch_parent(root, 0)
        .with_origin((0.5, 0.5));
    second.pos = CanvasPoint::new(-720.0, 1900.0);
    let leaf = graph.add_node(second);
    let other = graph.add_node(node(3, 120.0, 80.0));
    let mut store = GraphStore::new(graph);
    let options = LayoutRequest::tree(TreeMode::Left).with_scope(LayoutScope::nodes([root, leaf]));
    let result = layout(&store, &options).unwrap();
    assert_eq!(result.nodes.len(), 2);
    assert_eq!(
        result.bounds.unwrap().origin,
        CanvasPoint::new(-980.0, 1850.0)
    );
    store
        .apply_changes(&result.into_changes(&store, &LayoutApplyOptions::moves_only()))
        .unwrap();
    assert_eq!(store.graph().nodes[&other].pos, CanvasPoint::default());
}

#[test]
fn scratch_survives_budget_exhaustion_and_empty_scope() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(node(1, 140.0, 80.0));
    graph.add_node(node(2, 100.0, 40.0).with_branch_parent(root, 0));
    let mut scratch = LayoutScratch::default();
    let options = LayoutRequest::default();
    let first = layout_with_scratch(&graph, &options, &mut scratch).unwrap();
    assert_eq!(
        layout_with_scratch(
            &graph,
            &options.clone().with_budget(LayoutBudget::steps(6)),
            &mut scratch
        ),
        Err(LayoutError::WorkBudgetExceeded)
    );
    assert!(
        layout_with_scratch(
            &graph,
            &options.clone().with_scope(LayoutScope::nodes([])),
            &mut scratch
        )
        .unwrap()
        .nodes
        .is_empty()
    );
    assert_eq!(
        layout_with_scratch(&graph, &options, &mut scratch).unwrap(),
        first
    );
}

fn frame(id: u64) -> Node {
    Node::container_frame(
        "frame",
        CanvasRect::new(CanvasPoint::default(), CanvasSize::new(100.0, 80.0)),
        (),
    )
    .with_id(NodeId::from_u64(id))
}

#[test]
fn nested_frame_fitting_uses_proposed_positions_and_unchanged_members() {
    let mut graph: Graph = Graph::new();
    let outer = graph.add_node(frame(1));
    let inner = graph.add_node(frame(2).with_container(outer).with_origin((0.5, 0.5)));
    let mut card = node(3, 100.0, 50.0).with_container(inner);
    card.pos = CanvasPoint::new(500.0, 400.0);
    let moved = graph.add_node(card);
    let mut card = node(4, 60.0, 150.0).with_container(inner);
    card.pos = CanvasPoint::new(620.0, 410.0);
    graph.add_node(card);
    let mut store = GraphStore::new(graph);
    let options = LayoutRequest::default().with_scope(LayoutScope::nodes([moved]));
    let mut proposed = layout(&store, &options).unwrap();
    proposed.nodes[0].pos = CanvasPoint::new(550.0, 350.0);
    let padding = GroupPadding::new(30.0, 20.0, 10.0, 5.0);
    let fit = ContainerFitOptions::new(ContainerFitMode::Tight, padding);
    let changes = proposed.into_changes(
        &store,
        &LayoutApplyOptions::fitted(&options.geometry, fit.clone()),
    );
    store.apply_changes(&changes).unwrap();
    let nodes = &store.graph().nodes;
    let inner_box = nodes[&inner].rect_with_fallback(None, options.geometry.default_node_size);
    assert_eq!(inner_box.origin, CanvasPoint::new(545.0, 320.0));
    assert_eq!(
        nodes[&inner].sizing,
        jellyflow::NodeSizing::fixed(155.0, 250.0)
    );
    assert_eq!(nodes[&outer].pos, CanvasPoint::new(540.0, 290.0));
    assert_eq!(
        nodes[&outer].sizing,
        jellyflow::NodeSizing::fixed(180.0, 290.0)
    );
    let empty =
        ContainerFitGeometry::from_layout(&store, &options.geometry, &LayoutResult::default());
    assert!(fit_containers(&store, &empty, &fit).is_empty());
}

#[cfg(any(feature = "shoal", feature = "force"))]
fn compound_graph() -> (Graph, [NodeId; 2], [NodeId; 4]) {
    let mut graph: Graph = Graph::new();
    let outer = graph.add_node(frame(1));
    let inner = graph.add_node(frame(2).with_container(outer));
    let a = graph.add_node(node(3, 110.0, 60.0).with_container(inner));
    let b = graph.add_node(node(4, 120.0, 70.0).with_container(inner));
    let c = graph.add_node(node(5, 100.0, 64.0).with_container(outer));
    let out = graph.add_node(node(6, 90.0, 90.0));
    for (source, target) in [(a, b), (b, c), (c, out)] {
        graph.add_edge(Edge::between_nodes(source, target));
    }
    (graph, [outer, inner], [a, b, c, out])
}

#[cfg(any(feature = "shoal", feature = "force"))]
fn assert_encloses(outer: CanvasRect, inner: CanvasRect) {
    assert!(
        outer.contains_point(inner.origin) && outer.contains_point(inner.checked_max().unwrap()),
        "{outer:?} should enclose {inner:?}"
    );
}

#[cfg(feature = "shoal")]
#[test]
fn shoal_dag_solves_nested_frames_routes_and_applies_container_sizes() {
    let (graph, [outer, inner], [a, b, c, out]) = compound_graph();
    let options = LayoutRequest::shoal();
    let mut scratch = LayoutScratch::default();
    let result = layout_with_scratch(&graph, &options, &mut scratch).unwrap();
    assert_eq!(result.nodes.len(), 6);
    assert_eq!(result.edge_routes.len(), 3);
    assert!(
        result
            .edge_routes
            .iter()
            .all(|route| route.points.len() >= 2 && route.points.iter().all(|p| p.is_finite()))
    );
    assert_no_overlap(&result, [a, b, c, out]);
    assert_encloses(rect(&result, outer), rect(&result, inner));
    assert_encloses(rect(&result, outer), rect(&result, c));
    for id in [a, b] {
        assert_encloses(rect(&result, inner), rect(&result, id));
    }
    assert!(rect(&result, outer).right() < rect(&result, out).left());
    assert_eq!(
        layout_with_scratch(
            &graph,
            &options.clone().with_budget(LayoutBudget::steps(30)),
            &mut scratch
        ),
        Err(LayoutError::WorkBudgetExceeded)
    );
    assert_eq!(
        layout_with_scratch(&graph, &options, &mut scratch).unwrap(),
        result
    );

    let mut store = GraphStore::new(graph);
    let outer_size = placed(&result, outer).size;
    store
        .apply_changes(&result.into_changes(&store, &LayoutApplyOptions::geometry()))
        .unwrap();
    assert_eq!(
        store.graph().nodes[&outer].sizing,
        jellyflow::NodeSizing::fixed(outer_size.width, outer_size.height)
    );
}

#[test]
fn layout_label_changes_are_opt_in_finite_and_independent_of_polyline_changes() {
    use jellyflow::{EdgeLabelPlacement, EdgeRoute, GraphChange};
    use jellyflow_layout::LayoutEdgeRoute;

    let mut graph: Graph = Graph::new();
    let a = graph.add_node(node(1, 100.0, 50.0));
    let b = graph.add_node(node(2, 100.0, 50.0));
    let edge = graph.add_edge(
        Edge::between_nodes(a, b)
            .with_route(EdgeRoute::polyline())
            .with_label_progress(0.3),
    );
    let route = LayoutEdgeRoute::new(
        edge,
        vec![CanvasPoint::default(), CanvasPoint::new(500.0, 80.0)],
    );
    assert_eq!(route.label_center, None);
    let center = CanvasPoint::new(150.0, 60.0);
    let placed = route.clone().with_label_center(Some(center));
    let result = |route| LayoutResult::default().with_edge_routes([route]);
    let options = LayoutApplyOptions::geometry().with_edge_routes(true);
    assert!(
        result(placed.clone())
            .into_changes(&graph, &LayoutApplyOptions::default())
            .is_empty()
    );
    for absent in [
        None,
        Some(CanvasPoint::new(f32::NAN, 12.0)),
        Some(CanvasPoint::new(1.0, f32::INFINITY)),
    ] {
        assert!(
            result(route.clone().with_label_center(absent))
                .into_changes(&graph, &options)
                .is_empty()
        );
    }
    let edits = result(placed.clone()).into_changes(&graph, &options);
    assert_eq!(
        edits,
        [GraphChange::SetEdgeLabelPlacement {
            edge,
            placement: EdgeLabelPlacement::canvas_point(center)
        }]
    );
    let mut store = GraphStore::new(graph);
    store.apply_changes(&edits).unwrap();
    assert!(
        result(placed.clone())
            .into_changes(&store, &options)
            .is_empty()
    );
    assert!(result(route).into_changes(&store, &options).is_empty());
    store.disconnect(edge).unwrap();
    assert!(result(placed).into_changes(&store, &options).is_empty());
}

#[cfg(feature = "shoal")]
#[test]
fn shoal_reserves_label_space_and_translates_and_persists_the_solved_center() {
    use jellyflow::{EdgeLabelPlacement, EdgeRoute, GraphChange};

    let mut graph: Graph = Graph::new();
    let a = graph.add_node(node(1, 100.0, 60.0));
    let b = graph.add_node(node(2, 100.0, 60.0));
    let edge = graph.add_edge(Edge::between_nodes(a, b).with_label("transition"));
    let request = |size| {
        LayoutRequest::shoal()
            .with_geometry(LayoutGeometry::default().with_edge_label_sizes([(edge, size)]))
    };
    let plain = layout(&graph, &LayoutRequest::shoal()).unwrap();
    assert!(LayoutGeometry::default().edge_label_sizes.is_empty());
    assert_eq!(plain.edge_routes[0].label_center, None);
    for invalid in [
        CanvasSize::new(0.0, 80.0),
        CanvasSize::new(80.0, -1.0),
        CanvasSize::new(f32::INFINITY, 80.0),
        CanvasSize::new(80.0, f32::NAN),
    ] {
        assert_eq!(layout(&graph, &request(invalid)).unwrap(), plain);
    }

    let size = CanvasSize::new(260.0, 160.0);
    let measured = layout(&graph, &request(size)).unwrap();
    let route = &measured.edge_routes[0];
    let center = route
        .label_center
        .expect("Shoal must place a measured label");
    assert!(center.is_finite());
    let label = CanvasRect::new(
        CanvasPoint::new(center.x - size.width * 0.5, center.y - size.height * 0.5),
        size,
    );
    for id in [a, b] {
        let card = rect(&measured, id);
        assert!(
            card.right() <= label.left()
                || label.right() <= card.left()
                || card.bottom() <= label.top()
                || label.bottom() <= card.top(),
            "label {label:?} overlaps {card:?}"
        );
    }
    let anchored = layout(
        &graph,
        &request(size).with_constraints(LayoutConstraints::default().with_anchor_node(a)),
    )
    .unwrap();
    let shift = placed(&anchored, a).pos - placed(&measured, a).pos;
    assert_ne!(shift, CanvasPoint::default());
    assert_eq!(anchored.edge_routes[0].label_center, Some(center + shift));
    assert_eq!(
        anchored.edge_routes[0].points,
        route
            .points
            .iter()
            .map(|&point| point + shift)
            .collect::<Vec<_>>()
    );
    assert!(
        layout(&graph, &request(size).with_edge_routes(false))
            .unwrap()
            .edge_routes
            .is_empty()
    );

    let options = LayoutApplyOptions::geometry().with_edge_routes(true);
    let edits = measured.clone().into_changes(&graph, &options);
    let placement = EdgeLabelPlacement::canvas_point(center);
    assert!(edits.contains(&GraphChange::SetEdgeLabelPlacement { edge, placement }));
    let mut store = GraphStore::new(graph);
    store.apply_changes(&edits).unwrap();
    assert_eq!(store.graph().edges[&edge].route, EdgeRoute::polyline());
    assert_eq!(store.graph().edges[&edge].label_placement, placement);
    assert!(measured.into_changes(&store, &options).is_empty());
    assert!(store.undo());
    assert!(store.graph().edges[&edge].label_placement.is_auto());
    assert!(store.redo());
    assert_eq!(store.graph().edges[&edge].label_placement, placement);
}

#[cfg(feature = "shoal")]
#[test]
fn shoal_discards_the_label_center_when_rerouting_a_resized_group_port() {
    use jellyflow::{EdgeAnchor, HandlePosition};

    let mut graph: Graph = Graph::new();
    let group = graph.add_node(frame(1));
    graph.add_node(node(2, 128.0, 144.0).with_container(group));
    let target = graph.add_node(node(3, 160.0, 120.0));
    let edge = graph.add_edge(Edge::with_anchors(
        group,
        EdgeAnchor::NodeSide {
            side: HandlePosition::Right,
            ratio: 0.25,
        },
        target,
        EdgeAnchor::NodeSide {
            side: HandlePosition::Left,
            ratio: 0.75,
        },
        (),
    ));
    let geometry =
        LayoutGeometry::default().with_edge_label_sizes([(edge, CanvasSize::new(80.0, 24.0))]);
    let result = layout(&graph, &LayoutRequest::shoal().with_geometry(geometry)).unwrap();
    let route = &result.edge_routes[0];
    assert_eq!(
        route.points.first().copied(),
        rect(&result, group).side_anchor(HandlePosition::Right, 0.25)
    );
    assert_eq!(route.label_center, None);
}

#[cfg(feature = "shoal")]
#[test]
fn shoal_card_grid_packs_measured_cards() {
    let mut graph: Graph = Graph::new();
    let ids: Vec<_> = (1..=12)
        .map(|id| graph.add_node(node(id, 120.0 + id as f32 * 12.0, 70.0)))
        .collect();
    let options = jellyflow_layout::GridOptions::default();
    let grid = layout(&graph, &LayoutRequest::grid()).unwrap();
    assert_eq!(grid.nodes.len(), ids.len());
    assert_no_overlap(&grid, ids.iter().copied());
    assert!(
        grid.nodes
            .iter()
            .any(|node| node.center.y > grid.nodes[0].center.y)
    );
    assert!(
        grid.nodes
            .iter()
            .any(|node| node.center.x > grid.nodes[0].center.x)
    );
    assert_eq!(
        grid.bounds.unwrap().origin,
        CanvasPoint::new(options.margin.width, options.margin.height)
    );
}

#[cfg(feature = "shoal")]
#[test]
fn obstacle_routes_and_graph_changes_go_around_measured_cards() {
    use jellyflow::{EdgeRoute, GraphChange};

    let mut graph: Graph = Graph::new();
    let source = graph.add_node(node(1, 90.0, 80.0));
    let blocker = Node::new("blocker", CanvasPoint::new(185.0, 40.0), ())
        .with_id(NodeId::from_u64(2))
        .with_origin((0.5, 0.5));
    let blocker = graph.add_node(blocker);
    let mut card = node(3, 90.0, 80.0);
    card.pos = CanvasPoint::new(280.0, 0.0);
    let target = graph.add_node(card);
    let edge = graph.add_edge(Edge::between_nodes(source, target).with_kind(EdgeKind::Reference));
    let geometry = LayoutGeometry::default()
        .with_node_sizes(BTreeMap::from([(blocker, CanvasSize::new(80.0, 200.0))]));
    let request = EdgeRouteRequest::new([edge, edge])
        .with_geometry(geometry)
        .with_separation(16.0);
    let result = route_edges(&graph, &request).unwrap();
    assert_eq!(result.routes.len(), 1);
    assert_eq!(result.routes[0].edge, edge);
    let points = &result.routes[0].points;
    assert_eq!(points.first().copied(), Some(CanvasPoint::new(90.0, 40.0)));
    assert_eq!(points.last().copied(), Some(CanvasPoint::new(280.0, 40.0)));
    assert!(points.len() >= 4);
    for segment in points.windows(2) {
        let a = segment[0];
        let b = segment[1];
        assert!(a.x == b.x || a.y == b.y, "diagonal segment {segment:?}");
        let crosses = a.x.min(b.x) < 233.0
            && a.x.max(b.x) > 137.0
            && a.y.min(b.y) < 148.0
            && a.y.max(b.y) > -68.0;
        assert!(!crosses, "route crosses the padded blocker at {segment:?}");
    }
    let edits = result.clone().into_changes();
    assert_eq!(
        edits,
        vec![GraphChange::SetEdgeRoute {
            edge,
            route: EdgeRoute::polyline(),
            waypoints: Some(points[1..points.len() - 1].to_vec()),
        }]
    );
    let mut store = GraphStore::new(graph);
    store.apply_changes(&edits).unwrap();
    assert_eq!(
        store.graph().edges[&edge].waypoints,
        points[1..points.len() - 1]
    );
}

#[cfg(feature = "dagre")]
#[test]
fn dagre_is_available_as_an_explicit_backend() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(node(1, 80.0, 70.0));
    let b = graph.add_node(node(2, 120.0, 40.0));
    graph.add_edge(Edge::between_nodes(a, b));
    let result = layout(&graph, &LayoutRequest::dagre()).unwrap();
    assert_eq!(result.edge_routes.len(), 1);
    assert!(rect(&result, a).right() < rect(&result, b).left());
}

#[cfg(feature = "force")]
#[test]
fn force_places_nested_groups_and_keeps_multiple_authored_pins() {
    let (mut graph, [outer, inner], [a, b, c, out]) = compound_graph();
    graph.nodes.get_mut(&a).unwrap().pos = CanvasPoint::new(-300.125, 190.875);
    graph.nodes.get_mut(&out).unwrap().pos = CanvasPoint::new(480.25, 260.0);
    let options = LayoutRequest::force()
        .with_constraints(LayoutConstraints::default().with_pinned_nodes([a, out]));
    let result = layout(&graph, &options).unwrap();
    assert_eq!(result.nodes.len(), 6);
    for id in [a, out] {
        assert_eq!(placed(&result, id).pos, graph.nodes[&id].pos);
    }
    assert_encloses(rect(&result, outer), rect(&result, inner));
    assert_encloses(rect(&result, inner), rect(&result, a));
    assert_encloses(rect(&result, inner), rect(&result, b));
    assert_encloses(rect(&result, outer), rect(&result, c));
    assert_no_overlap(&result, [a, b, c, out]);
    assert_eq!(layout(&graph, &options).unwrap(), result);
}

#[cfg(not(all(feature = "shoal", feature = "dagre", feature = "force")))]
#[test]
fn disabled_backends_return_backend_unavailable() {
    let graph = Graph::<(), (), ()>::new();
    for (request, feature) in [
        #[cfg(not(feature = "shoal"))]
        (LayoutRequest::shoal(), "shoal"),
        #[cfg(not(feature = "shoal"))]
        (LayoutRequest::grid(), "shoal"),
        #[cfg(not(feature = "dagre"))]
        (LayoutRequest::dagre(), "dagre"),
        #[cfg(not(feature = "force"))]
        (LayoutRequest::force(), "force"),
    ] {
        assert_eq!(
            layout(&graph, &request),
            Err(LayoutError::BackendUnavailable(feature))
        );
    }
    #[cfg(not(feature = "shoal"))]
    assert_eq!(
        route_edges(&graph, &EdgeRouteRequest::default()),
        Err(LayoutError::BackendUnavailable("shoal"))
    );
}

struct EnumeratedGraph<'a> {
    store: &'a GraphStore,
    nodes: &'a [NodeId],
    edges: Option<&'a [jellyflow::EdgeId]>,
}

impl jellyflow::GraphSource for EnumeratedGraph<'_> {
    fn index_capabilities(&self) -> jellyflow::GraphIndexCapabilities {
        jellyflow::GraphIndexCapabilities {
            container_children: false,
            ..self.store.index_capabilities()
        }
    }

    fn source_id(&self) -> jellyflow::GraphId {
        self.store.source_id()
    }

    fn revisions(&self) -> Option<jellyflow::GraphRevisions> {
        Some(self.store.revisions())
    }

    fn node(&self, id: NodeId) -> Option<jellyflow::NodeFacts<'_>> {
        self.store.node(id)
    }

    fn for_each_node(&self, f: &mut dyn FnMut(jellyflow::NodeFacts<'_>)) {
        self.nodes
            .iter()
            .filter_map(|&id| self.node(id))
            .for_each(f);
    }

    fn edge(&self, id: jellyflow::EdgeId) -> Option<jellyflow::EdgeFacts<'_>> {
        self.store.edge(id)
    }

    fn for_each_edge(&self, f: &mut dyn FnMut(jellyflow::EdgeFacts<'_>)) {
        self.edges
            .expect("scoped layouts must use incident edges")
            .iter()
            .filter_map(|&id| self.edge(id))
            .for_each(f);
    }

    fn for_each_node_edge(&self, node: NodeId, f: &mut dyn FnMut(jellyflow::EdgeId)) {
        self.store.for_each_node_edge(node, f);
    }

    fn for_each_branch_child(&self, parent: Option<NodeId>, f: &mut dyn FnMut(NodeId)) {
        self.store.for_each_branch_child(parent, f);
    }
}

#[test]
fn duplicate_node_ids_are_rejected_before_forest_construction() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(node(1, 100.0, 60.0));
    let child = graph.add_node(node(2, 100.0, 60.0).with_branch_parent(root, 0));
    let store = GraphStore::new(graph);
    let source = EnumeratedGraph {
        store: &store,
        nodes: &[root, child, child],
        edges: Some(&[]),
    };
    for request in [
        LayoutRequest::tree(TreeMode::Right),
        LayoutRequest::radial(),
    ] {
        assert_eq!(
            layout(&source, &request),
            Err(LayoutError::InvalidNodeGeometry(child)),
        );
    }
}

#[test]
fn scoped_bilateral_subtree_inherits_its_document_wing() {
    for (side, expected_left) in [
        (BranchSide::Left, true),
        (BranchSide::Right, false),
        (BranchSide::Auto, true),
    ] {
        let mut graph: Graph = Graph::new();
        let root = graph.add_node(node(1, 100.0, 80.0));
        graph.add_node(
            node(2, 100.0, 500.0)
                .with_branch_parent(root, 0)
                .with_branch_side(BranchSide::Right),
        );
        let wing = graph.add_node(
            node(3, 100.0, 50.0)
                .with_branch_parent(root, 1)
                .with_branch_side(side),
        );
        let local_root = graph.add_node(node(4, 100.0, 60.0).with_branch_parent(wing, 0));
        let left = graph.add_node(
            node(5, 100.0, 70.0)
                .with_branch_parent(local_root, 0)
                .with_branch_side(BranchSide::Left),
        );
        let right = graph.add_node(
            node(6, 100.0, 80.0)
                .with_branch_parent(local_root, 1)
                .with_branch_side(BranchSide::Right),
        );
        let options = LayoutRequest::tree(TreeMode::Bilateral);
        let mut store = GraphStore::new(graph);
        let whole = layout(&store, &options).unwrap();
        store
            .apply_changes(
                &whole
                    .clone()
                    .into_changes(&store, &LayoutApplyOptions::moves_only()),
            )
            .unwrap();
        let scoped = layout(
            &store,
            &options
                .with_scope(LayoutScope::nodes([local_root, left, right]))
                .with_constraints(LayoutConstraints::default().with_anchor_node(local_root)),
        )
        .unwrap();
        assert_eq!(
            placed(&scoped, local_root).pos,
            placed(&whole, local_root).pos
        );
        for child in [left, right] {
            assert_eq!(
                rect(&scoped, child).right() < rect(&scoped, local_root).left(),
                expected_left
            );
            if !expected_left {
                assert!(rect(&scoped, child).left() > rect(&scoped, local_root).right());
            }
        }
        assert_no_overlap(&scoped, [local_root, left, right]);
    }
}

#[test]
fn scoped_bilateral_rejects_a_cycle_in_out_of_scope_ancestors() {
    let mut graph: Graph = Graph::new();
    let first = graph.add_node(node(1, 100.0, 50.0));
    let second = graph.add_node(node(2, 100.0, 50.0).with_branch_parent(first, 0));
    graph.nodes.get_mut(&first).unwrap().branch_parent = Some(second);
    let local = graph.add_node(node(3, 100.0, 50.0).with_branch_parent(second, 1));
    let options = LayoutRequest::tree(TreeMode::Bilateral).with_scope(LayoutScope::nodes([local]));
    for explicit in [None, Some(second), Some(local)] {
        if let Some(id) = explicit {
            graph.nodes.get_mut(&id).unwrap().branch_layout =
                Some(jellyflow::BranchLayoutMode::Right);
        }
        assert!(
            matches!(layout(&graph, &options), Err(LayoutError::AlgorithmFailed(message)) if message.contains("cycle"))
        );
    }
}

#[test]
fn scoped_tree_enumerates_incident_edges_and_ignores_flow_near_clipped_branches() {
    use jellyflow::EdgeId;

    let mut graph: Graph = Graph::new();
    let root = graph.add_node(node(1, 100.0, 60.0));
    let child = graph.add_node(node(2, 100.0, 60.0).with_branch_parent(root, 0));
    let free = graph.add_node(node(3, 100.0, 60.0));
    let early = graph.add_edge(Edge::between_nodes(root, free).with_id(EdgeId::from_u64(2)));
    let late = graph.add_edge(Edge::between_nodes(child, free).with_id(EdgeId::from_u64(8)));
    let earlier = graph.add_edge(Edge::between_nodes(root, free).with_id(EdgeId::from_u64(1)));
    let other = graph.add_node(node(100, 100.0, 60.0));
    for id in 101..301 {
        let outside = graph.add_node(node(id, 100.0, 60.0));
        graph.add_edge(Edge::between_nodes(other, outside));
    }
    let store = GraphStore::new(graph);
    let source = EnumeratedGraph {
        store: &store,
        nodes: &[],
        edges: None,
    };
    let tree = TreeOptions::default().with_source(TreeSource::BranchWithFlowFallback);
    let options = LayoutRequest::new(LayoutAlgorithm::Tree(tree))
        .with_geometry(
            LayoutGeometry::default().with_node_sizes(
                store
                    .graph()
                    .nodes
                    .keys()
                    .map(|&node| (node, CanvasSize::new(100.0, 60.0)))
                    .collect(),
            ),
        )
        .with_budget(LayoutBudget::steps(80));
    for (local, edges) in [(root, vec![earlier, early]), (child, vec![late])] {
        let result = layout(
            &source,
            &options
                .clone()
                .with_scope(LayoutScope::nodes([local, free])),
        )
        .unwrap();
        assert_eq!(
            result
                .edge_routes
                .iter()
                .map(|route| route.edge)
                .collect::<Vec<_>>(),
            edges
        );
        assert_eq!(
            placed(&result, local).center.x,
            placed(&result, free).center.x
        );
        assert_no_overlap(&result, [local, free]);
    }
}

#[test]
fn flex_tree_ties_and_legacy_parent_choice_are_stable_across_source_order() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(node(1, 100.0, 60.0));
    let a = graph.add_node(node(2, 100.0, 60.0).with_branch_parent(root, -6));
    let b = graph.add_node(node(3, 100.0, 60.0).with_branch_parent(root, -6));
    let legacy_first = graph.add_node(node(4, 100.0, 60.0));
    let legacy_second = graph.add_node(node(5, 100.0, 60.0));
    let shared = graph.add_node(node(6, 100.0, 60.0));
    let edges = [(legacy_first, shared), (legacy_second, shared)]
        .map(|(a, b)| graph.add_edge(Edge::between_nodes(a, b)));
    let ids = [root, a, b, legacy_first, legacy_second, shared];
    let store = GraphStore::new(graph);
    let forward = EnumeratedGraph {
        store: &store,
        nodes: &ids,
        edges: Some(&edges),
    };
    let mut reverse_ids = ids;
    reverse_ids.reverse();
    let reverse = EnumeratedGraph {
        store: &store,
        nodes: &reverse_ids,
        edges: Some(&[edges[1], edges[0]]),
    };
    let tree = TreeOptions::default().with_source(TreeSource::BranchWithFlowFallback);
    let request = LayoutRequest::new(LayoutAlgorithm::Tree(tree));
    let result = layout(&forward, &request).unwrap();
    let reversed = layout(&reverse, &request).unwrap();
    for id in ids {
        assert_eq!(placed(&result, id), placed(&reversed, id));
    }
    assert!(placed(&result, a).center.y < placed(&result, b).center.y);
    assert_eq!(
        placed(&result, shared).center.y,
        placed(&result, legacy_first).center.y
    );
}

#[test]
fn bilateral_balance_uses_transverse_span_of_a_long_chain() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(node(1, 100.0, 60.0));
    let left = graph.add_node(
        node(2, 100.0, 100.0)
            .with_branch_parent(root, 0)
            .with_branch_side(BranchSide::Left),
    );
    let chain = graph.add_node(node(3, 100.0, 36.0).with_branch_parent(root, 1));
    let follower = graph.add_node(node(4, 100.0, 36.0).with_branch_parent(root, 2));
    let mut parent = chain;
    for id in 5..25 {
        parent = graph.add_node(node(id, 100.0, 36.0).with_branch_parent(parent, 0));
    }
    let result = layout(&graph, &LayoutRequest::tree(TreeMode::Bilateral)).unwrap();
    assert!(rect(&result, left).right() < rect(&result, root).left());
    for id in [chain, follower] {
        assert!(rect(&result, id).left() > rect(&result, root).right());
    }
    assert_no_overlap(&result, graph.nodes.keys().copied());
}

#[test]
fn anchor_translation_retains_small_gaps_and_route_points_after_wide_cards() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(node(1, 100_000_000.0, 40.0));
    let anchor = graph.add_node(node(2, 5.0, 40.0).with_branch_parent(root, 0));
    let next = graph.add_node(node(3, 7.0, 40.0).with_branch_parent(anchor, 0));
    graph.add_edge(Edge::between_nodes(anchor, next));
    let tree = TreeOptions::default().with_gaps(48.0, 3.0);
    let options = LayoutRequest::new(LayoutAlgorithm::Tree(tree))
        .with_constraints(LayoutConstraints::default().with_anchor_node(anchor));
    let result = layout(&graph, &options).unwrap();
    assert_eq!(placed(&result, anchor).pos, CanvasPoint::default());
    assert_eq!(placed(&result, next).pos.x, 8.0);
    assert_eq!(result.edge_routes[0].points[0].x, 2.5);
    assert_eq!(result.edge_routes[0].points[1].x, 11.5);
}

#[test]
fn radial_non_root_anchor_translates_its_whole_component() {
    let mut graph: Graph = Graph::new();
    let authored = CanvasPoint::new(912.25, 480.125);
    let root = graph.add_node(node(1, 120.0, 60.0));
    let mut child = node(2, 100.0, 90.0)
        .with_branch_parent(root, 0)
        .with_origin((0.25, 0.5));
    child.pos = authored;
    let anchor = graph.add_node(child);
    graph.nodes.get_mut(&root).unwrap().pos = authored;
    let other = graph.add_node(node(3, 110.0, 80.0).with_branch_parent(root, 1));
    let unrelated = graph.add_node(node(4, 110.0, 80.0));
    let options = LayoutRequest::radial();
    let plain = layout(&graph, &options).unwrap();
    let anchored = layout(
        &graph,
        &options.with_constraints(LayoutConstraints::default().with_anchor_node(anchor)),
    )
    .unwrap();
    assert_eq!(placed(&anchored, anchor).pos, authored);
    let delta = CanvasPoint::new(
        authored.x - placed(&plain, anchor).pos.x,
        authored.y - placed(&plain, anchor).pos.y,
    );
    for id in [root, other] {
        let expected = placed(&plain, id).pos.offset(delta);
        let actual = placed(&anchored, id).pos;
        assert!((actual.x - expected.x).abs() < 1e-4 && (actual.y - expected.y).abs() < 1e-4);
    }
    assert_no_overlap(&anchored, [root, anchor, other, unrelated]);
}

#[test]
fn radial_narrow_sectors_keep_small_neighbors_separate_and_charge_work() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(node(1, 36.0, 36.0));
    let heavy = graph.add_node(node(2, 36.0, 36.0).with_branch_parent(root, 0));
    let left = graph.add_node(node(3, 36.0, 36.0).with_branch_parent(root, 1));
    let right = graph.add_node(node(4, 36.0, 36.0).with_branch_parent(root, 2));
    for id in 5..85 {
        graph.add_node(node(id, 1_000_000.0, 36.0).with_branch_parent(heavy, id as i64));
    }
    let options = LayoutRequest::radial();
    let result = layout(&graph, &options).unwrap();
    assert_no_overlap(&result, [heavy, left, right]);
    assert_eq!(
        layout(&graph, &options.with_budget(LayoutBudget::steps(550))),
        Err(LayoutError::WorkBudgetExceeded)
    );
}

#[test]
fn container_fit_skips_empty_runs_and_invalid_member_chains_and_keeps_the_frame_anchor() {
    use jellyflow::{GraphChange, NodeSizing};

    let mut graph: Graph = Graph::new();
    let outer = graph.add_node(frame(1));
    let inner = graph.add_node(frame(2).with_container(outer));
    let mut member = node(3, 100.0, 60.0).with_container(inner);
    member.pos = CanvasPoint::new(350.0, 240.0);
    let card = graph.add_node(member);
    let options = LayoutRequest::default()
        .with_scope(LayoutScope::nodes([outer, inner, card]))
        .with_constraints(LayoutConstraints::default().with_anchor_node(outer));
    let fit = ContainerFitOptions::default();
    let empty = layout(
        &graph,
        &LayoutRequest::default().with_scope(LayoutScope::nodes([])),
    )
    .unwrap();
    let edits_for = |graph: &Graph, result: &LayoutResult| {
        fit_containers(
            graph,
            &ContainerFitGeometry::from_layout(graph, &options.geometry, result),
            &fit,
        )
    };
    assert!(edits_for(&graph, &empty).is_empty());
    let mut proposed = layout(&graph, &options).unwrap();
    proposed
        .nodes
        .iter_mut()
        .find(|node| node.node == card)
        .unwrap()
        .pos = CanvasPoint::new(420.0, 300.0);
    let edits = edits_for(&graph, &proposed);
    assert!(edits.iter().any(|change| matches!(change, GraphChange::ResizeNode { node, sizing } if *node == outer && *sizing == NodeSizing::fixed(568.0, 408.0))));
    assert!(edits.iter().all(|change| !matches!(change, GraphChange::MoveNodes(moves) if moves.iter().any(|(node, _)| *node == outer))));

    let mut bad = node(4, 80.0, 60.0).with_container(inner);
    bad.pos.x = f32::NAN;
    let invalid = graph.add_node(bad);
    assert!(edits_for(&graph, &proposed).is_empty());
    graph.nodes.get_mut(&inner).unwrap().hidden = true;
    assert!(edits_for(&graph, &proposed).is_empty());
    graph.nodes.get_mut(&inner).unwrap().hidden = false;
    graph.nodes.get_mut(&invalid).unwrap().hidden = true;
    assert_eq!(edits_for(&graph, &proposed), edits);
}

#[test]
fn native_placement_does_not_persist_measured_frame_dimensions() {
    use jellyflow::{GraphChange, NodeSizing};

    let mut graph: Graph = Graph::new();
    let mut backdrop = frame(1);
    backdrop.sizing = NodeSizing::auto();
    let id = graph.add_node(backdrop);
    let mut tree = TreeOptions::default();
    tree.include_containers = true;
    let result = layout(
        &graph,
        &LayoutRequest::new(LayoutAlgorithm::Tree(tree)).with_geometry(
            LayoutGeometry::default()
                .with_node_sizes(BTreeMap::from([(id, CanvasSize::new(400.0, 300.0))])),
        ),
    )
    .unwrap();
    assert_eq!(placed(&result, id).size, CanvasSize::new(400.0, 300.0));
    assert!(result.solved_containers.is_empty());
    assert!(matches!(
        result
            .into_changes(&graph, &LayoutApplyOptions::geometry())
            .as_slice(),
        [GraphChange::MoveNodes(_)]
    ));
}

#[cfg(any(feature = "shoal", feature = "force"))]
#[test]
fn compound_scope_requires_complete_visible_container_membership() {
    use jellyflow::NodeExtent;

    let mut graph: Graph = Graph::new();
    let outer = graph.add_node(frame(1));
    let inner = graph.add_node(frame(2).with_container(outer));
    let constrained = graph.add_node(
        node(3, 100.0, 60.0)
            .with_container(inner)
            .with_extent(NodeExtent::Container),
    );
    let other = graph.add_node(node(4, 100.0, 60.0).with_container(inner));
    let empty = graph.add_node(frame(5).with_container(inner));
    for options in [
        #[cfg(feature = "shoal")]
        LayoutRequest::shoal(),
        #[cfg(feature = "shoal")]
        LayoutRequest::grid(),
        #[cfg(feature = "force")]
        LayoutRequest::force(),
    ] {
        assert!(
            matches!(layout(&graph, &options.clone().with_scope(LayoutScope::nodes([constrained]))), Err(LayoutError::InvalidOptions(message)) if message.contains("constrained member"))
        );
        assert!(
            matches!(layout(&graph, &options.clone().with_scope(LayoutScope::nodes([outer, inner, constrained, empty]))), Err(LayoutError::InvalidOptions(message)) if message.contains("all visible members"))
        );
        let mut hidden_frame = graph.clone();
        hidden_frame.nodes.get_mut(&inner).unwrap().hidden = true;
        assert!(
            matches!(layout(&hidden_frame, &options.clone().with_scope(LayoutScope::nodes([outer]))), Err(LayoutError::InvalidOptions(message)) if message.contains("container chains"))
        );
        let mut folded = graph.clone();
        folded.nodes.get_mut(&other).unwrap().hidden = true;
        let complete = layout(
            &folded,
            &options
                .clone()
                .with_scope(LayoutScope::nodes([outer, inner, constrained, empty])),
        )
        .unwrap();
        assert_encloses(rect(&complete, outer), rect(&complete, inner));
        assert_encloses(rect(&complete, inner), rect(&complete, constrained));
        let whole = layout(&graph, &options).unwrap();
        assert_encloses(rect(&whole, inner), rect(&whole, empty));
    }
}

#[cfg(feature = "shoal")]
#[test]
fn shoal_dag_and_card_grid_keep_exact_relative_side_contacts() {
    use jellyflow::{EdgeAnchor, HandlePosition};

    for container_endpoint in [false, true] {
        let mut graph: Graph = Graph::new();
        let source = if container_endpoint {
            let group = graph.add_node(frame(1));
            graph.add_node(node(3, 128.0, 144.0).with_container(group));
            group
        } else {
            graph.add_node(node(1, 136.0, 96.0))
        };
        let target = graph.add_node(node(2, 160.0, 120.0));
        let (source_side, target_side) = (HandlePosition::Right, HandlePosition::Left);
        let edge = graph.add_edge(Edge::with_anchors(
            source,
            EdgeAnchor::NodeSide {
                side: source_side,
                ratio: 0.25,
            },
            target,
            EdgeAnchor::NodeSide {
                side: target_side,
                ratio: 0.75,
            },
            (),
        ));
        for request in [LayoutRequest::shoal(), LayoutRequest::grid()] {
            let result = layout(&graph, &request).unwrap();
            let route = result
                .edge_routes
                .iter()
                .find(|route| route.edge == edge)
                .unwrap();
            assert_eq!(
                route.points.first().copied(),
                rect(&result, source).side_anchor(source_side, 0.25)
            );
            assert_eq!(
                route.points.last().copied(),
                rect(&result, target).side_anchor(target_side, 0.75)
            );
            assert!(
                route
                    .points
                    .windows(2)
                    .all(|pair| pair[0].x == pair[1].x || pair[0].y == pair[1].y)
            );
        }
    }
}

#[cfg(feature = "shoal")]
#[test]
fn shoal_reports_the_original_edge_id_when_the_border_port_cap_truncates_a_route() {
    let mut graph: Graph = Graph::new();
    let mut outer = graph.add_node(frame(1));
    // One route crossing more than 40,000 frames exhausts Shoal 0.12.1's border-port cap.
    for id in 2..=40_001 {
        outer = graph.add_node(frame(id).with_container(outer));
    }
    let source = graph.add_node(node(40_002, 100.0, 60.0).with_container(outer));
    let target = graph.add_node(node(40_003, 100.0, 60.0));
    let edge = graph.add_edge(Edge::between_nodes(source, target));
    for request in [LayoutRequest::shoal(), LayoutRequest::grid()] {
        assert!(
            matches!(layout(&graph, &request), Err(LayoutError::AlgorithmFailed(message)) if message.contains(&edge.to_string()) && message.contains("truncated"))
        );
    }
}

#[cfg(feature = "shoal")]
#[test]
fn shoal_swimlanes_use_physical_order_and_share_ranks_for_disconnected_cards() {
    let mut graph: Graph = Graph::new();
    let lower = graph.add_node(frame(1));
    let upper = graph.add_node(frame(2));
    let mut card = |id, group| graph.add_node(node(id, 80.0, 60.0).with_container(group));
    let [a, b, idle_upper] = [3, 4, 5].map(|id| card(id, upper));
    let [c, d, idle_lower] = [6, 7, 8].map(|id| card(id, lower));
    let cross = graph.add_edge(Edge::between_nodes(a, d));
    for (from, to) in [(a, b), (c, d), (c, b)] {
        graph.add_edge(Edge::between_nodes(from, to));
    }
    let lanes = |order| {
        LayoutRequest::new(LayoutAlgorithm::Shoal(
            jellyflow_layout::ShoalOptions::default().with_swimlane_order(order),
        ))
    };
    let result = layout(&graph, &lanes(vec![upper, lower])).unwrap();
    assert!(
        rect(&result, upper).bottom() <= rect(&result, lower).top(),
        "{:?} {:?}",
        rect(&result, upper),
        rect(&result, lower)
    );
    for (lane, members) in [(upper, [a, b, idle_upper]), (lower, [c, d, idle_lower])] {
        for member in members {
            assert_encloses(rect(&result, lane), rect(&result, member));
        }
    }
    for first_rank in [c, idle_upper, idle_lower] {
        assert_eq!(
            placed(&result, a).center.x,
            placed(&result, first_rank).center.x
        );
    }
    assert_eq!(placed(&result, b).center.x, placed(&result, d).center.x);
    assert!(rect(&result, a).right() < rect(&result, b).left());
    assert!(result.edge_routes.iter().any(|route| route.edge == cross));

    let nested = graph.add_node(frame(9).with_container(upper));
    for invalid in [
        vec![upper, upper],
        vec![a, lower],
        vec![nested, lower],
        vec![upper],
    ] {
        assert!(
            matches!(layout(&graph, &lanes(invalid)), Err(LayoutError::InvalidOptions(message)) if message.contains("swimlane_order"))
        );
    }
}

#[cfg(feature = "shoal")]
#[test]
fn shoal_keeps_a_collapsed_root_in_swimlane_order_as_a_fixed_size_leaf() {
    use jellyflow::CanvasView;
    use jellyflow_layout::ShoalOptions;

    let mut graph: Graph = Graph::new();
    let upper = graph.add_node(frame(1).with_container_collapsed(true));
    let lower = graph.add_node(frame(2));
    let hidden = graph.add_node(node(3, 60.0, 50.0).with_container(upper));
    let card = graph.add_node(node(4, 100.0, 70.0).with_container(lower));
    let edge = graph.add_edge(Edge::between_nodes(hidden, card));
    let mut view = CanvasView::new();
    view.sync_graph(&graph);
    let header = CanvasSize::new(90.0, 32.0);
    assert!(view.set_collapsed_container_size(&graph, upper, Some(header)));
    let geometry = LayoutGeometry::from_view(&graph, &view);
    for lanes in [[upper, lower], [lower, upper]] {
        let options = ShoalOptions::default().with_swimlane_order(lanes);
        let result = layout(
            &graph,
            &LayoutRequest::new(LayoutAlgorithm::Shoal(options)).with_geometry(geometry.clone()),
        )
        .unwrap();
        assert!(rect(&result, lanes[0]).bottom() <= rect(&result, lanes[1]).top());
        assert_eq!(placed(&result, upper).size, header);
        assert_eq!(
            result.solved_containers.iter().copied().collect::<Vec<_>>(),
            [lower]
        );
        assert!(result.edge_routes.iter().any(|route| route.edge == edge));
    }
}

#[cfg(feature = "shoal")]
#[test]
fn shoal_and_grid_share_empty_input_behavior() {
    let mut graph: Graph = Graph::new();
    for include_node in [false, true] {
        if include_node {
            graph.add_node(node(1, 40.0, 40.0));
        }
        let geometry = LayoutGeometry::default().with_visible_nodes([]);
        for request in [LayoutRequest::shoal(), LayoutRequest::grid()] {
            assert_eq!(
                layout(&graph, &request.with_geometry(geometry.clone())).unwrap(),
                LayoutResult::default()
            );
        }
    }
}

#[cfg(feature = "shoal")]
fn assert_clear_segment(a: CanvasPoint, b: CanvasPoint, blocker: CanvasRect) {
    assert!(a.x == b.x || a.y == b.y, "diagonal segment {a:?} to {b:?}");
    let crosses = a.x.min(b.x) < blocker.right()
        && a.x.max(b.x) > blocker.left()
        && a.y.min(b.y) < blocker.bottom()
        && a.y.max(b.y) > blocker.top();
    assert!(
        !crosses,
        "{a:?} to {b:?} crosses the interior of {blocker:?}"
    );
}

#[cfg(feature = "shoal")]
#[test]
fn routed_spans_detour_around_collapsed_headers_and_use_proxy_contacts() {
    use jellyflow::{CanvasView, EdgeAnchor, HandlePosition};

    let mut graph: Graph = Graph::new();
    let a = graph.add_node(node(1, 80.0, 38.0));
    let b = graph.add_node(
        Node::new("right", CanvasPoint::new(300.0, 0.0), ())
            .with_fixed_size(CanvasSize::new(80.0, 38.0)),
    );
    let frame = graph.add_node(
        Node::container_frame(
            "folded",
            CanvasRect::new(
                CanvasPoint::new(175.0, 100.0),
                CanvasSize::new(100.0, 200.0),
            ),
            (),
        )
        .with_origin((0.5, 0.5))
        .with_container_collapsed(true),
    );
    let member = graph.add_node(node(2, 60.0, 100.0).with_container(frame));
    let other_member = graph.add_node(node(3, 60.0, 100.0).with_container(frame));
    let side = |side| EdgeAnchor::NodeSide { side, ratio: 0.5 };
    let left = side(HandlePosition::Left);
    let right = side(HandlePosition::Right);
    let span = graph.add_edge(Edge::with_anchors(a, right, b, left, ()));
    let proxied = graph.add_edge(Edge::with_anchors(member, right, a, right, ()));
    let suppressed = graph.add_edge(Edge::between_nodes(member, other_member));
    let hidden_loop = graph.add_edge(Edge::between_nodes(member, member));
    let native_loop = graph.add_edge(Edge::with_anchors(frame, right, frame, right, ()));
    let mut view = CanvasView::new();
    view.sync_graph(&graph);
    let header = view.node_rect(&graph, frame).unwrap();
    assert_eq!(header.origin, CanvasPoint::new(125.0, 0.0));
    let request = EdgeRouteRequest::new([span, proxied, suppressed, hidden_loop, native_loop]);
    let result = route_edges(
        &graph,
        &request
            .clone()
            .with_geometry(LayoutGeometry::from_view(&graph, &view)),
    )
    .unwrap();
    assert_eq!(
        result
            .routes
            .iter()
            .map(|route| route.edge)
            .collect::<Vec<_>>(),
        [span, proxied, native_loop]
    );
    assert!(result.routes[0].points.len() > 2);
    assert_eq!(result.routes[1].points[0].x, header.left());
    assert_eq!(route_edges(&graph, &request).unwrap(), result);
    for route in &result.routes {
        for pair in route.points.windows(2) {
            assert_clear_segment(pair[0], pair[1], header);
        }
    }
    assert!(view.set_view_container_collapsed(&graph, frame, Some(false)));
    assert!(view.set_view_hidden_nodes(&graph, [member, other_member]));
    let expanded = route_edges(
        &graph,
        &EdgeRouteRequest::new([span]).with_geometry(LayoutGeometry::from_view(&graph, &view)),
    )
    .unwrap();
    assert!(
        expanded.routes[0]
            .points
            .iter()
            .all(|point| point.y == 19.0)
    );
}

#[cfg(feature = "shoal")]
#[test]
fn obstacle_edits_draw_orthogonal_leads_from_measured_ports_and_ignore_folded_cards() {
    use jellyflow::{
        CanvasView, HandlePosition, InteractionPresentation, MeasuredPort, MeasurementKind, Port,
        PortDirection, ViewSize,
    };

    let mut graph: Graph = Graph::new();
    let a = graph.add_node(node(1, 90.0, 80.0));
    let mut b_node = node(2, 90.0, 80.0);
    b_node.pos = CanvasPoint::new(290.0, 0.0);
    let b = graph.add_node(b_node);
    let mut obstacle = node(3, 80.0, 200.0);
    obstacle.pos = CanvasPoint::new(145.0, -60.0);
    let blocker = graph.add_node(obstacle);
    let mut covered = node(4, 45.0, 200.0).with_branch_parent(blocker, 0);
    covered.pos = CanvasPoint::new(95.0, -100.0);
    let folded = graph.add_node(covered);
    graph.nodes.get_mut(&blocker).unwrap().collapsed = true;
    let out = graph.add_port(Port::new(a, "out", PortDirection::Out));
    let input = graph.add_port(Port::new(b, "in", PortDirection::In));
    let edge = graph.add_edge(Edge::between_ports(a, out, b, input));
    let proxied_edge = graph.add_edge(Edge::between_nodes(folded, b));
    let mut store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    for (node, port, x, y, side) in [
        (a, out, 88.0, 13.0, HandlePosition::Right),
        (b, input, -3.0, 61.0, HandlePosition::Left),
    ] {
        assert!(view.set_node_geometry(
            &store,
            node,
            view.node_rect(&store, node).unwrap(),
            Some(&[MeasuredPort {
                id: port,
                rect_in_node: CanvasRect::new(CanvasPoint::new(x, y), CanvasSize::new(8.0, 8.0)),
                side,
            }]),
            MeasurementKind::Canonical
        ));
    }
    assert!(!store.graph().nodes[&folded].hidden);
    assert!(!view.is_node_effectively_visible(folded));
    let anchors = [out, input].map(|id| view.port_anchor(&store, id).unwrap());
    assert_eq!(anchors[0].point, CanvasPoint::new(96.0, 17.0));
    assert_eq!(anchors[1].point, CanvasPoint::new(287.0, 65.0));
    let request = EdgeRouteRequest::new([edge, proxied_edge]).with_separation(16.0);
    assert!(route_edges(&store, &request).is_err());
    let request = request.with_geometry(LayoutGeometry::from_view(&store, &view));
    let routed = route_edges(&store, &request).unwrap();
    assert_eq!(routed.routes.len(), 2);
    let mut pane = view.clone();
    let delta = CanvasPoint::new(540., 260.);
    pane.set_view_layout_overrides(
        a,
        [a, b, blocker].map(|id| (id, view.view_resting_pos(id).unwrap() + delta)),
    );
    let local = request
        .clone()
        .with_geometry(LayoutGeometry::from_view(&store, &pane));
    let translated = route_edges(&store, &local).unwrap();
    for (before, after) in routed.routes.iter().zip(&translated.routes) {
        assert_eq!(after.points.first(), Some(&(before.points[0] + delta)));
        assert_eq!(
            after.points.last(),
            Some(&(*before.points.last().unwrap() + delta))
        );
    }
    let proxy = routed
        .routes
        .iter()
        .find(|r| r.edge == proxied_edge)
        .unwrap();
    assert_eq!(
        proxy.points[0].x,
        view.node_rect(&store, blocker).unwrap().right()
    );
    let changes = routed.into_changes();
    store.apply_changes(&changes).unwrap();
    view.sync_graph(&store);
    let paint = view.build_edge_paint_plan(
        &store,
        ViewSize::new(800.0, 400.0),
        &InteractionPresentation::default(),
    );
    let item = paint
        .resting_edges
        .iter()
        .find(|item| item.authored_edge() == Some(edge))
        .unwrap();
    let path = paint.path(item, &view).unwrap();
    let flattened =
        jellyflow::flatten_commands(path.commands, jellyflow::EdgeFlattenOptions::default())
            .unwrap();
    assert_eq!(flattened.segments.first().unwrap().from, anchors[0].point);
    assert_eq!(flattened.segments.last().unwrap().to, anchors[1].point);
    assert_eq!(flattened.segments.first().unwrap().to.y, anchors[0].point.y);
    assert_eq!(
        flattened.segments.last().unwrap().from.y,
        anchors[1].point.y
    );
    for segment in flattened.segments {
        assert_clear_segment(
            segment.from,
            segment.to,
            view.node_rect(&store, blocker).unwrap(),
        );
    }
    assert_eq!(
        route_edges(&store, &request.with_budget(LayoutBudget::steps(0))),
        Err(LayoutError::WorkBudgetExceeded)
    );
}

#[cfg(feature = "shoal")]
#[test]
fn obstacle_self_loop_encloses_area_outside_the_card_at_zero_separation() {
    use jellyflow::{EdgeAnchor, HandlePosition};

    let mut graph: Graph = Graph::new();
    let card = graph.add_node(node(1, 100.0, 80.0));
    let contact = EdgeAnchor::NodeSide {
        side: HandlePosition::Right,
        ratio: 0.35,
    };
    let edge = graph.add_edge(Edge::with_anchors(card, contact, card, contact, ()));
    let request = EdgeRouteRequest::new([edge]).with_separation(0.0);
    let result = route_edges(&graph, &request).unwrap();
    let points = &result.routes[0].points;
    assert_eq!(points.first(), points.last());
    let card_rect = CanvasRect::new(CanvasPoint::default(), CanvasSize::new(100.0, 80.0));
    let mut double_area = 0.0;
    for pair in points.windows(2) {
        assert_clear_segment(pair[0], pair[1], card_rect);
        double_area += pair[0].x * pair[1].y - pair[1].x * pair[0].y;
    }
    assert!(double_area.abs() >= 2.0);
}

#[cfg(feature = "shoal")]
#[test]
fn obstacle_routes_can_enter_a_frame_to_reach_its_descendant() {
    use jellyflow::{EdgeAnchor, HandlePosition};

    let mut graph: Graph = Graph::new();
    let frame_rect = CanvasRect::new(CanvasPoint::default(), CanvasSize::new(400.0, 280.0));
    let outer = graph.add_node(Node::container_frame("outer", frame_rect, ()));
    let mut layer = frame(2).with_container(outer);
    layer.pos = CanvasPoint::new(100.0, 70.0);
    let inner = graph.add_node(layer);
    let mut card = node(3, 100.0, 60.0).with_container(inner);
    card.pos = CanvasPoint::new(180.0, 120.0);
    let member = graph.add_node(card);
    let top = EdgeAnchor::NodeSide {
        side: HandlePosition::Top,
        ratio: 0.5,
    };
    let entry = graph.add_edge(Edge::with_anchors(outer, top, member, top, ()));
    let exit = graph.add_edge(Edge::with_anchors(member, top, outer, top, ()));
    let routes = route_edges(&graph, &EdgeRouteRequest::new([entry, exit]))
        .unwrap()
        .routes;
    assert_eq!(routes.len(), 2);
    assert_eq!(
        routes[0].points.first().copied(),
        Some(CanvasPoint::new(200.0, 0.0))
    );
    assert_eq!(
        routes[0].points.last().copied(),
        Some(CanvasPoint::new(230.0, 120.0))
    );
    assert_eq!(routes[0].points.first(), routes[1].points.last());
    assert_eq!(routes[0].points.last(), routes[1].points.first());
    let member_rect = CanvasRect::new(CanvasPoint::new(180.0, 120.0), CanvasSize::new(100.0, 60.0));
    for route in routes {
        assert!(
            route
                .points
                .iter()
                .all(|&point| frame_rect.contains_point(point))
        );
        for pair in route.points.windows(2) {
            assert_clear_segment(pair[0], pair[1], member_rect);
        }
    }
}

#[cfg(feature = "force")]
#[test]
fn force_shifts_movable_members_into_a_pinned_container_interior() {
    use jellyflow_layout::{ForceOptions, LayoutDirection};

    let (mut graph, [outer, inner], [a, b, c, out]) = compound_graph();
    let authored = CanvasPoint::new(900.0, 600.0);
    let size = CanvasSize::new(800.0, 600.0);
    let frame = graph.nodes.get_mut(&outer).unwrap();
    frame.pos = authored;
    frame.sizing = jellyflow::NodeSizing::fixed_size(size);
    graph.nodes.get_mut(&a).unwrap().pos = CanvasPoint::new(1000.0, 720.0);
    let mut force = ForceOptions::default();
    force.direction = LayoutDirection::RightToLeft;
    let options = LayoutRequest::new(LayoutAlgorithm::Force(force))
        .with_constraints(LayoutConstraints::default().with_pinned_nodes([outer, a]));
    let result = layout(&graph, &options).unwrap();
    assert_eq!(placed(&result, outer).pos, authored);
    assert_eq!(placed(&result, outer).size, size);
    assert!(!result.solved_containers.contains(&outer));
    assert_eq!(placed(&result, a).pos, graph.nodes[&a].pos);
    let padding = GroupPadding::default();
    for child in [inner, c] {
        let bounds = rect(&result, child);
        assert_encloses(rect(&result, outer), bounds);
        assert!(bounds.left() >= authored.x + padding.left);
        assert!(bounds.top() >= authored.y + padding.top);
    }
    assert_encloses(rect(&result, inner), rect(&result, a));
    assert_encloses(rect(&result, inner), rect(&result, b));
    assert_no_overlap(&result, [a, b, c, out]);
    graph.nodes.get_mut(&a).unwrap().pos = CanvasPoint::new(-100.0, 200.0);
    assert!(
        matches!(layout(&graph, &options), Err(LayoutError::AlgorithmFailed(message)) if message.contains(&a.to_string()))
    );
}

#[cfg(feature = "force")]
#[test]
fn force_uses_the_lowest_id_descendant_proxy_for_group_endpoint_edges() {
    let (mut graph, [outer, inner], [first, _, _, out]) = compound_graph();
    let edge = graph.add_edge(Edge::between_nodes(outer, out));
    let options = LayoutRequest::force();
    let compound = layout(&graph, &options).unwrap();
    graph.edges.get_mut(&edge).unwrap().source = first;
    let direct = layout(&graph, &options).unwrap();
    assert_eq!(compound.nodes, direct.nodes);
    assert_eq!(
        compound
            .edge_routes
            .iter()
            .find(|route| route.edge == edge)
            .unwrap()
            .points[0],
        placed(&compound, outer).center
    );
    let standalone = graph.add_node(frame(9));
    let nested = graph.add_node(frame(10).with_container(inner));
    for empty in [nested, standalone] {
        graph.edges.get_mut(&edge).unwrap().source = empty;
        let result = layout(&graph, &options).unwrap();
        let route = result
            .edge_routes
            .iter()
            .find(|route| route.edge == edge)
            .unwrap();
        assert_force_contacts(result.nodes.as_slice(), route, [empty, out]);
        assert!(!result.solved_containers.contains(&empty));
    }
}

#[cfg(feature = "force")]
#[test]
fn force_routes_to_a_collapsed_leaf_and_can_proxy_its_owning_group_to_it() {
    let mut graph: Graph = Graph::new();
    let outer = graph.add_node(frame(1));
    let folded = graph.add_node(
        frame(2)
            .with_container(outer)
            .with_container_collapsed(true),
    );
    let hidden = graph.add_node(node(3, 60.0, 50.0).with_container(folded));
    let empty = graph.add_node(frame(4).with_container(outer));
    let other = graph.add_node(node(5, 90.0, 70.0));
    let edges = [(hidden, other), (empty, other), (outer, other)]
        .map(|(from, to)| graph.add_edge(Edge::between_nodes(from, to)));
    let mut view = jellyflow::CanvasView::new();
    view.sync_graph(&graph);
    let geometry = LayoutGeometry::from_view(&graph, &view);
    let request = LayoutRequest::force()
        .with_geometry(geometry)
        .with_scope(LayoutScope::nodes([outer, folded, empty, other]));
    let result = layout(&GraphStore::new(graph), &request).unwrap();
    assert_eq!(result.nodes.len(), 4);
    assert_eq!(
        result.solved_containers.iter().copied().collect::<Vec<_>>(),
        [outer]
    );
    for (edge, from) in edges.into_iter().zip([folded, empty, outer]) {
        let route = result
            .edge_routes
            .iter()
            .find(|route| route.edge == edge)
            .unwrap();
        assert_force_contacts(result.nodes.as_slice(), route, [from, other]);
    }
}

#[cfg(feature = "force")]
fn assert_force_contacts(
    nodes: &[LayoutNodePosition],
    route: &jellyflow_layout::LayoutEdgeRoute,
    endpoints: [NodeId; 2],
) {
    assert_eq!(route.points.len(), 2);
    for (&point, id) in route.points.iter().zip(endpoints) {
        let center = nodes
            .iter()
            .find(|placement| placement.node == id)
            .unwrap()
            .center;
        assert!(
            (point - center).length() < 1e-3,
            "{point:?} should be at {center:?}"
        );
    }
}

#[test]
fn stress_flextree_5000_variable_height_nodes_bilateral_zero_overlaps() {
    let mut graph: Graph = Graph::new();
    let mut ids = Vec::with_capacity(5_000);
    let root = graph.add_node(node(0, 260.0, 96.0));
    ids.push(root);

    for idx in 1..5_000_u64 {
        let parent = ids[((idx - 1) / 4) as usize];
        let w = 180.0 + ((idx * 37) % 120) as f32;
        let h = 64.0 + ((idx * 53) % 156) as f32;
        let mut n = node(idx, w, h);
        n.branch_parent = Some(parent);
        n.sibling_order = idx as i64;
        ids.push(graph.add_node(n));
    }

    let options = LayoutRequest::tree(TreeMode::Bilateral)
        .with_constraints(LayoutConstraints::default().with_anchor_node(root));
    let result = layout(&graph, &options).expect("5,000-node FlexTree must succeed");
    assert_eq!(result.nodes.len(), 5_000);
    assert_eq!(
        placed(&result, root).pos,
        graph.nodes[&root].pos,
        "anchored root must stay fixed"
    );

    // Spatial grid bucket sweep verifies ZERO overlaps across all 5,000 variable-height cards!
    let mut buckets: BTreeMap<(i32, i32), Vec<(usize, jellyflow::CanvasRect)>> = BTreeMap::new();
    let cell = 320.0_f32;
    for (i, placed_node) in result.nodes.iter().enumerate() {
        let r = rect(&result, placed_node.node);
        assert!(r.is_finite(), "non-finite FlexTree rect for node {i}");
        let min_x = (r.left() / cell).floor() as i32;
        let max_x = (r.right() / cell).floor() as i32;
        let min_y = (r.top() / cell).floor() as i32;
        let max_y = (r.bottom() / cell).floor() as i32;
        for bx in min_x..=max_x {
            for by in min_y..=max_y {
                let bucket = buckets.entry((bx, by)).or_default();
                for &(other_i, other_r) in bucket.iter() {
                    if other_i != i {
                        let overlaps = r.left() + 0.5 < other_r.right()
                            && r.right() - 0.5 > other_r.left()
                            && r.top() + 0.5 < other_r.bottom()
                            && r.bottom() - 0.5 > other_r.top();
                        assert!(
                            !overlaps,
                            "5,000-node FlexTree overlap between {i} ({r:?}) and {other_i} ({other_r:?})"
                        );
                    }
                }
                bucket.push((i, r));
            }
        }
    }
}

#[cfg(feature = "shoal")]
#[test]
fn stress_shoal_120_node_multi_container_port_ratio_dag() {
    use jellyflow::{CanvasView, EdgeAnchor, HandlePosition, Port, PortDirection};

    let mut graph: Graph = Graph::new();
    let mut groups = Vec::new();
    for g in 0..4_u64 {
        groups.push(graph.add_node(frame(1000 + g)));
    }

    let mut stage_nodes: Vec<Vec<(jellyflow::NodeId, jellyflow::PortId, jellyflow::PortId)>> =
        vec![Vec::new(); 8];
    for rank in 0..8_usize {
        for row in 0..15_usize {
            let idx = (rank * 15 + row) as u64;
            let mut n = node(idx, 184.0, 92.0 + ((idx * 17) % 44) as f32);
            if rank < 4 {
                n.container = Some(groups[rank % 2]);
            } else if rank < 7 {
                n.container = Some(groups[2 + (rank % 2)]);
            }
            let nid = graph.add_node(n);
            let mut p_in = Port::new(nid, "in", PortDirection::In);
            p_in.side = Some(HandlePosition::Left);
            let mut p_out = Port::new(nid, "out", PortDirection::Out);
            p_out.side = Some(HandlePosition::Right);
            let pid_in = graph.add_port(p_in);
            let pid_out = graph.add_port(p_out);
            stage_nodes[rank].push((nid, pid_in, pid_out));
        }
    }

    for rank in 0..7_usize {
        for row in 0..15_usize {
            let (src, _, src_out) = stage_nodes[rank][row];
            let (dst1, dst1_in, _) = stage_nodes[rank + 1][row];
            graph.add_edge(Edge::between_ports(src, src_out, dst1, dst1_in));
            if row + 1 < 15 && (rank + row) % 3 == 0 {
                let (dst2, dst2_in, _) = stage_nodes[rank + 1][row + 1];
                let _ = EdgeAnchor::Port(dst2_in);
                graph.add_edge(Edge::between_ports(src, src_out, dst2, dst2_in));
            }
        }
    }

    let mut view = CanvasView::new();
    view.sync_graph(&graph);
    let opts = shader_graph_request(&graph, &view);
    let result = layout(&graph, &opts).expect("120-node multi-container Shoal DAG must succeed");
    assert_eq!(result.nodes.len(), 124);

    let leaf_ids: Vec<_> = stage_nodes
        .iter()
        .flat_map(|col| col.iter().map(|(id, _, _)| *id))
        .collect();
    for &id in &leaf_ids {
        assert!(rect(&result, id).is_finite());
    }
    assert_no_overlap(&result, leaf_ids);
    for &gid in &groups {
        let g_rect = rect(&result, gid);
        assert!(g_rect.is_finite());
        for (&nid, n) in &graph.nodes {
            if n.container == Some(gid) {
                assert_encloses(g_rect, rect(&result, nid));
            }
        }
    }
}

#[cfg(feature = "shoal")]
fn shader_graph_request(
    source: &impl jellyflow::GraphSource,
    view: &jellyflow::CanvasView,
) -> LayoutRequest {
    let mut shoal = jellyflow_layout::ShoalOptions::default();
    shoal.spacing = jellyflow_layout::LayoutSpacing {
        nodesep: 32.0,
        ranksep: 72.0,
        edgesep: 20.0,
    };
    LayoutRequest::new(LayoutAlgorithm::Shoal(shoal))
        .with_geometry(LayoutGeometry::from_view(source, view))
}

#[cfg(feature = "shoal")]
#[test]
fn into_changes_deduplicates_and_hugs_compound_frames_symmetrically() {
    use jellyflow::{CanvasView, GraphChange, NodeSizing, Port, PortDirection};

    let mut graph: Graph = Graph::new();
    let mut frame = Node::new("group", CanvasPoint::new(0.0, 0.0), ())
        .with_fixed_size(CanvasSize::new(500.0, 300.0));
    frame.is_container = true;
    let fid = graph.add_node(frame);

    let mut a = Node::new("n", CanvasPoint::new(20.0, 40.0), ())
        .with_fixed_size(CanvasSize::new(150.0, 80.0));
    a.container = Some(fid);
    let aid = graph.add_node(a);

    let mut b = Node::new("n", CanvasPoint::new(260.0, 40.0), ())
        .with_fixed_size(CanvasSize::new(150.0, 80.0));
    b.container = Some(fid);
    let bid = graph.add_node(b);

    let out_a = graph.add_port(Port::new(aid, "out", PortDirection::Out));
    let in_b = graph.add_port(Port::new(bid, "in", PortDirection::In));
    graph.add_edge(Edge::between_ports(aid, out_a, bid, in_b));

    let mut store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.sync_graph(&store);

    let opts = shader_graph_request(&store, &view);
    let pad = GroupPadding::default();
    let fit = ContainerFitOptions::new(ContainerFitMode::Tight, pad);
    let res = layout(&store, &opts).expect("Shoal DAG should succeed");
    let changes = res.into_changes(
        &store,
        &LayoutApplyOptions::fitted(&opts.geometry, fit.clone()).with_edge_routes(true),
    );

    // Exactly one `MoveNodes` (with unique node IDs) and at most one `ResizeNode` per frame.
    let move_batches = changes
        .iter()
        .filter(|c| matches!(c, GraphChange::MoveNodes(_)))
        .count();
    let frame_resizes = changes
        .iter()
        .filter(|c| matches!(c, GraphChange::ResizeNode { node, .. } if *node == fid))
        .count();
    assert_eq!(move_batches, 1);
    assert!(frame_resizes <= 1);
    if let GraphChange::MoveNodes(pairs) = &changes[0] {
        let unique: std::collections::BTreeSet<_> = pairs.iter().map(|(id, _)| *id).collect();
        assert_eq!(unique.len(), pairs.len(), "no duplicate node moves");
    }

    assert!(store.apply_changes(&changes).unwrap().changed);
    let g = store.graph();
    let fa = g.nodes[&aid].pos;
    let fb = g.nodes[&bid].pos;
    let ff = &g.nodes[&fid];
    let min_x = fa.x.min(fb.x);
    let max_x = (fa.x + 150.0).max(fb.x + 150.0);
    let min_y = fa.y.min(fb.y);
    let max_y = (fa.y + 80.0).max(fb.y + 80.0);
    assert!((ff.pos.x - (min_x - pad.left)).abs() < 0.5);
    assert!((ff.pos.y - (min_y - pad.top)).abs() < 0.5);
    assert_eq!(
        ff.sizing,
        NodeSizing::fixed(
            (max_x - min_x) + pad.left + pad.right,
            (max_y - min_y) + pad.top + pad.bottom,
        )
    );

    // Running a second pass with the same options is 100% idempotent.
    view.sync_graph(&store);
    let opts2 = shader_graph_request(&store, &view);
    let res2 = layout(&store, &opts2).expect("second Shoal DAG");
    let changes2 = res2.into_changes(
        &store,
        &LayoutApplyOptions::fitted(&opts2.geometry, fit).with_edge_routes(true),
    );
    assert!(
        changes2.is_empty(),
        "second pass must be a no-op: {changes2:?}"
    );
}

#[cfg(feature = "shoal")]
#[test]
fn layout_constraints_group_padding_is_honored_and_validated() {
    let mut graph: Graph = Graph::new();
    let mut frame = Node::new("group", CanvasPoint::new(0.0, 0.0), ())
        .with_fixed_size(CanvasSize::new(200.0, 120.0));
    frame.is_container = true;
    let fid = graph.add_node(frame);
    let mut child = Node::new("n", CanvasPoint::new(40.0, 40.0), ())
        .with_fixed_size(CanvasSize::new(100.0, 50.0));
    child.container = Some(fid);
    let cid = graph.add_node(child);

    let request = |padding| {
        LayoutRequest::shoal()
            .with_constraints(LayoutConstraints::default().with_group_padding(padding))
    };
    let tight = request(GroupPadding::new(10.0, 10.0, 10.0, 10.0));
    let wide = request(GroupPadding::new(60.0, 60.0, 60.0, 60.0));
    let r_tight = layout(&graph, &tight).expect("tight padding layout");
    let r_wide = layout(&graph, &wide).expect("wide padding layout");
    let tight_frame = rect(&r_tight, fid);
    let wide_frame = rect(&r_wide, fid);
    assert!(wide_frame.size.width > tight_frame.size.width + 50.0);
    assert!(wide_frame.size.height > tight_frame.size.height + 50.0);
    assert_encloses(wide_frame, rect(&r_wide, cid));

    let invalid = request(GroupPadding::new(-4.0, 10.0, 10.0, 10.0));
    assert!(matches!(
        layout(&graph, &invalid),
        Err(LayoutError::InvalidOptions(_))
    ));
}

#[test]
fn fit_containers_expand_only_preserves_manual_resize_and_expands_protruding_edges() {
    use jellyflow::{CanvasView, GraphChange, NodeSizing};

    let mut graph: Graph = Graph::new();
    let mut frame = Node::new("frame", CanvasPoint::new(0.0, 0.0), ())
        .with_fixed_size(CanvasSize::new(500.0, 400.0));
    frame.is_container = true;
    let fid = graph.add_node(frame);

    let mut child = Node::new("card", CanvasPoint::new(100.0, 100.0), ())
        .with_fixed_size(CanvasSize::new(120.0, 80.0));
    child.container = Some(fid);
    let cid = graph.add_node(child);

    let store = GraphStore::new(graph);
    let mut view = CanvasView::default();
    view.sync_graph(&store);
    let pad = GroupPadding::new(48.0, 24.0, 24.0, 24.0);
    let expand = ContainerFitOptions::new(ContainerFitMode::ExpandOnly, pad);
    let geometry = ContainerFitGeometry::from_view(&store, &view);

    // 1. Manually enlarged frame already encloses member + padding: ExpandOnly emits ZERO changes.
    let expand_noop = fit_containers(&store, &geometry, &expand);
    assert!(
        expand_noop.is_empty(),
        "ExpandOnly must never shrink a manually enlarged frame, got {expand_noop:?}"
    );

    // Tight mode still shrinks tightly around member + padding.
    let tight = fit_containers(
        &store,
        &geometry,
        &ContainerFitOptions::new(ContainerFitMode::Tight, pad),
    );
    assert!(
        tight
            .iter()
            .any(|c| matches!(c, GraphChange::ResizeNode { node, .. } if *node == fid)),
        "Tight mode must shrink the frame tightly: {tight:?}"
    );

    // 2. Moving the member past the right edge expands ONLY the right side; left/top/height stay intact.
    let moved_geometry =
        ContainerFitGeometry::after_moves(&store, &view, &[(cid, CanvasPoint::new(450.0, 100.0))]);
    let moved_changes = fit_containers(&store, &moved_geometry, &expand);
    assert!(
        !moved_changes
            .iter()
            .any(|c| matches!(c, GraphChange::MoveNodes(_))),
        "expanding only the right edge must not shift frame origin: {moved_changes:?}"
    );
    let resize = moved_changes.iter().find_map(|c| match c {
        GraphChange::ResizeNode { node, sizing } if *node == fid => Some(*sizing),
        _ => None,
    });
    // Expected right = 450 + 120 + 24 = 594, height stays 400 (not shrunk!).
    assert_eq!(resize, Some(NodeSizing::fixed(594.0, 400.0)));

    let opts = LayoutRequest::freeform()
        .with_geometry(LayoutGeometry::from_view(&store, &view))
        .with_constraints(LayoutConstraints::default().with_container_fit(expand));
    let result = layout(&store, &opts).expect("freeform layout");
    let fitted = result.into_changes(&store, &LayoutApplyOptions::geometry());
    assert!(
        !fitted
            .iter()
            .any(|c| matches!(c, GraphChange::ResizeNode { node, .. } if *node == fid)),
        "the request's ExpandOnly fit must preserve frame size: {fitted:?}"
    );
}
