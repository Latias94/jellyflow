use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};

use jellyflow::{
    CanvasPoint, CanvasRect, CanvasSize, CanvasView, Edge, EdgeFacts, EdgeId, EdgeRoute, Graph,
    GraphChange, GraphId, GraphRevisions, GraphSource, GraphStore, HandlePosition, MeasuredPort,
    MeasurementKind, Node, NodeFacts, NodeId, NodeSizing, Port, PortDirection, PortFacts, PortId,
};
use jellyflow_layout::{
    ContainerFitGeometry, ContainerFitMode, ContainerFitOptions, GroupPadding, LayoutApplyOptions,
    LayoutConstraints, LayoutEdgeRoute, LayoutError, LayoutGeometry, LayoutNodePosition,
    LayoutPortSource, LayoutRequest, LayoutResult, LayoutScope, TreeMode, fit_containers, layout,
};

fn card(x: f32, y: f32) -> Node {
    Node::new("card", CanvasPoint::new(x, y), ()).with_fixed_size(CanvasSize::new(40.0, 30.0))
}

fn frame(x: f32, y: f32, width: f32, height: f32) -> Node {
    Node::container_frame(
        "frame",
        CanvasRect::new(CanvasPoint::new(x, y), CanvasSize::new(width, height)),
        (),
    )
}

fn fit_options(mode: ContainerFitMode) -> ContainerFitOptions {
    ContainerFitOptions::new(mode, GroupPadding::new(8.0, 12.0, 10.0, 5.0))
}

#[test]
fn branch_scope_moves_only_the_selected_subtree() {
    let mut graph: Graph = Graph::new();
    let owner = graph.add_node(frame(0.0, 0.0, 750.0, 350.0));
    let root = graph.add_node(card(90.0, 110.0).with_container(owner));
    let branch = graph.add_node(
        card(20.0, 30.0)
            .with_branch_parent(root, 0)
            .with_container(owner),
    );
    let leaf = graph.add_node(
        card(30.0, 60.0)
            .with_branch_parent(branch, 0)
            .with_container(owner),
    );
    let sibling = graph.add_node(
        card(240.0, 80.0)
            .with_branch_parent(root, 1)
            .with_container(owner),
    );
    let free = graph.add_node(card(400.0, 90.0).with_container(owner));
    graph.add_edge(Edge::between_nodes(branch, free));
    let mut store = GraphStore::new(graph);
    let original = store.graph().clone();
    let request = LayoutRequest::tree(TreeMode::Right)
        .with_scope(LayoutScope::Branches(vec![branch, leaf, branch]));
    let result = layout(&store, &request).unwrap();
    assert_eq!(
        result
            .nodes
            .iter()
            .map(|node| node.node)
            .collect::<BTreeSet<_>>(),
        BTreeSet::from([branch, leaf])
    );
    store
        .apply_changes(&result.into_changes(&store, &LayoutApplyOptions::moves_only()))
        .unwrap();
    assert!(store.graph().nodes[&leaf].pos.x > store.graph().nodes[&branch].pos.x);
    for stationary in [root, owner, sibling, free] {
        assert_eq!(
            store.graph().nodes[&stationary].pos,
            original.nodes[&stationary].pos
        );
    }
}

#[test]
fn solvers_without_arbitrary_pins_report_participating_pins() {
    let mut graph: Graph = Graph::new();
    let first = graph.add_node(card(30.0, 50.0));
    let second = graph.add_node(card(200.0, 50.0));
    let check = |request: LayoutRequest| {
        let request =
            request.with_constraints(LayoutConstraints::default().with_pinned_nodes([second]));
        assert_eq!(
            layout(&graph, &request),
            Err(LayoutError::UnsupportedPin(second))
        );
        assert!(layout(&graph, &request.with_scope(LayoutScope::nodes([first]))).is_ok());
    };
    check(LayoutRequest::tree(TreeMode::Right));
    #[cfg(feature = "shoal")]
    {
        check(LayoutRequest::shoal());
        check(LayoutRequest::grid());
    }
    #[cfg(feature = "dagre")]
    check(LayoutRequest::dagre());
}

#[test]
fn explicitly_pinned_frames_keep_authored_bounds_during_nested_fitting() {
    let mut graph: Graph = Graph::new();
    let outer = graph.add_node(frame(0.0, 0.0, 600.0, 400.0));
    let inner = graph.add_node(frame(60.0, 70.0, 90.0, 75.0).with_container(outer));
    graph.add_node(card(400.0, 220.0).with_container(inner));
    let mut store = GraphStore::new(graph);
    let geometry = ContainerFitGeometry::from_sizes(&store, &BTreeMap::new());
    let options = fit_options(ContainerFitMode::Tight).with_pinned_containers([inner]);
    let changes = fit_containers(&store, &geometry, &options);
    store.apply_changes(&changes).unwrap();
    assert_eq!(
        store.graph().nodes[&inner].pos,
        CanvasPoint::new(60.0, 70.0)
    );
    assert_eq!(
        store.graph().nodes[&inner].sizing,
        NodeSizing::fixed(90.0, 75.0)
    );
    assert_eq!(
        store.graph().nodes[&outer].pos,
        CanvasPoint::new(55.0, 62.0)
    );
    assert_eq!(
        store.graph().nodes[&outer].sizing,
        NodeSizing::fixed(107.0, 93.0)
    );
    assert!(fit_containers(&store, &geometry, &options).is_empty());
}

#[test]
fn layout_pins_override_proposed_frame_geometry_and_fit_anchors() {
    let mut graph: Graph = Graph::new();
    let outer = graph.add_node(frame(0.0, 0.0, 600.0, 400.0));
    let inner = graph.add_node(frame(60.0, 70.0, 90.0, 75.0).with_container(outer));
    let member = graph.add_node(card(400.0, 220.0).with_container(inner));
    let mut store = GraphStore::new(graph);
    let fit = fit_options(ContainerFitMode::Tight).with_anchor_node(inner);
    let request = LayoutRequest::freeform()
        .with_scope(LayoutScope::nodes([inner, member]))
        .with_constraints(
            LayoutConstraints::default()
                .with_pinned_nodes([inner])
                .with_container_fit(fit.clone()),
        );
    let original = layout(&store, &request).unwrap();
    let mut proposed = original.with_solved_containers([inner]);
    let pinned = proposed
        .nodes
        .iter_mut()
        .find(|node| node.node == inner)
        .unwrap();
    pinned.pos = CanvasPoint::new(250.0, 110.0);
    pinned.size = CanvasSize::new(380.0, 260.0);
    let geometry = ContainerFitGeometry::from_layout(&store, &request.geometry, &proposed);
    let changes = proposed.into_changes(&store, &LayoutApplyOptions::geometry());
    assert_eq!(changes, fit_containers(&store, &geometry, &fit));
    store.apply_changes(&changes).unwrap();
    assert_eq!(
        store.graph().nodes[&outer].sizing,
        NodeSizing::fixed(107.0, 93.0)
    );
    assert_eq!(
        store.graph().nodes[&inner].pos,
        CanvasPoint::new(60.0, 70.0)
    );
    assert_eq!(
        store.graph().nodes[&inner].sizing,
        NodeSizing::fixed(90.0, 75.0)
    );
}

#[test]
fn moving_an_empty_nested_frame_refits_its_owner() {
    for mode in [ContainerFitMode::ExpandOnly, ContainerFitMode::Tight] {
        let mut graph: Graph = Graph::new();
        let outer = graph.add_node(frame(0.0, 0.0, 120.0, 100.0));
        let inner = graph.add_node(frame(10.0, 10.0, 40.0, 30.0).with_container(outer));
        let mut store = GraphStore::new(graph);
        let mut view = CanvasView::new();
        view.sync_graph(&store);
        let pos = CanvasPoint::new(300.0, 40.0);
        let moves = vec![(inner, pos)];
        let geometry = ContainerFitGeometry::after_moves(&store, &view, &moves);
        let mut changes = vec![GraphChange::MoveNodes(moves)];
        changes.extend(fit_containers(&store, &geometry, &fit_options(mode)));
        store.apply_changes(&changes).unwrap();
        assert_eq!(store.graph().nodes[&inner].pos, pos);
        let (pos, sizing) = if mode == ContainerFitMode::ExpandOnly {
            (CanvasPoint::default(), NodeSizing::fixed(352.0, 100.0))
        } else {
            (CanvasPoint::new(295.0, 32.0), NodeSizing::fixed(57.0, 48.0))
        };
        assert_eq!(store.graph().nodes[&outer].pos, pos);
        assert_eq!(store.graph().nodes[&outer].sizing, sizing);
    }
}

#[test]
fn frame_fitting_respects_view_folds_and_focus() {
    let mut graph: Graph = Graph::new();
    let owner = graph.add_node(frame(0.0, 0.0, 1200.0, 500.0));
    let branch = graph.add_node(
        card(80.0, 70.0)
            .with_container(owner)
            .with_branch_parent(owner, 0),
    );
    let folded = graph.add_node(
        card(1000.0, 300.0)
            .with_container(owner)
            .with_branch_parent(branch, 0),
    );
    let outside = graph.add_node(card(400.0, 100.0).with_container(owner));
    let store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    assert!(view.set_view_collapsed(&store, branch, Some(true)));
    let fit = fit_options(ContainerFitMode::Tight);
    for (focus, expected_width) in [(None, 377.0), (Some(owner), 57.0)] {
        view.set_focus_root(&store, focus);
        let geometry = LayoutGeometry::from_view(&store, &view);
        let visible = geometry.visible_nodes.as_ref().unwrap();
        assert!(visible.contains(&owner) && visible.contains(&branch));
        assert!(!visible.contains(&folded));
        assert_eq!(visible.contains(&outside), focus.is_none());

        let fit_geometry = ContainerFitGeometry::from_view(&store, &view);
        let changes = fit_containers(&store, &fit_geometry, &fit);
        let fitted = LayoutRequest::freeform()
            .with_geometry(geometry)
            .with_constraints(LayoutConstraints::default().with_container_fit(fit.clone()));
        let result = layout(&store, &fitted).unwrap();
        assert_eq!(
            changes,
            result.into_changes(&store, &LayoutApplyOptions::geometry())
        );
        let mut applied = GraphStore::new(store.graph().clone());
        applied.apply_changes(&changes).unwrap();
        let frame = &applied.graph().nodes[&owner];
        assert_eq!(frame.pos, CanvasPoint::new(75.0, 62.0));
        assert_eq!(
            frame.sizing.width,
            jellyflow::AxisSize::Fixed {
                value: expected_width
            }
        );
    }
}

#[test]
fn into_changes_keeps_the_last_placement_and_route_and_skips_repeat_edits() {
    let mut graph: Graph = Graph::new();
    let owner = graph.add_node(frame(0.0, 0.0, 50.0, 50.0));
    let member = graph.add_node(card(30.0, 40.0).with_container(owner));
    let other = graph.add_node(card(300.0, 50.0));
    let edge = graph.add_edge(Edge::between_nodes(member, other));
    let mut store = GraphStore::new(graph);
    let first = CanvasPoint::new(70.0, 80.0);
    let last = CanvasPoint::new(90.0, 100.0);
    let placements = [
        LayoutNodePosition::new(member, first, first, CanvasSize::new(40.0, 30.0)),
        LayoutNodePosition::new(member, last, last, CanvasSize::new(40.0, 30.0)),
        LayoutNodePosition::new(owner, first, first, CanvasSize::new(550.0, 450.0)),
        LayoutNodePosition::new(owner, last, last, CanvasSize::new(800.0, 500.0)),
    ];
    let waypoint = CanvasPoint::new(220.0, 115.0);
    let result = LayoutResult::default()
        .with_nodes(placements)
        .with_solved_containers([owner, owner])
        .with_edge_routes([
            LayoutEdgeRoute::new(edge, vec![first, last]),
            LayoutEdgeRoute::new(edge, vec![last, waypoint, CanvasPoint::new(300.0, 65.0)]),
        ]);
    let geometry = LayoutGeometry::default();
    let options = LayoutApplyOptions::fitted(&geometry, fit_options(ContainerFitMode::Tight))
        .with_edge_routes(true);
    let routes_only = result.clone().into_changes(
        &store,
        &LayoutApplyOptions::moves_only()
            .with_moves(false)
            .with_edge_routes(true),
    );
    assert!(matches!(
        routes_only.as_slice(),
        [GraphChange::SetEdgeRoute { .. }]
    ));
    let sizes_only = result.clone().into_changes(
        &store,
        &options.clone().with_moves(false).with_edge_routes(false),
    );
    assert_eq!(
        sizes_only,
        vec![GraphChange::ResizeNode {
            node: owner,
            sizing: NodeSizing::fixed(82.0, 80.0)
        }]
    );
    let changes = result.clone().into_changes(&store, &options);
    let [GraphChange::MoveNodes(moves), resize, route] = changes.as_slice() else {
        panic!("expected one batch, one resize, and one route: {changes:?}");
    };
    assert_eq!(moves.len(), 2);
    assert!(moves.contains(&(member, last)));
    assert!(moves.contains(&(owner, CanvasPoint::new(85.0, 92.0))));
    assert_eq!(
        *resize,
        GraphChange::ResizeNode {
            node: owner,
            sizing: NodeSizing::fixed(57.0, 48.0)
        }
    );
    assert_eq!(
        *route,
        GraphChange::SetEdgeRoute {
            edge,
            route: EdgeRoute::Polyline,
            waypoints: Some(vec![waypoint])
        }
    );
    assert!(store.apply_changes(&changes).unwrap().changed);
    assert!(result.into_changes(&store, &options).is_empty());
}

struct BulkPorts<'a> {
    graph: &'a Graph,
    node_visits: Cell<usize>,
    port_visits: Cell<usize>,
}

impl GraphSource for BulkPorts<'_> {
    fn source_id(&self) -> GraphId {
        self.graph.source_id()
    }

    fn revisions(&self) -> Option<GraphRevisions> {
        None
    }

    fn node(&self, id: NodeId) -> Option<NodeFacts<'_>> {
        self.graph.node(id)
    }

    fn for_each_node(&self, visit: &mut dyn FnMut(NodeFacts<'_>)) {
        self.graph.for_each_node(&mut |node| {
            self.node_visits.set(self.node_visits.get() + 1);
            visit(node);
        });
    }

    fn edge(&self, id: EdgeId) -> Option<EdgeFacts<'_>> {
        self.graph.edge(id)
    }

    fn for_each_edge(&self, visit: &mut dyn FnMut(EdgeFacts<'_>)) {
        self.graph.for_each_edge(visit);
    }

    fn for_each_node_port(&self, _: NodeId, _: &mut dyn FnMut(PortFacts<'_>)) {
        panic!("geometry capture must use bulk port enumeration");
    }
}

impl LayoutPortSource for BulkPorts<'_> {
    fn for_each_port(&self, visit: &mut dyn FnMut(NodeId, PortId)) {
        self.graph.for_each_port(&mut |node, port| {
            self.port_visits.set(self.port_visits.get() + 1);
            visit(node, port);
        });
    }
}

#[test]
fn view_geometry_captures_many_bare_graph_ports_in_one_pass() {
    let mut graph: Graph = Graph::new();
    let ports_by_node: Vec<_> = (0..256)
        .map(|index| {
            let node = graph.add_node(Node::new(
                "auto card",
                CanvasPoint::new(index as f32 * 200.0, 0.0),
                (),
            ));
            let ports: Vec<_> = (0..16)
                .map(|slot| MeasuredPort {
                    id: graph.add_port(Port::new(node, format!("out{slot}"), PortDirection::Out)),
                    rect_in_node: CanvasRect::new(
                        CanvasPoint::new(78.0, 2.0 + slot as f32 * 6.0),
                        CanvasSize::new(4.0, 4.0),
                    ),
                    side: HandlePosition::Right,
                })
                .collect();
            (node, ports)
        })
        .collect();
    let mut view = CanvasView::new();
    view.sync_graph(&graph);
    let size = CanvasSize::new(80.0, 128.0);
    for (node, ports) in &ports_by_node {
        let pos = graph.nodes[node].pos;
        assert!(view.set_node_geometry(
            &graph,
            *node,
            CanvasRect::new(pos, size),
            Some(ports),
            MeasurementKind::Canonical
        ));
    }
    let measured = LayoutGeometry::from_view(&graph, &view);
    assert_eq!(measured.port_ratios.len(), 4096);
    assert_eq!(measured.port_anchors.len(), 4096);
    for (node, ports) in ports_by_node {
        assert_eq!(measured.node_sizes[&node], size);
        let first_port = ports[0].id;
        assert_eq!(
            measured.port_anchors[&first_port],
            view.port_anchor(&graph, first_port).unwrap()
        );
        assert_eq!(measured.port_ratios[&first_port], 4.0 / 128.0);
        assert_eq!(measured.port_ratios[&ports[15].id], 94.0 / 128.0);
    }
    let counted = BulkPorts {
        graph: &graph,
        node_visits: Cell::new(0),
        port_visits: Cell::new(0),
    };
    assert_eq!(LayoutGeometry::from_view(&counted, &view), measured);
    assert_eq!(counted.node_visits.get(), graph.nodes.len());
    assert_eq!(counted.port_visits.get(), graph.ports.len());
}

#[cfg(feature = "shoal")]
#[test]
fn obstacle_routing_reuses_the_card_list_across_edges() {
    use jellyflow::EdgeAnchor;
    use jellyflow_layout::{EdgeRouteRequest, LayoutBudget, route_edges};

    let mut graph: Graph = Graph::new();
    let cards: usize = 160;
    let loops: usize = 80;
    let contact = EdgeAnchor::NodeSide {
        side: HandlePosition::Right,
        ratio: 0.5,
    };
    let edges = (0..cards)
        .filter_map(|index| {
            let node = graph.add_node(card(140.0 * index as f32, 0.0));
            (index < loops)
                .then(|| graph.add_edge(Edge::with_anchors(node, contact, node, contact, ())))
        })
        .collect::<Vec<_>>();
    // Same-port loops check terminal lead and loop clearance without entering Shoal's span
    // search. The budget covers those checks and one card list, even as endpoint cards change.
    let work = 3 * cards + loops * (2 * cards + 8);
    let request = EdgeRouteRequest::new(edges.iter().copied())
        .with_separation(0.0)
        .with_budget(LayoutBudget::steps(work as u64));
    let result = route_edges(&graph, &request).unwrap();
    assert_eq!(result.routes.len(), loops);
    for (route, edge) in result.routes.iter().zip(edges) {
        assert_eq!(route.edge, edge);
        let node = graph.edges[&edge].source;
        let point = graph.nodes[&node].pos.offset(CanvasPoint::new(40.0, 15.0));
        assert_eq!(route.points.first(), Some(&point));
        assert_eq!(route.points.last(), Some(&point));
        assert!(
            route
                .points
                .iter()
                .any(|point_on_path| point_on_path.x > point.x)
        );
    }
}
