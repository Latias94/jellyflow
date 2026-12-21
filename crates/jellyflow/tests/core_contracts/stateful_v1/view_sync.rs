use jellyflow::{
    BranchSide, CanvasPoint, CanvasProfile, CanvasRect, CanvasSize, CanvasView, Edge, EdgeAnchor,
    EdgeId, EdgeRoute, Graph, GraphChange, GraphDelta, GraphId, GraphSource, GraphStore,
    HandlePosition, MeasuredPort, MeasurementKind, NodeId, NodeSizing, Port, PortDirection,
    SelectionMode, ViewPoint, ViewRect, ViewSize, ViewState,
};

use super::support::{ObservedSource, applied, card};

pub(super) fn assert_delta_parity<S: GraphSource>(
    view: &mut CanvasView,
    source: &S,
    before: ViewState,
    delta: &GraphDelta,
) {
    view.ensure_content_bounds_cached();
    view.sync_delta(source, delta);
    let mut fresh = CanvasView::new();
    fresh.set_structural_connectors(view.structural_connectors());
    fresh.restore_state(before, source);
    for (&root, map) in view.view_layout_overrides() {
        fresh.set_view_layout_overrides(root, map.clone());
    }
    source.for_each_node(&mut |node| {
        let id = node.id;
        assert_eq!(
            view.structural_route(id),
            fresh.structural_route(id),
            "route {id}"
        );
        assert_eq!(view.view_resting_pos(id), fresh.view_resting_pos(id));
        assert_eq!(view.doc_pos(id), fresh.doc_pos(id));
        assert_eq!(
            view.visible_endpoint_or_proxy(id),
            fresh.visible_endpoint_or_proxy(id)
        );
        assert_eq!(
            view.collapsed_descendant_count(id),
            fresh.collapsed_descendant_count(id)
        );
        assert_eq!(
            view.branch_children(Some(id)),
            fresh.branch_children(Some(id))
        );
        assert_eq!(view.container_children(id), fresh.container_children(id));
    });
    assert_eq!(view.save_state(), fresh.save_state());
    assert_eq!(
        view.ensure_content_bounds_cached(),
        fresh.ensure_content_bounds_cached()
    );
    assert_eq!(
        view.build_outline_projection(),
        fresh.build_outline_projection()
    );
    let region = ViewRect::new(
        ViewPoint::new(-1500.0, -1500.0),
        ViewSize::new(4000.0, 4000.0),
    );
    assert_eq!(
        view.visible_nodes(source, region, 0.0),
        fresh.visible_nodes(source, region, 0.0)
    );
    assert_eq!(
        view.visible_view_edge_ids(source, region),
        fresh.visible_view_edge_ids(source, region)
    );
    let edges = view.visible_edge_ids(source, region, None);
    assert_eq!(edges, fresh.visible_edge_ids(source, region, None));
    for edge in edges {
        let actual = view.edge_route(edge).unwrap();
        let expected = fresh.edge_route(edge).unwrap();
        assert_eq!(actual.path, expected.path, "edge {edge}");
        assert_eq!(actual.endpoints, expected.endpoints, "edge {edge}");
        assert_eq!(actual.proxied, expected.proxied, "edge {edge}");
    }
}

#[test]
fn edge_deltas_keep_parallel_routes_and_selection_in_sync() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(1, 100.0, 100.0));
    let b = graph.add_node(card(2, 500.0, 100.0));
    let overlap = graph.add_node(card(3, 100.0, 100.0));
    let first = graph.add_edge(Edge::between_nodes(a, b).with_id(EdgeId::from_u64(1)));
    let second = EdgeId::from_u64(2);
    let mut view = CanvasView::new();
    view.sync_graph(&graph);
    assert!(view.bring_to_front(a));
    view.refresh_routes(&graph);
    let single = view.edge_route(first).unwrap().path.clone();

    let state = view.save_state();
    graph.add_edge(Edge::between_nodes(b, a).with_id(second));
    let mut delta = GraphDelta::default();
    delta.added_edges.push(second);
    assert_delta_parity(&mut view, &graph, state, &delta);
    assert_ne!(view.edge_route(first).unwrap().path, single);

    delta.added_edges.clear();
    delta.dirty_edges.push(second);
    view.selection_mut()
        .select_edge(second, SelectionMode::Replace);
    let state = view.save_state();
    graph.edges.get_mut(&second).unwrap().hidden = true;
    assert_delta_parity(&mut view, &graph, state, &delta);
    assert!(view.selection().edges.is_empty());
    assert!(view.edge_route(second).is_none());
    assert_eq!(view.edge_route(first).unwrap().path, single);

    let state = view.save_state();
    let edge = graph.edges.get_mut(&second).unwrap();
    edge.hidden = false;
    edge.interaction_width = Some(200.0);
    assert_delta_parity(&mut view, &graph, state, &delta);
    assert_eq!(
        view.pick_edge(&graph, ViewPoint::new(350.0, 185.0), 2.0),
        Some(second)
    );
    view.selection_mut()
        .select_edge(second, SelectionMode::Replace);
    let state = view.save_state();
    graph.edges.remove(&second);
    delta.dirty_edges.clear();
    delta.removed_edges.push(second);
    assert_delta_parity(&mut view, &graph, state, &delta);
    assert_eq!(view.edge_route(first).unwrap().path, single);
    assert!(view.selection().is_empty());
    assert_eq!(
        view.pick_node(&graph, ViewPoint::new(120.0, 120.0)),
        Some(a)
    );
    assert!(view.bring_to_front(overlap));
    assert_eq!(
        view.pick_node(&graph, ViewPoint::new(120.0, 120.0)),
        Some(overlap)
    );
}

#[test]
fn measured_ports_survive_sub_tolerance_size_changes_in_both_sync_paths() {
    let mut graph: Graph = Graph::new();
    let start = graph.add_node(card(1, 100.0, 100.0));
    let end = graph.add_node(card(2, 550.0, 100.0));
    let port = graph.add_port(Port::new(start, "out", PortDirection::Out));
    let edge = graph.add_edge(Edge::with_anchors(
        start,
        EdgeAnchor::Port(port),
        end,
        EdgeAnchor::default(),
        (),
    ));
    let mut store = GraphStore::new(graph);
    let mut incremental = CanvasView::new();
    incremental.sync_graph(&store);
    let measurement = MeasuredPort {
        id: port,
        rect_in_node: CanvasRect::new(CanvasPoint::new(70.0, 3.0), CanvasSize::new(8.0, 8.0)),
        side: HandlePosition::Right,
    };
    assert!(incremental.set_node_geometry(
        &store,
        start,
        incremental.node_rect(&store, start).unwrap(),
        Some(&[measurement]),
        MeasurementKind::Canonical,
    ));
    let mut full = incremental.clone();
    let initial_port = incremental.port_geometry(port).unwrap();
    let mut delta = GraphDelta::default();
    delta.dirty_nodes.push(start);
    for (width, kept) in [(80.125, true), (90.0, false)] {
        store
            .resize_node(start, NodeSizing::fixed_size(CanvasSize::new(width, 40.0)))
            .unwrap();
        full.sync_graph(&store);
        incremental.sync_delta(&store, &delta);
        assert_eq!(full.port_geometry(port), kept.then_some(initial_port));
        assert_eq!(incremental.port_geometry(port), full.port_geometry(port));
        full.refresh_routes(&store);
        incremental.refresh_routes(&store);
        assert_eq!(
            incremental.edge_route(edge).unwrap().endpoints,
            full.edge_route(edge).unwrap().endpoints
        );
    }
}

#[test]
fn incremental_geometry_does_not_revisit_unrelated_selection() {
    let mut graph: Graph = Graph::new();
    let start = graph.add_node(card(1, 100.0, 100.0));
    let end = graph.add_node(card(2, 550.0, 100.0));
    let edge = graph.add_edge(Edge::between_nodes(start, end).with_id(EdgeId::from_u64(1)));
    let mut view = CanvasView::new();
    view.sync_graph(&graph);
    let unsynced_node = NodeId::from_u64(999);
    let unsynced_edge = EdgeId::from_u64(999);
    view.selection_mut().nodes.extend([start, unsynced_node]);
    view.selection_mut().edges.extend([edge, unsynced_edge]);
    let selection = view.selection().clone();
    graph.nodes.get_mut(&start).unwrap().pos.x += 12.0;
    let mut delta = GraphDelta::default();
    delta.dirty_nodes.push(start);
    view.sync_delta(&graph, &delta);
    assert_eq!(view.selection(), &selection);

    graph.edges.get_mut(&edge).unwrap().hidden = true;
    delta.dirty_nodes.clear();
    delta.dirty_edges.push(edge);
    view.sync_delta(&graph, &delta);
    assert_eq!(view.selection().nodes, selection.nodes);
    assert_eq!(
        view.selection().edges.iter().copied().collect::<Vec<_>>(),
        [unsynced_edge]
    );
}

#[test]
fn delta_document_switch_clears_view_state_even_when_ids_and_revisions_match() {
    let node = NodeId::from_u64(1);
    let mut original: Graph = Graph::with_id(GraphId::from_u64(10));
    original.add_node(card(1, 100.0, 100.0).with_sizing(NodeSizing::auto()));
    let mut replacement: Graph = Graph::with_id(GraphId::from_u64(11));
    replacement.add_node(card(1, 220.0, 100.0).with_sizing(NodeSizing::auto()));
    let original = GraphStore::new(original);
    let replacement = GraphStore::new(replacement);
    assert_eq!(original.revisions(), replacement.revisions());

    let mut view = CanvasView::new();
    view.sync_graph(&original);
    view.selection_mut()
        .select_node(node, SelectionMode::Replace);
    assert!(view.set_view_collapsed(&original, node, Some(true)));
    assert!(view.set_focus_root(&original, Some(node)));
    let measured = CanvasRect::new(CanvasPoint::new(100.0, 100.0), CanvasSize::new(42.0, 32.0));
    assert!(view.set_node_geometry(&original, node, measured, None, MeasurementKind::Canonical));
    let mut delta = GraphDelta::default();
    delta.dirty_nodes.push(node);
    view.sync_delta(&replacement, &delta);

    let mut fresh = CanvasView::new();
    fresh.sync_graph(&replacement);
    assert_eq!(view.save_state(), fresh.save_state());
    assert_eq!(
        view.node_rect(&replacement, node),
        fresh.node_rect(&replacement, node)
    );
    assert_eq!(view.node_size(node), None);
}

#[test]
fn empty_delta_for_synced_versionless_source_reads_no_topology() {
    let mut graph: Graph = Graph::with_id(GraphId::from_u64(41));
    let node = graph.add_node(card(1, 100.0, 100.0));
    let source = ObservedSource::new(&graph);
    let mut view = CanvasView::new();
    let delta = GraphDelta::default();
    view.sync_delta(&source, &delta);
    assert!(source.topology_reads.get() > 0);
    assert!(view.is_node_effectively_visible(node));
    source.topology_reads.set(0);
    view.sync_delta(&source, &delta);
    assert_eq!(source.topology_reads.get(), 0);
    assert!(view.is_node_effectively_visible(node));

    let different = Graph::<(), (), ()>::with_id(GraphId::from_u64(42));
    let different_source = ObservedSource::new(&different);
    view.sync_delta(&different_source, &delta);
    assert!(different_source.topology_reads.get() > 0);
    assert!(!view.is_node_effectively_visible(node));
}

#[test]
fn incremental_branch_projection_matches_full_rebuild_and_folds_only_read_incident_edges() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(card(1, 500., 100.));
    let left = graph.add_node(card(2, 200., 200.).with_branch_parent(root, 1));
    let right = graph.add_node(card(3, 800., 200.).with_branch_parent(root, 2));
    let leaf = graph.add_node(card(4, 100., 200.).with_branch_parent(left, 1));
    graph.add_edge(Edge::between_nodes(leaf, right));
    for i in 5..1010 {
        let child =
            graph.add_node(card(i, 1000., i as f32 * 50.).with_branch_parent(right, i as i64));
        graph.add_edge(Edge::between_nodes(right, child));
    }
    let mut view = CanvasView::new();
    view.set_structural_connectors(jellyflow::StructuralConnectorMode::derived(
        EdgeRoute::fork_spine(),
    ));
    graph.nodes.get_mut(&root).unwrap().branch_layout =
        Some(jellyflow::BranchLayoutMode::Bilateral);
    let mut store = GraphStore::new(graph);
    view.sync_graph(&store);
    view.set_view_layout_overrides(
        root,
        [(leaf, CanvasPoint::new(150., 220.))].into_iter().collect(),
    );
    for collapsed in [true, false] {
        let observed = ObservedSource::new(&store);
        assert!(view.set_view_collapsed(&observed, left, Some(collapsed)));
        assert_eq!(observed.edge_scans.get(), 0);
        assert_eq!(observed.edge_reads.get(), 1);
        let before = view.save_state();
        assert_delta_parity(&mut view, &store, before, &GraphDelta::default());
    }
    let extra = NodeId::from_u64(2000);
    for step in 0..6 {
        let before = view.save_state();
        let outcome = store
            .try_transaction_receipt::<jellyflow::StoreError>(|tx| {
                match step {
                    0 => {
                        tx.add_node_with_ports(
                            card(2000, 50., 220.).with_branch_parent(leaf, 1),
                            [],
                        )?;
                    }
                    1 => {
                        tx.reparent_branch(leaf, Some(right), 0, None)?;
                    }
                    2 => {
                        tx.reparent_branch(right, Some(root), 2, Some(BranchSide::Left))?;
                    }
                    3 | 4 => {
                        tx.set_collapsed(leaf, step == 3)?;
                    }
                    _ => {
                        tx.apply_changes(&[GraphChange::Delete {
                            nodes: vec![extra],
                            edges: vec![],
                        }])?;
                    }
                }
                Ok(())
            })
            .unwrap();
        let receipt = applied(outcome);
        let observed = ObservedSource::new(&store);
        view.sync_delta(&observed, &receipt.delta);
        assert_eq!(observed.edge_scans.get(), 0, "step {step}");
        assert!(observed.edge_reads.get() <= 1);
        assert_delta_parity(&mut view, &store, before, &GraphDelta::default());
        assert_eq!(
            view.view_resting_pos(leaf),
            Some(CanvasPoint::new(150., 220.))
        );
    }
}

#[test]
fn incremental_cycle_fallback_and_raw_incidence_follow_hidden_reconnected_edges() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(1, 100., 100.));
    let b = graph.add_node(card(2, 300., 100.).with_branch_parent(a, 0));
    let c = graph.add_node(card(3, 500., 100.));
    let d = graph.add_node(card(4, 700., 100.).with_branch_parent(c, 0));
    let edge = graph.add_edge(Edge::between_nodes(a, b));
    let mut view = CanvasView::new();
    view.set_structural_connectors(CanvasProfile::mindmap_derived().scene.structural_connectors);
    view.sync_graph(&graph);
    view.refresh_routes(&graph);
    for parent in [Some(b), None] {
        let before = view.save_state();
        graph.nodes.get_mut(&a).unwrap().pos.y += 70.;
        graph.nodes.get_mut(&a).unwrap().branch_parent = parent;
        let mut delta = GraphDelta::default();
        delta.hierarchy_changed = true;
        delta.dirty_nodes = vec![a, b];
        assert_delta_parity(&mut view, &graph, before, &delta);
    }
    let row = graph.edges.get_mut(&edge).unwrap();
    row.target = d;
    row.hidden = true;
    let before = view.save_state();
    let mut delta = GraphDelta::default();
    delta.dirty_edges.push(edge);
    assert_delta_parity(&mut view, &graph, before, &delta);
    let observed = ObservedSource::new(&graph);
    view.toggle_view_collapsed(&observed, a);
    assert_eq!(observed.edge_reads.get(), 0);
    view.toggle_view_collapsed(&observed, c);
    assert_eq!(observed.edge_reads.get(), 1);
    assert_eq!(observed.edge_scans.get(), 0);
    graph.remove_edge(edge);
    let before = view.save_state();
    let mut delta = GraphDelta::default();
    delta.removed_edges.push(edge);
    assert_delta_parity(&mut view, &graph, before, &delta);
    let observed = ObservedSource::new(&graph);
    view.toggle_view_collapsed(&observed, c);
    assert_eq!(observed.edge_reads.get(), 0);
}

#[test]
fn bulk_reorder_and_container_changes_match_a_full_projection() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(1, 100., 100.).with_is_container(true));
    let b = graph.add_node(card(2, 600., 100.).with_is_container(true));
    for i in 0..1024 {
        graph.add_node(
            card(3 + i, 300., 50. * i as f32)
                .with_branch_parent(a, i as i64)
                .with_container(a),
        );
    }
    let mut view = CanvasView::new();
    view.set_structural_connectors(CanvasProfile::mindmap_derived().scene.structural_connectors);
    view.sync_graph(&graph);
    let mut indexed_view = view.clone();
    let mut delta = GraphDelta::default();
    delta.hierarchy_changed = true;
    for i in 0..1024 {
        if i % 5 == 0 {
            continue;
        }
        let id = NodeId::from_u64(3 + i);
        let node = graph.nodes.get_mut(&id).unwrap();
        node.sibling_order = 1024 - i as i64;
        if i % 2 == 0 {
            node.branch_parent = Some(b);
        }
        if i % 3 == 0 {
            node.container = Some(b);
        }
        delta.dirty_nodes.push(id);
    }
    let before = view.save_state();
    assert_delta_parity(&mut view, &graph, before, &delta);
    let store = GraphStore::new(graph);
    let before = indexed_view.save_state();
    assert_delta_parity(&mut indexed_view, &store, before, &delta);
}
