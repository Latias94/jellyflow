use std::collections::BTreeMap;

use jellyflow::{
    BranchLayoutMode, BranchSummary, CanvasEngine, CanvasEvent, CanvasInput, CanvasPart,
    CanvasPoint, CanvasProfile, CanvasRect, CanvasSize, Edge, EdgeAnchor, EdgeEndpointPosition,
    EdgeFlattenOptions, EdgeMarkerKind, EdgePosition, EdgeRoute, FrameHits, Graph, GraphStore,
    HandlePosition, InputBindings, InputContext, InputPreset, KeySample, LogicalKey,
    ModifiersState, Node, PointerButton, PointerSample, RevealOptions, RevealOutcome, RevealPlan,
    RevealTarget, RevealZoomPolicy, StructuralConnectorMode, ViewDelta, ViewPoint, ViewRect,
    ViewSize, ViewportConstraints, WheelAction, WheelMode, WheelSample, WheelSource,
    flatten_edge_path, marker_metrics, resolve_edge_path, sample_polyline_marker_pose_with_tangent,
};
use rustc_hash::FxHashMap;

const VIEW: ViewSize = ViewSize::new(1000.0, 700.0);

#[test]
fn text_ownership_matrix_preserves_read_selection_canvas_commands() {
    let command = ModifiersState::new(false, false, false, false, true);
    for external_editor in [false, true] {
        for (key, modifiers, delta, consumed, clears) in [
            (LogicalKey::Char('c'), command, 0, false, false),
            (LogicalKey::Char('x'), command, 0, false, false),
            (LogicalKey::Escape, ModifiersState::default(), 0, true, true),
            (
                LogicalKey::Delete,
                ModifiersState::default(),
                -1,
                true,
                true,
            ),
            (LogicalKey::Char('v'), command, 1, true, true),
            (LogicalKey::Char('a'), command, 0, true, true),
        ] {
            let mut graph = Graph::<()>::new();
            let node = graph.add_node(Node::new("card", CanvasPoint::new(100.0, 100.0), ()));
            graph.add_node(Node::new("card", CanvasPoint::new(300.0, 100.0), ()));
            let mut store = GraphStore::new(graph);
            assert!(store.copy_to_clipboard([node]));
            let mut engine = CanvasEngine::default();
            engine.select_node(&store, Some(node));
            engine.set_external_text_editing(external_editor);
            let mut context = InputContext::default();
            context.has_keyboard_focus = true;
            context.has_text_selection = true;
            let effects = engine.dispatch(
                &mut store,
                CanvasInput::Key(KeySample::new(key, modifiers)),
                context,
            );
            assert_eq!(
                effects.consumed,
                consumed && !external_editor,
                "{key:?}, {external_editor}"
            );
            assert_eq!(
                effects.clear_text_selection,
                clears && !external_editor,
                "{key:?}, {external_editor}"
            );
            let expected_count =
                2_usize.saturating_add_signed(if external_editor { 0 } else { delta });
            assert_eq!(store.graph().nodes.len(), expected_count);
            if key == LogicalKey::Char('a') {
                assert_eq!(
                    engine.view().selection().nodes.len(),
                    if external_editor { 1 } else { 2 }
                );
            }
        }
    }
}

fn frame_with_hits<N, E, P>(
    engine: &mut CanvasEngine,
    store: &GraphStore<N, E, P>,
    hits: FrameHits,
) -> jellyflow::FramePlan {
    let mount = engine.begin_frame(store, VIEW);
    let mut frame = engine.finish_frame(store, mount, []);
    engine.publish_frame_hits(&mut frame, hits);
    frame
}

#[test]
fn wheel_mode_source_modifier_truth_table() {
    let modes = [
        WheelMode::Zoom,
        WheelMode::Pan,
        WheelMode::AUTO,
        WheelMode::auto_prefer_zoom(),
    ];
    let sources = [
        WheelSource::Unknown,
        WheelSource::MouseWheel,
        WheelSource::Precision,
        WheelSource::Touch,
    ];
    let modifiers_list = [
        ("plain", ModifiersState::default()),
        (
            "shift",
            ModifiersState::new(true, false, false, false, false),
        ),
        (
            "ctrl",
            ModifiersState::new(false, false, true, false, false),
        ),
    ];

    for mode in modes {
        for source in sources {
            let expected_action = mode.resolve(source);
            for (mod_name, modifiers) in modifiers_list {
                let mut profile = CanvasProfile::default();
                profile.bindings.wheel_mode = mode;
                profile.motion.wheel_zoom_smoothing =
                    Some(jellyflow::ViewportTransition::seconds(0.10));
                let mut engine = CanvasEngine::new(profile);
                let mut store = GraphStore::new(Graph::<()>::new());
                let sample = WheelSample::new(
                    ViewPoint::new(300.0, 250.0),
                    ViewDelta::new(0.0, 40.0),
                    modifiers,
                    VIEW,
                )
                .with_source(source);
                let effects = engine.dispatch(
                    &mut store,
                    CanvasInput::Wheel(sample),
                    InputContext::default(),
                );
                let expect_zoom = match expected_action {
                    WheelAction::Zoom => !modifiers.shift,
                    WheelAction::Pan => modifiers.secondary || modifiers.control,
                    _ => unreachable!(),
                };
                assert!(
                    effects.consumed,
                    "mode={mode:?} source={source:?} mod={mod_name}"
                );
                if expect_zoom {
                    let expect_smooth =
                        !matches!(source, WheelSource::Precision | WheelSource::Touch);
                    assert_eq!(
                        effects.needs_tick, expect_smooth,
                        "smoothing mismatch for mode={mode:?} source={source:?} mod={mod_name}"
                    );
                    assert!(
                        engine.viewport_destination().zoom > 1.0,
                        "expected zoom for mode={mode:?} source={source:?} mod={mod_name}"
                    );
                } else {
                    assert_eq!(
                        engine.viewport_destination().zoom,
                        1.0,
                        "expected pan for mode={mode:?} source={source:?} mod={mod_name}"
                    );
                    assert_ne!(
                        engine.viewport().pan,
                        CanvasPoint::default(),
                        "expected pan delta for mode={mode:?} source={source:?} mod={mod_name}"
                    );
                }
            }
        }
    }

    assert_eq!(
        InputBindings::for_preset(InputPreset::Mouse).wheel_mode,
        WheelMode::Zoom
    );
    assert_eq!(
        InputBindings::for_preset(InputPreset::Trackpad).wheel_mode,
        WheelMode::Pan
    );
    assert_eq!(
        InputBindings::for_preset(InputPreset::Dify).wheel_mode,
        WheelMode::Pan
    );
    assert_eq!(
        InputBindings::for_preset(InputPreset::Blueprint).wheel_mode,
        WheelMode::Zoom
    );
    assert_eq!(
        InputBindings::for_preset(InputPreset::Auto).wheel_mode,
        WheelMode::AUTO
    );
}

#[test]
fn reveal_outcome_truth_table_and_strip_selection() {
    let store = GraphStore::new(Graph::<()>::new());
    let mut engine = CanvasEngine::default();
    engine.sync(&store);
    engine.set_minimap_override(Some(None), None);
    let opts = RevealOptions::default()
        .with_margin_px(0.0)
        .with_zoom_policy(RevealZoomPolicy::Preserve);

    // 1. Oversized card in narrow split pane: first reveal pans -> Partial.
    engine.set_occluders(vec![ViewRect::new(
        ViewPoint::new(360.0, 0.0),
        ViewSize::new(640.0, 700.0),
    )]);
    let oversized = CanvasRect::new(CanvasPoint::new(100.0, 80.0), CanvasSize::new(420.0, 140.0));
    let first = engine
        .plan_reveal(&store, RevealTarget::CanvasRect(oversized), VIEW, opts)
        .unwrap();
    assert_eq!(first.outcome, RevealOutcome::Partial);
    assert!(first.is_visible() && first.moved && first.oversized);
    engine.apply_reveal(&store, &first, None);

    // 2. Re-revealing the exact same visible oversized card at its already-optimal edge:
    // applied delta is (0,0), yet card is visible -> MUST be Partial (never Blocked!).
    let second = engine
        .plan_reveal(&store, RevealTarget::CanvasRect(oversized), VIEW, opts)
        .unwrap();
    assert_eq!(second.outcome, RevealOutcome::Partial);
    assert!(second.is_visible());
    assert!(!second.moved);
    assert_eq!(second.applied_delta_view, ViewPoint::default());

    // 3. Two strips: narrow 60px sliver on right (closer) vs wide 360px main strip on left.
    // Must prefer wide strip (less clip) over closer sliver!
    engine.set_viewport(Default::default());
    engine.set_occluders(vec![ViewRect::new(
        ViewPoint::new(360.0, 0.0),
        ViewSize::new(580.0, 700.0),
    )]);
    let near_sliver = CanvasRect::new(CanvasPoint::new(920.0, 80.0), CanvasSize::new(400.0, 120.0));
    let strip_plan = engine
        .plan_reveal(&store, RevealTarget::CanvasRect(near_sliver), VIEW, opts)
        .unwrap();
    assert_eq!(strip_plan.outcome, RevealOutcome::Partial);
    assert!(
        strip_plan.remaining_clip_px.width <= 45.0,
        "expected wide 360px strip (clip ~40px), got {:?}",
        strip_plan.remaining_clip_px
    );

    // 4. Partially visible card frozen by translate extent -> Partial + is_constrained().
    let mut profile = CanvasProfile::default();
    profile.camera.constraints = ViewportConstraints::with_translate_extent(
        VIEW,
        CanvasRect::new(CanvasPoint::default(), CanvasSize::new(1000.0, 700.0)),
    );
    let mut locked = CanvasEngine::new(profile);
    locked.sync(&store);
    locked.set_minimap_override(Some(None), None);
    locked.set_occluders(vec![ViewRect::new(
        ViewPoint::new(700.0, 0.0),
        ViewSize::new(300.0, 700.0),
    )]);
    let peeking = CanvasRect::new(CanvasPoint::new(660.0, 90.0), CanvasSize::new(120.0, 100.0));
    let peek_plan = locked
        .plan_reveal(&store, RevealTarget::CanvasRect(peeking), VIEW, opts)
        .unwrap();
    assert_eq!(peek_plan.outcome, RevealOutcome::Partial);
    assert!(peek_plan.is_visible());
    assert!(peek_plan.is_constrained());

    // Completely covered card frozen by translate extent -> Blocked (!is_visible()).
    let hidden = CanvasRect::new(CanvasPoint::new(790.0, 90.0), CanvasSize::new(120.0, 100.0));
    let blocked_plan = locked
        .plan_reveal(&store, RevealTarget::CanvasRect(hidden), VIEW, opts)
        .unwrap();
    assert_eq!(blocked_plan.outcome, RevealOutcome::Blocked);
    assert!(!blocked_plan.is_visible());

    // 5. compose_two_phase: Phase 1 moves, Phase 2 sees target already unclipped -> Revealed.
    let mut free = CanvasEngine::default();
    free.sync(&store);
    free.set_minimap_override(Some(None), None);
    let far = CanvasRect::new(
        CanvasPoint::new(1600.0, 100.0),
        CanvasSize::new(120.0, 80.0),
    );
    let p1 = free
        .plan_reveal(&store, RevealTarget::CanvasRect(far), VIEW, opts)
        .unwrap();
    assert_eq!(p1.outcome, RevealOutcome::Revealed);
    free.apply_reveal(&store, &p1, None);
    let p2 = free
        .plan_reveal(&store, RevealTarget::CanvasRect(far), VIEW, opts)
        .unwrap();
    assert_eq!(p2.outcome, RevealOutcome::Unchanged);
    let composed = RevealPlan::compose_two_phase(p1, p2);
    assert_eq!(composed.outcome, RevealOutcome::Revealed);
    assert!(composed.moved);
}

#[test]
fn bent_bezier_preserves_port_tangents_and_all_routes_stay_in_coarse_bounds() {
    // 1. Fixed-port Bezier dragged past target card must pass through `mid` without reversing port tangent.
    let src = EdgeEndpointPosition {
        point: CanvasPoint::new(0.0, 0.0),
        position: HandlePosition::Right,
    };
    let dst = EdgeEndpointPosition {
        point: CanvasPoint::new(100.0, 0.0),
        position: HandlePosition::Left,
    };
    let mid = CanvasPoint::new(95.0, -30.0);
    let path = resolve_edge_path(
        EdgeRoute::Bezier {
            curvature: 0.5,
            center: Some(mid),
        },
        EdgePosition {
            source: src,
            target: dst,
        },
    )
    .unwrap();
    assert_eq!(path.label.point, mid);
    assert!(
        path.source_tangent().unwrap().x > 0.0,
        "source tangent inverted: {:?}",
        path.source_tangent()
    );
    assert!(
        path.target_tangent().unwrap().x > 0.0,
        "target tangent inverted (curve pierced target border backwards): {:?}",
        path.target_tangent()
    );

    // 2. Coarse bounds property sweep across all bent & unbent routes.
    let routes = [
        EdgeRoute::Straight,
        EdgeRoute::arc(0.35),
        EdgeRoute::Arc {
            curvature: 0.2,
            center: Some(CanvasPoint::new(50.0, -240.0)),
        },
        EdgeRoute::Bezier {
            curvature: 0.0,
            center: Some(CanvasPoint::new(0.0, 0.0)),
        },
        EdgeRoute::Bezier {
            curvature: 0.05,
            center: Some(CanvasPoint::new(380.0, -180.0)),
        },
        EdgeRoute::Bezier {
            curvature: 1.5,
            center: Some(CanvasPoint::new(-80.0, 260.0)),
        },
        EdgeRoute::smooth_step().with_center(Some(CanvasPoint::new(200.0, -90.0))),
        EdgeRoute::orthogonal().with_center(Some(CanvasPoint::new(180.0, 120.0))),
        EdgeRoute::mindmap_branch(),
        EdgeRoute::fork_spine(),
    ];

    for route in routes {
        let mut graph = Graph::<()>::new();
        let a = graph.add_node(
            Node::new("n", CanvasPoint::new(0.0, 0.0), ())
                .with_fixed_size(CanvasSize::new(120.0, 60.0)),
        );
        let b = graph.add_node(
            Node::new("n", CanvasPoint::new(400.0, 20.0), ())
                .with_fixed_size(CanvasSize::new(120.0, 60.0)),
        );
        let mut edge = Edge::between_nodes(a, b).with_route(route);
        edge.source_anchor = EdgeAnchor::side(HandlePosition::Right);
        edge.target_anchor = EdgeAnchor::side(HandlePosition::Left);
        let edge_id = graph.add_edge(edge);
        let store = GraphStore::new(graph);
        let mut engine = CanvasEngine::default();
        engine.sync(&store);

        let frame = frame_with_hits(&mut engine, &store, FrameHits::default());
        let path = engine
            .view()
            .edge_route(edge_id)
            .expect("visible edge should be routed");
        let flat = flatten_edge_path(&path.path, EdgeFlattenOptions::default()).unwrap();
        let exact = flat.conservative_bounds.unwrap();
        assert!(
            path.bounds.left() <= exact.left() + 1e-2
                && path.bounds.right() >= exact.right() - 1e-2
                && path.bounds.top() <= exact.top() + 1e-2
                && path.bounds.bottom() >= exact.bottom() - 1e-2,
            "route {route:?} escaped cached bounds: exact={exact:?} bounds={:?} frame_edges={}",
            path.bounds,
            frame.edge_plan.resting_edges.len()
        );
    }
}

#[test]
fn splice_clears_bend_center_and_keyboard_zoom_accumulates() {
    // 1. Splicing onto a bent Arc/Bezier clears center on both new halves.
    let mut graph = Graph::<()>::new();
    let a = graph.add_node(
        Node::new("n", CanvasPoint::new(0.0, 0.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 50.0)),
    );
    let b = graph.add_node(
        Node::new("n", CanvasPoint::new(400.0, 0.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 50.0)),
    );
    let e = graph.add_edge(Edge::between_nodes(a, b).with_route(EdgeRoute::Arc {
        curvature: 0.25,
        center: Some(CanvasPoint::new(200.0, -80.0)),
    }));
    let mut store = GraphStore::new(graph);
    let (_, e1, e2) = store
        .transaction(|tx| {
            tx.insert_node_onto_edge(
                e,
                Node::new("n", CanvasPoint::new(200.0, 0.0), ())
                    .with_fixed_size(CanvasSize::new(100.0, 50.0)),
                [],
                EdgeAnchor::side(HandlePosition::Left),
                EdgeAnchor::side(HandlePosition::Right),
            )
        })
        .unwrap();
    assert_eq!(store.graph().edges[&e1].route.center(), None);
    assert_eq!(store.graph().edges[&e2].route.center(), None);

    // 2. Rapid keyboard ZoomIn accumulates from viewport_destination().
    let mut engine = CanvasEngine::default();
    engine.sync(&store);
    let _ = frame_with_hits(&mut engine, &store, FrameHits::default());
    let key = KeySample::new(
        LogicalKey::Plus,
        ModifiersState::new(false, false, false, false, true),
    );
    let mut key_ctx = InputContext::default();
    key_ctx.has_keyboard_focus = true;
    let _ = engine.dispatch(&mut store, CanvasInput::Key(key), key_ctx);
    let z1 = engine.viewport_destination().zoom;
    let _ = engine.dispatch(&mut store, CanvasInput::Key(key), key_ctx);
    let z2 = engine.viewport_destination().zoom;
    assert!((z1 - 1.2).abs() < 1e-3);
    assert!(
        (z2 - 1.44).abs() < 1e-3,
        "rapid ZoomIn failed to accumulate: z1={z1} z2={z2}"
    );
}

#[test]
fn double_clicking_unselected_midpoint_label_on_bendable_edge_emits_part_double_clicked() {
    let mut graph = Graph::<()>::new();
    let a = graph.add_node(
        Node::new("n", CanvasPoint::new(40.0, 120.0), ())
            .with_fixed_size(CanvasSize::new(120.0, 60.0)),
    );
    let b = graph.add_node(
        Node::new("n", CanvasPoint::new(420.0, 120.0), ())
            .with_fixed_size(CanvasSize::new(120.0, 60.0)),
    );
    let edge = graph.add_edge(
        Edge::reference(a, b)
            .with_route(EdgeRoute::arc(0.0))
            .with_label("relates"),
    );
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    engine.sync(&store);
    let center = ViewPoint::new(290.0, 150.0);
    let mut hits = FrameHits::default();
    hits.push_label(
        edge,
        0,
        Some(ViewRect::new(
            ViewPoint::new(center.x - 40.0, center.y - 12.0),
            ViewSize::new(80.0, 24.0),
        )),
    );
    let _ = frame_with_hits(&mut engine, &store, hits);

    let ctx = InputContext::default();
    let sample = |t: f64, count: u8| {
        PointerSample::new(
            center,
            PointerButton::Left,
            ModifiersState::default(),
            VIEW,
            t,
            count,
        )
    };
    // Click 1 selects the edge (which spawns a BendHandle at `center`).
    let _ = engine.dispatch(&mut store, CanvasInput::PointerDown(sample(0.1, 1)), ctx);
    let _ = engine.dispatch(&mut store, CanvasInput::PointerUp(sample(0.15, 1)), ctx);
    assert!(engine.view().selection().edges.contains(&edge));

    // Re-publish frame: BendHandle is now at `center`, label is lifted above `center`.
    let mut hits2 = FrameHits::default();
    hits2.push_label(
        edge,
        0,
        Some(ViewRect::new(
            ViewPoint::new(center.x - 40.0, center.y - 42.0),
            ViewSize::new(80.0, 24.0),
        )),
    );
    let _ = frame_with_hits(&mut engine, &store, hits2);

    // Click 2 at the same stationary cursor position lands on the newly spawned BendHandle,
    // yet must still emit PartDoubleClicked for the original EdgeLabel!
    let _ = engine.dispatch(&mut store, CanvasInput::PointerDown(sample(0.25, 2)), ctx);
    let up2 = engine.dispatch(&mut store, CanvasInput::PointerUp(sample(0.30, 2)), ctx);
    assert!(
        up2.events.iter().any(|ev| matches!(
            ev,
            CanvasEvent::PartDoubleClicked {
                part: CanvasPart::EdgeLabel { edge: e, slot: 0 },
                ..
            } if *e == edge
        )),
        "expected PartDoubleClicked for unselected midpoint EdgeLabel, got: {:?}",
        up2.events
    );
}

#[test]
fn non_animated_identical_override_replace_reports_cancelled_motion_and_radial_brace_picks_largest_gap()
 {
    // 1. replace_all_resting_overrides(..., false) returns true when cancelling active motion.
    let mut graph = Graph::<()>::new();
    let root = graph.add_node(
        Node::new("t", CanvasPoint::new(0.0, 0.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 40.0)),
    );
    let mut child = Node::new("t", CanvasPoint::new(200.0, 0.0), ())
        .with_fixed_size(CanvasSize::new(100.0, 40.0));
    child.branch_parent = Some(root);
    let child_id = graph.add_node(child);
    let store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    engine.sync(&store);

    let mut map = FxHashMap::default();
    map.insert(child_id, CanvasPoint::new(240.0, 20.0));
    let mut all = BTreeMap::new();
    all.insert(root, map);
    assert!(engine.replace_all_resting_overrides(all.clone(), true));
    assert!(engine.needs_tick());
    // Re-writing the exact same map with animate=false cancels the live motion and reports true.
    assert!(engine.replace_all_resting_overrides(all, false));
    assert!(!engine.needs_tick());

    // 2. Radial summary bracket on a diagonal sector picks the 60px vertical gap over a 4px horizontal gap.
    let mut rg = Graph::<()>::new();
    let r = rg.add_node(
        Node::new("t", CanvasPoint::new(0.0, 0.0), ()).with_fixed_size(CanvasSize::new(80.0, 40.0)),
    );
    let mut c1 = Node::new("t", CanvasPoint::new(0.0, 100.0), ())
        .with_fixed_size(CanvasSize::new(100.0, 40.0));
    c1.branch_parent = Some(r);
    let c1_id = rg.add_node(c1);
    let mut summary = Node::new("t", CanvasPoint::new(104.0, 200.0), ())
        .with_fixed_size(CanvasSize::new(80.0, 40.0));
    summary.branch_summary = Some(BranchSummary::new(r, vec![c1_id]));
    let s_id = rg.add_node(summary);
    let rstore = GraphStore::new(rg);
    let mut rp = CanvasProfile::mindmap();
    rp.scene.structural_connectors = StructuralConnectorMode::derived(EdgeRoute::mindmap_branch());
    rp.drop.orientation = BranchLayoutMode::Radial;
    let mut re = CanvasEngine::new(rp);
    re.sync(&rstore);
    let frame = frame_with_hits(&mut re, &rstore, FrameHits::default());
    let brace = frame
        .edge_plan
        .summary_brackets
        .iter()
        .find(|b| b.summary_node == s_id)
        .expect("radial summary bracket");
    assert_eq!(
        brace.side,
        HandlePosition::Bottom,
        "expected vertical TopDown brace (side=Bottom) for 60px vertical vs 4px horizontal gap"
    );

    // 3. Backed-off Bar marker past a 90° corner uses the local vertical segment tangent, not endpoint horizontal tangent.
    let segs = [
        (ViewPoint::new(0.0, 0.0), ViewPoint::new(0.0, 40.0), 40.0),
        (ViewPoint::new(0.0, 40.0), ViewPoint::new(5.0, 40.0), 5.0),
    ];
    let bar = marker_metrics(EdgeMarkerKind::Bar, 1.0, 1.0);
    let pose = sample_polyline_marker_pose_with_tangent(
        &segs,
        0.0,
        37.0,
        37.0,
        false,
        bar,
        Some(ViewPoint::new(1.0, 0.0)),
    )
    .unwrap();
    assert!(
        pose.direction.y.abs() > 0.99 && pose.direction.x.abs() < 0.01,
        "expected vertical tangent after backing off past corner, got {:?}",
        pose.direction
    );
}
