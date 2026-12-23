//! Architecture contract and interaction regression tests.

use std::collections::BTreeSet;

use jellyflow::{
    ApplyOutcome, AxisSize, BranchSide, CanvasEngine, CanvasEvent, CanvasInput, CanvasPoint,
    CanvasProfile, CanvasRect, CanvasSize, CanvasView, ChangeBatch, ChangeReceipt,
    ChildDropZoneMode, CommitError, CursorHint, DragSubject, DropCommitOutcome, DropIntent,
    DropMergeMode, Edge, EdgeAnchor, EdgeEndpointPosition, EdgeId, EdgeKind, EdgeMarkerKind,
    EdgePathRef, EdgePosition, EdgeRoute, ExternalDragInput, FloatingStrategy, FramePlan, Graph,
    GraphChange, GraphPolicy, GraphSource, GraphStore, HandlePosition, HitTarget, InputBindings,
    InputContext, InputPreset, KeySample, LogicalKey, ModifiersState, Node, NodeExtent, NodeId,
    NodeLod, NodeMeasurement, NodeSizing, PathCommand, PointerButton, PointerCaptureEffect,
    PointerSample, Port, PortCapacity, PortDirection, PortId, PortMeasurement, ResizeHandle,
    ToolMode, ViewPoint, ViewSize, ViewportTransform, evaluate_drop_zone, resolve_edge_path,
};

const VP: ViewSize = ViewSize::new(1200.0, 800.0);

fn pointer(view_pos: ViewPoint, time: f64) -> PointerSample {
    PointerSample::new(
        view_pos,
        PointerButton::Left,
        ModifiersState::default(),
        VP,
        time,
        1,
    )
}

fn frame(engine: &mut CanvasEngine, source: &impl GraphSource) -> FramePlan {
    let mount = engine.begin_frame(source, VP);
    engine.finish_frame(source, mount, [])
}

fn expect_applied(outcome: Option<ApplyOutcome>) -> ChangeReceipt {
    match outcome {
        Some(ApplyOutcome::Applied(receipt)) => receipt,
        other => panic!("expected an applied change, got {other:?}"),
    }
}

fn build_study_mindmap() -> (GraphStore<String>, NodeId, NodeId, NodeId, NodeId, EdgeId) {
    let mut g: Graph<String> = Graph::new();
    let root = g.add_node(
        Node::new(
            "note.root",
            CanvasPoint::new(100.0, 200.0),
            "Root Topic".into(),
        )
        .with_fixed_width(240.0),
    );
    let b = g.add_node(
        Node::new(
            "note.branch",
            CanvasPoint::new(420.0, 120.0),
            "Branch B".into(),
        )
        .with_fixed_width(240.0)
        .with_branch_parent(root, 0)
        .with_branch_side(BranchSide::Right),
    );
    let c = g.add_node(
        Node::new("note.leaf", CanvasPoint::new(740.0, 120.0), "Leaf C".into())
            .with_fixed_width(240.0)
            .with_branch_parent(b, 0),
    );
    let d = g.add_node(
        Node::new(
            "note.sibling",
            CanvasPoint::new(420.0, 300.0),
            "Sibling D".into(),
        )
        .with_fixed_width(240.0)
        .with_branch_parent(root, 10)
        .with_branch_side(BranchSide::Right),
    );

    // Structural mindmap edges (zero ports required!)
    g.add_edge(
        Edge::with_anchors(
            root,
            EdgeAnchor::floating(FloatingStrategy::HorizontalAuto),
            b,
            EdgeAnchor::floating(FloatingStrategy::HorizontalAuto),
            (),
        )
        .with_kind(EdgeKind::Structural)
        .with_route(EdgeRoute::mindmap_branch()),
    );
    g.add_edge(
        Edge::between_nodes(b, c)
            .with_kind(EdgeKind::Structural)
            .with_route(EdgeRoute::mindmap_branch()),
    );
    g.add_edge(
        Edge::between_nodes(root, d)
            .with_kind(EdgeKind::Structural)
            .with_route(EdgeRoute::mindmap_branch()),
    );

    // Conceptual cross-reference link from D -> C (allowed even when allow_cycles = false!)
    let ref_edge = g.add_edge(
        Edge::between_nodes(d, c)
            .with_kind(EdgeKind::Reference)
            .with_route(EdgeRoute::bezier())
            .with_label("supports"),
    );

    let store = GraphStore::new(g).with_policy(
        GraphPolicy::default()
            .with_cycles(false)
            .with_resizable(true),
    );
    (store, root, b, c, d, ref_edge)
}

#[test]
fn tri_axis_portless_mindmap_fold_proxy_edges_and_focus_hoist() {
    let (store, root, b, c, d, ref_edge) = build_study_mindmap();
    store
        .graph()
        .validate()
        .expect("portless mindmap validates");

    let mut view = CanvasView::new();
    view.sync_graph(&store);
    view.refresh_routes(&store);

    // Initially all 4 nodes visible, ref_edge D -> C is NOT proxied.
    assert!(view.is_node_effectively_visible(c));
    let route_unfolded = view.edge_route(ref_edge).expect("ref edge routed");
    assert!(!route_unfolded.proxied);
    assert_eq!(route_unfolded.effective_source, d);
    assert_eq!(route_unfolded.effective_target, c);

    // View-local fold on B hides C, sets +1 badge on B, and proxies D -> C onto B without
    // touching the document or Undo history!
    let revs_before = store.revisions();
    assert!(view.toggle_view_collapsed(&store, b));
    assert_eq!(store.revisions(), revs_before);
    assert!(view.is_collapsed(b));
    assert!(!view.is_node_effectively_visible(c));
    assert_eq!(view.collapsed_descendant_count(b), 1);

    view.refresh_routes(&store);
    let route_folded = view.edge_route(ref_edge).expect("proxied ref edge routed");
    assert!(route_folded.proxied);
    assert_eq!(route_folded.effective_source, d);
    assert_eq!(route_folded.effective_target, b);

    // Outline projection reflects collapsed state accurately.
    let outline = view.build_outline_projection();
    assert_eq!(outline.len(), 3); // root, b (collapsed), d
    assert_eq!(outline[0].node, root);
    assert_eq!(outline[1].node, b);
    assert!(outline[1].collapsed);
    assert_eq!(outline[1].collapsed_descendant_count, 1);
    assert_eq!(outline[2].node, d);

    // Unfold B and test focus hoist onto B -> only B and C remain visible!
    assert!(view.toggle_view_collapsed(&store, b));
    assert!(view.set_focus_root(&store, Some(b)));
    assert_eq!(view.focus_breadcrumbs(), vec![root, b]);
    assert!(view.is_node_effectively_visible(b));
    assert!(view.is_node_effectively_visible(c));
    assert!(!view.is_node_effectively_visible(root));
    assert!(!view.is_node_effectively_visible(d));
    // Edge D -> C has source outside focus scope -> hidden cleanly.
    view.refresh_routes(&store);
    assert!(view.edge_route(ref_edge).is_none());

    // Exit focus restores full map.
    assert!(view.set_focus_root(&store, None));
    assert!(view.is_node_effectively_visible(root));
    assert!(view.is_node_effectively_visible(d));
}

#[test]
fn live_resize_edges_and_escape_cancel_preserve_canonical_geometry() {
    let (mut store, root, b, _, _, _) = build_study_mindmap();
    let mut engine = CanvasEngine::new(CanvasProfile::mindmap());
    engine.select_node(&store, Some(root));
    let canonical_size = CanvasSize::new(240.0, 140.0);

    let mount = engine.begin_frame(&store, VP);
    assert_eq!(mount.lod, NodeLod::Full);
    engine.finish_frame(
        &store,
        mount,
        [NodeMeasurement::new(
            root,
            canonical_size,
            PortMeasurement::Unreported,
        )],
    );
    assert_eq!(engine.view().node_size(root), Some(canonical_size));

    engine.set_viewport(ViewportTransform::new(CanvasPoint::default(), 0.2).unwrap());
    let mount = engine.begin_frame(&store, VP);
    assert_eq!(mount.lod, NodeLod::Overview);
    engine.finish_frame(
        &store,
        mount,
        [NodeMeasurement::new(
            root,
            CanvasSize::new(80.0, 40.0),
            PortMeasurement::Unreported,
        )],
    );
    assert_eq!(engine.view().node_size(root), Some(canonical_size));

    engine.set_viewport(ViewportTransform::default());
    let mut scene = engine.profile().scene;
    scene.resize_handle_style = jellyflow::ResizeHandleStyle::EightHandles;
    engine.set_scene_settings(scene);
    let resting = frame(&mut engine, &store);
    let handle = resting
        .resize_handles()
        .iter()
        .find(|h| h.node == root && h.handle == ResizeHandle::Right)
        .expect("selected root has a right resize handle");
    let start = handle.screen_pos;
    let dragged = ViewPoint::new(start.x + 100.0, start.y + 20.0);
    let mut context = InputContext::default();
    context.has_keyboard_focus = true;
    let revisions = store.revisions();
    let down = engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(start, 1.0)),
        context,
    );
    assert_eq!(
        down.capture,
        PointerCaptureEffect::Capture(PointerButton::Left)
    );
    engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(dragged, 1.1)),
        context,
    );

    let live = frame(&mut engine, &store);
    let preview = live
        .presentation
        .resizing_node
        .expect("live resize preview");
    assert_eq!(preview.sizing.height, AxisSize::Auto);
    assert!(preview.rect.size.width > 300.0);
    assert!(
        !live
            .foreground_nodes
            .iter()
            .find(|item| item.id == root)
            .unwrap()
            .accepts_canonical_measurement()
    );
    let root_to_b = live
        .edge_plan
        .resting_edges
        .iter()
        .find(|item| item.source == root && item.target == b)
        .expect("root-to-branch edge in the frame");
    assert!(matches!(root_to_b.path, EdgePathRef::Dynamic(_)));

    let escape = engine.dispatch(
        &mut store,
        CanvasInput::Key(KeySample::new(
            LogicalKey::Escape,
            ModifiersState::default(),
        )),
        context,
    );
    assert_eq!(escape.capture, PointerCaptureEffect::Release);
    assert!(escape.last_apply_outcome().cloned().is_none());
    assert!(engine.presentation(&store).resizing_node.is_none());
    assert_eq!(store.revisions(), revisions);
    assert_eq!(engine.view().node_size(root), Some(canonical_size));
    assert_eq!(
        engine.view().node_rect(&store, root).unwrap().size,
        canonical_size
    );
}

#[test]
fn document_swap_at_equal_revisions_cancels_drag_and_rejects_stale_batch() {
    let old_pos = CanvasPoint::new(10.0, 20.0);
    let new_pos = CanvasPoint::new(500.0, 600.0);
    let mut old_graph: Graph = Graph::new();
    let reused = old_graph.add_node(Node::new("old", old_pos, ()));
    let old_only = old_graph.add_node(Node::new("old-only", CanvasPoint::new(300.0, 20.0), ()));
    let mut old = GraphStore::new(old_graph);
    let mut new_graph: Graph = Graph::new();
    new_graph.add_node(Node::new("new", new_pos, ()).with_id(reused));
    let mut current = GraphStore::new(new_graph);
    let revisions = old.revisions();
    assert_eq!(revisions.topology, 0);
    assert_eq!(revisions.geometry, 0);
    assert_eq!(current.revisions(), revisions);
    assert_ne!(old.source_id(), current.source_id());

    let mut view = CanvasView::new();
    view.sync_graph(&old);
    assert!(view.is_node_effectively_visible(old_only));
    assert_eq!(view.node_rect(&old, reused).unwrap().origin, old_pos);
    view.sync_graph(&current);
    assert!(!view.is_node_effectively_visible(old_only));
    assert_eq!(view.node_rect(&current, reused).unwrap().origin, new_pos);

    let mut engine = CanvasEngine::default();
    let _ = frame(&mut engine, &old);
    let context = InputContext::default();
    let down = engine.dispatch(
        &mut old,
        CanvasInput::PointerDown(pointer(ViewPoint::new(80.0, 60.0), 1.0)),
        context,
    );
    assert_eq!(
        down.capture,
        PointerCaptureEffect::Capture(PointerButton::Left)
    );
    let dragged = ViewPoint::new(160.0, 90.0);
    engine.dispatch(
        &mut old,
        CanvasInput::PointerMove(pointer(dragged, 1.1)),
        context,
    );
    assert!(engine.presentation(&old).dragging_nodes.contains(&reused));

    let up = engine.dispatch(
        &mut current,
        CanvasInput::PointerUp(pointer(dragged, 1.2)),
        context,
    );
    assert_eq!(up.capture, PointerCaptureEffect::Release);
    assert!(up.last_apply_outcome().cloned().is_none());
    assert_eq!(engine.document(), Some(current.source_id()));
    assert_eq!(engine.captured_button(), None);
    assert!(!engine.presentation(&current).has_active_gesture());
    assert_eq!(
        engine.view().node_rect(&current, reused).unwrap().origin,
        new_pos
    );
    let scene = frame(&mut engine, &current);
    assert_eq!(
        scene.hit_plan.pick(engine.view(), &current, dragged),
        HitTarget::Background,
    );
    assert_eq!(
        scene
            .hit_plan
            .pick(engine.view(), &current, ViewPoint::new(550.0, 640.0)),
        HitTarget::Node(reused),
    );

    let stale = ChangeBatch::new(vec![GraphChange::MoveNodes(vec![(
        reused,
        CanvasPoint::new(90.0, 50.0),
    )])])
    .with_source_id(old.source_id())
    .with_expected_topology_rev(revisions.topology)
    .with_expected_geometry_rev(revisions.geometry);
    assert_eq!(
        current.apply_change_batch(&stale),
        ApplyOutcome::Rejected(CommitError::StaleDocument {
            expected: old.source_id(),
            actual: current.source_id(),
        })
    );
    assert_eq!(current.graph().nodes[&reused].pos, new_pos);
    assert_eq!(current.revisions(), revisions);
    assert!(!current.undo());
    assert_eq!(old.graph().nodes[&reused].pos, old_pos);
}

#[test]
fn semantic_drag_drop_reparent_external_drop_and_cycle_guard() {
    let (mut store, root, b, c, d, _) = build_study_mindmap();
    let mut profile = jellyflow::CanvasProfile::mindmap();
    profile.drop.merge_mode = jellyflow::DropMergeMode::AltOnly;
    let mut engine = CanvasEngine::new(profile);
    let mount = engine.begin_frame(&store, VP);
    engine.finish_frame(
        &store,
        mount,
        [root, b, c, d].map(|id| {
            NodeMeasurement::new(
                id,
                CanvasSize::new(240.0, 100.0),
                PortMeasurement::Unreported,
            )
        }),
    );

    let context = InputContext::default();
    let start_d = ViewPoint::new(500.0, 350.0);
    let drop_on_b_right = ViewPoint::new(645.0, 170.0);
    let reparent = DropIntent::AsChild {
        parent: b,
        side: BranchSide::Right,
    };
    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(start_d, 1.0)),
        context,
    );
    engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(drop_on_b_right, 1.1)),
        context,
    );
    assert_eq!(
        engine.presentation(&store).drop_preview.unwrap().intent,
        reparent
    );

    // Keep the application's structural edge in sync with the hierarchy in one transaction.
    let structural = store
        .graph()
        .edges
        .values()
        .find(|e| e.source == root && e.target == d && e.kind == EdgeKind::Structural)
        .unwrap()
        .id;
    let before = store.revisions();
    let up = engine.dispatch_with_drop_handler(
        &mut store,
        CanvasInput::PointerUp(pointer(drop_on_b_right, 1.2)),
        context,
        |source, _, request| {
            assert_eq!(request.preview.intent, reparent);
            assert_eq!(request.drag_roots, [d]);
            let mut batch = request.default_batch;
            assert_eq!(batch.source_id, Some(source.source_id()));
            assert_eq!(batch.expected_topology_rev, Some(before.topology));
            assert_eq!(batch.expected_geometry_rev, Some(before.geometry));
            batch.changes.push(GraphChange::Reconnect {
                edge: structural,
                endpoint: jellyflow::EdgeEndpoint::Source,
                node: b,
                anchor: EdgeAnchor::default(),
            });
            DropCommitOutcome::from_apply(source.apply_change_batch(&batch), true)
        },
    );
    let receipt = expect_applied(up.last_apply_outcome().cloned());
    assert_eq!(receipt.document, store.source_id());
    assert_eq!(receipt.revisions, store.revisions());
    assert!(!receipt.full_resync);
    assert!(receipt.delta.hierarchy_changed);
    assert_eq!(receipt.delta.dirty_nodes, vec![d]);
    assert_eq!(receipt.delta.dirty_edges, vec![structural]);
    assert_eq!(
        up.events
            .iter()
            .filter(|event| matches!(event,
                CanvasEvent::DropCommitted { preview, drag_roots, .. }
                    if preview.intent == reparent && drag_roots.as_slice() == [d]
            ))
            .count(),
        1
    );
    assert_eq!(store.graph().nodes[&d].branch_parent, Some(b));
    assert_eq!(store.graph().edges[&structural].source, b);
    assert_eq!(engine.view().ancestors(d), vec![b, root]);
    assert!(store.undo());
    assert_eq!(store.graph().nodes[&d].branch_parent, Some(root));
    assert_eq!(store.graph().edges[&structural].source, root);
    assert!(!store.undo());
    assert!(store.redo());

    // The root cannot be reparented onto a descendant.
    let over_c = ViewPoint::new(860.0, 170.0);
    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(ViewPoint::new(150.0, 250.0), 2.0)),
        context,
    );
    engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(over_c, 2.1)),
        context,
    );
    let guarded = engine.presentation(&store).drop_preview.unwrap();
    assert!(
        matches!(guarded.intent, DropIntent::Canvas { .. }),
        "got {guarded:?}"
    );
    engine.dispatch(&mut store, CanvasInput::PointerCancel, context);

    // An external merge is a request until the host supplies a domain mutation.
    let mut sample = pointer(over_c, 3.0);
    sample.modifiers.alt = true;
    engine.dispatch(
        &mut store,
        CanvasInput::ExternalDrag(ExternalDragInput::Enter {
            payload_id: "pdf_excerpt_42".into(),
            sample,
        }),
        context,
    );
    assert_eq!(
        engine.presentation(&store).drop_preview.unwrap().intent,
        DropIntent::MergeInto { target: c }
    );
    sample.timestamp_secs = 3.1;
    let external = engine.dispatch(
        &mut store,
        CanvasInput::ExternalDrag(ExternalDragInput::Drop(sample)),
        context,
    );
    assert!(external.events.iter().any(|event| matches!(event,
        CanvasEvent::DropRequested { preview, external_payload_id: Some(id), .. }
            if preview.intent == (DropIntent::MergeInto { target: c }) && id == "pdf_excerpt_42"
    )));
    assert_eq!(
        external.last_apply_outcome().cloned(),
        Some(ApplyOutcome::Noop)
    );
    assert!(
        !external
            .events
            .iter()
            .any(|event| matches!(event, CanvasEvent::DropCommitted { .. }))
    );
}

#[test]
fn multi_tier_lod_lasso_selection_topological_keys_and_layout_animator() {
    let (mut store, root, b, c, d, _) = build_study_mindmap();
    let mut profile = CanvasProfile::mindmap();
    profile.scene.compact_zoom = Some(0.65);
    profile.scene.overview_zoom = Some(0.30);
    let mut engine = CanvasEngine::new(profile);

    for (zoom, lod) in [
        (1.0, NodeLod::Full),
        (0.5, NodeLod::Compact),
        (0.2, NodeLod::Overview),
    ] {
        engine.set_viewport(ViewportTransform::new(CanvasPoint::default(), zoom).unwrap());
        let mount = engine.begin_frame(&store, VP);
        assert_eq!(mount.lod, lod);
        let scene = engine.finish_frame(&store, mount, []);
        assert_eq!(scene.lod, lod);
        assert_eq!(scene.foreground_nodes.len(), 4);
        assert!(scene.foreground_nodes.iter().all(|item| item.lod == lod));
    }
    engine.set_viewport(ViewportTransform::default());

    let mut context = InputContext::default();
    context.has_keyboard_focus = true;
    engine.select_node(&store, Some(root));
    for (key, selected) in [
        (LogicalKey::ArrowRight, b),
        (LogicalKey::ArrowDown, d),
        (LogicalKey::ArrowLeft, root),
    ] {
        let effects = engine.dispatch(
            &mut store,
            CanvasInput::Key(KeySample::new(key, ModifiersState::default())),
            context,
        );
        assert!(effects.consumed);
        assert_eq!(engine.view().selection().nodes, BTreeSet::from([selected]));
    }

    engine.set_tool_mode(ToolMode::Lasso);
    let start = ViewPoint::new(380.0, 80.0);
    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(start, 1.0)),
        context,
    );
    for (point, time) in [
        (ViewPoint::new(700.0, 80.0), 1.1),
        (ViewPoint::new(700.0, 260.0), 1.2),
        (ViewPoint::new(380.0, 260.0), 1.3),
    ] {
        engine.dispatch(
            &mut store,
            CanvasInput::PointerMove(pointer(point, time)),
            context,
        );
    }
    engine.dispatch(
        &mut store,
        CanvasInput::PointerUp(pointer(ViewPoint::new(380.0, 260.0), 1.4)),
        context,
    );
    assert_eq!(engine.view().selection().nodes, BTreeSet::from([b]));

    let before = engine.capture_layout_snapshot(&store);
    store
        .move_nodes([(c, CanvasPoint::new(900.0, 220.0))])
        .unwrap();
    assert!(engine.animate_layout_from(&before, &store));
    assert!(engine.needs_tick());

    let mid = engine.dispatch(&mut store, CanvasInput::Tick { dt_secs: 0.11 }, context);
    assert!(mid.redraw && mid.needs_tick);
    let animated = frame(&mut engine, &store)
        .presentation
        .node_visual_overrides[&c];
    assert!(animated.x > 740.0 && animated.x < 900.0);

    let mut settled = mid;
    for _ in 0..7 {
        if !settled.needs_tick {
            break;
        }
        settled = engine.dispatch(&mut store, CanvasInput::Tick { dt_secs: 0.05 }, context);
    }
    assert!(settled.redraw);
    assert!(!settled.needs_tick);
    assert!(!engine.needs_tick());
    assert!(
        !engine
            .presentation(&store)
            .node_visual_overrides
            .contains_key(&c)
    );

    engine.set_reduce_motion(true);
    let before = engine.capture_layout_snapshot(&store);
    store
        .move_nodes([(c, CanvasPoint::new(800.0, 220.0))])
        .unwrap();
    assert!(!engine.animate_layout_from(&before, &store));
    assert!(!engine.needs_tick());

    assert_eq!(engine.view().ancestors(c), vec![b, root]);
    assert_eq!(engine.view().descendants(root), vec![b, c, d]);
    let path = engine
        .view()
        .shortest_path(&store, root, c)
        .expect("shortest path");
    assert_eq!(path.len(), 3);
    assert_eq!(path[0], root);
    assert_eq!(path[2], c);
    assert!(path[1] == b || path[1] == d);
}

#[test]
fn container_extent_clamping_and_expand_container_work() {
    let mut graph: Graph = Graph::new();
    let frame_size = CanvasSize::new(300.0, 200.0);
    let container = graph.add_node(Node::container_frame(
        "frame",
        CanvasRect::new(CanvasPoint::default(), frame_size),
        (),
    ));
    let other = graph.add_node(
        Node::container_frame(
            "frame",
            CanvasRect::new(CanvasPoint::new(640.0, 0.0), frame_size),
            (),
        )
        .with_z_index(0),
    );
    let clamped_child = graph.add_node(
        Node::new("clamped", CanvasPoint::new(40.0, 40.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 60.0))
            .with_container(container)
            .with_extent(NodeExtent::Container),
    );
    let expanding_child = graph.add_node(
        Node::new("expanding", CanvasPoint::new(180.0, 40.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 60.0))
            .with_container(container)
            .with_expand_container(true)
            .with_resizable(true),
    );

    let mut store = GraphStore::new(graph);
    let mut profile = CanvasProfile::spatial_hypertext();
    profile.gestures.alignment_snap_px = None;
    profile.drop.child_zone = ChildDropZoneMode::Disabled;
    profile.drop.enable_container_drop = false;
    let mut engine = CanvasEngine::new(profile);
    let _ = frame(&mut engine, &store);
    let context = InputContext::default();

    // With container drops disabled, the first child remains within its original extent.
    let far = ViewPoint::new(580.0, 70.0);
    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(ViewPoint::new(80.0, 70.0), 1.0)),
        context,
    );
    engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(far, 1.1)),
        context,
    );
    let up = engine.dispatch(
        &mut store,
        CanvasInput::PointerUp(pointer(far, 1.2)),
        context,
    );
    assert_eq!(
        expect_applied(up.last_apply_outcome().cloned())
            .delta
            .dirty_nodes,
        [clamped_child]
    );
    assert_eq!(
        store.graph().nodes[&clamped_child].pos,
        CanvasPoint::new(200.0, 40.0)
    );

    // Press on the part of the expanding child outside the clamped child's new bounds.
    let far = ViewPoint::new(390.0, 70.0);
    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(ViewPoint::new(190.0, 60.0), 2.0)),
        context,
    );
    engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(far, 2.1)),
        context,
    );
    let up = engine.dispatch(
        &mut store,
        CanvasInput::PointerUp(pointer(far, 2.2)),
        context,
    );
    let mut expanded = [container, expanding_child];
    expanded.sort_unstable();
    assert_eq!(
        expect_applied(up.last_apply_outcome().cloned())
            .delta
            .dirty_nodes,
        expanded
    );
    let grown_width = store.graph().nodes[&container]
        .sizing
        .explicit_width()
        .unwrap();
    assert!(grown_width > 480.0);

    // Resizing the same child grows its container in both the live frame and the commit.
    let mut scene = engine.profile().scene;
    scene.resize_handle_style = jellyflow::ResizeHandleStyle::EightHandles;
    engine.set_scene_settings(scene);
    let resting = frame(&mut engine, &store);
    let handle = resting
        .resize_handles()
        .iter()
        .find(|h| h.node == expanding_child && h.handle == ResizeHandle::Right)
        .expect("expanding child has a right resize handle")
        .screen_pos;
    let farther = ViewPoint::new(handle.x + 80.0, handle.y);
    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(handle, 3.0)),
        context,
    );
    engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(farther, 3.1)),
        context,
    );
    let live = frame(&mut engine, &store);
    let live_width = live
        .backdrop_nodes
        .iter()
        .find(|item| item.id == container)
        .unwrap()
        .known_size
        .width;
    assert!(live_width > grown_width);
    let up = engine.dispatch(
        &mut store,
        CanvasInput::PointerUp(pointer(farther, 3.2)),
        context,
    );
    assert_eq!(
        expect_applied(up.last_apply_outcome().cloned())
            .delta
            .dirty_nodes,
        expanded
    );
    assert_eq!(
        store.graph().nodes[&container].sizing.explicit_width(),
        Some(live_width)
    );

    // Release near the far edge of the new container. Its extent must already apply to the preview.
    profile.drop.enable_container_drop = true;
    engine.set_profile(profile);
    let across = ViewPoint::new(925.0, 70.0);
    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(ViewPoint::new(220.0, 70.0), 4.0)),
        context,
    );
    engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(across, 4.1)),
        context,
    );
    let preview = engine.presentation(&store);
    assert_eq!(
        preview.drop_preview.unwrap().intent,
        DropIntent::InsideContainer { container: other }
    );
    assert_eq!(preview.drag_delta, CanvasPoint::new(640.0, 0.0));
    let up = engine.dispatch(
        &mut store,
        CanvasInput::PointerUp(pointer(across, 4.2)),
        context,
    );
    let receipt = expect_applied(up.last_apply_outcome().cloned());
    assert!(receipt.delta.hierarchy_changed);
    let moved = &store.graph().nodes[&clamped_child];
    assert_eq!(moved.container, Some(other));
    assert_eq!(moved.pos, CanvasPoint::new(840.0, 40.0));

    let revisions = store.revisions();
    let stale = ChangeBatch::new(vec![GraphChange::MoveNodes(vec![(
        expanding_child,
        CanvasPoint::default(),
    )])])
    .with_source_id(store.source_id())
    .with_expected_topology_rev(revisions.topology + 1)
    .with_expected_geometry_rev(revisions.geometry);
    assert_eq!(
        store.apply_change_batch(&stale),
        ApplyOutcome::Rejected(CommitError::StaleRevision {
            expected_topology: Some(revisions.topology + 1),
            actual_topology: revisions.topology,
            expected_geometry: Some(revisions.geometry),
            actual_geometry: revisions.geometry,
        })
    );

    // An interior click selects a z=0 container. A second completed click emits the double-click.
    let interior = ViewPoint::new(680.0, 145.0);
    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(interior, 5.0)),
        context,
    );
    let click = engine.dispatch(
        &mut store,
        CanvasInput::PointerUp(pointer(interior, 5.02)),
        context,
    );
    assert!(
        click
            .events
            .iter()
            .any(|event| matches!(event, CanvasEvent::NodeClicked { node, .. } if *node == other))
    );
    assert!(engine.view().selection().nodes.contains(&other));
    let mut second = pointer(interior, 5.2);
    second.click_count = 2;
    let down = engine.dispatch(&mut store, CanvasInput::PointerDown(second), context);
    assert!(
        !down
            .events
            .iter()
            .any(|event| matches!(event, CanvasEvent::NodeDoubleClicked { .. }))
    );
    second.timestamp_secs = 5.22;
    let up = engine.dispatch(&mut store, CanvasInput::PointerUp(second), context);
    assert!(up.events.iter().any(
        |event| matches!(event, CanvasEvent::NodeDoubleClicked { node, .. } if *node == other)
    ));
    assert_eq!(store.revisions(), revisions);
}

#[test]
fn knife_cut_gesture_disconnects_multiple_edges_in_single_undo() {
    let mut graph = Graph::<&str, (), ()>::new();
    let a = graph.add_node(
        Node::new("n", CanvasPoint::new(0.0, 40.0), "A")
            .with_sizing(NodeSizing::fixed(100.0, 40.0)),
    );
    let b = graph.add_node(
        Node::new("n", CanvasPoint::new(300.0, 40.0), "B")
            .with_sizing(NodeSizing::fixed(100.0, 40.0)),
    );
    let c = graph.add_node(
        Node::new("n", CanvasPoint::new(0.0, 140.0), "C")
            .with_sizing(NodeSizing::fixed(100.0, 40.0)),
    );
    let d = graph.add_node(
        Node::new("n", CanvasPoint::new(300.0, 140.0), "D")
            .with_sizing(NodeSizing::fixed(100.0, 40.0)),
    );
    let e1 = graph.add_edge(Edge::between_nodes(a, b));
    let e2 = graph.add_edge(Edge::between_nodes(c, d));

    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    engine.set_tool_mode(ToolMode::Cut);
    let _ = frame(&mut engine, &store);
    let context = InputContext::default();

    // Slice through both edges and inspect the preview before committing the cut.
    let start = ViewPoint::new(200.0, 10.0);
    let end = ViewPoint::new(200.0, 200.0);
    let down = engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(start, 1.0)),
        context,
    );
    assert_eq!(
        down.capture,
        PointerCaptureEffect::Capture(PointerButton::Left)
    );
    let moved = engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(end, 1.1)),
        context,
    );
    assert!(moved.redraw);
    let preview = engine.presentation(&store);
    assert!(preview.cut_edges.contains(&e1));
    assert!(preview.cut_edges.contains(&e2));
    assert_eq!(store.graph().edges.len(), 2);

    let up = engine.dispatch(
        &mut store,
        CanvasInput::PointerUp(pointer(end, 1.2)),
        context,
    );
    assert_eq!(up.capture, PointerCaptureEffect::Release);
    let mut removed = [e1, e2];
    removed.sort_unstable();
    assert!(up.events.iter().any(|event| matches!(event,
        CanvasEvent::EdgesCut { edges } if edges.as_slice() == removed
    )));
    let receipt = expect_applied(up.last_apply_outcome().cloned());
    assert_eq!(receipt.delta.removed_edges, removed);
    assert_eq!(receipt.summary.removed_edges, removed);
    assert!(store.graph().edges.is_empty());

    assert!(store.undo());
    assert_eq!(store.graph().edges.len(), 2);
    assert!(!store.undo());
}

#[test]
fn drop_on_edge_splice_and_atomic_store_splice_roundtrip_undo_redo() {
    let mut graph = Graph::<&str, &str, ()>::new();
    let a = graph.add_node(
        Node::new("n", CanvasPoint::new(0.0, 80.0), "A")
            .with_sizing(NodeSizing::fixed(100.0, 60.0)),
    );
    let b = graph.add_node(
        Node::new("n", CanvasPoint::new(360.0, 80.0), "B")
            .with_sizing(NodeSizing::fixed(100.0, 60.0)),
    );
    let mid = graph.add_node(
        Node::new("n", CanvasPoint::new(180.0, 260.0), "Mid")
            .with_sizing(NodeSizing::fixed(100.0, 60.0)),
    );
    let mut edge = Edge::between_nodes(a, b);
    edge.data = "flow_data";
    edge.target_marker = EdgeMarkerKind::Diamond;
    edge.label = Some("signal".into());
    let edge_id = graph.add_edge(edge);

    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::new(CanvasProfile::mindmap());
    let _ = frame(&mut engine, &store);
    let default_preview = evaluate_drop_zone(
        &store,
        engine.view(),
        CanvasPoint::new(230.0, 110.0),
        DragSubject::Node(mid),
        &Default::default(),
        &Default::default(),
        engine.profile().drop,
        ModifiersState::default(),
        engine.viewport().zoom,
    );
    assert!(matches!(default_preview.intent, DropIntent::Canvas { .. }));

    engine.set_profile(CanvasProfile::shader_graph());
    let context = InputContext::default();
    let start = ViewPoint::new(230.0, 290.0);
    let drop = ViewPoint::new(230.0, 110.0);
    let original_pos = store.graph().nodes[&mid].pos;
    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(start, 1.0)),
        context,
    );
    engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(drop, 1.1)),
        context,
    );
    let preview = engine
        .presentation(&store)
        .drop_preview
        .expect("shader splice preview");
    assert_eq!(preview.target_edge, Some(edge_id));
    assert!(matches!(preview.intent, DropIntent::SpliceEdge { edge, .. } if edge == edge_id));

    let up = engine.dispatch_with_drop_handler(
        &mut store,
        CanvasInput::PointerUp(pointer(drop, 1.2)),
        context,
        |source, _, request| {
            assert!(matches!(request.preview.intent, DropIntent::SpliceEdge { edge, .. } if edge == edge_id));
            assert_eq!(request.drag_roots, [mid]);
            let mut batch = request.default_batch;
            batch.changes.push(GraphChange::SpliceNodeOntoEdge {
                edge: edge_id,
                node: mid,
                in_anchor: EdgeAnchor::default(),
                out_anchor: EdgeAnchor::default(),
                allow_replace_existing: false,
            });
            DropCommitOutcome::from_apply(source.apply_change_batch(&batch), true)
        },
    );
    assert_eq!(up.events.iter().filter(|event| matches!(event,
        CanvasEvent::DropCommitted { preview, .. }
            if matches!(preview.intent, DropIntent::SpliceEdge { edge, .. } if edge == edge_id)
    )).count(), 1);
    let receipt = expect_applied(up.last_apply_outcome().cloned());
    assert!(!receipt.full_resync);
    assert_eq!(receipt.delta.removed_edges, [edge_id]);
    assert_eq!(receipt.delta.added_edges.len(), 2);
    assert_eq!(receipt.summary.removed_edges, [edge_id]);
    assert_eq!(receipt.summary.added_edges, receipt.delta.added_edges);
    assert_eq!(receipt.delta.dirty_nodes, [mid]);
    assert!(!store.graph().edges.contains_key(&edge_id));

    let e1 = receipt
        .delta
        .added_edges
        .iter()
        .copied()
        .find(|id| store.graph().edges[id].source == a)
        .unwrap();
    let e2 = receipt
        .delta
        .added_edges
        .iter()
        .copied()
        .find(|id| store.graph().edges[id].source == mid)
        .unwrap();
    assert_eq!(store.graph().edges[&e1].target, mid);
    assert_eq!(
        store.graph().edges[&e1].target_marker,
        EdgeMarkerKind::Diamond
    );
    assert_eq!(store.graph().edges[&e1].label.as_deref(), Some("signal"));
    assert_eq!(store.graph().edges[&e2].target, b);

    let spliced_pos = store.graph().nodes[&mid].pos;
    assert_ne!(spliced_pos, original_pos);
    assert!(store.undo());
    assert_eq!(store.graph().nodes[&mid].pos, original_pos);
    assert!(store.graph().edges.contains_key(&edge_id));
    assert_eq!(store.graph().edges.len(), 1);
    assert!(!store.undo());

    assert!(store.redo());
    assert_eq!(store.graph().nodes[&mid].pos, spliced_pos);
    assert_eq!(store.graph().edges.len(), 2);
    assert_eq!(
        store.graph().edges[&e1].target_marker,
        EdgeMarkerKind::Diamond
    );
    assert_eq!(store.graph().edges[&e1].label.as_deref(), Some("signal"));
}

#[test]
fn shared_phase_a_visible_edges_and_tiny_reroute_knot_hit_radius() {
    let mut graph = Graph::<&str, (), ()>::new();
    let knot = graph.add_node(
        Node::new("reroute", CanvasPoint::new(200.0, 200.0), "knot")
            .with_sizing(NodeSizing::fixed(10.0, 10.0)),
    );
    let dst = graph.add_node(
        Node::new("out", CanvasPoint::new(400.0, 200.0), "out")
            .with_sizing(NodeSizing::fixed(120.0, 60.0)),
    );
    let eid = graph.add_edge(Edge::between_nodes(knot, dst));

    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    let near_knot = ViewPoint::new(195.0, 205.0);
    let mount = engine.begin_frame(&store, VP);
    assert_eq!(mount.visible_edges, vec![eid]);
    let scene = engine.finish_frame(&store, mount, []);
    assert_eq!(scene.edge_plan.resting_edges.len(), 1);
    assert_eq!(scene.edge_plan.resting_edges[0].authored_edge(), Some(eid));
    assert_eq!(
        scene.hit_plan.pick(engine.view(), &store, near_knot),
        HitTarget::Background
    );

    let mut profile = *engine.profile();
    profile.scene.min_node_hit_size_px = Some(24.0);
    engine.set_profile(profile);
    let scene = frame(&mut engine, &store);
    assert_eq!(
        scene.hit_plan.pick(engine.view(), &store, near_knot),
        HitTarget::Node(knot)
    );

    // Resizing the viewport supersedes the narrow mount and restores the visible edge set.
    let narrow = engine.begin_frame(&store, ViewSize::new(100.0, 100.0));
    assert!(narrow.visible_edges.is_empty());
    let wide = engine.begin_frame(&store, VP);
    let scene = engine.finish_frame(&store, narrow, []);
    assert_eq!(scene.viewport_size, VP);
    assert_eq!(scene.frame_rev, wide.frame_rev());
    assert_eq!(scene.edge_plan.resting_edges.len(), 1);
    assert_eq!(scene.edge_plan.resting_edges[0].authored_edge(), Some(eid));

    // The hit radius stays in screen pixels as the card gets smaller.
    engine.set_viewport(ViewportTransform::new(CanvasPoint::default(), 0.5).unwrap());
    let scene = frame(&mut engine, &store);
    let near_knot = ViewPoint::new(92.5, 102.5);
    assert_eq!(
        scene.hit_plan.pick(engine.view(), &store, near_knot),
        HitTarget::Node(knot)
    );
    let context = InputContext::default();
    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(near_knot, 1.0)),
        context,
    );
    let up = engine.dispatch(
        &mut store,
        CanvasInput::PointerUp(pointer(near_knot, 1.1)),
        context,
    );
    assert!(
        up.events
            .iter()
            .any(|event| matches!(event, CanvasEvent::NodeClicked { node, .. } if *node == knot))
    );
    assert!(up.last_apply_outcome().cloned().is_none());
}

#[test]
fn splice_rollback_preserves_outer_tx_rejects_same_single_port_and_splits_waypoints() {
    let mut graph = Graph::<&str, (), ()>::new();
    let a = graph.add_node(
        Node::new("n", CanvasPoint::new(0.0, 100.0), "A")
            .with_sizing(NodeSizing::fixed(100.0, 60.0)),
    );
    let b = graph.add_node(
        Node::new("n", CanvasPoint::new(400.0, 100.0), "B")
            .with_sizing(NodeSizing::fixed(100.0, 60.0)),
    );
    let mid = graph.add_node(
        Node::new("n", CanvasPoint::new(200.0, 100.0), "Mid")
            .with_sizing(NodeSizing::fixed(100.0, 60.0)),
    );
    let mut single_port = Port::new(mid, "only", PortDirection::In);
    single_port.capacity = PortCapacity::Single;
    let sp = graph.add_port(single_port);

    let mut edge = Edge::between_nodes(a, b);
    edge.route = EdgeRoute::polyline();
    edge.waypoints = vec![CanvasPoint::new(120.0, 60.0), CanvasPoint::new(280.0, 60.0)];
    edge.deletable = Some(true);
    edge.interaction_width = Some(28.0);
    let edge_id = graph.add_edge(edge);

    let mut store = GraphStore::new(graph);

    // 1. Reusing the exact same Single port for in_anchor & out_anchor is rejected cleanly.
    let err = store.splice_node_onto_edge(edge_id, mid, EdgeAnchor::Port(sp), EdgeAnchor::Port(sp));
    assert!(err.is_err());
    assert!(store.graph().edges.contains_key(&edge_id));
    assert_eq!(store.graph().edges.len(), 1);

    // 2. Outer transaction catching a failing splice/insert leaves outer edits intact and rolls
    //    back partial splice ops!
    let extra_id = store
        .transaction(|tx| {
            let kept = tx.add_node_with_ports(
                Node::new("n", CanvasPoint::new(0.0, 300.0), "Kept"),
                std::iter::empty(),
            )?;
            let missing_port = PortId::new();
            let failed_splice = tx.splice_node_onto_edge(
                edge_id,
                mid,
                EdgeAnchor::default(),
                EdgeAnchor::Port(missing_port),
            );
            assert!(failed_splice.is_err());
            let failed_insert = tx.insert_node_onto_edge(
                EdgeId::new(),
                Node::new("n", CanvasPoint::new(10.0, 10.0), "Transient"),
                std::iter::empty(),
                EdgeAnchor::default(),
                EdgeAnchor::default(),
            );
            assert!(failed_insert.is_err());
            Ok(kept)
        })
        .expect("outer transaction commits cleanly");
    assert!(store.graph().nodes.contains_key(&extra_id));
    assert_eq!(store.graph().nodes.len(), 4);
    assert!(store.graph().edges.contains_key(&edge_id));
    assert_eq!(store.graph().edges.len(), 1);

    // 3. Valid splice splits waypoints around `mid` and preserves deletable + interaction_width.
    let (e1, e2) = store
        .splice_node_onto_edge(edge_id, mid, EdgeAnchor::default(), EdgeAnchor::default())
        .expect("valid splice succeeds");
    assert_eq!(
        store.graph().edges[&e1].waypoints,
        vec![CanvasPoint::new(120.0, 60.0)]
    );
    assert_eq!(
        store.graph().edges[&e2].waypoints,
        vec![CanvasPoint::new(280.0, 60.0)]
    );
    assert_eq!(store.graph().edges[&e1].deletable, Some(true));
    assert_eq!(store.graph().edges[&e2].deletable, Some(true));
    assert_eq!(store.graph().edges[&e1].interaction_width, Some(28.0));
    assert_eq!(store.graph().edges[&e2].interaction_width, Some(28.0));

    // 4. Non-deletable edges reject local splice but allow remote splice preserving `deletable`.
    store.undo();
    let protected_id = store
        .transaction(|tx| {
            let mut protected = Edge::between_nodes(a, b);
            protected.deletable = Some(false);
            tx.add_edge(protected)
        })
        .unwrap();
    assert_eq!(
        store.splice_node_onto_edge(
            protected_id,
            mid,
            EdgeAnchor::default(),
            EdgeAnchor::default()
        ),
        Err(jellyflow::StoreError::EdgeNotDeletable(protected_id))
    );
    let ((r1, r2), _) = store
        .remote_transaction(|tx| {
            tx.splice_node_onto_edge(
                protected_id,
                mid,
                EdgeAnchor::default(),
                EdgeAnchor::default(),
            )
        })
        .expect("remote splice bypasses interactive deletability");
    assert_eq!(store.graph().edges[&r1].deletable, Some(false));
    assert_eq!(store.graph().edges[&r2].deletable, Some(false));
}

#[test]
fn bezier_forward_curvature_distinguishes_taut_and_noodle_presets() {
    let endpoints = EdgePosition {
        source: EdgeEndpointPosition {
            point: CanvasPoint::new(0.0, 0.0),
            position: HandlePosition::Right,
        },
        target: EdgeEndpointPosition {
            point: CanvasPoint::new(200.0, 160.0),
            position: HandlePosition::Left,
        },
    };
    let taut = resolve_edge_path(EdgeRoute::shader_taut(), endpoints).expect("taut path");
    let noodle = resolve_edge_path(EdgeRoute::shader_noodle(), endpoints).expect("noodle path");
    let (
        PathCommand::CubicTo {
            control1: c1_taut, ..
        },
        PathCommand::CubicTo {
            control1: c1_noodle,
            ..
        },
    ) = (taut.commands[1], noodle.commands[1])
    else {
        panic!("expected cubic bezier commands");
    };
    assert!(
        c1_noodle.x > c1_taut.x + 25.0,
        "noodle preset must extend horizontal tangent further than taut preset: noodle={c1_noodle:?}, taut={c1_taut:?}"
    );
}

#[test]
fn knife_release_flick_slices_final_segment_and_skips_proxied_edges() {
    let mut graph = Graph::<&str, (), ()>::new();
    let root = graph.add_node(
        Node::new("n", CanvasPoint::new(0.0, 100.0), "Root")
            .with_sizing(NodeSizing::fixed(100.0, 60.0)),
    );
    let mut child = Node::new("n", CanvasPoint::new(0.0, 260.0), "Child")
        .with_sizing(NodeSizing::fixed(100.0, 60.0));
    child.branch_parent = Some(root);
    let child_id = graph.add_node(child);
    let dst = graph.add_node(
        Node::new("n", CanvasPoint::new(320.0, 100.0), "Dst")
            .with_sizing(NodeSizing::fixed(100.0, 60.0)),
    );
    let direct_edge = graph.add_edge(Edge::between_nodes(root, dst));
    let proxied_edge = graph.add_edge(Edge::between_nodes(child_id, dst));

    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    assert!(engine.set_view_collapsed(&store, root, Some(true)));
    engine.set_tool_mode(ToolMode::Cut);
    let _ = frame(&mut engine, &store);
    assert!(engine.view().is_edge_proxied(proxied_edge));
    assert!(!engine.view().is_edge_proxied(direct_edge));

    // The last segment reaches the wire even when the host sends no motion event.
    let context = InputContext::default();
    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(ViewPoint::new(210.0, 40.0), 1.0)),
        context,
    );
    let up = engine.dispatch(
        &mut store,
        CanvasInput::PointerUp(pointer(ViewPoint::new(210.0, 220.0), 1.1)),
        context,
    );
    assert!(up.events.iter().any(|event| matches!(event,
        CanvasEvent::EdgesCut { edges } if edges.as_slice() == [direct_edge]
    )));
    let receipt = expect_applied(up.last_apply_outcome().cloned());
    assert_eq!(receipt.delta.removed_edges, [direct_edge]);
    assert_eq!(receipt.summary.removed_edges, [direct_edge]);
    assert!(!store.graph().edges.contains_key(&direct_edge));
    assert!(store.graph().edges.contains_key(&proxied_edge));
}

#[test]
fn container_frame_header_drag_and_interior_marquee_excludes_enclosing_frame() {
    let mut graph = Graph::<&str, (), ()>::new();
    let mut frame_node = Node::new("frame", CanvasPoint::new(40.0, 40.0), "Section")
        .with_z_index(-1)
        .with_sizing(NodeSizing::fixed(460.0, 340.0));
    frame_node.is_container = true;
    let frame = graph.add_node(frame_node);
    let card_a = graph.add_node(
        Node::new("card", CanvasPoint::new(100.0, 120.0), "Card A")
            .with_container(frame)
            .with_sizing(NodeSizing::fixed(120.0, 70.0)),
    );
    let card_b = graph.add_node(
        Node::new("card", CanvasPoint::new(260.0, 120.0), "Card B")
            .with_container(frame)
            .with_sizing(NodeSizing::fixed(120.0, 70.0)),
    );

    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    let mount = engine.begin_frame(&store, VP);
    engine.finish_frame(&store, mount, []);
    let context = InputContext::default();

    let header = ViewPoint::new(120.0, 56.0);
    let interior = ViewPoint::new(120.0, 260.0);
    let hover_header = engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(header, 1.0)),
        context,
    );
    assert_eq!(hover_header.cursor, Some(CursorHint::Pointer));
    let hover_interior = engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(interior, 1.1)),
        context,
    );
    assert_eq!(hover_interior.cursor, Some(CursorHint::Default));

    let revisions = store.revisions();
    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(interior, 1.2)),
        context,
    );
    let up = engine.dispatch(
        &mut store,
        CanvasInput::PointerUp(pointer(interior, 1.3)),
        context,
    );
    assert!(up.last_apply_outcome().cloned().is_none());
    assert!(engine.view().selection().nodes.contains(&frame));
    assert_eq!(
        store.graph().nodes[&frame].pos,
        CanvasPoint::new(40.0, 40.0)
    );

    let from = ViewPoint::new(80.0, 100.0);
    let to = ViewPoint::new(400.0, 220.0);
    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(from, 2.0)),
        context,
    );
    engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(to, 2.1)),
        context,
    );
    assert!(engine.presentation(&store).marquee_rect.is_some());
    let up = engine.dispatch(
        &mut store,
        CanvasInput::PointerUp(pointer(to, 2.2)),
        context,
    );
    assert!(up.last_apply_outcome().cloned().is_none());
    assert_eq!(
        engine.view().selection().nodes,
        BTreeSet::from([card_a, card_b])
    );
    assert_eq!(store.revisions(), revisions);

    // Drag first from the header, then from the right border of the moved container.
    let mut moved_nodes = [frame, card_a, card_b];
    moved_nodes.sort_unstable();
    for (from, to, time, frame_pos) in [
        (
            ViewPoint::new(120.0, 54.0),
            ViewPoint::new(170.0, 84.0),
            3.0,
            CanvasPoint::new(90.0, 70.0),
        ),
        (
            ViewPoint::new(546.0, 260.0),
            ViewPoint::new(566.0, 260.0),
            4.0,
            CanvasPoint::new(110.0, 70.0),
        ),
    ] {
        engine.dispatch(
            &mut store,
            CanvasInput::PointerDown(pointer(from, time)),
            context,
        );
        engine.dispatch(
            &mut store,
            CanvasInput::PointerMove(pointer(to, time + 0.1)),
            context,
        );
        let up = engine.dispatch(
            &mut store,
            CanvasInput::PointerUp(pointer(to, time + 0.2)),
            context,
        );
        assert_eq!(
            expect_applied(up.last_apply_outcome().cloned())
                .delta
                .dirty_nodes,
            moved_nodes
        );
        assert_eq!(store.graph().nodes[&frame].pos, frame_pos);
        assert_eq!(
            store.graph().nodes[&card_a].pos,
            frame_pos + CanvasPoint::new(60.0, 80.0)
        );
        assert_eq!(
            store.graph().nodes[&card_b].pos,
            frame_pos + CanvasPoint::new(220.0, 80.0)
        );
    }

    // Opt out of handle-only container drag. Shift still forces an interior marquee.
    let mut profile = *engine.profile();
    profile.gestures.container_drag_header_height = None;
    engine.set_profile(profile);
    engine.select_node(&store, None);
    let mut sample = pointer(ViewPoint::new(150.0, 130.0), 5.0);
    sample.modifiers.shift = true;
    engine.dispatch(&mut store, CanvasInput::PointerDown(sample), context);
    sample.view_pos = ViewPoint::new(470.0, 260.0);
    sample.timestamp_secs = 5.1;
    engine.dispatch(&mut store, CanvasInput::PointerMove(sample), context);
    assert!(engine.presentation(&store).marquee_rect.is_some());
    sample.timestamp_secs = 5.2;
    let up = engine.dispatch(&mut store, CanvasInput::PointerUp(sample), context);
    assert!(up.last_apply_outcome().cloned().is_none());
    assert_eq!(
        engine.view().selection().nodes,
        BTreeSet::from([card_a, card_b])
    );
}

#[test]
fn drop_zone_tightened_merge_alt_only_and_dify_right_ctrl_cut() {
    let mut graph = Graph::<&str, (), ()>::new();
    let target = graph.add_node(
        Node::new("card", CanvasPoint::new(200.0, 100.0), "Target")
            .with_sizing(NodeSizing::fixed(200.0, 100.0)),
    );
    let dragged = graph.add_node(
        Node::new("card", CanvasPoint::new(20.0, 100.0), "Dragged")
            .with_sizing(NodeSizing::fixed(100.0, 60.0)),
    );
    let wire_dst = graph.add_node(
        Node::new("card", CanvasPoint::new(520.0, 100.0), "WireDst")
            .with_sizing(NodeSizing::fixed(100.0, 60.0)),
    );
    let wire = graph.add_edge(Edge::between_nodes(target, wire_dst));

    let mut store = GraphStore::new(graph);
    let mut profile = jellyflow::CanvasProfile::mindmap();
    assert_eq!(profile.drop.merge_mode, DropMergeMode::Disabled);
    profile.drop.merge_mode = jellyflow::DropMergeMode::AltOnly;
    let mut engine = CanvasEngine::new(profile);
    let _ = frame(&mut engine, &store);
    let defaults = CanvasProfile::default().gestures;
    assert_eq!(defaults.node_drag_threshold_px, 4.0);
    assert_eq!(defaults.connection_drag_threshold_px, 4.0);
    assert_eq!(defaults.canvas_drag_threshold_px, 5.0);
    assert_eq!(
        profile.drop.child_zone,
        ChildDropZoneMode::BodyEdgeRatio(0.36)
    );
    assert_eq!(profile.drop.merge_mode, DropMergeMode::AltOnly);

    let drop_at = |x, policy, modifiers| {
        evaluate_drop_zone(
            &store,
            engine.view(),
            CanvasPoint::new(x, 150.0),
            DragSubject::Node(dragged),
            &Default::default(),
            &Default::default(),
            policy,
            modifiers,
            engine.viewport().zoom,
        )
        .intent
    };
    let mut center_zone = profile.drop;
    center_zone.merge_mode = DropMergeMode::CenterZone;
    let no_mods = ModifiersState::default();
    let left = DropIntent::AsChild {
        parent: target,
        side: BranchSide::Left,
    };
    let right = DropIntent::AsChild {
        parent: target,
        side: BranchSide::Right,
    };
    let merge = DropIntent::MergeInto { target };
    assert_eq!(drop_at(264.0, center_zone, no_mods), left);
    assert_eq!(drop_at(336.0, center_zone, no_mods), right);
    assert_eq!(drop_at(300.0, center_zone, no_mods), merge);
    let mut alt = no_mods;
    alt.alt = true;
    assert_eq!(drop_at(305.0, profile.drop, no_mods), right);
    assert_eq!(drop_at(305.0, profile.drop, alt), merge);

    let context = InputContext::default();
    let mut sample = pointer(ViewPoint::new(305.0, 150.0), 1.0);
    engine.dispatch(
        &mut store,
        CanvasInput::ExternalDrag(ExternalDragInput::Enter {
            payload_id: "excerpt-1".into(),
            sample,
        }),
        context,
    );
    for (modifiers, intent, time) in [
        (no_mods, right, 1.1),
        (alt, merge, 1.2),
        (no_mods, right, 1.3),
    ] {
        sample.modifiers = modifiers;
        sample.timestamp_secs = time;
        engine.dispatch(
            &mut store,
            CanvasInput::ExternalDrag(ExternalDragInput::Move(sample)),
            context,
        );
        assert_eq!(
            engine.presentation(&store).drop_preview.unwrap().intent,
            intent
        );
    }
    // Holding Alt only on the final sample must still request and commit the host's merge.
    sample.modifiers = alt;
    sample.timestamp_secs = 1.4;
    let external = engine.dispatch_with_drop_handler(
        &mut store,
        CanvasInput::ExternalDrag(ExternalDragInput::Drop(sample)),
        context,
        |source, _, request| {
            assert_eq!(request.preview.intent, merge);
            assert_eq!(request.external_payload_id.as_deref(), Some("excerpt-1"));
            let mut batch = request.default_batch;
            batch.changes.push(GraphChange::SetNodesMuted {
                nodes: vec![dragged],
                muted: true,
            });
            DropCommitOutcome::from_apply(source.apply_change_batch(&batch), true)
        },
    );
    assert_eq!(
        expect_applied(external.last_apply_outcome().cloned())
            .delta
            .dirty_nodes,
        [dragged]
    );
    assert!(external.events.iter().any(|event| matches!(event,
        CanvasEvent::DropCommitted { preview, external_payload_id: Some(id), .. }
            if preview.intent == merge && id == "excerpt-1"
    )));

    // Dify requires an explicit opt-in for Ctrl+right-button cutting. Blueprint enables it.
    profile.bindings = InputBindings::for_preset(InputPreset::Dify);
    engine.set_profile(profile);
    assert!(!engine.profile().bindings.right_ctrl_cut);
    let mut cut_from = pointer(ViewPoint::new(460.0, 40.0), 2.0);
    cut_from.button = PointerButton::Right;
    cut_from.modifiers.control = true;
    let mut cut_to = cut_from;
    cut_to.view_pos = ViewPoint::new(460.0, 220.0);
    cut_to.timestamp_secs = 2.1;
    engine.dispatch(&mut store, CanvasInput::PointerDown(cut_from), context);
    let dify = engine.dispatch(&mut store, CanvasInput::PointerUp(cut_to), context);
    assert!(dify.last_apply_outcome().cloned().is_none());
    assert!(
        !dify
            .events
            .iter()
            .any(|event| matches!(event, CanvasEvent::EdgesCut { .. }))
    );
    assert!(store.graph().edges.contains_key(&wire));

    profile.bindings.right_ctrl_cut = true;
    engine.set_profile(profile);
    cut_from.timestamp_secs = 3.0;
    cut_to.timestamp_secs = 3.1;
    engine.dispatch(&mut store, CanvasInput::PointerDown(cut_from), context);
    let opted_in = engine.dispatch(&mut store, CanvasInput::PointerUp(cut_to), context);
    assert!(opted_in.events.iter().any(|event| matches!(event,
        CanvasEvent::EdgesCut { edges } if edges.as_slice() == [wire]
    )));
    assert_eq!(
        expect_applied(opted_in.last_apply_outcome().cloned())
            .delta
            .removed_edges,
        [wire]
    );
    assert!(!store.graph().edges.contains_key(&wire));

    profile.bindings = InputBindings::for_preset(InputPreset::Blueprint);
    engine.set_profile(profile);
    assert!(engine.profile().bindings.right_ctrl_cut);
}
