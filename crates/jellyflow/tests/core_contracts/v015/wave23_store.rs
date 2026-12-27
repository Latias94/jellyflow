use jellyflow::store::{
    DocumentStamp, GraphFragment, PasteReceipt, RevisionDelta, build_splice_changes,
    commit_splice_drop, resolve_splice_ports,
};
use jellyflow::*;

fn point(x_coord: f32, y_coord: f32) -> CanvasPoint {
    CanvasPoint::new(x_coord, y_coord)
}

fn node(id: u64, pos: CanvasPoint) -> Node {
    Node::new("card", pos, ()).with_id(NodeId::from_u64(id))
}

fn history(store: &GraphStore<u32>) -> (usize, usize, u64) {
    (store.undo_len(), store.redo_len(), store.history_epoch())
}

#[test]
fn history_epoch_tracks_coalescing_and_history_even_with_unchanged_lengths() {
    let mut graph: Graph<u32> = Graph::new();
    let node = graph.add_node(Node::new("card", CanvasPoint::default(), 0));
    let mut store = GraphStore::new(graph.clone());
    assert_eq!(history(&store), (0, 0, 0));
    assert!(!store.undo());
    assert!(!store.redo());
    assert_eq!(history(&store), (0, 0, 0));

    for value in 1..=2 {
        store
            .update_node_data_coalesced(node, "typing", |data| *data = value)
            .unwrap();
        assert_eq!(history(&store), (1, 0, u64::from(value)));
    }
    store.seal_undo_group();
    store.seal_undo_group();
    assert_eq!(history(&store), (1, 0, 3));
    store
        .update_node_data_coalesced(node, "typing", |data| *data = 3)
        .unwrap();
    assert_eq!(history(&store), (2, 0, 4));
    assert!(store.undo());
    assert_eq!(store.graph().nodes[&node].data, 2);
    assert_eq!(history(&store), (1, 1, 5));
    assert!(store.redo());
    assert_eq!(store.graph().nodes[&node].data, 3);
    assert_eq!(history(&store), (2, 0, 6));

    let mut store = store.with_max_history(1);
    assert_eq!(history(&store), (1, 0, 7));
    assert!(store.undo());
    assert_eq!(history(&store), (0, 1, 8));
    let revisions = store.revisions();
    store.clear_history();
    assert_eq!(history(&store), (0, 0, 9));
    assert_eq!(store.revisions(), revisions);

    store.replace_graph(graph).unwrap();
    assert_eq!(history(&store), (0, 0, 10));
    let mut store = store.with_max_history(0);
    let epoch = store.history_epoch();
    store.update_node_data(node, |data| *data = 4).unwrap();
    assert_eq!(history(&store), (0, 0, epoch));
}

#[test]
fn rejected_and_net_noop_commands_preserve_history_and_redo() {
    let mut graph: Graph = Graph::new();
    let card = graph.add_node(node(1, point(10.0, 20.0)));
    let mut store = GraphStore::new(graph.clone());
    store.move_nodes([(card, point(30.0, 40.0))]).unwrap();
    assert!(store.undo());
    let revisions = store.revisions();
    let epoch = store.history_epoch();
    let batch = ChangeBatch::new(vec![
        GraphChange::MoveNodes(vec![(card, point(9.0, 9.0))]),
        GraphChange::MoveNodes(vec![(card, point(10.0, 20.0))]),
    ]);
    assert_eq!(store.apply_change_batch(&batch), ApplyOutcome::Noop);
    let missing = NodeId::from_u64(99);
    let batch = ChangeBatch::new(vec![
        GraphChange::MoveNodes(vec![(card, point(9.0, 9.0))]),
        GraphChange::MoveNodes(vec![(missing, point(1.0, 1.0))]),
    ]);
    assert!(matches!(
        store.apply_change_batch(&batch),
        ApplyOutcome::Rejected(_)
    ));
    let mut invalid_graph = graph.clone();
    invalid_graph.nodes.get_mut(&card).unwrap().id = missing;
    assert!(store.reload_graph(invalid_graph).is_err());
    store.set_policy(GraphPolicy::read_only());
    assert!(!store.redo());
    store.set_policy(GraphPolicy::default());
    assert_eq!(store.graph(), &graph);
    assert_eq!(store.revisions(), revisions);
    assert_eq!(
        (store.undo_len(), store.redo_len(), store.history_epoch()),
        (0, 1, epoch)
    );

    store.move_nodes([(card, point(-20.0, 50.0))]).unwrap();
    assert_eq!((store.undo_len(), store.redo_len()), (1, 0));
    assert_eq!(store.history_epoch(), epoch + 1);
}

#[test]
fn stamp_distinguishes_revision_axes_and_document_instances() {
    let mut graph: Graph<u32> = Graph::with_id(GraphId::from_u64(8));
    let card = graph.add_node(Node::new("card", CanvasPoint::default(), 0));
    let mut store = GraphStore::new(graph.clone());
    let first = DocumentStamp::of(&store);
    assert_eq!(first.revisions, GraphRevisions::default());
    assert_eq!(first.known_revisions(), Some(first.revisions));
    assert!(first.changed_since(&first).is_empty());

    store.update_node_data(card, |data| *data = 1).unwrap();
    let content = DocumentStamp::of(&store);
    assert_eq!(
        content.changed_since(&first),
        RevisionDelta::new(false, false, true)
    );
    assert!(!content.topology_or_geometry_changed(&first));
    store.move_nodes([(card, point(100.0, 40.0))]).unwrap();
    let geometry = DocumentStamp::of(&store);
    assert_eq!(
        geometry.changed_since(&content),
        RevisionDelta::new(false, true, false)
    );
    assert!(geometry.topology_or_geometry_changed(&content));
    store
        .add_node(Node::new("card", point(1.0, 1.0), 0))
        .unwrap();
    let topology = DocumentStamp::of(&store);
    assert_eq!(
        topology.changed_since(&geometry),
        RevisionDelta::new(true, false, false)
    );

    let same_document = DocumentStamp::of(&GraphStore::new(graph.clone()));
    assert_eq!(same_document.revisions, first.revisions);
    assert_eq!(same_document.key.source_id(), first.key.source_id());
    assert_ne!(same_document.key.instance_id(), first.key.instance_id());
    assert_eq!(same_document.changed_since(&first), RevisionDelta::ALL);
    store.reload_graph(graph).unwrap();
    assert_eq!(
        DocumentStamp::of(&store).changed_since(&topology),
        RevisionDelta::ALL
    );

    let other_document = DocumentStamp::new(
        DocumentKey::new(GraphId::from_u64(9), first.key.instance_id()),
        first.revisions,
    );
    assert_eq!(other_document.changed_since(&first), RevisionDelta::ALL);
    assert!(other_document.topology_or_geometry_changed(&first));
}

#[test]
fn stamp_is_conservative_for_unversioned_sources_and_wrapping_counters() {
    let graph = Graph::<(), (), ()>::new();
    let source: &dyn GraphSource = &graph;
    let unknown = DocumentStamp::of(source);
    let known = DocumentStamp::new(unknown.key, GraphRevisions::default());
    assert_eq!(unknown.revisions, known.revisions);
    assert_eq!(unknown.known_revisions(), None);
    assert_eq!(unknown.changed_since(&unknown), RevisionDelta::ALL);
    assert_eq!(known.changed_since(&unknown), RevisionDelta::ALL);
    assert_eq!(unknown.changed_since(&known), RevisionDelta::ALL);
    let before_wrap = DocumentStamp::new(
        known.key,
        GraphRevisions {
            geometry: u64::MAX,
            ..GraphRevisions::default()
        },
    );
    assert_eq!(
        known.changed_since(&before_wrap),
        RevisionDelta::new(false, true, false)
    );
}

#[test]
fn paste_centers_authored_bounds_and_translates_absolute_geometry() {
    let mut graph: Graph = Graph::new();
    let first = graph.add_node(
        node(1, point(10.0, 20.0))
            .with_sizing(NodeSizing::fixed(40.0, 20.0))
            .with_origin((0.5, 0.25))
            .with_is_container(true),
    );
    let bend = point(70.0, 35.0);
    let route = EdgeRoute::smooth_step().with_center(Some(bend));
    let second = graph.add_node(
        node(2, point(100.0, 80.0))
            .with_sizing(NodeSizing::fixed(20.0, 20.0))
            .with_container(first)
            .with_branch_parent(first, 1)
            .with_branch_connector(BranchConnectorStyle::new().with_route(route)),
    );
    let out = graph.add_port(Port::new(first, "out", PortDirection::Out));
    let input = graph.add_port(Port::new(second, "in", PortDirection::In));
    let primary = point(60.0, 45.0);
    let extra = point(65.0, 50.0);
    let edge = graph.add_edge(
        Edge::between_ports(first, out, second, input)
            .with_route(route)
            .with_waypoints(vec![bend])
            .with_label("signal")
            .with_label_placement(EdgeLabelPlacement::CanvasPoint(primary))
            .with_extra_label(
                EdgeLabel::new("extra").with_placement(EdgeLabelPlacement::CanvasPoint(extra)),
            ),
    );
    let mut store = GraphStore::new(graph.clone());
    let mut clipboard = store.copy_subgraph([first, second]);
    clipboard.paste_count = 7;
    let fragment = GraphFragment::from(&clipboard);
    let unchanged = fragment.clone();
    let center = point(500.0, -100.0);
    let delta = point(445.0, -157.5);
    let paste: fn(
        &mut GraphStore,
        &GraphFragment,
        CanvasPoint,
    ) -> Result<PasteReceipt, StoreError> = GraphStore::paste_subgraph_at;
    let PasteReceipt {
        nodes,
        ports,
        edges,
        ..
    } = paste(&mut store, &fragment, center).unwrap();
    assert_eq!(fragment, unchanged);
    assert_eq!(clipboard.paste_count, 7);
    let pasted = store.graph().clone();
    let [new_first, new_second] = nodes.as_slice() else {
        panic!("expected two pasted nodes");
    };
    let parent = &pasted.nodes[new_first];
    let child = &pasted.nodes[new_second];
    assert_eq!(parent.pos, graph.nodes[&first].pos + delta);
    assert_eq!(child.pos, graph.nodes[&second].pos + delta);
    assert_eq!(child.container, Some(*new_first));
    assert_eq!(child.branch_parent, Some(*new_first));
    assert_eq!(
        child.branch_connector.unwrap().route.unwrap().center(),
        Some(bend + delta)
    );

    assert_eq!(edges.len(), 1);
    let translated = &pasted.edges[&edges[0]];
    assert_ne!(translated.id, edge);
    assert_eq!(
        (translated.source, translated.target),
        (*new_first, *new_second)
    );
    let new_out = translated.source_anchor.port_id().unwrap();
    let new_input = translated.target_anchor.port_id().unwrap();
    assert_eq!(ports.len(), 2);
    assert!(ports.contains(&new_out));
    assert!(ports.contains(&new_input));
    assert_ne!(new_out, out);
    assert_ne!(new_input, input);
    assert_eq!(pasted.ports[&new_out].node, *new_first);
    assert_eq!(pasted.ports[&new_input].node, *new_second);
    assert_eq!(translated.route.center(), Some(bend + delta));
    assert_eq!(translated.waypoints, [bend + delta]);
    assert_eq!(
        translated.label_placement,
        EdgeLabelPlacement::CanvasPoint(primary + delta)
    );
    assert_eq!(
        translated.extra_labels[0].placement,
        EdgeLabelPlacement::CanvasPoint(extra + delta)
    );
    assert_eq!(store.undo_len(), 1);
    assert!(store.undo());
    assert_eq!(store.graph(), &graph);
    assert!(store.redo());
    assert_eq!(store.graph(), &pasted);
    let again = store.paste_subgraph_at(&fragment, center).unwrap().nodes;
    assert_eq!(store.graph().nodes[&again[0]].pos, parent.pos);
    assert_eq!(store.graph().nodes[&again[1]].pos, child.pos);
    assert_eq!(fragment, unchanged);
}

#[test]
fn paste_preserves_centers_across_large_coordinates_and_unmeasured_axes() {
    let mut graph: Graph = Graph::new();
    let card = graph.add_node(
        node(1, point(-f32::MAX, f32::MAX))
            .with_sizing(NodeSizing::fixed_width(20.0))
            .with_origin((0.0, 1.0)),
    );
    let mut store = GraphStore::new(Graph::new());
    let fragment = GraphStore::new(graph).copy_fragment([card]);
    let unchanged = fragment.clone();
    for (target, expected_pos) in [
        (point(17.0, 23.0), point(7.0, 23.5)),
        (point(f32::MAX, -f32::MAX), point(f32::MAX, -f32::MAX)),
    ] {
        let inserted = store.paste_subgraph_at(&fragment, target).unwrap().nodes;
        assert_eq!(store.graph().nodes[&inserted[0]].pos, expected_pos);
    }
    assert_eq!(fragment, unchanged);
    assert_eq!(store.undo_len(), 2);
}

#[test]
fn invalid_paste_leaves_graph_fragment_and_redo_intact() {
    let mut graph: Graph = Graph::new();
    let first = graph.add_node(node(1, point(0.0, 0.0)));
    let second = graph.add_node(node(2, point(40.0, 0.0)));
    let out = graph.add_port(Port::new(first, "out", PortDirection::Out));
    let input = graph.add_port(Port::new(second, "in", PortDirection::In));
    graph.add_edge(
        Edge::between_ports(first, out, second, input)
            .with_label("distant")
            .with_label_placement(EdgeLabelPlacement::CanvasPoint(point(f32::MAX, 0.0))),
    );
    let mut store = GraphStore::new(graph.clone());
    store.move_nodes([(first, point(10.0, 0.0))]).unwrap();
    assert!(store.undo());
    let baseline = DocumentStamp::of(&store);
    let epoch = store.history_epoch();
    let mut fragment = store.copy_fragment([first, second]);
    for invalid in [point(f32::NAN, 0.0), point(f32::MAX / 2.0, 0.0)] {
        assert_eq!(
            store.paste_subgraph_at(&fragment, invalid),
            Err(StoreError::InvalidGeometry),
        );
    }
    fragment.ports.retain(|port| port.id != input);
    assert_eq!(
        store.paste_subgraph_at(&fragment, CanvasPoint::default()),
        Err(StoreError::MissingPort(input)),
    );
    assert_eq!(
        store.paste_subgraph_at(&GraphFragment::default(), CanvasPoint::default()),
        Ok(PasteReceipt::default()),
    );
    assert_eq!(store.graph(), &graph);
    assert_eq!(DocumentStamp::of(&store), baseline);
    assert_eq!(store.history_epoch(), epoch);
    assert_eq!((store.undo_len(), store.redo_len()), (0, 1));
}

#[test]
fn fragment_builders_preserve_payloads_and_import_into_another_document() {
    let first = Node::new("typed", point(0.0, 0.0), String::from("first"));
    let second = Node::new("typed", point(40.0, 0.0), String::from("second"));
    let out = Port::with_data(first.id, "out", PortDirection::Out, 7_u8);
    let input = Port::with_data(second.id, "in", PortDirection::In, 8_u8);
    let edge = Edge::with_anchors(
        first.id,
        EdgeAnchor::port(out.id),
        second.id,
        EdgeAnchor::port(input.id),
        41_u32,
    );
    let fragment = GraphFragment::new()
        .with_nodes([first, second])
        .with_ports([out, input])
        .with_edges([edge]);
    let baseline = fragment.clone();
    let mut store = GraphStore::new(Graph::new());
    let receipt = store
        .paste_subgraph_at(&fragment, point(5.0, -8.0))
        .unwrap();
    assert!(!receipt.is_empty());
    assert_eq!(receipt.nodes.len(), 2);
    assert_eq!(receipt.ports.len(), 2);
    assert_eq!(store.graph().nodes[&receipt.nodes[0]].data, "first");
    assert_eq!(store.graph().nodes[&receipt.nodes[1]].data, "second");
    assert_eq!(store.graph().ports[&receipt.ports[0]].data, 7);
    assert_eq!(store.graph().ports[&receipt.ports[1]].data, 8);
    assert_eq!(store.graph().edges[&receipt.edges[0]].data, 41);
    assert_eq!(fragment, baseline);
    store.graph().validate().unwrap();

    let clipboard = GraphClipboard::from(fragment.clone());
    assert_eq!(clipboard.paste_count, 0);
    assert_eq!(GraphFragment::from(clipboard), fragment);
    let before = store.graph().clone();
    let revisions = store.revisions();
    let epoch = store.history_epoch();
    store.set_policy(GraphPolicy::read_only());
    assert_eq!(
        store.paste_subgraph_at(&fragment, point(0.0, 0.0)),
        Err(StoreError::ReadOnly),
    );
    assert_eq!(store.graph(), &before);
    assert_eq!(store.revisions(), revisions);
    assert_eq!(store.history_epoch(), epoch);
}

#[test]
fn centered_paste_resolves_ranges_and_rejects_malformed_fragments_atomically() {
    let card = node(1, point(40.0, 50.0))
        .with_sizing(NodeSizing {
            fallback: None,
            width: AxisSize::range(Some(10.0), None),
            height: AxisSize::range(None, Some(0.5)),
        })
        .with_origin((0.25, 0.75))
        .with_container(NodeId::from_u64(99))
        .with_branch_parent(NodeId::from_u64(99), 1);
    let fragment: GraphFragment = GraphFragment::new().with_nodes([card]);
    let mut store = GraphStore::new(Graph::new());
    let receipt = store
        .paste_subgraph_at(&fragment, point(100.0, 200.0))
        .unwrap();
    let inserted = &store.graph().nodes[&receipt.nodes[0]];
    assert_eq!(inserted.pos, point(97.5, 200.125));
    assert_eq!(inserted.container, None);
    assert_eq!(inserted.branch_parent, None);
    assert!(receipt.ports.is_empty());
    assert!(receipt.edges.is_empty());
    let before = store.graph().clone();
    let epoch = store.history_epoch();
    let stamp = DocumentStamp::of(&store);
    let mut duplicate = fragment.clone();
    duplicate.nodes.extend(fragment.nodes.clone());
    let missing_node = NodeId::from_u64(88);
    let malformed_empty =
        GraphFragment::new().with_ports([Port::new(missing_node, "dangling", PortDirection::In)]);
    for malformed in [duplicate, malformed_empty] {
        let baseline = malformed.clone();
        assert!(
            store
                .paste_subgraph_at(&malformed, point(0.0, 0.0))
                .is_err()
        );
        assert_eq!(malformed, baseline);
        assert_eq!(store.graph(), &before);
        assert_eq!(DocumentStamp::of(&store), stamp);
        assert_eq!(store.history_epoch(), epoch);
    }
}

#[test]
fn centered_paste_supports_trait_objects_delegation_and_legacy_fallback() {
    struct LegacyHost {
        graph: Graph,
        seen_offset: Option<CanvasPoint>,
    }
    delegate_graph_source!(impl for LegacyHost => |host| &host.graph;);
    impl GraphCommandTarget for LegacyHost {
        fn apply_change_batch(&mut self, _: &ChangeBatch) -> ApplyOutcome {
            ApplyOutcome::Noop
        }

        fn paste_clipboard(&mut self, step: CanvasPoint) -> PasteOutcome {
            self.seen_offset = Some(step);
            PasteOutcome::Unhandled
        }
    }

    struct Wrapped(GraphStore);
    delegate_graph_source!(impl for Wrapped => |host| &host.0;);
    delegate_graph_command_target!(impl for Wrapped => |host| &mut host.0;);
    let center = point(400.0, 500.0);
    let mut host = LegacyHost {
        graph: Graph::new(),
        seen_offset: None,
    };
    let target: &mut dyn GraphCommandTarget = &mut host;
    assert_eq!(target.paste_clipboard_at(center), PasteOutcome::Unhandled);
    assert_eq!(host.seen_offset, Some(DEFAULT_PASTE_OFFSET));

    let mut graph: Graph = Graph::new();
    let card =
        graph.add_node(node(1, point(20.0, 50.0)).with_sizing(NodeSizing::fixed(10.0, 30.0)));
    let mut host = Wrapped(GraphStore::new(graph));
    let target: &mut dyn GraphCommandTarget = &mut host;
    assert_eq!(target.paste_clipboard_at(center), PasteOutcome::Empty);
    assert!(target.copy_selection(&[card]));
    assert!(matches!(
        target.paste_clipboard_at(point(0.0, f32::INFINITY)),
        PasteOutcome::Rejected(CommitError::InvalidGeometry),
    ));
    let PasteOutcome::Inserted { nodes, edges } = target.paste_clipboard_at(center) else {
        panic!("expected centered graph clipboard paste");
    };
    assert!(edges.is_empty());
    assert_eq!(target.node(nodes[0]).unwrap().pos, point(395.0, 485.0));
    let PasteOutcome::Inserted { nodes, .. } = target.paste_clipboard(DEFAULT_PASTE_OFFSET) else {
        panic!("expected stepped graph clipboard paste");
    };
    assert_eq!(target.node(nodes[0]).unwrap().pos, point(68.0, 98.0));
    let mut read_only = ReadOnly::new(host);
    assert_eq!(
        read_only.paste_clipboard_at(center),
        PasteOutcome::Rejected(CommitError::ReadOnly)
    );
}

struct WireFixture {
    graph: Graph<(), u32>,
    source: NodeId,
    middle: NodeId,
    target: NodeId,
    source_port: PortId,
    input: PortId,
    output: PortId,
    target_port: PortId,
    edge: EdgeId,
}

fn wire_fixture() -> WireFixture {
    let mut graph = Graph::new();
    let source = graph.add_node(node(1, point(0.0, 0.0)));
    let middle = graph.add_node(node(2, point(50.0, 70.0)));
    let target = graph.add_node(node(3, point(100.0, 0.0)));
    let source_port = graph
        .add_port(Port::new(source, "out", PortDirection::Out).with_capacity(PortCapacity::Single));
    let target_port = graph.add_port(Port::new(target, "in", PortDirection::In));
    let input =
        graph.add_port(Port::new(middle, "in", PortDirection::In).with_id(PortId::from_u64(10)));
    let output =
        graph.add_port(Port::new(middle, "out", PortDirection::Out).with_id(PortId::from_u64(20)));
    let edge = graph.add_edge(
        Edge::with_anchors(
            source,
            EdgeAnchor::port(source_port),
            target,
            EdgeAnchor::port(target_port),
            41,
        )
        .with_kind(EdgeKind::Reference)
        .with_route(EdgeRoute::smooth_step().with_center(Some(point(50.0, 0.0))))
        .with_waypoints(vec![point(25.0, 0.0), point(75.0, 0.0)])
        .with_label("signal")
        .with_label_progress(0.25)
        .with_extra_label(EdgeLabel::new("annotation"))
        .with_source_marker(EdgeMarkerKind::CircleOpen)
        .with_target_marker(EdgeMarkerKind::Diamond),
    );
    WireFixture {
        graph,
        source,
        middle,
        target,
        source_port,
        input,
        output,
        target_port,
        edge,
    }
}

fn splice_request(store: &GraphStore<(), u32>, edge: EdgeId, node: NodeId) -> DropRequest {
    let destination = point(50.0, 0.0);
    let stamp = DocumentStamp::of(store);
    let batch = ChangeBatch::new(vec![GraphChange::MoveNodes(vec![(node, destination)])])
        .with_source_id(stamp.key.source_id())
        .with_expected_instance_id(stamp.key.instance_id().unwrap())
        .with_expected_topology_rev(stamp.revisions.topology)
        .with_expected_geometry_rev(stamp.revisions.geometry);
    DropRequest::new(
        DropPreview::for_edge(
            DropIntent::SpliceEdge {
                edge,
                canvas_pos: destination,
            },
            edge,
        ),
        vec![node],
        vec![node],
        point(0.0, -70.0),
        point(0.0, -70.0),
        None,
        batch,
    )
}

#[test]
fn splice_resolution_checks_each_leg_and_chooses_deterministically() {
    struct ReversePorts(GraphStore<(), u32>);
    delegate_graph_source!(
        impl for ReversePorts => |host| &host.0;
        overrides {
            fn for_each_node_port(&self, node: NodeId, visit: &mut dyn FnMut(PortFacts<'_>)) {
                let mut ports = Vec::new();
                self.0.for_each_node_port(node, &mut |port| ports.push(port.id));
                for id in ports.into_iter().rev() {
                    if let Some(port) = self.0.port(id) {
                        visit(port);
                    }
                }
            }
        }
    );
    let WireFixture {
        mut graph,
        middle,
        edge,
        source_port,
        target_port,
        input,
        output,
        ..
    } = wire_fixture();
    let other = graph.add_node(node(4, point(50.0, -70.0)));
    let other_out = graph.add_port(Port::new(other, "out", PortDirection::Out));
    let other_in = graph.add_port(Port::new(other, "in", PortDirection::In));
    let busy_in = graph
        .add_port(Port::new(middle, "busy in", PortDirection::In).with_id(PortId::from_u64(9)));
    let busy_out = graph.add_port(
        Port::new(middle, "busy out", PortDirection::Out)
            .with_id(PortId::from_u64(19))
            .with_capacity(PortCapacity::Single),
    );
    graph.add_edge(Edge::between_ports(other, other_out, middle, busy_in));
    graph.add_edge(Edge::between_ports(middle, busy_out, other, other_in));
    let another_in = graph.add_port(
        Port::new(middle, "alternate in", PortDirection::In).with_id(PortId::from_u64(11)),
    );
    let another_out = graph.add_port(
        Port::new(middle, "alternate out", PortDirection::Out).with_id(PortId::from_u64(21)),
    );
    let store = GraphStore::new(graph);
    assert_eq!(
        resolve_splice_ports(&store, edge, middle, |_, _| true),
        Some((input, output))
    );
    let compatible =
        |out, to| (out, to) == (source_port, another_in) || (out, to) == (another_out, target_port);
    assert_eq!(
        resolve_splice_ports(&store, edge, middle, compatible),
        Some((another_in, another_out))
    );
    assert_eq!(
        resolve_splice_ports(&store, edge, middle, |out, _| out == source_port),
        None
    );
    let changes = build_splice_changes(&store, edge, middle, compatible).unwrap();
    assert_eq!(
        changes,
        vec![GraphChange::SpliceNodeOntoEdge {
            edge,
            node: middle,
            in_anchor: EdgeAnchor::port(another_in),
            out_anchor: EdgeAnchor::port(another_out),
            allow_replace_existing: false,
        }]
    );
    let reverse = ReversePorts(store);
    let source: &dyn GraphSource = &reverse;
    assert_eq!(
        resolve_splice_ports(source, edge, middle, |_, _| true),
        Some((input, output))
    );
    assert_eq!(
        resolve_splice_ports(source, edge, middle, compatible),
        Some((another_in, another_out))
    );
}

#[test]
fn splice_resolution_allows_occupied_multi_ports_but_never_replaces_single_ports() {
    let WireFixture {
        mut graph,
        source,
        middle,
        target,
        source_port,
        input,
        output,
        target_port,
        edge,
    } = wire_fixture();
    let other = graph.add_node(node(4, point(70.0, 30.0)));
    let other_out = graph.add_port(Port::new(other, "out", PortDirection::Out));
    let other_in = graph
        .add_port(Port::new(other, "in", PortDirection::In).with_capacity(PortCapacity::Multi));
    graph.ports.get_mut(&input).unwrap().capacity = PortCapacity::Multi;
    graph.add_edge(Edge::between_ports(other, other_out, middle, input));
    graph.add_edge(Edge::between_ports(middle, output, other, other_in));
    assert_eq!(
        resolve_splice_ports(&graph, edge, middle, |_, _| true),
        Some((input, output))
    );
    graph.add_edge(Edge::between_ports(other, other_out, target, target_port));
    assert_eq!(
        resolve_splice_ports(&graph, edge, middle, |_, _| true),
        None
    );
    graph.ports.get_mut(&target_port).unwrap().capacity = PortCapacity::Multi;
    graph.add_edge(Edge::between_ports(source, source_port, other, other_in));
    assert_eq!(
        resolve_splice_ports(&graph, edge, middle, |_, _| true),
        None
    );
    graph.ports.get_mut(&source_port).unwrap().capacity = PortCapacity::Multi;
    let baseline = graph.clone();
    assert_eq!(
        resolve_splice_ports(&graph, edge, middle, |_, _| true),
        Some((input, output))
    );
    assert_eq!(graph, baseline);
    let read_only = ReadOnly::new(GraphStore::new(graph));
    assert_eq!(
        resolve_splice_ports(&read_only, edge, middle, |_, _| true),
        None
    );
}

#[test]
fn splice_resolution_rejects_missing_ids_wrong_port_owners_and_directions() {
    let WireFixture {
        graph,
        source,
        middle,
        target,
        target_port,
        input,
        edge,
        ..
    } = wire_fixture();
    for node in [source, target, NodeId::from_u64(99)] {
        assert_eq!(resolve_splice_ports(&graph, edge, node, |_, _| true), None);
    }
    assert_eq!(
        resolve_splice_ports(&graph, EdgeId::from_u64(99), middle, |_, _| true),
        None
    );
    for missing in [source, target] {
        let mut invalid = graph.clone();
        invalid.nodes.remove(&missing);
        assert_eq!(
            resolve_splice_ports(&invalid, edge, middle, |_, _| true),
            None
        );
    }
    let mut invalid = graph.clone();
    invalid.ports.remove(&target_port);
    assert_eq!(
        resolve_splice_ports(&invalid, edge, middle, |_, _| true),
        None
    );
    let mut invalid = graph.clone();
    invalid.ports.get_mut(&target_port).unwrap().node = middle;
    assert_eq!(
        resolve_splice_ports(&invalid, edge, middle, |_, _| true),
        None
    );
    let mut invalid = graph.clone();
    invalid.ports.get_mut(&target_port).unwrap().direction = PortDirection::Out;
    assert_eq!(
        resolve_splice_ports(&invalid, edge, middle, |_, _| true),
        None
    );
    let mut invalid = graph.clone();
    invalid.ports.remove(&input);
    assert_eq!(
        resolve_splice_ports(&invalid, edge, middle, |_, _| true),
        None
    );
    let mut invalid = graph;
    invalid.edges.get_mut(&edge).unwrap().target_anchor = EdgeAnchor::default();
    assert_eq!(
        resolve_splice_ports(&invalid, edge, middle, |_, _| true),
        None
    );
}

#[test]
fn splice_drop_preserves_metadata_and_commits_move_and_split_in_one_undo_step() {
    let WireFixture {
        graph,
        source,
        middle,
        target,
        source_port,
        input,
        output,
        target_port,
        edge,
    } = wire_fixture();
    let mut store = GraphStore::new(graph.clone());
    let request = splice_request(&store, edge, middle);
    let DropCommitOutcome::Committed {
        receipt,
        semantic_completed: true,
    } = commit_splice_drop(&mut store, request, |store, out, input| {
        store.graph().ports[&out].direction == PortDirection::Out
            && store.graph().ports[&input].direction == PortDirection::In
    })
    else {
        panic!("expected a completed splice");
    };
    let pasted = store.graph().clone();
    let original = &graph.edges[&edge];
    assert_eq!(receipt.delta.removed_edges, [edge]);
    assert_eq!(receipt.delta.dirty_nodes, [middle]);
    assert_eq!(receipt.delta.added_edges.len(), 2);
    assert_eq!(pasted.nodes[&middle].pos, point(50.0, 0.0));
    assert!(!pasted.edges.contains_key(&edge));
    let first = pasted
        .edges
        .values()
        .find(|edge| edge.source == source)
        .unwrap();
    let second = pasted
        .edges
        .values()
        .find(|edge| edge.source == middle)
        .unwrap();
    assert_ne!(first.id, second.id);
    assert_eq!((first.target, second.target), (middle, target));
    assert_eq!(first.source_anchor, EdgeAnchor::port(source_port));
    assert_eq!(first.target_anchor, EdgeAnchor::port(input));
    assert_eq!(second.source_anchor, EdgeAnchor::port(output));
    assert_eq!(second.target_anchor, EdgeAnchor::port(target_port));
    for half in [first, second] {
        assert!(receipt.delta.added_edges.contains(&half.id));
        assert_eq!(half.data, original.data);
        assert_eq!(half.kind, original.kind);
        assert_eq!(half.route, original.route.with_center(None));
        assert_eq!(half.source_marker, original.source_marker);
        assert_eq!(half.target_marker, original.target_marker);
    }
    assert_eq!(first.waypoints, [point(25.0, 0.0)]);
    assert_eq!(second.waypoints, [point(75.0, 0.0)]);
    assert_eq!(first.label, original.label);
    assert_eq!(first.label_placement, original.label_placement);
    assert_eq!(first.extra_labels, original.extra_labels);
    assert_eq!(second.label, None);
    assert_eq!(second.label_placement, EdgeLabelPlacement::Auto);
    assert!(second.extra_labels.is_empty());
    assert_eq!(store.undo_len(), 1);
    assert!(store.undo());
    assert_eq!(store.graph(), &graph);
    assert!(store.redo());
    assert_eq!(store.graph(), &pasted);
}

#[test]
fn splice_drop_rolls_back_the_drag_when_the_second_half_is_rejected() {
    let WireFixture {
        graph,
        source,
        middle,
        target,
        edge,
        ..
    } = wire_fixture();
    let mut store =
        GraphStore::new(graph.clone()).with_connection_validator(move |graph, from, to, _| {
            if from.node == middle && to.node == target {
                assert!(
                    graph
                        .edges
                        .values()
                        .any(|edge| edge.source == source && edge.target == middle)
                );
                assert!(!graph.edges.contains_key(&edge));
                assert_eq!(graph.nodes[&middle].pos, point(50.0, 0.0));
                return Err("second half rejected".into());
            }
            Ok(())
        });
    let request = splice_request(&store, edge, middle);
    assert_eq!(
        commit_splice_drop(&mut store, request, |_, _, _| true),
        DropCommitOutcome::Rejected(CommitError::ConnectionRejected(
            jellyflow::ConnectionRejection::Custom("second half rejected".into())
        )),
    );
    assert_eq!(store.graph(), &graph);
    assert_eq!(store.revisions(), GraphRevisions::default());
    assert_eq!(
        (store.undo_len(), store.redo_len(), store.history_epoch()),
        (0, 0, 0)
    );
}

#[test]
fn splice_drop_preserves_stale_guards_and_falls_through_only_for_other_drops() {
    let WireFixture {
        graph,
        middle,
        edge,
        ..
    } = wire_fixture();
    let mut store = GraphStore::new(graph.clone());
    let request = splice_request(&store, edge, middle);
    let mut other = GraphStore::new(graph);
    assert_eq!(
        commit_splice_drop(&mut other, request.clone(), |_, _, _| panic!(
            "stale instance"
        )),
        DropCommitOutcome::Rejected(CommitError::StaleInstance),
    );
    let mut switched_graph = other.graph().clone();
    switched_graph.id = GraphId::from_u64(99);
    let mut switched = GraphStore::new(switched_graph);
    assert!(matches!(
        commit_splice_drop(&mut switched, request.clone(), |_, _, _| panic!(
            "stale document"
        )),
        DropCommitOutcome::Rejected(CommitError::StaleDocument { .. }),
    ));
    store.move_nodes([(middle, point(50.0, 75.0))]).unwrap();
    assert!(matches!(
        commit_splice_drop(&mut store, request, |_, _, _| panic!("stale geometry")),
        DropCommitOutcome::Rejected(CommitError::StaleRevision { .. }),
    ));
    let before = store.graph().clone();
    let mut external = splice_request(&store, edge, middle);
    external.external_payload_id = Some("palette entry".into());
    assert_eq!(
        commit_splice_drop(&mut store, external, |_, _, _| true),
        DropCommitOutcome::Unhandled
    );
    let mut other_intent = splice_request(&store, edge, middle);
    other_intent.preview = DropPreview::canvas(point(50.0, 0.0));
    assert_eq!(
        commit_splice_drop(&mut store, other_intent, |_, _, _| true),
        DropCommitOutcome::Unhandled
    );
    let mut multi = splice_request(&store, edge, middle);
    multi.drag_roots.push(NodeId::from_u64(99));
    let missing = splice_request(&store, EdgeId::from_u64(99), middle);
    let no_ports = splice_request(&store, edge, middle);
    assert!(matches!(
        commit_splice_drop(&mut store, multi, |_, _, _| false),
        DropCommitOutcome::Rejected(CommitError::Validation(_)),
    ));
    assert_eq!(
        commit_splice_drop(&mut store, missing, |_, _, _| false),
        DropCommitOutcome::Rejected(CommitError::MissingEdge(EdgeId::from_u64(99))),
    );
    assert_eq!(
        commit_splice_drop(&mut store, no_ports, |_, _, _| false),
        DropCommitOutcome::Rejected(CommitError::NoSplicePorts),
    );
    assert_eq!(store.graph(), &before);
    assert_eq!(store.undo_len(), 1);
    assert_eq!(store.history_epoch(), 1);
}

#[test]
fn splice_drop_does_not_claim_completion_for_a_partial_host_commit() {
    struct PartialHost {
        store: GraphStore<(), u32>,
        remove_only: bool,
    }
    delegate_graph_source!(impl for PartialHost => |host| &host.store;);
    impl GraphCommandTarget for PartialHost {
        fn apply_change_batch(&mut self, batch: &ChangeBatch) -> ApplyOutcome {
            if self.remove_only {
                let edge = batch
                    .changes
                    .iter()
                    .find_map(|change| match change {
                        GraphChange::SpliceNodeOntoEdge { edge, .. } => Some(*edge),
                        _ => None,
                    })
                    .unwrap();
                self.store
                    .apply_change_batch(&ChangeBatch::new(vec![GraphChange::Disconnect(edge)]))
            } else {
                ApplyOutcome::Applied(
                    ChangeReceipt::new(
                        self.source_id(),
                        self.store.revisions(),
                        GraphDelta::default(),
                    )
                    .with_full_resync(true),
                )
            }
        }
    }
    for remove_only in [false, true] {
        let WireFixture {
            graph,
            middle,
            edge,
            ..
        } = wire_fixture();
        let mut host = PartialHost {
            store: GraphStore::new(graph),
            remove_only,
        };
        let request = splice_request(&host.store, edge, middle);
        let target: &mut dyn GraphCommandTarget = &mut host;
        assert!(matches!(
            commit_splice_drop(target, request, |_, _, _| true),
            DropCommitOutcome::Committed {
                semantic_completed: false,
                ..
            },
        ));
        assert_eq!(host.store.edge(edge).is_none(), remove_only);
    }
}
