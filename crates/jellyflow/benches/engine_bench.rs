use std::collections::BTreeSet;
use std::hint::black_box;
use std::mem::size_of;
use std::time::Instant;

use jellyflow::{
    CanvasEngine, CanvasInput, CanvasPoint, CanvasProfile, CanvasRect, CanvasSize, CanvasView,
    Edge, FrameHits, FramePlan, Graph, GraphPolicy, GraphSource, GraphStore, HandlePosition,
    InputContext, MeasuredPort, MiniMapOptions, MiniMapProjection, Node, NodeId, NodeMeasurement,
    PasteOutcome, PointerButton, PointerSample, Port, PortCapacity, PortDirection, RevealOptions,
    RevealTarget, ViewPoint, ViewRect, ViewSize, ViewportTransform, build_minimap_scene,
};

struct GridFixture {
    store: GraphStore<String>,
    nodes: Vec<NodeId>,
    ports_in: Vec<jellyflow::PortId>,
    ports_out: Vec<jellyflow::PortId>,
}

fn build_grid_graph(cols: usize, rows: usize) -> GridFixture {
    let mut graph = Graph::new();
    let mut nodes = Vec::with_capacity(cols * rows);
    let mut ports_in = Vec::with_capacity(cols * rows);
    let mut ports_out = Vec::with_capacity(cols * rows);

    for r in 0..rows {
        for c in 0..cols {
            let pos = CanvasPoint::new(c as f32 * 280.0, r as f32 * 160.0);
            let nid = graph.add_node(
                Node::new("op", pos, format!("Card {r},{c}"))
                    .with_fixed_size(CanvasSize::new(200.0, 96.0)),
            );
            let p_in = graph.add_port(
                Port::new(nid, "in", PortDirection::In).with_capacity(PortCapacity::Multi),
            );
            let p_out = graph.add_port(Port::new(nid, "out", PortDirection::Out));
            nodes.push(nid);
            ports_in.push(p_in);
            ports_out.push(p_out);
        }
    }

    for r in 0..rows {
        for c in 0..cols {
            let idx = r * cols + c;
            if c + 1 < cols {
                graph.add_edge(Edge::between_ports(
                    nodes[idx],
                    ports_out[idx],
                    nodes[idx + 1],
                    ports_in[idx + 1],
                ));
            }
            if r + 1 < rows {
                graph.add_edge(Edge::between_ports(
                    nodes[idx],
                    ports_out[idx],
                    nodes[idx + cols],
                    ports_in[idx + cols],
                ));
            }
        }
    }

    GridFixture {
        store: GraphStore::new(graph).with_policy(GraphPolicy::default().with_cycles(true)),
        nodes,
        ports_in,
        ports_out,
    }
}

fn build_branch_tree(branches: usize, depth: usize) -> (GraphStore<String>, NodeId, NodeId) {
    let mut graph = Graph::new();
    let root = graph.add_node(
        Node::new("root", CanvasPoint::new(0.0, 0.0), "Root".to_owned())
            .with_fixed_size(CanvasSize::new(180.0, 64.0)),
    );
    let mut deepest = root;
    for b in 0..branches {
        let mut parent = root;
        for d in 1..=depth {
            let child = graph.add_node(
                Node::new(
                    "topic",
                    CanvasPoint::new(d as f32 * 240.0, (b * depth + d) as f32 * 88.0),
                    format!("B{b}-D{d}"),
                )
                .with_fixed_size(CanvasSize::new(180.0, 56.0))
                .with_branch_parent(parent, b as i64 * 10 + d as i64),
            );
            parent = child;
            if b == branches / 2 && d == depth {
                deepest = child;
            }
        }
    }
    (GraphStore::new(graph), root, deepest)
}

#[allow(clippy::disallowed_methods, reason = "benchmark harness timing")]
fn measure_us(iters: usize, mut f: impl FnMut()) -> (f64, f64) {
    for _ in 0..5 {
        f();
    }
    let mut samples = Vec::with_capacity(iters);
    for _ in 0..iters {
        let start = Instant::now();
        f();
        samples.push(start.elapsed().as_secs_f64() * 1_000_000.0);
    }
    samples.sort_by(f64::total_cmp);
    let median = samples[samples.len() / 2];
    let p95 = samples[(samples.len() * 95 / 100).min(samples.len() - 1)];
    (median, p95)
}

fn measurements_for_mount(
    store: &GraphStore<String>,
    mount: &jellyflow::MountPlan,
) -> Vec<NodeMeasurement> {
    mount
        .backdrop_nodes
        .iter()
        .chain(&mount.foreground_nodes)
        .map(|item| {
            let mut ports = Vec::new();
            store.for_each_node_port(item.id, &mut |port| {
                let side = if port.direction == PortDirection::In {
                    HandlePosition::Left
                } else {
                    HandlePosition::Right
                };
                let x = if side == HandlePosition::Left {
                    0.0
                } else {
                    item.known_size.width
                };
                ports.push(MeasuredPort {
                    id: port.id,
                    rect_in_node: CanvasRect::new(
                        CanvasPoint::new(x - 5.0, item.known_size.height * 0.5 - 5.0),
                        CanvasSize::new(10.0, 10.0),
                    ),
                    side,
                });
            });
            NodeMeasurement::new(
                item.id,
                item.known_size,
                jellyflow::PortMeasurement::Measured(ports),
            )
        })
        .collect()
}

fn run_two_phase_frame(
    engine: &mut CanvasEngine,
    store: &GraphStore<String>,
    viewport_size: ViewSize,
    report_measurements: bool,
) -> FramePlan {
    let mount = engine.begin_frame(store, viewport_size);
    let measurements = if report_measurements {
        measurements_for_mount(store, &mount)
    } else {
        Vec::new()
    };
    let mut frame = engine.finish_frame(store, mount, measurements);
    engine.publish_frame_hits(&mut frame, FrameHits::default());
    frame
}

fn bench_scale(label: &str, cols: usize, rows: usize) {
    let mut fixture = build_grid_graph(cols, rows);
    let store = &mut fixture.store;
    let nodes = &fixture.nodes;
    let node_count = store.graph().nodes.len();
    let edge_count = store.graph().edges.len();
    let _ = (&fixture.ports_in, &fixture.ports_out);
    println!("\n=== {label}: {node_count} nodes, {edge_count} edges ===");

    let (sync_init_med, sync_init_p95) = measure_us(15, || {
        let mut view = CanvasView::new();
        view.sync_graph(store);
        black_box(view.draw_order().len());
    });
    println!(
        "  sync_graph (cold):                median {sync_init_med:8.1} us | p95 {sync_init_p95:8.1} us"
    );

    let mut view = CanvasView::new();
    view.sync_graph(store);
    let viewport_size = ViewSize::new(1440.0, 900.0);
    let viewport = ViewRect::new(ViewPoint::new(0.0, 0.0), viewport_size);
    let vis_edges = view.visible_edge_ids(store, viewport, None);

    let (noop_med, noop_p95) = measure_us(200, || {
        view.sync_graph(store);
        black_box(view.draw_order().len());
    });
    println!(
        "  sync_graph (unchanged rev):       median {noop_med:8.3} us | p95 {noop_p95:8.3} us"
    );

    let mut tick = 0_u64;
    let (typing_med, typing_p95) = measure_us(200, || {
        tick += 1;
        store
            .update_node_data_coalesced(nodes[0], "typing", |d| *d = format!("Typing {tick}"))
            .unwrap();
        view.sync_graph(store);
        black_box(view.draw_order().len());
    });
    println!(
        "  sync_graph (content typing):      median {typing_med:8.3} us | p95 {typing_p95:8.3} us"
    );

    let (vis_n_med, vis_n_p95) = measure_us(200, || {
        black_box(view.visible_nodes(store, viewport, 128.0));
    });
    println!(
        "  visible_nodes (viewport):         median {vis_n_med:8.2} us | p95 {vis_n_p95:8.2} us"
    );

    let (pick_n_med, pick_n_p95) = measure_us(200, || {
        black_box(view.pick_node(store, ViewPoint::new(320.0, 180.0)));
    });
    println!(
        "  pick_node (spatial O(k)):         median {pick_n_med:8.3} us | p95 {pick_n_p95:8.3} us"
    );

    let (vis_e_med, vis_e_p95) = measure_us(200, || {
        black_box(view.visible_edge_ids(store, viewport, None));
    });
    println!(
        "  visible_edge_ids (cached):        median {vis_e_med:8.2} us | p95 {vis_e_p95:8.2} us"
    );

    let (pick_e_med, pick_e_p95) = measure_us(200, || {
        black_box(view.pick_edge(store, ViewPoint::new(240.0, 48.0), 12.0));
    });
    println!(
        "  pick_edge (0-alloc flat):         median {pick_e_med:8.2} us | p95 {pick_e_p95:8.2} us"
    );

    let moving_one = BTreeSet::from([nodes[0]]);
    let delta = CanvasPoint::new(18.0, 12.0);
    let (skip_e_med, skip_e_p95) = measure_us(200, || {
        let mut dynamic = 0_usize;
        for &eid in &vis_edges {
            if let Some(facts) = store.edge(eid)
                && view
                    .resolve_edge_if_moved(store, &facts, &moving_one, delta)
                    .is_some()
            {
                dynamic += 1;
            }
        }
        black_box(dynamic);
    });
    println!(
        "  resolve_edge_if_moved ({:2}):       median {skip_e_med:8.2} us | p95 {skip_e_p95:8.2} us",
        vis_edges.len()
    );

    // Full two-phase frame pipeline benchmarks (begin_frame -> finish_frame -> publish_frame_hits).
    let mut engine = CanvasEngine::new(CanvasProfile::workflow());
    let warmup = run_two_phase_frame(&mut engine, store, viewport_size, true);
    let mounted_zoom1 = warmup.stats.mounted_nodes;
    let vis_edges_zoom1 = warmup.stats.visible_edges;

    // 1. Pan frame (~50 visible nodes, camera shifting each frame)
    let mut pan_step = 0_usize;
    let (pan_med, pan_p95) = measure_us(80, || {
        pan_step += 1;
        let offset = (pan_step % 30) as f32 * 4.0;
        engine.set_viewport(
            ViewportTransform::new(CanvasPoint::new(offset, offset * 0.5), 1.0).unwrap(),
        );
        let plan = run_two_phase_frame(&mut engine, store, viewport_size, false);
        black_box((plan.stats.mounted_nodes, plan.stats.visible_edges));
    });
    println!(
        "  full_frame pan (~{mounted_zoom1:2}n/{vis_edges_zoom1:2}e):       median {pan_med:8.1} us | p95 {pan_p95:8.1} us"
    );

    // 2. Unchanged-measurement flush (steady frames reporting ports for every mounted node)
    engine.set_viewport(ViewportTransform::new(CanvasPoint::new(0.0, 0.0), 1.0).unwrap());
    let _ = run_two_phase_frame(&mut engine, store, viewport_size, true);
    let (meas_med, meas_p95) = measure_us(80, || {
        let plan = run_two_phase_frame(&mut engine, store, viewport_size, true);
        black_box(plan.geometry_measured);
    });
    println!(
        "  full_frame unchanged-meas ({mounted_zoom1:2}n):  median {meas_med:8.1} us | p95 {meas_p95:8.1} us"
    );

    // 3. 120 Hz hover move (alternating between two visible cards on static canvas)
    let pointer = |point, time| {
        PointerSample::new(
            point,
            PointerButton::Left,
            Default::default(),
            viewport_size,
            time,
            1,
        )
    };
    let context = InputContext::default();
    let mut hover_step = 0_usize;
    let (hover_med, hover_p95) = measure_us(80, || {
        hover_step += 1;
        let p = if hover_step.is_multiple_of(2) {
            ViewPoint::new(100.0, 48.0)
        } else {
            ViewPoint::new(380.0, 48.0)
        };
        black_box(engine.dispatch(
            store,
            CanvasInput::PointerMove(pointer(p, hover_step as f64 / 120.0)),
            context,
        ));
        let plan = run_two_phase_frame(&mut engine, store, viewport_size, false);
        black_box(plan.presentation.hovered_node);
    });
    println!(
        "  full_frame 120Hz hover ({mounted_zoom1:2}n):     median {hover_med:8.1} us | p95 {hover_p95:8.1} us"
    );

    // 4. Minimap scene build
    let minimap_panel = ViewRect::new(ViewPoint::new(1220.0, 740.0), ViewSize::new(200.0, 140.0));
    let presentation = engine.presentation(store);
    let world = engine
        .view()
        .content_bounds(store, false)
        .unwrap_or(CanvasRect::new(
            CanvasPoint::default(),
            CanvasSize::new(1000.0, 1000.0),
        ));
    let projection = MiniMapProjection::build(world, minimap_panel, 8.0).unwrap();
    let minimap_opts = MiniMapOptions::default();
    let (mm_med, mm_p95) = measure_us(40, || {
        let scene = build_minimap_scene(
            store,
            engine.view(),
            &presentation,
            viewport_size,
            projection,
            minimap_opts,
        );
        black_box((scene.nodes.len(), scene.edges.len()));
    });
    println!(
        "  minimap build_scene ({node_count:4}n):      median {mm_med:8.1} us | p95 {mm_p95:8.1} us"
    );

    // 5. Dense zoomed-out overview frame (all or up to 2k visible edges)
    let zoom_out = (1440.0 / (cols as f32 * 280.0 + 200.0))
        .min(900.0 / (rows as f32 * 160.0 + 120.0))
        .clamp(0.05, 1.0);
    engine.set_viewport(ViewportTransform::new(CanvasPoint::new(0.0, 0.0), zoom_out).unwrap());
    let dense = run_two_phase_frame(&mut engine, store, viewport_size, false);
    let (dense_med, dense_p95) = measure_us(20, || {
        let plan = run_two_phase_frame(&mut engine, store, viewport_size, false);
        black_box((plan.stats.mounted_nodes, plan.stats.visible_edges));
    });
    println!(
        "  full_frame zoomed-out ({:4}n/{:4}e): median {dense_med:8.1} us | p95 {dense_p95:8.1} us",
        dense.stats.mounted_nodes, dense.stats.visible_edges
    );

    // 6. Layout animation frame (all nodes animating, ~50 visible in viewport)
    engine.set_viewport(ViewportTransform::new(CanvasPoint::new(0.0, 0.0), 1.0).unwrap());
    let before = engine.capture_layout_snapshot(store);
    let shifted: Vec<_> = nodes
        .iter()
        .map(|&id| {
            let p = store.node(id).unwrap().pos;
            (id, CanvasPoint::new(p.x + 12.0, p.y + 8.0))
        })
        .collect();
    store.move_nodes(shifted).unwrap();
    let _ = engine.animate_layout_from_rect_snapshot(&before, store);
    let (anim_med, anim_p95) = measure_us(15, || {
        black_box(engine.dispatch(store, CanvasInput::Tick { dt_secs: 0.004 }, context));
        let plan = run_two_phase_frame(&mut engine, store, viewport_size, false);
        black_box((plan.stats.mounted_nodes, plan.stats.visible_edges));
    });
    assert!(store.undo());
    while engine.needs_visual_frame() {
        let _ = engine.dispatch(store, CanvasInput::Tick { dt_secs: 0.05 }, context);
    }
    println!(
        "  full_frame layout-anim ({node_count:4}n):   median {anim_med:8.1} us | p95 {anim_p95:8.1} us"
    );

    // 7. Drag frame with snap + drop preview
    engine.dispatch(
        store,
        CanvasInput::PointerDown(pointer(ViewPoint::new(40.0, 40.0), 0.0)),
        context,
    );
    let mut step = 0_usize;
    let (drag_med, drag_p95) = measure_us(200, || {
        step += 1;
        let p = ViewPoint::new(40.0 + (step % 40) as f32 * 2.0, 40.0 + (step % 25) as f32);
        black_box(engine.dispatch(
            store,
            CanvasInput::PointerMove(pointer(p, step as f64 / 60.0)),
            context,
        ));
    });
    engine.dispatch(store, CanvasInput::PointerCancel, context);
    println!(
        "  drag_frame (with snap+drop):      median {drag_med:8.2} us | p95 {drag_p95:8.2} us"
    );

    let slice: Vec<_> = nodes.iter().take(25).copied().collect();
    let (clip_med, clip_p95) = measure_us(40, || {
        store.copy_to_clipboard(slice.iter().copied());
        let PasteOutcome::Inserted { nodes, .. } =
            store.paste_from_clipboard(CanvasPoint::new(32.0, 32.0))
        else {
            panic!("expected clipboard contents");
        };
        black_box(nodes.len());
        assert!(store.undo());
    });
    println!(
        "  copy+paste+undo (25 nodes):       median {clip_med:8.1} us | p95 {clip_p95:8.1} us"
    );
}

fn bench_fold_and_reveal(branches: usize, depth: usize) {
    let (store, root, deepest) = build_branch_tree(branches, depth);
    let count = store.graph().nodes.len();
    let mut engine = CanvasEngine::new(CanvasProfile::mindmap_derived());
    let viewport_size = ViewSize::new(1440.0, 900.0);
    let _ = run_two_phase_frame(&mut engine, &store, viewport_size, false);
    println!("\n=== Branch Tree Fold & Reveal: {count} nodes ===");

    let (fold_med, fold_p95) = measure_us(30, || {
        let _ = engine.set_view_collapsed(&store, root, Some(true));
        let _ = engine.set_view_collapsed(&store, root, Some(false));
    });
    println!(
        "  fold+unfold toggle ({count:4}n):        median {fold_med:8.1} us | p95 {fold_p95:8.1} us"
    );

    let _ = engine.set_view_collapsed(&store, root, Some(true));
    let (rev_med, rev_p95) = measure_us(30, || {
        let plan = engine.plan_reveal(
            &store,
            RevealTarget::Node(deepest),
            viewport_size,
            RevealOptions::default(),
        );
        black_box(plan.unwrap().outcome);
    });
    println!(
        "  plan_reveal folded ({count:4}n):        median {rev_med:8.1} us | p95 {rev_p95:8.1} us"
    );
}

fn main() {
    println!("Jellyflow Headless Engine Benchmark (release mode)");
    println!(
        "Struct sizes (bytes): Node<()>={} | Edge<()>={} | Port<()>={} | CanvasView={} | FramePlan={}",
        size_of::<Node<()>>(),
        size_of::<Edge<()>>(),
        size_of::<Port<()>>(),
        size_of::<CanvasView>(),
        size_of::<FramePlan>(),
    );
    bench_scale("Small-Medium", 20, 10);
    bench_scale("Large", 40, 25);
    bench_scale("Stress", 100, 50);
    bench_fold_and_reveal(50, 20);
}
