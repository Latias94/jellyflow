use jellyflow_core::{
    CanvasPoint, CanvasRect, CanvasSize, Edge, EdgeId, EdgeKind, Graph, GraphBuilder, GraphId,
    Node, NodeId, NodeKindKey, NodeOrigin, Port, PortCapacity, PortDirection, PortId, PortKey,
    PortKind,
};
use jellyflow_layout::{
    LayoutContext, LayoutDirection, LayoutPresetBuilder, builtin_layout_engine_registry,
};
use jellyflow_runtime::commands::{GraphCommand, NodeGeometryEdit};
use jellyflow_runtime::geometry::{HandlePosition, ViewPoint, ViewRect, ViewSize};
use jellyflow_runtime::graph::GraphRuntime;
use jellyflow_runtime::io::GraphFile;
use jellyflow_runtime::schema::NodeCatalog;
use jellyflow_runtime::view::{
    FrameRequest, LayoutNodeStatus, RendererStamp, ViewSession, ViewSessionOptions,
};

#[test]
fn two_views_arrange_shared_positions_without_persisting_intrinsic_sizes() {
    let (graph, nodes) = graph_fixture();
    let authored = graph_value(&graph);
    let catalog = NodeCatalog::new();
    let runtime = GraphRuntime::builder(catalog.clone())
        .build(graph)
        .expect("valid standalone graph");
    let first = runtime
        .attach_view(ViewSessionOptions::default())
        .expect("first View");
    let second = runtime
        .attach_view(ViewSessionOptions::default())
        .expect("second View");
    let first_sizes = [size(220.0, 260.0), size(220.0, 140.0)];
    let second_sizes = [size(220.0, 380.0), size(220.0, 180.0)];
    let original = runtime.snapshot().expect("original source");
    let original_history = runtime.history_state().expect("original history");

    publish_sizes(&first, nodes, first_sizes);
    publish_sizes(&second, nodes, second_sizes);
    assert_sizes(&first, nodes, first_sizes);
    assert_sizes(&second, nodes, second_sizes);
    assert!(
        original.ptr_eq(
            &runtime
                .snapshot()
                .expect("measurement leaves source untouched")
        )
    );
    assert_eq!(runtime.history_state().unwrap(), original_history);
    assert_eq!(graph_value(original.graph()), authored);

    let request = LayoutPresetBuilder::tree()
        .with_direction(LayoutDirection::TopToBottom)
        .build();
    let registry = builtin_layout_engine_registry();
    let first_plan = registry
        .layout(original.graph(), &request, &context_for(&first, nodes))
        .expect("registered layout uses first View sizes");
    let second_plan = registry
        .layout(original.graph(), &request, &context_for(&second, nodes))
        .expect("registered layout uses second View sizes");
    for (node, expected) in nodes.into_iter().zip(first_sizes) {
        assert_eq!(first_plan.node_position(node).unwrap().size, expected);
    }
    for (node, expected) in nodes.into_iter().zip(second_sizes) {
        assert_eq!(second_plan.node_position(node).unwrap().size, expected);
    }
    let source = first_plan.node_position(nodes[0]).unwrap();
    let target = first_plan.node_position(nodes[1]).unwrap();
    assert!(
        target.center.y - target.size.height * 0.5 >= source.center.y + source.size.height * 0.5
    );
    assert_eq!(source.pos, source.center);
    assert_eq!(
        target.pos,
        CanvasPoint {
            x: target.center.x - target.size.width * 0.5,
            y: target.center.y + target.size.height * 0.5,
        }
    );
    assert!(
        first_plan.bounds.unwrap().size.height < second_plan.bounds.unwrap().size.height,
        "the initiating View determines layout dimensions"
    );
    assert_eq!(runtime.history_state().unwrap(), original_history);
    assert!(original.ptr_eq(&runtime.snapshot().unwrap()));

    runtime
        .execute(GraphCommand::set_node_geometry(
            original.version(),
            first_plan
                .nodes
                .iter()
                .map(|position| NodeGeometryEdit::new(position.node).with_position(position.pos)),
        ))
        .into_result()
        .expect("one positions-only layout command")
        .applied()
        .expect("layout changes positions");
    let arranged = runtime.snapshot().unwrap();
    for node in nodes {
        assert_eq!(
            arranged.graph().node(&node).unwrap().pos,
            first_plan.node_position(node).unwrap().pos
        );
        assert_eq!(
            arranged.graph().node(&node).unwrap().size,
            Some(size(160.0, 96.0))
        );
    }
    assert_eq!(runtime.history_state().unwrap().undo_len(), 1);
    publish_sizes(&first, nodes, first_sizes);
    publish_sizes(&second, nodes, second_sizes);
    assert_sizes(&first, nodes, first_sizes);
    assert_sizes(&second, nodes, second_sizes);
    let arranged_value = graph_value(arranged.graph());
    assert!(arranged.ptr_eq(&runtime.snapshot().unwrap()));
    assert_eq!(runtime.history_state().unwrap().undo_len(), 1);

    runtime
        .execute(GraphCommand::undo(arranged.version()))
        .into_result()
        .expect("undo authored layout")
        .applied()
        .expect("layout Undo applies");
    assert_eq!(graph_value(runtime.snapshot().unwrap().graph()), authored);
    assert_eq!(runtime.history_state().unwrap().redo_len(), 1);
    let undone = runtime.snapshot().unwrap();
    publish_sizes(&first, nodes, first_sizes);
    publish_sizes(&second, nodes, second_sizes);
    assert!(undone.ptr_eq(&runtime.snapshot().unwrap()));
    assert_eq!(runtime.history_state().unwrap().redo_len(), 1);
    assert_eq!(graph_value(runtime.snapshot().unwrap().graph()), authored);
    runtime
        .execute(GraphCommand::redo(undone.version()))
        .into_result()
        .expect("redo authored layout")
        .applied()
        .expect("layout Redo applies");
    assert_eq!(
        graph_value(runtime.snapshot().unwrap().graph()),
        arranged_value
    );

    let directory = tempfile::tempdir().expect("public workflow files");
    let layout_path = directory.path().join("arranged.json");
    GraphFile::from_graph(runtime.snapshot().unwrap().graph().clone())
        .save_json(&layout_path)
        .expect("save authored positions without View measurements");
    let loaded = GraphFile::load_canonical_json(&layout_path, &catalog)
        .expect("canonical reopen of arranged graph");
    assert_eq!(graph_value(loaded.graph()), arranged_value);
    let reopened = GraphRuntime::from_canonical(loaded).expect("reopened standalone runtime");
    let reopened_first = reopened.attach_view(ViewSessionOptions::default()).unwrap();
    let reopened_second = reopened.attach_view(ViewSessionOptions::default()).unwrap();
    for view in [&reopened_first, &reopened_second] {
        assert!(nodes.into_iter().all(|node| {
            view.geometry_snapshot()
                .unwrap()
                .retained_node(node)
                .is_none()
        }));
    }
    let reopened_source = reopened.snapshot().unwrap();
    publish_sizes(&reopened_first, nodes, first_sizes);
    publish_sizes(&reopened_second, nodes, second_sizes);
    assert_sizes(&reopened_first, nodes, first_sizes);
    assert_sizes(&reopened_second, nodes, second_sizes);
    assert!(reopened_source.ptr_eq(&reopened.snapshot().unwrap()));
    assert_eq!(
        graph_value(reopened.snapshot().unwrap().graph()),
        arranged_value
    );
    assert_eq!(reopened.history_state().unwrap().undo_len(), 0);

    let explicit_size = size(320.0, 222.0);
    reopened
        .execute(GraphCommand::set_node_size(
            reopened_source.version(),
            nodes[0],
            Some(explicit_size),
        ))
        .into_result()
        .expect("explicit authored resize")
        .applied()
        .expect("explicit resize applies");
    let resized = reopened.snapshot().unwrap();
    assert_eq!(
        resized.graph().node(&nodes[0]).unwrap().size,
        Some(explicit_size)
    );
    assert_eq!(
        resized.graph().node(&nodes[1]).unwrap().size,
        Some(size(160.0, 96.0))
    );
    assert_eq!(reopened.history_state().unwrap().undo_len(), 1);
    reopened
        .execute(GraphCommand::undo(resized.version()))
        .into_result()
        .expect("undo explicit resize")
        .applied()
        .expect("resize Undo applies");
    assert_eq!(
        graph_value(reopened.snapshot().unwrap().graph()),
        arranged_value
    );
    reopened
        .execute(GraphCommand::redo(reopened.snapshot().unwrap().version()))
        .into_result()
        .expect("redo explicit resize")
        .applied()
        .expect("resize Redo applies");
    let redone_resize = reopened.snapshot().unwrap();
    publish_sizes(&reopened_first, nodes, [size(320.0, 260.0), first_sizes[1]]);
    publish_sizes(
        &reopened_second,
        nodes,
        [size(320.0, 380.0), second_sizes[1]],
    );
    assert!(redone_resize.ptr_eq(&reopened.snapshot().unwrap()));
    assert_eq!(reopened.history_state().unwrap().undo_len(), 1);
    let resized_value = graph_value(redone_resize.graph());
    let resize_path = directory.path().join("resized.json");
    GraphFile::from_graph(reopened.snapshot().unwrap().graph().clone())
        .save_json(&resize_path)
        .expect("save explicit authored resize");
    let loaded_resize = GraphFile::load_canonical_json(&resize_path, &catalog)
        .expect("canonical reopen preserves explicit resize");
    assert_eq!(graph_value(loaded_resize.graph()), resized_value);
    assert_eq!(
        loaded_resize.graph().node(&nodes[0]).unwrap().size,
        Some(explicit_size)
    );
    assert_eq!(
        loaded_resize.graph().node(&nodes[1]).unwrap().size,
        Some(size(160.0, 96.0))
    );
}

fn context_for(view: &ViewSession, nodes: [NodeId; 2]) -> LayoutContext {
    let geometry = view.geometry_snapshot().expect("accepted View geometry");
    LayoutContext::new().with_node_sizes(nodes.into_iter().map(|node| {
        let published = geometry.retained_node(node).expect("accepted node layout");
        assert!(published.is_fresh());
        (
            node,
            published.canonical_size().expect("accepted canonical size"),
        )
    }))
}

fn assert_sizes(view: &ViewSession, nodes: [NodeId; 2], sizes: [CanvasSize; 2]) {
    let geometry = view.geometry_snapshot().expect("accepted geometry");
    for (node, expected) in nodes.into_iter().zip(sizes) {
        assert_eq!(
            geometry.retained_node(node).unwrap().canonical_size(),
            Some(expected)
        );
    }
}

fn publish_sizes(view: &ViewSession, nodes: [NodeId; 2], sizes: [CanvasSize; 2]) {
    let frame = view
        .frame(FrameRequest::new(
            CanvasRect {
                origin: CanvasPoint {
                    x: -1_000.0,
                    y: -1_000.0,
                },
                size: size(4_000.0, 4_000.0),
            },
            RendererStamp::new("layout.public", 1),
        ))
        .expect("materialized public frame");
    assert_eq!(frame.nodes().len(), nodes.len());
    let collector = frame.collector();
    for (node, canonical_size) in nodes.into_iter().zip(sizes) {
        let record = frame
            .nodes()
            .iter()
            .find(|record| record.id() == node)
            .unwrap();
        let bounds = record
            .node()
            .unwrap()
            .bounds_for_size(canonical_size)
            .unwrap();
        let root = ViewRect::new(
            ViewPoint::new(bounds.origin.x, bounds.origin.y),
            ViewSize::new(bounds.size.width, bounds.size.height),
        );
        let mut layout = record
            .begin_layout(root)
            .with_canonical_size(canonical_size);
        for port in record.ports() {
            let (anchor, outward) = match port.port().unwrap().dir {
                PortDirection::In => (
                    ViewPoint::new(root.origin.x, root.origin.y + root.size.height * 0.5),
                    HandlePosition::Left,
                ),
                PortDirection::Out => (
                    ViewPoint::new(
                        root.origin.x + root.size.width,
                        root.origin.y + root.size.height * 0.5,
                    ),
                    HandlePosition::Right,
                ),
            };
            let marker = ViewRect::new(
                ViewPoint::new(anchor.x - 4.0, anchor.y - 4.0),
                ViewSize::new(8.0, 8.0),
            );
            layout
                .port_rendered(port.layout_target(), marker, marker, anchor, outward)
                .expect("complete real port layout");
        }
        collector.layout(layout.finish().unwrap()).unwrap();
    }
    let receipt = view
        .submit_feedback(collector.finish().unwrap())
        .expect("accept complete canonical layouts");
    assert_eq!(receipt.command_completions().count(), 0);
    assert_eq!(receipt.layout_receipts().count(), nodes.len());
    assert!(receipt.layout_receipts().all(|receipt| matches!(
        receipt.status(),
        Some(LayoutNodeStatus::Published | LayoutNodeStatus::Unchanged)
    )));
}

fn graph_fixture() -> (Graph, [NodeId; 2]) {
    let nodes = [NodeId::from_u128(0x101), NodeId::from_u128(0x102)];
    let ports = [PortId::from_u128(0x201), PortId::from_u128(0x202)];
    let mut graph = GraphBuilder::new(GraphId::from_u128(0x100));
    for (index, (node, port)) in nodes.into_iter().zip(ports).enumerate() {
        graph.insert_node(
            node,
            Node {
                kind: NodeKindKey::new("layout.public"),
                kind_version: 1,
                pos: CanvasPoint {
                    x: 200.0 + index as f32 * 400.0,
                    y: 100.0,
                },
                origin: Some(if index == 0 {
                    NodeOrigin { x: 0.5, y: 0.5 }
                } else {
                    NodeOrigin { x: 0.0, y: 1.0 }
                }),
                selectable: None,
                draggable: None,
                connectable: None,
                deletable: None,
                parent: None,
                extent: None,
                expand_parent: None,
                size: Some(size(160.0, 96.0)),
                hidden: false,
                collapsed: false,
                ports: vec![port],
                data: serde_json::json!({"label": format!("Node {index}")}),
            },
        );
        graph.insert_port(
            port,
            Port {
                node,
                key: PortKey::new(if index == 0 { "out" } else { "in" }),
                dir: if index == 0 {
                    PortDirection::Out
                } else {
                    PortDirection::In
                },
                kind: PortKind::Exec,
                capacity: PortCapacity::Multi,
                connectable: None,
                connectable_start: None,
                connectable_end: None,
                ty: None,
                data: serde_json::Value::Null,
            },
        );
    }
    graph.insert_edge(
        EdgeId::from_u128(0x301),
        Edge::new(EdgeKind::Exec, ports[0], ports[1]),
    );
    (graph.build().expect("valid graph fixture"), nodes)
}

fn graph_value(graph: &Graph) -> serde_json::Value {
    serde_json::to_value(GraphFile::from_graph(graph.clone())).expect("serialize authored graph")
}

fn size(width: f32, height: f32) -> CanvasSize {
    CanvasSize { width, height }
}
