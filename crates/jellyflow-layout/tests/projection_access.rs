use std::cell::Cell;

use jellyflow::{
    BranchLayoutMode, CanvasPoint, CanvasRect, CanvasSize, CanvasView, Edge, EdgeFacts, EdgeId,
    Graph, GraphId, GraphIndexCapabilities, GraphRevisions, GraphSource, GraphStore,
    MeasurementKind, Node, NodeFacts, NodeId, Port, PortDirection, StoreError,
};
use jellyflow_layout::{
    LayoutAlgorithm, LayoutApplyOptions, LayoutBudget, LayoutError, LayoutGeometry,
    LayoutPortSource, LayoutRequest, LayoutScope, RadialOptions, TreeMode, TreeOptions, TreeSource,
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
            LayoutPortSource::for_each_port(&tx.as_source(), &mut |n, p| ports.push((n, p)));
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
        .with_budget(LayoutBudget::steps(40));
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
