//! Comprehensive contract & P1 regression suite for Jellyflow v1 architecture
//! (ADR-0001 through ADR-0003).

use jellyflow::{
    AxisSize, BranchSide, CanvasEngine, CanvasEvent, CanvasKeyAction, CanvasPoint, CanvasRect,
    CanvasSize, CanvasView, ChangeOrigin, CursorHint, DropIntent, DropMergeMode, DropZoneConfig,
    Edge, EdgeAnchor, EdgeEndpointPosition, EdgeId, EdgeKind, EdgeMarkerKind, EdgePathRef,
    EdgePosition, EdgeRoute, FloatingStrategy, Graph, GraphPolicy, GraphSource, GraphStore,
    HandlePosition, InputPreset, InteractionConfig, LayoutAnimator, MeasurementKind,
    ModifiersState, Node, NodeExtent, NodeLod, NodeSizing, PathCommand, PointerButton,
    PointerCaptureEffect, Port, PortCapacity, PortDirection, PortId, RenderLayoutOptions,
    ResizeHandle, SelectionMode, ToolMode, ViewPoint, ViewSize, ViewportTransform,
    evaluate_drop_zone, evaluate_drop_zone_with_modifiers, resolve_edge_path,
};

const VP: ViewSize = ViewSize::new(1200.0, 800.0);

fn build_study_mindmap() -> (
    GraphStore<String>,
    jellyflow::NodeId,
    jellyflow::NodeId,
    jellyflow::NodeId,
    jellyflow::NodeId,
    jellyflow::EdgeId,
) {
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
fn p1_regression_live_resize_edges_and_escape_cancel_preserve_canonical_geometry() {
    let (store, root, b, _c, _d, _ref_edge) = build_study_mindmap();
    let policy = store.policy();
    let mut engine = CanvasEngine::default();
    engine.sync(&store);

    // Report canonical Full-LOD size for root (240 fixed width x 140 auto measured height).
    let canonical_rect = CanvasRect::new(
        CanvasPoint::new(100.0, 200.0),
        CanvasSize::new(240.0, 140.0),
    );
    assert!(engine.view.set_node_geometry(
        &store,
        root,
        canonical_rect,
        None,
        MeasurementKind::Canonical
    ));
    assert_eq!(
        engine.view.node_size(root),
        Some(CanvasSize::new(240.0, 140.0))
    );

    // PresentationOnly measurement (e.g. from Overview LOD card) MUST NOT overwrite canonical size!
    assert!(!engine.view.set_node_geometry(
        &store,
        root,
        CanvasRect::new(CanvasPoint::new(100.0, 200.0), CanvasSize::new(80.0, 40.0)),
        None,
        MeasurementKind::PresentationOnly
    ));
    assert_eq!(
        engine.view.node_size(root),
        Some(CanvasSize::new(240.0, 140.0))
    );

    // Begin dragging Right resize handle on root (fixed width + auto height).
    let start = ViewPoint::new(340.0, 270.0);
    let dragged = ViewPoint::new(440.0, 290.0);
    engine.session.on_resize_handle_down(
        &store,
        &mut engine.view,
        root,
        ResizeHandle::Right,
        start,
        &policy,
    );
    engine
        .session
        .on_pointer_move(&store, &mut engine.view, dragged, VP, &policy, None);

    // Live resize preview preserves AxisSize::Auto height while updating width!
    let preview = engine.session.controller().resizing_node().unwrap();
    assert_eq!(preview.sizing.height, AxisSize::Auto);
    assert!(preview.rect.size.width > 300.0);

    // Phase B edge paint plan MUST emit a Dynamic path tracking the live resized right border!
    let (pres, _plan) = engine.plan_frame(
        &store,
        &policy,
        RenderLayoutOptions::default().with_viewport_size(VP),
    );
    let edges = engine.plan_edges(&store, VP, &pres);
    let root_to_b = edges
        .resting_edges
        .iter()
        .find(|item| {
            let f = store.edge(item.edge).unwrap();
            f.source == root && f.target == b
        })
        .expect("root->b edge present");
    assert!(
        matches!(root_to_b.path, EdgePathRef::Dynamic(_)),
        "incident edge must dynamically follow live node resize"
    );

    // Pressing Escape cancels resize cleanly and leaves canonical size & resting rect intact!
    let esc =
        engine
            .session
            .on_key_action(&store, &mut engine.view, CanvasKeyAction::Escape, &policy);
    assert!(esc.changes().is_empty());
    assert!(engine.session.controller().resizing_node().is_none());
    assert_eq!(
        engine.view.node_size(root),
        Some(CanvasSize::new(240.0, 140.0))
    );
    assert_eq!(
        engine.view.node_rect(&store, root).unwrap().size,
        CanvasSize::new(240.0, 140.0)
    );
}

#[test]
fn p1_regression_document_swap_at_zero_revision_always_resyncs() {
    let mut g1: Graph = Graph::new();
    let n1 = g1.add_node(Node::new("a", CanvasPoint::new(10.0, 20.0), ()));
    let store1 = GraphStore::new(g1);

    let mut g2: Graph = Graph::new();
    let n2 = g2.add_node(Node::new("b", CanvasPoint::new(500.0, 600.0), ()));
    let store2 = GraphStore::new(g2);

    // Both fresh stores start at identical revisions (0, 0, 0), but distinct GraphId!
    assert_eq!(store1.revisions(), store2.revisions());
    assert_ne!(store1.source_id(), store2.source_id());

    let mut view = CanvasView::new();
    view.sync_graph(&store1);
    assert!(view.is_node_effectively_visible(n1));
    assert!(!view.is_node_effectively_visible(n2));

    // Switching to store2 MUST flush store1 caches and load store2!
    view.sync_graph(&store2);
    assert!(!view.is_node_effectively_visible(n1));
    assert!(view.is_node_effectively_visible(n2));
    assert_eq!(
        view.node_rect(&store2, n2).unwrap().origin,
        CanvasPoint::new(500.0, 600.0)
    );
}

#[test]
fn semantic_drag_drop_reparent_external_drop_and_cycle_guard() {
    let (mut store, root, b, c, d, _ref_edge) = build_study_mindmap();
    let policy = store.policy();
    let mut engine = CanvasEngine::default();
    engine.sync(&store);

    // Set canonical sizes so bounding rects are crisp.
    for (id, pos) in [
        (root, CanvasPoint::new(100.0, 200.0)),
        (b, CanvasPoint::new(420.0, 120.0)),
        (c, CanvasPoint::new(740.0, 120.0)),
        (d, CanvasPoint::new(420.0, 300.0)),
    ] {
        engine.view.set_node_geometry(
            &store,
            id,
            CanvasRect::new(pos, CanvasSize::new(240.0, 100.0)),
            None,
            MeasurementKind::Canonical,
        );
    }

    // 1. Drag Sibling D onto the right outer edge of Branch B -> AsChild { parent: b, side: Right }!
    let start_d = ViewPoint::new(500.0, 350.0);
    let drop_on_b_right = ViewPoint::new(645.0, 170.0); // B spans x=[420..660], y=[120..220]
    engine.session.on_node_drag_down(
        &store,
        &mut engine.view,
        d,
        start_d,
        ModifiersState::default(),
        &policy,
    );
    engine
        .session
        .on_pointer_move(&store, &mut engine.view, drop_on_b_right, VP, &policy, None);
    let preview = engine.session.drop_preview(&store, &engine.view).unwrap();
    assert_eq!(
        preview.intent,
        DropIntent::AsChild {
            parent: b,
            side: BranchSide::Right
        }
    );

    let up = engine.session.on_pointer_up(
        &store,
        &mut engine.view,
        Some(PointerButton::Left),
        drop_on_b_right,
        &policy,
        None,
    );
    let report = engine
        .apply_effects(&mut store, &up)
        .expect("batch applied");
    assert!(report.applied);
    assert_eq!(store.graph().nodes[&d].branch_parent, Some(b));

    // 2. Dragging Root onto its own descendant C MUST NOT propose C as a drop target (cycle guard)!
    let start_root = ViewPoint::new(150.0, 250.0);
    let over_c = ViewPoint::new(860.0, 170.0);
    engine.session.on_node_drag_down(
        &store,
        &mut engine.view,
        root,
        start_root,
        ModifiersState::default(),
        &policy,
    );
    engine
        .session
        .on_pointer_move(&store, &mut engine.view, over_c, VP, &policy, None);
    let guarded = engine.session.drop_preview(&store, &engine.view).unwrap();
    assert!(
        matches!(guarded.intent, DropIntent::Canvas { .. }),
        "parent cannot drop onto its own descendant: got {guarded:?}"
    );
    engine.session.on_cancel();

    // 3. External drag-in (PDF excerpt dragged from a reader pane) onto center of Leaf C -> MergeInto!
    let center_c = ViewPoint::new(860.0, 170.0);
    engine.session.on_external_drag_enter(
        &store,
        &engine.view,
        center_c,
        Some("pdf_excerpt_42".into()),
    );
    let ext_drop = engine
        .session
        .on_external_drag_drop(&store, &engine.view, center_c);
    assert!(ext_drop.events.iter().any(|ev| matches!(
        ev,
        CanvasEvent::DropCommitted {
            preview: jellyflow::DropPreview {
                intent: DropIntent::MergeInto { target },
                ..
            },
            external_payload_id: Some(pid),
            ..
        } if *target == c && pid == "pdf_excerpt_42"
    )));
}

#[test]
fn multi_tier_lod_lasso_selection_topological_keys_and_layout_animator() {
    let (mut store, root, b, c, d, _ref_edge) = build_study_mindmap();
    let policy = store.policy();
    let mut engine = CanvasEngine::default();
    engine.sync(&store);

    // 1. Multi-tier semantic LOD assignment by zoom.
    let opts = RenderLayoutOptions::default()
        .with_viewport_size(VP)
        .with_lod_thresholds(Some(0.65), Some(0.30));

    engine.view.viewport = ViewportTransform::new(CanvasPoint::default(), 1.0).unwrap();
    let (_, full_plan) = engine.plan_frame(&store, &policy, opts);
    assert_eq!(full_plan.lod, NodeLod::Full);
    assert!(
        full_plan
            .foreground_nodes
            .iter()
            .all(|n| n.lod == NodeLod::Full)
    );

    engine.view.viewport = ViewportTransform::new(CanvasPoint::default(), 0.5).unwrap();
    let (_, compact_plan) = engine.plan_frame(&store, &policy, opts);
    assert_eq!(compact_plan.lod, NodeLod::Compact);
    assert!(!compact_plan.overview_mode);

    engine.view.viewport = ViewportTransform::new(CanvasPoint::default(), 0.2).unwrap();
    let (_, overview_plan) = engine.plan_frame(&store, &policy, opts);
    assert_eq!(overview_plan.lod, NodeLod::Overview);
    assert!(overview_plan.overview_mode);

    // Reset zoom to 1.0 for interaction checks.
    engine.view.viewport = ViewportTransform::default();

    // 2. Topological keyboard navigation: root -> first child (b) -> next sibling (d) -> parent (root).
    engine
        .view
        .selection
        .select_node(root, SelectionMode::Replace);
    engine.session.on_key_action(
        &store,
        &mut engine.view,
        CanvasKeyAction::NavigateFirstChild,
        &policy,
    );
    assert!(engine.view.selection.nodes.contains(&b));
    engine.session.on_key_action(
        &store,
        &mut engine.view,
        CanvasKeyAction::NavigateNextSibling,
        &policy,
    );
    assert!(engine.view.selection.nodes.contains(&d));
    engine.session.on_key_action(
        &store,
        &mut engine.view,
        CanvasKeyAction::NavigateParent,
        &policy,
    );
    assert!(engine.view.selection.nodes.contains(&root));

    // 3. Lasso polygon selection selects only enclosed nodes.
    engine.session.set_tool_mode(ToolMode::Lasso);
    let mods = ModifiersState::default();
    engine.session.on_canvas_pointer_down(
        &store,
        &mut engine.view,
        PointerButton::Left,
        ViewPoint::new(380.0, 80.0),
        mods,
        &policy,
    );
    for pt in [
        ViewPoint::new(700.0, 80.0),
        ViewPoint::new(700.0, 260.0),
        ViewPoint::new(380.0, 260.0),
    ] {
        engine
            .session
            .on_pointer_move(&store, &mut engine.view, pt, VP, &policy, None);
    }
    engine.session.on_pointer_up(
        &store,
        &mut engine.view,
        Some(PointerButton::Left),
        ViewPoint::new(380.0, 260.0),
        &policy,
        None,
    );
    assert!(engine.view.selection.nodes.contains(&b));
    assert!(!engine.view.selection.nodes.contains(&root));
    assert!(!engine.view.selection.nodes.contains(&c));

    // 4. LayoutAnimator smoothly interpolates node positions and settles to zero idle ticks!
    let before = engine.capture_layout_snapshot(&store);
    store
        .move_nodes([(c, CanvasPoint::new(900.0, 220.0))])
        .unwrap();
    engine.sync(&store);
    assert!(engine.animate_layout_from(&before, &store));
    assert!(engine.session.needs_tick());

    let mid = engine
        .session
        .on_tick(&store, &mut engine.view, 0.11, VP, &policy, None);
    assert!(mid.needs_redraw);
    assert!(mid.needs_tick);
    let pres = engine.session.presentation(&store, &engine.view);
    let anim_pos = pres.node_visual_overrides[&c];
    assert!(anim_pos.x > 740.0 && anim_pos.x < 900.0);

    let settled = engine
        .session
        .on_tick(&store, &mut engine.view, 0.25, VP, &policy, None);
    assert!(settled.needs_redraw);
    assert!(!settled.needs_tick);
    assert!(!engine.session.layout_animator().is_active());

    // Respect reduce_motion toggle.
    let mut anim = LayoutAnimator::default();
    anim.reduce_motion = true;
    assert!(!anim.animate_node(c, CanvasPoint::new(0.0, 0.0), CanvasPoint::new(500.0, 0.0)));
    assert!(!anim.is_active());

    // 5. Traversal queries work deterministically.
    assert_eq!(engine.view.ancestors(c), vec![b, root]);
    assert_eq!(engine.view.descendants(root), vec![b, c, d]);
    let path = engine
        .view
        .shortest_path(&store, root, c)
        .expect("shortest path");
    assert_eq!(path.len(), 3);
    assert_eq!(path[0], root);
    assert_eq!(path[2], c);
    assert!(path[1] == b || path[1] == d);
}

#[test]
fn container_extent_clamping_and_expand_container_work() {
    let mut g: Graph = Graph::new();
    let container = g.add_node(Node::container_frame(
        "frame",
        CanvasRect::new(CanvasPoint::new(0.0, 0.0), CanvasSize::new(300.0, 200.0)),
        (),
    ));
    let clamped_child = g.add_node(
        Node::new("clamped", CanvasPoint::new(40.0, 40.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 60.0))
            .with_container(container)
            .with_extent(NodeExtent::Container),
    );
    let expanding_child = g.add_node(
        Node::new("expanding", CanvasPoint::new(180.0, 40.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 60.0))
            .with_container(container)
            .with_expand_container(true),
    );

    let mut store = GraphStore::new(g);
    let policy = store.policy();
    let mut cfg = InteractionConfig::default();
    cfg.alignment_snap_px = None;
    cfg.enable_semantic_drop = false;
    let mut engine = CanvasEngine::new(cfg);
    engine.sync(&store);

    // Drag clamped_child far to the right (x + 500) -> clamped inside container [0..300]!
    engine.session.on_node_drag_down(
        &store,
        &mut engine.view,
        clamped_child,
        ViewPoint::new(80.0, 70.0),
        ModifiersState::default(),
        &policy,
    );
    engine.session.on_pointer_move(
        &store,
        &mut engine.view,
        ViewPoint::new(580.0, 70.0),
        VP,
        &policy,
        None,
    );
    let up1 = engine.session.on_pointer_up(
        &store,
        &mut engine.view,
        Some(PointerButton::Left),
        ViewPoint::new(580.0, 70.0),
        &policy,
        None,
    );
    engine.apply_effects(&mut store, &up1);
    assert!(
        store.graph().nodes[&clamped_child].pos.x <= 200.1,
        "clamped child must stay inside container right edge (width 100 inside 300)"
    );

    // Drag expanding_child past container right edge -> container auto-expands!
    engine.session.on_node_drag_down(
        &store,
        &mut engine.view,
        expanding_child,
        ViewPoint::new(200.0, 70.0),
        ModifiersState::default(),
        &policy,
    );
    engine.session.on_pointer_move(
        &store,
        &mut engine.view,
        ViewPoint::new(400.0, 70.0),
        VP,
        &policy,
        None,
    );
    let up2 = engine.session.on_pointer_up(
        &store,
        &mut engine.view,
        Some(PointerButton::Left),
        ViewPoint::new(400.0, 70.0),
        &policy,
        None,
    );
    engine.apply_effects(&mut store, &up2);
    let expanded_width = store.graph().nodes[&container]
        .sizing
        .explicit_width()
        .expect("container fixed width updated");
    assert!(
        expanded_width > 400.0,
        "container should auto-expand, got {expanded_width}"
    );

    // Stale topology revision detection on GraphCommandTarget!
    let stale_batch = jellyflow::ChangeBatch::new(
        vec![jellyflow::GraphChange::MoveNodes(vec![(
            expanding_child,
            CanvasPoint::new(0.0, 0.0),
        )])],
        Some(9999),
    );
    let report = store.apply_change_batch(&stale_batch);
    assert!(!report.applied);
    assert!(report.error.is_some());

    // Reference links bypass allow_cycles=false; double-click event works.
    let dc = engine
        .session
        .on_double_click(&store, &engine.view, ViewPoint::new(50.0, 50.0));
    assert!(matches!(
        dc.events.as_slice(),
        [CanvasEvent::NodeDoubleClicked { .. }]
    ));
    let _ = (ChangeOrigin::User, HandlePosition::Right);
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
    let policy = GraphPolicy::default();
    engine.sync(&store);
    engine.session.set_tool_mode(ToolMode::Cut);

    // Slice vertically through both horizontal edges between x=100 and x=300.
    let down = engine.session.on_canvas_pointer_down(
        &store,
        &mut engine.view,
        PointerButton::Left,
        ViewPoint::new(200.0, 10.0),
        ModifiersState::default(),
        &policy,
    );
    assert_eq!(
        down.capture,
        PointerCaptureEffect::Capture(PointerButton::Left)
    );

    let mv = engine.session.on_pointer_move(
        &store,
        &mut engine.view,
        ViewPoint::new(200.0, 200.0),
        VP,
        &policy,
        None,
    );
    assert!(mv.needs_redraw);
    let pres = engine.session.presentation(&store, &engine.view);
    assert!(pres.cut_edges.contains(&e1));
    assert!(pres.cut_edges.contains(&e2));

    let up = engine.session.on_pointer_up(
        &store,
        &mut engine.view,
        Some(PointerButton::Left),
        ViewPoint::new(200.0, 200.0),
        &policy,
        None,
    );
    assert!(up.events.iter().any(|ev| matches!(
        ev,
        CanvasEvent::EdgesCut { edges } if edges.len() == 2
    )));
    engine.apply_effects(&mut store, &up);
    assert!(store.graph().edges.is_empty());

    // One single Undo restores both sliced edges!
    assert!(store.undo());
    assert_eq!(store.graph().edges.len(), 2);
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
    let mut engine = CanvasEngine::default();
    engine.sync(&store);

    // Default mindmap drop zone does NOT hijack edge splice (preserving InsideContainer).
    let mut excluded = rustc_hash::FxHashSet::default();
    excluded.insert(mid);
    let default_preview = evaluate_drop_zone(
        &store,
        &engine.view,
        CanvasPoint::new(230.0, 110.0),
        &excluded,
        DropZoneConfig::default(),
    );
    assert!(!matches!(
        default_preview.intent,
        DropIntent::SpliceEdge { .. }
    ));

    // Shader Graph drop zone yields `DropIntent::SpliceEdge` over the midpoint (230, 110).
    let preview = evaluate_drop_zone(
        &store,
        &engine.view,
        CanvasPoint::new(230.0, 110.0),
        &excluded,
        DropZoneConfig::shader_graph(),
    );
    assert_eq!(preview.target_edge, Some(edge_id));
    assert!(matches!(
        preview.intent,
        DropIntent::SpliceEdge { edge, .. } if edge == edge_id
    ));

    // Splice atomically and verify markers, label, and Undo/Redo round-trip!
    let (e1, e2) = store
        .splice_node_onto_edge(edge_id, mid, EdgeAnchor::default(), EdgeAnchor::default())
        .expect("splice succeeds");
    assert!(!store.graph().edges.contains_key(&edge_id));
    assert_eq!(
        store.graph().edges[&e1].target_marker,
        EdgeMarkerKind::Diamond
    );
    assert_eq!(store.graph().edges[&e1].label.as_deref(), Some("signal"));
    assert_eq!(store.graph().edges[&e2].source, mid);
    assert_eq!(store.graph().edges[&e2].target, b);

    assert!(store.undo());
    assert!(store.graph().edges.contains_key(&edge_id));
    assert_eq!(store.graph().edges.len(), 1);

    assert!(store.redo());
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

    let store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    engine.sync(&store);

    // Without min_node_hit_size, 8px outside the 10x10 knot misses.
    assert_eq!(
        engine.view.pick_node(&store, ViewPoint::new(214.0, 205.0)),
        None
    );
    // With min_node_hit_size = 24.0, clicking near the tiny reroute dot hits reliably!
    engine.view.set_min_node_hit_size(Some(24.0));
    assert_eq!(
        engine.view.pick_node(&store, ViewPoint::new(214.0, 205.0)),
        Some(knot)
    );

    // Phase A populates visible_edges and Phase B reuses them cleanly.
    let policy = GraphPolicy::default();
    let (pres, layout_plan) = engine.plan_frame(
        &store,
        &policy,
        RenderLayoutOptions::default().with_viewport_size(VP),
    );
    assert_eq!(layout_plan.visible_edges, vec![eid]);
    let edge_plan = engine.plan_edges_from_layout(&store, VP, &pres, &layout_plan);
    assert_eq!(edge_plan.resting_edges.len(), 1);
    assert_eq!(edge_plan.resting_edges[0].edge, eid);

    // Widening viewport invalidates Phase A's cached visible_edges and falls back safely.
    let narrow_vp = ViewSize::new(100.0, 100.0);
    let (narrow_pres, narrow_plan) = engine.plan_frame(
        &store,
        &policy,
        RenderLayoutOptions::default().with_viewport_size(narrow_vp),
    );
    assert!(narrow_plan.visible_edges.is_empty());
    let wide_plan = engine.plan_edges_from_layout(&store, VP, &narrow_pres, &narrow_plan);
    assert_eq!(wide_plan.resting_edges.len(), 1);

    // At 0.5x zoom, min_node_hit_size = 24 screen px still spans 48 canvas px around the knot!
    engine.view.viewport = ViewportTransform::new(CanvasPoint::default(), 0.5).unwrap();
    // Knot center is (205, 205) canvas -> (102.5, 102.5) screen. Click 10px away in screen space -> hits!
    assert_eq!(
        engine.view.pick_node(&store, ViewPoint::new(112.0, 102.5)),
        Some(knot)
    );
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
    edge.route = EdgeRoute::Polyline;
    edge.waypoints = vec![CanvasPoint::new(120.0, 60.0), CanvasPoint::new(280.0, 60.0)];
    edge.deletable = Some(false);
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
    assert_eq!(store.graph().edges[&e1].deletable, Some(false));
    assert_eq!(store.graph().edges[&e2].deletable, Some(false));
    assert_eq!(store.graph().edges[&e1].interaction_width, Some(28.0));
    assert_eq!(store.graph().edges[&e2].interaction_width, Some(28.0));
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

    let store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    engine.sync(&store);
    // Collapse `root` so `child -> dst` is proxied onto `root -> dst`!
    engine.view.set_view_collapsed(&store, root, Some(true));
    engine.view.refresh_routes(&store);
    assert!(engine.view.is_edge_proxied(proxied_edge));
    assert!(!engine.view.is_edge_proxied(direct_edge));

    engine.session.set_tool_mode(ToolMode::Cut);
    let policy = GraphPolicy::default();
    // Press at (210, 40) and release directly at (210, 220) WITHOUT an intermediate pointer_move!
    let _ = engine.session.on_canvas_pointer_down(
        &store,
        &mut engine.view,
        PointerButton::Left,
        ViewPoint::new(210.0, 40.0),
        ModifiersState::default(),
        &policy,
    );
    let up = engine.session.on_pointer_up(
        &store,
        &mut engine.view,
        Some(PointerButton::Left),
        ViewPoint::new(210.0, 220.0),
        &policy,
        None,
    );
    let cut_edges: Vec<EdgeId> = up
        .events
        .iter()
        .find_map(|e| match e {
            CanvasEvent::EdgesCut { edges } => Some(edges.clone()),
            _ => None,
        })
        .unwrap_or_default();
    assert_eq!(
        cut_edges,
        vec![direct_edge],
        "release flick must cut direct_edge and ignore proxied_edge"
    );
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
    engine.sync(&store);
    let policy = GraphPolicy::default();

    // 1. Hovering header vs. empty interior updates CursorHint accurately.
    let _ = engine.session.on_pointer_move(
        &store,
        &mut engine.view,
        ViewPoint::new(120.0, 56.0),
        VP,
        &policy,
        None,
    );
    assert_eq!(
        engine.session.controller().cursor_hint(),
        CursorHint::Pointer
    );

    let _ = engine.session.on_pointer_move(
        &store,
        &mut engine.view,
        ViewPoint::new(120.0, 260.0),
        VP,
        &policy,
        None,
    );
    assert_eq!(
        engine.session.controller().cursor_hint(),
        CursorHint::Default
    );

    // 2. Plain click in interior still selects the frame without moving it.
    let _ = engine.session.on_node_drag_down(
        &store,
        &mut engine.view,
        frame,
        ViewPoint::new(120.0, 260.0),
        ModifiersState::default(),
        &policy,
    );
    let up = engine.session.on_pointer_up(
        &store,
        &mut engine.view,
        Some(PointerButton::Left),
        ViewPoint::new(120.0, 260.0),
        &policy,
        None,
    );
    assert!(up.batch.is_empty());
    assert!(engine.view.selection.nodes.contains(&frame));
    assert_eq!(
        store.graph().nodes[&frame].pos,
        CanvasPoint::new(40.0, 40.0)
    );

    // 3. Dragging inside interior starts Marquee and selects inner cards ONLY (excludes enclosing frame).
    let _ = engine.session.on_node_drag_down(
        &store,
        &mut engine.view,
        frame,
        ViewPoint::new(80.0, 100.0),
        ModifiersState::default(),
        &policy,
    );
    let _ = engine.session.on_pointer_move(
        &store,
        &mut engine.view,
        ViewPoint::new(400.0, 220.0),
        VP,
        &policy,
        None,
    );
    assert!(
        engine
            .session
            .presentation(&store, &engine.view)
            .marquee_rect
            .is_some()
    );
    let up_marquee = engine.session.on_pointer_up(
        &store,
        &mut engine.view,
        Some(PointerButton::Left),
        ViewPoint::new(400.0, 220.0),
        &policy,
        None,
    );
    assert!(up_marquee.batch.is_empty());
    assert!(engine.view.selection.nodes.contains(&card_a));
    assert!(engine.view.selection.nodes.contains(&card_b));
    assert!(
        !engine.view.selection.nodes.contains(&frame),
        "marquee completely inside an enclosing frame must not select the frame itself"
    );
    assert_eq!(
        store.graph().nodes[&frame].pos,
        CanvasPoint::new(40.0, 40.0)
    );

    // 4. Dragging the frame header (y = 54) moves the frame and its members together.
    let _ = engine.session.on_node_drag_down(
        &store,
        &mut engine.view,
        frame,
        ViewPoint::new(120.0, 54.0),
        ModifiersState::default(),
        &policy,
    );
    let _ = engine.session.on_pointer_move(
        &store,
        &mut engine.view,
        ViewPoint::new(170.0, 84.0),
        VP,
        &policy,
        None,
    );
    let up_header = engine.session.on_pointer_up(
        &store,
        &mut engine.view,
        Some(PointerButton::Left),
        ViewPoint::new(170.0, 84.0),
        &policy,
        None,
    );
    assert!(!up_header.batch.is_empty());
    store.apply_changes(up_header.changes()).unwrap();
    engine.sync(&store);
    assert_eq!(
        store.graph().nodes[&frame].pos,
        CanvasPoint::new(90.0, 70.0)
    );
    assert_eq!(
        store.graph().nodes[&card_a].pos,
        CanvasPoint::new(150.0, 150.0)
    );
    assert_eq!(
        store.graph().nodes[&card_b].pos,
        CanvasPoint::new(310.0, 150.0)
    );

    // 5. Dragging the frame's outer right border strip (x = 90 + 460 - 4 = 546) also moves the frame.
    let _ = engine.session.on_node_drag_down(
        &store,
        &mut engine.view,
        frame,
        ViewPoint::new(546.0, 260.0),
        ModifiersState::default(),
        &policy,
    );
    let _ = engine.session.on_pointer_move(
        &store,
        &mut engine.view,
        ViewPoint::new(566.0, 260.0),
        VP,
        &policy,
        None,
    );
    let up_border = engine.session.on_pointer_up(
        &store,
        &mut engine.view,
        Some(PointerButton::Left),
        ViewPoint::new(566.0, 260.0),
        &policy,
        None,
    );
    store.apply_changes(up_border.changes()).unwrap();
    engine.sync(&store);
    assert_eq!(
        store.graph().nodes[&frame].pos,
        CanvasPoint::new(110.0, 70.0)
    );

    // 6. Opt-out (`container_drag_header_height = None`): plain interior drags frame, Shift+Drag forces marquee.
    engine.session.controller_mut().config = engine
        .session
        .controller()
        .config
        .with_container_drag_header_height(None);
    engine.view.selection.clear();
    let shift = ModifiersState {
        shift: true,
        ..Default::default()
    };
    let _ = engine.session.on_node_drag_down(
        &store,
        &mut engine.view,
        frame,
        ViewPoint::new(150.0, 130.0),
        shift,
        &policy,
    );
    let _ = engine.session.on_pointer_move(
        &store,
        &mut engine.view,
        ViewPoint::new(470.0, 260.0),
        VP,
        &policy,
        None,
    );
    assert!(
        engine
            .session
            .presentation(&store, &engine.view)
            .marquee_rect
            .is_some(),
        "Shift+Drag inside frame must force marquee even when header-only drag is disabled"
    );
    let _ = engine.session.on_pointer_up(
        &store,
        &mut engine.view,
        Some(PointerButton::Left),
        ViewPoint::new(470.0, 260.0),
        &policy,
        None,
    );
    assert!(engine.view.selection.nodes.contains(&card_a));
    assert!(engine.view.selection.nodes.contains(&card_b));
    assert!(!engine.view.selection.nodes.contains(&frame));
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

    let store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    engine.sync(&store);

    // 1. Default drag thresholds are raised (4px node/connection, 5px canvas).
    let defaults = InteractionConfig::default();
    assert_eq!(defaults.node_drag_threshold_px, 4.0);
    assert_eq!(defaults.connection_drag_threshold_px, 4.0);
    assert_eq!(defaults.canvas_drag_threshold_px, 5.0);

    // 2. Default DropZoneConfig::mindmap() shrinks center MergeInto to [0.36, 0.64] (28% wide).
    let dragged_set: rustc_hash::FxHashSet<_> = [dragged].into_iter().collect();
    let mindmap_cfg = DropZoneConfig::mindmap();
    assert!((mindmap_cfg.child_edge_ratio - 0.36).abs() < 1e-6);
    assert_eq!(mindmap_cfg.merge_mode, DropMergeMode::CenterZone);
    // u = 0.32 -> x = 200 + 64 = 264, y = 150 (middle vertically) => AsChild Left (previously MergeInto).
    let left_child = evaluate_drop_zone(
        &store,
        &engine.view,
        CanvasPoint::new(264.0, 150.0),
        &dragged_set,
        mindmap_cfg,
    );
    assert_eq!(
        left_child.intent,
        DropIntent::AsChild {
            parent: target,
            side: BranchSide::Left,
        }
    );
    // u = 0.68 -> x = 200 + 136 = 336 => AsChild Right (previously MergeInto).
    let right_child = evaluate_drop_zone(
        &store,
        &engine.view,
        CanvasPoint::new(336.0, 150.0),
        &dragged_set,
        mindmap_cfg,
    );
    assert_eq!(
        right_child.intent,
        DropIntent::AsChild {
            parent: target,
            side: BranchSide::Right,
        }
    );
    // u = 0.50 -> x = 300 => MergeInto.
    let center_merge = evaluate_drop_zone(
        &store,
        &engine.view,
        CanvasPoint::new(300.0, 150.0),
        &dragged_set,
        mindmap_cfg,
    );
    assert_eq!(center_merge.intent, DropIntent::MergeInto { target });

    // 3. DropMergeMode::AltOnly requires Alt for MergeInto (both node drag & external drag).
    let alt_cfg = DropZoneConfig::mindmap().with_merge_mode(DropMergeMode::AltOnly);
    let center_no_alt = evaluate_drop_zone_with_modifiers(
        &store,
        &engine.view,
        CanvasPoint::new(305.0, 150.0),
        &dragged_set,
        alt_cfg,
        ModifiersState::default(),
    );
    assert_eq!(
        center_no_alt.intent,
        DropIntent::AsChild {
            parent: target,
            side: BranchSide::Right,
        }
    );
    let alt_mods = ModifiersState {
        alt: true,
        ..Default::default()
    };
    let center_with_alt = evaluate_drop_zone_with_modifiers(
        &store,
        &engine.view,
        CanvasPoint::new(305.0, 150.0),
        &dragged_set,
        alt_cfg,
        alt_mods,
    );
    assert_eq!(center_with_alt.intent, DropIntent::MergeInto { target });

    // Verify modifier-aware live external drag move & drop honor AltOnly.
    engine.session.controller_mut().config.drop_zone = alt_cfg;
    let _ = engine.session.on_external_drag_enter(
        &store,
        &engine.view,
        ViewPoint::new(305.0, 150.0),
        Some("excerpt-1".into()),
    );
    let _ = engine.session.on_external_drag_move_with_modifiers(
        &store,
        &engine.view,
        ViewPoint::new(305.0, 150.0),
        VP,
        ModifiersState::default(),
    );
    assert_eq!(
        engine
            .session
            .drop_preview(&store, &engine.view)
            .unwrap()
            .intent,
        DropIntent::AsChild {
            parent: target,
            side: BranchSide::Right,
        }
    );
    let _ = engine.session.on_external_drag_move_with_modifiers(
        &store,
        &engine.view,
        ViewPoint::new(305.0, 150.0),
        VP,
        alt_mods,
    );
    assert_eq!(
        engine
            .session
            .drop_preview(&store, &engine.view)
            .unwrap()
            .intent,
        DropIntent::MergeInto { target }
    );
    let ext_drop = engine.session.on_external_drag_drop_with_modifiers(
        &store,
        &engine.view,
        ViewPoint::new(305.0, 150.0),
        alt_mods,
    );
    assert!(ext_drop.events.iter().any(|ev| matches!(
        ev,
        CanvasEvent::DropCommitted {
            preview,
            external_payload_id: Some(id),
            ..
        } if preview.intent == DropIntent::MergeInto { target } && id == "excerpt-1"
    )));

    // 4. InputPreset::Dify disables implicit Ctrl+RightDrag edge cutting by default;
    //    `set_right_ctrl_cut(true)` re-enables it, while Blueprint keeps it enabled.
    let policy = GraphPolicy::default();
    let ctrl_mods = ModifiersState {
        control: true,
        ..Default::default()
    };
    engine.session.set_preset(InputPreset::Dify);
    assert!(!engine.session.bindings().right_ctrl_cut);
    let _ = engine.session.on_canvas_pointer_down(
        &store,
        &mut engine.view,
        PointerButton::Right,
        ViewPoint::new(460.0, 40.0),
        ctrl_mods,
        &policy,
    );
    let dify_up = engine.session.on_pointer_up(
        &store,
        &mut engine.view,
        Some(PointerButton::Right),
        ViewPoint::new(460.0, 220.0),
        &policy,
        None,
    );
    assert!(
        !dify_up
            .events
            .iter()
            .any(|e| matches!(e, CanvasEvent::EdgesCut { .. })),
        "Dify preset must not implicitly cut edges on Ctrl+RightDrag"
    );

    engine.session.set_right_ctrl_cut(true);
    let _ = engine.session.on_canvas_pointer_down(
        &store,
        &mut engine.view,
        PointerButton::Right,
        ViewPoint::new(460.0, 40.0),
        ctrl_mods,
        &policy,
    );
    let enabled_up = engine.session.on_pointer_up(
        &store,
        &mut engine.view,
        Some(PointerButton::Right),
        ViewPoint::new(460.0, 220.0),
        &policy,
        None,
    );
    assert!(enabled_up.events.iter().any(|e| matches!(
        e,
        CanvasEvent::EdgesCut { edges } if edges.contains(&wire)
    )));

    engine.session.set_preset(InputPreset::Blueprint);
    assert!(engine.session.bindings().right_ctrl_cut);
}
