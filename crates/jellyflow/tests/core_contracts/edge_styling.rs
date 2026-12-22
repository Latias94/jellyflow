use jellyflow::{
    ApplyOutcome, CanvasEngine, CanvasPoint, CanvasProfile, CanvasSize, CanvasView, ChangeBatch,
    CommitError, DEFAULT_PARALLEL_EDGE_SPACING, Edge, EdgeFacts, EdgeId, EdgeLabelPlacement,
    EdgeMarkerKind, EdgePathAnchor, EdgeRoute, Graph, GraphChange, GraphSource, GraphStore,
    GraphValidationError, InteractionPresentation, Node, SceneSettings, StoreError, ViewSize,
};
use serde_json::json;

fn labeled_graph() -> (Graph, EdgeId) {
    let mut graph = Graph::new();
    let card = |x| {
        Node::new("card", CanvasPoint::new(x, 100.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 60.0))
    };
    let source = graph.add_node(card(0.0));
    let target = graph.add_node(card(500.0));
    let edge = graph.add_edge(
        Edge::between_nodes(source, target)
            .with_route(EdgeRoute::Straight)
            .with_label("label"),
    );
    (graph, edge)
}

#[test]
fn engine_applies_spacing_without_scheduling_idle_frames() {
    let mut profile = CanvasProfile::default();
    assert_eq!(
        profile.scene.parallel_edge_spacing,
        DEFAULT_PARALLEL_EDGE_SPACING
    );
    profile.scene.parallel_edge_spacing = 40.0;
    let mut engine = CanvasEngine::new(profile);
    assert_eq!(engine.view().parallel_edge_spacing(), 40.0);
    profile.scene.parallel_edge_spacing = 0.0;
    engine.set_scene_settings(profile.scene);
    assert_eq!(engine.view().parallel_edge_spacing(), 0.0);
    profile.scene.parallel_edge_spacing = 12.5;
    let _ = engine.set_profile(profile);
    assert_eq!(engine.view().parallel_edge_spacing(), 12.5);
    assert!(!engine.needs_tick());
}

#[test]
fn placement_and_markers_preserve_legacy_documents_and_round_trip() {
    let (graph, id) = labeled_graph();
    let edge = graph.edges[&id].clone();
    assert!(
        EdgeFacts::new(id, edge.source, edge.target)
            .label_placement
            .is_auto()
    );
    let legacy = serde_json::to_value(&edge).unwrap();
    assert!(legacy.get("label_placement").is_none());
    assert_eq!(serde_json::from_value::<Edge>(legacy).unwrap(), edge);
    let along = EdgeLabelPlacement::along_path(0.25);
    assert_eq!(
        edge.clone().with_label_progress(0.25).label_placement,
        along
    );
    assert_eq!(
        serde_json::from_value::<EdgeLabelPlacement>(json!({"kind":"along_path", "progress":0.25}))
            .unwrap(),
        along
    );
    let fixed = EdgeLabelPlacement::canvas_point(CanvasPoint::new(17.0, 28.0));
    assert_eq!(
        serde_json::to_value(fixed).unwrap(),
        json!({"kind":"canvas_point","x":17.0,"y":28.0})
    );
    for placement in [EdgeLabelPlacement::Auto, fixed] {
        assert_eq!(
            placement.with_normal_offset(1.0).with_tangent_offset(2.0),
            placement
        );
    }
    for placement in [
        EdgeLabelPlacement::Auto,
        along.with_normal_offset(-3.0).with_tangent_offset(4.0),
        fixed,
    ] {
        assert!(placement.is_valid());
        let edge = edge.clone().with_label_placement(placement);
        assert_eq!(
            serde_json::from_value::<Edge>(serde_json::to_value(&edge).unwrap()).unwrap(),
            edge
        );
        let change = GraphChange::SetEdgeLabelPlacement {
            edge: id,
            placement,
        };
        assert_eq!(
            serde_json::from_value::<GraphChange>(serde_json::to_value(&change).unwrap()).unwrap(),
            change
        );
    }
    for (marker, name) in [
        (EdgeMarkerKind::CircleOpen, "circle_open"),
        (EdgeMarkerKind::DiamondOpen, "diamond_open"),
        (EdgeMarkerKind::Bar, "bar"),
    ] {
        assert_eq!(serde_json::to_value(marker).unwrap(), name);
        assert_eq!(
            serde_json::from_value::<EdgeMarkerKind>(json!(name)).unwrap(),
            marker
        );
    }
}

#[test]
fn invalid_placements_fail_atomically_and_invalid_source_facts_fall_back_to_auto() {
    let (mut graph, edge) = labeled_graph();
    let mut store = GraphStore::new(graph.clone());
    let mut view = CanvasView::new();
    view.sync_graph(&graph);
    view.refresh_routes(&graph);
    let default = view.edge_route(edge).unwrap().path.label;
    let valid = EdgeLabelPlacement::along_path(0.25);
    let initial = store.revisions();
    for placement in [
        EdgeLabelPlacement::along_path(-0.01),
        EdgeLabelPlacement::along_path(1.01),
        EdgeLabelPlacement::along_path(f32::NAN),
        valid.with_normal_offset(f32::INFINITY),
        valid.with_tangent_offset(f32::NAN),
        EdgeLabelPlacement::canvas_point(CanvasPoint::new(f32::NAN, 3.0)),
        EdgeLabelPlacement::canvas_point(CanvasPoint::new(3.0, f32::NEG_INFINITY)),
    ] {
        assert!(!placement.is_valid());
        graph.edges.get_mut(&edge).unwrap().label_placement = placement;
        assert_eq!(
            graph.validate().unwrap_err(),
            [GraphValidationError::InvalidEdgeLabelPlacement(edge)]
        );
        view.sync_graph(&graph);
        view.refresh_routes(&graph);
        assert_eq!(view.edge_route(edge).unwrap().path.label, default);
        assert!(matches!(
            store.set_edge_label_placement(edge, placement),
            Err(StoreError::InvalidGeometry)
        ));
        let batch = ChangeBatch::new(vec![
            GraphChange::SetEdgeLabelPlacement {
                edge,
                placement: valid,
            },
            GraphChange::SetEdgeLabelPlacement { edge, placement },
        ]);
        assert!(matches!(
            store.apply_change_batch(&batch),
            ApplyOutcome::Rejected(CommitError::InvalidGeometry)
        ));
        assert!(store.edge(edge).unwrap().label_placement.is_auto());
        assert_eq!(store.revisions(), initial);
        assert!(!store.can_undo());
    }
    assert!(matches!(
        store.set_edge_label_placement(EdgeId::new(), valid),
        Err(StoreError::MissingEdge(_))
    ));
}

#[test]
fn placement_only_edits_are_incremental_undoable_geometry_changes() {
    let (graph, edge) = labeled_graph();
    let mut store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    view.refresh_routes(&store);
    let initial = store.revisions();
    let placement = EdgeLabelPlacement::along_path(0.25)
        .with_normal_offset(10.0)
        .with_tangent_offset(-4.0);
    let change = GraphChange::SetEdgeLabelPlacement { edge, placement };
    let cancel = GraphChange::SetEdgeLabelPlacement {
        edge,
        placement: EdgeLabelPlacement::Auto,
    };
    assert_eq!(
        store.apply_change_batch(&ChangeBatch::new(vec![change.clone(), cancel])),
        ApplyOutcome::Noop
    );
    assert_eq!(store.revisions(), initial);
    assert!(!store.can_undo());
    let batch = ChangeBatch::new(vec![change]);
    let ApplyOutcome::Applied(receipt) = store.apply_change_batch(&batch) else {
        panic!("expected placement edit")
    };
    assert_eq!(receipt.delta.dirty_edges, [edge]);
    assert!(receipt.delta.dirty_nodes.is_empty());
    assert_eq!(receipt.revisions.topology, initial.topology);
    assert_eq!(receipt.revisions.content, initial.content);
    assert_eq!(receipt.revisions.geometry, initial.geometry + 1);
    assert_eq!(store.edge(edge).unwrap().label_placement, placement);
    assert_eq!(store.apply_change_batch(&batch), ApplyOutcome::Noop);
    assert!(!store.set_edge_label_placement(edge, placement).unwrap());
    view.sync_delta(&store, &receipt.delta);
    view.refresh_routes(&store);
    let label = view.edge_route(edge).unwrap().path.label.point;
    assert_eq!(label, CanvasPoint::new(196.0, 140.0));
    let plan = view.build_render_layout_plan(
        &store,
        &InteractionPresentation::default(),
        &store.policy(),
        SceneSettings::default().layout_options(ViewSize::new(800.0, 600.0)),
    );
    assert_eq!(plan.edge_labels[0].canvas_pos, label);
    assert_eq!(
        plan.edge_labels[0].screen_pos,
        view.viewport().screen_point_for_canvas(label).unwrap()
    );
    assert!(store.undo());
    assert!(store.edge(edge).unwrap().label_placement.is_auto());
    assert_eq!(store.revisions().geometry, initial.geometry + 2);
    assert!(store.redo());
    assert_eq!(store.edge(edge).unwrap().label_placement, placement);
    assert_eq!(store.revisions().geometry, initial.geometry + 3);
}

#[test]
fn overflowing_offsets_keep_the_route_default_and_invalid_pastes_are_atomic() {
    let (mut graph, edge) = labeled_graph();
    let target = graph.edges[&edge].target;
    graph.nodes.get_mut(&target).unwrap().pos.y += 300.0;
    let mut view = CanvasView::new();
    view.sync_graph(&graph);
    view.refresh_routes(&graph);
    let default = view.edge_route(edge).unwrap().path.label;
    let overflow = EdgeLabelPlacement::along_path(0.25)
        .with_normal_offset(f32::MAX)
        .with_tangent_offset(f32::MAX);
    assert!(overflow.is_valid());
    let mut store = GraphStore::new(graph);
    assert!(store.set_edge_label_placement(edge, overflow).unwrap());
    view.sync_graph(&store);
    view.refresh_routes(&store);
    assert_eq!(view.edge_route(edge).unwrap().path.label, default);
    assert!(store.undo());
    assert!(store.edge(edge).unwrap().label_placement.is_auto());
    assert!(store.redo());
    assert_eq!(store.edge(edge).unwrap().label_placement, overflow);

    let mut clipboard = store.copy_subgraph(store.graph().nodes.keys().copied());
    clipboard.edges[0].label_placement =
        EdgeLabelPlacement::canvas_point(CanvasPoint::new(f32::MAX, 0.0));
    let before = store.revisions();
    assert!(matches!(
        store.paste_subgraph(&mut clipboard, CanvasPoint::new(f32::MAX, 0.0)),
        Err(StoreError::InvalidGeometry)
    ));
    assert_eq!(store.revisions(), before);
    assert_eq!(clipboard.paste_count, 0);
    assert_eq!(store.graph().edges.len(), 1);
}

#[test]
fn along_path_tracks_arc_length_and_unit_tangents_on_bends_and_curves() {
    let (mut graph, edge) = labeled_graph();
    let mut view = CanvasView::new();
    for route in [EdgeRoute::polyline(), EdgeRoute::bezier_with_curvature(0.4)] {
        let target = graph.edges[&edge].target;
        graph.nodes.get_mut(&target).unwrap().pos.y = 300.0;
        let record = graph.edges.get_mut(&edge).unwrap();
        record.route = route;
        record.waypoints = if route == EdgeRoute::polyline() {
            vec![
                CanvasPoint::new(350.0, 130.0),
                CanvasPoint::new(350.0, 330.0),
            ]
        } else {
            Vec::new()
        };
        for progress in [0.0, 0.2, 0.55, 1.0] {
            graph.edges.get_mut(&edge).unwrap().label_placement =
                EdgeLabelPlacement::along_path(progress)
                    .with_normal_offset(8.0)
                    .with_tangent_offset(-6.0);
            view.sync_graph(&graph);
            view.refresh_routes(&graph);
            let path = &view.edge_route(edge).unwrap().path;
            let sample = path.sample(EdgePathAnchor::Progress(progress)).unwrap();
            let t = sample.tangent;
            assert_eq!(
                path.label.point,
                CanvasPoint::new(
                    sample.point.x - t.x * 6.0 - t.y * 8.0,
                    sample.point.y - t.y * 6.0 + t.x * 8.0,
                )
            );
        }
    }
}
