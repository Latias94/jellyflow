use std::cell::Cell;

use jellyflow::{
    BranchLayoutMode, BranchSide, BranchSummary, CanvasPoint, CanvasRect, CanvasSize, CanvasView,
    Edge, EdgeFacts, EdgeId, Graph, GraphId, GraphIndexCapabilities, GraphRevisions, GraphSource,
    GraphStore, MeasurementKind, Node, NodeFacts, NodeId, Port, PortDirection, StoreError,
};
use jellyflow_layout::{
    BilateralBalancePolicy, LayoutAlgorithm, LayoutApplyOptions, LayoutBudget, LayoutError,
    LayoutGeometry, LayoutRequest, LayoutScope, RadialOptions, TreeMode, TreeOptions, TreeSource,
    layout,
};

struct Counted<'a> {
    source: &'a dyn GraphSource,
    caps: GraphIndexCapabilities,
    scans: Cell<usize>,
    lookups: Cell<usize>,
    children: Cell<usize>,
    edge_scans: Cell<usize>,
    edge_visits: Cell<usize>,
    incident: Cell<usize>,
    edge_lookups: Cell<usize>,
}

impl<'a> Counted<'a> {
    fn new(source: &'a dyn GraphSource) -> Self {
        Self {
            source,
            caps: source.index_capabilities(),
            scans: Cell::new(0),
            lookups: Cell::new(0),
            children: Cell::new(0),
            edge_scans: Cell::new(0),
            edge_visits: Cell::new(0),
            incident: Cell::new(0),
            edge_lookups: Cell::new(0),
        }
    }

    fn assert_no_edges(&self) {
        assert_eq!(
            (
                self.edge_scans.get(),
                self.incident.get(),
                self.edge_lookups.get()
            ),
            (0, 0, 0)
        );
    }
}

impl GraphSource for Counted<'_> {
    fn index_capabilities(&self) -> GraphIndexCapabilities {
        self.caps
    }
    fn node_count(&self) -> usize {
        self.source.node_count()
    }
    fn exact_node_count(&self) -> Option<usize> {
        self.source.exact_node_count()
    }
    fn exact_edge_count(&self) -> Option<usize> {
        self.source.exact_edge_count()
    }
    fn source_id(&self) -> GraphId {
        self.source.source_id()
    }
    fn revisions(&self) -> Option<GraphRevisions> {
        self.source.revisions()
    }
    fn node(&self, id: NodeId) -> Option<NodeFacts<'_>> {
        self.lookups.set(self.lookups.get() + 1);
        self.source.node(id)
    }
    fn for_each_node(&self, f: &mut dyn FnMut(NodeFacts<'_>)) {
        self.scans.set(self.scans.get() + 1);
        self.source.for_each_node(f);
    }
    fn for_each_branch_summary_child(&self, parent: NodeId, visit: &mut dyn FnMut(NodeId)) {
        self.source.for_each_branch_summary_child(parent, visit);
    }
    fn for_each_summary_for_target(&self, target: NodeId, visit: &mut dyn FnMut(NodeId)) {
        self.source.for_each_summary_for_target(target, visit);
    }
    fn for_each_branch_child(&self, parent: Option<NodeId>, f: &mut dyn FnMut(NodeId)) {
        assert!(self.caps.branch_children);
        self.children.set(self.children.get() + 1);
        self.source.for_each_branch_child(parent, f);
    }
    fn for_each_container_child(&self, parent: NodeId, f: &mut dyn FnMut(NodeId)) {
        assert!(self.caps.container_children);
        self.source.for_each_container_child(parent, f);
    }
    fn edge(&self, id: EdgeId) -> Option<EdgeFacts<'_>> {
        self.edge_lookups.set(self.edge_lookups.get() + 1);
        self.source.edge(id)
    }
    fn for_each_edge(&self, f: &mut dyn FnMut(EdgeFacts<'_>)) {
        self.edge_scans.set(self.edge_scans.get() + 1);
        self.source.for_each_edge(&mut |edge| {
            self.edge_visits.set(self.edge_visits.get() + 1);
            f(edge);
        });
    }
    fn for_each_node_edge(&self, node: NodeId, f: &mut dyn FnMut(EdgeId)) {
        assert!(self.caps.node_edges);
        self.incident.set(self.incident.get() + 1);
        self.source.for_each_node_edge(node, f);
    }
}

fn card(id: u64) -> Node {
    Node::new("card", CanvasPoint::default(), ()).with_id(NodeId::from_u64(id))
}

fn branch(root: NodeId) -> LayoutRequest {
    LayoutRequest::default().with_scope(LayoutScope::Branches(vec![root]))
}

#[test]
fn scoped_edge_projection_discovers_hidden_members_without_inventing_flow_parents() {
    let mut graph: Graph = Graph::new();
    let frame = graph.add_node(
        Node::container_frame(
            "folded",
            CanvasRect::new(CanvasPoint::default(), CanvasSize::new(180.0, 140.0)),
            (),
        )
        .with_id(NodeId::from_u64(1))
        .with_container_collapsed(true),
    );
    let nested = graph.add_node(
        card(5)
            .with_is_container(true)
            .with_container(frame)
            .with_container_collapsed(true),
    );
    let hidden = graph.add_node(card(2).with_container(nested));
    let other_hidden = graph.add_node(card(3).with_container(frame));
    let outside = graph.add_node(card(4));
    let edge = graph.add_edge(Edge::between_nodes(hidden, outside).with_id(EdgeId::from_u64(1)));
    graph.add_edge(Edge::between_nodes(hidden, other_hidden));
    graph.add_edge(Edge::between_nodes(frame, other_hidden));
    graph.add_edge(Edge::between_nodes(hidden, hidden));
    let native_loop =
        graph.add_edge(Edge::between_nodes(frame, frame).with_id(EdgeId::from_u64(2)));
    let store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    let geometry = LayoutGeometry::from_view(&store, &view);
    // The same projection also works with a caller-supplied visibility and proxy table.
    let manual = LayoutGeometry::default()
        .with_visible_nodes([frame, outside])
        .with_collapsed_containers(geometry.collapsed_containers.clone())
        .with_endpoint_proxies(geometry.endpoint_proxies.clone());
    let document = LayoutGeometry::default();
    for source in [store.graph() as &dyn GraphSource, &store] {
        for geometry in [&geometry, &manual, &document] {
            for scope in [
                LayoutScope::All,
                LayoutScope::nodes([frame, outside]),
                LayoutScope::Branches(vec![frame, outside]),
            ] {
                let scoped = !matches!(scope, LayoutScope::All);
                let request = LayoutRequest::tree(TreeMode::Right)
                    .with_geometry(geometry.clone())
                    .with_scope(scope);
                let branch = layout(source, &request).unwrap();
                let mut fallback = request;
                fallback.algorithm = LayoutAlgorithm::Tree(
                    TreeOptions::new(TreeMode::Right)
                        .with_source(TreeSource::BranchWithFlowFallback),
                );
                let counted = Counted::new(source);
                let result = layout(&counted, &fallback).unwrap();
                assert_eq!(branch.nodes, result.nodes);
                assert_eq!(
                    result
                        .edge_routes
                        .iter()
                        .map(|route| route.edge)
                        .collect::<std::collections::BTreeSet<_>>(),
                    [edge, native_loop].into_iter().collect()
                );
                let centers = result
                    .nodes
                    .iter()
                    .map(|p| (p.node, p.center))
                    .collect::<std::collections::BTreeMap<_, _>>();
                let route = result
                    .edge_routes
                    .iter()
                    .find(|route| route.edge == edge)
                    .unwrap();
                assert_eq!(route.points, [centers[&frame], centers[&outside]]);
                if scoped && counted.caps.node_edges {
                    assert_eq!(counted.edge_scans.get(), 0);
                    assert_eq!(counted.incident.get(), 5);
                }
            }
        }
    }
}

#[test]
fn hierarchy_skips_all_edge_apis_and_partial_indexes_dispatch_independently() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(card(1));
    let child = graph.add_node(card(2).with_branch_parent(root, 0));
    let outside = graph.add_node(card(3));
    let visible = graph.add_edge(Edge::between_nodes(root, child));
    let hidden = graph.add_edge(Edge::between_nodes(child, root));
    graph.edges.get_mut(&hidden).unwrap().hidden = true;
    graph.add_edge(Edge::between_nodes(root, outside));
    let store = GraphStore::new(graph);
    for source in [store.graph() as &dyn GraphSource, &store] {
        for request in [LayoutRequest::default(), LayoutRequest::radial()] {
            let counted = Counted::new(source);
            for scope in [LayoutScope::All, LayoutScope::Branches(vec![root])] {
                let result = layout(
                    &counted,
                    &request.clone().with_scope(scope).with_edge_routes(false),
                )
                .unwrap();
                assert!(result.edge_routes.is_empty());
                counted.assert_no_edges();
            }
        }
    }
    for branch_children in [true, false] {
        for node_edges in [true, false] {
            let mut counted = Counted::new(if !branch_children && !node_edges {
                store.graph()
            } else {
                &store as &dyn GraphSource
            });
            counted.caps.branch_children = branch_children;
            counted.caps.node_edges = node_edges;
            let result = layout(&counted, &branch(root)).unwrap();
            assert_eq!(result.edge_routes.len(), 1);
            assert_eq!(result.edge_routes[0].edge, visible);
            assert_eq!(counted.scans.get(), usize::from(!branch_children));
            assert_eq!(counted.children.get(), if branch_children { 2 } else { 0 });
            assert_eq!(counted.incident.get(), if node_edges { 2 } else { 0 });
            assert_eq!(counted.edge_scans.get(), usize::from(!node_edges));
            assert_eq!(counted.edge_visits.get(), if node_edges { 0 } else { 3 });
        }
    }
}

#[test]
fn disabling_routes_keeps_solver_topology_and_placement() {
    let mut graph: Graph = Graph::new();
    let first = graph.add_node(card(1));
    let last = graph.add_node(card(2));
    graph.add_edge(Edge::between_nodes(first, last));
    let fallback = TreeSource::BranchWithFlowFallback;
    for request in [
        LayoutRequest::new(LayoutAlgorithm::Tree(
            TreeOptions::default().with_source(fallback),
        )),
        LayoutRequest::new(LayoutAlgorithm::Radial(
            RadialOptions::default().with_source(fallback),
        )),
        LayoutRequest::freeform(),
        #[cfg(feature = "shoal")]
        LayoutRequest::shoal(),
        #[cfg(feature = "shoal")]
        LayoutRequest::grid(),
        #[cfg(feature = "dagre")]
        LayoutRequest::dagre(),
        #[cfg(feature = "force")]
        LayoutRequest::force(),
    ] {
        let expected = layout(&graph, &request).unwrap();
        assert!(!expected.edge_routes.is_empty());
        let counted = Counted::new(&graph);
        let actual = layout(&counted, &request.with_edge_routes(false)).unwrap();
        assert!(actual.edge_routes.is_empty());
        assert_eq!(actual.nodes, expected.nodes);
        assert_eq!(counted.edge_visits.get(), 1);
    }
}

#[test]
fn indexed_summary_edit_expands_only_the_affected_component() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(card(1));
    let target = graph.add_node(card(2).with_branch_parent(root, 0));
    let owner = graph.add_node(card(3));
    for id in 4..=5000 {
        graph.add_node(card(id));
    }
    let mut store = GraphStore::new(graph);
    store
        .try_transaction::<_, StoreError>(|tx| {
            tx.set_branch_summary(owner, Some(jellyflow::BranchSummary::new(root, [target])))?;
            let source = tx.as_source();
            let counted = Counted::new(&source);
            let result = layout(&counted, &branch(target).with_edge_routes(false)).unwrap();
            assert_eq!(result.nodes.len(), 3);
            assert_eq!(counted.scans.get(), 0);
            assert!(counted.lookups.get() < 12);
            Ok(())
        })
        .unwrap();
}

#[test]
fn indexed_scope_is_local_even_inside_a_transaction() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(card(1));
    graph.add_node(card(2).with_branch_parent(root, 0));
    for i in 3..1003 {
        graph.add_node(card(i));
    }
    let mut store = GraphStore::new(graph);
    let check = |source: &dyn GraphSource, count| {
        let counted = Counted::new(source);
        let request = branch(root)
            .with_edge_routes(false)
            .with_budget(LayoutBudget::steps(100));
        assert_eq!(layout(&counted, &request).unwrap().nodes.len(), count);
        assert_eq!(counted.scans.get(), 0);
        assert_eq!(counted.children.get(), count);
        assert_eq!(counted.lookups.get(), count + 1);
        counted.assert_no_edges();
    };
    check(&store, 2);
    store
        .try_transaction::<_, StoreError>(|tx| {
            tx.add_node_with_ports(card(1003).with_branch_parent(root, 1), [])?;
            check(&tx.as_source(), 3);
            Ok(())
        })
        .unwrap();
}

#[test]
fn indexed_cycles_and_missing_roots_are_bounded() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(card(1).with_branch_parent(NodeId::from_u64(2), 0));
    graph.add_node(card(2).with_branch_parent(root, 0));
    let store = GraphStore::new(graph);
    let counted = Counted::new(&store);
    assert!(
        layout(&counted, &branch(NodeId::from_u64(99)))
            .unwrap()
            .nodes
            .is_empty()
    );
    assert!(
        matches!(layout(&counted, &branch(root).with_budget(LayoutBudget::steps(100))), Err(LayoutError::AlgorithmFailed(message)) if message.contains("cycle"))
    );
    assert_eq!(counted.children.get(), 2);
    assert_eq!(
        layout(&counted, &branch(root).with_budget(LayoutBudget::steps(2))),
        Err(LayoutError::WorkBudgetExceeded)
    );
}

#[test]
fn transaction_uses_canonical_sizes_without_window_folds() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(card(1));
    let folded = graph.add_node(card(2).with_branch_parent(root, 0));
    let port = graph.add_port(Port::new(root, "out", PortDirection::Out));
    let mut store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    let size = CanvasSize::new(360.0, 73.0);
    assert!(view.set_node_geometry(
        &store,
        folded,
        CanvasRect::new(CanvasPoint::default(), size),
        None,
        MeasurementKind::Canonical
    ));
    assert!(view.set_view_collapsed(&store, root, Some(true)));
    let sizes = LayoutGeometry::sizes_from_view(&view);
    assert!(sizes.visible_nodes.is_none());
    assert_eq!(sizes.default_node_size, view.default_node_size());
    let req = branch(root).with_geometry(sizes).with_edge_routes(false);
    store
        .try_transaction(|tx| -> Result<(), Box<dyn std::error::Error>> {
            let added = tx.add_node_with_ports(card(3).with_branch_parent(folded, 0), [])?;
            let mut ports = Vec::new();
            tx.as_source()
                .for_each_port(&mut |p| ports.push((p.node, p.id)));
            assert_eq!(ports, [(root, port)]);
            let result = layout(&tx.as_source(), &req)?;
            assert_eq!(result.nodes.len(), 3);
            assert_eq!(
                result.nodes.iter().find(|n| n.node == folded).unwrap().size,
                size
            );
            tx.apply_changes(
                &result.into_changes(&tx.as_source(), &LayoutApplyOptions::moves_only()),
            )?;
            assert!(
                tx.as_source().node(added).unwrap().pos.x
                    > tx.as_source().node(folded).unwrap().pos.x
            );
            Ok(())
        })
        .unwrap();
}

#[test]
fn five_thousand_node_five_ary_tree_has_linear_access_and_identical_placements() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(card(1));
    for i in 2..=5000 {
        let parent = NodeId::from_u64((i - 2) / 5 + 1);
        let mut node = card(i).with_branch_parent(parent, i as i64);
        if i % 7 == 0 {
            node.branch_layout = Some(BranchLayoutMode::TopDown);
        }
        let id = graph.add_node(node);
        graph.add_edge(Edge::between_nodes(parent, id));
    }
    let req = LayoutRequest::tree(TreeMode::Bilateral)
        .with_scope(LayoutScope::Branches(vec![root]))
        .with_edge_routes(false)
        .with_budget(LayoutBudget::steps(5000 * 25));
    let solve = |source: &dyn GraphSource| {
        let counted = Counted::new(source);
        let result = layout(&counted, &req).unwrap();
        assert_eq!(result.nodes.len(), 5000);
        assert_eq!(
            counted.scans.get(),
            usize::from(!counted.caps.branch_children)
        );
        assert_eq!(
            counted.children.get(),
            if counted.caps.branch_children {
                5000
            } else {
                0
            }
        );
        assert_eq!(counted.lookups.get(), 5001);
        counted.assert_no_edges();
        result
    };
    let expected = solve(&graph);
    let mut store = GraphStore::new(graph);
    assert_eq!(solve(&store), expected);
    store
        .try_transaction::<_, StoreError>(|tx| {
            assert_eq!(solve(&tx.as_source()), expected);
            Ok(())
        })
        .unwrap();
}

#[test]
fn indexed_wide_star_exhausts_budget_before_expanding_any_child() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(card(1));
    for i in 2..=5001 {
        graph.add_node(card(i).with_branch_parent(root, i as i64));
    }
    let store = GraphStore::new(graph);
    let source = Counted::new(&store);
    let req = branch(root).with_budget(LayoutBudget::steps(8));
    assert_eq!(layout(&source, &req), Err(LayoutError::WorkBudgetExceeded));
    assert_eq!(source.children.get(), 1);
    assert_eq!(source.lookups.get(), 1);
}

#[test]
fn duplicate_roots_and_children_are_only_enqueued_once() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(card(1));
    let child = graph.add_node(card(2).with_branch_parent(root, 0));
    let store = GraphStore::new(graph);
    let source = Counted::new(&store);
    let req = LayoutRequest::default()
        .with_scope(LayoutScope::Branches([root, child].repeat(1000)))
        .with_budget(LayoutBudget::steps(2000 + 40));
    assert_eq!(
        layout(&source, &req).unwrap(),
        layout(&store, &branch(root)).unwrap()
    );
    assert_eq!(source.children.get(), 2);
    assert_eq!(source.lookups.get(), 4);
}

#[test]
fn scoped_roots_share_the_ancestor_walk_and_charge_it_to_the_budget() {
    let mut graph: Graph = Graph::new();
    let mut parent = graph.add_node(card(1).with_branch_layout(BranchLayoutMode::TopDown));
    for i in 2..=100 {
        parent = graph.add_node(card(i).with_branch_parent(parent, 0));
    }
    let roots: Vec<_> = (101..=110)
        .map(|i| graph.add_node(card(i).with_branch_parent(parent, i as i64)))
        .collect();
    let source = Counted::new(&graph);
    let req = LayoutRequest::default()
        .with_scope(LayoutScope::nodes(roots))
        .with_edge_routes(false);
    let result = layout(&source, &req).unwrap();
    assert_eq!(result.nodes.len(), 10);
    // One lookup per scoped node, one shared chain, then a single hop per sibling.
    assert!(source.lookups.get() <= 119);
    assert_eq!(source.scans.get(), 0);
    assert_eq!(
        layout(&source, &req.with_budget(LayoutBudget::steps(90))),
        Err(LayoutError::WorkBudgetExceeded)
    );
}

#[test]
fn branch_roots_share_the_ancestor_walk_only_promoting_summary_dependencies() {
    let mut graph: Graph = Graph::new();
    let mut parent = graph.add_node(card(1));
    for i in 2..=100 {
        parent = graph.add_node(card(i).with_branch_parent(parent, 0));
    }
    let leaves: Vec<_> = (101..=200)
        .map(|i| graph.add_node(card(i).with_branch_parent(parent, i as i64)))
        .collect();
    graph.add_node(card(201).with_branch_summary(BranchSummary::new(parent, [leaves[0]])));
    let store = GraphStore::new(graph);
    for base in [store.graph() as &dyn GraphSource, &store] {
        let source = Counted::new(base);
        let request = LayoutRequest::default()
            .with_scope(LayoutScope::Branches(leaves[1..].to_vec()))
            .with_edge_routes(false);
        let result = layout(&source, &request).unwrap();
        assert_eq!(result.nodes.len(), 99);
        assert!(source.lookups.get() < 600);
        assert_eq!(layout(base, &branch(leaves[0])).unwrap().nodes.len(), 201);
    }
}

#[test]
fn summary_projection_charges_targets_before_reading_more_nodes() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(card(1));
    let targets: Vec<_> = (3..=102)
        .map(|i| graph.add_node(card(i).with_branch_parent(root, i as i64)))
        .collect();
    let owner =
        graph.add_node(card(2).with_branch_summary(BranchSummary::new(root, targets.clone())));
    let source = Counted::new(&graph);
    let request = LayoutRequest::default()
        .with_scope(LayoutScope::nodes([owner, targets[0]]))
        .with_budget(LayoutBudget::steps(10));
    assert_eq!(
        layout(&source, &request),
        Err(LayoutError::WorkBudgetExceeded)
    );
    assert_eq!(source.lookups.get(), 1);
}

fn summary_group() -> (Graph, [NodeId; 5]) {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(card(1));
    let first = graph.add_node(card(2).with_branch_parent(root, 0));
    let a = graph.add_node(
        card(3)
            .with_branch_parent(root, 1)
            .with_branch_side(BranchSide::Right),
    );
    let b = graph.add_node(
        card(4)
            .with_branch_parent(root, 2)
            .with_branch_side(BranchSide::Right),
    );
    let owner = graph.add_node(card(5).with_branch_summary(BranchSummary::new(root, [a, b])));
    (graph, [root, first, a, b, owner])
}

#[test]
fn persisting_rebalanced_wings_moves_the_range_in_one_transaction() {
    let (graph, [_, _, a, b, owner]) = summary_group();
    let mut store = GraphStore::new(graph.clone());
    let request = LayoutRequest::new(LayoutAlgorithm::Tree(
        TreeOptions::new(TreeMode::Bilateral)
            .with_balance_policy(BilateralBalancePolicy::RebalanceAll),
    ));
    let result = layout(&store, &request).unwrap();
    for id in [a, b, owner] {
        assert_eq!(result.resolved_sides[&id], BranchSide::Left);
    }
    let changes = result.into_changes(
        &store,
        &LayoutApplyOptions::geometry().with_persist_resolved_sides(true),
    );
    store.transaction(|tx| tx.apply_changes(&changes)).unwrap();
    store.graph().validate().unwrap();
    for id in [a, b] {
        assert_eq!(store.node(id).unwrap().branch_side, BranchSide::Left);
    }
    assert_eq!(
        store.graph().nodes[&owner].branch_summary,
        graph.nodes[&owner].branch_summary
    );
    assert!(store.undo());
    store.graph().validate().unwrap();
    assert_eq!(store.graph(), &graph);
    assert!(!store.undo());
}

#[test]
fn locked_summary_constrains_its_targets_and_rejects_conflicts() {
    let (mut graph, [_, first, a, b, owner]) = summary_group();
    let summary = graph.nodes.get_mut(&owner).unwrap();
    summary.branch_side = BranchSide::Left;
    summary.branch_side_locked = true;
    let request = LayoutRequest::new(LayoutAlgorithm::Tree(
        TreeOptions::new(TreeMode::Bilateral)
            .with_balance_policy(BilateralBalancePolicy::RebalanceUnlocked),
    ));
    let sibling = graph.nodes.get_mut(&first).unwrap();
    sibling.branch_side = BranchSide::Left;
    sibling.branch_side_locked = true;
    let result = layout(&graph, &request).unwrap();
    for id in [a, b, owner] {
        assert_eq!(result.resolved_sides[&id], BranchSide::Left);
    }
    graph.nodes.get_mut(&a).unwrap().branch_side_locked = true;
    assert!(matches!(
        layout(&graph, &request),
        Err(LayoutError::InvalidOptions(_))
    ));
}

#[test]
fn summaries_clear_the_outer_radial_ring_and_leave_outline_rows_indented() {
    let (mut graph, [root, first, a, b, owner]) = summary_group();
    let leaf = graph.add_node(card(6).with_branch_parent(a, 0));
    let radial = layout(&graph, &LayoutRequest::radial()).unwrap();
    let center = |id| radial.nodes.iter().find(|n| n.node == id).unwrap().center;
    let radius = |id| {
        let v = center(id) - center(root);
        v.x.hypot(v.y)
    };
    assert!(radius(leaf) > radius(a));
    assert!(radius(owner) > radius(leaf));
    let options = TreeOptions::new(TreeMode::IndentOutline).with_gaps(20., 30.);
    let outline = layout(&graph, &LayoutRequest::new(LayoutAlgorithm::Tree(options))).unwrap();
    let p = |id| outline.nodes.iter().find(|n| n.node == id).unwrap().center;
    for child in [first, a, b] {
        assert_eq!(p(child).x, p(root).x + 30.);
    }
    assert_eq!(p(leaf).x, p(a).x + 30.);
    for pair in [root, first, a, leaf, b].windows(2) {
        assert!(p(pair[0]).y < p(pair[1]).y);
    }
    assert!(p(owner).x > p(leaf).x);
    assert_eq!(p(owner).y, (p(a).y + p(b).y) * 0.5);
}

#[test]
fn missing_branch_roots_are_charged_once_and_before_lookup() {
    let store: GraphStore = GraphStore::new(Graph::new());
    let source = Counted::new(&store);
    let missing = NodeId::from_u64(77);
    let request = LayoutRequest::default().with_scope(LayoutScope::Branches(vec![missing; 100]));
    layout(&source, &request).unwrap();
    assert_eq!(source.lookups.get(), 1);
    let source = Counted::new(&store);
    let request = LayoutRequest::default()
        .with_scope(LayoutScope::Branches(
            (1..100).map(NodeId::from_u64).collect(),
        ))
        .with_budget(LayoutBudget::steps(3));
    assert_eq!(
        layout(&source, &request),
        Err(LayoutError::WorkBudgetExceeded)
    );
    assert!(source.lookups.get() <= 3);
}

#[test]
fn non_hierarchical_algorithms_keep_branch_scope_local() {
    let (graph, [_, _, a, _, _]) = summary_group();
    let assert_local = |request: LayoutRequest| {
        let result = layout(&graph, &request.with_scope(LayoutScope::Branches(vec![a]))).unwrap();
        assert_eq!(result.nodes.iter().map(|n| n.node).collect::<Vec<_>>(), [a]);
    };
    assert_local(LayoutRequest::freeform());
    #[cfg(feature = "shoal")]
    {
        assert_local(LayoutRequest::grid());
        assert_local(LayoutRequest::shoal());
    }
}

#[test]
fn hidden_targets_and_hidden_locked_owners_constrain_visible_members() {
    let (mut graph, [root, _, a, b, owner]) = summary_group();
    let request = LayoutRequest::new(LayoutAlgorithm::Tree(
        TreeOptions::new(TreeMode::Bilateral)
            .with_balance_policy(BilateralBalancePolicy::RebalanceUnlocked),
    ));
    graph.nodes.get_mut(&b).unwrap().branch_side = BranchSide::Auto;
    for locked in [a, owner] {
        for id in [a, owner] {
            let node = graph.nodes.get_mut(&id).unwrap();
            node.hidden = id == locked;
            node.branch_side_locked = id == locked;
            node.branch_side = if id == locked {
                BranchSide::Left
            } else {
                BranchSide::Auto
            };
        }
        let mut store = GraphStore::new(graph.clone());
        for scope in [LayoutScope::All, LayoutScope::nodes([root, b])] {
            let result = layout(&store, &request.clone().with_scope(scope)).unwrap();
            assert_eq!(result.resolved_sides[&b], BranchSide::Left);
        }
        let changes = layout(&store, &request).unwrap().into_changes(
            &store,
            &LayoutApplyOptions::geometry().with_persist_resolved_sides(true),
        );
        assert!(
            !changes
                .iter()
                .any(|change| matches!(change, jellyflow::GraphChange::SetBranchSummary { .. }))
        );
        store.apply_changes(&changes).unwrap();
        store.graph().validate().unwrap();
    }
}

#[test]
fn interleaved_siblings_obey_document_order_and_opposite_wings() {
    let (mut graph, [root, gap, a, b, owner]) = summary_group();
    for id in [gap, a, b] {
        let node = graph.nodes.get_mut(&id).unwrap();
        node.sibling_order = if id == a {
            0
        } else if id == gap {
            1
        } else {
            2
        };
        node.branch_side = if id == gap {
            BranchSide::Right
        } else {
            BranchSide::Left
        };
    }
    graph.validate().unwrap();
    for mode in [
        TreeMode::Right,
        TreeMode::Left,
        TreeMode::TopDown,
        TreeMode::BottomUp,
    ] {
        let result = layout(&graph, &LayoutRequest::tree(mode)).unwrap();
        let axis = |id| {
            let p = result.nodes.iter().find(|n| n.node == id).unwrap().center;
            if matches!(mode, TreeMode::TopDown | TreeMode::BottomUp) {
                p.x
            } else {
                p.y
            }
        };
        assert!(axis(a) < axis(gap) && axis(gap) < axis(b));
    }
    let request = LayoutRequest::new(LayoutAlgorithm::Tree(
        TreeOptions::new(TreeMode::Bilateral)
            .with_balance_policy(BilateralBalancePolicy::RebalanceAll),
    ));
    let mut store = GraphStore::new(graph.clone());
    let result = layout(&store, &request).unwrap();
    assert_eq!(result.resolved_sides[&a], result.resolved_sides[&b]);
    assert_ne!(result.resolved_sides[&a], result.resolved_sides[&gap]);
    let changes = result.into_changes(
        &store,
        &LayoutApplyOptions::geometry().with_persist_resolved_sides(true),
    );
    store.apply_changes(&changes).unwrap();
    store.graph().validate().unwrap();
    assert_eq!(
        store.graph().nodes[&owner].branch_summary,
        Some(BranchSummary::new(root, [a, b]))
    );
    for id in [gap, a] {
        let node = graph.nodes.get_mut(&id).unwrap();
        node.branch_side = BranchSide::Left;
        node.branch_side_locked = true;
    }
    assert!(matches!(
        layout(&graph, &request),
        Err(LayoutError::InvalidOptions(_))
    ));
}

#[test]
fn outline_reserves_tall_subtrees_and_reuses_disjoint_columns() {
    let (mut graph, [root, first, _, b, owner]) = summary_group();
    let earlier = graph.add_node(card(6).with_branch_summary(BranchSummary::new(root, [first])));
    for id in 7..12 {
        graph.add_node(card(id).with_branch_parent(earlier, id as i64));
    }
    let result = layout(&graph, &LayoutRequest::tree(TreeMode::IndentOutline)).unwrap();
    let at = |id| result.nodes.iter().find(|n| n.node == id).unwrap();
    assert_eq!(at(earlier).center.x, at(owner).center.x);
    let last = at(NodeId::from_u64(11));
    assert!(
        last.center.y + last.size.height * 0.5 < at(owner).center.y - at(owner).size.height * 0.5
    );
    assert!(last.center.y < at(b).center.y);
}

#[test]
fn scoped_auto_uses_resolved_centers_and_origins() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(
        card(1)
            .with_fixed_size(CanvasSize::new(440., 60.))
            .with_branch_layout(BranchLayoutMode::Bilateral),
    );
    let child = graph.add_node(
        card(2)
            .with_branch_parent(root, 0)
            .with_origin((1., 0.5))
            .with_fixed_size(CanvasSize::new(80., 40.)),
    );
    graph.nodes.get_mut(&child).unwrap().pos.x = graph.nodes[&root].pos.x + 100.;
    let leaf = graph.add_node(card(3).with_branch_parent(child, 0));
    let result = layout(&graph, &branch(child)).unwrap();
    let x = |id| result.nodes.iter().find(|n| n.node == id).unwrap().center.x;
    assert!(x(leaf) < x(child));
}

#[test]
fn radial_keeps_roots_and_accumulates_offsets_outside_summary_sectors() {
    let (mut graph, [root, _, a, b, owner]) = summary_group();
    let other = graph.add_node(card(6));
    graph.nodes.get_mut(&other).unwrap().pos = CanvasPoint::new(1800., 250.);
    let leaf = graph.add_node(card(7).with_branch_parent(a, 0));
    let tail = graph.add_node(card(8).with_branch_parent(owner, 0));
    let request = LayoutRequest::radial();
    let result = layout(&graph, &request).unwrap();
    let at = |id| result.nodes.iter().find(|n| n.node == id).unwrap();
    for id in [root, other] {
        assert_eq!(at(id).pos, graph.nodes[&id].pos);
    }
    let offset = |id| at(id).center - at(root).center;
    let radius = |id| offset(id).x.hypot(offset(id).y);
    assert!(radius(tail) > radius(owner) && radius(owner) > radius(leaf));
    let cross = |x: CanvasPoint, y: CanvasPoint| x.x * y.y - x.y * y.x;
    assert!(cross(offset(a), offset(owner)) > 0. && cross(offset(owner), offset(b)) > 0.);
    graph.nodes.get_mut(&a).unwrap().branch_offset = CanvasPoint::new(7., 8.);
    graph.nodes.get_mut(&leaf).unwrap().branch_offset = CanvasPoint::new(3., 5.);
    let moved = layout(&graph, &request).unwrap();
    for (id, d) in [
        (a, CanvasPoint::new(7., 8.)),
        (leaf, CanvasPoint::new(10., 13.)),
    ] {
        let after = moved.nodes.iter().find(|n| n.node == id).unwrap();
        assert!(after.center.distance_to(at(id).center.offset(d)) < 0.001);
    }
}

#[cfg(feature = "shoal")]
#[test]
fn unindexed_empty_frames_share_one_charged_membership_scan() {
    let mut graph: Graph = Graph::new();
    let frames: Vec<_> = (1..=128)
        .map(|id| {
            let mut frame = card(id);
            frame.is_container = true;
            graph.add_node(frame)
        })
        .collect();
    let request = LayoutRequest::grid()
        .with_scope(LayoutScope::nodes(frames))
        .with_edge_routes(false);
    let counted = Counted::new(&graph);
    let limited = request.clone().with_budget(LayoutBudget::steps(130));
    assert_eq!(
        layout(&counted, &limited),
        Err(LayoutError::WorkBudgetExceeded)
    );
    // The count preflight rejects the full membership pass before traversal.
    assert_eq!(counted.scans.get(), 0);
    let counted = Counted::new(&graph);
    assert_eq!(layout(&counted, &request).unwrap().nodes.len(), 128);
    assert_eq!(counted.scans.get(), 1);
}

#[test]
fn indexed_summary_visitors_stop_materializing_owners_when_out_of_budget() {
    let mut graph: Graph = Graph::new();
    let p = graph.add_node(card(1));
    let t = graph.add_node(card(2).with_branch_parent(p, 0));
    for id in 3..=1002 {
        graph.add_node(card(id).with_branch_summary(BranchSummary::new(p, [t])));
    }
    let store = GraphStore::new(graph);
    for scope in [LayoutScope::nodes([p, t]), LayoutScope::Branches(vec![t])] {
        let source = Counted::new(&store);
        let request = LayoutRequest::default()
            .with_scope(scope)
            .with_budget(LayoutBudget::steps(12));
        assert_eq!(
            layout(&source, &request),
            Err(LayoutError::WorkBudgetExceeded)
        );
        assert!(source.lookups.get() <= 12);
        assert_eq!(source.scans.get(), 0);
    }
}
