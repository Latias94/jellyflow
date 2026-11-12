use std::sync::Arc;

use jellyflow_core::core::{
    CanvasPoint, CanvasRect, CanvasSize, Graph, GraphBuilder, NodeId, PortDirection,
};
use jellyflow_runtime::commands::GraphCommand;
use jellyflow_runtime::geometry::{HandlePosition, ViewPoint, ViewRect, ViewSize};
use jellyflow_runtime::graph::{ExternalGraphFacts, GraphRuntime};
use jellyflow_runtime::schema::NodeCatalog;
use jellyflow_runtime::view::{
    AdapterEnvironment, AdapterFrame, FeedbackReceipt, FrameBoundsSource, LayoutNodeStatus,
    NodeLayout, NodeLayoutBuilderError, RendererStamp, ViewSession, ViewSessionOptions,
};
use jellyflow_runtime::viewport::ViewportTransform;

use super::{GraphFixture, frame_request};

fn size(width: f32, height: f32) -> CanvasSize {
    CanvasSize { width, height }
}

fn bounds(x: f32, y: f32, width: f32, height: f32) -> CanvasRect {
    CanvasRect {
        origin: CanvasPoint { x, y },
        size: size(width, height),
    }
}

fn layout_for(
    frame: &AdapterFrame,
    node: NodeId,
    canvas_bounds: CanvasRect,
    canonical_size: Option<CanvasSize>,
) -> NodeLayout {
    let record = frame
        .nodes()
        .iter()
        .find(|record| record.id() == node)
        .unwrap();
    let transform = frame.transform();
    let root = ViewRect::new(
        transform
            .screen_point_for_canvas(canvas_bounds.origin)
            .unwrap(),
        ViewSize::new(
            canvas_bounds.size.width * transform.zoom,
            canvas_bounds.size.height * transform.zoom,
        ),
    );
    let mut builder = record.begin_layout(root);
    if let Some(canonical_size) = canonical_size {
        builder = builder.with_canonical_size(canonical_size);
    }
    for port in record.ports() {
        let (anchor_x, outward) = match port.port().unwrap().dir {
            PortDirection::In => (root.origin.x, HandlePosition::Left),
            PortDirection::Out => (root.origin.x + root.size.width, HandlePosition::Right),
        };
        let anchor = ViewPoint::new(anchor_x, root.origin.y + root.size.height * 0.5);
        let port_bounds = ViewRect::new(
            ViewPoint::new(anchor.x - 4.0, anchor.y - 4.0),
            ViewSize::new(8.0, 8.0),
        );
        builder
            .port_rendered(
                port.layout_target(),
                port_bounds,
                port_bounds,
                anchor,
                outward,
            )
            .unwrap();
    }
    builder.finish().unwrap()
}

fn publish_sizes(
    view: &ViewSession,
    fixture: &GraphFixture,
    canonical_sizes: [CanvasSize; 2],
    displayed_sizes: [CanvasSize; 2],
) -> FeedbackReceipt {
    let frame = view.frame(frame_request()).unwrap();
    let collector = frame.collector();
    for ((node, canonical_size), displayed_size) in fixture
        .nodes
        .into_iter()
        .zip(canonical_sizes)
        .zip(displayed_sizes)
    {
        let record = frame
            .nodes()
            .iter()
            .find(|record| record.id() == node)
            .unwrap();
        let node_bounds = record
            .graph_snapshot()
            .graph()
            .node(&node)
            .unwrap()
            .bounds_for_size(displayed_size)
            .unwrap();
        let layout = layout_for(&frame, node, node_bounds, Some(canonical_size));
        assert_eq!(layout.canonical_size(), Some(canonical_size));
        collector.layout(layout).unwrap();
    }
    view.submit_feedback(collector.finish().unwrap()).unwrap()
}

fn facts_for(fixture: &GraphFixture, graph: Graph) -> ExternalGraphFacts {
    ExternalGraphFacts::new(
        Arc::new(graph),
        fixture.node_incarnations(),
        fixture.port_incarnations(),
        fixture.edge_incarnations(),
    )
    .unwrap()
}

#[test]
fn external_views_publish_independent_canonical_sizes_and_real_port_routes() {
    let fixture = GraphFixture::new();
    let document = fixture.document();
    let first = document.attach_view(ViewSessionOptions::default()).unwrap();
    let second = document.attach_view(ViewSessionOptions::default()).unwrap();
    let original = document.snapshot().unwrap();
    for (view, height) in [(&first, 208.0), (&second, 320.0)] {
        let sizes = [size(160.0, height), size(160.0, 96.0)];
        let receipt = publish_sizes(view, &fixture, sizes, sizes);
        assert_eq!(receipt.command_completions().count(), 0);
        assert_eq!(receipt.publication().unwrap().published_nodes().len(), 2);
        let geometry = view.geometry_snapshot().unwrap();
        let source = geometry.node(fixture.nodes[0]).unwrap();
        assert_eq!(source.canonical_size(), Some(sizes[0]));
        assert_eq!(source.bounds().size, sizes[0]);
        let source_anchor = CanvasPoint {
            x: 200.0,
            y: 60.0 + height * 0.5,
        };
        assert_eq!(
            geometry.port(fixture.ports[0]).unwrap().route_anchor(),
            source_anchor
        );
        assert_eq!(
            geometry
                .route(fixture.edge)
                .unwrap()
                .facts()
                .endpoints
                .source
                .point,
            source_anchor
        );
        let next = view.frame(frame_request()).unwrap();
        let source = next
            .nodes()
            .iter()
            .find(|node| node.id() == fixture.nodes[0])
            .unwrap();
        assert_eq!(source.canonical_size(), Some(sizes[0]));
        assert_eq!(source.bounds_source(), FrameBoundsSource::Published);
        assert!(original.ptr_eq(&view.graph_snapshot().unwrap()));
        assert!(original.ptr_eq(&document.snapshot().unwrap()));
    }
    assert_eq!(
        original.graph().node(&fixture.nodes[0]).unwrap().size,
        Some(size(160.0, 96.0))
    );
    assert_ne!(
        first
            .geometry_snapshot()
            .unwrap()
            .node(fixture.nodes[0])
            .unwrap()
            .canonical_size(),
        second
            .geometry_snapshot()
            .unwrap()
            .node(fixture.nodes[0])
            .unwrap()
            .canonical_size()
    );
}

#[test]
fn standalone_measurements_leave_source_revision_and_nonempty_redo_history_unchanged() {
    let fixture = GraphFixture::new();
    let runtime = GraphRuntime::builder(NodeCatalog::new())
        .build(fixture.graph.as_ref().clone())
        .unwrap();
    runtime
        .execute(GraphCommand::set_node_data(
            runtime.snapshot().unwrap().version(),
            fixture.nodes[0],
            serde_json::json!({"label": "authored"}),
        ))
        .into_result()
        .unwrap();
    runtime
        .execute(GraphCommand::undo(runtime.snapshot().unwrap().version()))
        .into_result()
        .unwrap();
    let original = runtime.snapshot().unwrap();
    let history = runtime.history_state().unwrap();
    assert_eq!(history.redo_len(), 1);
    let first = runtime.attach_view(ViewSessionOptions::default()).unwrap();
    let second = runtime.attach_view(ViewSessionOptions::default()).unwrap();
    for (view, height) in [(&first, 240.0), (&second, 380.0)] {
        let sizes = [size(160.0, height), size(160.0, 96.0)];
        publish_sizes(view, &fixture, sizes, sizes);
        assert_eq!(
            view.geometry_snapshot()
                .unwrap()
                .node(fixture.nodes[0])
                .unwrap()
                .canonical_size(),
            Some(sizes[0])
        );
        assert!(original.ptr_eq(&view.graph_snapshot().unwrap()));
        assert!(original.ptr_eq(&runtime.snapshot().unwrap()));
        assert_eq!(runtime.history_state().unwrap(), history);
    }
    runtime
        .execute(GraphCommand::redo(original.version()))
        .into_result()
        .unwrap();
    assert_eq!(
        runtime
            .snapshot()
            .unwrap()
            .graph()
            .node(&fixture.nodes[0])
            .unwrap()
            .data,
        serde_json::json!({"label": "authored"})
    );
    assert_eq!(runtime.history_state().unwrap().undo_len(), 1);
    assert_eq!(runtime.history_state().unwrap().redo_len(), 0);
}

#[test]
fn pinned_detail_canonical_size_survives_zoom_without_using_painted_canvas_size() {
    let fixture = GraphFixture::new();
    let document = fixture.document();
    let view = document.attach_view(ViewSessionOptions::default()).unwrap();
    let original = document.snapshot().unwrap();
    let canonical = [size(180.0, 172.0), size(180.0, 120.0)];
    for zoom in [2.0, 0.5, 1.25, 2.0] {
        view.set_viewport(ViewportTransform::new(CanvasPoint { x: -15.0, y: 10.0 }, zoom).unwrap())
            .unwrap();
        let displayed = canonical.map(|size| CanvasSize {
            width: size.width / zoom,
            height: size.height / zoom,
        });
        publish_sizes(&view, &fixture, canonical, displayed);
        let geometry = view.geometry_snapshot().unwrap();
        for (index, node) in fixture.nodes.into_iter().enumerate() {
            let published = geometry.node(node).unwrap();
            assert_eq!(published.canonical_size(), Some(canonical[index]));
            assert_eq!(published.bounds().size, displayed[index]);
            assert_ne!(published.bounds().size, canonical[index]);
        }
        let next = view.frame(frame_request()).unwrap();
        for record in next.nodes() {
            let index = fixture
                .nodes
                .iter()
                .position(|node| *node == record.id())
                .unwrap();
            assert_eq!(record.canonical_size(), Some(canonical[index]));
            assert_eq!(record.bounds().size, displayed[index]);
        }
        assert!(original.ptr_eq(&document.snapshot().unwrap()));
    }
}

#[test]
fn invalid_canonical_sizes_cannot_replace_an_accepted_size_or_real_port_geometry() {
    for invalid in [
        size(0.0, 200.0),
        size(160.0, -1.0),
        size(f32::NAN, 200.0),
        size(160.0, f32::INFINITY),
    ] {
        let fixture = GraphFixture::new();
        let document = fixture.document();
        let view = document.attach_view(ViewSessionOptions::default()).unwrap();
        let accepted = [size(160.0, 240.0), size(160.0, 96.0)];
        publish_sizes(&view, &fixture, accepted, accepted);
        let frame = view.frame(frame_request()).unwrap();
        let collector = frame.collector();
        collector
            .layout(layout_for(
                &frame,
                fixture.nodes[0],
                bounds(40.0, 60.0, 300.0, 500.0),
                Some(invalid),
            ))
            .unwrap();
        let receipt = view.submit_feedback(collector.finish().unwrap()).unwrap();
        assert_eq!(
            receipt.layout_receipts().next().unwrap().status(),
            Some(LayoutNodeStatus::InvalidBounds)
        );
        assert!(receipt.publication().unwrap().published_nodes().is_empty());
        let geometry = view.geometry_snapshot().unwrap();
        let retained = geometry.retained_node(fixture.nodes[0]).unwrap();
        assert!(!retained.is_fresh());
        assert_eq!(retained.canonical_size(), Some(accepted[0]));
        assert_eq!(retained.bounds(), bounds(40.0, 60.0, 160.0, 240.0));
        assert!(geometry.port(fixture.ports[0]).is_none());
        assert!(geometry.route(fixture.edge).is_none());
    }
}

#[test]
fn missing_real_port_report_cannot_publish_a_canonical_size_on_its_own() {
    let fixture = GraphFixture::new();
    let document = fixture.document();
    let view = document.attach_view(ViewSessionOptions::default()).unwrap();
    let original = document.snapshot().unwrap();
    let frame = view.frame(frame_request()).unwrap();
    let record = frame
        .nodes()
        .iter()
        .find(|node| node.id() == fixture.nodes[0])
        .unwrap();
    let error = record
        .begin_layout(ViewRect::new(
            ViewPoint::new(40.0, 60.0),
            ViewSize::new(160.0, 400.0),
        ))
        .with_canonical_size(size(160.0, 400.0))
        .finish()
        .unwrap_err();
    assert_eq!(
        error,
        NodeLayoutBuilderError::MissingPorts {
            ports: vec![fixture.ports[0]]
        }
    );
    view.submit_feedback(frame.collector().finish().unwrap())
        .unwrap();
    assert!(
        view.geometry_snapshot()
            .unwrap()
            .retained_node(fixture.nodes[0])
            .is_none()
    );
    assert!(original.ptr_eq(&document.snapshot().unwrap()));
}

#[test]
fn stale_layout_cannot_replace_retained_seed_and_complete_successor_restores_routes() {
    let fixture = GraphFixture::new();
    let document = fixture.document();
    let view = document.attach_view(ViewSessionOptions::default()).unwrap();
    let accepted = [size(160.0, 240.0), size(160.0, 96.0)];
    publish_sizes(&view, &fixture, accepted, accepted);
    let old_frame = view.frame(frame_request()).unwrap();
    let old_source = old_frame
        .nodes()
        .iter()
        .find(|node| node.id() == fixture.nodes[0])
        .unwrap();
    let stale = layout_for(
        &old_frame,
        fixture.nodes[0],
        bounds(40.0, 60.0, 160.0, 600.0),
        Some(size(160.0, 600.0)),
    );
    assert!(view.invalidate_node_layout(old_source.instance()).unwrap());
    let current = view.frame(frame_request()).unwrap();
    let source = current
        .nodes()
        .iter()
        .find(|node| node.id() == fixture.nodes[0])
        .unwrap();
    assert_eq!(source.canonical_size(), Some(accepted[0]));
    let collector = current.collector();
    collector.layout(stale).unwrap();
    let receipt = view.submit_feedback(collector.finish().unwrap()).unwrap();
    assert_eq!(
        receipt.layout_receipts().next().unwrap().status(),
        Some(LayoutNodeStatus::Stale)
    );
    let stale_geometry = view.geometry_snapshot().unwrap();
    assert_eq!(
        stale_geometry
            .retained_node(fixture.nodes[0])
            .unwrap()
            .canonical_size(),
        Some(accepted[0])
    );
    assert!(stale_geometry.port(fixture.ports[0]).is_none());
    assert!(stale_geometry.route(fixture.edge).is_none());
    let successor = [size(160.0, 320.0), accepted[1]];
    publish_sizes(&view, &fixture, successor, successor);
    let geometry = view.geometry_snapshot().unwrap();
    assert_eq!(
        geometry.node(fixture.nodes[0]).unwrap().canonical_size(),
        Some(successor[0])
    );
    assert!(geometry.node(fixture.nodes[0]).unwrap().is_fresh());
    assert!(geometry.port(fixture.ports[0]).is_some());
    assert!(geometry.route(fixture.edge).is_some());
}

#[test]
fn frame_culling_retains_size_metadata_and_measured_growth_drives_rematerialization() {
    let fixture = GraphFixture::new();
    let document = fixture.document();
    let view = document.attach_view(ViewSessionOptions::default()).unwrap();
    let sizes = [size(160.0, 400.0), size(160.0, 96.0)];
    publish_sizes(&view, &fixture, sizes, sizes);
    let visible = view.geometry_snapshot().unwrap();
    let far = view
        .frame(frame_request().with_viewport(bounds(5000.0, 5000.0, 100.0, 100.0)))
        .unwrap();
    assert!(far.nodes().is_empty());
    let culled = view.geometry_snapshot().unwrap();
    assert!(culled.node(fixture.nodes[0]).is_none());
    assert!(culled.port(fixture.ports[0]).is_none());
    assert_eq!(
        culled
            .retained_node(fixture.nodes[0])
            .unwrap()
            .canonical_size(),
        Some(sizes[0])
    );
    assert_eq!(
        visible.node(fixture.nodes[0]).unwrap().canonical_size(),
        Some(sizes[0])
    );
    let lower_half = frame_request().with_viewport(bounds(45.0, 360.0, 20.0, 20.0));
    let restored = view.frame(lower_half.clone()).unwrap();
    assert_eq!(restored.nodes().len(), 1);
    let record = &restored.nodes()[0];
    assert_eq!(record.id(), fixture.nodes[0]);
    assert_eq!(record.canonical_size(), Some(sizes[0]));
    assert_eq!(record.bounds().size, sizes[0]);
    assert!(
        !restored
            .materialization_receipt()
            .admission()
            .index_rebuilt()
    );
    let collector = restored.collector();
    collector
        .layout(layout_for(
            &restored,
            record.id(),
            record.bounds(),
            record.canonical_size(),
        ))
        .unwrap();
    let receipt = view.submit_feedback(collector.finish().unwrap()).unwrap();
    assert_eq!(
        receipt.layout_receipts().next().unwrap().status(),
        Some(LayoutNodeStatus::Published)
    );
    assert!(
        view.geometry_snapshot()
            .unwrap()
            .node(fixture.nodes[0])
            .is_some()
    );
    let stable = view.frame(lower_half).unwrap();
    let collector = stable.collector();
    let record = &stable.nodes()[0];
    collector
        .layout(layout_for(
            &stable,
            record.id(),
            record.bounds(),
            record.canonical_size(),
        ))
        .unwrap();
    let receipt = view.submit_feedback(collector.finish().unwrap()).unwrap();
    assert_eq!(
        receipt.layout_receipts().next().unwrap().status(),
        Some(LayoutNodeStatus::Unchanged)
    );
    assert!(receipt.publication().is_none());
    assert_eq!(receipt.work().layout().spatial_updates(), 0);
    assert_eq!(receipt.work().layout().route_recomputations(), 0);
    assert!(!receipt.work().layout().refresh_requested());
}

#[test]
fn external_position_translates_size_seed_content_retires_hits_and_authored_width_resets_seed() {
    let fixture = GraphFixture::new();
    let document = fixture.document();
    let view = document.attach_view(ViewSessionOptions::default()).unwrap();
    let sizes = [size(160.0, 240.0), size(160.0, 96.0)];
    publish_sizes(&view, &fixture, sizes, sizes);
    let original = document.snapshot().unwrap();
    let original_frame = view.frame(frame_request()).unwrap();
    let original_source = original_frame
        .nodes()
        .iter()
        .find(|node| node.id() == fixture.nodes[0])
        .unwrap();
    let original_instance = original_source.instance().clone();
    let original_generation = original_source.layout_generation();
    let mut moved = GraphBuilder::from_detached_graph(original.graph().clone());
    moved.node_mut(&fixture.nodes[0]).unwrap().pos = CanvasPoint { x: 90.0, y: 80.0 };
    document
        .publish(
            original.version(),
            facts_for(&fixture, moved.build().unwrap()),
        )
        .unwrap();
    let translated = view.geometry_snapshot().unwrap();
    let source = translated.node(fixture.nodes[0]).unwrap();
    assert_eq!(source.bounds(), bounds(90.0, 80.0, 160.0, 240.0));
    assert_eq!(source.canonical_size(), Some(sizes[0]));
    assert_eq!(source.lifetime(), original_instance.lifetime());
    assert_eq!(source.layout_generation(), original_generation);
    assert!(source.is_fresh());
    assert_eq!(
        translated.port(fixture.ports[0]).unwrap().route_anchor(),
        CanvasPoint { x: 250.0, y: 200.0 }
    );
    assert_eq!(
        translated
            .route(fixture.edge)
            .unwrap()
            .facts()
            .endpoints
            .source
            .point,
        CanvasPoint { x: 250.0, y: 200.0 }
    );
    let current = document.snapshot().unwrap();
    let mut changed = GraphBuilder::from_detached_graph(current.graph().clone());
    changed.node_mut(&fixture.nodes[0]).unwrap().data =
        serde_json::json!({"label": "longer\ncontent"});
    document
        .publish(
            current.version(),
            facts_for(&fixture, changed.build().unwrap()),
        )
        .unwrap();
    let invalidated = view.geometry_snapshot().unwrap();
    let source = invalidated.retained_node(fixture.nodes[0]).unwrap();
    assert_eq!(source.canonical_size(), Some(sizes[0]));
    assert_eq!(source.lifetime(), original_instance.lifetime());
    assert!(!source.is_fresh());
    assert!(invalidated.port(fixture.ports[0]).is_none());
    assert!(invalidated.route(fixture.edge).is_none());
    let frame = view.frame(frame_request()).unwrap();
    let source = frame
        .nodes()
        .iter()
        .find(|node| node.id() == fixture.nodes[0])
        .unwrap();
    assert_eq!(source.instance(), &original_instance);
    assert!(source.layout_generation() > original_generation);
    assert_eq!(
        frame
            .nodes()
            .iter()
            .find(|node| node.id() == fixture.nodes[0])
            .unwrap()
            .canonical_size(),
        Some(sizes[0])
    );
    let current = document.snapshot().unwrap();
    let mut resized = GraphBuilder::from_detached_graph(current.graph().clone());
    resized.node_mut(&fixture.nodes[0]).unwrap().size = Some(size(360.0, 120.0));
    document
        .publish(
            current.version(),
            facts_for(&fixture, resized.build().unwrap()),
        )
        .unwrap();
    assert!(
        view.geometry_snapshot()
            .unwrap()
            .retained_node(fixture.nodes[0])
            .is_none()
    );
    let frame = view.frame(frame_request()).unwrap();
    let source = frame
        .nodes()
        .iter()
        .find(|node| node.id() == fixture.nodes[0])
        .unwrap();
    assert_eq!(source.instance(), &original_instance);
    assert_eq!(source.canonical_size(), None);
    assert_eq!(source.node().unwrap().size, Some(size(360.0, 120.0)));
    assert_eq!(source.bounds().size, size(360.0, 120.0));
}

#[test]
fn standalone_authored_resize_resets_seed_and_undo_does_not_restore_obsolete_measurements() {
    let fixture = GraphFixture::new();
    let runtime = GraphRuntime::builder(NodeCatalog::new())
        .build(fixture.graph.as_ref().clone())
        .unwrap();
    let view = runtime.attach_view(ViewSessionOptions::default()).unwrap();
    let sizes = [size(160.0, 240.0), size(160.0, 96.0)];
    publish_sizes(&view, &fixture, sizes, sizes);
    runtime
        .execute(GraphCommand::set_node_data(
            runtime.snapshot().unwrap().version(),
            fixture.nodes[0],
            serde_json::json!({"label": "new\ncontent"}),
        ))
        .into_result()
        .unwrap();
    let changed = view.geometry_snapshot().unwrap();
    assert_eq!(
        changed
            .retained_node(fixture.nodes[0])
            .unwrap()
            .canonical_size(),
        Some(sizes[0])
    );
    assert!(!changed.retained_node(fixture.nodes[0]).unwrap().is_fresh());
    assert!(changed.port(fixture.ports[0]).is_none());
    assert!(changed.route(fixture.edge).is_none());
    runtime
        .execute(GraphCommand::set_node_position(
            runtime.snapshot().unwrap().version(),
            fixture.nodes[0],
            CanvasPoint { x: 80.0, y: 90.0 },
        ))
        .into_result()
        .unwrap();
    let moved = view.geometry_snapshot().unwrap();
    assert_eq!(
        moved.node(fixture.nodes[0]).unwrap().bounds(),
        bounds(80.0, 90.0, 160.0, 240.0)
    );
    assert_eq!(
        moved.node(fixture.nodes[0]).unwrap().canonical_size(),
        Some(sizes[0])
    );
    runtime
        .execute(GraphCommand::set_node_size(
            runtime.snapshot().unwrap().version(),
            fixture.nodes[0],
            Some(size(360.0, 120.0)),
        ))
        .into_result()
        .unwrap();
    let frame = view.frame(frame_request()).unwrap();
    let source = frame
        .nodes()
        .iter()
        .find(|node| node.id() == fixture.nodes[0])
        .unwrap();
    assert_eq!(source.canonical_size(), None);
    assert_eq!(source.node().unwrap().size, Some(size(360.0, 120.0)));
    let resized = [size(360.0, 200.0), sizes[1]];
    publish_sizes(&view, &fixture, resized, resized);
    runtime
        .execute(GraphCommand::undo(runtime.snapshot().unwrap().version()))
        .into_result()
        .unwrap();
    let frame = view.frame(frame_request()).unwrap();
    let source = frame
        .nodes()
        .iter()
        .find(|node| node.id() == fixture.nodes[0])
        .unwrap();
    assert_eq!(source.canonical_size(), None);
    assert_eq!(source.node().unwrap().size, Some(size(160.0, 96.0)));
}

#[test]
fn environment_and_mount_invalidation_keep_seed_without_restoring_fresh_ports() {
    let fixture = GraphFixture::new();
    let document = fixture.document();
    let view = document.attach_view(ViewSessionOptions::default()).unwrap();
    let sizes = [size(160.0, 240.0), size(160.0, 96.0)];
    publish_sizes(&view, &fixture, sizes, sizes);
    assert!(
        view.set_adapter_environment(AdapterEnvironment::new(1, 2, 3, 4))
            .unwrap()
    );
    let geometry = view.geometry_snapshot().unwrap();
    assert!(!geometry.retained_node(fixture.nodes[0]).unwrap().is_fresh());
    assert_eq!(
        geometry
            .retained_node(fixture.nodes[0])
            .unwrap()
            .canonical_size(),
        Some(sizes[0])
    );
    assert!(geometry.port(fixture.ports[0]).is_none());
    assert!(geometry.route(fixture.edge).is_none());
    let frame = view.frame(frame_request()).unwrap();
    let record = frame
        .nodes()
        .iter()
        .find(|node| node.id() == fixture.nodes[0])
        .unwrap();
    assert_eq!(record.canonical_size(), Some(sizes[0]));
    assert!(view.invalidate_node_layout(record.instance()).unwrap());
    let remounted = view.frame(frame_request()).unwrap();
    let record = remounted
        .nodes()
        .iter()
        .find(|node| node.id() == fixture.nodes[0])
        .unwrap();
    assert_eq!(record.canonical_size(), Some(sizes[0]));
    let changed_renderer = view
        .frame(
            frame_request().with_renderer(fixture.nodes[0], RendererStamp::new("replacement", 2)),
        )
        .unwrap();
    let record = changed_renderer
        .nodes()
        .iter()
        .find(|node| node.id() == fixture.nodes[0])
        .unwrap();
    assert_eq!(record.canonical_size(), None);
    assert!(
        view.geometry_snapshot()
            .unwrap()
            .retained_node(fixture.nodes[0])
            .is_none()
    );
}

#[test]
fn reset_and_same_id_lifetime_replacement_retire_canonical_metadata_in_all_views() {
    let fixture = GraphFixture::new();
    let document = fixture.document();
    let first = document.attach_view(ViewSessionOptions::default()).unwrap();
    let second = document.attach_view(ViewSessionOptions::default()).unwrap();
    let sizes = [size(160.0, 240.0), size(160.0, 96.0)];
    for view in [&first, &second] {
        publish_sizes(view, &fixture, sizes, sizes);
    }
    let retained_snapshot = first.geometry_snapshot().unwrap();
    let original = document.snapshot().unwrap();
    document.reset(original.version(), fixture.facts()).unwrap();
    for view in [&first, &second] {
        assert!(
            view.geometry_snapshot()
                .unwrap()
                .retained_node(fixture.nodes[0])
                .is_none()
        );
        let frame = view.frame(frame_request()).unwrap();
        for record in frame.nodes() {
            assert_eq!(record.canonical_size(), None);
            assert_ne!(
                record.instance().lifetime(),
                original.node_lifetime_key(record.id()).unwrap()
            );
        }
        publish_sizes(view, &fixture, sizes, sizes);
    }
    assert_eq!(
        retained_snapshot
            .retained_node(fixture.nodes[0])
            .unwrap()
            .canonical_size(),
        Some(sizes[0])
    );
    let before_replacement = document.snapshot().unwrap();
    let replacement = ExternalGraphFacts::new(
        Arc::clone(&fixture.graph),
        [(fixture.nodes[0], 101), (fixture.nodes[1], 12)],
        [(fixture.ports[0], 201), (fixture.ports[1], 22)],
        [(fixture.edge, 301)],
    )
    .unwrap();
    document
        .publish(before_replacement.version(), replacement)
        .unwrap();
    for view in [&first, &second] {
        assert!(
            view.geometry_snapshot()
                .unwrap()
                .retained_node(fixture.nodes[0])
                .is_none()
        );
        let frame = view.frame(frame_request()).unwrap();
        let record = frame
            .nodes()
            .iter()
            .find(|node| node.id() == fixture.nodes[0])
            .unwrap();
        assert_eq!(record.canonical_size(), None);
        assert_ne!(
            record.instance().lifetime(),
            before_replacement
                .node_lifetime_key(fixture.nodes[0])
                .unwrap()
        );
    }
}

#[test]
fn canonical_only_change_publishes_once_and_omitted_canonical_size_replaces_prior_metadata() {
    let fixture = GraphFixture::new();
    let document = fixture.document();
    let view = document.attach_view(ViewSessionOptions::default()).unwrap();
    let first = [size(160.0, 240.0), size(160.0, 96.0)];
    publish_sizes(&view, &fixture, first, first);
    let changed = [size(180.0, 300.0), first[1]];
    let receipt = publish_sizes(&view, &fixture, changed, first);
    assert_eq!(
        receipt.publication().unwrap().published_nodes(),
        &[fixture.nodes[0]]
    );
    assert_eq!(receipt.work().layout().spatial_updates(), 0);
    let revision = view.geometry_snapshot().unwrap().layout_revision();
    let receipt = publish_sizes(&view, &fixture, changed, first);
    assert!(receipt.publication().is_none());
    assert_eq!(receipt.work().layout().route_recomputations(), 0);
    assert_eq!(
        view.geometry_snapshot().unwrap().layout_revision(),
        revision
    );
    let frame = view.frame(frame_request()).unwrap();
    let record = frame
        .nodes()
        .iter()
        .find(|node| node.id() == fixture.nodes[0])
        .unwrap();
    let collector = frame.collector();
    let layout = layout_for(&frame, record.id(), record.bounds(), None);
    assert_eq!(layout.canonical_size(), None);
    collector.layout(layout).unwrap();
    let receipt = view.submit_feedback(collector.finish().unwrap()).unwrap();
    assert_eq!(
        receipt.layout_receipts().next().unwrap().status(),
        Some(LayoutNodeStatus::Published)
    );
    assert_eq!(
        view.geometry_snapshot()
            .unwrap()
            .node(fixture.nodes[0])
            .unwrap()
            .canonical_size(),
        None
    );
}
