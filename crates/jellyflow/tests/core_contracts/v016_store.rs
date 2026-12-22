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
fn payload_clone_panic_leaves_both_receipted_replay_directions_atomic() {
    use std::cell::Cell;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    thread_local! { static FAIL_AT: Cell<usize> = const { Cell::new(0) }; }
    #[derive(Debug, PartialEq, Eq)]
    struct Payload(u32);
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
        .transaction(|tx| {
            tx.move_nodes([(a, point(25., 0.))])?;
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
        FAIL_AT.with(|counter| counter.set(2));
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
        assert_index(&store);
        // Exactly one clone per target payload is required by either direction.
        FAIL_AT.with(|counter| counter.set(3));
        replayed(replay(&mut store), 0);
        FAIL_AT.with(|counter| counter.set(0));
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
            assert!(up.apply_outcome.is_none());
        } else {
            applied(
                up.apply_outcome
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
        up.apply_outcome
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
    applied(effects.apply_outcome.unwrap());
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
            .edge_labels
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
                .apply_outcome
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
                    .apply_outcome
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
            .apply_outcome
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
