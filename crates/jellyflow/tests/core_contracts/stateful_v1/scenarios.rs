use jellyflow::GraphSource as _;
use jellyflow::{
    ApplyOutcome, CanvasEngine, CanvasEvent, CanvasInput, CanvasPoint, CanvasProfile, CanvasSize,
    CommitError, DropCommitOutcome, DropIntent, DropMergeMode, Edge, EdgeId, EdgeKind, EdgeRoute,
    EmptyWireDropPolicy, ExternalDragInput, Graph, GraphChange, GraphDelta, GraphId, GraphPolicy,
    GraphStore, HitTarget, LogicalKey, MiniMapOptions, ModifiersState, Node, NodeId, PointerButton,
    PointerCaptureEffect, Port, PortDirection, ResizeHandle, Selection, SelectionMode, ToolMode,
    ViewPoint, ViewSize, ViewportTransform, ViewportTransition, build_minimap_scene,
};

use super::support::{
    ObservedSource, VIEWPORT, applied, card, drag_move, frame, input_context, key, pointer, press,
    release, resize_handle_pos, start_drag, tick,
};

use super::view_sync::assert_delta_parity;

#[test]
fn five_thousand_nodes_combine_typing_subtree_drag_minimap_and_animation() {
    const COLUMNS: u64 = 50;
    const ROWS: u64 = 100;
    let mut graph: Graph<String> = Graph::with_id(GraphId::from_u64(5000));
    for column in 0..COLUMNS {
        let base = column * ROWS + 1;
        let x = column as f32 * 260.0 + 80.0;
        let root = graph.add_node(
            Node::new("root", CanvasPoint::new(x, 120.0), String::new())
                .with_id(NodeId::from_u64(base))
                .with_fixed_size(CanvasSize::new(80.0, 40.0)),
        );
        for row in 1..ROWS {
            let child = graph.add_node(
                Node::new(
                    "card",
                    CanvasPoint::new(x + 110.0, 120.0 + (row - 1) as f32 * 64.0),
                    String::new(),
                )
                .with_id(NodeId::from_u64(base + row))
                .with_fixed_size(CanvasSize::new(80.0, 40.0))
                .with_branch_parent(root, row as i64),
            );
            graph.add_edge(
                Edge::between_nodes(root, child)
                    .with_id(EdgeId::from_u64(base + row))
                    .with_kind(EdgeKind::Structural)
                    .with_route(EdgeRoute::mindmap_branch()),
            );
        }
    }
    let mut store = GraphStore::new(graph);
    let root = NodeId::from_u64(1);
    let next_root = NodeId::from_u64(101);
    assert_eq!(store.graph().nodes.len(), 5_000);
    assert_eq!(store.graph().edges.len(), 4_950);
    let mut profile = CanvasProfile::mindmap();
    profile.gestures.alignment_snap_px = None;
    profile.scene.minimap.size = ViewSize::new(180.0, 160.0);
    let mut engine = CanvasEngine::new(profile);

    let observed = ObservedSource::new(&store);
    engine.sync(&observed);
    assert!(observed.topology_reads.get() > 0);
    let revisions = store.revisions();
    for _ in 0..200 {
        store
            .update_node_data_coalesced(root, "typing", |text| text.push('x'))
            .unwrap();
        let observed = ObservedSource::new(&store);
        engine.sync(&observed);
        assert_eq!(observed.topology_reads.get(), 0);
    }
    assert_eq!(store.revisions().spatial_key(), revisions.spatial_key());
    assert!(store.revisions().content > revisions.content);

    let gap = ViewPoint::new(490.0, 172.0);
    start_drag(&mut engine, &mut store, ViewPoint::new(120.0, 140.0));
    for y in [165.0, 174.0, 168.0, gap.y] {
        drag_move(&mut engine, &mut store, ViewPoint::new(gap.x, y));
        assert!(
            matches!(engine.presentation(&store).drop_preview.unwrap().intent,
            DropIntent::InsertSibling { parent: Some(parent), .. } if parent == next_root)
        );
    }
    let layout = frame(&mut engine, &store, VIEWPORT);
    let presentation = layout.presentation;
    assert_eq!(presentation.dragging_nodes.len(), ROWS as usize);
    assert!(layout.foreground_nodes.iter().any(|item| item.id == root));
    assert!(layout.foreground_nodes.len() < 100);

    let projection = layout.minimap_projection.unwrap();
    let mut minimap_options = MiniMapOptions::default();
    minimap_options.max_edges = Some(64);
    let minimap = build_minimap_scene(
        &store,
        engine.view(),
        &presentation,
        VIEWPORT,
        projection,
        minimap_options,
    );
    assert_eq!(minimap.nodes.len(), 5_000);
    assert_eq!(minimap.edges.len(), 64);
    let live_rect = engine
        .view()
        .node_rect(&store, root)
        .unwrap()
        .translated(presentation.drag_delta)
        .unwrap();
    assert_eq!(
        minimap
            .nodes
            .iter()
            .find(|item| item.node == root)
            .unwrap()
            .rect,
        projection.canvas_rect_to_minimap(live_rect)
    );

    let before = engine.capture_layout_snapshot(&store);
    let receipt = applied(
        release(&mut engine, &mut store, gap)
            .last_apply_outcome()
            .cloned()
            .unwrap(),
    );
    assert!(
        (1..=ROWS)
            .map(NodeId::from_u64)
            .all(|id| receipt.delta.dirty_nodes.contains(&id))
    );
    assert!(receipt.delta.hierarchy_changed);
    assert_eq!(store.node(root).unwrap().branch_parent, Some(next_root));
    assert_eq!(
        &engine.view().branch_children(Some(next_root))[..3],
        [NodeId::from_u64(102), root, NodeId::from_u64(103)]
    );
    assert!(engine.animate_layout_from(&before, &store));
    let target = ViewportTransform::new(CanvasPoint::new(-140.0, -25.0), 0.8).unwrap();
    assert!(
        engine
            .animate_viewport_to(target, ViewportTransition::FAST)
            .needs_tick
    );
    assert_eq!(engine.viewport_destination(), target);
    assert_ne!(engine.viewport(), target);
    assert!(
        engine
            .presentation(&store)
            .node_visual_overrides
            .contains_key(&root)
    );
    for _ in 0..120 {
        if !engine.needs_tick() {
            break;
        }
        tick(&mut engine, &mut store, 1.0 / 60.0);
    }
    assert_eq!(engine.viewport(), target);
    assert!(engine.presentation(&store).node_visual_overrides.is_empty());
    assert!(!engine.needs_tick());
    let idle = tick(&mut engine, &mut store, 1.0 / 60.0);
    assert!(!idle.needs_tick && !idle.redraw);
}

#[test]
fn seeded_gestures_and_graph_deltas_keep_engine_and_store_consistent() {
    fn gesture_events(effects: &jellyflow::CanvasEffects) -> &[CanvasEvent] {
        match effects.events.as_slice() {
            [events @ .., CanvasEvent::ViewportSettled(_)] => events,
            events => events,
        }
    }
    #[derive(Clone, Copy)]
    enum Step {
        Tool(ToolMode),
        ExternalDrop(bool),
        ResizeEscape,
        StaleDrop,
        Move,
        Reparent,
        AddDelete,
    }

    let mut graph: Graph = Graph::with_id(GraphId::from_u64(2));
    let a = graph.add_node(card(20, 150.0, 140.0).with_resizable(true));
    let b = graph.add_node(card(21, 480.0, 140.0));
    let child = graph.add_node(card(22, 330.0, 360.0).with_branch_parent(a, 0));
    let output = graph.add_port(Port::new(a, "out", PortDirection::Out));
    let input = graph.add_port(Port::new(b, "in", PortDirection::In));
    graph.add_edge(
        Edge::between_nodes(child, b)
            .with_kind(EdgeKind::Reference)
            .with_id(EdgeId::from_u64(1)),
    );
    let mut store = GraphStore::new(graph).with_policy(GraphPolicy::default().with_resizable(true));
    let mut profile = CanvasProfile::mindmap();
    profile.gestures.alignment_snap_px = None;
    profile.drop.merge_mode = DropMergeMode::CenterZone;
    profile.connection.empty_wire_drop = EmptyWireDropPolicy::EmitWireDrop;
    let mut engine = CanvasEngine::new(profile);
    engine.sync(&store);
    let mut steps = [
        Step::Tool(ToolMode::Select),
        Step::Tool(ToolMode::Hand),
        Step::Tool(ToolMode::Connect),
        Step::Tool(ToolMode::Lasso),
        Step::Tool(ToolMode::Cut),
        Step::Tool(ToolMode::Passthrough),
        Step::ExternalDrop(true),
        Step::ExternalDrop(false),
        Step::ResizeEscape,
        Step::StaleDrop,
        Step::Move,
        Step::Reparent,
        Step::AddDelete,
    ];
    let mut seed = 0x3cc2_4daf_1b28_2973_u64;
    for round in 0..8 {
        for index in (1..steps.len()).rev() {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            steps.swap(index, (seed >> 32) as usize % (index + 1));
        }
        let jitter = ((seed >> 32) % 10) as f32 + 6.0;
        for step in steps {
            let rect = engine.view().node_rect(&store, a).unwrap();
            let viewport = engine.viewport();
            let start = viewport
                .screen_point_for_canvas(rect.center().unwrap())
                .unwrap();
            let target = viewport
                .screen_point_for_canvas(CanvasPoint::new(520.0, 160.0))
                .unwrap();
            let shifted = ViewPoint::new(start.x, start.y + 90.0 + jitter);
            let before = engine.view().save_state();
            engine.set_tool_mode(ToolMode::Select);
            match step {
                Step::Tool(mode) => {
                    engine.set_tool_mode(mode);
                    match mode {
                        ToolMode::Select => {
                            start_drag(&mut engine, &mut store, start);
                            drag_move(&mut engine, &mut store, shifted);
                            assert!(engine.presentation(&store).dragging_nodes.contains(&a));
                            let mut wrong = pointer(shifted);
                            wrong.button = PointerButton::Right;
                            let wrong_button = engine.dispatch(
                                &mut store,
                                CanvasInput::PointerUp(wrong),
                                input_context(),
                            );
                            assert!(wrong_button.last_apply_outcome().cloned().is_none());
                            assert_eq!(engine.captured_button(), Some(PointerButton::Left));
                            let escape = key(
                                &mut engine,
                                &mut store,
                                LogicalKey::Escape,
                                ModifiersState::default(),
                            );
                            assert_eq!(escape.capture, PointerCaptureEffect::Release);
                            assert!(
                                escape.last_apply_outcome().cloned().is_none()
                                    && release(&mut engine, &mut store, shifted)
                                        .last_apply_outcome()
                                        .cloned()
                                        .is_none()
                            );
                        }
                        ToolMode::Hand => {
                            start_drag(&mut engine, &mut store, start);
                            let end = ViewPoint::new(start.x + jitter, start.y - jitter);
                            drag_move(&mut engine, &mut store, end);
                            assert!(
                                release(&mut engine, &mut store, end)
                                    .last_apply_outcome()
                                    .cloned()
                                    .is_none()
                            );
                            assert_ne!(engine.viewport(), viewport);
                            assert_eq!(engine.view().node_rect(&store, a), Some(rect));
                        }
                        ToolMode::Connect => {
                            let use_ports = round % 2 == 0;
                            let (from, to) = if use_ports {
                                engine.set_selection(&store, Selection::default());
                                let plan = frame(&mut engine, &store, VIEWPORT);
                                let port_pos = |port| {
                                    let anchor = engine.view().port_anchor(&store, port).unwrap();
                                    let pos =
                                        viewport.screen_point_for_canvas(anchor.point).unwrap();
                                    assert_eq!(
                                        plan.hit_plan.pick(engine.view(), &store, pos),
                                        HitTarget::Port(port)
                                    );
                                    pos
                                };
                                (port_pos(output), port_pos(input))
                            } else {
                                (start, target)
                            };
                            start_drag(&mut engine, &mut store, from);
                            drag_move(&mut engine, &mut store, to);
                            let wire = engine.presentation(&store).connection_preview.unwrap();
                            let (endpoint, decision) = wire.target.unwrap();
                            assert!(decision.is_allowed());
                            assert_eq!((wire.from.node, endpoint.node), (a, b));
                            assert_eq!(wire.from.anchor.port_id(), use_ports.then_some(output));
                            assert_eq!(endpoint.anchor.port_id(), use_ports.then_some(input));
                            if use_ports {
                                assert_eq!(engine.port_compatibility(&store, input), Some(true));
                                assert_eq!(engine.port_compatibility(&store, output), None);
                            }
                            let receipt = applied(
                                release(&mut engine, &mut store, to)
                                    .last_apply_outcome()
                                    .cloned()
                                    .unwrap(),
                            );
                            let [edge] = receipt.delta.added_edges.as_slice() else {
                                panic!("expected one added wire");
                            };
                            let edge = store.edge(*edge).unwrap();
                            assert_eq!((edge.source, edge.target), (a, b));
                            assert_eq!(
                                (edge.source_anchor, edge.target_anchor),
                                (wire.from.anchor, endpoint.anchor)
                            );
                            assert!(store.undo());
                            engine.sync(&store);

                            let empty = ViewPoint::new(start.x + 150.0, start.y - 62.0);
                            start_drag(&mut engine, &mut store, from);
                            drag_move(&mut engine, &mut store, empty);
                            let dropped = release(&mut engine, &mut store, empty);
                            assert!(
                                matches!(gesture_events(&dropped), [CanvasEvent::WireDropped(wire)]
                                if wire.from.node == a && wire.from.anchor.port_id() == use_ports.then_some(output))
                            );
                            assert!(dropped.last_apply_outcome().cloned().is_none());
                        }
                        ToolMode::Lasso => {
                            let corner = ViewPoint::new(start.x - 55.0, start.y - 35.0);
                            start_drag(&mut engine, &mut store, corner);
                            for (x, y) in
                                [(55.0, -35.0), (55.0, 35.0), (-55.0, 35.0), (-55.0, -35.0)]
                            {
                                drag_move(
                                    &mut engine,
                                    &mut store,
                                    ViewPoint::new(start.x + x, start.y + y),
                                );
                            }
                            assert!(engine.presentation(&store).lasso_polygon.len() >= 4);
                            assert!(
                                release(&mut engine, &mut store, corner)
                                    .last_apply_outcome()
                                    .cloned()
                                    .is_none()
                            );
                            assert!(engine.view().selection().nodes.contains(&a));
                        }
                        ToolMode::Cut => {
                            start_drag(&mut engine, &mut store, start);
                            drag_move(&mut engine, &mut store, shifted);
                            assert!(!engine.presentation(&store).cut_polyline.is_empty());
                            release(&mut engine, &mut store, shifted);
                        }
                        ToolMode::Passthrough => {
                            let ignored = press(&mut engine, &mut store, start);
                            assert_eq!(ignored.capture, PointerCaptureEffect::NoChange);
                            assert!(
                                release(&mut engine, &mut store, shifted)
                                    .last_apply_outcome()
                                    .cloned()
                                    .is_none()
                            );
                            assert_eq!(engine.view().save_state(), before);
                        }
                        _ => {}
                    }
                }
                Step::ExternalDrop(commit) => {
                    let payload = format!("excerpt-{round}");
                    engine.dispatch(
                        &mut store,
                        CanvasInput::ExternalDrag(ExternalDragInput::Enter {
                            payload_id: payload.clone(),
                            sample: pointer(target),
                        }),
                        input_context(),
                    );
                    let motion = engine.dispatch(
                        &mut store,
                        CanvasInput::ExternalDrag(ExternalDragInput::Move(pointer(
                            ViewPoint::new(2.0, 400.0),
                        ))),
                        input_context(),
                    );
                    assert!(motion.needs_tick);
                    let drop = CanvasInput::ExternalDrag(ExternalDragInput::Drop(pointer(start)));
                    if commit {
                        let muted = store.node(a).unwrap().muted;
                        let result = engine.dispatch_with_drop_handler(
                            &mut store,
                            drop,
                            input_context(),
                            |source, _, request| {
                                assert_eq!(
                                    request.preview.intent,
                                    DropIntent::MergeInto { target: a }
                                );
                                assert!(
                                    request.drag_roots.is_empty()
                                        && request.dragging_nodes.is_empty()
                                );
                                assert_eq!(request.external_payload_id.as_ref(), Some(&payload));
                                let mut batch = request.default_batch;
                                assert!(batch.is_empty());
                                batch.changes.push(GraphChange::SetNodesMuted {
                                    nodes: vec![a],
                                    muted: !muted,
                                });
                                DropCommitOutcome::from_apply(
                                    source.apply_change_batch(&batch),
                                    true,
                                )
                            },
                        );
                        assert!(
                            matches!(gesture_events(&result), [CanvasEvent::DropRequested { .. }, CanvasEvent::DropCommitted { preview, drag_roots, dragging_nodes, external_payload_id: Some(id) }]
                            if preview.intent == (DropIntent::MergeInto { target: a }) && drag_roots.is_empty() && dragging_nodes.is_empty() && id == &payload),
                            "{:?}",
                            result.events
                        );
                        assert_eq!(
                            applied(result.last_apply_outcome().cloned().unwrap())
                                .delta
                                .dirty_nodes,
                            [a]
                        );
                        assert_eq!(store.node(a).unwrap().muted, !muted);
                        assert!(store.undo());
                        assert_eq!(store.node(a).unwrap().muted, muted);
                        engine.sync(&store);
                    } else {
                        engine.dispatch(
                            &mut store,
                            CanvasInput::ExternalDrag(ExternalDragInput::Cancel),
                            input_context(),
                        );
                        let result = engine.dispatch(&mut store, drop, input_context());
                        assert!(
                            gesture_events(&result).is_empty()
                                && result.last_apply_outcome().is_none()
                        );
                    }
                }
                Step::ResizeEscape => {
                    engine.select_node(&store, Some(a));
                    let handle = resize_handle_pos(&mut engine, &store, a, ResizeHandle::Right);
                    let end = ViewPoint::new(handle.x + jitter + 80.0, handle.y);
                    start_drag(&mut engine, &mut store, handle);
                    drag_move(&mut engine, &mut store, end);
                    assert!(
                        engine
                            .presentation(&store)
                            .resizing_node
                            .is_some_and(|preview| preview.node == a)
                    );
                    let cancel = key(
                        &mut engine,
                        &mut store,
                        LogicalKey::Escape,
                        ModifiersState::default(),
                    );
                    assert_eq!(cancel.capture, PointerCaptureEffect::Release);
                    assert!(
                        cancel.last_apply_outcome().cloned().is_none()
                            && release(&mut engine, &mut store, end)
                                .last_apply_outcome()
                                .cloned()
                                .is_none()
                    );
                    assert_eq!(engine.view().node_rect(&store, a), Some(rect));
                }
                Step::StaleDrop => {
                    let expected = store.revisions();
                    let original = store.node(a).unwrap().pos;
                    start_drag(&mut engine, &mut store, start);
                    drag_move(&mut engine, &mut store, shifted);
                    let collapsed = store.node(b).unwrap().collapsed;
                    store.set_collapsed(b, !collapsed).unwrap();
                    engine.sync(&store);
                    let actual = store.revisions();
                    let rejected = release(&mut engine, &mut store, shifted);
                    let error = CommitError::StaleRevision {
                        expected_topology: Some(expected.topology),
                        actual_topology: actual.topology,
                        expected_geometry: Some(expected.geometry),
                        actual_geometry: actual.geometry,
                    };
                    assert_eq!(
                        rejected.last_apply_outcome().cloned(),
                        Some(ApplyOutcome::Rejected(error.clone()))
                    );
                    assert_eq!(
                        gesture_events(&rejected),
                        [CanvasEvent::MutationRejected(error)]
                    );
                    assert_eq!(store.revisions(), actual);
                    assert_eq!(store.node(a).unwrap().pos, original);
                    assert_eq!(store.node(b).unwrap().collapsed, !collapsed);
                }
                Step::Move => {
                    let mut incremental = engine.view().clone();
                    let pos = CanvasPoint::new(150.0 + jitter, 140.0 + round as f32);
                    let receipt = applied(
                        engine.command(&mut store, vec![GraphChange::MoveNodes(vec![(a, pos)])]),
                    );
                    assert_eq!(receipt.delta.dirty_nodes, [a]);
                    assert_delta_parity(&mut incremental, &store, before, &receipt.delta);
                    assert_eq!(engine.view().save_state(), incremental.save_state());
                    assert_eq!(
                        engine.view().node_rect(&store, a),
                        incremental.node_rect(&store, a)
                    );
                }
                Step::Reparent => {
                    let mut incremental = engine.view().clone();
                    let parent = if store.node(child).unwrap().branch_parent == Some(a) {
                        b
                    } else {
                        a
                    };
                    let receipt = applied(engine.command(
                        &mut store,
                        vec![GraphChange::ReparentBranch {
                            node: child,
                            parent: Some(parent),
                            sibling_order: 0,
                            side: None,
                        }],
                    ));
                    let mut delta = receipt.delta;
                    assert_eq!(delta.dirty_nodes, [child]);
                    assert!(delta.hierarchy_changed);
                    delta.hierarchy_changed = round % 2 == 0;
                    assert_delta_parity(&mut incremental, &store, before, &delta);
                    assert_eq!(engine.view().save_state(), incremental.save_state());
                    assert_eq!(
                        engine.view().build_outline_projection(),
                        incremental.build_outline_projection()
                    );
                }
                Step::AddDelete => {
                    let mut incremental = engine.view().clone();
                    let temporary = store
                        .add_node(card(1 + round, rect.left(), rect.top()))
                        .unwrap();
                    let mut delta = GraphDelta::default();
                    delta.added_nodes.push(temporary);
                    assert_delta_parity(&mut incremental, &store, before, &delta);
                    engine.sync(&store);
                    assert_eq!(engine.view().save_state(), incremental.save_state());
                    assert_eq!(engine.view().draw_order().last(), Some(&temporary));
                    assert_eq!(engine.view().pick_node(&store, start), Some(temporary));
                    let mut selection = engine.view().selection().clone();
                    selection.select_node(temporary, SelectionMode::Add);
                    engine.set_selection(&store, selection.clone());
                    *incremental.selection_mut() = selection;
                    let before_delete = incremental.save_state();
                    let receipt = applied(engine.command(
                        &mut store,
                        vec![GraphChange::Delete {
                            nodes: vec![temporary],
                            edges: Vec::new(),
                        }],
                    ));
                    assert_eq!(receipt.delta.removed_nodes, [temporary]);
                    assert_delta_parity(&mut incremental, &store, before_delete, &receipt.delta);
                    assert_eq!(engine.view().save_state(), incremental.save_state());
                    assert!(!engine.view().selection().nodes.contains(&temporary));
                }
            }
            let idle = engine.presentation(&store);
            assert!(
                idle.drop_preview.is_none()
                    && idle.resizing_node.is_none()
                    && idle.connection_preview.is_none()
            );
            assert!(idle.dragging_nodes.is_empty() && idle.lasso_polygon.is_empty());
            assert!(engine.captured_button().is_none() && !engine.needs_tick());
            assert!(engine.viewport().is_valid());
        }
    }
}
