use super::*;

#[test]
fn zoom_freezes_warm_measurements_and_flushes_first_measurements_on_the_same_frame() {
    for policy in [
        ZoomMeasurementPolicy::FreezeMeasuredDuringZoom,
        ZoomMeasurementPolicy::Live,
    ] {
        let mut graph = Graph::new();
        let warm = graph.add_node(Node::new("warm", point(70.0, 70.0), ()));
        let cold = graph.add_node(Node::new("cold", point(330.0, 90.0), ()));
        let edge = graph.add_edge(
            Edge::with_anchors(
                warm,
                EdgeAnchor::side(HandlePosition::Right),
                cold,
                EdgeAnchor::side(HandlePosition::Top),
                (),
            )
            .with_route(EdgeRoute::Straight),
        );
        let mut store = GraphStore::new(graph);
        let mut profile = CanvasProfile::default();
        profile.scene.zoom_measurement_policy = policy;
        let mut engine = CanvasEngine::new(profile);
        let original_size = CanvasSize::new(100.0, 60.0);
        let changed_size = CanvasSize::new(140.0, 90.0);
        let first_size = CanvasSize::new(80.0, 50.0);
        let measured = |node, size| NodeMeasurement::new(node, size, PortMeasurement::Empty);
        let mount = engine.begin_frame(&store, SIZE);
        engine.finish_frame(&store, mount, [measured(warm, original_size)]);

        send(
            &mut engine,
            &mut store,
            CanvasInput::Pinch(PinchSample::new(ViewPoint::new(0.0, 0.0), 1.15, SIZE)),
        );
        let mount = engine.begin_frame(&store, SIZE);
        assert!(mount.presentation.is_zooming());
        let warm_item = mount
            .foreground_nodes
            .iter()
            .find(|item| item.id == warm)
            .unwrap();
        let cold_item = mount
            .foreground_nodes
            .iter()
            .find(|item| item.id == cold)
            .unwrap();
        let freeze = policy == ZoomMeasurementPolicy::FreezeMeasuredDuringZoom;
        assert_eq!(warm_item.zoom_measurement_frozen, freeze);
        assert_eq!(warm_item.accepts_canonical_measurement(), !freeze);
        assert!(!cold_item.zoom_measurement_frozen && cold_item.accepts_canonical_measurement());
        let plan = engine.finish_frame(
            &store,
            mount,
            [measured(warm, changed_size), measured(cold, first_size)],
        );
        assert!(plan.geometry_measured);
        assert_eq!(engine.view().node_size(cold), Some(first_size));
        assert_eq!(
            engine.view().node_size(warm),
            Some(if freeze { original_size } else { changed_size })
        );
        assert_eq!(
            engine
                .view()
                .edge_route(edge)
                .unwrap()
                .endpoints
                .target
                .point,
            point(370.0, 90.0)
        );
        assert_eq!(plan.stats(), plan.stats);
        assert_eq!(plan.stats.mounted_nodes, 2);
        assert_eq!(plan.stats.routed_edges, 1);
        assert_eq!(plan.stats.visible_edges, 1);
        assert_eq!(plan.stats.lod, NodeLod::Full);

        engine.on_viewport_settle_timer_elapsed();
        let mount = engine.begin_frame(&store, SIZE);
        assert!(
            mount
                .foreground_nodes
                .iter()
                .all(NodeLayoutItem::accepts_canonical_measurement)
        );
        engine.finish_frame(&store, mount, [measured(warm, changed_size)]);
        assert_eq!(engine.view().node_size(warm), Some(changed_size));

        engine.pan_by(ViewDelta::new(20.0, 0.0), Some(ViewportTransition::FAST));
        let mount = engine.begin_frame(&store, SIZE);
        assert!(mount.presentation.is_panning());
        assert!(
            mount
                .foreground_nodes
                .iter()
                .all(NodeLayoutItem::accepts_canonical_measurement)
        );
    }
}

#[test]
fn card_pixel_lod_respects_thresholds_overrides_and_hit_eligibility() {
    let mut graph = Graph::new();
    let small = graph.add_node(card(1, 100.0, 100.0).with_fixed_size(CanvasSize::new(20.0, 100.0)));
    let medium =
        graph.add_node(card(2, 260.0, 100.0).with_fixed_size(CanvasSize::new(40.0, 155.0)));
    let full = graph.add_node(card(3, 470.0, 100.0));
    let port = graph.add_port(Port::new(small, "out", PortDirection::Out));
    let store = GraphStore::new(graph);
    let mut profile = CanvasProfile::default();
    profile.scene = profile
        .scene
        .with_node_min_extent_px(Some(60.0), Some(30.0));
    profile.scene.compact_zoom = Some(0.6);
    profile.scene.overview_zoom = Some(0.3);
    profile.scene.keep_selected_full_lod = true;
    assert_eq!(profile.scene.resolve_lod(0.19), NodeLod::Overview);
    assert_eq!(profile.scene.resolve_lod(0.3), NodeLod::Compact);
    let mut engine = CanvasEngine::new(profile);
    assert_eq!(engine.lod_for_zoom(0.59), NodeLod::Compact);
    assert_eq!(engine.lod_for_zoom(0.6), NodeLod::Full);
    let mount = engine.begin_frame(&store, SIZE);
    let measured_port = MeasuredPort {
        id: port,
        rect_in_node: CanvasRect::new(point(16.0, 40.0), CanvasSize::new(4.0, 10.0)),
        side: HandlePosition::Right,
    };
    engine.finish_frame(&store, mount, []);
    assert!(engine.set_node_lod_override(small, Some(NodeLod::Full)));
    let mount = engine.begin_frame(&store, SIZE);
    engine.finish_frame(
        &store,
        mount,
        [NodeMeasurement::new(
            small,
            CanvasSize::new(20.0, 100.0),
            PortMeasurement::Measured(vec![measured_port]),
        )],
    );
    let mut layout = frame(&mut engine, &store);
    let at = ViewPoint::new(119.0, 145.0);
    assert_eq!(
        layout.hit_plan.pick(engine.view(), &store, at),
        HitTarget::Port(port)
    );
    engine.set_node_lod_override(small, None);
    layout = frame(&mut engine, &store);
    let lod = |layout: &FramePlan, id| {
        layout
            .foreground_nodes
            .iter()
            .find(|item| item.id == id)
            .unwrap()
            .lod
    };
    assert_eq!(lod(&layout, small), NodeLod::Overview);
    assert_eq!(lod(&layout, medium), NodeLod::Compact);
    assert_eq!(lod(&layout, full), NodeLod::Full);
    assert_eq!(
        layout.hit_plan.pick(engine.view(), &store, at),
        HitTarget::Node(small)
    );
    engine.select_node(&store, Some(small));
    engine.set_editing_node(Some(medium));
    layout = frame(&mut engine, &store);
    assert_eq!(lod(&layout, small), NodeLod::Full);
    assert_eq!(lod(&layout, medium), NodeLod::Full);

    let options = RenderLayoutOptions::default()
        .with_viewport_size(SIZE)
        .with_node_min_extent_px(Some(40.0), Some(20.0));
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    let layout = view.build_render_layout_plan(
        &store,
        &InteractionPresentation::default(),
        &store.policy(),
        options,
    );
    assert_eq!(
        layout
            .foreground_nodes
            .iter()
            .find(|item| item.id == small)
            .unwrap()
            .lod,
        NodeLod::Compact
    );
    assert_eq!(
        layout
            .foreground_nodes
            .iter()
            .find(|item| item.id == medium)
            .unwrap()
            .lod,
        NodeLod::Full
    );
}

#[test]
fn adaptive_edges_keep_selection_hover_and_active_drop_at_full_detail() {
    let mut graph = Graph::new();
    let a = graph.add_node(card(1, 150.0, 100.0));
    let b = graph.add_node(card(2, 850.0, 100.0));
    let edge = graph.add_edge(
        Edge::with_anchors(
            a,
            EdgeAnchor::side(HandlePosition::Right),
            b,
            EdgeAnchor::side(HandlePosition::Left),
            (),
        )
        .with_route(EdgeRoute::Straight)
        .with_label("label"),
    );
    let mut store = GraphStore::new(graph);
    let item = |frame: &FramePlan| {
        let item = frame
            .edge_plan
            .resting_edges
            .iter()
            .chain(&frame.edge_plan.elevated_edges)
            .find(|item| item.authored_edge() == Some(edge))
            .unwrap();
        (item.simplified_lod, item.hide_markers, item.lod_opacity)
    };
    let mut profile = CanvasProfile::default();
    profile.scene.edge_lod_policy = EdgeLodPolicy::adaptive();
    profile.drop.edge_drop_mode = EdgeDropMode::Attach;
    let mut engine = CanvasEngine::new(profile);
    engine.set_viewport(ViewportTransform::new(point(0.0, 0.0), 0.2).unwrap());
    let passive = frame(&mut engine, &store);
    assert_eq!(item(&passive), (true, true, 0.45));
    assert!(passive.edge_labels().is_empty());
    let mut selection = Selection::default();
    selection.edges.insert(edge);
    engine.set_selection(&store, selection);
    let selected = frame(&mut engine, &store);
    assert_eq!(item(&selected), (false, false, 1.0));
    assert_eq!(selected.edge_labels().len(), 1);
    engine.set_selection(&store, Selection::default());

    let sample = pointer(110.0, 26.0, 1.0);
    send(&mut engine, &mut store, CanvasInput::PointerMove(sample));
    let hovered = frame(&mut engine, &store);
    assert_eq!(hovered.hovered_edge, Some(edge));
    assert_eq!(item(&hovered), (false, false, 1.0));
    assert_eq!(hovered.edge_labels().len(), 1);
    send(&mut engine, &mut store, CanvasInput::PointerLeave);
    send(
        &mut engine,
        &mut store,
        CanvasInput::ExternalDrag(ExternalDragInput::Enter {
            payload_id: "preview".into(),
            sample,
        }),
    );
    let active = frame(&mut engine, &store);
    assert!(
        matches!(active.drop_preview.unwrap().intent, DropIntent::AttachToEdge { edge: target, .. } if target == edge)
    );
    assert_eq!(item(&active), (false, false, 1.0));
    assert_eq!(active.edge_labels().len(), 1);

    let mut default = CanvasEngine::default();
    default.set_viewport(engine.viewport());
    let plan = frame(&mut default, &store);
    assert_eq!(item(&plan), (false, false, 1.0));
    assert_eq!(plan.edge_labels().len(), 1);
}

#[test]
fn custom_search_marks_the_current_hit_and_keeps_secondary_hits() {
    let mut graph = Graph::new();
    let a = graph.add_node(card(1, 100.0, 150.0));
    let b = graph.add_node(card(2, 400.0, 150.0));
    let c = graph.add_node(card(3, 550.0, 350.0));
    let edge = graph.add_edge(Edge::between_nodes(a, b));
    let store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    engine.set_emphasis_mode(EmphasisMode::custom_with_primary([b], [], Some(a)));
    let plan = frame(&mut engine, &store);
    let emphasis = |plan: &FramePlan, id| {
        plan.foreground_nodes
            .iter()
            .find(|item| item.id == id)
            .unwrap()
            .emphasis
    };
    assert_eq!(emphasis(&plan, a), NodeEmphasis::Primary);
    assert_eq!(emphasis(&plan, b), NodeEmphasis::Highlighted);
    assert_eq!(emphasis(&plan, c), NodeEmphasis::Dimmed);
    assert_eq!(plan.edge_plan.elevated_edges[0].authored_edge(), Some(edge));
    engine.set_emphasis_mode(EmphasisMode::custom([a, b], []));
    assert_eq!(
        emphasis(&frame(&mut engine, &store), a),
        NodeEmphasis::Highlighted
    );
}
