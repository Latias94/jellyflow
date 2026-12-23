use jellyflow::store::{ApplyOutcome, ChangeReceipt, CommitError, PasteOutcome};
use jellyflow::{
    CanvasPoint, ChangeBatch, ConnectionDecision, ConnectionEndpoint, ConnectionRejection, Edge,
    EdgeAnchor, EdgeEndpoint, EdgeKind, EdgeReconnectable, EdgeRoute, Graph, GraphChange,
    GraphCommandTarget, GraphDelta, GraphId, GraphPolicy, GraphRevisions, GraphSource, GraphStore,
    Node, NodeId, NodeSizing, Port, PortCapacity, PortDirection, StoreError,
    evaluate_port_connection,
};

fn node(graph: &mut Graph, x: f32) -> NodeId {
    graph.add_node(Node::new("node", CanvasPoint::new(x, 0.0), ()))
}

fn move_node(node: NodeId, x: f32) -> GraphChange {
    GraphChange::MoveNodes(vec![(node, CanvasPoint::new(x, 0.0))])
}

fn applied(outcome: ApplyOutcome) -> ChangeReceipt {
    let ApplyOutcome::Applied(receipt) = outcome else {
        panic!("expected an applied batch, got {outcome:?}");
    };
    receipt
}

#[test]
fn batch_from_another_document_is_rejected_even_with_matching_revisions_and_node_ids() {
    let first_id = GraphId::from_u64(1);
    let second_id = GraphId::from_u64(2);
    let node_id = NodeId::from_u64(1);
    let make_graph = |id, x| {
        let mut graph: Graph = Graph::with_id(id);
        graph.add_node(Node::new("card", CanvasPoint::new(x, 0.0), ()).with_id(node_id));
        graph
    };
    let mut first = GraphStore::new(make_graph(first_id, 0.0));
    let mut second = GraphStore::new(make_graph(second_id, 900.0));
    let before = second.graph().clone();
    let revisions = first.revisions();
    let batch = ChangeBatch::new(vec![move_node(node_id, 20.0)])
        .with_source_id(first_id)
        .with_expected_topology_rev(revisions.topology)
        .with_expected_geometry_rev(revisions.geometry);

    assert_eq!(revisions, GraphRevisions::default());
    assert_eq!(second.revisions(), revisions);
    let error = CommitError::StaleDocument {
        expected: first_id,
        actual: second_id,
    };
    assert_eq!(batch.validate(&second), Err(error.clone()));
    assert_eq!(
        GraphCommandTarget::apply_change_batch(&mut second, &batch),
        ApplyOutcome::Rejected(error)
    );
    assert_eq!(second.graph(), &before);
    assert_eq!(second.revisions(), revisions);
    assert!(!second.can_undo());

    let receipt = applied(first.apply_change_batch(&batch));
    assert_eq!(receipt.document, first_id);
    assert_eq!(receipt.revisions, first.revisions());
    assert_eq!(receipt.delta.dirty_nodes, [node_id]);
    assert_eq!(
        first.graph().nodes[&node_id].pos,
        CanvasPoint::new(20.0, 0.0)
    );
}

#[test]
fn topology_and_geometry_stamps_are_checked_independently() {
    let mut graph: Graph = Graph::new();
    let id = node(&mut graph, 0.0);
    let mut store = GraphStore::new(graph);
    store
        .move_nodes([(id, CanvasPoint::new(10.0, 0.0))])
        .unwrap();
    let before = store.graph().clone();
    let revisions = store.revisions();
    let batch = ChangeBatch::new(vec![move_node(id, 20.0)])
        .with_expected_topology_rev(revisions.topology)
        .with_expected_geometry_rev(0);
    assert_eq!(
        store.apply_change_batch(&batch),
        ApplyOutcome::Rejected(CommitError::StaleRevision {
            expected_topology: Some(revisions.topology),
            actual_topology: revisions.topology,
            expected_geometry: Some(0),
            actual_geometry: revisions.geometry,
        })
    );
    assert_eq!(store.graph(), &before);
    assert_eq!(store.revisions(), revisions);
    assert!(matches!(
        batch.validate(store.graph()),
        Err(CommitError::Validation(_))
    ));

    store.set_collapsed(id, true).unwrap();
    let before = store.graph().clone();
    let actual = store.revisions();
    assert_eq!(
        store.apply_change_batch(&batch.with_expected_geometry_rev(actual.geometry)),
        ApplyOutcome::Rejected(CommitError::StaleRevision {
            expected_topology: Some(revisions.topology),
            actual_topology: actual.topology,
            expected_geometry: Some(actual.geometry),
            actual_geometry: actual.geometry,
        })
    );
    assert_eq!(store.graph(), &before);
    assert_eq!(store.revisions(), actual);

    let geometry_only =
        ChangeBatch::new(vec![move_node(id, 30.0)]).with_expected_geometry_rev(actual.geometry);
    let mixed = ChangeBatch::new(vec![
        move_node(id, 25.0),
        GraphChange::SetCollapsed {
            node: id,
            collapsed: false,
        },
    ]);
    let receipt = applied(store.apply_change_batch(&mixed));
    assert_eq!(receipt.revisions.topology, actual.topology + 1);
    assert_eq!(receipt.revisions.geometry, actual.geometry + 1);
    assert!(receipt.delta.hierarchy_changed);
    assert!(matches!(
        store.apply_change_batch(&geometry_only),
        ApplyOutcome::Rejected(CommitError::StaleRevision { .. })
    ));
    assert_eq!(store.graph().nodes[&id].pos, CanvasPoint::new(25.0, 0.0));
}

#[test]
fn splice_requires_explicit_permission_to_evict_either_half() {
    for occupied_input in [true, false] {
        let mut graph: Graph = Graph::new();
        let source = node(&mut graph, 0.0);
        let middle = node(&mut graph, 50.0);
        let target = node(&mut graph, 100.0);
        let other = node(&mut graph, 150.0);
        let source_port = graph.add_port(Port::new(source, "out", PortDirection::Out));
        let target_port = graph.add_port(Port::new(target, "in", PortDirection::In));
        let middle_in = graph.add_port(Port::new(middle, "in", PortDirection::In));
        let middle_out = graph.add_port(
            Port::new(middle, "out", PortDirection::Out).with_capacity(PortCapacity::Single),
        );
        let original = graph.add_edge(
            Edge::between_ports(source, source_port, target, target_port).with_label("signal"),
        );
        let occupied = if occupied_input {
            let other_port = graph.add_port(Port::new(other, "out", PortDirection::Out));
            graph.add_edge(Edge::between_ports(other, other_port, middle, middle_in))
        } else {
            let other_port = graph.add_port(Port::new(other, "in", PortDirection::In));
            graph.add_edge(Edge::between_ports(middle, middle_out, other, other_port))
        };
        let mut store = GraphStore::new(graph.clone()).with_policy(GraphPolicy::dag());
        let splice = |allow_replace_existing| GraphChange::SpliceNodeOntoEdge {
            edge: original,
            node: middle,
            in_anchor: EdgeAnchor::port(middle_in),
            out_anchor: EdgeAnchor::port(middle_out),
            allow_replace_existing,
        };

        let rejected = ChangeBatch::new(vec![move_node(middle, 60.0), splice(false)]);
        assert_eq!(
            store.apply_change_batch(&rejected),
            ApplyOutcome::Rejected(CommitError::SpliceWouldReplaceEdge {
                existing_edge: occupied,
            })
        );
        assert_eq!(
            store.splice_node_onto_edge(
                original,
                middle,
                EdgeAnchor::port(middle_in),
                EdgeAnchor::port(middle_out),
            ),
            Err(StoreError::SpliceWouldReplaceEdge {
                existing_edge: occupied
            })
        );
        assert_eq!(store.graph(), &graph);
        assert_eq!(store.revisions(), GraphRevisions::default());
        assert!(!store.can_undo());
        assert_eq!(store.is_port_connected(middle_in), occupied_input);
        assert_eq!(store.is_port_connected(middle_out), !occupied_input);
        assert!(store.is_port_connected(target_port));

        let receipt = applied(store.apply_change_batch(&ChangeBatch::new(vec![splice(true)])));
        let after = store.graph().clone();
        let mut removed = [original, occupied];
        removed.sort();
        let added: Vec<_> = after.edges.keys().copied().collect();
        assert_eq!(added.len(), 2);
        assert_eq!(receipt.delta.removed_edges, removed);
        assert_eq!(receipt.delta.added_edges, added);
        assert_eq!(receipt.summary.removed_edges, removed);
        assert_eq!(receipt.summary.added_edges, added);
        assert!(receipt.delta.dirty_edges.is_empty());
        assert!(receipt.delta.dirty_nodes.is_empty());
        assert!(!receipt.delta.hierarchy_changed);
        assert!(!receipt.full_resync);
        assert!(after.edges.values().any(|edge| {
            edge.source == source
                && edge.target == middle
                && edge.label.as_deref() == Some("signal")
        }));
        assert!(
            after
                .edges
                .values()
                .any(|edge| edge.source == middle && edge.target == target)
        );
        assert!(store.undo());
        assert_eq!(store.graph(), &graph);
        assert!(!store.can_undo());
        assert!(store.redo());
        assert_eq!(store.graph(), &after);
    }
}

#[test]
fn splice_rolls_back_when_the_domain_validator_rejects_the_second_half() {
    let mut graph: Graph = Graph::new();
    let source = node(&mut graph, 0.0);
    let middle = node(&mut graph, 50.0);
    let target = node(&mut graph, 100.0);
    let original = graph.add_edge(Edge::between_nodes(source, target));
    let mut store =
        GraphStore::new(graph.clone()).with_connection_validator(move |graph, from, to, _| {
            if from.node == middle && to.node == target {
                assert!(
                    graph
                        .edges
                        .values()
                        .any(|edge| edge.source == source && edge.target == middle)
                );
                return Err("domain rejected the second half".into());
            }
            Ok(())
        });
    let batch = ChangeBatch::new(vec![GraphChange::SpliceNodeOntoEdge {
        edge: original,
        node: middle,
        in_anchor: EdgeAnchor::default(),
        out_anchor: EdgeAnchor::default(),
        allow_replace_existing: false,
    }]);

    assert_eq!(
        store.apply_change_batch(&batch),
        ApplyOutcome::Rejected(CommitError::ConnectionRejected(
            ConnectionRejection::Custom("domain rejected the second half".into())
        ))
    );
    assert_eq!(store.graph(), &graph);
    assert_eq!(store.revisions(), GraphRevisions::default());
    assert!(!store.can_undo());
}

#[test]
fn dissolve_checks_deletability_and_reports_promotions_and_incident_edges() {
    let mut graph: Graph = Graph::new();
    let parent =
        graph.add_node(Node::new("frame", CanvasPoint::default(), ()).with_is_container(true));
    let mut middle = Node::new("middle", CanvasPoint::default(), ())
        .with_branch_parent(parent, 10)
        .with_container(parent)
        .with_is_container(true);
    middle.deletable = Some(false);
    let middle = graph.add_node(middle);
    let child = graph
        .add_node(Node::new("child", CanvasPoint::default(), ()).with_branch_parent(middle, 5));
    let member =
        graph.add_node(Node::new("member", CanvasPoint::default(), ()).with_container(middle));
    let source = node(&mut graph, 0.0);
    let target = node(&mut graph, 100.0);
    let mut incident = [
        graph.add_edge(Edge::between_nodes(source, middle)),
        graph.add_edge(Edge::between_nodes(middle, target)),
        graph.add_edge(Edge::reference(child, middle)),
    ];
    incident.sort();
    let batch = ChangeBatch::new(vec![GraphChange::DissolveNode { node: middle }]);
    let mut protected = GraphStore::new(graph.clone());
    assert_eq!(
        protected.apply_change_batch(&batch),
        ApplyOutcome::Rejected(CommitError::NotDeletable(middle))
    );
    assert_eq!(
        protected.dissolve_node(middle),
        Err(StoreError::NotDeletable(middle))
    );
    assert_eq!(protected.graph(), &graph);
    assert_eq!(protected.revisions(), GraphRevisions::default());
    assert!(!protected.can_undo());

    graph.nodes.get_mut(&middle).unwrap().deletable = Some(true);
    let mut store = GraphStore::new(graph.clone());
    let receipt = applied(store.apply_change_batch(&batch));
    let bridge = store.graph().edges.values().next().unwrap();
    let mut promoted = [child, member];
    promoted.sort();
    assert_eq!(store.graph().edges.len(), 1);
    assert_eq!((bridge.source, bridge.target), (source, target));
    assert_eq!(store.graph().nodes[&child].branch_parent, Some(parent));
    assert_eq!(store.graph().nodes[&child].sibling_order, 5);
    assert_eq!(store.graph().nodes[&member].container, Some(parent));
    assert_eq!(receipt.delta.dirty_nodes, promoted);
    assert_eq!(receipt.delta.removed_nodes, [middle]);
    assert_eq!(receipt.delta.added_edges, [bridge.id]);
    assert_eq!(receipt.delta.removed_edges, incident);
    assert_eq!(receipt.summary.removed_nodes, [middle]);
    assert_eq!(receipt.summary.added_edges, [bridge.id]);
    assert_eq!(receipt.summary.removed_edges, incident);
    assert!(receipt.delta.hierarchy_changed);
    assert!(store.undo());
    assert_eq!(store.graph(), &graph);
    assert!(!store.can_undo());
}

#[test]
fn disconnect_respects_edge_deletability_and_splice_preserves_it() {
    let mut graph = Graph::new();
    let a = node(&mut graph, 0.0);
    let middle = node(&mut graph, 100.0);
    let b = node(&mut graph, 200.0);
    let mut protected = Edge::between_nodes(a, b);
    protected.deletable = Some(false);
    let edge = graph.add_edge(protected);
    let mut store = GraphStore::new(graph.clone());
    assert_eq!(
        store.apply_change_batch(&ChangeBatch::new(vec![GraphChange::Disconnect(edge)])),
        ApplyOutcome::Noop
    );
    assert_eq!(store.graph(), &graph);
    assert!(!store.can_undo());

    let splice = vec![GraphChange::SpliceNodeOntoEdge {
        edge,
        node: middle,
        in_anchor: EdgeAnchor::default(),
        out_anchor: EdgeAnchor::default(),
        allow_replace_existing: false,
    }];
    assert_eq!(
        store.apply_change_batch(&ChangeBatch::new(splice.clone())),
        ApplyOutcome::Rejected(CommitError::EdgeNotDeletable(edge))
    );
    assert_eq!(store.graph(), &graph);
    assert!(!store.can_undo());

    let receipt = applied(store.apply_remote_changes(&splice).unwrap());
    assert_eq!(receipt.delta.removed_edges, [edge]);
    assert_eq!(receipt.delta.added_edges.len(), 2);
    assert!(
        store
            .graph()
            .edges
            .values()
            .all(|edge| edge.deletable == Some(false))
    );
    assert!(!store.can_undo());
}

#[test]
fn dissolve_tries_another_single_output_instead_of_replacing_its_first_bridge() {
    let mut graph = Graph::new();
    let a = node(&mut graph, 0.0);
    let d = node(&mut graph, 0.0);
    let m = node(&mut graph, 100.0);
    let b = node(&mut graph, 200.0);
    let c = node(&mut graph, 200.0);
    let a_out =
        graph.add_port(Port::new(a, "out", PortDirection::Out).with_capacity(PortCapacity::Single));
    let d_out =
        graph.add_port(Port::new(d, "out", PortDirection::Out).with_capacity(PortCapacity::Single));
    for (source, port) in [(a, a_out), (d, d_out)] {
        graph.add_edge(Edge::with_anchors(
            source,
            EdgeAnchor::Port(port),
            m,
            EdgeAnchor::default(),
            (),
        ));
    }
    graph.add_edge(Edge::between_nodes(m, b));
    graph.add_edge(Edge::between_nodes(m, c));
    let mut store = GraphStore::new(graph.clone());
    let receipt =
        applied(
            store.apply_change_batch(&ChangeBatch::new(vec![GraphChange::DissolveNode {
                node: m,
            }])),
        );
    assert_eq!(receipt.delta.added_edges.len(), 2);
    assert_eq!(store.graph().edges.len(), 2);
    for port in [a_out, d_out] {
        assert_eq!(
            store
                .graph()
                .edges
                .values()
                .filter(|edge| edge.source_anchor == EdgeAnchor::Port(port))
                .count(),
            1
        );
    }
    for target in [b, c] {
        assert_eq!(
            store
                .graph()
                .edges
                .values()
                .filter(|edge| edge.target == target)
                .count(),
            1
        );
    }
    let dissolved = store.graph().clone();
    assert!(store.undo());
    assert_eq!(store.graph(), &graph);
    assert!(!store.can_undo());
    assert!(store.redo());
    assert_eq!(store.graph(), &dissolved);
}

#[test]
fn read_only_policy_overrides_editable_objects_and_preserves_history_and_copy() {
    let preset = GraphPolicy::read_only();
    assert!(preset.is_read_only() && preset.default_selectable);
    assert!(!preset.default_draggable && !preset.default_deletable);
    assert!(!preset.default_resizable && !preset.replace_on_single_capacity);
    assert_eq!(
        preset.default_reconnectable,
        jellyflow::EdgeReconnectable::None
    );
    let mut graph: Graph = Graph::new();
    let mut a = Node::new("editable", CanvasPoint::default(), ()).with_resizable(true);
    a.draggable = Some(true);
    a.deletable = Some(true);
    let a = graph.add_node(a);
    let b = node(&mut graph, 100.0);
    let from = graph.add_port(Port::new(a, "out", PortDirection::Out));
    let to = graph.add_port(Port::new(b, "in", PortDirection::In));
    let mut edge = Edge::between_ports(a, from, b, to);
    edge.deletable = Some(true);
    edge.reconnectable = Some(EdgeReconnectable::Both);
    let edge = graph.add_edge(edge);
    let mut store = GraphStore::new(graph);
    store.apply_changes(&[move_node(a, 5.0)]).unwrap();
    store.apply_changes(&[move_node(a, 10.0)]).unwrap();
    assert!(store.undo());
    let before = store.graph().clone();
    let revisions = store.revisions();
    store.set_policy(GraphPolicy::read_only());
    let policy = GraphSource::policy(&store);
    let facts = store.node(a).unwrap();
    let edge_facts = store.edge(edge).unwrap();
    assert!(policy.is_read_only());
    assert!(policy.node_selectable(&facts));
    assert!(policy.edge_selectable(&edge_facts));
    assert!(!policy.node_draggable(&facts));
    assert!(!policy.node_resizable(&facts));
    assert!(!policy.node_deletable(&facts));
    assert!(!policy.edge_deletable(&edge_facts));
    assert!(!policy.edge_reconnectable(&edge_facts, EdgeEndpoint::Target));
    let rejected = ConnectionDecision::Rejected(ConnectionRejection::ReadOnly);
    assert_eq!(
        store.evaluate_port_connection(from, to, Some(edge)),
        rejected
    );
    assert_eq!(
        evaluate_port_connection(&store, &policy, from, to, Some(edge), None),
        rejected
    );
    assert_eq!(
        store.evaluate_connection(
            ConnectionEndpoint::floating(a),
            ConnectionEndpoint::floating(b),
            EdgeKind::Flow,
            None,
        ),
        rejected
    );

    for change in [
        move_node(a, 30.0),
        GraphChange::ResizeNode {
            node: a,
            sizing: NodeSizing::fixed(20.0, 30.0),
        },
        GraphChange::SetEdgeRoute {
            edge,
            route: EdgeRoute::Straight,
            waypoints: None,
        },
        GraphChange::Connect {
            source: a,
            source_anchor: EdgeAnchor::default(),
            target: b,
            target_anchor: EdgeAnchor::default(),
            kind: EdgeKind::Flow,
        },
        GraphChange::Disconnect(edge),
        GraphChange::Delete {
            nodes: vec![a],
            edges: vec![edge],
        },
    ] {
        assert_eq!(
            store.apply_change_batch(&ChangeBatch::new(vec![change])),
            ApplyOutcome::Rejected(CommitError::ReadOnly)
        );
    }
    assert!(GraphCommandTarget::copy_selection(&mut store, &[a]));
    assert_eq!(
        GraphCommandTarget::paste_clipboard(&mut store, CanvasPoint::new(12.0, 0.0)),
        PasteOutcome::Rejected(CommitError::ReadOnly)
    );
    assert_eq!(
        store.duplicate_nodes([a], CanvasPoint::new(12.0, 0.0)),
        Err(StoreError::ReadOnly)
    );
    assert!(!GraphCommandTarget::undo(&mut store));
    assert!(!GraphCommandTarget::redo(&mut store));
    assert_eq!(store.graph(), &before);
    assert_eq!(store.revisions(), revisions);
    assert!(store.can_undo());
    assert!(store.can_redo());
}

#[test]
fn existing_reference_links_participate_in_cycle_checks_when_enabled() {
    let mut graph: Graph = Graph::new();
    let a = node(&mut graph, 0.0);
    let b = node(&mut graph, 100.0);
    graph.add_edge(Edge::reference(b, a));
    for kind in [EdgeKind::Flow, EdgeKind::Reference] {
        for enforce in [false, true] {
            let mut policy = GraphPolicy::dag();
            policy.enforce_cycles_on_reference = enforce;
            let mut store = GraphStore::new(graph.clone()).with_policy(policy);
            let decision = store.evaluate_connection(
                ConnectionEndpoint::floating(a),
                ConnectionEndpoint::floating(b),
                kind,
                None,
            );
            let outcome = store.apply_change_batch(&ChangeBatch::new(vec![GraphChange::Connect {
                source: a,
                source_anchor: EdgeAnchor::default(),
                target: b,
                target_anchor: EdgeAnchor::default(),
                kind,
            }]));
            if enforce {
                assert_eq!(
                    decision,
                    ConnectionDecision::Rejected(ConnectionRejection::CycleDetected)
                );
                assert_eq!(
                    outcome,
                    ApplyOutcome::Rejected(CommitError::ConnectionRejected(
                        ConnectionRejection::CycleDetected
                    ))
                );
                assert_eq!(store.graph(), &graph);
                assert_eq!(store.revisions(), GraphRevisions::default());
            } else {
                assert!(decision.is_allowed());
                assert_eq!(applied(outcome).delta.added_edges.len(), 1);
            }
        }
    }
}

#[test]
fn geometry_receipt_contains_only_net_dirty_facts() {
    let mut graph: Graph = Graph::new();
    let a = node(&mut graph, 0.0);
    let b = node(&mut graph, 100.0);
    let edge = graph.add_edge(Edge::between_nodes(a, b));
    let size = NodeSizing::fixed(30.0, 20.0);
    let mut store = GraphStore::new(graph.clone());
    let batch = ChangeBatch::new(vec![
        move_node(a, 20.0),
        move_node(b, 105.0),
        GraphChange::ResizeNode {
            node: a,
            sizing: size,
        },
        move_node(b, 100.0),
        GraphChange::SetEdgeRoute {
            edge,
            route: EdgeRoute::polyline(),
            waypoints: Some(vec![CanvasPoint::new(35.0, 10.0)]),
        },
    ]);
    let receipt = applied(store.apply_change_batch(&batch));
    let mut delta = GraphDelta::default();
    delta.dirty_nodes.push(a);
    delta.dirty_edges.push(edge);
    delta.geometry_changed = true;
    assert_eq!(receipt.delta, delta);
    assert!(receipt.summary.changed);
    assert!(!receipt.full_resync);
    assert_eq!(receipt.revisions.topology, 0);
    assert_eq!(receipt.revisions.geometry, 1);
    assert_eq!(store.graph().nodes[&a].sizing, size);
    assert_eq!(store.graph().edges[&edge].route, EdgeRoute::polyline());
    assert!(store.undo());
    assert_eq!(store.graph(), &graph);
    assert!(!store.can_undo());
}

#[test]
fn batch_receipt_excludes_connections_added_and_evicted_inside_the_batch() {
    let mut graph: Graph = Graph::new();
    let original_source = node(&mut graph, 0.0);
    let transient_source = node(&mut graph, 20.0);
    let final_source = node(&mut graph, 40.0);
    let target = node(&mut graph, 100.0);
    let input = graph.add_port(Port::new(target, "in", PortDirection::In));
    let original = graph.add_edge(Edge::with_anchors(
        original_source,
        EdgeAnchor::default(),
        target,
        EdgeAnchor::port(input),
        (),
    ));
    let connect = |source| GraphChange::Connect {
        source,
        source_anchor: EdgeAnchor::default(),
        target,
        target_anchor: EdgeAnchor::port(input),
        kind: EdgeKind::Flow,
    };
    let mut store = GraphStore::new(graph.clone());
    let receipt = applied(store.apply_change_batch(&ChangeBatch::new(vec![
        connect(transient_source),
        connect(final_source),
    ])));
    assert_eq!(store.graph().edges.len(), 1);
    let edge = store.graph().edges.values().next().unwrap();
    assert_eq!(edge.source, final_source);
    assert_eq!(receipt.delta.added_edges, [edge.id]);
    assert_eq!(receipt.summary.added_edges, [edge.id]);
    assert_eq!(receipt.delta.removed_edges, [original]);
    assert_eq!(receipt.summary.removed_edges, [original]);
    assert!(receipt.delta.dirty_edges.is_empty());
    assert!(store.undo());
    assert_eq!(store.graph(), &graph);
}

#[test]
fn net_noop_commands_and_snapshot_edits_preserve_redo_and_revisions() {
    let mut graph: Graph = Graph::new();
    let id = node(&mut graph, 0.0);
    let mut store = GraphStore::new(graph.clone());
    store.apply_changes(&[move_node(id, 10.0)]).unwrap();
    assert!(store.undo());
    let revisions = store.revisions();

    assert_eq!(store.mutate(|graph| graph.nodes.len()).unwrap(), 1);
    let batch = ChangeBatch::new(vec![
        move_node(id, 20.0),
        GraphChange::SetCollapsed {
            node: id,
            collapsed: true,
        },
        move_node(id, 0.0),
        GraphChange::SetCollapsed {
            node: id,
            collapsed: false,
        },
    ]);
    assert_eq!(store.apply_change_batch(&batch), ApplyOutcome::Noop);
    assert_eq!(
        store.apply_change_batch(&ChangeBatch::default()),
        ApplyOutcome::Noop
    );
    assert_eq!(store.revisions(), revisions);
    assert_eq!(store.graph(), &graph);
    assert!(!store.can_undo());
    assert!(store.redo());
    assert_eq!(store.graph().nodes[&id].pos, CanvasPoint::new(10.0, 0.0));
}

#[test]
fn clipboard_distinguishes_empty_and_rejected_and_cascades_a_fixed_step() {
    let mut graph: Graph = Graph::new();
    let a = node(&mut graph, 0.0);
    let b = node(&mut graph, 100.0);
    graph.add_edge(Edge::between_nodes(a, b));
    let mut store = GraphStore::new(graph);
    let step = CanvasPoint::new(24.0, -8.0);

    assert_eq!(store.paste_from_clipboard(step), PasteOutcome::Empty);
    assert_eq!(store.revisions(), GraphRevisions::default());
    assert!(!store.can_undo());
    assert!(store.copy_to_clipboard([a, b]));
    assert!(matches!(
        store.paste_from_clipboard(CanvasPoint::new(f32::NAN, 0.0)),
        PasteOutcome::Rejected(CommitError::InvalidGeometry)
    ));
    assert_eq!(store.revisions(), GraphRevisions::default());
    assert!(!store.can_undo());

    for count in 1..=3 {
        let PasteOutcome::Inserted { nodes, edges } =
            GraphCommandTarget::paste_clipboard(&mut store, step)
        else {
            panic!("expected a pasted subgraph");
        };
        let [edge] = edges.as_slice() else {
            panic!("expected one pasted edge");
        };
        let edge = &store.graph().edges[edge];
        assert_eq!(nodes.len(), 2);
        assert!(nodes.contains(&edge.source));
        assert!(nodes.contains(&edge.target));
        let scale = count as f32;
        assert_eq!(
            store.graph().nodes[&edge.source].pos,
            CanvasPoint::new(step.x * scale, step.y * scale)
        );
        assert_eq!(
            store.graph().nodes[&edge.target].pos,
            CanvasPoint::new(100.0 + step.x * scale, step.y * scale)
        );
    }
    assert!(store.undo());
    assert_eq!(store.graph().nodes.len(), 6);
    assert_eq!(store.graph().edges.len(), 3);
}

#[test]
fn external_targets_can_build_receipts_and_request_a_full_resync() {
    let document = GraphId::from_u64(3);
    let mut delta = GraphDelta::default();
    delta.added_nodes.push(NodeId::from_u64(1));
    assert!(!delta.is_empty());
    let precise = ChangeReceipt::new(document, GraphRevisions::default(), delta);
    assert!(!precise.full_resync);
    let full = ChangeReceipt::new(document, GraphRevisions::default(), GraphDelta::default())
        .with_full_resync(true);
    assert_eq!(full.document, document);
    assert!(full.summary.changed && full.full_resync);
}

#[test]
fn unstamped_and_legacy_serialized_changes_remain_readable() {
    let mut policy = serde_json::to_value(GraphPolicy::default()).unwrap();
    policy.as_object_mut().unwrap().remove("read_only");
    assert!(
        !serde_json::from_value::<GraphPolicy>(policy)
            .unwrap()
            .is_read_only()
    );
    let batch: ChangeBatch = serde_json::from_value(serde_json::json!({
        "base_topology_rev": 2,
        "changes": [{ "SpliceNodeOntoEdge": {
            "edge": "00000000-0000-0000-0000-000000000001",
            "node": "00000000-0000-0000-0000-000000000002",
            "in_anchor": EdgeAnchor::default(), "out_anchor": EdgeAnchor::default()
        } }]
    }))
    .unwrap();
    assert_eq!(batch.source_id, None);
    assert_eq!(batch.expected_topology_rev, Some(2));
    assert_eq!(batch.expected_geometry_rev, None);
    assert!(matches!(
        batch.changes.as_slice(),
        [GraphChange::SpliceNodeOntoEdge {
            allow_replace_existing: false,
            ..
        }]
    ));
}

#[test]
fn splice_dissolve_round_trip_preserves_the_complete_edge() {
    use jellyflow::{EdgeLabel, EdgeMarkerKind};
    let mut graph: Graph = Graph::new();
    let [a, m, b] = [0., 200., 400.].map(|x| node(&mut graph, x));
    let mut edge = Edge::between_nodes(a, b)
        .with_route(EdgeRoute::polyline())
        .with_waypoints(vec![
            CanvasPoint::new(80., 70.),
            CanvasPoint::new(350., -50.),
        ])
        .with_label("main")
        .with_label_progress(0.25)
        .with_extra_label(EdgeLabel::new("extra"));
    edge.source_marker = EdgeMarkerKind::Circle;
    edge.target_marker = EdgeMarkerKind::Diamond;
    edge.interaction_width = Some(23.);
    edge.selectable = Some(false);
    edge.deletable = Some(true);
    edge.reconnectable = Some(EdgeReconnectable::None);
    edge.hidden = false;
    edge.z_index = Some(42);
    let original = graph.add_edge(edge);
    let mut store = GraphStore::new(graph.clone());
    store
        .splice_node_onto_edge(original, m, EdgeAnchor::default(), EdgeAnchor::default())
        .unwrap();
    let split = store.graph().clone();
    let bridge = store.dissolve_node(m).unwrap()[0];
    let mut expected = graph.edges[&original].clone();
    expected.id = bridge;
    assert_eq!(store.graph().edges[&bridge], expected);
    let joined = store.graph().clone();
    for state in [&split, &graph] {
        assert!(store.undo());
        assert_eq!(store.graph(), state);
    }
    for state in [&split, &joined] {
        assert!(store.redo());
        assert_eq!(store.graph(), state);
    }

    // Hidden edges reject local interactive splice, while trusted remote splice preserves `hidden`.
    let mut hidden_graph = graph;
    hidden_graph.edges.get_mut(&original).unwrap().hidden = true;
    let mut remote_store = GraphStore::new(hidden_graph.clone());
    assert_eq!(
        remote_store.splice_node_onto_edge(
            original,
            m,
            EdgeAnchor::default(),
            EdgeAnchor::default()
        ),
        Err(StoreError::EdgeNotDeletable(original))
    );
    let ((e1, e2), _) = remote_store
        .remote_transaction(|tx| {
            tx.splice_node_onto_edge(original, m, EdgeAnchor::default(), EdgeAnchor::default())
        })
        .unwrap();
    assert!(remote_store.graph().edges[&e1].hidden);
    assert!(remote_store.graph().edges[&e2].hidden);
    let (bridges, _) = remote_store
        .remote_transaction(|tx| tx.dissolve_node(m))
        .unwrap();
    let bridge = bridges[0];
    let mut expected_hidden = hidden_graph.edges[&original].clone();
    expected_hidden.id = bridge;
    assert_eq!(remote_store.graph().edges[&bridge], expected_hidden);
}

#[test]
fn dissolve_merges_both_label_sets_per_kind() {
    use jellyflow::{EdgeLabel, EdgeLabelPlacement};
    let mut graph: Graph = Graph::new();
    let [a, m, b] = [0., 200., 400.].map(|x| node(&mut graph, x));
    for kind in [EdgeKind::Flow, EdgeKind::Structural] {
        graph.add_edge(
            Edge::between_nodes(a, m)
                .with_kind(kind)
                .with_label("first")
                .with_extra_label(EdgeLabel::new("left")),
        );
        graph.add_edge(
            Edge::between_nodes(m, b)
                .with_kind(kind)
                .with_label("second")
                .with_label_progress(0.75)
                .with_extra_label(EdgeLabel::new("right")),
        );
    }
    let mut store = GraphStore::new(graph);
    let bridges = store.dissolve_node(m).unwrap();
    assert_eq!(bridges.len(), 2);
    for id in bridges {
        let edge = &store.graph().edges[&id];
        assert_eq!(edge.label.as_deref(), Some("first"));
        assert_eq!(
            edge.extra_labels,
            [
                EdgeLabel::new("left"),
                EdgeLabel::new("right"),
                EdgeLabel::new("second").with_placement(EdgeLabelPlacement::along_path(0.75))
            ]
        );
    }
}

#[test]
fn clone_panic_during_dissolve_replay_preserves_document_indexes_and_both_stacks() {
    use std::cell::Cell;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    thread_local! { static COUNTDOWN: Cell<usize> = const { Cell::new(0) }; }
    #[derive(Debug, PartialEq)]
    struct Payload;
    impl Clone for Payload {
        fn clone(&self) -> Self {
            COUNTDOWN.with(|count| {
                let n = count.get();
                count.set(n.saturating_sub(1));
                assert_ne!(n, 1, "injected payload failure");
            });
            Self
        }
    }
    let mut graph: Graph<(), Payload> = Graph::new();
    let [a, m, b] =
        [0., 200., 400.].map(|x| graph.add_node(Node::new("node", CanvasPoint::new(x, 0.), ())));
    for (from, to) in [(a, m), (m, b)] {
        graph.add_edge(Edge::with_anchors(
            from,
            EdgeAnchor::default(),
            to,
            EdgeAnchor::default(),
            Payload,
        ));
    }
    let mut store = GraphStore::new(graph.clone());
    store.dissolve_node(m).unwrap();
    let joined = store.graph().clone();
    for undo in [true, false] {
        let revisions = store.revisions();
        let before = store.graph().clone();
        COUNTDOWN.with(|n| n.set(2));
        assert!(
            catch_unwind(AssertUnwindSafe(|| if undo {
                store.undo()
            } else {
                store.redo()
            }))
            .is_err()
        );
        assert_eq!(store.revisions(), revisions);
        assert_eq!(store.graph(), &before);
        assert_eq!((store.can_undo(), store.can_redo()), (undo, !undo));
        for node in [a, m, b] {
            let mut actual = Vec::new();
            store.for_each_node_edge(node, &mut |id| actual.push(id));
            actual.sort();
            let expected: Vec<_> = before
                .edges
                .values()
                .filter(|e| e.source == node || e.target == node)
                .map(|e| e.id)
                .collect();
            assert_eq!(actual, expected);
        }
        if undo {
            assert!(store.undo());
            assert_eq!(store.graph(), &graph);
        } else {
            assert!(store.redo());
            assert_eq!(store.graph(), &joined);
        }
    }
}

#[test]
fn payload_snapshot_preserves_spatial_revisions_and_read_only_preserves_selection_policy() {
    let mut graph: Graph<u32> = Graph::new();
    let id = graph.add_node(Node::new("node", CanvasPoint::default(), 1));
    let mut store = GraphStore::new(graph).with_policy(GraphPolicy::dag().with_selectable(false));
    store
        .mutate(|g| g.nodes.get_mut(&id).unwrap().data = 2)
        .unwrap();
    assert!(store.undo());
    assert!(store.redo());
    let rev = store.revisions();
    assert_eq!((rev.topology, rev.geometry, rev.content), (0, 0, 3));
    let policy = jellyflow::ReadOnly::new(store).policy();
    assert!(policy.is_read_only());
    assert!(!policy.allow_cycles && !policy.default_selectable && !policy.default_draggable);
}

#[test]
fn coalescing_does_not_clone_after_writing_the_payload() {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    struct Data(u32, Arc<AtomicUsize>);
    impl Clone for Data {
        fn clone(&self) -> Self {
            assert!(
                self.1.fetch_add(1, Ordering::Relaxed) < 4,
                "unexpected post-write clone"
            );
            Self(self.0, self.1.clone())
        }
    }
    let count = Arc::new(AtomicUsize::new(0));
    let mut graph: Graph<Data> = Graph::new();
    let id = graph.add_node(Node::new(
        "card",
        CanvasPoint::default(),
        Data(0, count.clone()),
    ));
    let mut s = GraphStore::new(graph);
    for _ in 0..2 {
        s.update_node_data_coalesced(id, "typing", |payload| payload.0 += 1)
            .unwrap();
    }
    assert_eq!(s.graph().nodes[&id].data.0, 2);
    count.store(0, Ordering::Relaxed);
    assert!(s.undo());
    assert_eq!(s.graph().nodes[&id].data.0, 0);
    count.store(0, Ordering::Relaxed);
    assert!(s.redo());
    assert_eq!(s.graph().nodes[&id].data.0, 2);
}

#[test]
fn port_payload_change_and_cancelled_move_preserve_spatial_revisions() {
    let mut graph: Graph<(), (), i32> = Graph::new();
    let id = graph.add_node(Node::new("node", CanvasPoint::default(), ()));
    let port = graph.add_port(Port::with_data(id, "out", PortDirection::Out, 1));
    let mut s = GraphStore::new(graph);
    let before = s.revisions();
    let result = s
        .try_transaction_receipt_eq::<StoreError>(|tx| {
            let mut p = tx.remove_port(port)?;
            p.data = 2;
            tx.add_port(p)?;
            Ok(())
        })
        .unwrap();
    assert!(applied(result).delta.ports_changed);
    assert_eq!(s.revisions().topology, before.topology);
    assert_eq!(s.revisions().content, before.content + 1);
    assert!(s.undo());
    let rev = s.revisions();
    assert!(
        !s.move_nodes([
            (id, CanvasPoint::new(20., 5.)),
            (id, CanvasPoint::default())
        ])
        .unwrap()
    );
    assert_eq!(s.revisions(), rev);
    assert!(s.redo());
}
