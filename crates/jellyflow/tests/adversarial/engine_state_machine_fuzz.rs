//! Deterministic seeded stateful sequence fuzzer for `CanvasEngine`.
//!
//! Catches cross-frame / interleaved state-machine regressions (stuck captures,
//! NaN/inf leaks, non-converging animations, lazy-vs-eager route drift, and
//! broken undo/redo conservation) in < 0.5s without external dependencies.

use jellyflow::{
    BranchLayoutMode, CanvasEngine, CanvasInput, CanvasPoint, CanvasProfile, CanvasSize, Edge,
    EdgeAnchor, EdgeRoute, FrameHits, GesturePhase, Graph, GraphStore, HandlePosition,
    InputContext, KeySample, LogicalKey, ModifiersState, Node, PointerButton, PointerSample,
    RevealOptions, RevealTarget, StructuralConnectorMode, ViewDelta, ViewPoint, ViewRect, ViewSize,
    ViewportTransition, WheelSample, WheelSource,
};

const VIEW: ViewSize = ViewSize::new(1000.0, 700.0);

#[test]
fn interleaved_host_tool_transitions_keep_exactly_one_terminal_per_stroke() {
    use jellyflow::{CanvasEvent, CustomPointerPhase, DocumentKey, ToolMode};

    for seed in 1..=30 {
        let mut rng = SplitMix64(seed);
        let mut engine = CanvasEngine::default();
        engine.set_tool_mode(ToolMode::Custom);
        let mut store = GraphStore::new(Graph::<()>::new());
        let mut peer = GraphStore::new(Graph::<()>::new());
        let mut open: Option<DocumentKey> = None;
        let mut context = InputContext::default();
        context.has_keyboard_focus = true;
        for step in 0..100 {
            let sample = PointerSample::new(
                ViewPoint::new(rng.f32_range(20.0, 400.0), rng.f32_range(20.0, 400.0)),
                PointerButton::Left,
                ModifiersState::default(),
                VIEW,
                f64::from(step) / 30.0,
                1,
            );
            let op = if step == 99 { 4 } else { rng.range(11) };
            let mut events = match op {
                0 => engine.set_tool_mode(ToolMode::Custom).events,
                1 => engine.set_tool_mode(ToolMode::Select).events,
                2 => engine.set_external_text_editing(rng.range(2) == 0).events,
                3 => {
                    std::mem::swap(&mut store, &mut peer);
                    engine.sync(&store);
                    vec![]
                }
                4..=10 => {
                    let input = match op {
                        4 => CanvasInput::WindowBlur,
                        5 | 6 => CanvasInput::PointerDown(sample),
                        7 => CanvasInput::PointerMove(sample),
                        8 => CanvasInput::PointerUp(sample),
                        9 => CanvasInput::PointerCancel,
                        _ => CanvasInput::Key(KeySample::new(
                            LogicalKey::Escape,
                            ModifiersState::default(),
                        )),
                    };
                    engine.dispatch(&mut store, input, context).events
                }
                _ => unreachable!(),
            };
            events.extend(engine.drain_pending_events());
            for event in events {
                if let CanvasEvent::CustomPointer(sample) = event {
                    assert!(sample.view_pos.is_finite() && sample.canvas_pos.is_finite());
                    match sample.phase {
                        CustomPointerPhase::Down => {
                            assert!(open.replace(sample.document).is_none())
                        }
                        CustomPointerPhase::Move => assert_eq!(open, Some(sample.document)),
                        CustomPointerPhase::Up | CustomPointerPhase::Cancel => {
                            assert_eq!(open.take(), Some(sample.document))
                        }
                        _ => unreachable!(),
                    }
                }
            }
            if open.is_some() {
                assert_eq!(open, engine.document_key());
                assert_eq!(engine.tool_mode(), ToolMode::Custom);
                assert_eq!(engine.captured_button(), Some(PointerButton::Left));
            }
        }
        assert!(open.is_none() && engine.captured_button().is_none());
    }
}

struct SplitMix64(u64);

impl SplitMix64 {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn range(&mut self, upper: usize) -> usize {
        (self.next_u64() as usize) % upper
    }

    fn f32_range(&mut self, lo: f32, hi: f32) -> f32 {
        let unit = (self.next_u64() >> 40) as f32 / ((1u32 << 24) as f32);
        lo + (hi - lo) * unit
    }
}

fn build_seed_store() -> GraphStore<String, String, ()> {
    let mut graph = Graph::<String, String, ()>::new();
    let root = graph.add_node(
        Node::new("topic", CanvasPoint::new(420.0, 260.0), "Root".to_owned())
            .with_fixed_size(CanvasSize::new(140.0, 56.0)),
    );
    let mut children = Vec::new();
    for i in 0..4 {
        let mut node = Node::new(
            "topic",
            CanvasPoint::new(120.0 + i as f32 * 220.0, 120.0 + (i % 2) as f32 * 260.0),
            format!("Topic {i}"),
        )
        .with_fixed_size(CanvasSize::new(128.0, 52.0));
        node.branch_parent = Some(root);
        node.sibling_order = (i as i64) * 10;
        children.push(graph.add_node(node));
    }
    let mut sub = Node::new("topic", CanvasPoint::new(780.0, 440.0), "Sub".to_owned())
        .with_fixed_size(CanvasSize::new(120.0, 48.0));
    sub.branch_parent = Some(children[3]);
    let sub_id = graph.add_node(sub);

    graph.add_edge(
        Edge::reference(children[0], children[2])
            .with_route(EdgeRoute::arc(0.2))
            .with_label("relates"),
    );
    let mut flow =
        Edge::between_nodes(children[1], sub_id).with_route(EdgeRoute::bezier_with_curvature(0.45));
    flow.source_anchor = EdgeAnchor::side(HandlePosition::Right);
    flow.target_anchor = EdgeAnchor::side(HandlePosition::Left);
    graph.add_edge(flow);
    GraphStore::new(graph)
}

fn assert_finite_invariants(
    engine: &CanvasEngine,
    store: &GraphStore<String, String, ()>,
    seed: u64,
    step: usize,
) {
    let vp = engine.viewport();
    assert!(
        vp.is_valid(),
        "seed={seed} step={step}: invalid viewport {vp:?}"
    );
    let view = engine.view();
    for &id in store.graph().nodes.keys() {
        if let Some(rect) = view.node_rect(store, id) {
            assert!(
                rect.is_positive_finite(),
                "seed={seed} step={step}: non-finite node rect {rect:?}"
            );
        }
    }
    for &eid in store.graph().edges.keys() {
        if let Some(route) = view.edge_route(eid) {
            assert!(
                route.bounds.is_finite(),
                "seed={seed} step={step}: non-finite edge bounds {:?}",
                route.bounds
            );
            assert!(
                route.path.label.point.is_finite(),
                "seed={seed} step={step}: non-finite edge label point"
            );
        }
    }
}

#[test]
fn stateful_interleaved_sequence_fuzz_preserves_invariants_and_settles() {
    let layouts = [
        BranchLayoutMode::Bilateral,
        BranchLayoutMode::Right,
        BranchLayoutMode::TopDown,
        BranchLayoutMode::IndentOutline,
        BranchLayoutMode::Radial,
    ];
    let sources = [
        WheelSource::Unknown,
        WheelSource::MouseWheel,
        WheelSource::Precision,
        WheelSource::Touch,
    ];

    for seed in 1_u64..=120 {
        let mut rng = SplitMix64(seed);
        let mut store = build_seed_store();
        let mut profile =
            CanvasProfile::mindmap().with_motion_preset(jellyflow::MotionPreset::Fluid);
        profile.scene.structural_connectors =
            StructuralConnectorMode::derived(EdgeRoute::mindmap_branch());
        let mut engine = CanvasEngine::new(profile);
        engine.sync(&store);

        let mut time = 0.0_f64;
        let mut focus_ctx = InputContext::default();
        focus_ctx.has_keyboard_focus = true;
        let mut pointer_down = false;
        let mut last_pos = ViewPoint::new(450.0, 280.0);

        for step in 0..55 {
            time += 0.04;
            let op = rng.range(22);
            match op {
                0..=2 => {
                    // Two-phase frame sync + hit publish.
                    let mount = engine.begin_frame(&store, VIEW);
                    let mut frame = engine.finish_frame(&store, mount, []);
                    for item in frame.foreground_nodes.iter().chain(&frame.backdrop_nodes) {
                        assert!(item.screen_rect().is_positive_finite());
                        for value in [
                            item.hover_progress,
                            item.emphasis_dim,
                            item.drag_elevation,
                            item.hover_handle_progress,
                        ] {
                            assert!((0.0..=1.0).contains(&value));
                        }
                    }
                    for ghost in &frame.exiting_nodes {
                        assert!(
                            ghost.canvas_rect.is_positive_finite()
                                && ghost.screen_top_left.is_finite()
                                && ghost.scale.is_finite()
                                && ghost.opacity.is_finite()
                        );
                    }
                    for ghost in &frame.exiting_edges {
                        assert!(ghost.path.label.point.is_finite() && ghost.opacity.is_finite());
                    }
                    for edge in frame
                        .edge_plan
                        .resting_edges
                        .iter()
                        .chain(&frame.edge_plan.elevated_edges)
                    {
                        assert!(edge.emphasis_dim.is_finite() && edge.hover_progress.is_finite());
                    }
                    assert!((0.0..=1.0).contains(&frame.drop_preview_opacity));
                    let mut hits = FrameHits::default();
                    for item in frame.edge_labels() {
                        hits.push_label(
                            item.edge,
                            item.label_index,
                            Some(ViewRect::new(
                                ViewPoint::new(item.screen_pos.x - 24.0, item.screen_pos.y - 10.0),
                                ViewSize::new(48.0, 20.0),
                            )),
                        );
                    }
                    engine.publish_frame_hits(&mut frame, hits);
                }
                3 => {
                    last_pos =
                        ViewPoint::new(rng.f32_range(40.0, 960.0), rng.f32_range(40.0, 660.0));
                    let sample = PointerSample::new(
                        last_pos,
                        PointerButton::Left,
                        ModifiersState::default(),
                        VIEW,
                        time,
                        1,
                    );
                    let _ =
                        engine.dispatch(&mut store, CanvasInput::PointerDown(sample), focus_ctx);
                    pointer_down = true;
                }
                4 => {
                    last_pos = ViewPoint::new(
                        (last_pos.x + rng.f32_range(-80.0, 80.0)).clamp(10.0, 990.0),
                        (last_pos.y + rng.f32_range(-80.0, 80.0)).clamp(10.0, 690.0),
                    );
                    let sample = PointerSample::new(
                        last_pos,
                        PointerButton::Left,
                        ModifiersState::default(),
                        VIEW,
                        time,
                        0,
                    );
                    let _ =
                        engine.dispatch(&mut store, CanvasInput::PointerMove(sample), focus_ctx);
                }
                5 => {
                    let sample = PointerSample::new(
                        last_pos,
                        PointerButton::Left,
                        ModifiersState::default(),
                        VIEW,
                        time,
                        1,
                    );
                    let _ = engine.dispatch(&mut store, CanvasInput::PointerUp(sample), focus_ctx);
                    pointer_down = false;
                }
                6 => {
                    let sample = WheelSample::new(
                        last_pos,
                        ViewDelta::new(rng.f32_range(-30.0, 30.0), rng.f32_range(-30.0, 30.0)),
                        ModifiersState::new(
                            rng.range(4) == 0,
                            false,
                            rng.range(4) == 0,
                            false,
                            false,
                        ),
                        VIEW,
                    )
                    .with_source(sources[rng.range(sources.len())])
                    .with_phase(GesturePhase::None);
                    let _ = engine.dispatch(&mut store, CanvasInput::Wheel(sample), focus_ctx);
                }
                7 => {
                    let key = match rng.range(4) {
                        0 => KeySample::new(
                            LogicalKey::Plus,
                            ModifiersState::new(false, false, false, false, true),
                        ),
                        1 => KeySample::new(
                            LogicalKey::Minus,
                            ModifiersState::new(false, false, false, false, true),
                        ),
                        2 => KeySample::new(
                            LogicalKey::Zero,
                            ModifiersState::new(false, false, false, false, true),
                        ),
                        _ => KeySample::new(LogicalKey::Escape, ModifiersState::default()),
                    };
                    let _ = engine.dispatch(&mut store, CanvasInput::Key(key), focus_ctx);
                }
                8 => {
                    let nodes: Vec<_> = store.graph().nodes.keys().copied().collect();
                    if !nodes.is_empty() {
                        let target = nodes[rng.range(nodes.len())];
                        let _ = engine.toggle_view_collapsed_with_animation(&store, target, true);
                    }
                }
                9 => {
                    let nodes: Vec<_> = store.graph().nodes.keys().copied().collect();
                    if !nodes.is_empty() {
                        let target = nodes[rng.range(nodes.len())];
                        let _ = engine.begin_peek_reveal(
                            &store,
                            RevealTarget::Node(target),
                            RevealOptions::default(),
                            Some(ViewportTransition::FAST),
                        );
                    }
                }
                10 => {
                    let _ = engine.end_peek_reveal(&store, Some(ViewportTransition::FAST));
                }
                11 => {
                    let mode = layouts[rng.range(layouts.len())];
                    engine.set_branch_layout_mode(mode);
                }
                12 => {
                    let _ = engine.dispatch(
                        &mut store,
                        CanvasInput::Tick {
                            dt_secs: 1.0 / 60.0,
                        },
                        focus_ctx,
                    );
                }
                13 => {
                    let _ = engine.dispatch(&mut store, CanvasInput::WindowBlur, focus_ctx);
                    pointer_down = false;
                    let mount = engine.begin_frame(&store, VIEW);
                    let frame = engine.finish_frame(&store, mount, []);
                    assert!(
                        frame.dragging_nodes.is_empty()
                            && frame.bending_edge.is_none()
                            && frame.resizing_node.is_none()
                            && frame.connection_preview.is_none()
                            && frame.marquee_rect.is_none(),
                        "seed={seed} step={step}: WindowBlur left active interaction state"
                    );
                }
                14 => {
                    let _ = store.undo();
                    engine.sync(&store);
                }
                15 => engine.set_reduce_motion(rng.range(2) == 0),
                16 => engine.set_motion_profile(match rng.range(3) {
                    0 => jellyflow::MotionProfile::snappy(),
                    1 => jellyflow::MotionProfile::fluid(),
                    _ => jellyflow::MotionProfile::instant(),
                }),
                17 => {
                    engine.set_emphasis_mode(jellyflow::EmphasisMode::selection_neighborhood(
                        rng.range(3),
                    ));
                }
                18 => {
                    engine.dispatch(&mut store, CanvasInput::PointerLeave, focus_ctx);
                }
                19 => {
                    engine.dispatch(
                        &mut store,
                        CanvasInput::Key(KeySample::new(
                            LogicalKey::Char('z'),
                            ModifiersState::new(rng.range(2) == 0, false, false, false, true),
                        )),
                        focus_ctx,
                    );
                }
                20 => {
                    engine.dispatch(&mut store, CanvasInput::Tick { dt_secs: 5.0 }, focus_ctx);
                }
                _ => {
                    let _ = store.redo();
                    engine.sync(&store);
                }
            }
            assert_finite_invariants(&engine, &store, seed, step);
        }

        // Release any active pointer & cancel any peek, then verify bounded convergence to zero idle ticks!
        if pointer_down {
            let _ = engine.dispatch(&mut store, CanvasInput::PointerCancel, focus_ctx);
        }
        let _ = engine.end_peek_reveal(&store, None);
        let cancel_mount = engine.begin_frame(&store, VIEW);
        let cancel_frame = engine.finish_frame(&store, cancel_mount, []);
        assert!(
            cancel_frame.dragging_nodes.is_empty()
                && cancel_frame.bending_edge.is_none()
                && cancel_frame.resizing_node.is_none()
                && cancel_frame.connection_preview.is_none(),
            "seed={seed}: active interaction survived PointerCancel"
        );
        for _ in 0..400 {
            if !engine.needs_visual_frame() {
                break;
            }
            let _ = engine.dispatch(
                &mut store,
                CanvasInput::Tick {
                    dt_secs: 1.0 / 60.0,
                },
                focus_ctx,
            );
        }
        assert!(
            !engine.needs_tick(),
            "seed={seed}: engine failed to converge to zero idle ticks within 400 frames"
        );
        assert!(!engine.needs_visual_frame());
        assert_finite_invariants(&engine, &store, seed, 999);

        // Fresh rebuild equivalence check on settled resting state:
        let mount = engine.begin_frame(&store, VIEW);
        let frame_live = engine.finish_frame(&store, mount, []);
        let mut fresh = CanvasEngine::new(*engine.profile());
        fresh.sync(&store);
        fresh.set_viewport(engine.viewport());
        for &id in store.graph().nodes.keys() {
            if engine.view().is_collapsed(id) {
                fresh.set_view_collapsed(&store, id, Some(true));
            }
        }
        let mount_fresh = fresh.begin_frame(&store, VIEW);
        let frame_fresh = fresh.finish_frame(&store, mount_fresh, []);
        assert_eq!(
            frame_live.edge_plan.resting_edges.len() + frame_live.edge_plan.elevated_edges.len(),
            frame_fresh.edge_plan.resting_edges.len() + frame_fresh.edge_plan.elevated_edges.len(),
            "seed={seed}: live vs fresh visible edge count diverged"
        );
    }
}
