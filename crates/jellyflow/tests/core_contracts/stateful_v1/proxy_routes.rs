use jellyflow::GraphSource as _;
use jellyflow::{
    CanvasEngine, CanvasInput, CanvasPoint, CanvasProfile, CanvasSize, CanvasView, Edge, EdgeId,
    EdgeKind, EdgePathAnchor, EdgePathRef, EdgeRoute, FramePlan, Graph, GraphChange, GraphDelta,
    GraphId, GraphPolicy, GraphStore, InteractionPresentation, LayoutSnapshot, LogicalKey,
    ModifiersState, NodeLod, NodeMeasurement, NodeSizing, PathCommand, PointerCaptureEffect,
    PortMeasurement, ResizeHandle, SelectionMode, ViewPoint, ViewSize, ViewportTransform,
};

use super::support::{
    RecordingTarget, VIEWPORT, applied, card, drag_move, frame, input_context, json_roundtrip, key,
    pointer_at, release, resize_handle_pos, select_nodes, start_drag, tick,
};

#[test]
fn delta_refreshes_routes_anchored_to_a_moved_collapsed_proxy() {
    let mut graph: Graph = Graph::new();
    let folded = graph.add_node(card(1, 100.0, 100.0).with_collapsed(true));
    let hidden = graph.add_node(card(2, 250.0, 100.0).with_branch_parent(folded, 0));
    let peer = graph.add_node(card(3, 500.0, 100.0));
    let edge = graph.add_edge(Edge::between_nodes(hidden, peer).with_id(EdgeId::from_u64(1)));
    let mut store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    view.refresh_routes(&store);
    let before = view.edge_route(edge).unwrap().endpoints;
    assert!(view.edge_route(edge).unwrap().proxied);
    view.ensure_content_bounds_cached();

    store
        .move_nodes([(folded, CanvasPoint::new(180.0, 100.0))])
        .unwrap();
    let mut delta = GraphDelta::default();
    delta.dirty_nodes.push(folded);
    view.sync_delta(&store, &delta);
    view.refresh_routes(&store);

    let mut fresh = CanvasView::new();
    fresh.sync_graph(&store);
    fresh.refresh_routes(&store);
    assert_ne!(fresh.edge_route(edge).unwrap().endpoints, before);
    assert_eq!(
        view.edge_route(edge).unwrap().path,
        fresh.edge_route(edge).unwrap().path
    );
    assert_eq!(
        view.content_bounds(&store, false),
        fresh.content_bounds(&store, false)
    );
}

#[test]
fn active_proxy_recovers_without_a_valid_resting_path() {
    let mut graph: Graph = Graph::new();
    let folded = graph.add_node(card(1, -2.0e38, 100.0).with_collapsed(true));
    let hidden = graph.add_node(card(2, 250.0, 100.0).with_branch_parent(folded, 0));
    let peer = graph.add_node(card(3, 2.0e38, 100.0));
    let edge =
        graph.add_edge(Edge::between_nodes(hidden, peer).with_route(EdgeRoute::mindmap_branch()));
    let mut engine = CanvasEngine::default();
    let idle = frame(&mut engine, &graph, VIEWPORT);
    assert!(idle.edge_plan.resting_edges.is_empty());
    assert!(engine.view().edge_route(edge).is_none());

    let mut before = LayoutSnapshot::default();
    before
        .positions
        .insert(folded, CanvasPoint::new(0.0, 100.0));
    assert!(engine.animate_layout_from_rect_snapshot(&before, &graph));
    let paint = frame(&mut engine, &graph, VIEWPORT).edge_plan;
    assert!(matches!(paint.resting_edges.as_slice(), [item]
        if item.authored_edge() == Some(edge) && item.proxied && matches!(&item.path, EdgePathRef::Dynamic(_) if paint.path(item,engine.view()).unwrap().to_owned().is_finite())));
}

#[test]
fn canvas_label_drag_commits_only_when_both_endpoints_move() {
    use jellyflow::EdgeLabelPlacement;

    for both in [false, true] {
        let mut graph: Graph = Graph::new();
        let first = graph.add_node(card(1, 100.0, 100.0));
        let second = graph.add_node(card(2, 600.0, 100.0));
        let center = CanvasPoint::new(360.0, 175.0);
        let edge = graph.add_edge(
            Edge::between_nodes(first, second)
                .with_label_placement(EdgeLabelPlacement::canvas_point(center)),
        );
        let mut store = GraphStore::new(graph);
        let mut profile = CanvasProfile::workflow();
        profile.gestures.alignment_snap_px = None;
        let mut engine = CanvasEngine::new(profile);
        let selected = if both {
            vec![first, second]
        } else {
            vec![first]
        };
        select_nodes(&mut engine, &store, selected);
        start_drag(&mut engine, &mut store, ViewPoint::new(140.0, 120.0));
        let destination = ViewPoint::new(200.0, 205.0);
        drag_move(&mut engine, &mut store, destination);
        let live = engine.presentation(&store);
        let preview = engine
            .view()
            .resolve_edge_if_moved(
                &store,
                &store.edge(edge).unwrap(),
                &live.dragging_nodes.iter().copied().collect(),
                live.drag_delta,
            )
            .unwrap();
        let expected = if both {
            center + live.drag_delta
        } else {
            center
        };
        assert_eq!(preview.path.label.point, expected);
        let receipt = applied(
            release(&mut engine, &mut store, destination)
                .last_apply_outcome()
                .cloned()
                .unwrap(),
        );
        assert_eq!(receipt.delta.dirty_edges.contains(&edge), both);
        assert_eq!(
            store.edge(edge).unwrap().label_placement,
            EdgeLabelPlacement::canvas_point(expected)
        );
        let offset = CanvasPoint::new(12.0, 28.0);
        let mut clipboard = store.copy_subgraph([first, second]);
        let (_, pasted) = store.paste_subgraph(&mut clipboard, offset).unwrap();
        assert_eq!(
            store.edge(pasted[0]).unwrap().label_placement,
            EdgeLabelPlacement::canvas_point(expected + offset)
        );
    }
}

#[test]
fn live_proxy_bends_move_only_when_both_document_endpoints_move() {
    for (carry_descendant, waypointed) in
        [(false, false), (false, true), (true, false), (true, true)]
    {
        let mut graph: Graph = Graph::new();
        let folded = graph.add_node(card(1, 100.0, 100.0).with_collapsed(true));
        let first = graph.add_node(card(2, 240.0, 100.0).with_branch_parent(folded, 0));
        let other = graph.add_node(card(3, 600.0, 200.0));
        let bend = CanvasPoint::new(280.0, 170.0);
        let edge = Edge::between_nodes(first, other).with_kind(EdgeKind::Reference);
        let edge = graph.add_edge(if waypointed {
            edge.with_route(EdgeRoute::polyline())
                .with_waypoints(vec![bend])
        } else {
            edge.with_route(EdgeRoute::orthogonal().with_center(Some(bend)))
        });
        let mut store = GraphStore::new(graph);
        let mut profile = CanvasProfile::spatial_hypertext();
        profile.gestures.carry_branch_subtree = carry_descendant;
        profile.gestures.alignment_snap_px = None;
        let mut engine = CanvasEngine::new(profile);
        select_nodes(&mut engine, &store, [folded, other]);
        start_drag(&mut engine, &mut store, ViewPoint::new(140.0, 120.0));
        let destination = ViewPoint::new(200.0, 205.0);
        drag_move(&mut engine, &mut store, destination);
        let plan = frame(&mut engine, &store, VIEWPORT);
        let presentation = plan.presentation;
        assert_eq!(
            presentation.dragging_nodes.contains(&first),
            carry_descendant
        );
        let item = plan
            .edge_plan
            .resting_edges
            .iter()
            .find(|item| item.authored_edge() == Some(edge))
            .unwrap();
        assert!(item.proxied);
        let preview = plan.edge_plan.path(item, engine.view()).unwrap().to_owned();
        let EdgePathRef::Dynamic(_) = &item.path else {
            panic!("Proxy anchors must move with their displayed nodes");
        };
        assert_eq!(
            preview.sample(EdgePathAnchor::Source).unwrap().point,
            CanvasPoint::new(240.0, 205.0),
        );
        let receipt = applied(
            release(&mut engine, &mut store, destination)
                .last_apply_outcome()
                .cloned()
                .unwrap(),
        );
        assert_eq!(receipt.delta.dirty_edges.contains(&edge), carry_descendant);
        frame(&mut engine, &store, VIEWPORT);
        assert_eq!(preview, engine.view().edge_route(edge).unwrap().path);
        let actual_bend = if carry_descendant {
            bend + presentation.drag_delta
        } else {
            bend
        };
        let persisted = store.edge(edge).unwrap();
        if waypointed {
            assert_eq!(persisted.waypoints.as_ref(), &[actual_bend]);
        } else {
            assert_eq!(persisted.route.center(), Some(actual_bend));
        }
    }
}

#[test]
fn canvas_label_follows_hidden_document_endpoints_without_moving_proxy_nodes() {
    use jellyflow::EdgeLabelPlacement;

    let mut graph: Graph = Graph::new();
    let left = graph.add_node(card(1, 100.0, 100.0).with_collapsed(true));
    let right = graph.add_node(card(2, 600.0, 100.0).with_collapsed(true));
    let first = graph.add_node(card(3, 200.0, 240.0).with_branch_parent(left, 0));
    let second = graph.add_node(card(4, 560.0, 240.0).with_branch_parent(right, 0));
    let center = CanvasPoint::new(320.0, 175.0);
    let edge = graph.add_edge(Edge::reference(first, second).with_label("reference"));
    let mut view = CanvasView::new();
    view.sync_graph(&graph);
    view.refresh_routes(&graph);
    graph.edges.get_mut(&edge).unwrap().label_placement = EdgeLabelPlacement::canvas_point(center);
    view.sync_graph(&graph);
    let mut presentation = InteractionPresentation::default();
    presentation.dragging_nodes.extend([first, second]);
    presentation.drag_delta = CanvasPoint::new(24.0, -18.0);
    let plan = view.build_edge_paint_plan(&graph, VIEWPORT, &presentation);
    let item = &plan.resting_edges[0];
    assert!(item.proxied);
    let path = plan.path(item, &view).unwrap().to_owned();
    let EdgePathRef::Dynamic(_) = &item.path else {
        panic!("Expected a translated canvas label");
    };
    assert_eq!(path.label.point, center + presentation.drag_delta);
    assert_eq!(view.edge_route(edge).unwrap().path.label.point, center);
    graph.edges.get_mut(&edge).unwrap().label_placement = EdgeLabelPlacement::Auto;
    view.sync_graph(&graph);
    let plan = view.build_edge_paint_plan(&graph, VIEWPORT, &presentation);
    assert!(!matches!(
        plan.resting_edges[0].path,
        EdgePathRef::Dynamic(_)
    ));
}

#[test]
fn phase_b_includes_a_live_bend_when_only_the_hidden_document_endpoints_move() {
    let mut graph: Graph = Graph::new();
    let left = graph.add_node(card(1, 1200.0, 100.0).with_collapsed(true));
    let right = graph.add_node(card(2, 1700.0, 100.0).with_collapsed(true));
    let first = graph.add_node(card(3, 1400.0, 240.0).with_branch_parent(left, 0));
    let second = graph.add_node(card(4, 1560.0, 240.0).with_branch_parent(right, 0));
    let bend = CanvasPoint::new(1500.0, 220.0);
    let edge = graph.add_edge(
        Edge::between_nodes(first, second)
            .with_route(EdgeRoute::polyline())
            .with_waypoints(vec![bend]),
    );
    let mut view = CanvasView::new();
    view.sync_graph(&graph);
    let mut presentation = InteractionPresentation::default();
    let idle = view.build_edge_paint_plan(&graph, VIEWPORT, &presentation);
    assert!(idle.resting_edges.is_empty() && idle.elevated_edges.is_empty());
    presentation.dragging_nodes.extend([first, second]);
    presentation.drag_delta = CanvasPoint::new(-900.0, 0.0);
    let plan = view.build_edge_paint_plan(&graph, VIEWPORT, &presentation);
    assert_eq!(plan.resting_edges.len(), 1);
    let item = &plan.resting_edges[0];
    assert_eq!(item.authored_edge(), Some(edge));
    assert!(item.proxied);
    let path = plan.path(item, &view).unwrap().to_owned();
    let EdgePathRef::Dynamic(_) = &item.path else {
        panic!("The moving document endpoints must update the bend");
    };
    assert_eq!(
        path.commands,
        [
            PathCommand::MoveTo(CanvasPoint::new(1280.0, 120.0)),
            PathCommand::LineTo(bend + presentation.drag_delta),
            PathCommand::LineTo(CanvasPoint::new(1700.0, 120.0)),
        ]
    );
}

fn assert_painted_proxies(
    frame: &FramePlan,
    view: &CanvasView,
    expected_anchor: CanvasPoint,
    dynamic: bool,
) {
    let edges: Vec<_> = frame
        .edge_plan
        .resting_edges
        .iter()
        .chain(&frame.edge_plan.elevated_edges)
        .collect();
    assert_eq!(edges.len(), 2);
    for (id, endpoint) in [(1, EdgePathAnchor::Source), (2, EdgePathAnchor::Target)] {
        let item = edges
            .iter()
            .find(|item| item.authored_edge() == Some(EdgeId::from_u64(id)))
            .unwrap();
        assert!(item.proxied);
        assert_eq!(matches!(item.path, EdgePathRef::Dynamic(_)), dynamic);
        let path = frame.edge_plan.path(item, view).unwrap().to_owned();
        assert_eq!(path.sample(endpoint).unwrap().point, expected_anchor);
    }
}

#[test]
fn restored_folded_ancestor_keeps_proxy_edges_live_through_drag_resize_and_animation() {
    let mut graph: Graph = Graph::with_id(GraphId::from_u64(3));
    let focus = graph.add_node(card(1, 100.0, 600.0).with_collapsed(true));
    let folded = graph.add_node(
        card(2, 1200.0, 100.0)
            .with_branch_parent(focus, 0)
            .with_sizing(NodeSizing::fixed_height(40.0))
            .with_resizable(true),
    );
    let first_hidden = graph.add_node(card(3, 1460.0, 100.0).with_branch_parent(folded, 0));
    let second_hidden = graph.add_node(card(4, 1460.0, 180.0).with_branch_parent(folded, 1));
    let peer = graph.add_node(card(5, 1700.0, 100.0).with_branch_parent(focus, 1));
    let outside = graph.add_node(card(6, 1900.0, 220.0));
    graph.add_edge(
        Edge::between_nodes(first_hidden, peer)
            .with_id(EdgeId::from_u64(1))
            .with_kind(EdgeKind::Reference),
    );
    graph.add_edge(
        Edge::between_nodes(peer, second_hidden)
            .with_id(EdgeId::from_u64(2))
            .with_kind(EdgeKind::Reference),
    );
    let policy = GraphPolicy::default().with_resizable(true);
    let mut target =
        RecordingTarget::new(GraphStore::new(json_roundtrip(&graph)).with_policy(policy));
    let mut initial = CanvasView::new();
    initial.sync_graph(&target);
    assert!(initial.set_view_collapsed(&target, focus, Some(false)));
    assert!(initial.set_view_collapsed(&target, folded, Some(true)));
    assert!(initial.set_focus_root(&target, Some(focus)));
    initial
        .selection_mut()
        .select_node(folded, SelectionMode::Replace);
    initial
        .selection_mut()
        .select_edge(EdgeId::from_u64(2), SelectionMode::Add);
    assert!(initial.bring_to_front(folded));
    let state = json_roundtrip(&initial.save_state());
    assert_eq!(state, initial.save_state());
    assert_eq!(state.fold_overrides.get(&focus), Some(&false));
    assert_eq!(state.fold_overrides.get(&folded), Some(&true));
    assert_eq!(state.focus_root, Some(focus));

    let mut profile = CanvasProfile::mindmap();
    profile.gestures.alignment_snap_px = None;
    // This contract exercises strictly monotone motion, including its last subpixel.
    profile.motion.layout = jellyflow::MotionProfile::snappy().layout;
    let mut engine = CanvasEngine::new(profile);
    assert!(engine.restore_view_state(&target, state.clone()).redraw);
    let panned = ViewportTransform::new(CanvasPoint::new(-1100.0, 0.0), 1.0).unwrap();
    let card_center = ViewPoint::new(140.0, 120.0);
    assert_eq!(engine.view().save_state(), state);
    assert!(!engine.view().is_node_effectively_visible(outside));
    assert_eq!(
        engine.view().visible_endpoint_or_proxy(first_hidden),
        Some(folded)
    );
    assert_eq!(engine.view().collapsed_descendant_count(folded), 2);

    let culled = frame(&mut engine, &target, VIEWPORT).edge_plan;
    assert!(culled.resting_edges.is_empty() && culled.elevated_edges.is_empty());
    engine.set_viewport(panned);
    let mount = engine.begin_frame(&target, VIEWPORT);
    let measured_size = CanvasSize::new(140.0, 40.0);
    let measured = engine.finish_frame(
        &target,
        mount,
        [NodeMeasurement::new(
            folded,
            measured_size,
            PortMeasurement::Unreported,
        )],
    );
    assert_eq!(engine.view().node_size(folded), Some(measured_size));
    assert_painted_proxies(
        &measured,
        engine.view(),
        CanvasPoint::new(1340.0, 120.0),
        false,
    );

    let expected_revisions = target.revisions().unwrap();
    start_drag(&mut engine, &mut target, card_center);
    engine.set_viewport(ViewportTransform::default());
    let destination = ViewPoint::new(440.0, 120.0);
    drag_move(&mut engine, &mut target, destination);
    let mount = engine.begin_frame(&target, VIEWPORT);
    let item = mount
        .foreground_nodes
        .iter()
        .find(|item| item.id == folded)
        .unwrap();
    assert!(item.moving && !item.accepts_canonical_measurement());
    let drag = engine.finish_frame(
        &target,
        mount,
        [NodeMeasurement::new(
            folded,
            CanvasSize::new(260.0, 120.0),
            PortMeasurement::Unreported,
        )],
    );
    assert!(drag.presentation.dragging_nodes.contains(&first_hidden));
    assert_eq!(engine.view().node_size(folded), Some(measured_size));
    assert_painted_proxies(&drag, engine.view(), CanvasPoint::new(540.0, 120.0), true);

    let receipt = applied(
        release(&mut engine, &mut target, destination)
            .last_apply_outcome()
            .cloned()
            .unwrap(),
    );
    assert_eq!(
        receipt.delta.dirty_nodes,
        [folded, first_hidden, second_hidden]
    );
    let batch = target.last_batch.as_ref().unwrap();
    assert_eq!(batch.source_id, Some(target.source_id()));
    assert_eq!(
        batch.expected_topology_rev,
        Some(expected_revisions.topology)
    );
    assert_eq!(
        batch.expected_geometry_rev,
        Some(expected_revisions.geometry)
    );
    assert_eq!(target.node(first_hidden).unwrap().pos.x, 660.0);
    let idle = frame(&mut engine, &target, VIEWPORT);
    assert_painted_proxies(&idle, engine.view(), CanvasPoint::new(540.0, 120.0), false);

    applied(engine.command(
        &mut target,
        vec![GraphChange::MoveNodes(vec![(
            folded,
            CanvasPoint::new(1200.0, 100.0),
        )])],
    ));
    engine.set_viewport(panned);
    let handle = resize_handle_pos(&mut engine, &target, folded, ResizeHandle::Right);
    assert_eq!(handle, ViewPoint::new(240.0, 120.0));
    start_drag(&mut engine, &mut target, handle);
    engine.set_viewport(ViewportTransform::default());
    let wide_viewport = ViewSize::new(1600.0, 800.0);
    let sample = pointer_at(ViewPoint::new(1420.0, 120.0), wide_viewport);
    assert!(
        engine
            .dispatch(
                &mut target,
                CanvasInput::PointerMove(sample),
                input_context()
            )
            .redraw
    );
    let mount = engine.begin_frame(&target, wide_viewport);
    let preview_rect = mount.presentation.resizing_node.unwrap().rect;
    let item = mount
        .foreground_nodes
        .iter()
        .find(|item| item.id == folded)
        .unwrap();
    assert_eq!(item.lod, NodeLod::Full);
    assert!(item.resizing);
    assert!(!item.accepts_canonical_measurement());
    let resize = engine.finish_frame(
        &target,
        mount,
        [NodeMeasurement::new(
            folded,
            preview_rect.size,
            PortMeasurement::Unreported,
        )],
    );
    assert_painted_proxies(
        &resize,
        engine.view(),
        CanvasPoint::new(1420.0, 120.0),
        true,
    );
    assert_eq!(engine.view().node_size(folded), Some(measured_size));
    let cancel = key(
        &mut engine,
        &mut target,
        LogicalKey::Escape,
        ModifiersState::default(),
    );
    assert_eq!(cancel.capture, PointerCaptureEffect::Release);
    assert!(cancel.last_apply_outcome().cloned().is_none());
    assert_eq!(
        engine.view().node_rect(&target, folded).unwrap().size.width,
        140.0
    );
    assert!(!engine.needs_tick());

    applied(engine.command(
        &mut target,
        vec![GraphChange::MoveNodes(vec![(
            folded,
            CanvasPoint::new(700.0, 100.0),
        )])],
    ));
    let before = engine.capture_layout_snapshot(&target);
    applied(engine.command(
        &mut target,
        vec![GraphChange::MoveNodes(vec![(
            folded,
            CanvasPoint::new(1350.0, 100.0),
        )])],
    ));
    assert!(engine.animate_layout_from(&before, &target));
    let mut prev_x = 700.0;
    for _ in 0..60 {
        if !engine.needs_tick() {
            break;
        }
        let motion = frame(&mut engine, &target, VIEWPORT);
        let x = motion.presentation.node_visual_overrides[&folded].x;
        assert!((prev_x..1350.0).contains(&x));
        assert_painted_proxies(
            &motion,
            engine.view(),
            CanvasPoint::new(x + 140.0, 120.0),
            true,
        );
        prev_x = x;
        tick(&mut engine, &mut target, 1.0 / 60.0);
    }
    assert!(prev_x > 700.0);
    assert!(!engine.needs_tick());
    let culled = frame(&mut engine, &target, VIEWPORT).edge_plan;
    assert!(culled.resting_edges.is_empty() && culled.elevated_edges.is_empty());
    engine.set_viewport(panned);
    let idle = frame(&mut engine, &target, VIEWPORT);
    assert_painted_proxies(&idle, engine.view(), CanvasPoint::new(1490.0, 120.0), false);
}
