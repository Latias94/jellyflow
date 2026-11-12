use super::*;

#[test]
fn existing_connection_normalization_retains_binding_and_target_without_dispatch() {
    let source_node = NodeId::from_u128(1);
    let source_port = PortId::from_u128(1);
    let target_node = NodeId::from_u128(2);
    let target_port = PortId::from_u128(2);
    let edge = EdgeId::from_u128(3);
    let runtime = GraphRuntime::builder(Default::default())
        .build(connection_graph(
            source_node,
            source_port,
            target_node,
            target_port,
            None,
        ))
        .unwrap();
    let snapshot = runtime.snapshot().unwrap();
    let target = snapshot.port_instance_key(target_port).unwrap();
    let binding = ConnectionGestureBinding::connect(
        snapshot.port_instance_key(source_port).unwrap(),
        EdgeEndpoint::From,
        edge,
        NodeGraphConnectionMode::Strict,
    );
    let mutation = FreshGraphMutation::connection(
        binding.clone(),
        ConnectionCommitTarget::existing(target),
        snapshot.version(),
    );

    let intent = mutation.resolve(&snapshot, None).unwrap().unwrap();
    assert!(matches!(
        &intent,
        GraphMutationIntent::Connection {
            binding: actual_binding,
            target: GraphConnectionTarget::Existing(actual_target),
        } if actual_binding == &binding && *actual_target == target
    ));
    assert_eq!(runtime.snapshot().unwrap().version(), snapshot.version());
    assert!(runtime.snapshot().unwrap().graph().edge(&edge).is_none());

    let command = intent.into_command(snapshot.version());
    assert_eq!(command.expected_version(), snapshot.version());
    assert_eq!(command.label(), None);
    runtime.execute(command).into_result().unwrap();
    let applied = runtime.snapshot().unwrap();
    let connection = applied.graph().edge(&edge).unwrap();
    assert_eq!(connection.from, source_port);
    assert_eq!(connection.to, target_port);
}

#[test]
fn create_from_wire_normalization_retains_creation_records_and_installation_checks() {
    let source_node = NodeId::from_u128(1);
    let source_port = PortId::from_u128(1);
    let target_node = NodeId::from_u128(2);
    let target_port = PortId::from_u128(2);
    let edge = EdgeId::from_u128(3);
    let mut source = test_node(CanvasPoint::default());
    source.ports = vec![source_port];
    let runtime = GraphRuntime::builder(Default::default())
        .build(
            GraphBuilder::new(GraphId::from_u128(1))
                .with_node(source_node, source)
                .with_port(
                    source_port,
                    test_port(source_node, "out", PortDirection::Out),
                )
                .build()
                .unwrap(),
        )
        .unwrap();
    let snapshot = runtime.snapshot().unwrap();
    let position = CanvasPoint { x: 200.0, y: 25.0 };
    let (node, mut model, ports) =
        test_creation(target_node, target_port, position, "in", PortDirection::In).into_parts();
    model.data = serde_json::json!({ "recipe": "choice", "label": "Continue" });
    let creation = NodeCreation::from_parts_for_test(node, model, ports);
    let target =
        ConnectionCommitTarget::from_node_creation(&snapshot, target_port, creation).unwrap();
    let mutation = FreshGraphMutation::connection(
        ConnectionGestureBinding::connect(
            snapshot.port_instance_key(source_port).unwrap(),
            EdgeEndpoint::From,
            edge,
            NodeGraphConnectionMode::Strict,
        ),
        target.clone(),
        snapshot.version(),
    );

    let intent = mutation.resolve(&snapshot, None).unwrap().unwrap();
    let GraphMutationIntent::Connection {
        target:
            GraphConnectionTarget::CreateFromWire {
                target: actual_target,
                creation,
            },
        ..
    } = &intent
    else {
        panic!("create-from-wire must retain its semantic creation");
    };
    assert_eq!(*actual_target, target_port);
    assert_eq!(creation.node_id(), target_node);
    assert_eq!(creation.node().kind, NodeKindKey::new("test.node"));
    assert_eq!(creation.node().pos, position);
    assert_eq!(
        creation.node().data,
        serde_json::json!({ "recipe": "choice", "label": "Continue" })
    );
    assert_eq!(creation.node().ports, vec![target_port]);
    assert_eq!(creation.ports().len(), 1);
    assert_eq!(creation.ports()[0].0, target_port);
    assert_eq!(creation.ports()[0].1.node, target_node);
    assert_eq!(creation.ports()[0].1.key, PortKey::new("in"));
    assert_eq!(creation.ports()[0].1.dir, PortDirection::In);
    assert!(target.is_current(&snapshot));
    assert_eq!(
        target.installed_target(&snapshot, snapshot.revision()),
        None
    );
    assert_eq!(runtime.snapshot().unwrap().version(), snapshot.version());

    runtime
        .execute(intent.into_command(snapshot.version()))
        .into_result()
        .unwrap();
    let applied = runtime.snapshot().unwrap();
    assert_eq!(
        target.installed_target(&applied, applied.revision()),
        Some(applied.port_instance_key(target_port).unwrap())
    );
    assert!(!target.is_current(&applied));
    runtime
        .execute(GraphCommand::undo(applied.version()))
        .into_result()
        .unwrap();
    let undone = runtime.snapshot().unwrap();
    assert!(undone.graph().node(&target_node).is_none());
    assert!(undone.graph().edge(&edge).is_none());
    runtime
        .execute(GraphCommand::redo(undone.version()))
        .into_result()
        .unwrap();
    let restored = runtime.snapshot().unwrap();
    assert_eq!(target.installed_target(&restored, applied.revision()), None);
    assert_eq!(
        target.installed_target(&restored, restored.revision()),
        Some(restored.port_instance_key(target_port).unwrap())
    );
}

#[test]
fn move_normalization_uses_fresh_positions_and_one_shared_extent_limited_delta() {
    let first = NodeId::from_u128(1);
    let second = NodeId::from_u128(2);
    let mut bounded = test_node(CanvasPoint { x: 50.0, y: 20.0 });
    bounded.extent = Some(NodeExtent::Rect {
        rect: CanvasRect {
            origin: CanvasPoint::default(),
            size: CanvasSize {
                width: 250.0,
                height: 200.0,
            },
        },
    });
    let runtime = GraphRuntime::builder(Default::default())
        .build(
            GraphBuilder::new(GraphId::from_u128(1))
                .with_node(first, bounded)
                .with_node(second, test_node(CanvasPoint { x: 10.0, y: 40.0 }))
                .build()
                .unwrap(),
        )
        .unwrap();
    let admitted = runtime.snapshot().unwrap();
    let mutation = FreshGraphMutation::move_nodes(
        RelativeNodeMoveIntent::new(
            [lifetime(&admitted, first), lifetime(&admitted, second)],
            CanvasPoint { x: 100.0, y: 10.0 },
        )
        .unwrap(),
    );
    runtime
        .execute(GraphCommand::set_node_position(
            admitted.version(),
            first,
            CanvasPoint { x: 70.0, y: 20.0 },
        ))
        .into_result()
        .unwrap();
    let fresh = runtime.snapshot().unwrap();

    let intent = mutation.resolve(&fresh, None).unwrap().unwrap();
    let GraphMutationIntent::MoveNodes(edits) = &intent else {
        panic!("movement must retain its resolved geometry");
    };
    assert_eq!(
        edits,
        &vec![
            NodeGeometryEdit::new(first).with_position(CanvasPoint { x: 90.0, y: 30.0 }),
            NodeGeometryEdit::new(second).with_position(CanvasPoint { x: 30.0, y: 50.0 }),
        ]
    );
    assert!(edits.iter().all(|edit| edit.size().is_none()));
    assert_eq!(runtime.snapshot().unwrap().version(), fresh.version());
    let command = intent.into_command(fresh.version());
    assert_eq!(command.label(), Some("Move nodes"));
    runtime.execute(command).into_result().unwrap();
    let applied = runtime.snapshot().unwrap();
    assert_eq!(
        applied.graph().node(&first).unwrap().pos,
        CanvasPoint { x: 90.0, y: 30.0 }
    );
    assert_eq!(
        applied.graph().node(&second).unwrap().pos,
        CanvasPoint { x: 30.0, y: 50.0 }
    );
}

#[test]
fn edge_deletion_normalization_retains_exact_instance_and_retired_noop() {
    let edge = EdgeId::from_u128(3);
    let runtime = GraphRuntime::builder(Default::default())
        .build(connection_graph(
            NodeId::from_u128(1),
            PortId::from_u128(1),
            NodeId::from_u128(2),
            PortId::from_u128(2),
            Some(edge),
        ))
        .unwrap();
    let snapshot = runtime.snapshot().unwrap();
    let instance = snapshot.edge_instance_key(edge).unwrap();
    let mutation = FreshGraphMutation::delete_edge(EdgeDeletionIntent {
        instance,
        validated_version: snapshot.version(),
    });

    let intent = mutation.resolve(&snapshot, None).unwrap().unwrap();
    assert!(matches!(
        &intent,
        GraphMutationIntent::DeleteEdge(actual) if *actual == instance
    ));
    assert_eq!(runtime.snapshot().unwrap().version(), snapshot.version());
    let command = intent.into_command(snapshot.version());
    assert_eq!(command.label(), Some("Delete edge"));
    runtime.execute(command).into_result().unwrap();
    let retired = runtime.snapshot().unwrap();
    assert!(mutation.resolve(&retired, None).unwrap().is_none());
}

#[test]
fn selection_normalization_preserves_filtered_lifetimes_and_atomic_mixed_deletion() {
    let source_node = NodeId::from_u128(1);
    let target_node = NodeId::from_u128(2);
    let isolated = NodeId::from_u128(3);
    let protected = NodeId::from_u128(4);
    let edge = EdgeId::from_u128(3);
    let runtime = GraphRuntime::builder(Default::default())
        .build(connection_graph(
            source_node,
            PortId::from_u128(1),
            target_node,
            PortId::from_u128(2),
            Some(edge),
        ))
        .unwrap();
    let initial = runtime.snapshot().unwrap();
    let mut protected_node = test_node(CanvasPoint { x: 500.0, y: 200.0 });
    protected_node.deletable = Some(false);
    runtime
        .execute(GraphCommand::topology(
            initial.version(),
            TopologyEdit::new()
                .add_node(isolated, test_node(CanvasPoint { x: 500.0, y: 0.0 }), [])
                .add_node(protected, protected_node, []),
        ))
        .into_result()
        .unwrap();
    let snapshot = runtime.snapshot().unwrap();
    let isolated_lifetime = lifetime(&snapshot, isolated);
    let protected_lifetime = lifetime(&snapshot, protected);
    let instance = snapshot.edge_instance_key(edge).unwrap();
    let mutation = FreshGraphMutation::delete_selection(
        SelectionDeletionIntent::from_selection(
            &snapshot,
            GraphRuntimePolicy::default(),
            &[isolated_lifetime, protected_lifetime, isolated_lifetime],
            &[instance, instance],
        )
        .unwrap(),
    );

    let intent = mutation.resolve(&snapshot, None).unwrap().unwrap();
    let GraphMutationIntent::DeleteSelection { nodes, edges } = &intent else {
        panic!("selection deletion must retain its filtered lifetimes");
    };
    assert_eq!(nodes, &vec![isolated_lifetime]);
    assert_eq!(edges, &vec![instance]);
    let cascading = FreshGraphMutation::delete_selection(
        SelectionDeletionIntent::from_selection(
            &snapshot,
            GraphRuntimePolicy::default(),
            &[lifetime(&snapshot, source_node)],
            &[instance],
        )
        .unwrap(),
    )
    .resolve(&snapshot, None)
    .unwrap()
    .unwrap();
    assert!(matches!(
        cascading,
        GraphMutationIntent::DeleteSelection { nodes, edges }
            if nodes == vec![lifetime(&snapshot, source_node)] && edges.is_empty()
    ));
    assert_eq!(runtime.snapshot().unwrap().version(), snapshot.version());

    let command = intent.into_command(snapshot.version());
    assert_eq!(command.label(), Some("Delete selection"));
    runtime.execute(command).into_result().unwrap();
    let applied = runtime.snapshot().unwrap();
    assert!(applied.graph().node(&isolated).is_none());
    assert!(applied.graph().edge(&edge).is_none());
    for remaining in [source_node, target_node, protected] {
        assert!(applied.graph().node(&remaining).is_some());
    }
    runtime
        .execute(GraphCommand::undo(applied.version()))
        .into_result()
        .unwrap();
    let undone = runtime.snapshot().unwrap();
    assert!(undone.graph().node(&isolated).is_some());
    assert!(undone.graph().edge(&edge).is_some());
}
