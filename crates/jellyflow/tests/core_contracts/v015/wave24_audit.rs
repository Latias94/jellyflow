use super::*;

#[test]
fn expand_drag_carry_preserves_locked_hidden_collapsed_member_behind_branch_root() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(card(1, 40.0, 100.0));
    let frame_node = graph.add_node(
        Node::container_frame("frame", rect(220.0, 100.0, 200.0, 140.0), ())
            .with_id(NodeId::from_u64(2))
            .with_container_collapsed(true),
    );
    let mut member = card(3, 250.0, 130.0)
        .with_container(frame_node)
        .with_branch_parent(root, 0);
    member.draggable = Some(false);
    let member = graph.add_node(member);
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    let mut selection = Selection::default();
    selection.nodes.insert(root);
    selection.nodes.insert(frame_node);
    engine.set_selection(&store, selection);
    frame(&mut engine, &store);

    send(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown(pointer(90.0, 130.0, 1.0)),
    );
    send(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove(pointer(150.0, 170.0, 1.1)),
    );
    send(
        &mut engine,
        &mut store,
        CanvasInput::PointerUp(pointer(150.0, 170.0, 1.2)),
    );

    assert_eq!(store.node(root).unwrap().pos, point(100.0, 140.0));
    assert_eq!(store.node(frame_node).unwrap().pos, point(280.0, 140.0));
    assert_eq!(store.node(member).unwrap().pos, point(310.0, 170.0));
}

#[test]
fn set_profile_preserves_lod_override_and_cold_view_hiding_syncs_indexes() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(1, 40.0, 100.0).with_sizing(NodeSizing::auto()));
    let b = graph.add_node(card(2, 240.0, 100.0));
    let store = GraphStore::new(graph);

    let mut engine = CanvasEngine::default();
    frame(&mut engine, &store);
    engine.set_node_lod_override(a, Some(NodeLod::Compact));
    engine.set_profile(CanvasProfile::spatial_hypertext());
    assert_eq!(engine.view().node_lod_override(a), Some(NodeLod::Compact));
    engine.set_view_node_hidden(&store, a, true);
    assert!(!engine.view().is_node_effectively_visible(a));
    assert!(engine.view().is_node_effectively_visible(b));
}

#[test]
fn custom_with_primary_explicit_edges_dims_derived_structural_edges() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(card(1, 40.0, 100.0));
    let child = graph.add_node(card(2, 260.0, 100.0).with_branch_parent(root, 0));
    let other = graph.add_node(card(3, 260.0, 260.0));
    let authored = graph.add_edge(Edge::between_nodes(root, other));
    let store = GraphStore::new(graph);

    let mut profile = CanvasProfile::mindmap();
    profile.scene.structural_connectors = StructuralConnectorMode::derived(EdgeRoute::bezier());
    let mut engine = CanvasEngine::new(profile);
    engine.set_emphasis_mode(EmphasisMode::custom_with_primary(
        [root, other],
        [authored],
        Some(root),
    ));
    let plan = frame(&mut engine, &store);

    let mut all_edges = plan
        .edge_plan
        .resting_edges
        .iter()
        .chain(&plan.edge_plan.elevated_edges);
    let structural = all_edges
        .clone()
        .find(|edge| edge.view_edge == ViewEdgeId::Structural(child))
        .unwrap();
    let authored_item = all_edges
        .find(|edge| edge.view_edge == ViewEdgeId::Authored(authored))
        .unwrap();
    assert_eq!(structural.emphasis, NodeEmphasis::Dimmed);
    assert_eq!(authored_item.emphasis, NodeEmphasis::Highlighted);
}

#[test]
fn export_svg_world_crop_preserves_pinned_label_world_position() {
    let mut graph: Graph = Graph::new();
    let source = graph.add_node(card(1, 0.0, 100.0));
    let target = graph.add_node(card(2, 500.0, 100.0));
    graph.add_edge(
        Edge::between_nodes(source, target)
            .with_route(EdgeRoute::Straight)
            .with_label("pinned")
            .with_label_placement(EdgeLabelPlacement::CanvasPoint(point(250.0, 120.0))),
    );
    let store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.sync_graph(&store);

    let full = export_svg(&store, &view, &SvgExportOptions::new());
    let cropped = export_svg(
        &store,
        &view,
        &SvgExportOptions::new()
            .with_scope(SvgExportScope::CanvasRect(rect(180.0, 80.0, 200.0, 100.0))),
    );
    let extract_pill_xy = |svg: &str| {
        let (_, tail) = svg.split_once("<g data-edge-label=").unwrap();
        let (_, tail) = tail.split_once("<rect").unwrap();
        let pill = tail.split_once("/>").unwrap().0;
        let attr = |name: &str| {
            let (_, t) = pill.split_once(&format!(" {name}=\"")).unwrap();
            t.split_once('"').unwrap().0.parse::<f32>().unwrap()
        };
        (attr("x"), attr("y"))
    };
    assert_eq!(extract_pill_xy(&full), extract_pill_xy(&cropped));
}

#[test]
fn stroke_interval_with_cap_rejects_non_finite_trims_and_backoff() {
    assert!(
        resolve_edge_stroke_interval_with_cap(
            120.0,
            f64::NAN,
            0.0,
            1.0,
            1.0,
            EdgeMarkerKind::None,
            EdgeMarkerKind::ArrowClosed,
            2.0,
            2.0,
            StrokeCap::Round,
            0.0,
        )
        .is_none()
    );
    assert!(
        resolve_edge_stroke_interval_with_cap(
            120.0,
            0.0,
            f64::INFINITY,
            1.0,
            1.0,
            EdgeMarkerKind::None,
            EdgeMarkerKind::ArrowClosed,
            2.0,
            2.0,
            StrokeCap::Round,
            0.0,
        )
        .is_none()
    );
    assert!(
        resolve_edge_stroke_interval_with_cap(
            120.0,
            0.0,
            0.0,
            1.0,
            1.0,
            EdgeMarkerKind::None,
            EdgeMarkerKind::ArrowClosed,
            2.0,
            2.0,
            StrokeCap::Round,
            f32::NAN,
        )
        .is_none()
    );
    assert!(
        resolve_edge_stroke_interval_with_cap(
            120.0,
            0.0,
            0.0,
            1.0,
            1.0,
            EdgeMarkerKind::None,
            EdgeMarkerKind::None,
            2.0,
            2.0,
            StrokeCap::Round,
            f32::NAN,
        )
        .is_some()
    );
}

#[test]
fn has_active_modal_state_includes_camera_preview_and_paste_enforces_read_only() {
    let mut graph: Graph = Graph::new();
    let node = graph.add_node(card(1, 40.0, 80.0));
    let mut store = GraphStore::new(graph);
    let mut clipboard = store.copy_subgraph([node]);
    let fragment = jellyflow::store::GraphFragment::from(&clipboard);

    let mut engine = CanvasEngine::default();
    assert!(!engine.has_active_modal_state());
    assert!(engine.begin_camera_preview());
    assert!(engine.has_active_modal_state());
    engine.commit_camera_preview(None);
    assert!(!engine.has_active_modal_state());

    store.set_policy(GraphPolicy::read_only());
    assert_eq!(
        store.paste_subgraph(&mut clipboard, point(20.0, 20.0)),
        Err(StoreError::ReadOnly)
    );
    assert_eq!(
        store.paste_subgraph_at(&fragment, point(20.0, 20.0)),
        Err(StoreError::ReadOnly)
    );
}
