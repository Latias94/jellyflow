use jellyflow::*;

fn node(id: u64) -> Node<i32> {
    Node::new("topic", CanvasPoint::default(), 42).with_id(NodeId::from_u64(id))
}

fn receipt(outcome: ApplyOutcome) -> ChangeReceipt {
    let ApplyOutcome::Applied(receipt) = outcome else {
        panic!("unexpected {outcome:?}")
    };
    assert!(!receipt.full_resync && receipt.summary.changed);
    receipt
}

fn children(source: &dyn GraphSource, parent: NodeId) -> Vec<NodeId> {
    let mut ids = Vec::new();
    source.for_each_branch_child(Some(parent), &mut |id| ids.push(id));
    ids
}

#[test]
fn live_queries_see_staged_indexes_and_failed_sub_batches_do_not_leak() {
    let mut graph = Graph::<i32>::new();
    let a = graph.add_node(node(1));
    let b = graph.add_node(node(2));
    assert_eq!(graph.index_capabilities(), GraphIndexCapabilities::NONE);
    let mut store = GraphStore::new(graph);
    assert_eq!(store.index_capabilities(), GraphIndexCapabilities::ALL);
    let base = store.revisions();
    let outcome = store
        .try_transaction_receipt::<StoreError>(|tx| {
            assert_eq!(tx.as_source().revisions(), None);
            assert_eq!(
                tx.as_source().index_capabilities(),
                GraphIndexCapabilities::ALL
            );
            assert!(children(&tx.as_source(), a).is_empty());
            let delta = tx.apply_changes(&[
                GraphChange::ReparentBranch {
                    node: b,
                    parent: Some(a),
                    sibling_order: 9,
                    side: None,
                },
                GraphChange::SetContainer {
                    node: b,
                    container: Some(a),
                },
            ])?;
            assert_eq!(delta.dirty_nodes, [b]);
            let port = tx.add_port(Port::new(a, "output", PortDirection::Out))?;
            let (edge, _) = tx.connect(
                ConnectionEndpoint::port(a, port),
                ConnectionEndpoint::new(b, EdgeAnchor::default()),
                EdgeKind::Flow,
            )?;
            let live = tx.as_source();
            assert_eq!(children(&live, a), [b]);
            let mut ports = Vec::new();
            live.for_each_port(&mut |port| ports.push((port.node, port.id)));
            assert_eq!(ports, [(a, port)]);
            assert_eq!(live.port(port).unwrap().node, a);
            let mut members = Vec::new();
            live.for_each_container_child(a, &mut |id| members.push(id));
            assert_eq!(members, [b]);
            let mut edges = Vec::new();
            live.for_each_port_edge(port, &mut |id| edges.push(id));
            live.for_each_node_edge(b, &mut |id| edges.push(id));
            assert_eq!(edges, [edge, edge]);
            assert!(
                tx.apply_changes(&[
                    GraphChange::Disconnect(edge),
                    GraphChange::SetBranchOffset {
                        node: b,
                        offset: CanvasPoint::new(f32::NAN, 0.0)
                    }
                ])
                .is_err()
            );
            assert!(tx.as_source().is_port_connected(port));
            Ok(())
        })
        .unwrap();
    let r = receipt(outcome);
    assert_eq!(r.base_revisions, Some(base));
    assert_eq!(r.document, store.source_id());
    assert!(r.delta.ports_changed && r.delta.hierarchy_changed);
    assert_eq!(r.delta.added_edges.len(), 1);
    assert_eq!(r.delta.dirty_nodes, [b]);
    assert_eq!(
        r.revisions,
        GraphRevisions {
            topology: 1,
            ..base
        }
    );
    store.set_policy(GraphPolicy::read_only());
    assert!(matches!(
        store.transaction(|tx| tx.apply_changes(&[])),
        Err(StoreError::ReadOnly)
    ));
}

#[test]
fn payload_and_port_only_receipts_and_canceled_edits_preserve_exact_axes() {
    let mut graph = Graph::<i32>::new();
    let a = graph.add_node(node(1));
    let mut store = GraphStore::new(graph.clone());
    let r = receipt(
        store
            .try_transaction_receipt::<StoreError>(|tx| {
                tx.set_branch_offset(a, CanvasPoint::new(10.0, 0.0))?;
                tx.update_node_data(a, |data| *data += 1)?;
                tx.set_branch_offset(a, CanvasPoint::default())?;
                Ok(())
            })
            .unwrap(),
    );
    assert!(r.delta.is_empty());
    assert_eq!(
        r.revisions,
        GraphRevisions {
            content: 1,
            ..Default::default()
        }
    );
    assert_eq!(store.graph().nodes[&a].data, 43);
    assert!(store.undo());
    assert_eq!(store.graph(), &graph);
    let base = store.revisions();
    assert_eq!(base.geometry, 0);
    let outcome = store
        .try_transaction_receipt::<StoreError>(|tx| {
            tx.move_nodes([(a, CanvasPoint::new(8.0, 9.0))])?;
            tx.set_collapsed(a, true)?;
            tx.move_nodes([(a, CanvasPoint::default())])?;
            tx.set_collapsed(a, false)?;
            let temp = tx.add_port(Port::new(a, "temporary", PortDirection::In))?;
            tx.remove_port(temp)?;
            Ok(())
        })
        .unwrap();
    assert_eq!(outcome, ApplyOutcome::Noop);
    assert_eq!(store.revisions(), base);
    assert!(!store.can_undo() && store.redo());
    assert_eq!(store.graph().nodes[&a].data, 43);
    let port = Port::new(a, "out", PortDirection::Out);
    let pid = port.id;
    for add in [true, false] {
        let base = store.revisions();
        let r = receipt(
            store
                .try_transaction_receipt::<StoreError>(|tx| {
                    if add {
                        tx.add_port(port.clone())?;
                    } else {
                        tx.remove_port(pid)?;
                    }
                    Ok(())
                })
                .unwrap(),
        );
        assert_eq!(r.base_revisions, Some(base));
        assert!(r.delta.ports_changed && !r.delta.is_empty());
        assert!(r.delta.dirty_nodes.is_empty() && !r.delta.hierarchy_changed);
        assert_eq!(
            r.revisions,
            GraphRevisions {
                topology: base.topology + 1,
                ..base
            }
        );
        assert_eq!(store.port(pid).is_some(), add);
    }
}

#[test]
fn branch_metadata_survives_history_clipboard_and_legacy_serde() {
    let mut graph = Graph::<i32>::new();
    let a = graph.add_node(node(1));
    let offset = CanvasPoint::new(5.0, -2.0);
    let layout = BranchLayoutMode::BottomUp;
    let mut store = GraphStore::new(graph.clone());
    let batch = ChangeBatch::new(vec![
        GraphChange::SetBranchLayout {
            node: a,
            layout: Some(layout),
        },
        GraphChange::SetBranchOffset { node: a, offset },
        GraphChange::SetBranchSideLocked {
            node: a,
            locked: true,
        },
    ]);
    assert_eq!(
        serde_json::from_str::<ChangeBatch>(&serde_json::to_string(&batch).unwrap()).unwrap(),
        batch
    );
    let r = receipt(store.apply_change_batch(&batch));
    assert_eq!(r.base_revisions, Some(GraphRevisions::default()));
    assert_eq!(r.delta.dirty_nodes, [a]);
    assert_eq!(
        r.revisions,
        GraphRevisions {
            topology: 1,
            geometry: 1,
            content: 0
        }
    );
    assert_eq!(store.apply_change_batch(&batch), ApplyOutcome::Noop);
    assert_eq!(
        store.graph().nodes[&a],
        node(1)
            .with_branch_layout(layout)
            .with_branch_offset(offset)
            .with_branch_side_locked(true)
    );
    let after = store.graph().clone();
    assert!(store.undo());
    assert_eq!(store.graph(), &graph);
    assert!(store.redo());
    assert_eq!(store.graph(), &after);
    let mut clip = store.copy_subgraph([a]);
    let (pasted, _) = store.paste_subgraph(&mut clip, offset).unwrap();
    let (duplicates, _) = store.duplicate_nodes([a], offset).unwrap();
    for id in [a, pasted[0], duplicates[0]] {
        let facts = store.node(id).unwrap();
        assert_eq!(facts.branch_offset, offset);
        assert_eq!(facts.branch_layout, Some(layout));
        assert!(facts.branch_side_locked);
    }
    let mut legacy = serde_json::to_value(&after.nodes[&a]).unwrap();
    for key in ["branch_layout", "branch_offset", "branch_side_locked"] {
        legacy.as_object_mut().unwrap().remove(key);
    }
    assert_eq!(
        serde_json::from_value::<Node<i32>>(legacy).unwrap(),
        node(1)
    );
    clip.nodes[0].branch_offset.x = f32::INFINITY;
    assert!(store.paste_subgraph(&mut clip, offset).is_err());
    graph.nodes.get_mut(&a).unwrap().branch_offset.y = f32::NAN;
    assert!(graph.validate().is_err());
}

#[test]
fn merge_promotes_in_order_and_preserves_edge_records_and_port_identity() {
    for (self_loop_policy, preserve_source_ports) in [
        (MergeSelfLoopPolicy::Keep, true),
        (MergeSelfLoopPolicy::Remove, true),
        (MergeSelfLoopPolicy::Keep, false),
    ] {
        let mut graph = Graph::<i32, String>::new();
        let source = graph.add_node(node(1));
        let target = graph.add_node(node(2));
        let existing = graph.add_node(node(3).with_branch_parent(target, i64::MAX));
        let later = graph.add_node(node(4).with_branch_parent(source, 20));
        let first = graph.add_node(node(5).with_branch_parent(source, 10));
        let second = graph.add_node(node(6).with_branch_parent(source, 10));
        let port = graph
            .add_port(Port::new(source, "out", PortDirection::Out).with_id(PortId::from_u64(1)));
        let other = graph
            .add_port(Port::new(source, "out_2", PortDirection::Out).with_id(PortId::from_u64(2)));
        graph.add_port(Port::new(target, "out", PortDirection::Out));
        let edge = graph.add_edge(
            Edge::with_anchors(
                source,
                EdgeAnchor::Port(port),
                existing,
                EdgeAnchor::default(),
                "edge payload".to_owned(),
            )
            .with_route(EdgeRoute::fork_spine())
            .with_label("important")
            .with_source_marker(EdgeMarkerKind::Circle)
            .with_target_marker(EdgeMarkerKind::Diamond)
            .with_waypoints(vec![CanvasPoint::new(3.0, 7.0)]),
        );
        let back = graph.add_edge(Edge::reference(later, source));
        let cross = graph.add_edge(Edge::reference(target, source));
        let structural =
            graph.add_edge(Edge::between_nodes(source, first).with_kind(EdgeKind::Structural));
        let mut store = GraphStore::new(graph.clone());
        let mut report = MergeTopologyReport::default();
        let r = receipt(
            store
                .try_transaction_receipt::<StoreError>(|tx| {
                    report = tx.merge_node_topology(
                        source,
                        target,
                        MergeTopologyOptions {
                            self_loop_policy,
                            preserve_source_ports,
                        },
                    )?;
                    let live = tx.as_source();
                    assert!(live.node(source).is_none());
                    assert_eq!(live.is_port_connected(port), preserve_source_ports);
                    assert_eq!(children(&live, target), [existing, first, second, later]);
                    Ok(())
                })
                .unwrap(),
        );
        let after = store.graph().clone();
        after.validate().unwrap();
        assert_eq!(report.promoted_children, [first, second, later]);
        assert_eq!(
            report.transferred_ports,
            if preserve_source_ports {
                vec![port, other]
            } else {
                vec![]
            }
        );
        assert_eq!(r.delta.removed_nodes, [source]);
        assert!(r.delta.ports_changed && r.delta.hierarchy_changed);
        assert_eq!(r.delta.dirty_edges, report.retargeted_edges);
        assert_eq!(r.delta.removed_edges, report.removed_edges);
        assert!(report.removed_edges.contains(&structural));
        let mut expected = graph.edges[&edge].clone();
        expected.source = target;
        if preserve_source_ports {
            assert_eq!(after.ports[&port].node, target);
            assert_eq!(after.ports[&port].key, "out_3");
            assert_eq!(after.ports[&other].key, "out_2");
        } else {
            assert!(!after.ports.contains_key(&port));
            expected.source_anchor = EdgeAnchor::default();
        }
        assert_eq!(after.edges[&edge], expected);
        assert_eq!(after.edges[&back].target, target);
        if self_loop_policy == MergeSelfLoopPolicy::Keep {
            assert_eq!(
                (after.edges[&cross].source, after.edges[&cross].target),
                (target, target)
            );
        } else {
            assert!(!after.edges.contains_key(&cross));
        }
        assert!(store.undo() && !store.can_undo());
        assert_eq!(store.graph(), &graph);
        assert!(store.is_port_connected(port));
        assert!(store.redo() && !store.can_redo());
        assert_eq!(store.graph(), &after);
        assert_eq!(store.is_port_connected(port), preserve_source_ports);
    }
}

#[test]
fn invalid_merges_are_atomic() {
    let mut graph = Graph::<i32>::new();
    let a = graph.add_node(node(1));
    let b = graph.add_node(node(2).with_branch_parent(a, 0));
    let c = graph.add_node(node(3).with_branch_parent(b, 0));
    graph.nodes.get_mut(&c).unwrap().deletable = Some(false);
    let mut store = GraphStore::new(graph.clone());
    for (source, target) in [
        (a, c),
        (a, a),
        (c, b),
        (a, NodeId::from_u64(99)),
        (NodeId::from_u64(99), a),
    ] {
        assert!(
            store
                .transaction(|tx| tx.merge_node_topology(source, target, Default::default()))
                .is_err()
        );
        assert_eq!(store.graph(), &graph);
        assert!(!store.can_undo());
    }
}

#[test]
fn removing_a_connected_port_reports_every_removed_edge_and_undo_restores_incidence() {
    let mut graph = Graph::<i32>::new();
    let a = graph.add_node(node(1));
    let b = graph.add_node(node(2));
    let port = graph.add_port(Port::new(a, "out", PortDirection::Out));
    let edge = graph.add_edge(Edge::with_anchors(
        a,
        EdgeAnchor::Port(port),
        b,
        EdgeAnchor::default(),
        (),
    ));
    let mut store = GraphStore::new(graph.clone());
    let r = receipt(
        store
            .try_transaction_receipt::<StoreError>(|tx| {
                tx.remove_port(port)?;
                assert!(tx.as_source().edge(edge).is_none());
                Ok(())
            })
            .unwrap(),
    );
    assert_eq!(r.delta.removed_edges, [edge]);
    assert_eq!(r.summary.removed_edges, [edge]);
    assert!(r.delta.ports_changed && !r.delta.hierarchy_changed);
    assert!(store.undo());
    assert_eq!(store.graph(), &graph);
    assert!(store.is_port_connected(port));
    assert!(store.redo());
    assert!(!store.is_port_connected(port));
}

#[test]
fn port_round_trip_and_reverted_payload_preserve_redo() {
    let mut graph: Graph<i32, (), i32> = Graph::new();
    let id = graph.add_node(node(1));
    let pid = graph.add_port(Port::with_data(id, "value", PortDirection::Out, 17));
    let mut store = GraphStore::new(graph.clone());
    store
        .transaction(|tx| tx.update_node_data(id, |n| *n += 5))
        .unwrap();
    assert!(store.undo());
    let before = store.revisions();
    let outcome = store
        .try_transaction_receipt_eq::<StoreError>(|tx| {
            let port = tx.remove_port(pid)?;
            tx.add_port(port)?;
            Ok(())
        })
        .unwrap();
    assert_eq!(outcome, ApplyOutcome::Noop);
    let outcome = store
        .try_transaction_receipt_eq::<StoreError>(|tx| {
            tx.update_node_data(id, |n| *n += 3)?;
            tx.update_node_data(id, |n| *n -= 3)?;
            Ok(())
        })
        .unwrap();
    assert_eq!(outcome, ApplyOutcome::Noop);
    assert_eq!(store.graph(), &graph);
    assert_eq!(store.revisions(), before);
    assert!(store.redo());
    assert_eq!(store.graph().nodes[&id].data, 47);
    for payload in [false, true] {
        let replace = |tx: &mut GraphTransaction<'_, i32, (), i32>| -> Result<(), StoreError> {
            let mut port = tx.remove_port(pid)?;
            if payload {
                port.data += 1;
            } else {
                port.side = Some(HandlePosition::Bottom);
            }
            tx.add_port(port)?;
            Ok(())
        };
        let result = if payload {
            store.try_transaction_receipt_eq(replace)
        } else {
            store.try_transaction_receipt(replace)
        };
        assert!(receipt(result.unwrap()).delta.ports_changed);
        assert!(store.undo());
        assert_eq!(store.graph().ports, graph.ports);
    }
}

#[test]
fn dag_merge_cycle_rolls_back_only_the_failed_operation() {
    let mut graph: Graph<i32> = Graph::new();
    let a = graph.add_node(node(1));
    let b = graph.add_node(node(2));
    let c = graph.add_node(node(3));
    let child = graph.add_node(node(4).with_branch_parent(a, 0));
    let port = graph.add_port(Port::new(a, "out", PortDirection::Out));
    let first = graph.add_edge(Edge::between_nodes(a, b));
    graph.add_edge(Edge::between_nodes(b, c));
    let mut store =
        GraphStore::new(graph.clone()).with_policy(GraphPolicy::default().with_cycles(false));
    store
        .transaction(|tx| {
            tx.update_node_data(b, |n| *n += 1)?;
            let checkpoint = tx.graph().clone();
            assert!(matches!(
                tx.merge_node_topology(a, c, MergeTopologyOptions::default()),
                Err(StoreError::ConnectionRejected(
                    ConnectionRejection::CycleDetected
                ))
            ));
            assert_eq!(tx.graph(), &checkpoint);
            let source = tx.as_source();
            assert_eq!(children(&source, a), [child]);
            assert_eq!(source.port(port).unwrap().node, a);
            let mut ids = Vec::new();
            source.for_each_node_edge(a, &mut |e| ids.push(e));
            assert_eq!(ids, [first]);
            Ok(())
        })
        .unwrap();
    assert!(store.undo());
    assert_eq!(store.graph(), &graph);
}
