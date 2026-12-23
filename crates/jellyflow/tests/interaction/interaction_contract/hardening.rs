use super::*;
use jellyflow::{
    BranchConnectorStyle, CanvasRect, CanvasView, GraphSource, MeasurementKind, NodeLod,
    PasteOutcome, StoreError, StructuralConnectorMode, ViewportBookmark,
};

fn command() -> ModifiersState {
    ModifiersState::new(false, false, true, false, true)
}

#[cfg(feature = "json")]
#[test]
fn same_document_reloaded_at_revision_zero_invalidates_queries_and_batches() {
    let mut graph: Graph = Graph::new();
    let id = graph.add_node(card(100., 100.));
    let load = |graph: &Graph| {
        GraphStore::<(), (), ()>::from_json(&serde_json::to_string(graph).unwrap()).unwrap()
    };
    let a = load(&graph);
    let mut view = CanvasView::new();
    view.sync_graph(&a);
    assert_eq!(view.pick_node(&a, CARD_POINT), Some(id));
    let batch = ChangeBatch::new(vec![GraphChange::Delete {
        nodes: vec![id],
        edges: vec![],
    }])
    .with_source_id(a.source_id())
    .with_expected_topology_rev(0)
    .with_expected_instance_id(a.instance_id().unwrap());
    graph.nodes.get_mut(&id).unwrap().pos.x = 600.;
    let mut b = load(&graph);
    assert_eq!(a.revisions(), b.revisions());
    view.sync_graph(&b);
    assert_eq!(view.pick_node(&b, CARD_POINT), None);
    assert_eq!(view.pick_node(&b, ViewPoint::new(640., 140.)), Some(id));
    assert_eq!(
        b.apply_change_batch(&batch),
        ApplyOutcome::Rejected(CommitError::StaleInstance)
    );
    let prior = b.instance_id();
    b.reload_graph(graph).unwrap();
    assert_ne!(prior, b.instance_id());
    assert!(b.revisions().geometry > 0 && b.revisions().topology > 0);
}

#[test]
fn restore_filters_colliding_documents_and_invalid_bookmarks() {
    let mut graph: Graph = Graph::new();
    let id = graph.add_node(card(100., 100.));
    let mut view = CanvasView::new();
    view.sync_graph(&graph);
    view.selection_mut().select_node(id, SelectionMode::Replace);
    view.set_view_collapsed(&graph, id, Some(true));
    view.set_focus_root(&graph, Some(id));
    view.save_bookmark("here");
    let mut state = view.save_state();
    assert_eq!(state.source_id, Some(graph.id));
    graph.id = jellyflow::GraphId::new();
    view.restore_state(state.clone(), &graph);
    let reset = view.save_state();
    assert!(
        reset.selection.is_empty()
            && reset.fold_overrides.is_empty()
            && reset.focus_root.is_none()
            && reset.bookmarks.is_empty()
    );
    state.source_id = None;
    let mut bad = ViewportBookmark::new("bad", state.viewport);
    bad.viewport.zoom = f32::NAN;
    state.bookmarks.push(bad.clone());
    state.bookmarks.push(
        ViewportBookmark::new("deleted", state.viewport)
            .with_focus_root(Some(jellyflow::NodeId::new())),
    );
    view.restore_state(state, &graph);
    assert_eq!(view.bookmarks().len(), 1);
    assert!(view.selection().nodes.contains(&id));
    let mut engine = CanvasEngine::default();
    engine.sync(&graph);
    bad.focus_root = Some(id);
    assert!(!engine.restore_bookmark(&graph, &bad, None).redraw);
    assert_eq!(engine.view().focus_root(), None);
    assert!(
        engine
            .restore_bookmark(&graph, &view.bookmarks()[0], None)
            .redraw
    );
    assert_eq!(engine.view().focus_root(), Some(id));
}

#[test]
fn panic_during_maintenance_preserves_adjacency_and_redo() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(100., 100.));
    let b = graph.add_node(card(500., 100.));
    let edge = graph.add_edge(Edge::between_nodes(a, b));
    let mut store = GraphStore::new(graph.clone());
    let destination = CanvasPoint::new(300., 100.);
    store.move_nodes([(a, destination)]).unwrap();
    assert!(store.undo());
    let revisions = store.revisions();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = store.mutate(|g| {
            g.edges.clear();
            g.nodes.clear();
            panic!("abort maintenance");
        });
    }));
    assert!(result.is_err());
    assert_eq!(store.graph(), &graph);
    assert_eq!(store.revisions(), revisions);
    let mut ids = vec![];
    store.for_each_node_edge(a, &mut |e| ids.push(e));
    assert_eq!(ids, [edge]);
    assert!(!store.can_undo() && store.redo());
    assert_eq!(store.graph().nodes[&a].pos, destination);
}

#[test]
fn overflowing_bounds_fail_before_document_or_measurement_mutation() {
    let mut graph: Graph = Graph::new();
    let huge = CanvasSize::new(3e38, 40.);
    let invalid = card(3e38, 0.).with_fixed_size(huge);
    let id = graph.add_node(invalid.clone());
    assert!(graph.validate().is_err());
    graph.nodes.get_mut(&id).unwrap().sizing = NodeSizing::auto();
    let mut store = GraphStore::new(graph);
    assert_eq!(
        store.resize_node(id, NodeSizing::fixed_size(huge)),
        Err(StoreError::InvalidGeometry)
    );
    assert_eq!(
        store.add_node(invalid.with_id(jellyflow::NodeId::new())),
        Err(StoreError::InvalidGeometry)
    );
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    assert!(!view.set_node_geometry(
        &store,
        id,
        CanvasRect::new(CanvasPoint::default(), huge),
        None,
        MeasurementKind::Canonical
    ));
    assert!(view.node_rect(&store, id).unwrap().is_positive_finite());
    let other = store.add_node(card(0., 0.).with_fixed_size(huge)).unwrap();
    assert_eq!(
        store.move_nodes([(other, CanvasPoint::new(3e38, 0.))]),
        Err(StoreError::InvalidGeometry)
    );
}

#[test]
fn explicit_polyline_survives_label_picking_and_knife_beyond_segment_256() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(0., 100.));
    let b = graph.add_node(card(800., 100.));
    let points = (1..=300)
        .map(|i| CanvasPoint::new(160. + i as f32 * 2., 140. + (i % 2) as f32))
        .collect();
    let e = graph.add_edge(
        Edge::between_nodes(a, b)
            .with_route(EdgeRoute::polyline())
            .with_waypoints(points)
            .with_label("path")
            .with_label_progress(0.95),
    );
    graph.validate().unwrap();
    let mut store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    assert_eq!(
        view.pick_edge(&store, ViewPoint::new(720., 140.), 4.),
        Some(e)
    );
    let route = view.edge_route(e).unwrap();
    assert_eq!(route.flattened.segments.len(), 301);
    assert!(route.path.label.point.x > 700.);
    let mut engine = CanvasEngine::default();
    engine.set_tool_mode(ToolMode::Cut);
    frame(&mut engine, &store);
    dispatch(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown(sample(ViewPoint::new(720., 90.), 0.)),
    );
    dispatch(
        &mut engine,
        &mut store,
        CanvasInput::PointerUp(sample(ViewPoint::new(720., 190.), 0.1)),
    );
    assert!(store.edge(e).is_none());
    assert!(store.undo());
}

#[test]
fn clipboard_preserves_branch_bends_and_rejects_dangling_data() {
    for route in [EdgeRoute::orthogonal(), EdgeRoute::smooth_step()] {
        let mut graph: Graph = Graph::new();
        let a = graph.add_node(card(0., 100.));
        let center = CanvasPoint::new(280., 90.);
        let route = route.with_center(Some(center));
        let b = graph.add_node(
            card(500., 100.)
                .with_branch_parent(a, 0)
                .with_branch_connector(BranchConnectorStyle::new().with_route(route)),
        );
        let out = graph.add_port(Port::new(a, "out", PortDirection::Out));
        let input = graph.add_port(Port::new(b, "in", PortDirection::In));
        graph.add_edge(Edge::between_ports(a, out, b, input).with_route(route));
        let mut store = GraphStore::new(graph);
        let offset = CanvasPoint::new(31., 42.);
        let mut clip = store.copy_subgraph([a, b]);
        clip.ports.clear();
        assert!(matches!(
            store.paste_subgraph(&mut clip, offset),
            Err(StoreError::MissingPort(_))
        ));
        let mut clip = store.copy_subgraph([a, b]);
        clip.edges[0].target = jellyflow::NodeId::new();
        assert!(matches!(
            store.paste_subgraph(&mut clip, offset),
            Err(StoreError::MissingNode(_))
        ));
        assert!(!store.can_undo());
        let (nodes, edges) = store.duplicate_nodes([a, b], offset).unwrap();
        let child = nodes
            .into_iter()
            .find(|id| store.graph().nodes[id].branch_parent.is_some())
            .unwrap();
        assert!(store.undo() && store.redo());
        let translated = store.graph().nodes[&child]
            .branch_connector
            .unwrap()
            .route
            .unwrap();
        assert_eq!(translated.center(), Some(center + offset));
        assert_eq!(translated, store.graph().edges[&edges[0]].route);
    }
}

#[test]
fn deep_hierarchies_validate_and_fold_together() {
    let mut graph: Graph = Graph::new();
    let mut ids = vec![graph.add_node(card(0., 0.))];
    for i in 1..2000 {
        let parent = ids[i - 1];
        ids.push(
            graph.add_node(
                card(0., i as f32)
                    .with_branch_parent(parent, 0)
                    .with_container(parent),
            ),
        );
    }
    graph.validate().unwrap();
    let mut view = CanvasView::new();
    view.sync_graph(&graph);
    for collapsed in [true, false] {
        assert!(view.set_fold_overrides_batch(&graph, ids.iter().map(|&id| (id, Some(collapsed)))));
        assert_eq!(view.is_node_effectively_visible(ids[1999]), !collapsed);
    }
    graph.nodes.get_mut(&ids[0]).unwrap().container = Some(ids[1999]);
    assert_eq!(graph.validate().unwrap_err().len(), 2000);
}

#[test]
fn composition_and_discrete_repeats_leave_selection_and_editor_alone() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(100., 100.));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::new(CanvasProfile::mindmap());
    engine.select_node(&store, Some(a));
    for k in [
        LogicalKey::Backspace,
        LogicalKey::Enter,
        LogicalKey::ArrowLeft,
        LogicalKey::ArrowDown,
        LogicalKey::Char('c'),
        LogicalKey::Char('v'),
        LogicalKey::Escape,
    ] {
        if k == LogicalKey::Escape {
            engine.set_editing_node(Some(a));
        }
        let s = KeySample::new(
            k,
            if matches!(k, LogicalKey::Char(_)) {
                command()
            } else {
                ModifiersState::default()
            },
        )
        .with_composing(true);
        assert!(engine.profile().bindings.resolve(s).is_none());
        let effects = dispatch(&mut engine, &mut store, CanvasInput::Key(s));
        assert!(!effects.consumed && effects.events.is_empty());
    }
    assert_eq!(engine.editing_node(), Some(a));
    assert!(!store.can_undo() && !store.has_clipboard());
    for k in ['c', 'v', 'x', 'd'] {
        assert!(
            engine
                .profile()
                .bindings
                .resolve(KeySample::new(LogicalKey::Char(k), command()).with_repeat(true))
                .is_none()
        );
    }
    for k in [LogicalKey::F2, LogicalKey::Char('f')] {
        assert!(
            engine
                .profile()
                .bindings
                .resolve(KeySample::new(k, ModifiersState::default()).with_repeat(true))
                .is_none()
        );
    }
    assert!(
        engine
            .profile()
            .bindings
            .resolve(
                KeySample::new(LogicalKey::ArrowDown, ModifiersState::default()).with_repeat(true)
            )
            .is_some()
    );
}

#[test]
fn atomic_cut_and_host_paste_do_not_replay_stale_nodes() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(100., 100.));
    graph.add_port(Port::new(a, "out", PortDirection::Out));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    frame(&mut engine, &store);
    for k in ['x', 'v'] {
        assert!(!key(&mut engine, &mut store, LogicalKey::Char(k), command()).consumed);
    }
    engine.select_node(&store, Some(a));
    store.set_policy(GraphPolicy::read_only());
    assert_eq!(
        key(&mut engine, &mut store, LogicalKey::Char('x'), command())
            .last_apply_outcome()
            .cloned(),
        Some(ApplyOutcome::Rejected(CommitError::ReadOnly))
    );
    assert!(!store.has_clipboard());
    store.set_policy(GraphPolicy::default());
    let cut = key(&mut engine, &mut store, LogicalKey::Char('x'), command());
    assert!(cut.events.contains(&CanvasEvent::ClipboardCopied));
    assert!(store.graph().nodes.is_empty() && store.undo() && !store.can_undo());
    assert!(store.redo());
    for (text, image) in [(Some("external".to_owned()), false), (None, true)] {
        let mut ctx = InputContext::default();
        ctx.has_keyboard_focus = true;
        let native = engine.dispatch_with_paste_handler(
            &mut store,
            CanvasInput::Key(KeySample::new(LogicalKey::Char('v'), command())),
            ctx,
            text.clone(),
            image,
            |source, request| {
                assert_eq!(request.source_id, source.source_id());
                assert!(request.has_graph_clipboard);
                assert_eq!(request.text, text);
                assert_eq!(request.has_image, image);
                PasteOutcome::Unhandled
            },
        );
        assert!(!native.consumed && store.graph().nodes.is_empty());
    }
    let pasted = engine.handle_paste(&mut store, None, false, |_, _| PasteOutcome::Unhandled);
    assert!(pasted.consumed);
    assert!(
        matches!(pasted.last_apply_outcome().cloned(),Some(ApplyOutcome::Applied(r)) if r.delta.ports_changed)
    );
    assert_eq!(
        pasted
            .events
            .iter()
            .filter(|e| matches!(e, CanvasEvent::ClipboardPasted { .. }))
            .count(),
        1
    );
}

#[test]
fn marquee_and_lasso_use_interpolated_nodes_and_connectors() {
    for tool in [ToolMode::Select, ToolMode::Lasso] {
        let mut graph: Graph = Graph::new();
        let a = graph.add_node(card(130., 420.));
        let b = graph.add_node(card(540., 420.).with_branch_parent(a, 0));
        let e = graph.add_edge(Edge::between_nodes(a, b));
        let mut profile = CanvasProfile::workflow();
        profile.scene.structural_connectors = StructuralConnectorMode::derived(EdgeRoute::Straight);
        let mut store = GraphStore::new(graph);
        let mut engine = CanvasEngine::new(profile);
        engine.set_tool_mode(tool);
        frame(&mut engine, &store);
        let mut from = jellyflow::LayoutSnapshot::default();
        from.positions.extend([
            (a, CanvasPoint::new(130., 60.)),
            (b, CanvasPoint::new(540., 60.)),
        ]);
        assert!(engine.animate_layout_from_rect_snapshot(&from, &store));
        dispatch(&mut engine, &mut store, CanvasInput::Tick { dt_secs: 0.05 });
        let y = frame(&mut engine, &store).foreground_nodes[0]
            .screen_rect()
            .center()
            .unwrap()
            .y;
        assert!(y > 100. && y < 380.);
        for (center, expected) in [(460., false), (y, true)] {
            let p = |x, dy| sample(ViewPoint::new(x, center + dy), 1.);
            dispatch(
                &mut engine,
                &mut store,
                CanvasInput::PointerDown(p(80., -60.)),
            );
            for (x, dy) in [(760., -60.), (760., 60.), (80., 60.)] {
                dispatch(&mut engine, &mut store, CanvasInput::PointerMove(p(x, dy)));
            }
            let end = if tool == ToolMode::Lasso {
                p(80., -60.)
            } else {
                p(760., 60.)
            };
            dispatch(&mut engine, &mut store, CanvasInput::PointerUp(end));
            let s = engine.view().selection();
            assert_eq!(s.nodes.contains(&a), expected, "{tool:?} {s:?}");
            assert_eq!(s.edges.contains(&e), expected);
            assert_eq!(s.structural_branches.contains(&b), expected);
        }
    }
}

#[test]
fn connection_snap_obeys_both_sides_of_the_lod_deadband() {
    for (prior, zoom, visible) in [(0.7, 0.47, true), (0.3, 0.53, false)] {
        let mut graph: Graph = Graph::new();
        let a = graph.add_node(card(100., 100.));
        let b = graph.add_node(card(600., 100.));
        let out = graph.add_port(Port::new(a, "out", PortDirection::Out));
        let input = graph.add_port(Port::new(b, "in", PortDirection::In));
        let mut store = GraphStore::new(graph);
        let mut profile = CanvasProfile::workflow();
        profile.scene.overview_zoom = Some(0.5);
        profile.scene.compact_zoom = Some(0.8);
        profile.scene.lod_hysteresis = 0.08;
        let mut engine = CanvasEngine::new(profile);
        engine.set_node_lod_override(a, Some(NodeLod::Full));
        for z in [prior, zoom] {
            engine.set_viewport(ViewportTransform::new(CanvasPoint::default(), z).unwrap());
            frame(&mut engine, &store);
        }
        assert_eq!(engine.lod() != NodeLod::Overview, visible);
        let point = |port| {
            engine
                .viewport()
                .screen_point_for_canvas(engine.view().port_anchor(&store, port).unwrap().point)
                .unwrap()
        };
        let (start, end) = (point(out), point(input));
        dispatch(
            &mut engine,
            &mut store,
            CanvasInput::PointerDown(sample(start, 0.)),
        );
        dispatch(
            &mut engine,
            &mut store,
            CanvasInput::PointerMove(sample(end, 0.1)),
        );
        let preview = engine.presentation(&store).connection_preview.unwrap();
        assert_eq!(
            preview.target.and_then(|(ep, _)| ep.anchor.port_id()),
            visible.then_some(input)
        );
    }
}

#[test]
fn sub_ulp_auto_pan_advances_and_cancels() {
    let mut store = GraphStore::<(), (), ()>::default();
    let mut profile = CanvasProfile::default();
    profile.gestures.auto_pan_speed_px_per_sec = 10.;
    let mut engine = CanvasEngine::new(profile);
    frame(&mut engine, &store);
    let x = 8_388_608.;
    engine.set_viewport(ViewportTransform::new(CanvasPoint::new(x, 0.), 1.).unwrap());
    let enter = ExternalDragInput::Enter {
        payload_id: "new".into(),
        sample: sample(ViewPoint::new(1., 300.), 0.),
    };
    assert!(dispatch(&mut engine, &mut store, CanvasInput::ExternalDrag(enter)).needs_tick);
    for _ in 0..60 {
        dispatch(
            &mut engine,
            &mut store,
            CanvasInput::Tick { dt_secs: 1. / 60. },
        );
    }
    assert!(engine.viewport().pan.x > x + 5.);
    dispatch(&mut engine, &mut store, CanvasInput::PointerCancel);
    assert!(!engine.needs_tick());
}

#[test]
fn content_history_preserves_cached_structural_geometry() {
    let mut graph: Graph<u32> = Graph::new();
    let a = graph.add_node(Node::new("a", CanvasPoint::new(0., 0.), 1));
    let b = graph.add_node(Node::new("b", CanvasPoint::new(500., 0.), 2).with_branch_parent(a, 0));
    let mut store = GraphStore::new(graph);
    let mut profile = CanvasProfile::workflow();
    profile.scene.structural_connectors = StructuralConnectorMode::derived(EdgeRoute::Straight);
    let mut engine = CanvasEngine::new(profile);
    engine.sync(&store);
    let segments = |engine: &CanvasEngine| {
        engine
            .view()
            .structural_route(b)
            .unwrap()
            .flattened
            .segments
            .as_ptr()
    };
    let cached = segments(&engine);
    store.update_node_data(a, |x| *x = 7).unwrap();
    let mut ctx = InputContext::default();
    ctx.has_keyboard_focus = true;
    for (k, value) in [('z', 1), ('y', 7)] {
        let effects = engine.dispatch(
            &mut store,
            CanvasInput::Key(KeySample::new(LogicalKey::Char(k), command())),
            ctx,
        );
        assert!(
            matches!(effects.last_apply_outcome().cloned(),Some(ApplyOutcome::Applied(r)) if !r.full_resync)
        );
        assert_eq!(store.graph().nodes[&a].data, value);
        assert_eq!(segments(&engine), cached);
    }
}

#[test]
fn newly_visible_midpoint_confirms_edge_double_click_and_waypoints_hide_it() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(100., 100.));
    let b = graph.add_node(card(600., 100.));
    let route = EdgeRoute::smooth_step().with_center(Some(CanvasPoint::new(430., 140.)));
    let e = graph.add_edge(Edge::between_nodes(a, b).with_route(route));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::new(CanvasProfile::workflow());
    frame(&mut engine, &store);
    let mid = engine.view().edge_route(e).unwrap().geometry_midpoint;
    let pos = engine.viewport().screen_point_for_canvas(mid).unwrap();
    for i in 0..2 {
        let t = i as f64 * 0.2;
        dispatch(
            &mut engine,
            &mut store,
            CanvasInput::PointerDown(sample(pos, t)),
        );
        let effects = dispatch(
            &mut engine,
            &mut store,
            CanvasInput::PointerUp(sample(pos, t + 0.05)),
        );
        assert_eq!(
            effects
                .events
                .iter()
                .any(|event| matches!(event, CanvasEvent::EdgeDoubleClicked{edge,..} if *edge==e)),
            i == 1
        );
        assert_eq!(frame(&mut engine, &store).bend_handles().len(), 1);
    }
    assert_eq!(store.graph().edges[&e].route, route);
    store
        .mutate(|g| g.edges.get_mut(&e).unwrap().waypoints.push(mid))
        .unwrap();
    assert!(frame(&mut engine, &store).bend_handles().is_empty());
}

#[test]
fn modifier_release_does_not_change_authored_or_derived_edge_selection() {
    for derived in [false, true] {
        let mut graph: Graph = Graph::new();
        let a = graph.add_node(card(100., 100.));
        let b = graph.add_node(card(600., 100.).with_branch_parent(a, 0));
        let e = (!derived)
            .then(|| graph.add_edge(Edge::between_nodes(a, b).with_route(EdgeRoute::Straight)));
        let mut store = GraphStore::new(graph);
        let mut engine = CanvasEngine::new(
            CanvasProfile::workflow().with_derived_structural_connectors(EdgeRoute::Straight),
        );
        if !derived {
            engine.set_profile(CanvasProfile::workflow());
        }
        engine.select_node(&store, Some(a));
        frame(&mut engine, &store);
        let p = ViewPoint::new(430., 140.);
        let mut press = sample(p, 0.);
        press.modifiers.shift = true;
        dispatch(&mut engine, &mut store, CanvasInput::PointerDown(press));
        dispatch(
            &mut engine,
            &mut store,
            CanvasInput::PointerUp(sample(p, 0.1)),
        );
        let selection = engine.view().selection();
        assert!(selection.nodes.contains(&a));
        if let Some(e) = e {
            assert!(selection.edges.contains(&e));
        } else {
            assert!(selection.structural_branches.contains(&b));
        }
    }
}

#[test]
fn locked_container_stays_fixed_and_lasso_ignores_its_interior() {
    let mut graph: Graph = Graph::new();
    let bounds = CanvasRect::new(CanvasPoint::new(100., 100.), CanvasSize::new(500., 300.));
    let parent = graph.add_node(Node::container_frame("frame", bounds, ()).with_resizable(false));
    let child = graph.add_node(
        card(435., 210.)
            .with_container(parent)
            .with_expand_container(true),
    );
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::new(CanvasProfile::workflow());
    frame(&mut engine, &store);
    engine.set_tool_mode(ToolMode::Lasso);
    let start = sample(ViewPoint::new(200., 160.), 0.);
    dispatch(&mut engine, &mut store, CanvasInput::PointerDown(start));
    for (x, y) in [(560., 160.), (560., 350.), (200., 350.)] {
        dispatch(
            &mut engine,
            &mut store,
            CanvasInput::PointerMove(sample(ViewPoint::new(x, y), 0.1)),
        );
    }
    dispatch(&mut engine, &mut store, CanvasInput::PointerUp(start));
    assert_eq!(
        engine
            .view()
            .selection()
            .nodes
            .iter()
            .copied()
            .collect::<Vec<_>>(),
        [child]
    );
    engine.set_tool_mode(ToolMode::Select);
    let mut fast = ModifiersState::default();
    fast.shift = true;
    key(&mut engine, &mut store, LogicalKey::ArrowRight, fast);
    assert!(store.graph().nodes[&child].pos.x > 435.);
    assert_eq!(engine.view().node_rect(&store, parent), Some(bounds));
}

#[test]
fn standalone_arrow_navigation_and_hit_size_use_scene_settings() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(150., 100.).with_fixed_size(CanvasSize::new(4., 4.)));
    let lower = graph.add_node(card(150., 300.));
    let other = graph.add_node(card(650., 100.));
    graph.nodes.get_mut(&other).unwrap().sibling_order = 1;
    graph.nodes.get_mut(&lower).unwrap().sibling_order = 2;
    let mut store = GraphStore::new(graph);
    let mut profile = CanvasProfile::mindmap();
    profile.scene.min_node_hit_size_px = Some(40.);
    let mut engine = CanvasEngine::new(profile);
    let probe = ViewPoint::new(166., 102.);
    for size in [40., 6., 50.] {
        profile.scene.min_node_hit_size_px = Some(size);
        if size == 6. {
            engine.set_scene_settings(profile.scene);
        } else if size == 50. {
            engine.set_profile(profile);
        }
        frame(&mut engine, &store);
        assert_eq!(
            engine.view().pick_node(&store, probe),
            (size > 6.).then_some(a)
        );
        assert_eq!(
            engine
                .hit_plan()
                .unwrap()
                .pick(engine.view(), &store, probe)
                == jellyflow::HitTarget::Node(a),
            size > 6.
        );
    }
    engine.select_node(&store, Some(a));
    key(
        &mut engine,
        &mut store,
        LogicalKey::ArrowDown,
        ModifiersState::default(),
    );
    assert!(engine.view().selection().nodes.contains(&lower));
}
