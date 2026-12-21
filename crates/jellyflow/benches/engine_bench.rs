use std::collections::BTreeSet;
use std::hint::black_box;
use std::time::Instant;

use jellyflow::{
    CanvasEngine, CanvasInput, CanvasPoint, CanvasProfile, CanvasSize, CanvasView, Edge, Graph,
    GraphPolicy, GraphSource, GraphStore, InputContext, Node, PasteOutcome, PointerButton,
    PointerSample, Port, PortCapacity, PortDirection, ViewPoint, ViewRect, ViewSize,
};

fn build_grid_graph(cols: usize, rows: usize) -> (GraphStore<String>, Vec<jellyflow::NodeId>) {
    let mut graph = Graph::new();
    let mut nodes = Vec::with_capacity(cols * rows);
    let mut ins = Vec::with_capacity(cols * rows);
    let mut outs = Vec::with_capacity(cols * rows);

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
            ins.push(p_in);
            outs.push(p_out);
        }
    }

    for r in 0..rows {
        for c in 0..cols {
            let idx = r * cols + c;
            if c + 1 < cols {
                graph.add_edge(Edge::between_ports(
                    nodes[idx],
                    outs[idx],
                    nodes[idx + 1],
                    ins[idx + 1],
                ));
            }
            if r + 1 < rows {
                graph.add_edge(Edge::between_ports(
                    nodes[idx],
                    outs[idx],
                    nodes[idx + cols],
                    ins[idx + cols],
                ));
            }
        }
    }

    (
        GraphStore::new(graph).with_policy(GraphPolicy::default().with_cycles(true)),
        nodes,
    )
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

fn bench_scale(label: &str, cols: usize, rows: usize) {
    let (mut store, nodes) = build_grid_graph(cols, rows);
    let node_count = store.graph().nodes.len();
    let edge_count = store.graph().edges.len();
    println!("\n=== {label}: {node_count} nodes, {edge_count} edges ===");

    let (sync_init_med, sync_init_p95) = measure_us(15, || {
        let mut view = CanvasView::new();
        view.sync_graph(&store);
        black_box(view.draw_order().len());
    });
    println!(
        "  sync_graph (cold):           median {sync_init_med:8.1} us | p95 {sync_init_p95:8.1} us"
    );

    let mut view = CanvasView::new();
    view.sync_graph(&store);
    let viewport = ViewRect::new(ViewPoint::new(0.0, 0.0), ViewSize::new(1440.0, 900.0));
    let vis_edges = view.visible_edge_ids(&store, viewport, None);

    let (noop_med, noop_p95) = measure_us(200, || {
        view.sync_graph(&store);
        black_box(view.draw_order().len());
    });
    println!("  sync_graph (unchanged rev):  median {noop_med:8.3} us | p95 {noop_p95:8.3} us");

    // Content-only text typing edit + sync_graph must be O(1)!
    let mut tick = 0_u64;
    let (typing_med, typing_p95) = measure_us(200, || {
        tick += 1;
        store
            .update_node_data_coalesced(nodes[0], "typing", |d| *d = format!("Typing {tick}"))
            .unwrap();
        view.sync_graph(&store);
        black_box(view.draw_order().len());
    });
    println!("  sync_graph (content typing): median {typing_med:8.3} us | p95 {typing_p95:8.3} us");

    let (vis_n_med, vis_n_p95) = measure_us(200, || {
        black_box(view.visible_nodes(&store, viewport, 128.0));
    });
    println!("  visible_nodes (viewport):    median {vis_n_med:8.2} us | p95 {vis_n_p95:8.2} us");

    let (pick_n_med, pick_n_p95) = measure_us(200, || {
        black_box(view.pick_node(&store, ViewPoint::new(320.0, 180.0)));
    });
    println!("  pick_node (spatial O(k)):    median {pick_n_med:8.3} us | p95 {pick_n_p95:8.3} us");

    let (vis_e_med, vis_e_p95) = measure_us(200, || {
        black_box(view.visible_edge_ids(&store, viewport, None));
    });
    println!("  visible_edge_ids (cached):   median {vis_e_med:8.2} us | p95 {vis_e_p95:8.2} us");

    let (pick_e_med, pick_e_p95) = measure_us(200, || {
        black_box(view.pick_edge(&store, ViewPoint::new(240.0, 48.0), 12.0));
    });
    println!("  pick_edge (0-alloc flat):    median {pick_e_med:8.2} us | p95 {pick_e_p95:8.2} us");

    let moving_one = BTreeSet::from([nodes[0]]);
    let delta = CanvasPoint::new(18.0, 12.0);
    let (skip_e_med, skip_e_p95) = measure_us(200, || {
        let mut dynamic = 0_usize;
        for &eid in &vis_edges {
            if let Some(facts) = store.edge(eid)
                && view
                    .resolve_edge_if_moved(&store, &facts, &moving_one, delta)
                    .is_some()
            {
                dynamic += 1;
            }
        }
        black_box(dynamic);
    });
    println!(
        "  resolve_edge_if_moved ({:2}):  median {skip_e_med:8.2} us | p95 {skip_e_p95:8.2} us",
        vis_edges.len()
    );

    let mut engine = CanvasEngine::new(CanvasProfile::workflow());
    let pointer = |point, time| {
        PointerSample::new(
            point,
            PointerButton::Left,
            Default::default(),
            viewport.size,
            time,
            1,
        )
    };
    let context = InputContext::default();
    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(ViewPoint::new(40.0, 40.0), 0.0)),
        context,
    );
    let mut step = 0_usize;
    let (drag_med, drag_p95) = measure_us(200, || {
        step += 1;
        let p = ViewPoint::new(40.0 + (step % 40) as f32 * 2.0, 40.0 + (step % 25) as f32);
        black_box(engine.dispatch(
            &mut store,
            CanvasInput::PointerMove(pointer(p, step as f64 / 60.0)),
            context,
        ));
    });
    engine.dispatch(&mut store, CanvasInput::PointerCancel, context);
    println!("  drag_frame (with snap+drop): median {drag_med:8.2} us | p95 {drag_p95:8.2} us");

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
    println!("  copy+paste+undo (25 nodes):  median {clip_med:8.1} us | p95 {clip_p95:8.1} us");
}

fn main() {
    println!("Jellyflow Headless Engine Benchmark (release mode recommended)");
    bench_scale("Small-Medium", 20, 10);
    bench_scale("Large", 40, 25);
    bench_scale("Stress", 100, 50);
}
