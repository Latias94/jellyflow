use jellyflow::scene::{HitTarget, NodeMeasurement, OverlayId, PortMeasurement};
use jellyflow::viewport::ZoomRange;
use jellyflow::{
    ApplyOutcome, CanvasEngine, CanvasEvent, CanvasInput, CanvasPoint, CanvasRect, CanvasSize,
    CanvasView, ChildDropZoneMode, CommitError, ConnectionDecision, ConnectionRejection,
    DropCommitOutcome, DropIntent, DropMergeMode, Edge, EdgeAnchor, EdgeKind, EdgeRoute,
    ExternalDragInput, Graph, GraphChange, GraphDelta, GraphPolicy, GraphStore, HandlePosition,
    HierarchicalSpatialIndex, InputContext, LayoutSnapshot, MeasuredPort, MiniMapProjection,
    ModifiersState, Node, NodeId, NodeLod, PointerButton, PointerCaptureEffect, PointerSample,
    Port, PortDirection, PortId, ResizeHandle, Selection, ToolMode, ViewPoint, ViewRect, ViewSize,
    ViewportConstraints, ViewportTransform, ViewportTransition,
};

const VIEWPORT: ViewSize = ViewSize::new(900.0, 640.0);

fn pointer(point: ViewPoint, time: f64) -> PointerSample {
    PointerSample::new(
        point,
        PointerButton::Left,
        ModifiersState::default(),
        VIEWPORT,
        time,
        1,
    )
}

#[test]
fn semantic_merge_rejects_a_moved_target_before_the_handler() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(Node::new("a", CanvasPoint::new(80.0, 200.0), ()));
    let b = graph.add_node(Node::new("b", CanvasPoint::new(430.0, 200.0), ()));
    let mut store = GraphStore::new(graph);
    let mut profile = jellyflow::CanvasProfile::mindmap();
    profile.drop.merge_mode = jellyflow::DropMergeMode::AltOnly;
    let mut engine = CanvasEngine::new(profile);
    let sample = |x, time| {
        PointerSample::new(
            ViewPoint::new(x, 260.0),
            PointerButton::Left,
            ModifiersState::new(false, true, false, false, false),
            VIEWPORT,
            time,
            0,
        )
    };
    let context = InputContext::default();
    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(sample(190.0, 1.0)),
        context,
    );
    engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(sample(540.0, 1.1)),
        context,
    );
    assert_eq!(
        engine.presentation(&store).drop_preview.unwrap().intent,
        DropIntent::MergeInto { target: b }
    );
    let revision = store.revisions().geometry;
    store
        .apply_changes(&[GraphChange::MoveNodes(vec![(
            b,
            CanvasPoint::new(430.0, 450.0),
        )])])
        .unwrap();
    let after_move = store.graph().clone();
    let effects = engine.dispatch_with_drop_handler(
        &mut store,
        CanvasInput::PointerUp(sample(540.0, 1.2)),
        context,
        |_, _, _| panic!("geometry must be validated before the drop handler"),
    );
    assert!(
        matches!(effects.last_apply_outcome().cloned(), Some(ApplyOutcome::Rejected(CommitError::StaleRevision { expected_geometry: Some(expected), .. })) if expected == revision)
    );
    assert!(
        effects
            .events
            .iter()
            .all(|event| !matches!(event, CanvasEvent::DropCommitted { .. }))
    );
    assert_eq!(store.graph(), &after_move);
    assert!(store.graph().nodes.contains_key(&a));
    assert!(store.undo());
    assert!(!store.can_undo());
}

#[test]
fn post_measurement_drag_recomputes_badge_at_the_same_pointer_sample() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(Node::new("a", CanvasPoint::new(80.0, 200.0), ()));
    let b = graph.add_node(Node::new("b", CanvasPoint::new(430.0, 200.0), ()));
    let mut store = GraphStore::new(graph);
    let mut profile = jellyflow::CanvasProfile::spatial_hypertext();
    profile.drop.merge_mode = DropMergeMode::CenterZone;
    profile.drop.child_zone = ChildDropZoneMode::ExternalSideBadge {
        width_px: 30.0,
        height_px: 30.0,
        gap_px: 8.0,
    };
    let mut engine = CanvasEngine::new(profile);
    let mount = engine.begin_frame(&store, VIEWPORT);
    engine.finish_frame(
        &store,
        mount,
        [NodeMeasurement::new(
            b,
            CanvasSize::new(160.0, 100.0),
            PortMeasurement::Unreported,
        )],
    );
    let context = InputContext::default();
    let end = ViewPoint::new(610.0, 250.0);
    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(ViewPoint::new(190.0, 260.0), 1.0)),
        context,
    );
    engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(end, 1.1)),
        context,
    );
    let preview = engine.presentation(&store).drop_preview.unwrap();
    assert!(matches!(preview.intent, DropIntent::AsChild { parent, .. } if parent == b));
    assert!(preview.badge_rect.is_some());

    let mount = engine.begin_frame(&store, VIEWPORT);
    let frame = engine.finish_frame(
        &store,
        mount,
        [NodeMeasurement::new(
            b,
            CanvasSize::new(240.0, 100.0),
            PortMeasurement::Unreported,
        )],
    );
    let preview = frame.presentation.drop_preview.unwrap();
    assert_eq!(preview.intent, DropIntent::MergeInto { target: b });
    assert!(preview.badge_rect.is_none());
    let expected_geometry = store.revisions().geometry;
    let effects = engine.dispatch_with_drop_handler(
        &mut store,
        CanvasInput::PointerUp(pointer(end, 1.2)),
        context,
        |source, _, request| {
            assert_eq!(request.preview.intent, DropIntent::MergeInto { target: b });
            let mut batch = request.default_batch;
            assert_eq!(batch.expected_geometry_rev, Some(expected_geometry));
            batch.expected_geometry_rev = Some(expected_geometry + 1);
            batch.changes.push(GraphChange::Delete {
                nodes: vec![a],
                edges: vec![],
            });
            DropCommitOutcome::from_apply(source.apply_change_batch(&batch), true)
        },
    );
    assert!(
        matches!(effects.last_apply_outcome().cloned(), Some(ApplyOutcome::Rejected(CommitError::StaleRevision { expected_geometry: Some(revision), .. })) if revision == expected_geometry + 1)
    );
    assert!(store.graph().nodes.contains_key(&a));
    assert!(!store.can_undo());
}

#[test]
fn cut_and_semantic_drops_follow_layout_animation_geometry() {
    let mut graph: Graph = Graph::new();
    let size = CanvasSize::new(120.0, 90.0);
    let a =
        graph.add_node(Node::new("a", CanvasPoint::new(150.0, 400.0), ()).with_fixed_size(size));
    let b =
        graph.add_node(Node::new("b", CanvasPoint::new(550.0, 400.0), ()).with_fixed_size(size));
    let c = graph
        .add_node(Node::new("dragged", CanvasPoint::new(350.0, 510.0), ()).with_fixed_size(size));
    let edge = graph.add_edge(Edge::with_anchors(
        a,
        EdgeAnchor::side(HandlePosition::Right),
        b,
        EdgeAnchor::side(HandlePosition::Left),
        (),
    ));
    let mut from = LayoutSnapshot::default();
    from.positions.extend([
        (a, CanvasPoint::new(150.0, 100.0)),
        (b, CanvasPoint::new(550.0, 100.0)),
    ]);
    from.sizes.insert(a, CanvasSize::new(260.0, size.height));
    let mut profile = jellyflow::CanvasProfile::workflow();
    profile.drop.merge_mode = DropMergeMode::CenterZone;
    for dt in [0.0, 0.05, 1.0] {
        let mut store = GraphStore::new(graph.clone());
        let mut engine = CanvasEngine::new(profile);
        let context = InputContext::default();
        engine.begin_frame(&store, VIEWPORT);
        assert!(engine.animate_layout_from_rect_snapshot(&from, &store));
        if dt > 0.0 {
            for _ in 0..(dt * 20.0) as usize {
                engine.dispatch(&mut store, CanvasInput::Tick { dt_secs: 0.05 }, context);
            }
        }
        let mount = engine.begin_frame(&store, VIEWPORT);
        let frame = engine.finish_frame(&store, mount, []);
        let rect = frame
            .foreground_nodes
            .iter()
            .find(|item| item.id == a)
            .unwrap()
            .screen_rect();
        let y = rect.origin.y + rect.size.height * 0.5;
        if dt == 0.0 {
            assert_eq!(y, 145.0);
            assert_eq!(rect.size.width, 260.0);
        } else if dt < 1.0 {
            assert!(y > 145.0 && y < 445.0);
            assert!(rect.size.width > 120.0 && rect.size.width < 260.0);
        } else {
            assert_eq!(y, 445.0);
            assert_eq!(rect.size.width, 120.0);
        }
        let card = ViewPoint::new(rect.origin.x + rect.size.width - 10.0, y);
        let wire = ViewPoint::new(475.0, y);
        let stale_y = if dt < 1.0 { 445.0 } else { 145.0 };

        engine.dispatch(
            &mut store,
            CanvasInput::PointerDown(pointer(ViewPoint::new(410.0, 555.0), 0.9)),
            context,
        );
        engine.dispatch(
            &mut store,
            CanvasInput::PointerMove(pointer(card, 1.0)),
            context,
        );
        assert_eq!(
            engine.presentation(&store).drop_preview.unwrap().intent,
            DropIntent::MergeInto { target: a }
        );
        engine.dispatch(
            &mut store,
            CanvasInput::PointerMove(pointer(wire, 1.1)),
            context,
        );
        assert!(
            matches!(engine.presentation(&store).drop_preview.unwrap().intent, DropIntent::SpliceEdge { edge: hit, .. } if hit == edge)
        );
        engine.dispatch(
            &mut store,
            CanvasInput::PointerMove(pointer(ViewPoint::new(wire.x, stale_y), 1.2)),
            context,
        );
        assert!(matches!(
            engine.presentation(&store).drop_preview.unwrap().intent,
            DropIntent::Canvas { .. }
        ));
        engine.dispatch(
            &mut store,
            CanvasInput::PointerMove(pointer(ViewPoint::new(210.0, stale_y), 1.3)),
            context,
        );
        assert!(matches!(
            engine.presentation(&store).drop_preview.unwrap().intent,
            DropIntent::Canvas { .. }
        ));
        engine.dispatch(&mut store, CanvasInput::PointerCancel, context);

        engine.dispatch(
            &mut store,
            CanvasInput::ExternalDrag(ExternalDragInput::Enter {
                payload_id: "card".into(),
                sample: pointer(card, 1.4),
            }),
            context,
        );
        assert_eq!(
            engine.presentation(&store).drop_preview.unwrap().intent,
            DropIntent::MergeInto { target: a }
        );
        engine.dispatch(
            &mut store,
            CanvasInput::ExternalDrag(ExternalDragInput::Cancel),
            context,
        );

        engine.set_tool_mode(ToolMode::Cut);
        for (time, stroke_y) in [(2.0, stale_y), (3.0, y)] {
            engine.dispatch(
                &mut store,
                CanvasInput::PointerDown(pointer(ViewPoint::new(wire.x, stroke_y - 12.0), time)),
                context,
            );
            engine.dispatch(
                &mut store,
                CanvasInput::PointerMove(pointer(
                    ViewPoint::new(wire.x, stroke_y + 10.0),
                    time + 0.1,
                )),
                context,
            );
            let crosses = stroke_y == y;
            assert_eq!(
                engine.presentation(&store).cut_edges.contains(&edge),
                crosses
            );
            let release = engine.dispatch(
                &mut store,
                CanvasInput::PointerUp(pointer(
                    ViewPoint::new(wire.x, stroke_y + 12.0),
                    time + 0.2,
                )),
                context,
            );
            assert_eq!(
                release.events.iter().any(
                    |event| matches!(event, CanvasEvent::EdgesCut { edges } if edges == &[edge])
                ),
                crosses
            );
            assert_eq!(store.graph().edges.contains_key(&edge), !crosses);
        }
        assert!(store.graph().nodes.contains_key(&c));
    }
}

#[test]
fn post_measurement_frame_shares_card_bounds_chrome_routes_and_hits() {
    let mut graph: Graph<()> = Graph::new();
    let node = graph
        .add_node(Node::new("auto", CanvasPoint::new(300.0, 240.0), ()).with_origin((0.5, 0.5)));
    let target = graph.add_node(
        Node::new("target", CanvasPoint::new(620.0, 150.0), ())
            .with_fixed_size(CanvasSize::new(140.0, 90.0)),
    );
    let port = graph.add_port(Port::new(node, "out", PortDirection::Out));
    let edge = graph.add_edge(
        Edge::with_anchors(
            node,
            EdgeAnchor::Port(port),
            target,
            EdgeAnchor::side(HandlePosition::Left),
            (),
        )
        .with_route(EdgeRoute::orthogonal())
        .with_label("label"),
    );
    let mut store = GraphStore::new(graph).with_policy(GraphPolicy::default().with_resizable(true));
    let mut engine = CanvasEngine::default();
    let mut selection = Selection::default();
    selection.nodes.insert(node);
    selection.edges.insert(edge);
    engine.set_selection(&store, selection);
    engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(ViewPoint::new(300.0, 240.0), 1.0)),
        InputContext::default(),
    );
    let mount = engine.begin_frame(&store, VIEWPORT);
    let frame_rev = mount.frame_rev();
    assert_eq!(mount.revisions(), Some(store.revisions()));
    engine.sync(&store);
    let initial = mount
        .foreground_nodes
        .iter()
        .find(|item| item.id == node)
        .unwrap()
        .screen_rect();
    assert_eq!(initial.origin, ViewPoint::new(190.0, 180.0));
    let frame = engine.finish_frame(
        &store,
        mount,
        [NodeMeasurement::new(
            node,
            CanvasSize::new(160.0, 180.0),
            PortMeasurement::Measured(vec![MeasuredPort {
                id: port,
                rect_in_node: CanvasRect::new(
                    CanvasPoint::new(150.0, 130.0),
                    CanvasSize::new(10.0, 10.0),
                ),
                side: HandlePosition::Right,
            }]),
        )],
    );

    assert_eq!(frame.frame_rev, frame_rev);
    let rect = ViewRect::new(ViewPoint::new(220.0, 150.0), ViewSize::new(160.0, 180.0));
    let card = frame
        .foreground_nodes
        .iter()
        .find(|item| item.id == node)
        .unwrap();
    assert_eq!(card.screen_rect(), rect);
    assert_eq!(frame.selection_screen_bounds, Some(rect));
    assert_eq!(frame.hovered_node_rect, Some((node, rect)));
    let route = engine.view().edge_route(edge).unwrap();
    assert_eq!(route.endpoints.source.point, CanvasPoint::new(380.0, 285.0));
    let label_pos = frame
        .viewport
        .screen_point_for_canvas(route.path.label.point)
        .unwrap();
    assert_eq!(frame.edge_labels()[0].screen_pos, label_pos);
    assert_eq!(frame.bend_handles()[0].screen_pos, label_pos);
    assert_eq!(frame.reconnect_knobs().len(), 2);
    assert_eq!(
        frame
            .edge_plan
            .path(&frame.edge_plan.elevated_edges[0], engine.view()),
        Some((&route.path).into())
    );
    let bottom_right = ViewPoint::new(380.0, 330.0);
    assert_eq!(
        frame.hit_plan.pick(engine.view(), &store, bottom_right),
        HitTarget::Resize(node, ResizeHandle::BottomRight)
    );
    assert_eq!(
        frame.hit_plan.pick(engine.view(), &store, label_pos),
        HitTarget::Bend(edge)
    );

    let resize_pos = frame.resize_handles()[0].screen_pos;
    let knob = frame.reconnect_knobs()[0];
    let mut settings = engine.profile().scene;
    settings.show_resize_handles = false;
    settings.show_bend_handles = false;
    settings.show_reconnect_knobs = false;
    engine.set_scene_settings(settings);
    assert!(engine.hit_plan().is_none());
    let controls = [
        (
            resize_pos,
            HitTarget::Resize(node, frame.resize_handles()[0].handle),
        ),
        (label_pos, HitTarget::Bend(edge)),
        (knob.screen_pos, HitTarget::Reconnect(edge, knob.endpoint)),
    ];
    let selection = engine.view().selection().clone();
    for (pos, _) in controls {
        engine.set_selection(&store, selection.clone());
        engine.dispatch(
            &mut store,
            CanvasInput::PointerDown(pointer(pos, 2.0)),
            InputContext::default(),
        );
        engine.dispatch(
            &mut store,
            CanvasInput::PointerMove(pointer(ViewPoint::new(pos.x + 28.0, pos.y + 18.0), 2.1)),
            InputContext::default(),
        );
        let presentation = engine.presentation(&store);
        assert!(presentation.resizing_node.is_none());
        assert!(presentation.bending_edge.is_none());
        assert!(
            presentation
                .connection_preview
                .is_none_or(|wire| wire.reconnecting_edge.is_none())
        );
        engine.dispatch(
            &mut store,
            CanvasInput::PointerCancel,
            InputContext::default(),
        );
    }
    engine.set_selection(&store, selection);
    let mount = engine.begin_frame(&store, VIEWPORT);
    let frame = engine.finish_frame(&store, mount, []);
    assert!(frame.resize_handles().is_empty());
    assert!(frame.bend_handles().is_empty());
    assert!(frame.reconnect_knobs().is_empty());
    assert!(!frame.edge_labels()[0].has_bend_handle);
    for (pos, hidden) in controls {
        assert_ne!(frame.hit_plan.pick(engine.view(), &store, pos), hidden);
    }
}

#[test]
fn measured_ports_use_the_same_minimum_screen_hit_size_at_each_zoom() {
    let mut graph: Graph = Graph::new();
    let origin = CanvasPoint::new(120.0, 70.0);
    let size = CanvasSize::new(70.0, 70.0);
    let node = graph.add_node(Node::new("card", origin, ()).with_fixed_size(size));
    let port = graph.add_port(Port::new(node, "in", PortDirection::In));
    let store = GraphStore::new(graph);
    let mut profile = jellyflow::CanvasProfile::workflow();
    profile.connection.acquire_radius_px = 2.0;
    profile.scene.min_measured_port_hit_size_px = Some(28.0);
    let mut engine = CanvasEngine::new(profile);
    for zoom in [0.25, 1.0, 4.0] {
        engine.set_viewport(ViewportTransform::new(CanvasPoint::default(), zoom).unwrap());
        let mount = engine.begin_frame(&store, VIEWPORT);
        let frame = engine.finish_frame(
            &store,
            mount,
            [NodeMeasurement::new(
                node,
                size,
                PortMeasurement::Measured(vec![MeasuredPort {
                    id: port,
                    rect_in_node: CanvasRect::new(
                        CanvasPoint::new(0.0, 29.0),
                        CanvasSize::new(2.0, 2.0),
                    ),
                    side: HandlePosition::Left,
                }]),
            )],
        );
        for (offset, hit) in [(13.0, true), (15.0, false)] {
            let point = ViewPoint::new((origin.x + 1.0) * zoom - offset, (origin.y + 30.0) * zoom);
            assert_eq!(
                frame.hit_plan.pick(engine.view(), &store, point) == HitTarget::Port(port),
                hit,
                "zoom={zoom}, offset={offset}"
            );
            assert_eq!(
                engine.view().pick_port(
                    &store,
                    point,
                    profile.connection.acquire_radius_px,
                    |_| true
                ),
                hit.then_some(port)
            );
        }
    }
}

#[test]
fn empty_and_unreported_ports_have_distinct_semantics_at_the_same_size() {
    let mut graph: Graph<()> = Graph::new();
    let size = CanvasSize::new(120.0, 100.0);
    let node =
        graph.add_node(Node::new("port", CanvasPoint::new(240.0, 170.0), ()).with_fixed_size(size));
    let port = graph.add_port(Port::new(node, "out", PortDirection::Out));
    let store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    let port_at = |x, y, side| {
        PortMeasurement::Measured(vec![MeasuredPort {
            id: port,
            rect_in_node: CanvasRect::new(CanvasPoint::new(x, y), CanvasSize::new(10.0, 10.0)),
            side,
        }])
    };
    let mut measure = |ports| {
        let mount = engine.begin_frame(&store, VIEWPORT);
        let frame = engine.finish_frame(&store, mount, [NodeMeasurement::new(node, size, ports)]);
        let anchor = engine.view().port_anchor(&store, port).unwrap();
        (frame, anchor)
    };

    let (_, first) = measure(port_at(82.0, 12.0, HandlePosition::Right));
    assert_eq!(first.point, CanvasPoint::new(332.0, 187.0));
    let (_, jitter) = measure(port_at(82.1, 12.05, HandlePosition::Right));
    assert_eq!(jitter, first);
    let (_, moved) = measure(port_at(64.0, 22.0, HandlePosition::Top));
    assert_eq!(moved.position, HandlePosition::Top);
    assert_eq!(moved.point, CanvasPoint::new(309.0, 192.0));
    let (_, unreported) = measure(PortMeasurement::Unreported);
    assert_eq!(unreported, moved);
    let (frame, fallback) = measure(PortMeasurement::Empty);
    assert_eq!(fallback.point, CanvasPoint::new(360.0, 220.0));
    assert_eq!(engine.view().port_geometry(port), None);
    assert_eq!(
        frame
            .hit_plan
            .pick(engine.view(), &store, ViewPoint::new(309.0, 192.0)),
        HitTarget::Node(node)
    );
    assert_eq!(
        frame
            .hit_plan
            .pick(engine.view(), &store, ViewPoint::new(360.0, 220.0)),
        HitTarget::Port(port)
    );
}

#[test]
fn position_and_size_animations_mask_canonical_nodes_and_scale_ports() {
    let mut graph: Graph<()> = Graph::new();
    let size = CanvasSize::new(140.0, 80.0);
    let node = graph
        .add_node(Node::new("animated", CanvasPoint::new(500.0, 180.0), ()).with_fixed_size(size));
    let port = graph.add_port(Port::new(node, "out", PortDirection::Out));
    let store = GraphStore::new(graph);
    for (position, live_port, live_body) in [
        (
            Some(CanvasPoint::new(100.0, 120.0)),
            ViewPoint::new(380.0, 240.0),
            ViewPoint::new(240.0, 155.0),
        ),
        (
            None,
            ViewPoint::new(780.0, 300.0),
            ViewPoint::new(730.0, 225.0),
        ),
    ] {
        let mut engine = CanvasEngine::default();
        let mount = engine.begin_frame(&store, VIEWPORT);
        let resting = engine.finish_frame(
            &store,
            mount,
            [NodeMeasurement::new(
                node,
                size,
                PortMeasurement::Measured(vec![MeasuredPort {
                    id: port,
                    rect_in_node: CanvasRect::new(
                        CanvasPoint::new(130.0, 55.0),
                        CanvasSize::new(10.0, 10.0),
                    ),
                    side: HandlePosition::Right,
                }]),
            )],
        );
        let canonical = ViewPoint::new(640.0, 240.0);
        assert_eq!(
            resting.hit_plan.pick(engine.view(), &store, canonical),
            HitTarget::Port(port)
        );
        let mut before = LayoutSnapshot::default();
        before.sizes.insert(node, CanvasSize::new(280.0, 160.0));
        if let Some(position) = position {
            before.positions.insert(node, position);
        }
        assert!(engine.animate_layout_from_rect_snapshot(&before, &store));
        let mount = engine.begin_frame(&store, VIEWPORT);
        assert!(!mount.foreground_nodes[0].accepts_canonical_measurement());
        let frame = engine.finish_frame(
            &store,
            mount,
            [NodeMeasurement::new(node, size, PortMeasurement::Empty)],
        );
        assert!(engine.view().port_geometry(port).is_some());
        assert_ne!(
            frame.hit_plan.pick(engine.view(), &store, canonical),
            HitTarget::Port(port)
        );
        assert_eq!(
            frame.hit_plan.pick(engine.view(), &store, live_port),
            HitTarget::Port(port)
        );
        assert_eq!(
            frame.hit_plan.pick(engine.view(), &store, live_body),
            HitTarget::Node(node)
        );
        if position.is_some() {
            assert_eq!(
                frame
                    .hit_plan
                    .pick(engine.view(), &store, ViewPoint::new(530.0, 190.0)),
                HitTarget::Background
            );
        }
    }
}

#[test]
fn mount_measurements_are_ignored_after_a_document_swap() {
    let mut old_graph: Graph<()> = Graph::new();
    let node = old_graph.add_node(Node::new("old", CanvasPoint::new(100.0, 100.0), ()));
    let old = GraphStore::new(old_graph);
    let mut graph: Graph<()> = Graph::new();
    graph.add_node(Node::new("new", CanvasPoint::new(250.0, 100.0), ()).with_id(node));
    let current = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    let mount = engine.begin_frame(&old, VIEWPORT);
    let reported_size = CanvasSize::new(480.0, 320.0);
    let result = engine.finish_frame(
        &current,
        mount,
        [NodeMeasurement::new(
            node,
            reported_size,
            PortMeasurement::Unreported,
        )],
    );
    assert_eq!(
        result.foreground_nodes[0].screen_top_left,
        ViewPoint::new(250.0, 100.0)
    );
    assert_eq!(engine.view().node_size(node), None);
}

#[test]
fn compact_and_overview_measurements_preserve_full_size_and_ports() {
    let mut graph: Graph<()> = Graph::new();
    let node = graph.add_node(Node::new("card", CanvasPoint::new(210.0, 150.0), ()));
    let port = graph.add_port(Port::new(node, "out", PortDirection::Out));
    let store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    let size = CanvasSize::new(180.0, 100.0);
    let mount = engine.begin_frame(&store, VIEWPORT);
    assert!(mount.foreground_nodes[0].accepts_canonical_measurement());
    engine.finish_frame(&store, mount, [size_and_right_port(node, size, port)]);
    let anchor = engine.view().port_geometry(port).unwrap();

    let mut profile = *engine.profile();
    profile.scene.compact_zoom = Some(1.2);
    for lod in [NodeLod::Compact, NodeLod::Overview] {
        profile.scene.overview_zoom = (lod == NodeLod::Overview).then_some(1.2);
        engine.set_profile(profile);
        let mount = engine.begin_frame(&store, VIEWPORT);
        assert_eq!(mount.lod, lod);
        assert!(!mount.foreground_nodes[0].accepts_canonical_measurement());
        engine.finish_frame(
            &store,
            mount,
            [NodeMeasurement::new(
                node,
                CanvasSize::new(76.0, 52.0),
                PortMeasurement::Empty,
            )],
        );
        assert_eq!(engine.view().node_size(node), Some(size));
        assert_eq!(engine.view().port_geometry(port), Some(anchor));
    }
}

#[test]
fn live_resize_measurements_use_preview_bounds_and_keep_resting_geometry() {
    let mut graph: Graph<()> = Graph::new();
    let node =
        graph.add_node(Node::new("auto", CanvasPoint::new(210.0, 150.0), ()).with_resizable(true));
    let port = graph.add_port(Port::new(node, "out", PortDirection::Out));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    let size = CanvasSize::new(180.0, 100.0);
    engine.select_node(&store, Some(node));
    let mount = engine.begin_frame(&store, VIEWPORT);
    let resting = engine.finish_frame(&store, mount, [size_and_right_port(node, size, port)]);
    let anchor = engine.view().port_geometry(port).unwrap();
    let handle = resting
        .resize_handles()
        .iter()
        .find(|handle| handle.handle == ResizeHandle::BottomRight)
        .unwrap();
    let ctx = InputContext::default();
    let start = handle.screen_pos;
    let end = ViewPoint::new(start.x + 65.0, start.y + 35.0);
    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(start, 1.0)),
        ctx,
    );
    engine.dispatch(&mut store, CanvasInput::PointerMove(pointer(end, 1.1)), ctx);

    let mount = engine.begin_frame(&store, VIEWPORT);
    let card = mount.foreground_nodes[0];
    assert_eq!(mount.lod, NodeLod::Full);
    assert!(card.resizing);
    assert!(!card.accepts_canonical_measurement());
    assert_eq!(card.known_size, CanvasSize::new(245.0, 135.0));
    let frame = engine.finish_frame(
        &store,
        mount,
        [NodeMeasurement::new(
            node,
            CanvasSize::new(480.0, 320.0),
            PortMeasurement::Empty,
        )],
    );
    assert_eq!(frame.foreground_nodes[0].screen_rect(), card.screen_rect());
    assert_eq!(engine.view().node_size(node), Some(size));
    assert_eq!(engine.view().port_geometry(port), Some(anchor));
    engine.dispatch(&mut store, CanvasInput::PointerCancel, ctx);
    assert_eq!(engine.captured_button(), None);
    let mount = engine.begin_frame(&store, VIEWPORT);
    assert_eq!(
        mount.foreground_nodes[0].screen_rect(),
        resting.foreground_nodes[0].screen_rect()
    );
}

fn size_and_right_port(node: NodeId, size: CanvasSize, port: PortId) -> NodeMeasurement {
    NodeMeasurement::new(
        node,
        size,
        PortMeasurement::Measured(vec![MeasuredPort {
            id: port,
            rect_in_node: CanvasRect::new(
                CanvasPoint::new(size.width - 10.0, 30.0),
                CanvasSize::new(10.0, 10.0),
            ),
            side: HandlePosition::Right,
        }]),
    )
}

#[test]
fn source_revision_change_invalidates_a_pending_mount_and_archived_hits() {
    let mut graph: Graph<()> = Graph::new();
    let old_pos = CanvasPoint::new(100.0, 100.0);
    let new_pos = CanvasPoint::new(440.0, 300.0);
    let node = graph.add_node(Node::new("card", old_pos, ()));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    let mount = engine.begin_frame(&store, VIEWPORT);
    let frame = engine.finish_frame(&store, mount, []);
    let mount = engine.begin_frame(&store, VIEWPORT);
    let old_point = ViewPoint::new(150.0, 130.0);
    assert_eq!(
        frame.hit_plan.pick(engine.view(), &store, old_point),
        HitTarget::Node(node)
    );

    store
        .transaction(|tx| tx.move_nodes([(node, new_pos)]))
        .unwrap();
    assert_eq!(
        frame.hit_plan.pick(engine.view(), &store, old_point),
        HitTarget::Background
    );
    let moved = engine.finish_frame(
        &store,
        mount,
        [NodeMeasurement::new(
            node,
            CanvasSize::new(480.0, 320.0),
            PortMeasurement::Empty,
        )],
    );
    assert_eq!(
        moved.foreground_nodes[0].screen_top_left,
        ViewPoint::new(new_pos.x, new_pos.y)
    );
    assert_eq!(engine.view().node_size(node), None);
}

#[test]
fn outside_connect_handles_and_overlays_bridge_hover_without_picking_the_gap() {
    let mut graph: Graph<()> = Graph::new();
    let node = graph.add_node(
        Node::new("card", CanvasPoint::new(250.0, 200.0), ())
            .with_fixed_size(CanvasSize::new(160.0, 100.0)),
    );
    let mut store = GraphStore::new(graph);
    let mut profile = jellyflow::CanvasProfile::default();
    profile.connection.node_connect_handle_visibility =
        jellyflow::NodeConnectHandleVisibility::HoveredOrSelected;
    let mut engine = CanvasEngine::new(profile);
    engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(ViewPoint::new(330.0, 230.0), 1.0)),
        InputContext::default(),
    );
    let mount = engine.begin_frame(&store, VIEWPORT);
    let frame = engine.finish_frame(&store, mount, []);
    let (_, card) = frame.hovered_node_rect.unwrap();
    assert_eq!(frame.connect_handles().len(), 4);
    let sides = [
        HandlePosition::Top,
        HandlePosition::Right,
        HandlePosition::Bottom,
        HandlePosition::Left,
    ];
    for (handle, side) in frame.connect_handles().iter().zip(sides) {
        assert_eq!(handle.side, side);
        assert_eq!(handle.node, node);
        assert_eq!(
            frame
                .hit_plan
                .pick(engine.view(), &store, handle.screen_pos),
            HitTarget::Connect(node, side)
        );
    }
    let offset = engine.profile().connection.node_connect_handle_offset_px;
    assert_eq!(
        frame.connect_handles()[0].screen_pos,
        ViewPoint::new(330.0, card.origin.y - offset)
    );
    let gap = ViewPoint::new(330.0, card.origin.y - 4.0);
    let hit = frame.hit_plan.pick(engine.view(), &store, gap);
    assert_eq!(hit, HitTarget::Background);
    assert_eq!(frame.hit_plan.hover_owner(&store, gap, hit), Some(node));
    engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(gap, 1.1)),
        InputContext::default(),
    );
    assert_eq!(engine.presentation(&store).hovered_node, Some(node));

    let overlay = OverlayId::new(41);
    let overlay_rect = ViewRect::new(ViewPoint::new(275.0, 166.0), ViewSize::new(42.0, 26.0));
    engine.register_overlay(overlay, overlay_rect, Some((node, card)));
    let plan = engine.hit_plan().unwrap();
    let gap = ViewPoint::new(290.0, 196.0);
    let hit = plan.pick(engine.view(), &store, gap);
    assert_eq!(hit, HitTarget::Background);
    assert_eq!(plan.hover_owner(&store, gap, hit), Some(node));
    let control = ViewPoint::new(290.0, 180.0);
    let hit = plan.pick(engine.view(), &store, control);
    assert_eq!(hit, HitTarget::Overlay(overlay));
    assert_eq!(plan.hover_owner(&store, control, hit), Some(node));
    for (time, point) in [(1.2, gap), (1.3, control)] {
        engine.dispatch(
            &mut store,
            CanvasInput::PointerMove(pointer(point, time)),
            InputContext::default(),
        );
        assert_eq!(engine.presentation(&store).hovered_node, Some(node));
    }
}

#[test]
fn hover_keeps_card_chrome_across_gaps_inside_a_frame() {
    let mut graph: Graph = Graph::new();
    let backdrop = graph.add_node(
        Node::new("frame", CanvasPoint::new(100.0, 100.0), ())
            .with_fixed_size(CanvasSize::new(520.0, 360.0))
            .with_is_container(true)
            .with_z_index(-1),
    );
    let card = graph.add_node(
        Node::new("card", CanvasPoint::new(250.0, 200.0), ())
            .with_fixed_size(CanvasSize::new(160.0, 100.0))
            .with_container(backdrop),
    );
    let mut store = GraphStore::new(graph);
    let mut profile = jellyflow::CanvasProfile::default();
    profile.connection.node_connect_handle_visibility =
        jellyflow::NodeConnectHandleVisibility::HoveredOrSelected;
    let mut engine = CanvasEngine::new(profile);
    let center = ViewPoint::new(330.0, 250.0);
    let mut time = 1.0;
    for (side, gap) in [
        (HandlePosition::Top, ViewPoint::new(330.0, 196.0)),
        (HandlePosition::Right, ViewPoint::new(414.0, 250.0)),
        (HandlePosition::Bottom, ViewPoint::new(330.0, 304.0)),
        (HandlePosition::Left, ViewPoint::new(246.0, 250.0)),
    ] {
        engine.dispatch(
            &mut store,
            CanvasInput::PointerMove(pointer(center, time)),
            InputContext::default(),
        );
        let mount = engine.begin_frame(&store, VIEWPORT);
        let frame = engine.finish_frame(&store, mount, []);
        let handle = frame
            .connect_handles()
            .iter()
            .find(|handle| handle.side == side)
            .unwrap();
        assert_eq!(
            frame.hit_plan.pick(engine.view(), &store, gap),
            HitTarget::Node(backdrop)
        );
        for point in [gap, handle.screen_pos] {
            time += 0.1;
            engine.dispatch(
                &mut store,
                CanvasInput::PointerMove(pointer(point, time)),
                InputContext::default(),
            );
            assert_eq!(engine.presentation(&store).hovered_node, Some(card));
        }
    }
    let mount = engine.begin_frame(&store, VIEWPORT);
    let frame = engine.finish_frame(&store, mount, []);
    let (_, rect) = frame.hovered_node_rect.unwrap();
    let overlay = OverlayId::new(42);
    engine.register_overlay(
        overlay,
        ViewRect::new(ViewPoint::new(275.0, 162.0), ViewSize::new(40.0, 26.0)),
        Some((card, rect)),
    );
    let plan = engine.hit_plan().unwrap().clone();
    for (point, hit) in [
        (ViewPoint::new(290.0, 194.0), HitTarget::Node(backdrop)),
        (ViewPoint::new(290.0, 180.0), HitTarget::Overlay(overlay)),
    ] {
        assert_eq!(plan.pick(engine.view(), &store, point), hit);
        time += 0.1;
        engine.dispatch(
            &mut store,
            CanvasInput::PointerMove(pointer(point, time)),
            InputContext::default(),
        );
        assert_eq!(engine.presentation(&store).hovered_node, Some(card));
    }
}

#[test]
fn outside_handle_click_cancels_and_drag_uses_a_node_side_and_the_validator() {
    let mut graph: Graph<()> = Graph::new();
    let size = CanvasSize::new(160.0, 100.0);
    let from =
        graph.add_node(Node::new("from", CanvasPoint::new(180.0, 200.0), ()).with_fixed_size(size));
    let to =
        graph.add_node(Node::new("to", CanvasPoint::new(540.0, 200.0), ()).with_fixed_size(size));
    let blocked = graph
        .add_node(Node::new("blocked", CanvasPoint::new(540.0, 410.0), ()).with_fixed_size(size));
    let mut store = GraphStore::new(graph).with_connection_validator(move |_, _, target, _| {
        if target.node == blocked {
            Err("Blocked by the host".into())
        } else {
            Ok(())
        }
    });
    let mut profile = jellyflow::CanvasProfile::default();
    profile.connection.node_connect_handle_visibility =
        jellyflow::NodeConnectHandleVisibility::HoveredOrSelected;
    let mut engine = CanvasEngine::new(profile);
    engine.select_node(&store, Some(from));
    let mount = engine.begin_frame(&store, VIEWPORT);
    let frame = engine.finish_frame(&store, mount, []);
    let handle = frame
        .connect_handles()
        .iter()
        .find(|handle| handle.side == HandlePosition::Right)
        .unwrap()
        .screen_pos;
    let empty = ViewPoint::new(460.0, 130.0);
    let invalid_target = ViewPoint::new(600.0, 450.0);
    let valid_target = ViewPoint::new(600.0, 240.0);
    for (time, end, drag) in [
        (1.0, handle, false),
        (2.0, empty, true),
        (3.0, invalid_target, true),
        (4.0, valid_target, true),
    ] {
        engine.dispatch(
            &mut store,
            CanvasInput::PointerDown(pointer(handle, time)),
            InputContext::default(),
        );
        assert_eq!(engine.captured_button(), Some(PointerButton::Left));
        if drag {
            engine.dispatch(
                &mut store,
                CanvasInput::PointerMove(pointer(end, time + 0.1)),
                InputContext::default(),
            );
        }
        if end == invalid_target {
            let preview = engine.presentation(&store).connection_preview.unwrap();
            assert!(
                matches!(preview.target, Some((endpoint, ConnectionDecision::Rejected(ConnectionRejection::Custom(_)))) if endpoint.node == blocked)
            );
        }
        let effects = engine.dispatch(
            &mut store,
            CanvasInput::PointerUp(pointer(end, time + 0.2)),
            InputContext::default(),
        );
        assert!(engine.presentation(&store).connection_preview.is_none());
        assert_eq!(engine.captured_button(), None);
        if end == valid_target {
            assert!(matches!(
                effects.last_apply_outcome().cloned(),
                Some(ApplyOutcome::Applied(_))
            ));
            let edge = store.graph().edges.values().next().unwrap();
            assert_eq!(
                (edge.source, edge.target, edge.kind),
                (from, to, EdgeKind::Reference)
            );
            assert_eq!(
                edge.source_anchor,
                EdgeAnchor::Floating(jellyflow::FloatingStrategy::NearestSide)
            );
            // Opt-in PinHandleSide preserves the exact clicked side.
            let mut pinned_profile = *engine.profile();
            pinned_profile.connection.node_connect_anchor_mode =
                jellyflow::NodeConnectAnchorMode::PinHandleSide;
            assert_eq!(
                pinned_profile
                    .connection
                    .resolve_node_handle_anchor(HandlePosition::Right, EdgeKind::Reference),
                EdgeAnchor::side(HandlePosition::Right)
            );
        } else {
            if end == invalid_target {
                assert!(matches!(
                    effects.last_apply_outcome().cloned(),
                    Some(ApplyOutcome::Rejected(CommitError::ConnectionRejected(_)))
                ));
                assert!(matches!(
                    effects.events.as_slice(),
                    [CanvasEvent::MutationRejected(
                        CommitError::ConnectionRejected(_)
                    )]
                ));
            } else {
                assert!(effects.last_apply_outcome().cloned().is_none());
                assert!(effects.events.is_empty());
            }
            assert!(store.graph().edges.is_empty());
        }
    }
}

#[test]
fn minimap_paint_reuses_the_projection_frozen_at_pointer_down() {
    let mut graph: Graph<()> = Graph::new();
    graph.add_node(Node::new("card", CanvasPoint::new(240.0, 180.0), ()));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    let mount = engine.begin_frame(&store, VIEWPORT);
    let frame = engine.finish_frame(&store, mount, []);
    let projection = frame.minimap_projection.unwrap();
    let panel = projection.panel_rect;
    let context = InputContext::default();
    let start = ViewPoint::new(panel.origin.x + 18.0, panel.origin.y + 18.0);
    assert_eq!(
        frame.hit_plan.pick(engine.view(), &store, start),
        HitTarget::MiniMap
    );
    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(start, 1.0)),
        context,
    );
    assert_eq!(engine.captured_button(), Some(PointerButton::Left));
    let moved = engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(
            ViewPoint::new(panel.origin.x - 80.0, panel.origin.y - 86.0),
            2.0,
        )),
        context,
    );
    assert!(
        moved
            .events
            .iter()
            .any(|event| matches!(event, CanvasEvent::ViewportChanged { .. }))
    );
    let mount = engine.begin_frame(&store, VIEWPORT);
    let during = engine.finish_frame(&store, mount, []);
    assert_eq!(during.minimap_projection, Some(projection));
    engine.dispatch(&mut store, CanvasInput::PointerCancel, context);
    assert_eq!(engine.captured_button(), None);
    let mount = engine.begin_frame(&store, VIEWPORT);
    let after = engine.finish_frame(&store, mount, []);
    assert_ne!(after.minimap_projection, Some(projection));
}

#[test]
fn host_minimap_rect_replaces_the_default_hit_area_and_freezes_its_projection() {
    let mut graph: Graph<()> = Graph::new();
    graph.add_node(Node::new("card", CanvasPoint::new(240.0, 180.0), ()));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    let mount = engine.begin_frame(&store, VIEWPORT);
    let frame = engine.finish_frame(&store, mount, []);
    let default = frame.minimap_projection.unwrap();
    let panel = ViewRect::new(ViewPoint::new(20.0, 40.0), ViewSize::new(150.0, 96.0));
    let mut context = InputContext::default();
    context.minimap_rect = Some(panel);

    let old_panel = default.panel_rect.origin;
    let old_hit = ViewPoint::new(old_panel.x + 12.0, old_panel.y + 12.0);
    let down = engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(old_hit, 1.0)),
        context,
    );
    assert!(down.events.is_empty());
    engine.dispatch(&mut store, CanvasInput::PointerCancel, context);

    let start = ViewPoint::new(64.0, 70.0);
    let down = engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(start, 2.0)),
        context,
    );
    assert_eq!(
        down.capture,
        PointerCaptureEffect::Capture(PointerButton::Left)
    );
    assert!(matches!(
        down.events.as_slice(),
        [CanvasEvent::ViewportChanged { .. }]
    ));
    let mount = engine.begin_frame(&store, VIEWPORT);
    let during = engine.finish_frame(&store, mount, []);
    assert_eq!(
        during.minimap_projection,
        MiniMapProjection::build(default.world, panel, 8.0)
    );
    assert_eq!(
        during.hit_plan.pick(engine.view(), &store, start),
        HitTarget::MiniMap
    );
    let released = engine.dispatch(
        &mut store,
        CanvasInput::PointerUp(pointer(start, 2.1)),
        context,
    );
    assert_eq!(released.capture, PointerCaptureEffect::Release);
}

#[test]
fn finishing_a_superseded_mount_does_not_consume_the_current_mount() {
    let mut graph: Graph<()> = Graph::new();
    let node = graph.add_node(Node::new("auto", CanvasPoint::new(100.0, 100.0), ()));
    let store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    let old = engine.begin_frame(&store, VIEWPORT);
    let current = engine.begin_frame(&store, VIEWPORT);
    let current_rev = current.frame_rev();
    let stale = NodeMeasurement::new(node, CanvasSize::new(400.0, 220.0), PortMeasurement::Empty);
    let fallback = engine.finish_frame(&store, old, [stale]);
    assert_eq!(fallback.frame_rev, current_rev);
    assert_eq!(engine.view().node_size(node), None);

    let size = CanvasSize::new(180.0, 100.0);
    let measured = NodeMeasurement::new(node, size, PortMeasurement::Empty);
    let frame = engine.finish_frame(&store, current, [measured]);
    assert_eq!(frame.frame_rev, current_rev);
    assert_eq!(engine.view().node_size(node), Some(size));
    assert_eq!(
        frame.foreground_nodes[0].screen_size,
        ViewSize::new(size.width, size.height)
    );
}

#[test]
fn exact_offscreen_queries_ignore_overscan_and_restore_content_from_a_gap() {
    let mut view = CanvasView::new();
    let mut graph: Graph<()> = Graph::new();
    let rect = ViewRect::new(ViewPoint::default(), VIEWPORT);
    view.sync_graph(&graph);
    assert!(!view.has_visible_nodes(rect));
    assert!(!view.is_content_offscreen(rect));

    let overscan = graph.add_node(Node::new("overscan", CanvasPoint::new(940.0, 30.0), ()));
    view.sync_graph(&graph);
    assert_eq!(view.visible_nodes(&graph, rect, 128.0), vec![overscan]);
    assert!(view.is_content_offscreen(rect));

    let mut graph: Graph<()> = Graph::new();
    graph.add_node(Node::new("west", CanvasPoint::new(-20_000.0, -50.0), ()));
    graph.add_node(Node::new("east", CanvasPoint::new(20_000.0, 0.0), ()));
    view.sync_graph(&graph);
    assert!(view.is_content_offscreen(rect));
    assert!(view.has_visible_nodes(ViewRect::new(ViewPoint::new(-20_050.0, -90.0), VIEWPORT)));

    let mut engine = CanvasEngine::default();
    engine.sync(&graph);
    assert!(engine.is_content_offscreen(VIEWPORT));
    assert!(engine.back_to_content(&graph, VIEWPORT, 20.0, None));
    assert!(engine.has_visible_nodes(VIEWPORT));
    assert!(!engine.is_content_offscreen(VIEWPORT));
}

#[test]
fn offscreen_queries_follow_live_nodes_before_paint() {
    let inside = CanvasPoint::new(90.0, 60.0);
    let outside = CanvasPoint::new(2_000.0, 60.0);
    for (canonical, live) in [(inside, outside), (outside, inside)] {
        let mut graph: Graph<()> = Graph::new();
        let node = graph.add_node(Node::new("animated", canonical, ()));
        let store = GraphStore::new(graph);
        let mut engine = CanvasEngine::default();
        engine.sync(&store);
        assert_eq!(engine.has_visible_nodes(VIEWPORT), canonical == inside);

        let mut before = LayoutSnapshot::default();
        before.positions.insert(node, live);
        assert!(engine.animate_layout_from_rect_snapshot(&before, &store));
        assert_eq!(engine.has_visible_nodes(VIEWPORT), live == inside);
        assert_eq!(engine.is_content_offscreen(VIEWPORT), live == outside);
    }
}

#[test]
fn spatial_predicate_short_circuits_and_sync_delta_indexes_additions() {
    let mut index = HierarchicalSpatialIndex::default();
    let rect = CanvasRect::new(
        CanvasPoint::new(-800.0, -300.0),
        CanvasSize::new(1600.0, 600.0),
    );
    index.upsert(1, rect);
    index.upsert(2, rect);
    let mut visits = 0;
    assert!(index.any_in_rect(rect, |_| {
        visits += 1;
        true
    }));
    assert_eq!(visits, 1);
    assert!(!index.any_in_rect(rect, |_| false));

    let mut graph: Graph<()> = Graph::new();
    let mut view = CanvasView::new();
    view.sync_graph(&graph);
    let add = |graph: &mut Graph<()>, x| -> NodeId {
        graph.add_node(Node::new("card", CanvasPoint::new(x, 80.0), ()))
    };
    let first = add(&mut graph, 40.0);
    let second = add(&mut graph, 350.0);
    let mut delta = GraphDelta::default();
    delta.added_nodes = vec![first, second];
    view.sync_delta(&graph, &delta);
    assert!(view.has_visible_nodes(ViewRect::new(ViewPoint::default(), VIEWPORT)));
    assert_eq!(view.draw_order().len(), 2);
    let edge = graph.add_edge(Edge::between_nodes(first, second));
    let mut delta = GraphDelta::default();
    delta.added_edges.push(edge);
    view.sync_delta(&graph, &delta);
    view.refresh_routes(&graph);
    assert!(view.edge_route(edge).is_some());
}

#[test]
fn invalid_zoom_limits_and_animations_share_safe_viewport_constraints() {
    let sorted = ZoomRange::new(4.0, 0.25);
    assert_eq!((sorted.min(), sorted.max()), (0.25, 4.0));
    assert_eq!(ZoomRange::new(f32::NAN, 3.0), ZoomRange::default());
    assert_eq!(ZoomRange::new(-1.0, f32::INFINITY), ZoomRange::default());
    assert_eq!(sorted.clamp(f32::NAN), 1.0);

    let mut store: GraphStore<()> = GraphStore::new(Graph::new());
    let mut engine = CanvasEngine::default();
    let mut profile = *engine.profile();
    profile.camera.zoom_range = sorted;
    profile.camera.constraints = ViewportConstraints::with_translate_extent(
        VIEWPORT,
        CanvasRect::new(CanvasPoint::default(), CanvasSize::new(1500.0, 1200.0)),
    );
    engine.set_profile(profile);
    engine.begin_frame(&store, VIEWPORT);
    let from = engine.viewport();
    let target = ViewportTransform::new(CanvasPoint::new(700.0, -7200.0), 0.01).unwrap();
    engine.set_viewport(target);
    let immediate = engine.viewport();
    assert_eq!(immediate.zoom, sorted.min());
    assert_ne!(immediate.pan, target.pan);
    engine.set_viewport(from);
    engine.animate_viewport_to(target, ViewportTransition::FAST);
    assert_eq!(engine.viewport_destination(), immediate);
    for _ in 0..4 {
        engine.dispatch(
            &mut store,
            CanvasInput::Tick { dt_secs: 0.05 },
            InputContext::default(),
        );
    }
    assert_eq!(engine.viewport(), immediate);
    assert!(!engine.needs_tick());
}
