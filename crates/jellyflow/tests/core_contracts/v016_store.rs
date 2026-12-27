use jellyflow::*;

const VIEW: ViewSize = ViewSize::new(1000.0, 750.0);

fn point(x: f32, y: f32) -> CanvasPoint {
    CanvasPoint::new(x, y)
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> CanvasRect {
    CanvasRect::new(point(x, y), CanvasSize::new(w, h))
}

fn card(x: f32, y: f32, w: f32, h: f32) -> Node<()> {
    Node::new("card", point(x, y), ()).with_sizing(NodeSizing::fixed(w, h))
}

#[track_caller]
fn applied(outcome: ApplyOutcome) -> ChangeReceipt {
    let ApplyOutcome::Applied(receipt) = outcome else {
        panic!("expected a receipt, got {outcome:?}")
    };
    receipt
}

#[track_caller]
fn replayed(outcome: UndoOutcome, skipped: usize) -> ChangeReceipt {
    let UndoOutcome::Applied {
        receipt,
        skipped_conflicted,
    } = outcome
    else {
        panic!("expected replay, got {outcome:?}");
    };
    assert_eq!(skipped_conflicted, skipped);
    receipt
}

fn changes<N: Clone, E: Clone + Default, P: Clone>(
    store: &mut GraphStore<N, E, P>,
    changes: Vec<GraphChange>,
) -> ChangeReceipt {
    applied(store.apply_change_batch(&ChangeBatch::new(changes)))
}

fn remote<N: Clone, E: Clone + Default, P: Clone>(
    store: &mut GraphStore<N, E, P>,
    changes: Vec<GraphChange>,
) -> ChangeReceipt {
    applied(store.apply_remote_changes(&changes).unwrap())
}

fn synced(store: &impl GraphSource) -> CanvasView {
    let mut view = CanvasView::new();
    view.sync_graph(store);
    view
}

#[track_caller]
fn assert_index<N: Clone, E: Clone, P: Clone>(store: &GraphStore<N, E, P>) {
    fn collect<T>(visit: impl FnOnce(&mut dyn FnMut(T))) -> Vec<T> {
        let mut values = Vec::new();
        visit(&mut |value| values.push(value));
        values
    }
    store.graph().validate().unwrap();
    let rebuild = GraphStore::new(store.graph().clone());
    for &node in store.graph().nodes.keys() {
        assert_eq!(
            collect(|f| store.for_each_node_edge(node, f)),
            collect(|f| rebuild.for_each_node_edge(node, f))
        );
        assert_eq!(
            collect(|f| store.for_each_node_port(node, &mut |p| f(p.id))),
            collect(|f| rebuild.for_each_node_port(node, &mut |p| f(p.id)))
        );
        assert_eq!(
            collect(|f| store.for_each_container_child(node, f)),
            collect(|f| rebuild.for_each_container_child(node, f))
        );
        assert_eq!(
            collect(|f| store.for_each_branch_child(Some(node), f)),
            collect(|f| rebuild.for_each_branch_child(Some(node), f))
        );
        assert_eq!(
            collect(|f| store.for_each_branch_summary_child(node, f)),
            collect(|f| rebuild.for_each_branch_summary_child(node, f))
        );
        assert_eq!(
            collect(|f| store.for_each_summary_for_target(node, f)),
            collect(|f| rebuild.for_each_summary_for_target(node, f))
        );
    }
    for &port in store.graph().ports.keys() {
        assert_eq!(
            collect(|f| store.for_each_port_edge(port, f)),
            collect(|f| rebuild.for_each_port_edge(port, f))
        );
    }
}

#[test]
fn remote_batches_bypass_interactive_permissions_and_keep_identity_and_history() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(10., 10., 40., 40.));
    let b = graph.add_node(card(150., 10., 40., 40.));
    let mut c = card(270., 10., 40., 40.);
    c.deletable = Some(false);
    let c = graph.add_node(c);
    let mut store = GraphStore::new(graph);
    store.move_nodes([(a, point(20., 10.))]).unwrap();
    store.move_nodes([(b, point(160., 10.))]).unwrap();
    assert!(store.undo());
    let before = store.revisions();
    let instance = store.instance_id();
    store.set_policy(GraphPolicy::read_only());
    let id = EdgeId::new();
    let mut edge = Edge::between_nodes(a, b).with_id(id);
    edge.deletable = Some(false);
    edge.reconnectable = Some(EdgeReconnectable::None);
    let (inserted, receipt) = store.remote_transaction(|tx| tx.add_edge(edge)).unwrap();
    assert_eq!(inserted, id);
    let receipt = receipt.unwrap();
    assert_eq!(receipt.delta.added_edges, [id]);
    assert_eq!(receipt.base_revisions, Some(before));
    let revision = store.revisions();
    let stamped = ChangeBatch::new(vec![GraphChange::Reconnect {
        edge: id,
        endpoint: EdgeEndpoint::Target,
        node: c,
        anchor: EdgeAnchor::default(),
    }])
    .with_expected_instance_id(instance.unwrap())
    .with_expected_topology_rev(revision.topology);
    applied(store.apply_remote_batch(&stamped));
    assert_eq!(store.graph().edges[&id].target, c);
    assert!(matches!(
        store.apply_remote_batch(&stamped),
        ApplyOutcome::Rejected(CommitError::StaleRevision { .. })
    ));
    let deleted = remote(
        &mut store,
        vec![
            GraphChange::Disconnect(id),
            GraphChange::Delete {
                nodes: vec![c],
                edges: vec![],
            },
        ],
    );
    assert_eq!(deleted.delta.removed_edges, [id]);
    assert_eq!(deleted.delta.removed_nodes, [c]);
    assert_eq!(store.instance_id(), instance);
    assert_eq!((store.undo_len(), store.redo_len()), (1, 1));
    assert_eq!(store.undo_receipt(), UndoOutcome::ReadOnly);
    assert_index(&store);
}

#[test]
fn remote_noops_and_failed_validation_leave_the_active_group_open() {
    let mut graph: Graph<u32> = Graph::new();
    let a = graph.add_node(Node::new("one", point(0., 0.), 0));
    let b = graph.add_node(Node::new("two", point(150., 0.), 0));
    let mut store = GraphStore::new(graph);
    store
        .update_node_data_coalesced(a, "typing", |value| *value = 1)
        .unwrap();
    let before = store.revisions();
    let epoch = store.history_epoch();
    let noop = store
        .try_remote_transaction_receipt_eq::<StoreError>(|tx| {
            tx.update_node_data(a, |value| *value = 2)?;
            tx.update_node_data(a, |value| *value = 1)?;
            Ok(())
        })
        .unwrap();
    assert_eq!(noop, ApplyOutcome::Noop);
    let invalid = store.remote_transaction(|tx| {
        tx.move_nodes([(b, point(70., 20.))])?;
        tx.add_edge(Edge::between_nodes(a, b).with_waypoints(vec![point(f32::INFINITY, 0.)]))
    });
    assert!(matches!(invalid, Err(StoreError::InvalidGeometry)));
    assert_eq!((store.revisions(), store.history_epoch()), (before, epoch));
    assert_eq!(store.node(b).unwrap().pos, point(150., 0.));
    store
        .update_node_data_coalesced(a, "typing", |value| *value = 2)
        .unwrap();
    assert_eq!(store.undo_len(), 1);
    let delta = store
        .remote_transaction(|tx| {
            tx.update_node_data(b, |value| *value = 9)?;
            Ok(())
        })
        .unwrap()
        .1
        .unwrap();
    assert_eq!(delta.revisions.content, before.content + 2);
    assert!(delta.delta.is_empty());
    store
        .update_node_data_coalesced(a, "typing", |value| *value = 3)
        .unwrap();
    assert_eq!(store.undo_len(), 2);
    replayed(store.undo_receipt(), 0);
    replayed(store.undo_receipt(), 0);
    assert_eq!(store.graph().nodes[&a].data, 0);
    assert_eq!(store.graph().nodes[&b].data, 9);
}

#[test]
fn remote_explicit_edge_validation_is_atomic() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(10., 10., 40., 40.));
    let b = graph.add_node(card(150., 10., 40., 40.));
    let a_port = graph.add_port(Port::new(a, "out", PortDirection::Out));
    let b_port = graph.add_port(Port::new(b, "in", PortDirection::In));
    let existing = graph.add_edge(Edge::between_ports(a, a_port, b, b_port));
    let mut store = GraphStore::new(graph.clone()).with_policy(GraphPolicy::read_only());
    for edge in [
        graph.edges[&existing].clone(),
        Edge::between_ports(a, b_port, b, a_port),
        Edge::between_nodes(a, NodeId::new()),
    ] {
        let err = store.remote_transaction(|tx| {
            tx.set_node_hidden(a, true)?;
            tx.add_edge(edge)
        });
        assert!(err.is_err());
        assert_eq!(store.graph(), &graph);
        assert_eq!(store.revisions(), GraphRevisions::default());
        assert_index(&store);
    }
    let receipt = store
        .remote_transaction(|tx| tx.set_edge_label(existing, Some("updated".into())))
        .unwrap()
        .1
        .unwrap();
    assert_eq!(receipt.delta.dirty_edges, [existing]);
    assert_eq!(receipt.revisions.content, 1);
    assert_eq!(receipt.revisions.topology, 0);
}

#[test]
fn remote_coalescing_boundary_applies_to_older_entries_exposed_by_undo() {
    let mut graph: Graph<u32> = Graph::new();
    let a = graph.add_node(Node::new("a", point(0., 0.), 0));
    let b = graph.add_node(Node::new("b", point(100., 0.), 0));
    let mut store = GraphStore::new(graph);
    store
        .update_node_data_coalesced(a, "typing", |data| *data = 1)
        .unwrap();
    store.move_nodes([(b, point(160., 0.))]).unwrap();
    store
        .remote_transaction(|tx| tx.update_node_data(a, |data| *data = 2))
        .unwrap();
    replayed(store.undo_receipt(), 0);
    store
        .update_node_data_coalesced(a, "typing", |data| *data = 3)
        .unwrap();
    assert_eq!(store.undo_len(), 2);
    replayed(store.undo_receipt(), 0);
    assert_eq!(store.graph().nodes[&a].data, 2);
}

#[test]
fn undo_redo_rebase_to_live_fields_and_skip_deleted_move_participants() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(10., 10., 40., 40.));
    let b = graph.add_node(card(150., 10., 40., 40.));
    let c = graph.add_node(card(270., 10., 40., 40.));
    let mut store = GraphStore::new(graph);
    store
        .move_nodes([(a, point(20., 10.)), (b, point(160., 10.))])
        .unwrap();
    remote(
        &mut store,
        vec![
            GraphChange::Delete {
                nodes: vec![b],
                edges: vec![],
            },
            GraphChange::MoveNodes(vec![(a, point(30., 14.)), (c, point(280., 10.))]),
        ],
    );
    let live = store.graph().clone();
    let receipt = replayed(store.undo_receipt(), 0);
    assert_eq!(receipt.delta.dirty_nodes, [a]);
    assert_eq!(store.node(a).unwrap().pos, point(10., 10.));
    assert_eq!(store.node(c).unwrap().pos, point(280., 10.));
    replayed(store.redo_receipt(), 0);
    assert_eq!(store.graph(), &live);
    assert_index(&store);
}

#[test]
fn stale_snapshots_and_remote_dependents_are_discarded_before_older_undo() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(0., 0., 40., 40.));
    let mut store = GraphStore::new(graph);
    store.move_nodes([(a, point(55., 0.))]).unwrap();
    let created = store.add_node(card(150., 0., 40., 40.)).unwrap();
    store
        .mutate(|g| g.nodes.get_mut(&a).unwrap().z_index = 8)
        .unwrap();
    let child = store
        .remote_transaction(|tx| {
            tx.add_node_with_ports(card(220., 0., 40., 40.).with_branch_parent(created, 0), [])
        })
        .unwrap()
        .0;
    let epoch = store.history_epoch();
    replayed(store.undo_receipt(), 2);
    assert_eq!(store.history_epoch(), epoch.wrapping_add(3));
    assert_eq!(store.node(a).unwrap().pos, point(0., 0.));
    assert_eq!(store.node(a).unwrap().z_index, 8);
    assert_eq!(store.node(child).unwrap().branch_parent, Some(created));
    assert_eq!((store.undo_len(), store.redo_len()), (0, 1));
    replayed(store.redo_receipt(), 0);
    assert_index(&store);
}

#[test]
fn zero_diff_and_invalid_geometry_are_skipped_with_no_revision_bump() {
    let mut graph: Graph<u32> = Graph::new();
    let id = graph.add_node(Node::new("card", point(1.0, 0.), 0));
    let mut store = GraphStore::new(graph);
    store.update_node_data(id, |data| *data = 1).unwrap();
    store
        .try_remote_transaction_receipt_eq::<StoreError>(|tx| {
            tx.update_node_data(id, |data| *data = 0)?;
            Ok(())
        })
        .unwrap();
    let base = store.revisions();
    assert_eq!(
        store.undo_receipt(),
        UndoOutcome::Empty {
            skipped_conflicted: 1
        }
    );
    assert_eq!(store.revisions(), base);

    let mut graph: Graph = Graph::new();
    let id = graph.add_node(card(0., 0., f32::MAX, 10.));
    let mut store = GraphStore::new(graph);
    store.resize_node(id, NodeSizing::fixed(20., 10.)).unwrap();
    // A finite rectangle at this position needs a large width. The restored sizing overflows.
    remote(
        &mut store,
        vec![
            GraphChange::ResizeNode {
                node: id,
                sizing: NodeSizing::fixed(1.0e32, 10.),
            },
            GraphChange::MoveNodes(vec![(id, point(1.0e32, 0.))]),
        ],
    );
    let live = store.graph().clone();
    let base = store.revisions();
    assert_eq!(
        store.undo_receipt(),
        UndoOutcome::Empty {
            skipped_conflicted: 1
        }
    );
    assert_eq!(store.graph(), &live);
    assert_eq!(store.revisions(), base);
    assert_index(&store);
}

#[test]
fn guarded_delete_redo_and_colliding_insert_undo_are_atomic() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(0., 0., 40., 40.));
    let parent = graph.add_node(card(150., 0., 40., 40.));
    let mut store = GraphStore::new(graph);
    changes(
        &mut store,
        vec![
            GraphChange::MoveNodes(vec![(a, point(25., 0.))]),
            GraphChange::Delete {
                nodes: vec![parent],
                edges: vec![],
            },
        ],
    );
    assert!(store.undo());
    let follower = store
        .remote_transaction(|tx| {
            tx.add_node_with_ports(card(200., 0., 40., 40.).with_container(parent), [])
        })
        .unwrap()
        .0;
    let live = store.graph().clone();
    assert_eq!(
        store.redo_receipt(),
        UndoOutcome::Empty {
            skipped_conflicted: 1
        }
    );
    assert_eq!(store.graph(), &live);
    changes(
        &mut store,
        vec![GraphChange::Delete {
            nodes: vec![follower],
            edges: vec![],
        }],
    );
    store
        .remote_transaction(|tx| {
            tx.add_node_with_ports(card(230., 0., 40., 40.).with_id(follower), [])
        })
        .unwrap();
    let live = store.graph().clone();
    assert_eq!(
        store.undo_receipt(),
        UndoOutcome::Empty {
            skipped_conflicted: 1
        }
    );
    assert_eq!(store.graph(), &live);
    assert_index(&store);
}

#[test]
fn translated_label_replay_ignores_removed_edges_and_replaced_slots() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(0., 0., 40., 40.));
    let b = graph.add_node(card(150., 0., 40., 40.));
    let edge = graph.add_edge(Edge::between_nodes(a, b).with_extra_label(
        EdgeLabel::new("removed").with_placement(EdgeLabelPlacement::CanvasPoint(point(70., 20.))),
    ));
    let mut store = GraphStore::new(graph);
    for labels in [Some(vec![EdgeLabel::new("relative")]), Some(vec![]), None] {
        changes(
            &mut store,
            vec![GraphChange::TranslateEdgeExtraLabels {
                edge,
                delta: point(12., 18.),
            }],
        );
        let pinned =
            EdgeLabel::new("next").with_placement(EdgeLabelPlacement::CanvasPoint(point(90., 5.)));
        if let Some(labels) = labels {
            remote(
                &mut store,
                vec![GraphChange::SetEdgeExtraLabels { edge, labels }],
            );
            let live = store.graph().clone();
            assert_eq!(
                store.undo_receipt(),
                UndoOutcome::Empty {
                    skipped_conflicted: 1
                }
            );
            assert_eq!(store.graph(), &live);
            remote(
                &mut store,
                vec![GraphChange::SetEdgeExtraLabels {
                    edge,
                    labels: vec![pinned],
                }],
            );
        } else {
            remote(&mut store, vec![GraphChange::Disconnect(edge)]);
            assert_eq!(
                store.undo_receipt(),
                UndoOutcome::Empty {
                    skipped_conflicted: 1
                }
            );
            assert!(store.edge(edge).is_none());
        }
        assert_index(&store);
    }
}

#[test]
fn reconnect_rebases_both_edge_indexes_and_preserves_the_untouched_endpoint() {
    let mut graph: Graph = Graph::new();
    let [a, b, c, d, e] =
        [0., 150., 300., 450., 600.].map(|x| graph.add_node(card(x, 0., 40., 40.)));
    let [pa, pb, pc, pd, pe] = [
        (a, PortDirection::Out),
        (b, PortDirection::In),
        (c, PortDirection::In),
        (d, PortDirection::Out),
        (e, PortDirection::In),
    ]
    .map(|(node, direction)| graph.add_port(Port::new(node, "wire", direction)));
    let edge = graph.add_edge(Edge::between_ports(a, pa, b, pb));
    let mut store = GraphStore::new(graph);
    let reconnect = |endpoint, node, port| GraphChange::Reconnect {
        edge,
        endpoint,
        node,
        anchor: EdgeAnchor::Port(port),
    };
    changes(&mut store, vec![reconnect(EdgeEndpoint::Target, c, pc)]);
    remote(
        &mut store,
        vec![
            reconnect(EdgeEndpoint::Source, d, pd),
            reconnect(EdgeEndpoint::Target, e, pe),
        ],
    );
    let live = store.graph().clone();
    replayed(store.undo_receipt(), 0);
    let current = store.edge(edge).unwrap();
    assert_eq!(
        (current.source, current.source_anchor),
        (d, EdgeAnchor::Port(pd))
    );
    assert_eq!(
        (current.target, current.target_anchor),
        (b, EdgeAnchor::Port(pb))
    );
    assert_index(&store);
    replayed(store.redo_receipt(), 0);
    assert_eq!(store.graph(), &live);
    assert_index(&store);
}

#[test]
fn payload_panics_leave_both_receipted_replay_directions_atomic() {
    use std::cell::Cell;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    thread_local! { static FAIL_AT: Cell<usize> = const { Cell::new(0) }; }
    thread_local! { static FAIL_EQ: Cell<bool> = const { Cell::new(false) }; }
    #[derive(Debug)]
    struct Payload(u32);
    impl PartialEq for Payload {
        fn eq(&self, other: &Self) -> bool {
            assert!(!FAIL_EQ.replace(false), "injected payload equality panic");
            self.0 == other.0
        }
    }
    impl Clone for Payload {
        fn clone(&self) -> Self {
            FAIL_AT.with(|counter| {
                let remaining = counter.get();
                counter.set(remaining.saturating_sub(1));
                assert_ne!(remaining, 1, "injected payload clone panic");
            });
            Self(self.0)
        }
    }
    let mut graph: Graph<Payload> = Graph::new();
    let [a, b] = [0., 150.].map(|x| graph.add_node(Node::new("card", point(x, 0.), Payload(0))));
    graph.add_edge(Edge::between_nodes(a, b));
    let mut store = GraphStore::new(graph);
    store
        .try_transaction_receipt_eq::<StoreError>(|tx| {
            tx.move_nodes([(a, point(25., 0.))])?;
            tx.reparent_branch(b, Some(a), 0, None)?;
            tx.update_node_data(a, |p| p.0 = 1)?;
            tx.update_node_data(b, |p| p.0 = 2)?;
            Ok(())
        })
        .unwrap();
    for undo in [true, false] {
        let live = store.graph().clone();
        let state = (
            store.revisions(),
            store.history_epoch(),
            store.undo_len(),
            store.redo_len(),
        );
        let replay = |store: &mut GraphStore<Payload>| {
            if undo {
                store.undo_receipt()
            } else {
                store.redo_receipt()
            }
        };
        let view = synced(&store);
        for fail_eq in [false, true] {
            FAIL_EQ.set(fail_eq);
            FAIL_AT.set(if fail_eq { 0 } else { 2 });
            assert!(catch_unwind(AssertUnwindSafe(|| replay(&mut store))).is_err());
            assert_eq!(store.graph(), &live);
            assert_eq!(
                (
                    store.revisions(),
                    store.history_epoch(),
                    store.undo_len(),
                    store.redo_len()
                ),
                state
            );
            assert!(view.is_spatially_synced_with(&store));
            let probe = rect(1., 1., 5., 5.);
            assert_eq!(view.nodes_in_rect(&store, probe).contains(&a), !undo);
            assert_index(&store);
        }
        // Exactly one clone per target payload is required by either direction.
        FAIL_AT.with(|counter| counter.set(3));
        replayed(replay(&mut store), 0);
        FAIL_AT.with(|counter| counter.set(0));
        assert_eq!(store.graph().nodes[&a].data.0, u32::from(!undo));
        assert_eq!(store.graph().nodes[&b].branch_parent, (!undo).then_some(a));
        assert_index(&store);
    }
}

fn sample(x: f32, y: f32, timestamp: f64) -> PointerSample {
    PointerSample::new(
        ViewPoint::new(x, y),
        PointerButton::Left,
        ModifiersState::default(),
        VIEW,
        timestamp,
        1,
    )
}

fn start_drag(engine: &mut CanvasEngine, store: &mut GraphStore) -> PointerSample {
    let plan = engine.begin_frame(store, VIEW);
    engine.finish_frame(store, plan, []);
    let start = sample(130., 126., 1.0);
    let end = sample(235., 160., 1.1);
    engine.dispatch(
        store,
        CanvasInput::PointerDown(start),
        InputContext::default(),
    );
    engine.dispatch(
        store,
        CanvasInput::PointerMove(end),
        InputContext::default(),
    );
    assert!(!engine.presentation(store).dragging_nodes.is_empty());
    end
}

#[test]
fn remote_sync_advances_drag_stamp_and_cancels_only_when_root_is_gone() {
    for delete_root in [false, true] {
        let mut graph: Graph = Graph::new();
        let root = graph.add_node(card(100., 100., 75., 62.));
        let other = graph.add_node(card(520., 350., 75., 62.));
        let mut store = GraphStore::new(graph);
        let mut profile = CanvasProfile::default();
        profile.gestures.alignment_snap_px = None;
        let mut engine = CanvasEngine::new(profile);
        let end = start_drag(&mut engine, &mut store);
        let receipt = if delete_root {
            remote(
                &mut store,
                vec![GraphChange::Delete {
                    nodes: vec![root],
                    edges: vec![],
                }],
            )
        } else {
            remote(
                &mut store,
                vec![GraphChange::MoveNodes(vec![(other, point(550., 400.))])],
            )
        };
        let sync = engine.sync_remote_receipt(&store, &receipt);
        assert_eq!(engine.has_active_gesture(), !delete_root);
        if delete_root {
            assert_eq!(sync.capture, PointerCaptureEffect::Release);
            assert!(sync.events.iter().any(|e| matches!(e, CanvasEvent::SelectionChanged { origin: ChangeOrigin::Remote, selection } if selection.nodes.is_empty())));
        }
        let up = engine.dispatch(
            &mut store,
            CanvasInput::PointerUp(end),
            InputContext::default(),
        );
        if delete_root {
            assert!(up.last_apply_outcome().cloned().is_none());
        } else {
            applied(
                up.last_apply_outcome()
                    .cloned()
                    .expect("drag commits after remote geometry revision"),
            );
            assert_eq!(store.node(root).unwrap().pos, point(205., 134.));
            assert_eq!(store.node(other).unwrap().pos, point(550., 400.));
        }
    }
}

#[test]
fn an_older_remote_receipt_reconciles_the_latest_document() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(card(100., 100., 75., 62.));
    let other = graph.add_node(card(520., 350., 75., 62.));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    let end = start_drag(&mut engine, &mut store);
    let receipt = remote(
        &mut store,
        vec![GraphChange::MoveNodes(vec![(other, point(550., 400.))])],
    );
    remote(
        &mut store,
        vec![GraphChange::MoveNodes(vec![(other, point(580., 420.))])],
    );
    engine.sync_remote_receipt(&store, &receipt);
    assert_eq!(
        engine.view().view_resting_pos(other),
        Some(point(580., 420.))
    );
    let up = engine.dispatch(
        &mut store,
        CanvasInput::PointerUp(end),
        InputContext::default(),
    );
    applied(
        up.last_apply_outcome()
            .cloned()
            .expect("drag commits against the latest revision"),
    );
    assert_eq!(store.node(root).unwrap().pos, point(205., 134.));
}

#[test]
fn animated_remote_sync_animates_only_non_gesture_nodes() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(card(100., 100., 75., 62.));
    let other = graph.add_node(card(520., 350., 75., 62.));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    start_drag(&mut engine, &mut store);
    let displayed = engine.presented_pos(root).unwrap();
    let receipt = remote(
        &mut store,
        vec![GraphChange::MoveNodes(vec![
            (root, point(110., 120.)),
            (other, point(550., 400.)),
        ])],
    );
    let effects = engine.sync_remote_receipt_animated(&store, &receipt);
    assert!(effects.needs_tick && engine.is_layout_animating());
    assert_eq!(engine.presented_pos(root), Some(displayed));
    let presentation = engine.presentation(&store);
    assert!(presentation.dragging_nodes.contains(&root));
    assert!(!presentation.node_visual_overrides.contains_key(&root));
    assert_eq!(
        presentation.node_visual_overrides.get(&other),
        Some(&point(520., 350.))
    );
}

#[test]
fn remote_sync_preserves_camera_motion_and_prunes_hidden_selection_focus_and_editing() {
    let mut graph: Graph = Graph::new();
    let focus = graph.add_node(card(100., 100., 120., 70.));
    let other = graph.add_node(card(500., 170., 120., 70.));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    engine.sync(&store);
    engine.set_focus_root(&store, Some(focus));
    engine.select_node(&store, Some(focus));
    engine.set_editing_node(Some(focus));
    let destination = ViewportTransform::new(point(-85., -10.), 1.2).unwrap();
    engine.animate_viewport_to(destination, ViewportTransition::millis(300));
    assert!(engine.needs_tick());
    let receipt = remote(
        &mut store,
        vec![GraphChange::MoveNodes(vec![(other, point(550., 180.))])],
    );
    let disjoint = engine.sync_remote_receipt_animated(&store, &receipt);
    assert_eq!(engine.editing_node(), Some(focus));
    assert_eq!(engine.viewport_destination(), destination);
    assert!(disjoint.needs_tick);
    store
        .remote_transaction(|tx| tx.set_node_hidden(focus, true))
        .unwrap()
        .1
        .unwrap();
    // The host can receive an earlier notification after the latest edit has landed.
    let hidden = engine.sync_remote_receipt(&store, &receipt);
    assert!(hidden.needs_tick);
    assert_eq!(engine.viewport_destination(), destination);
    assert_eq!(engine.editing_node(), None);
    assert_eq!(engine.view().focus_root(), None);
    assert!(hidden.events.iter().any(|event| matches!(
        event,
        CanvasEvent::FocusRootChanged {
            root: None,
            origin: ChangeOrigin::Remote
        }
    )));
    assert!(hidden.events.iter().any(|event| matches!(
        event,
        CanvasEvent::SelectionChanged {
            origin: ChangeOrigin::Remote,
            ..
        }
    )));
}

#[test]
fn remote_sync_prunes_deleted_group_resize_followers_and_keeps_the_resize() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(100., 100., 80., 65.).with_resizable(true));
    let b = graph.add_node(card(450., 150., 100., 65.).with_resizable(true));
    let frame = graph.add_node(
        Node::container_frame("frame", rect(210., 190., 135., 90.), ())
            .with_container_collapsed(true),
    );
    let follower = graph.add_node(card(226., 215., 75., 55.).with_container(frame));
    let mut store = GraphStore::new(graph);
    let mut profile = CanvasProfile::workflow();
    profile.gestures.alignment_snap_px = None;
    let mut engine = CanvasEngine::new(profile);
    let mut selection = Selection::default();
    selection.nodes.extend([a, b, frame]);
    engine.set_selection(&store, selection);
    let mount = engine.begin_frame(&store, VIEW);
    let scene = engine.finish_frame(&store, mount, []);
    let bounds = scene.group_resize_bounds.unwrap();
    let start = sample(bounds.right(), bounds.bottom(), 1.0);
    let end = sample(bounds.right() + 100., bounds.bottom() + 50., 1.1);
    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(start),
        InputContext::default(),
    );
    engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(end),
        InputContext::default(),
    );
    let before = engine.presentation(&store).group_resize.unwrap();
    assert!(before.nodes.contains_key(&follower));
    let receipt = remote(
        &mut store,
        vec![GraphChange::Delete {
            nodes: vec![follower],
            edges: vec![],
        }],
    );
    engine.sync_remote_receipt(&store, &receipt);
    let preview = engine.presentation(&store).group_resize.unwrap();
    assert_eq!(preview.bounds, before.bounds);
    assert!(!preview.nodes.contains_key(&follower));
    let effects = engine.dispatch(
        &mut store,
        CanvasInput::PointerUp(end),
        InputContext::default(),
    );
    applied(effects.last_apply_outcome().cloned().unwrap());
    assert!(store.node(follower).is_none());
    assert_eq!(
        store.node(b).unwrap().sizing.explicit_size(),
        Some(preview.nodes[&b].size)
    );
}

#[test]
fn align_all_axes_and_distribute_variable_widths_with_equal_net_gaps() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(20., 25., 50., 70.));
    let b = graph.add_node(card(110., 100., 90., 120.));
    let c = graph.add_node(card(380., 200., 40., 40.));
    for axis in [
        AlignAxis::Left,
        AlignAxis::CenterX,
        AlignAxis::Right,
        AlignAxis::Top,
        AlignAxis::CenterY,
        AlignAxis::Bottom,
    ] {
        let mut store = GraphStore::new(graph.clone());
        let batch =
            plan_align_nodes(&store, &synced(&store), &store.policy(), [b, a, a], axis).unwrap();
        assert_eq!(batch.expected_instance_id, store.instance_id());
        applied(store.apply_change_batch(&batch));
        let view = synced(&store);
        let feature = |id| {
            let r = view.node_rect(&store, id).unwrap();
            match axis {
                AlignAxis::Left => r.left(),
                AlignAxis::CenterX => r.center().unwrap().x,
                AlignAxis::Right => r.right(),
                AlignAxis::Top => r.top(),
                AlignAxis::CenterY => r.center().unwrap().y,
                AlignAxis::Bottom => r.bottom(),
                _ => unreachable!(),
            }
        };
        assert_eq!(feature(a), feature(b));
        assert!(store.undo());
        assert_eq!(store.graph(), &graph);
    }
    let mut store = GraphStore::new(graph);
    let batch = plan_distribute_nodes(
        &store,
        &synced(&store),
        &store.policy(),
        [c, b, a],
        DistributeAxis::Horizontal,
    )
    .unwrap();
    applied(store.apply_change_batch(&batch));
    let view = synced(&store);
    let [first, middle, last] = [a, b, c].map(|id| view.node_rect(&store, id).unwrap());
    assert_eq!(middle.left() - first.right(), last.left() - middle.right());
    assert_eq!((first.left(), last.left()), (20., 380.));
}

#[test]
fn match_size_respects_range_and_keeps_nonzero_origin_anchored() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(
        card(200., 180., 100., 80.)
            .with_origin((0.5, 0.25))
            .with_resizable(true)
            .with_sizing(NodeSizing {
                fallback: None,
                width: AxisSize::range(Some(100.), Some(160.)),
                height: AxisSize::fixed(80.),
            }),
    );
    let b = graph.add_node(card(450., 180., 230., 150.).with_resizable(true));
    let mut store = GraphStore::new(graph.clone());
    let view = synced(&store);
    let before = view.node_rect(&store, a).unwrap();
    let batch = plan_match_size(
        &store,
        &view,
        &store.policy(),
        [a, b],
        MatchSizeAxis::Both,
        MatchSizeTarget::Reference(b),
    )
    .unwrap();
    applied(store.apply_change_batch(&batch));
    let after = synced(&store).node_rect(&store, a).unwrap();
    assert_eq!(after.origin, before.origin);
    assert_eq!(after.size, CanvasSize::new(160., 150.));
    assert!(store.undo());
    assert_eq!(store.graph(), &graph);
}

#[test]
fn group_and_ungroup_keep_nested_members_and_form_one_undo_entry_each() {
    let mut graph: Graph = Graph::new();
    let outer = graph.add_node(Node::container_frame("outer", rect(0., 0., 500., 500.), ()));
    let member = graph.add_node(
        Node::container_frame("member", rect(40., 50., 100., 100.), ())
            .with_container(outer)
            .with_z_index(-4),
    );
    let nested = graph.add_node(card(60., 70., 35., 35.).with_container(member));
    let sibling = graph.add_node(card(230., 70., 80., 50.).with_container(outer));
    let mut store = GraphStore::new(graph.clone());
    let view = synced(&store);
    let plan = plan_group_into_container(
        &store,
        &view,
        &store.policy(),
        [member, nested, sibling],
        [12.; 4],
    )
    .unwrap();
    assert_eq!(plan.parent_container, Some(outer));
    assert_eq!(plan.z_index, -5);
    assert_eq!(plan.bounds, rect(28., 38., 294., 124.));
    let grouped = store
        .group_into_container(&view, [member, nested, sibling], [12.; 4], |_| {
            card(0., 0., 1., 1.).with_origin((0.5, 0.5))
        })
        .unwrap()
        .unwrap();
    assert_eq!(store.undo_len(), 1);
    assert_eq!(store.node(member).unwrap().container, Some(grouped));
    assert_eq!(store.node(nested).unwrap().container, Some(member));
    assert_eq!(synced(&store).node_rect(&store, grouped), Some(plan.bounds));
    let grouped_state = store.graph().clone();
    let batch = plan_ungroup_container(&store, &synced(&store), &store.policy(), grouped).unwrap();
    applied(store.apply_change_batch(&batch));
    assert_eq!(store.graph(), &graph);
    assert!(store.undo());
    assert_eq!(store.graph(), &grouped_state);
    assert!(store.undo());
    assert_eq!(store.graph(), &graph);
    assert_index(&store);
}

#[test]
fn align_clamps_extents_carries_folded_members_and_shifts_absolute_wires() {
    let mut graph: Graph = Graph::new();
    let frame = graph.add_node(Node::container_frame(
        "parent",
        rect(100., 10., 390., 340.),
        (),
    ));
    let folded = graph.add_node(
        Node::container_frame("folded", rect(240., 80., 125., 120.), ())
            .with_container(frame)
            .with_extent(NodeExtent::Container)
            .with_container_collapsed(true),
    );
    let mut follower = card(260., 150., 40., 40.)
        .with_container(folded)
        .with_extent(NodeExtent::Rect(rect(135., 130., 200., 150.)));
    follower.draggable = Some(false);
    let follower = graph.add_node(follower);
    let anchor = graph.add_node(card(25., 225., 75., 70.));
    let control = point(280., 125.);
    let edge = graph.add_edge(
        Edge::between_nodes(folded, follower)
            .with_route(EdgeRoute::bezier_with_curvature(0.25).with_center(Some(control)))
            .with_waypoints(vec![control])
            .with_label("main")
            .with_extra_label(
                EdgeLabel::new("pin").with_placement(EdgeLabelPlacement::CanvasPoint(control)),
            ),
    );
    let mut store = GraphStore::new(graph);
    let batch = plan_align_nodes(
        &store,
        &synced(&store),
        &store.policy(),
        [folded, follower, anchor],
        AlignAxis::Left,
    )
    .unwrap();
    applied(store.apply_change_batch(&batch));
    assert_eq!(store.node(folded).unwrap().pos, point(115., 80.));
    assert_eq!(store.node(follower).unwrap().pos, point(135., 150.));
    let edge = store.edge(edge).unwrap();
    assert_eq!(edge.route.center(), Some(point(155., 125.)));
    assert_eq!(edge.waypoints.as_ref(), [point(155., 125.)]);
    assert_eq!(
        edge.extra_labels[0].placement,
        EdgeLabelPlacement::CanvasPoint(point(155., 125.))
    );
    assert_index(&store);
}

#[test]
fn alignment_expands_nested_frames_and_moves_selected_descendants_once() {
    let mut graph: Graph = Graph::new();
    let outer = graph.add_node(Node::container_frame(
        "outer",
        rect(100., 100., 300., 300.),
        (),
    ));
    let inner = graph.add_node(
        Node::container_frame("inner", rect(140., 140., 160., 160.), ()).with_container(outer),
    );
    let a = graph.add_node(
        card(160., 160., 60., 40.)
            .with_container(inner)
            .with_extent(NodeExtent::Container)
            .with_expand_container(true),
    );
    let b = graph.add_node(card(25., 185., 80., 45.));
    let mut store = GraphStore::new(graph.clone());
    let batch = plan_align_nodes(
        &store,
        &synced(&store),
        &store.policy(),
        [a, b],
        AlignAxis::Left,
    )
    .unwrap();
    applied(store.apply_change_batch(&batch));
    let view = synced(&store);
    assert_eq!(view.node_rect(&store, a).unwrap().left(), 25.);
    assert_eq!(view.node_rect(&store, inner).unwrap().left(), 9.);
    assert_eq!(view.node_rect(&store, outer).unwrap().left(), -7.);
    assert!(store.undo());
    assert_eq!(store.graph(), &graph);
    let batch = plan_align_nodes(
        &store,
        &synced(&store),
        &store.policy(),
        [inner, a, b],
        AlignAxis::Left,
    )
    .unwrap();
    applied(store.apply_change_batch(&batch));
    let view = synced(&store);
    assert_eq!(view.node_rect(&store, inner).unwrap().left(), 25.);
    assert_eq!(view.node_rect(&store, a).unwrap().left(), 45.);
    assert_index(&store);
}

#[track_caller]
fn assert_conflict(store: &mut GraphStore, undo: bool) {
    let before = store.graph().clone();
    let revisions = store.revisions();
    let outcome = if undo {
        store.undo_receipt()
    } else {
        store.redo_receipt()
    };
    assert_eq!(
        outcome,
        UndoOutcome::Empty {
            skipped_conflicted: 1
        }
    );
    assert_eq!(store.graph(), &before);
    assert_eq!(store.revisions(), revisions);
    assert_index(store);
}

#[test]
fn guarded_connections_check_final_policy_without_evicting_remote_edges() {
    for undo in [true, false] {
        for case in [
            "single",
            "replace",
            "duplicate ports",
            "cycle",
            "self",
            "duplicate nodes",
            "direction",
            "validator",
        ] {
            let mut graph: Graph = Graph::new();
            let [a, b, c] = [0., 150., 300.].map(|x| graph.add_node(card(x, 0., 40., 40.)));
            let pa = graph.add_port(Port::new(a, "out", PortDirection::Out));
            let pb = graph.add_port(Port::new(b, "in", PortDirection::In).with_capacity(
                if case == "duplicate ports" {
                    PortCapacity::Multi
                } else {
                    PortCapacity::Single
                },
            ));
            let pc = graph.add_port(Port::new(c, "out", PortDirection::Out));
            let (local, other) = match case {
                "single" | "replace" => (
                    Edge::between_ports(a, pa, b, pb),
                    Edge::between_ports(c, pc, b, pb),
                ),
                "duplicate ports" => (
                    Edge::between_ports(a, pa, b, pb),
                    Edge::between_ports(a, pa, b, pb),
                ),
                "cycle" => (Edge::between_nodes(a, b), Edge::between_nodes(b, a)),
                "self" => (Edge::between_nodes(a, a), Edge::between_nodes(b, c)),
                "duplicate nodes" => (Edge::between_nodes(a, b), Edge::between_nodes(a, b)),
                "direction" => (Edge::between_ports(a, pa, c, pc), Edge::between_nodes(b, c)),
                "validator" => (Edge::between_nodes(a, b), Edge::between_nodes(b, c)),
                _ => unreachable!(),
            };
            let id = local.id;
            if undo {
                graph.add_edge(local.clone());
            }
            let mut store = GraphStore::new(graph);
            if undo {
                changes(&mut store, vec![GraphChange::Disconnect(id)]);
            } else {
                store.transaction(|tx| tx.add_edge(local)).unwrap();
                assert!(store.undo());
            }
            let other_id = other.id;
            store.remote_transaction(|tx| tx.add_edge(other)).unwrap();
            store.set_policy(
                GraphPolicy::dag()
                    .with_duplicate_node_edges(false)
                    .with_replace_on_single_capacity(case == "replace"),
            );
            if case == "validator" {
                store = store.with_connection_validator(move |graph, _, _, _| {
                    assert!(graph.edges.contains_key(&id) && graph.edges.contains_key(&other_id));
                    Err("denied".into())
                });
            }
            assert_conflict(&mut store, undo);
        }
    }
}

#[test]
fn guarded_reconnect_rejects_a_cycle_through_a_remote_endpoint() {
    let mut graph: Graph = Graph::new();
    let [a, b, c] = [0., 150., 300.].map(|x| graph.add_node(card(x, 0., 40., 40.)));
    let edge = graph.add_edge(Edge::between_nodes(a, b));
    let mut store = GraphStore::new(graph).with_policy(GraphPolicy::dag());
    changes(
        &mut store,
        vec![GraphChange::Reconnect {
            edge,
            endpoint: EdgeEndpoint::Target,
            node: c,
            anchor: EdgeAnchor::side(HandlePosition::Left),
        }],
    );
    store
        .remote_transaction(|tx| tx.add_edge(Edge::between_nodes(b, a)))
        .unwrap();
    assert_conflict(&mut store, true);
}

#[test]
fn guarded_branch_replay_preserves_remote_fields_and_scopes_order_to_parent() {
    for (order_only, moved) in [(true, false), (true, true), (false, true)] {
        let mut graph: Graph = Graph::new();
        let a = graph.add_node(card(0., 0., 40., 40.));
        let b = graph.add_node(card(300., 0., 40., 40.));
        let node = graph.add_node(card(150., 0., 40., 40.).with_branch_parent(a, 1));
        let mut store = GraphStore::new(graph);
        let reparent = |parent, sibling_order, side| GraphChange::ReparentBranch {
            node,
            parent: Some(parent),
            sibling_order,
            side: Some(side),
        };
        let (order, side) = if order_only {
            (2, BranchSide::Auto)
        } else {
            (1, BranchSide::Left)
        };
        changes(&mut store, vec![reparent(a, order, side)]);
        let parent = if moved { b } else { a };
        remote(&mut store, vec![reparent(parent, 9, BranchSide::Right)]);
        if order_only && moved {
            assert_conflict(&mut store, true);
            continue;
        }
        replayed(store.undo_receipt(), 0);
        let facts = store.node(node).unwrap();
        assert_eq!(facts.branch_parent, Some(parent));
        assert_eq!(
            (facts.sibling_order, facts.branch_side),
            if order_only {
                (1, BranchSide::Right)
            } else {
                (9, BranchSide::Auto)
            }
        );
    }
}

#[test]
fn guarded_batch_validates_only_final_bounds_near_float_max() {
    let mut graph: Graph = Graph::new();
    let node = graph.add_node(card(0., 0., f32::MAX, 40.));
    let mut store = GraphStore::new(graph);
    // The local move fits, but a later remote translation makes the intermediate
    // restored width overflow until the move is undone as well.
    changes(
        &mut store,
        vec![
            GraphChange::MoveNodes(vec![(node, point(-1.0e32, 0.))]),
            GraphChange::ResizeNode {
                node,
                sizing: NodeSizing::fixed(1.0e32, 40.),
            },
        ],
    );
    remote(
        &mut store,
        vec![GraphChange::MoveNodes(vec![(node, point(1.0e32, 0.))])],
    );
    replayed(store.undo_receipt(), 0);
    assert_eq!(store.node(node).unwrap().pos, point(0., 0.));
    assert_eq!(
        store.node(node).unwrap().sizing,
        NodeSizing::fixed(f32::MAX, 40.)
    );
    store.graph().validate().unwrap();
}

#[test]
fn ungroup_rechecks_delete_permission_atomically_and_promotes_direct_members() {
    let mut graph: Graph = Graph::new();
    let outer = graph.add_node(Node::container_frame("outer", rect(0., 0., 500., 500.), ()));
    let frame = graph.add_node(
        Node::container_frame("frame", rect(50., 50., 250., 250.), ()).with_container(outer),
    );
    let child = graph.add_node(card(100., 100., 40., 40.).with_container(frame));
    let mut store = GraphStore::new(graph.clone());
    let plan = plan_ungroup_container(&store, &synced(&store), &store.policy(), frame).unwrap();
    let plan: ChangeBatch = serde_json::from_str(&serde_json::to_string(&plan).unwrap()).unwrap();
    store.set_policy(store.policy().with_deletable(false));
    let error = CommitError::NotDeletable(frame);
    assert_eq!(store.ungroup_container(frame), Err(error.clone()));
    assert_eq!(
        store.apply_change_batch(&plan),
        ApplyOutcome::Rejected(error)
    );
    assert_eq!(store.graph(), &graph);
    assert_eq!(store.undo_len(), 0);
    assert_eq!(store.revisions(), GraphRevisions::default());
    store.set_policy(GraphPolicy::default());
    assert!(store.ungroup_container(child).is_err());
    assert!(store.ungroup_container(NodeId::new()).is_err());
    assert_eq!(
        store.ungroup_container(frame).unwrap().delta.removed_nodes,
        [frame]
    );
    assert_eq!(store.node(child).unwrap().container, Some(outer));
    assert!(store.undo());
    assert_eq!(store.graph(), &graph);
}

fn send(engine: &mut CanvasEngine, store: &mut GraphStore, input: CanvasInput) -> CanvasEffects {
    engine.dispatch(store, input, InputContext::default())
}

#[test]
fn remote_cut_retests_the_whole_stroke_for_authored_and_structural_routes() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(100., 100., 80., 60.));
    let b = graph.add_node(card(500., 100., 80., 60.).with_branch_parent(a, 0));
    let edge = graph.add_edge(Edge::between_nodes(a, b).with_route(EdgeRoute::Straight));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::new(CanvasProfile::mindmap_derived());
    engine.set_tool_mode(ToolMode::Cut);
    let mount = engine.begin_frame(&store, VIEW);
    engine.finish_frame(&store, mount, []);
    let end = sample(300., 220., 1.1);
    send(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown(sample(300., 60., 1.)),
    );
    send(&mut engine, &mut store, CanvasInput::PointerMove(end));
    let before = engine.presentation(&store);
    assert!(before.cut_edges.contains(&edge));
    assert!(before.cut_structural_branches.contains(&b));
    let receipt = remote(
        &mut store,
        vec![GraphChange::MoveNodes(vec![
            (a, point(100., 400.)),
            (b, point(500., 400.)),
        ])],
    );
    engine.sync_remote_receipt(&store, &receipt);
    let after = engine.presentation(&store);
    assert!(after.cut_edges.is_empty() && after.cut_structural_branches.is_empty());
    send(&mut engine, &mut store, CanvasInput::PointerUp(end));
    assert!(store.edge(edge).is_some());
    assert_eq!(store.node(b).unwrap().branch_parent, Some(a));
    assert_eq!(store.undo_len(), 0);
}

#[test]
fn remote_label_replacement_cancels_click_and_active_drag() {
    for drag in [false, true] {
        let mut graph: Graph = Graph::new();
        let a = graph.add_node(card(100., 100., 80., 60.));
        let b = graph.add_node(card(500., 100., 80., 60.));
        let edge = graph.add_edge(
            Edge::between_nodes(a, b)
                .with_route(EdgeRoute::Straight)
                .with_extra_label(EdgeLabel::new("A")),
        );
        let mut store = GraphStore::new(graph);
        let mut engine = CanvasEngine::default();
        let mount = engine.begin_frame(&store, VIEW);
        let mut plan = engine.finish_frame(&store, mount, []);
        let at = plan
            .edge_labels()
            .iter()
            .find(|label| label.label_index == 1)
            .unwrap()
            .screen_pos;
        let mut hits = FrameHits::default();
        hits.push_label(
            edge,
            1,
            Some(ViewRect::new(
                ViewPoint::new(at.x - 20., at.y - 10.),
                ViewSize::new(40., 20.),
            )),
        );
        assert!(engine.publish_frame_hits(&mut plan, hits));
        let down = sample(at.x, at.y, 1.);
        send(&mut engine, &mut store, CanvasInput::PointerDown(down));
        let end = if drag { sample(425., 190., 1.1) } else { down };
        if drag {
            send(&mut engine, &mut store, CanvasInput::PointerMove(end));
            assert!(engine.presentation(&store).dragging_edge_label.is_some());
        }
        let receipt = remote(
            &mut store,
            vec![GraphChange::SetEdgeExtraLabels {
                edge,
                labels: vec![EdgeLabel::new("B")],
            }],
        );
        let effects = engine.sync_remote_receipt(&store, &receipt);
        assert_eq!(effects.capture, PointerCaptureEffect::Release);
        assert!(!engine.has_active_gesture());
        let up = send(&mut engine, &mut store, CanvasInput::PointerUp(end));
        assert!(
            !up.events
                .iter()
                .any(|e| matches!(e, CanvasEvent::EdgeLabelClicked { .. }))
        );
        assert_eq!(
            store.edge(edge).unwrap().label_at(1),
            Some(("B", EdgeLabelPlacement::Auto))
        );
        assert_eq!(store.undo_len(), 0);
    }
}

#[test]
fn remote_drag_expands_new_hidden_container_and_branch_members_atomically() {
    for branch in [false, true] {
        let mut graph: Graph = Graph::new();
        let root = graph.add_node(if branch {
            card(100., 100., 140., 90.).with_collapsed(true)
        } else {
            Node::container_frame("frame", rect(100., 100., 140., 90.), ())
                .with_container_collapsed(true)
        });
        let existing = graph.add_node(card(420., 310., 40., 40.));
        let mut store = GraphStore::new(graph);
        let mut profile = CanvasProfile::default();
        profile.gestures.carry_branch_subtree = true;
        profile.gestures.alignment_snap_px = None;
        let mut engine = CanvasEngine::new(profile);
        let end = start_drag(&mut engine, &mut store);
        let (added, receipt) = store
            .remote_transaction(|tx| {
                let new = card(160., 130., 40., 40.);
                let new = if branch {
                    tx.reparent_branch(existing, Some(root), 0, None)?;
                    new.with_branch_parent(root, 1)
                } else {
                    tx.set_container(existing, Some(root))?;
                    let mut child = new.with_container(root);
                    child.draggable = Some(false);
                    child
                };
                tx.add_node_with_ports(new, [])
            })
            .unwrap();
        engine.sync_remote_receipt(&store, &receipt.unwrap());
        let before = store.graph().clone();
        let preview = engine.presentation(&store);
        for id in [added, existing] {
            assert!(!engine.view().is_node_effectively_visible(id));
            assert!(preview.dragging_nodes.contains(&id));
        }
        applied(
            send(&mut engine, &mut store, CanvasInput::PointerUp(end))
                .last_apply_outcome()
                .cloned()
                .unwrap(),
        );
        for id in [root, added, existing] {
            assert_eq!(
                store.node(id).unwrap().pos,
                before.nodes[&id].pos + point(105., 34.)
            );
        }
        assert!(store.undo());
        assert_eq!(store.graph(), &before);
    }
}

#[test]
fn remote_group_resize_rebases_members_and_followers_or_releases_on_permission_loss() {
    for active in [false, true] {
        for revoke in [false, true] {
            let mut graph: Graph = Graph::new();
            let a = graph.add_node(card(100., 100., 120., 80.));
            let b = graph.add_node(card(450., 150., 150., 80.).with_resizable(true));
            let frame = graph.add_node(
                Node::container_frame("frame", rect(260., 180., 135., 90.), ())
                    .with_container_collapsed(true),
            );
            let mut store =
                GraphStore::new(graph).with_policy(GraphPolicy::default().with_resizable(true));
            let mut profile = CanvasProfile::workflow();
            profile.gestures.alignment_snap_px = None;
            profile.gestures.grid_snap = None;
            let mut engine = CanvasEngine::new(profile);
            let mut selection = Selection::default();
            selection.nodes.extend([a, b, frame]);
            engine.set_selection(&store, selection);
            let mount = engine.begin_frame(&store, VIEW);
            let bounds = engine
                .finish_frame(&store, mount, [])
                .group_resize_bounds
                .unwrap();
            let down = sample(bounds.right(), bounds.bottom(), 1.);
            let end = sample(bounds.right() + 100., bounds.bottom() + 50., 1.1);
            send(&mut engine, &mut store, CanvasInput::PointerDown(down));
            if active {
                send(&mut engine, &mut store, CanvasInput::PointerMove(end));
            }
            let (child, receipt) = store
                .remote_transaction(|tx| {
                    tx.move_nodes([(b, point(500., 150.))])?;
                    tx.resize_node(b, NodeSizing::fixed(200., 80.))?;
                    tx.add_node_with_ports(card(280., 200., 50., 40.).with_container(frame), [])
                })
                .unwrap();
            if revoke {
                store.set_policy(GraphPolicy::default());
            }
            let before = store.graph().clone();
            let effects = engine.sync_remote_receipt(&store, &receipt.unwrap());
            if revoke {
                assert_eq!(effects.capture, PointerCaptureEffect::Release);
                assert!(!engine.has_active_gesture());
                send(&mut engine, &mut store, CanvasInput::PointerUp(end));
                assert_eq!(store.graph(), &before);
                continue;
            }
            if !active {
                send(&mut engine, &mut store, CanvasInput::PointerMove(end));
            }
            let preview = engine.presentation(&store).group_resize.unwrap();
            assert_eq!(preview.bounds.right(), 800.);
            assert!(preview.nodes[&b].size.width > 200.);
            assert_eq!(
                preview.nodes[&child].origin - point(280., 200.),
                preview.nodes[&frame].origin - point(260., 180.)
            );
            applied(
                send(&mut engine, &mut store, CanvasInput::PointerUp(end))
                    .last_apply_outcome()
                    .cloned()
                    .unwrap(),
            );
            assert_eq!(store.node(child).unwrap().pos, preview.nodes[&child].origin);
            assert_eq!(
                store.node(b).unwrap().sizing,
                NodeSizing::fixed_size(preview.nodes[&b].size)
            );
            assert!(store.undo());
            assert_eq!(store.graph(), &before);
        }
    }
}

#[test]
fn match_size_clamps_extents_and_accepts_one_target_with_a_locked_reference() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(
        card(100., 100., 40., 40.)
            .with_resizable(true)
            .with_extent(NodeExtent::Rect(rect(90., 90., 85., 65.))),
    );
    let b = graph.add_node(card(250., 100., 160., 90.).with_resizable(true));
    let reference = graph.add_node(card(500., 100., 200., 200.).with_resizable(false));
    let mut store = GraphStore::new(graph);
    let batch = plan_match_size(
        &store,
        &synced(&store),
        &store.policy(),
        [a, b],
        MatchSizeAxis::Both,
        MatchSizeTarget::Min,
    )
    .unwrap();
    applied(store.apply_change_batch(&batch));
    assert_eq!(store.node(a).unwrap().sizing, NodeSizing::fixed(40., 40.));
    assert_eq!(store.node(b).unwrap().sizing, NodeSizing::fixed(120., 64.));
    let batch = plan_match_size(
        &store,
        &synced(&store),
        &store.policy(),
        [a],
        MatchSizeAxis::Both,
        MatchSizeTarget::Reference(reference),
    )
    .unwrap();
    applied(store.apply_change_batch(&batch));
    assert_eq!(store.node(a).unwrap().sizing, NodeSizing::fixed(75., 55.));
}

#[test]
fn remote_drag_stays_under_the_pointer_when_the_grid_resnaps() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(card(100., 100., 75., 62.));
    let mut store = GraphStore::new(graph);
    let mut profile = CanvasProfile::default();
    profile.gestures.alignment_snap_px = None;
    profile.gestures.grid_snap = Some(CanvasSize::new(20., 20.));
    let mut engine = CanvasEngine::new(profile);
    let end = start_drag(&mut engine, &mut store);
    let before = engine.presented_pos(root);
    for pos in [point(112., 107.), point(134., 119.)] {
        let receipt = remote(&mut store, vec![GraphChange::MoveNodes(vec![(root, pos)])]);
        engine.sync_remote_receipt(&store, &receipt);
        assert_eq!(engine.presented_pos(root), before);
    }
    applied(
        send(&mut engine, &mut store, CanvasInput::PointerUp(end))
            .last_apply_outcome()
            .cloned()
            .unwrap(),
    );
    assert_eq!(store.node(root).unwrap().pos, point(240., 160.));
}

#[test]
fn match_size_uses_the_current_floor_and_only_expands_permitted_frames() {
    for growable in [false, true] {
        let mut graph: Graph = Graph::new();
        let frame = graph.add_node(
            Node::container_frame("frame", rect(80., 80., 120., 120.), ()).with_resizable(growable),
        );
        let id = graph.add_node(
            card(100., 100., 40., 40.)
                .with_resizable(true)
                .with_container(frame)
                .with_extent(NodeExtent::Container)
                .with_expand_container(true),
        );
        let reference = graph.add_node(card(400., 100., 32., 160.).with_resizable(false));
        let mut store = GraphStore::new(graph);
        let batch = plan_match_size(
            &store,
            &synced(&store),
            &store.policy(),
            [id],
            MatchSizeAxis::Both,
            MatchSizeTarget::Reference(reference),
        )
        .unwrap();
        applied(store.apply_change_batch(&batch));
        assert_eq!(
            store.node(id).unwrap().sizing,
            NodeSizing::fixed(40., if growable { 160. } else { 100. })
        );
        let view = synced(&store);
        let bounds = view.node_rect(&store, frame).unwrap();
        assert!(bounds.contains_rect(view.node_rect(&store, id).unwrap()));
        assert_eq!(bounds.bottom() > 200., growable);
    }
}

#[test]
fn transition_keys_and_read_only_preconditions_preserve_every_revision_axis() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(0., 0., 80., 40.));
    let b = graph.add_node(card(150., 0., 80., 40.));
    let edge = graph.add_edge(Edge::between_nodes(a, b));
    let mut store = GraphStore::new(graph.clone()).with_policy(GraphPolicy::read_only());
    let other = GraphStore::new(graph);
    let stamp = DocumentStamp::of(&store);
    let empty = ChangeReceipt::new(store.source_id(), store.revisions(), GraphDelta::default());
    assert!(!empty.summary.changed && empty.content_delta.is_empty());
    assert_eq!(
        empty.with_instance_id(store.instance_id()).document_key(),
        stamp.key
    );
    let batch = ChangeBatch::new(vec![GraphChange::SetEdgeExtraLabels {
        edge,
        labels: vec![EdgeLabel::new("queued")],
    }])
    .with_stamp(stamp);
    assert_eq!(batch.expected_content_rev, Some(0));
    assert_eq!(batch.expected_geometry_rev, Some(0));
    assert_eq!(batch.validate(&store), Err(CommitError::ReadOnly));
    assert_eq!(batch.validate_preconditions(&store), Ok(()));
    assert_eq!(
        batch.validate_preconditions(&other),
        Err(CommitError::StaleInstance)
    );
    assert!(matches!(
        batch.validate_preconditions(&GraphStore::<()>::default()),
        Err(CommitError::StaleDocument { .. })
    ));
    for stale in [
        batch.clone().with_expected_geometry_rev(1),
        batch.clone().with_expected_topology_rev(1),
    ] {
        assert!(matches!(
            stale.validate_preconditions(&store),
            Err(CommitError::StaleRevision { .. })
        ));
    }
    let (_, receipt) = store
        .remote_transaction(|tx| tx.set_edge_label(edge, Some("live".into())))
        .unwrap();
    let receipt = receipt.unwrap();
    assert_eq!(receipt.document_key(), stamp.key);
    assert_eq!(receipt.content_delta.edges, [edge]);
    let reconstructed = ChangeReceipt::from_transition(
        stamp.key,
        stamp.revisions,
        store.revisions(),
        receipt.delta.clone(),
    )
    .with_content_delta(receipt.content_delta.clone());
    assert_eq!(reconstructed, receipt);
    assert!(matches!(
        store.apply_remote_batch(&batch),
        ApplyOutcome::Rejected(CommitError::StaleContent {
            expected: 0,
            actual: 1
        })
    ));
    assert!(store.graph().edges[&edge].extra_labels.is_empty());
    let content = ChangeBatch::default().with_content_stamp(stamp);
    assert_eq!(content.expected_geometry_rev, None);
    assert!(matches!(
        content.validate_preconditions(&store),
        Err(CommitError::StaleContent { .. })
    ));
}

#[test]
fn remote_receipt_must_identify_the_loading_for_incremental_animation() {
    let mut graph: Graph = Graph::new();
    let id = graph.add_node(card(0., 0., 80., 40.));
    let mut store = GraphStore::new(graph.clone());
    let other = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    engine.sync(&store);
    let receipt = remote(
        &mut store,
        vec![GraphChange::MoveNodes(vec![(id, point(30., 10.))])],
    );
    let stale = receipt.clone().with_instance_id(other.instance_id());
    let rejected = engine.sync_remote_receipt_animated(&store, &stale);
    assert_eq!(
        rejected.last_apply_outcome().cloned(),
        Some(ApplyOutcome::Rejected(CommitError::StaleInstance))
    );
    assert_eq!(engine.presented_pos(id), Some(point(0., 0.)));
    let mut anonymous = receipt.with_instance_id(None);
    anonymous.delta = GraphDelta::default();
    engine.sync_remote_receipt_animated(&store, &anonymous);
    assert!(!engine.is_layout_animating());
    assert_eq!(engine.presented_pos(id), Some(point(30., 10.)));
}

#[test]
fn content_delta_tracks_net_payloads_labels_and_port_owners_through_history() {
    let mut graph: Graph<u32, u32, u32> = Graph::new();
    let a = graph.add_node(Node::new("card", point(0., 0.), 0));
    let b = graph.add_node(Node::new("card", point(100., 0.), 0));
    let edge = graph.add_edge(Edge::between_nodes(a, b));
    let port = graph.add_port(Port::new(a, "out", PortDirection::Out));
    let mut store = GraphStore::new(graph);
    let base = store.revisions();
    let receipt = applied(
        store
            .try_transaction_receipt_eq::<StoreError>(|tx| {
                tx.update_node_data(a, |n| *n = 7)?;
                tx.update_node_data(b, |n| *n = 4)?;
                tx.update_node_data(b, |n| *n = 0)?;
                tx.update_edge_data(edge, |n| *n = 9)?;
                tx.set_edge_label(edge, Some("new".into()))?;
                let mut changed = tx.remove_port(port)?;
                changed.data = 3;
                tx.add_port(changed)?;
                Ok(())
            })
            .unwrap(),
    );
    assert_eq!(receipt.content_delta.nodes, [a]);
    assert_eq!(receipt.content_delta.edges, [edge]);
    assert_eq!(receipt.content_delta.port_nodes, [a]);
    assert_eq!(receipt.revisions.spatial_key(), base.spatial_key());
    assert_eq!(receipt.revisions.content, base.content + 1);
    assert_eq!(
        replayed(store.undo_outcome(), 0).content_delta,
        receipt.content_delta
    );
    assert_eq!(
        replayed(store.redo_outcome(), 0).content_delta,
        receipt.content_delta
    );
    let payload = applied(
        store
            .try_remote_transaction_receipt_eq::<StoreError>(|tx| {
                tx.update_node_data(b, |n| *n = 3)
            })
            .unwrap(),
    );
    assert!(payload.delta.is_empty() && payload.summary.changed);
    assert_eq!(payload.content_delta.nodes, [b]);
    assert_eq!(
        replayed(store.undo_receipt(), 0).content_delta,
        receipt.content_delta
    );
    assert_eq!(store.graph().nodes[&b].data, 3);
    assert_eq!(store.graph().ports[&port].data, 0);
    assert_index(&store);
}

#[test]
fn reverted_payloads_with_metadata_edits_preserve_remote_data_through_history() {
    let mut graph: Graph<u32, u32> = Graph::new();
    let a = graph.add_node(Node::new("card", point(0., 0.), 0));
    let b = graph.add_node(Node::new("card", point(100., 0.), 0));
    let edge = graph.add_edge(Edge::between_nodes(a, b));
    let mut store = GraphStore::new(graph);
    let receipt = applied(
        store
            .try_transaction_receipt_eq::<StoreError>(|tx| {
                for value in [4, 0] {
                    tx.update_node_data(a, |n| *n = value)?;
                    tx.update_edge_data(edge, |n| *n = value)?;
                }
                tx.set_node_connect_handle_sides(a, Some(SideMask::NONE))?;
                tx.set_edge_label(edge, Some("local".into()))?;
                Ok(())
            })
            .unwrap(),
    );
    assert_eq!(receipt.content_delta.nodes, [a]);
    assert_eq!(receipt.content_delta.edges, [edge]);
    store
        .remote_transaction(|tx| {
            tx.update_node_data(a, |n| *n = 3)?;
            tx.update_edge_data(edge, |n| *n = 3)
        })
        .unwrap();
    for undo in [true, false] {
        let outcome = if undo {
            store.undo_receipt()
        } else {
            store.redo_receipt()
        };
        assert_eq!(replayed(outcome, 0).content_delta, receipt.content_delta);
        let node = &store.graph().nodes[&a];
        let wire = &store.graph().edges[&edge];
        assert_eq!((node.data, wire.data), (3, 3));
        assert_eq!(node.connect_handle_sides, (!undo).then_some(SideMask::NONE));
        assert_eq!(wire.label.as_deref(), (!undo).then_some("local"));
    }
}

#[test]
fn stamped_z_order_and_connector_plans_reject_interleaved_geometry_changes() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(0., 0., 50., 50.));
    let b = graph.add_node(card(100., 0., 50., 50.));
    let mut store = GraphStore::new(graph);
    let stamp = DocumentStamp::of(&store);
    let front = |id| ChangeBatch::new(bring_nodes_to_front_changes(&store, [id])).with_stamp(stamp);
    let pane_a = front(a);
    let pane_b = front(b);
    let connector = ChangeBatch::new(vec![GraphChange::SetBranchConnector {
        node: a,
        connector: None,
    }])
    .with_stamp(stamp);
    applied(store.apply_change_batch(&pane_b));
    for stale in [pane_a, connector] {
        assert!(matches!(
            store.apply_change_batch(&stale),
            ApplyOutcome::Rejected(CommitError::StaleRevision {
                expected_geometry: Some(_),
                ..
            })
        ));
    }
    assert!(store.node(b).unwrap().z_index > store.node(a).unwrap().z_index);
}

#[test]
fn domain_errors_have_distinct_matchable_causes() {
    let node = NodeId::new();
    let parent = NodeId::new();
    let port = PortId::new();
    let edge = EdgeId::new();
    for (error, expected) in [
        (
            StoreError::MissingNode(node),
            CommitError::MissingNode(node),
        ),
        (
            StoreError::MissingEdge(edge),
            CommitError::MissingEdge(edge),
        ),
        (
            StoreError::MissingPort(port),
            CommitError::MissingPort(port),
        ),
        (
            StoreError::BranchCycle { node, parent },
            CommitError::BranchCycle,
        ),
        (
            StoreError::ContainerCycle {
                node,
                container: parent,
            },
            CommitError::ContainerCycle,
        ),
        (
            StoreError::NotContainer(node),
            CommitError::NotContainer(node),
        ),
        (StoreError::InvalidGeometry, CommitError::InvalidGeometry),
        (
            StoreError::InvalidSummary(node),
            CommitError::InvalidSummary,
        ),
        (
            StoreError::ReconnectNotAllowed {
                edge,
                endpoint: EdgeEndpoint::Target,
            },
            CommitError::ReconnectNotAllowed,
        ),
        (
            StoreError::ConnectionRejected(ConnectionRejection::CycleDetected),
            CommitError::ConnectionRejected(ConnectionRejection::CycleDetected),
        ),
    ] {
        assert_eq!(CommitError::from(error), expected);
        assert!(!expected.to_string().is_empty());
    }
}

#[test]
fn legacy_node_json_and_guarded_replay_preserve_lock_and_handle_overrides() {
    let legacy = r#"{"id":"00000000-0000-0000-0000-000000000001","kind":"card","pos":{"x":0,"y":0},"data":null}"#;
    let inherited: Node = serde_json::from_str(legacy).unwrap();
    assert!(!inherited.locked && inherited.connect_handle_sides.is_none());
    let json = serde_json::to_value(&inherited).unwrap();
    assert!(json.get("locked").is_none() && json.get("connect_handle_sides").is_none());
    let mut custom = card(100., 0., 80., 40.)
        .with_locked(true)
        .with_resizable(true)
        .with_connect_handle_sides(Some(SideMask::HORIZONTAL));
    custom.draggable = Some(false);
    let json = serde_json::to_value(&custom).unwrap();
    assert_eq!(json["locked"], true);
    assert_eq!(
        json["connect_handle_sides"],
        serde_json::json!(["right", "left"])
    );
    assert_eq!(serde_json::from_value::<Node>(json).unwrap(), custom);
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(inherited);
    let b = graph.add_node(custom.with_locked(false));
    let mut store = GraphStore::new(graph).with_policy(GraphPolicy::default().with_resizable(true));
    let edits = vec![
        GraphChange::SetNodesLocked {
            nodes: vec![a, b],
            locked: true,
        },
        GraphChange::SetNodeConnectHandleSides {
            node: b,
            sides: Some(SideMask::NONE),
        },
    ];
    let edits = serde_json::from_str(&serde_json::to_string(&edits).unwrap()).unwrap();
    let receipt = changes(&mut store, edits);
    assert!(receipt.content_delta.nodes.contains(&b));
    for id in [a, b] {
        let facts = store.node(id).unwrap();
        assert!(
            facts.locked
                && !store.policy().node_draggable(&facts)
                && !store.policy().node_resizable(&facts)
        );
    }
    remote(
        &mut store,
        vec![GraphChange::SetNodesMuted {
            nodes: vec![a],
            muted: true,
        }],
    );
    replayed(store.undo_outcome(), 0);
    assert!(store.node(a).unwrap().muted);
    assert_eq!(
        store.node(b).unwrap().connect_handle_sides,
        Some(SideMask::HORIZONTAL)
    );
    replayed(store.redo_outcome(), 0);
    assert_eq!(
        store.node(b).unwrap().connect_handle_sides,
        Some(SideMask::NONE)
    );
    store.set_nodes_locked([a, b], false).unwrap();
    let inherited = store.node(a).unwrap();
    let custom = store.node(b).unwrap();
    assert_eq!((inherited.draggable, inherited.resizable), (None, None));
    assert_eq!(
        (custom.draggable, custom.resizable),
        (Some(false), Some(true))
    );
    assert!(store.policy().node_draggable(&inherited) && store.policy().node_resizable(&inherited));
    assert!(!store.policy().node_draggable(&custom) && store.policy().node_resizable(&custom));
    store.set_policy(GraphPolicy::read_only());
    assert!(!store.node(a).unwrap().locked);
}

#[test]
fn controlled_cut_preflights_every_node_and_legacy_history_requests_resync() {
    struct Legacy(GraphStore, Vec<NodeId>);
    delegate_graph_source!(impl for Legacy => |host| &host.0;);
    impl GraphCommandTarget for Legacy {
        fn apply_change_batch(&mut self, batch: &ChangeBatch) -> ApplyOutcome {
            self.0.apply_change_batch(batch)
        }
        fn copy_selection(&mut self, nodes: &[NodeId]) -> bool {
            self.1 = nodes.to_vec();
            true
        }
        fn undo(&mut self) -> bool {
            self.0.undo()
        }
        fn redo(&mut self) -> bool {
            self.0.redo()
        }
    }
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(0., 0., 50., 50.));
    let mut protected = card(100., 0., 50., 50.);
    protected.deletable = Some(false);
    let b = graph.add_node(protected);
    let mut host = Legacy(GraphStore::new(graph), vec![b]);
    let delete = |nodes| {
        ChangeBatch::new(vec![GraphChange::Delete {
            nodes,
            edges: vec![],
        }])
    };
    assert_eq!(
        host.cut_selection(&delete(vec![a, b])),
        ApplyOutcome::Rejected(CommitError::NotDeletable(b))
    );
    assert_eq!(host.cut_selection(&delete(vec![])), ApplyOutcome::Noop);
    assert!(matches!(
        host.cut_selection(&delete(vec![a]).with_expected_geometry_rev(1)),
        ApplyOutcome::Rejected(CommitError::StaleRevision { .. })
    ));
    assert_eq!(host.1, [b]);
    assert_eq!(host.node_count(), 2);
    applied(host.cut_selection(&delete(vec![a])));
    assert_eq!(host.1, [a]);
    for undo in [true, false] {
        let base = host.revisions().unwrap();
        let replay = if undo {
            host.undo_outcome()
        } else {
            host.redo_outcome()
        };
        let receipt = replayed(replay, 0);
        assert_eq!(receipt.base_revisions, Some(base));
        assert_ne!(receipt.revisions, base);
        assert_eq!(Some(receipt.revisions), host.revisions());
        assert!(receipt.full_resync);
        assert_eq!(receipt.document_key(), host.document_key());
    }
}

#[test]
fn direct_commands_bypass_text_and_shortcut_routing_but_preserve_receipts() {
    struct Host(GraphStore);
    delegate_graph_source!(impl for Host => |host| &host.0;);
    delegate_graph_command_target!(impl for Host => |host| &mut host.0;);
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(0., 0., 50., 50.));
    let mut host = Host(GraphStore::new(graph));
    let mut profile = CanvasProfile::default();
    profile.bindings.host_shortcut_policy = HostShortcutPolicy::EmitEvent;
    profile.interaction.paste_placement = PastePlacement::StepOffset(point(8., 12.));
    let mut engine = CanvasEngine::new(profile);
    engine.select_node(&host, Some(a));
    engine.set_external_text_editing(true);
    assert!(
        engine
            .copy_selection(&mut host)
            .events
            .contains(&CanvasEvent::ClipboardCopied)
    );
    let blocked = engine.handle_paste(&mut host, None, false, |_, _| {
        panic!("external text editing must block native paste")
    });
    assert!(!blocked.consumed && blocked.events.is_empty());
    engine.set_external_text_editing(false);
    let native = engine.handle_paste(&mut host, None, false, |_, _| {
        panic!("shortcut must be emitted")
    });
    assert!(
        native.consumed
            && native
                .events
                .contains(&CanvasEvent::ShortcutRequested(HostShortcut::Paste))
    );
    engine.set_external_text_editing(true);
    assert_eq!(host.node_count(), 1);
    let paste = applied(
        engine
            .paste_graph_clipboard(&mut host)
            .last_apply_outcome()
            .cloned()
            .unwrap(),
    );
    assert!(!paste.full_resync);
    assert_eq!(paste.document_key(), host.document_key());
    let pasted = paste.delta.added_nodes[0];
    assert_eq!(host.node(pasted).unwrap().pos, point(8., 12.));
    let duplicate = applied(
        engine
            .duplicate_selection(&mut host)
            .last_apply_outcome()
            .cloned()
            .unwrap(),
    );
    let copy = duplicate.delta.added_nodes[0];
    assert_eq!(
        applied(
            engine
                .cut_selection(&mut host)
                .last_apply_outcome()
                .cloned()
                .unwrap()
        )
        .delta
        .removed_nodes,
        [copy]
    );
    let undo = applied(
        engine
            .undo(&mut host)
            .last_apply_outcome()
            .cloned()
            .unwrap(),
    );
    assert_eq!(undo.delta.added_nodes, [copy]);
    assert!(!undo.full_resync);
    assert_eq!(
        applied(
            engine
                .redo(&mut host)
                .last_apply_outcome()
                .cloned()
                .unwrap()
        )
        .delta
        .removed_nodes,
        [copy]
    );
    engine.select_node(&host, Some(pasted));
    assert_eq!(
        applied(
            engine
                .delete_selection(&mut host)
                .last_apply_outcome()
                .cloned()
                .unwrap()
        )
        .delta
        .removed_nodes,
        [pasted]
    );
    assert_eq!(host.node_count(), 1);
    host.0.set_policy(GraphPolicy::read_only());
    assert_eq!(
        engine.undo(&mut host).last_apply_outcome().cloned(),
        Some(ApplyOutcome::Rejected(CommitError::ReadOnly))
    );
}

#[test]
fn direct_history_reports_exhausted_conflicts() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(0., 0., 40., 40.));
    let mut store = GraphStore::new(graph);
    store.move_nodes([(a, point(12., 4.))]).unwrap();
    remote(
        &mut store,
        vec![GraphChange::Delete {
            nodes: vec![a],
            edges: vec![],
        }],
    );
    let effects = CanvasEngine::default().undo(&mut store);
    assert!(matches!(
        effects.last_apply_outcome().cloned(),
        Some(ApplyOutcome::Rejected(_))
    ));
    assert!(
        effects
            .events
            .iter()
            .any(|event| matches!(event, CanvasEvent::MutationRejected(_)))
    );
}

#[test]
fn host_paste_returns_exact_transition_and_unhandled_uses_graph_placement() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(0., 0., 40., 40.));
    let mut store = GraphStore::new(graph);
    assert!(store.copy_to_clipboard([a]));
    let mut profile = CanvasProfile::default();
    profile.interaction.paste_placement = PastePlacement::StepOffset(point(12., 8.));
    let mut engine = CanvasEngine::new(profile);
    let mut exact = None;
    let pasted = engine.handle_paste(&mut store, Some("host".into()), false, |store, _| {
        let receipt = changes(
            store,
            vec![GraphChange::MoveNodes(vec![(a, point(15., 3.))])],
        );
        exact = Some(receipt.clone());
        PasteOutcome::Committed {
            receipt,
            nodes: vec![a],
            edges: vec![],
        }
    });
    assert_eq!(
        applied(pasted.last_apply_outcome().cloned().unwrap()),
        exact.unwrap()
    );
    assert!(engine.view().selection().nodes.contains(&a));
    assert_eq!(engine.presented_pos(a), Some(point(15., 3.)));
    let native = engine.handle_paste(&mut store, Some("unrecognized".into()), false, |_, _| {
        PasteOutcome::Unhandled
    });
    assert!(!native.consumed);
    assert_eq!(
        native.last_apply_outcome().cloned(),
        Some(ApplyOutcome::Noop)
    );
    let fallback = engine.handle_paste(&mut store, None, false, |_, _| PasteOutcome::Unhandled);
    let receipt = applied(fallback.last_apply_outcome().cloned().unwrap());
    assert!(!receipt.full_resync);
    assert_eq!(
        store.node(receipt.delta.added_nodes[0]).unwrap().pos,
        point(12., 8.)
    );
}

#[test]
fn portable_fragments_remap_ports_hierarchy_and_absolute_points_without_clipboard_state() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(0., 0., 40., 40.).with_locked(true));
    let b = graph.add_node(card(120., 0., 40., 40.).with_branch_parent(a, 0));
    let out = graph.add_port(Port::new(a, "out", PortDirection::Out));
    let input = graph.add_port(Port::new(b, "in", PortDirection::In));
    graph.add_edge(Edge::between_ports(a, out, b, input).with_waypoints(vec![point(60., 5.)]));
    let source = GraphStore::new(graph);
    assert!(source.extract_fragment(&[]).is_none());
    let fragment = source.extract_fragment(&[a, b]).unwrap();
    let bytes = serde_json::to_vec(&fragment).unwrap();
    let transfer: GraphFragment = serde_json::from_slice(&bytes).unwrap();
    let mut target: GraphStore = GraphStore::default();
    assert_eq!(
        target.insert_fragment(&transfer, point(f32::NAN, 0.)),
        Err(StoreError::InvalidGeometry)
    );
    let ids = target.insert_fragment(&transfer, point(5., 10.)).unwrap();
    assert_eq!(
        (ids.nodes.len(), ids.ports.len(), ids.edges.len()),
        (2, 2, 1)
    );
    let edge = target.edge(ids.edges[0]).unwrap();
    assert_eq!(edge.waypoints.as_ref(), [point(65., 15.)]);
    assert_ne!(edge.source, a);
    assert!(target.node(edge.source).unwrap().locked);
    assert_eq!(
        target.node(edge.target).unwrap().branch_parent,
        Some(edge.source)
    );
    assert!(ids.ports.contains(&edge.source_anchor.port_id().unwrap()));
    assert_eq!(transfer, fragment);
    assert!(!source.has_clipboard() && !target.has_clipboard());
    assert_index(&target);
    assert!(target.undo() && target.node_count() == 0);
}

#[test]
fn explicit_padding_orders_and_ungroup_plans_agree_on_sorted_direct_members() {
    use jellyflow::store::{
        UngroupContainerPlan, container_padding_all, container_padding_ltrb,
        container_padding_trbl, plan_ungroup_container_details,
    };
    assert_eq!(container_padding_all(5.), [5.; 4]);
    assert_eq!(
        container_padding_ltrb(1., 2., 3., 4.),
        container_padding_trbl(2., 3., 4., 1.)
    );
    let mut graph: Graph = Graph::new();
    let parent = graph.add_node(Node::container_frame("outer", rect(0., 0., 400., 400.), ()));
    let frame = graph.add_node(
        Node::container_frame("inner", rect(20., 20., 300., 300.), ()).with_container(parent),
    );
    let a = graph.add_node(card(40., 40., 50., 50.).with_container(frame));
    let b = graph.add_node(card(140., 40., 50., 50.).with_container(frame));
    let mut store = GraphStore::new(graph);
    let view = synced(&store);
    let mut members = vec![b, a];
    members.sort_unstable();
    let group =
        GroupContainerPlan::new(rect(20., 20., 300., 300.), 0, Some(parent), members.clone());
    let plan = plan_ungroup_container_details(&store, &view, &store.policy(), frame).unwrap();
    assert_eq!(
        plan,
        UngroupContainerPlan::new(frame, group.parent_container, members)
    );
    let batch = plan.into_change_batch(DocumentStamp::of(&store));
    assert_eq!(
        plan_ungroup_container(&store, &view, &store.policy(), frame),
        Some(batch.clone())
    );
    applied(store.apply_change_batch(&batch));
    for id in group.members {
        assert_eq!(store.node(id).unwrap().container, Some(parent));
    }
    assert!(store.undo());
    assert_eq!(store.node(a).unwrap().container, Some(frame));
}

#[test]
fn unindexed_ports_and_node_anchors_share_splice_completion_checks() {
    use jellyflow::store::{SpliceExpectation, verify_splice_commit};
    struct Flat(GraphStore);
    delegate_graph_source!(impl for Flat => |host| &host.0;
        overrides {
            fn index_capabilities(&self)->GraphIndexCapabilities { GraphIndexCapabilities::NONE }
            fn for_each_node_port(&self,_:NodeId,_:&mut dyn FnMut(PortFacts<'_>)){ panic!("no per-node index") }
        }
    );
    delegate_graph_command_target!(impl for Flat => |host| &mut host.0;);
    for ports in [true, false] {
        let mut graph: Graph = Graph::new();
        let a = graph.add_node(card(0., 0., 40., 40.));
        let b = graph.add_node(card(200., 0., 40., 40.));
        let mid = graph.add_node(card(100., 0., 40., 40.));
        let from = graph.add_port(Port::new(a, "from", PortDirection::Out));
        let to = graph.add_port(Port::new(b, "to", PortDirection::In));
        let input = graph.add_port(Port::new(mid, "input", PortDirection::In));
        let output = graph.add_port(Port::new(mid, "output", PortDirection::Out));
        let edge = graph.add_edge(if ports {
            Edge::between_ports(a, from, b, to)
        } else {
            Edge::between_nodes(a, b)
        });
        let mut host = Flat(GraphStore::new(graph));
        let mut found = Vec::new();
        host.visit_node_ports(mid, &mut |port| found.push(port.id));
        assert_eq!(found.len(), 2);
        assert!(found.contains(&input) && found.contains(&output));
        let (in_anchor, out_anchor) = if ports {
            assert_eq!(
                resolve_splice_ports(&host, edge, mid, |_, _| true),
                Some((input, output))
            );
            (EdgeAnchor::port(input), EdgeAnchor::port(output))
        } else {
            (EdgeAnchor::default(), EdgeAnchor::default())
        };
        let expected = SpliceExpectation::new(
            host.document_key(),
            &host.edge(edge).unwrap(),
            mid,
            in_anchor,
            out_anchor,
        );
        let request = DropRequest::new(
            DropPreview::for_edge(
                DropIntent::SpliceEdge {
                    edge,
                    canvas_pos: point(100., 0.),
                },
                edge,
            ),
            vec![mid],
            vec![mid],
            CanvasPoint::default(),
            CanvasPoint::default(),
            None,
            ChangeBatch::default().with_geometry_stamp(DocumentStamp::of(&host)),
        );
        assert_eq!(
            commit_splice_drop(&mut host, request.clone(), |_, _, _| false),
            DropCommitOutcome::Rejected(CommitError::NoSplicePorts)
        );
        let mut receipt = if ports {
            let DropCommitOutcome::Committed {
                receipt,
                semantic_completed: true,
            } = commit_splice_drop(&mut host, request, |_, _, _| true)
            else {
                panic!("expected both halves")
            };
            receipt
        } else {
            changes(
                &mut host.0,
                vec![GraphChange::SpliceNodeOntoEdge {
                    edge,
                    node: mid,
                    in_anchor,
                    out_anchor,
                    allow_replace_existing: false,
                }],
            )
        };
        assert!(verify_splice_commit(&host, &receipt, &expected));
        let removed = receipt.delta.added_edges.pop().unwrap();
        assert!(!verify_splice_commit(&host, &receipt, &expected));
        receipt.full_resync = true;
        assert!(verify_splice_commit(&host, &receipt, &expected));
        changes(&mut host.0, vec![GraphChange::Disconnect(removed)]);
        assert!(!verify_splice_commit(&host, &receipt, &expected));
    }
}

#[test]
fn route_transition_only_resets_implicit_waypoints_when_entering_an_arc() {
    use jellyflow::store::resolve_edge_route_update;
    let straight = EdgeRoute::Straight;
    let arc = EdgeRoute::arc(0.25);
    let old = [point(20., 30.)];
    for (current, next) in [
        (straight, straight),
        (arc, arc),
        (arc, straight),
        (straight, arc),
    ] {
        let expected = if current == straight && next == arc {
            vec![]
        } else {
            old.to_vec()
        };
        assert_eq!(
            resolve_edge_route_update(current, next, None, &old),
            expected
        );
        let explicit = vec![point(5., 6.)];
        assert_eq!(
            resolve_edge_route_update(current, next, Some(explicit.clone()), &old),
            explicit
        );
    }
}

#[test]
fn svg_measures_wide_and_multiline_labels_and_escapes_language_metadata() {
    use jellyflow::export::{SvgTextDirection, SvgTextMeasurer};
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(0., 0., 10., 10.));
    let options = SvgExportOptions::new().with_padding(0.).with_font_size(10.);
    let width = |label: &str, measure: Option<&SvgTextMeasurer<'_>>| {
        let labeler = |_: NodeId, _: &NodeFacts<'_>| label.to_owned();
        let mut callbacks = SvgExportCallbacks::new().with_node_label(&labeler);
        callbacks.measure_text = measure;
        let svg = export_svg_with(&graph, &synced(&graph), &options, &callbacks);
        svg.split_once("viewBox=\"")
            .unwrap()
            .1
            .split_whitespace()
            .nth(2)
            .unwrap()
            .parse::<f32>()
            .unwrap()
    };
    assert_eq!(width("abcd", None), 24.);
    assert_eq!(width("漢字Ａ🙂", None), 40.);
    assert_eq!(width("漢字Ａ🙂", Some(&|_, _| f32::NAN)), 40.);
    assert_eq!(
        width(
            "text\n漢字",
            Some(&|line, size| if line == "text" { size * 7. } else { 35. })
        ),
        70.
    );
    let b = graph.add_node(card(260., 0., 10., 10.));
    graph.add_edge(Edge::between_nodes(a, b).with_label("مرحبا"));
    let measured = std::cell::Cell::new(false);
    let measure = |text: &str, size: f32| {
        if text == "مرحبا" {
            measured.set(true);
        }
        size * 5.
    };
    let callbacks = SvgExportCallbacks::new().with_measure_text(&measure);
    for (direction, value) in [
        (SvgTextDirection::Ltr, "ltr"),
        (SvgTextDirection::Rtl, "rtl"),
        (SvgTextDirection::Auto, "auto"),
    ] {
        let options = options.clone().with_lang("ar\"&").with_direction(direction);
        let svg = export_svg_with(&graph, &synced(&graph), &options, &callbacks);
        let root = svg.lines().next().unwrap();
        assert!(root.contains("lang=\"ar&quot;&amp;\""));
        assert!(root.contains(&format!("direction=\"{value}\"")));
        assert!(measured.get());
    }
}
