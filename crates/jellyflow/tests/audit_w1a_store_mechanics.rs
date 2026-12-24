use jellyflow::*;
use std::ops::ControlFlow;

fn point(x: f32) -> CanvasPoint {
    CanvasPoint::new(x, 0.)
}

fn card(x: f32, width: f32) -> Node<()> {
    Node::new("card", point(x), ())
        .with_sizing(NodeSizing::fixed(width, 60.))
        .with_resizable(true)
}

fn cards() -> (Graph, [NodeId; 3]) {
    let mut graph = Graph::new();
    let ids = [0., 100., 450.].map(|x| graph.add_node(card(x, 100.)));
    (graph, ids)
}

fn synced(source: &dyn GraphSource) -> CanvasView {
    let mut view = CanvasView::new();
    view.sync_graph(source);
    view
}

#[test]
fn profile_changes_only_specified_edge_defaults() {
    let (graph, [a, b, _]) = cards();
    let mut profile = CanvasProfile::default();
    profile.connection =
        ConnectionPolicy::default().with_default_edge_source_marker(EdgeMarkerKind::Circle);
    let route = EdgeRoute::shader_noodle();
    let mut store = GraphStore::new(graph)
        .with_edge_defaults(route, EdgeMarkerKind::Diamond)
        .with_profile_edge_defaults(&profile)
        .with_profile_edge_defaults(&CanvasProfile::default());
    let (id, _) = store.connect_nodes(a, b, EdgeKind::Flow).unwrap();
    let edge = store.edge(id).unwrap();
    assert_eq!(edge.route, route);
    assert_eq!(edge.source_marker, EdgeMarkerKind::Circle);
    assert_eq!(edge.target_marker, EdgeMarkerKind::Diamond);
}

#[test]
fn invalid_default_routes_can_be_rejected_at_configuration_time() {
    let (graph, [a, b, _]) = cards();
    let invalid = EdgeRoute::ForkSpine {
        spine_offset: -1.,
        border_radius: 0.,
    };
    assert!(matches!(
        GraphStore::new(graph.clone()).try_with_edge_defaults(invalid, EdgeMarkerKind::Arrow),
        Err(StoreError::InvalidGeometry)
    ));
    let route = EdgeRoute::orthogonal();
    let mut store = GraphStore::new(graph)
        .try_with_edge_defaults(route, EdgeMarkerKind::Arrow)
        .unwrap();
    assert_eq!(
        store.try_set_default_edge_route(Some(invalid)),
        Err(StoreError::InvalidGeometry)
    );
    let (edge, _) = store.connect_nodes(a, b, EdgeKind::Flow).unwrap();
    assert_eq!(store.edge(edge).unwrap().route, route);
}

#[test]
fn successful_document_replacement_discards_the_internal_clipboard() {
    for reload in [false, true] {
        let (graph, [a, ..]) = cards();
        let mut store = GraphStore::new(graph);
        assert!(store.copy_to_clipboard([a]));
        if reload {
            store.reload_graph(Graph::new()).unwrap();
        } else {
            store.replace_graph(Graph::new()).unwrap();
        }
        assert_eq!(store.paste_from_clipboard(point(10.)), PasteOutcome::Empty);
        assert_eq!(store.node_count(), 0);
    }
}

#[test]
fn graph_and_store_visitors_break_through_a_trait_object() {
    let (mut graph, [a, b, c]) = cards();
    graph.add_edge(Edge::between_nodes(a, b));
    graph.add_edge(Edge::between_nodes(b, c));
    let store = GraphStore::new(graph);
    for source in [store.graph() as &dyn GraphSource, &store] {
        let mut visits = 0;
        assert_eq!(
            source.try_for_each_node(&mut |_| {
                visits += 1;
                ControlFlow::Break(())
            }),
            ControlFlow::Break(())
        );
        assert_eq!(visits, 1);
        assert_eq!(
            source.try_for_each_edge(&mut |_| {
                visits += 1;
                ControlFlow::Break(())
            }),
            ControlFlow::Break(())
        );
        assert_eq!(visits, 2);
    }
}

#[test]
fn distribution_breaks_signed_zero_ties_by_node_id() {
    let (mut graph, mut ids) = cards();
    ids.sort_unstable();
    let [a, b, c] = ids;
    for (id, x) in [(a, 0.), (b, -0.), (c, 100.)] {
        graph.nodes.get_mut(&id).unwrap().pos = point(x);
    }
    let store = GraphStore::new(graph);
    let view = synced(&store);
    assert!(view.node_rect(&store, b).unwrap().left().is_sign_negative());
    let batch = plan_distribute_nodes(
        &store,
        &view,
        &store.policy(),
        [b, c, a],
        DistributeAxis::Horizontal,
    )
    .unwrap();
    assert_eq!(
        batch.changes,
        vec![GraphChange::MoveNodes(vec![(b, point(50.))])]
    );
}

#[test]
fn arrangement_rejects_old_spatial_facts_for_versioned_and_raw_graphs() {
    let (mut graph, ids) = cards();
    let [a, b, _] = ids;
    graph.nodes.get_mut(&a).unwrap().sizing = NodeSizing::fixed(75., 60.);
    let frame = graph.add_node(card(600., 200.).with_is_container(true));
    let check = |source: &dyn GraphSource, view: &CanvasView, current| {
        let policy = source.policy();
        assert_eq!(
            plan_align_nodes(source, view, &policy, ids, AlignAxis::Left).is_some(),
            current
        );
        assert_eq!(
            plan_distribute_nodes(source, view, &policy, ids, DistributeAxis::Horizontal).is_some(),
            current
        );
        assert_eq!(
            plan_match_size(
                source,
                view,
                &policy,
                ids,
                MatchSizeAxis::Width,
                MatchSizeTarget::Max
            )
            .is_some(),
            current
        );
        assert_eq!(
            plan_group_into_container(source, view, &policy, ids, [5.; 4]).is_some(),
            current
        );
        assert_eq!(
            plan_ungroup_container(source, view, &policy, frame).is_some(),
            current
        );
    };
    let mut store = GraphStore::new(graph.clone());
    let view = synced(&store);
    check(&store, &view, true);
    check(&GraphStore::new(graph.clone()), &view, false);
    store.move_nodes([(b, point(300.))]).unwrap();
    check(&store, &view, false);
    check(&store, &synced(&store), true);
    let view = synced(&graph);
    check(&graph, &view, true);
    graph.nodes.get_mut(&b).unwrap().pos = point(300.);
    check(&graph, &view, false);
    graph.nodes.get_mut(&b).unwrap().pos = point(100.);
    graph.nodes.get_mut(&b).unwrap().sizing = NodeSizing::fixed(130., 60.);
    check(&graph, &view, false);
    graph.nodes.get_mut(&b).unwrap().sizing = NodeSizing::fixed(100., 60.);
    graph.nodes.get_mut(&b).unwrap().hidden = true;
    check(&graph, &view, false);
}

#[test]
fn projected_match_size_clamps_both_sides_of_fixed_anchor() {
    for (x, width) in [(50., 100.), (70., 140.), (250., 100.)] {
        let mut graph: Graph = Graph::new();
        let extent = CanvasRect::new(point(0.), CanvasSize::new(300., 300.));
        let mut node = card(x, 100.)
            .with_origin((0.5, 0.5))
            .with_extent(NodeExtent::Rect(extent));
        node.pos.y = 100.;
        let id = graph.add_node(node);
        let reference = graph.add_node(card(400., 200.));
        let mut store = GraphStore::new(graph);
        let mut engine = CanvasEngine::default();
        engine.set_layout_coordinate_policy(LayoutCoordinatePolicy::ProjectedView);
        engine.sync(&store);
        assert!(engine.view().locks_node_coordinates(id));
        let batch = plan_match_size(
            &store,
            engine.view(),
            &store.policy(),
            [id],
            MatchSizeAxis::Width,
            MatchSizeTarget::Reference(reference),
        );
        if let Some(batch) = batch {
            assert!(matches!(
                store.apply_change_batch(&batch),
                ApplyOutcome::Applied(_)
            ));
        }
        let rect = synced(&store).node_rect(&store, id).unwrap();
        assert!(extent.contains_rect(rect));
        assert_eq!(rect.size.width, width);
        assert_eq!(store.node(id).unwrap().pos.x, x);
    }
}

#[test]
fn projected_match_size_rounds_a_fractional_anchor_limit_inward() {
    let mut graph: Graph = Graph::new();
    let extent = CanvasRect::new(point(0.), CanvasSize::new(300., 300.));
    let id = graph.add_node(
        card(10., 80.)
            .with_origin((0.1, 0.))
            .with_extent(NodeExtent::Rect(extent)),
    );
    let reference = graph.add_node(card(400., 200.));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    engine.set_layout_coordinate_policy(LayoutCoordinatePolicy::ProjectedView);
    engine.sync(&store);
    let batch = plan_match_size(
        &store,
        engine.view(),
        &store.policy(),
        [id],
        MatchSizeAxis::Width,
        MatchSizeTarget::Reference(reference),
    )
    .unwrap();
    assert!(matches!(
        store.apply_change_batch(&batch),
        ApplyOutcome::Applied(_)
    ));
    let rect = synced(&store).node_rect(&store, id).unwrap();
    assert_eq!(rect.size.width, 100_f32.next_down());
    assert!(extent.contains_rect(rect));
    assert_eq!(store.node(id).unwrap().pos, point(10.));
}

#[test]
fn projected_match_size_rounds_multiple_fractional_anchor_ulps_inward() {
    let mut graph: Graph = Graph::new();
    let extent = CanvasRect::new(CanvasPoint::new(-690., 0.), CanvasSize::new(300., 300.));
    let id = graph.add_node(
        card(-476., 80.)
            .with_origin((0.3, 0.))
            .with_extent(NodeExtent::Rect(extent)),
    );
    let reference = graph.add_node(card(400., 200.));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    engine.set_layout_coordinate_policy(LayoutCoordinatePolicy::ProjectedView);
    engine.sync(&store);
    let batch = plan_match_size(
        &store,
        engine.view(),
        &store.policy(),
        [id],
        MatchSizeAxis::Width,
        MatchSizeTarget::Reference(reference),
    )
    .unwrap();
    assert!(matches!(
        store.apply_change_batch(&batch),
        ApplyOutcome::Applied(_)
    ));
    let rect = synced(&store).node_rect(&store, id).unwrap();
    assert!(extent.contains_rect(rect));
    assert_eq!(rect.size.width, 122.857_13);
}

#[test]
fn guarded_undo_preserves_remote_reconnect_after_port_recreation() {
    let (mut graph, [a, b, c]) = cards();
    let d = graph.add_node(card(700., 100.));
    let out = graph.add_port(Port::new(a, "out", PortDirection::Out));
    let input = graph.add_port(Port::new(b, "input", PortDirection::In));
    let c_input = graph.add_port(Port::new(c, "input", PortDirection::In));
    let d_input = graph.add_port(Port::new(d, "input", PortDirection::In));
    let edge = graph.add_edge(Edge::between_ports(a, out, b, input));
    let mut store = GraphStore::new(graph);
    store
        .transaction(|tx| {
            tx.reconnect(
                edge,
                EdgeEndpoint::Target,
                ConnectionEndpoint::port(c, c_input),
            )?;
            let mut replacement = tx.remove_port(input)?;
            replacement.key = "replacement".into();
            tx.add_port(replacement)?;
            tx.reconnect(
                edge,
                EdgeEndpoint::Target,
                ConnectionEndpoint::port(b, input),
            )?;
            Ok::<_, StoreError>(())
        })
        .unwrap();
    store
        .remote_transaction(|tx| {
            tx.reconnect(
                edge,
                EdgeEndpoint::Target,
                ConnectionEndpoint::port(d, d_input),
            )
        })
        .unwrap();
    assert!(store.undo());
    let edge_after = store.edge(edge).unwrap();
    assert_eq!(edge_after.target, d);
    assert_eq!(edge_after.target_anchor, EdgeAnchor::port(d_input));
}

#[test]
fn guarded_undo_preserves_remote_reparent_after_parent_recreation() {
    let (mut graph, [parent, child, other]) = cards();
    graph.nodes.get_mut(&parent).unwrap().is_container = true;
    graph.nodes.get_mut(&other).unwrap().is_container = true;
    graph.nodes.get_mut(&child).unwrap().container = Some(parent);
    graph.nodes.get_mut(&child).unwrap().branch_parent = Some(parent);
    let mut replacement = graph.nodes[&parent].clone();
    replacement.pos = point(200.);
    let mut store = GraphStore::new(graph);
    store
        .transaction(|tx| {
            tx.delete([parent], []);
            tx.add_node_with_ports(replacement, [])?;
            tx.set_container(child, Some(parent))?;
            tx.reparent_branch(child, Some(parent), 0, None)?;
            Ok::<_, StoreError>(())
        })
        .unwrap();
    store
        .remote_transaction(|tx| {
            tx.set_container(child, Some(other))?;
            tx.reparent_branch(child, Some(other), 0, None)
        })
        .unwrap();
    assert!(store.undo());
    assert_eq!(store.node(child).unwrap().branch_parent, Some(other));
    assert_eq!(store.node(child).unwrap().container, Some(other));
    assert!(store.redo());
    assert_eq!(store.node(child).unwrap().branch_parent, Some(other));
    assert_eq!(store.node(child).unwrap().container, Some(other));
}

fn check_reconnected_delete(port_only: bool) {
    let (mut graph, [a, b, c]) = cards();
    let out = graph.add_port(Port::new(a, "out", PortDirection::Out));
    let input = graph.add_port(Port::new(b, "in", PortDirection::In));
    let other = graph.add_port(Port::new(c, "in", PortDirection::In));
    let edge = graph.add_edge(Edge::between_ports(a, out, b, input));
    let mut store = GraphStore::new(graph);
    if port_only {
        store.remove_port(input).unwrap();
    } else {
        store.delete([b], []);
    }
    assert!(store.undo());
    store
        .remote_transaction(|tx| {
            tx.reconnect(
                edge,
                EdgeEndpoint::Target,
                ConnectionEndpoint::port(c, other),
            )
        })
        .unwrap();
    let live = store.graph().clone();
    assert_eq!(
        store.redo_receipt(),
        UndoOutcome::Empty {
            skipped_conflicted: 1
        }
    );
    assert_eq!(&live, store.graph());
    assert_eq!(store.edge(edge).unwrap().target, c);
}

#[test]
fn redo_node_delete_cannot_remove_a_reconnected_edge() {
    check_reconnected_delete(false);
}

#[test]
fn redo_port_delete_cannot_remove_a_reconnected_edge() {
    check_reconnected_delete(true);
}

#[test]
fn strict_disconnect_undo_rejects_reversed_ports() {
    let (mut graph, [a, b, _]) = cards();
    let out = graph.add_port(Port::new(a, "out", PortDirection::Out));
    let input = graph.add_port(Port::new(b, "in", PortDirection::In));
    let edge = graph.add_edge(Edge::between_ports(a, out, b, input));
    let mut store = GraphStore::new(graph)
        .with_policy(GraphPolicy::default().with_connection_mode(ConnectionMode::Strict));
    store.disconnect(edge).unwrap();
    store
        .remote_transaction(|tx| {
            for (id, direction) in [(out, PortDirection::In), (input, PortDirection::Out)] {
                let mut port = tx.remove_port(id)?;
                port.direction = direction;
                assert_eq!(tx.add_port(port)?, id);
            }
            Ok(())
        })
        .unwrap();
    assert_eq!(
        store.undo_receipt(),
        UndoOutcome::Empty {
            skipped_conflicted: 1
        }
    );
    assert!(store.edge(edge).is_none());
}

#[test]
fn guarded_translation_checks_both_text_and_expected_point() {
    let label = |text: &str, x| {
        EdgeLabel::new(text).with_placement(EdgeLabelPlacement::CanvasPoint(point(x)))
    };
    for replacement in [label("B", 80.), label("B", 40.), label("A", 80.)] {
        let (mut graph, [a, b, _]) = cards();
        let edge = graph.add_edge(Edge::between_nodes(a, b).with_extra_label(label("A", 30.)));
        let mut store = GraphStore::new(graph);
        let batch = ChangeBatch::new(vec![GraphChange::TranslateEdgeExtraLabels {
            edge,
            delta: point(10.),
        }]);
        assert!(matches!(
            store.apply_change_batch(&batch),
            ApplyOutcome::Applied(_)
        ));
        store
            .apply_remote_changes(&[GraphChange::SetEdgeExtraLabels {
                edge,
                labels: vec![replacement.clone()],
            }])
            .unwrap();
        assert_eq!(
            store.undo_receipt(),
            UndoOutcome::Empty {
                skipped_conflicted: 1
            }
        );
        assert_eq!(store.graph().edges[&edge].extra_labels, [replacement]);
    }
}

#[test]
fn reverted_moves_do_not_claim_a_later_remote_position() {
    let (graph, [a, b, _]) = cards();
    let mut store = GraphStore::new(graph);
    store
        .transaction(|tx| {
            tx.move_nodes([(a, point(10.))])?;
            tx.move_nodes([(a, point(0.))])?;
            tx.set_nodes_muted([b], true)?;
            Ok(())
        })
        .unwrap();
    store
        .remote_transaction(|tx| tx.move_nodes([(a, point(90.))]))
        .unwrap();
    assert!(store.undo());
    assert!(!store.node(b).unwrap().muted);
    assert_eq!(store.node(a).unwrap().pos, point(90.));
    assert!(store.redo());
    assert!(store.node(b).unwrap().muted);
    assert_eq!(store.node(a).unwrap().pos, point(90.));
}

#[test]
fn unchanged_siblings_keep_remote_order_after_undo() {
    let (mut graph, [a, b, c]) = cards();
    for (id, order) in [(a, 0), (b, 10), (c, 20)] {
        graph.nodes.get_mut(&id).unwrap().sibling_order = order;
    }
    let mut store = GraphStore::new(graph);
    store.reorder_siblings(None, vec![a, c, b]).unwrap();
    store
        .remote_transaction(|tx| tx.reparent_branch(a, None, 40, None))
        .unwrap();
    assert!(store.undo());
    assert_eq!(
        [a, b, c].map(|id| store.node(id).unwrap().sibling_order),
        [40, 10, 20]
    );
}

#[test]
fn reverted_fields_on_dirty_records_survive_remote_edits() {
    let (mut graph, [a, b, _]) = cards();
    let original = EdgeRoute::orthogonal();
    let edge = graph.add_edge(Edge::between_nodes(a, b).with_route(original));
    let mut store = GraphStore::new(graph);
    store
        .transaction(|tx| {
            tx.set_nodes_locked([a], true)?;
            tx.set_nodes_locked([a], false)?;
            tx.resize_node(a, NodeSizing::fixed(120., 70.))?;
            tx.resize_node(a, NodeSizing::fixed(100., 80.))?;
            tx.set_edge_label(edge, Some("temporary".into()))?;
            tx.set_edge_label(edge, None)?;
            tx.set_edge_route(edge, EdgeRoute::shader_noodle(), None)?;
            tx.set_edge_route(edge, original, Some(vec![point(50.)]))?;
            Ok(())
        })
        .unwrap();
    let remote_route = EdgeRoute::orthogonal().with_center(Some(point(55.)));
    store
        .remote_transaction(|tx| {
            tx.resize_node(a, NodeSizing::fixed(150., 80.))?;
            tx.set_nodes_locked([a], true)?;
            tx.set_edge_label(edge, Some("remote".into()))?;
            tx.set_edge_route(edge, remote_route, None)?;
            Ok(())
        })
        .unwrap();
    assert!(store.undo());
    assert!(store.node(a).unwrap().locked);
    assert_eq!(store.node(a).unwrap().sizing, NodeSizing::fixed(150., 60.));
    let restored = store.edge(edge).unwrap();
    assert_eq!(restored.label.as_deref(), Some("remote"));
    assert_eq!(restored.route, remote_route);
    assert!(restored.waypoints.is_empty());
}

#[test]
fn reorder_under_a_temporary_parent_keeps_only_the_net_order_change() {
    let (mut graph, [a, b, c]) = cards();
    let child = graph.nodes.get_mut(&c).unwrap();
    child.branch_parent = Some(a);
    child.sibling_order = 20;
    let mut store = GraphStore::new(graph.clone());
    store
        .transaction(|tx| {
            tx.reparent_branch(c, Some(b), 20, None)?;
            tx.reorder_siblings(Some(b), vec![c])?;
            tx.reparent_branch(c, Some(a), 0, None)?;
            Ok(())
        })
        .unwrap();
    let final_graph = store.graph().clone();
    assert!(store.undo());
    assert_eq!(store.graph(), &graph);
    assert!(store.redo());
    assert_eq!(store.graph(), &final_graph);
    store
        .remote_transaction(|tx| tx.set_nodes_muted([a], true))
        .unwrap();
    assert!(store.undo());
    assert_eq!(store.node(c).unwrap().branch_parent, Some(a));
    assert_eq!(store.node(c).unwrap().sibling_order, 20);
    assert!(store.node(a).unwrap().muted);
}

#[test]
fn guarded_history_reattaches_children_when_a_parent_id_is_reused() {
    let (mut graph, [parent, child, other]) = cards();
    graph.nodes.get_mut(&parent).unwrap().is_container = true;
    let member = graph.nodes.get_mut(&child).unwrap();
    member.branch_parent = Some(parent);
    member.container = Some(parent);
    let mut replacement = graph.nodes[&parent].clone();
    replacement.pos = point(200.);
    let mut store = GraphStore::new(graph);
    store
        .transaction(|tx| {
            tx.delete([parent], []);
            assert_eq!(tx.add_node_with_ports(replacement, [])?, parent);
            tx.reparent_branch(child, Some(parent), 0, None)?;
            tx.set_container(child, Some(parent))?;
            Ok(())
        })
        .unwrap();
    store
        .remote_transaction(|tx| tx.move_nodes([(other, point(600.))]))
        .unwrap();
    let check = |store: &GraphStore, x| {
        assert_eq!(store.node(parent).unwrap().pos, point(x));
        assert_eq!(store.node(child).unwrap().branch_parent, Some(parent));
        assert_eq!(store.node(child).unwrap().container, Some(parent));
        assert_eq!(store.node(other).unwrap().pos, point(600.));
    };
    assert!(store.undo());
    check(&store, 0.);
    assert!(store.redo());
    check(&store, 200.);
}

#[test]
fn history_preserves_intermediate_edits_for_insertions_and_deletions() {
    let (graph, [a, ..]) = cards();
    let mut store = GraphStore::new(graph.clone());
    let added = store
        .transaction(|tx| {
            let id = tx.add_node_with_ports(card(10., 80.), [])?;
            tx.move_nodes([(a, point(50.)), (id, point(90.))])?;
            tx.delete([a], []);
            Ok(id)
        })
        .unwrap();
    let after = store.graph().clone();
    assert!(store.undo());
    assert_eq!(store.graph(), &graph);
    assert!(store.redo());
    assert_eq!(store.graph(), &after);
    assert_eq!(store.node(added).unwrap().pos, point(90.));
}
