use std::collections::BTreeSet;
use std::time::Instant;

use jellyflow::{
    CanvasController, CanvasPoint, CanvasSize, CanvasView, Edge, Graph, GraphPolicy, GraphSource,
    GraphStore, InteractionConfig, Node, Port, PortDirection, SelectionMode, ViewPoint, ViewRect,
    ViewSize,
};

fn build_large_grid_dag(cols: usize, rows: usize) -> (GraphStore, Vec<jellyflow::NodeId>) {
    let mut graph = Graph::new();
    let mut nodes = Vec::with_capacity(cols * rows);
    let mut ins = Vec::with_capacity(cols * rows);
    let mut outs = Vec::with_capacity(cols * rows);

    for r in 0..rows {
        for c in 0..cols {
            let pos = CanvasPoint::new(c as f32 * 280.0, r as f32 * 160.0);
            let nid =
                graph.add_node(Node::new("op", pos, ()).with_size(CanvasSize::new(200.0, 96.0)));
            let p_in = graph.add_port(
                Port::new(nid, "in", PortDirection::In)
                    .with_capacity(jellyflow::PortCapacity::Multi),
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
                graph.add_edge(Edge::new(outs[idx], ins[idx + 1]));
            }
            if r + 1 < rows {
                graph.add_edge(Edge::new(outs[idx], ins[idx + cols]));
            }
        }
    }

    (
        GraphStore::new(graph).with_policy(GraphPolicy::default().with_cycles(true)),
        nodes,
    )
}

#[test]
fn large_graph_2000_nodes_viewport_culling_draw_rank_and_stationary_edge_skip() {
    // 50 x 40 = 2,000 nodes, 3,910 directed edges
    let (mut store, nodes) = build_large_grid_dag(50, 40);
    assert_eq!(store.graph().nodes.len(), 2_000);
    assert_eq!(store.graph().edges.len(), 3_910);

    let mut view = CanvasView::new();
    view.sync_graph(&store);

    // 1. Unchanged revision sync is O(1)
    let t_noop = Instant::now();
    for _ in 0..100 {
        view.sync_graph(&store);
    }
    assert!(
        t_noop.elapsed().as_millis() < 50,
        "100 no-op syncs took {:?}",
        t_noop.elapsed()
    );

    // 2. Viewport culling returns only local window nodes in exact draw_order
    let viewport = ViewRect::new(ViewPoint::new(0.0, 0.0), ViewSize::new(1280.0, 720.0));
    let visible = view.visible_nodes(&store, viewport, 64.0);
    assert!(
        visible.len() < 40 && visible.len() >= 16,
        "expected ~25 visible nodes in 1280x720 window, got {}",
        visible.len()
    );

    // Verify draw_rank strictly matches draw_order after bring_to_front
    let target = visible[0];
    assert!(view.bring_to_front(target));
    let visible_after = view.visible_nodes(&store, viewport, 64.0);
    assert_eq!(visible_after.last(), Some(&target));

    // Verify pick_node returns topmost overlapping node in O(k)
    let base_node = nodes[1]; // (280, 0)
    let overlap_node = nodes[2];
    store
        .move_nodes([(overlap_node, CanvasPoint::new(290.0, 10.0))])
        .unwrap();
    view.sync_graph(&store);
    let _ = view.bring_to_front(overlap_node);
    assert_eq!(
        view.pick_node(&store, ViewPoint::new(320.0, 40.0)),
        Some(overlap_node),
        "overlap_node must start on top before bringing base_node to front"
    );
    assert!(view.bring_to_front(base_node));
    let picked = view.pick_node(&store, ViewPoint::new(320.0, 40.0));
    assert_eq!(
        picked,
        Some(base_node),
        "brought-to-front node must win pick_node overlap"
    );

    // 3. Moving 1 node skips dynamic route resolution on all stationary visible edges!
    let vis_edges = view.visible_edge_ids(&store, viewport, None);
    assert!(vis_edges.len() >= 20);
    let moving_one = BTreeSet::from([nodes[0]]);
    let delta = CanvasPoint::new(24.0, 12.0);
    let mut dynamic_count = 0_usize;
    let mut stationary_count = 0_usize;
    for eid in &vis_edges {
        let facts = store.edge(*eid).unwrap();
        if view
            .resolve_edge_if_moved(&store, &facts, &moving_one, delta)
            .is_some()
        {
            dynamic_count += 1;
        } else {
            stationary_count += 1;
        }
    }
    assert_eq!(
        dynamic_count, 2,
        "corner node[0] has exactly 2 incident edges; all others must stay cached"
    );
    assert!(stationary_count >= 18);

    // 4. Interactive drag with viewport-culled alignment snap over 2,000 nodes stays fast & accurate
    let mut ctrl = CanvasController::new(InteractionConfig::default());
    let policy = store.policy();
    ctrl.on_node_pointer_down(
        &store,
        &mut view,
        nodes[0],
        ViewPoint::new(40.0, 40.0),
        SelectionMode::Replace,
        &policy,
    );
    let t_drag = Instant::now();
    for step in 1..=20 {
        let out = ctrl.on_pointer_move(
            &store,
            &mut view,
            ViewPoint::new(40.0 + step as f32 * 3.0, 40.0 + step as f32 * 2.0),
            viewport.size,
            &policy,
            None,
        );
        assert!(out.needs_redraw);
    }
    assert!(
        t_drag.elapsed().as_millis() < 250,
        "20 drag frames over 2000 nodes took {:?}",
        t_drag.elapsed()
    );
    let up = ctrl.on_pointer_up(
        &store,
        &mut view,
        ViewPoint::new(100.0, 80.0),
        &policy,
        None,
    );
    store.apply_changes(&up.changes).unwrap();
    view.sync_graph(&store);

    // 5. Subgraph copy/paste + single undo on 25-node slice inside 2,000-node graph
    let slice: Vec<_> = nodes[0..25].to_vec();
    assert!(store.copy_to_clipboard(slice));
    let (pasted_nodes, pasted_edges) = store
        .paste_from_clipboard(CanvasPoint::new(40.0, 40.0))
        .unwrap();
    assert_eq!(pasted_nodes.len(), 25);
    assert_eq!(pasted_edges.len(), 24);
    assert_eq!(store.graph().nodes.len(), 2_025);
    assert!(store.undo());
    assert_eq!(store.graph().nodes.len(), 2_000);
    assert_eq!(store.graph().edges.len(), 3_910);
}
