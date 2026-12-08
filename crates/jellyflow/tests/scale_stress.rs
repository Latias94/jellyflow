use std::collections::BTreeSet;
use std::time::Instant;

use jellyflow::{
    CanvasController, CanvasPoint, CanvasSize, CanvasView, Edge, Graph, GraphPolicy, GraphSource,
    GraphStore, InteractionConfig, Node, Port, PortCapacity, PortDirection, SelectionMode,
    ViewPoint, ViewRect, ViewSize,
};

fn build_large_grid_dag(cols: usize, rows: usize) -> (GraphStore<String>, Vec<jellyflow::NodeId>) {
    let mut graph = Graph::new();
    let mut nodes = Vec::with_capacity(cols * rows);
    let mut ins = Vec::with_capacity(cols * rows);
    let mut outs = Vec::with_capacity(cols * rows);

    for r in 0..rows {
        for c in 0..cols {
            let pos = CanvasPoint::new(c as f32 * 280.0, r as f32 * 160.0);
            let nid = graph.add_node(
                Node::new("op", pos, format!("Node {r},{c}"))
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

#[test]
fn large_graph_2000_nodes_viewport_culling_typing_fast_path_and_stationary_edge_skip() {
    // 50 x 40 = 2,000 nodes, 3,910 directed edges
    let (mut store, nodes) = build_large_grid_dag(50, 40);
    assert_eq!(store.graph().nodes.len(), 2_000);
    assert_eq!(store.graph().edges.len(), 3_910);

    let mut view = CanvasView::new();
    view.sync_graph(&store);

    // 1. Content-only typing edits bump only `content` revision -> 200 syncs are O(1)!
    let revs_before = store.revisions();
    let t_typing = Instant::now();
    for i in 0..200 {
        store
            .update_node_data_coalesced(nodes[0], "typing", |d| *d = format!("Typing char {i}"))
            .unwrap();
        view.sync_graph(&store);
    }
    let revs_after = store.revisions();
    assert_eq!(revs_before.topology, revs_after.topology);
    assert_eq!(revs_before.geometry, revs_after.geometry);
    assert!(revs_after.content > revs_before.content);
    assert!(
        t_typing.elapsed().as_millis() < 100,
        "200 content-only typing syncs on 2000 nodes took {:?}",
        t_typing.elapsed()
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
    let base_node = nodes[1];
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
            ViewPoint::new(40.0 + step as f32 * 5.0, 40.0 + step as f32 * 3.0),
            viewport.size,
            &policy,
            None,
        );
        assert!(out.needs_redraw);
    }
    assert!(
        t_drag.elapsed().as_millis() < 300,
        "20 drag frames over 2000 nodes took {:?}",
        t_drag.elapsed()
    );
    let up = ctrl.on_pointer_up(
        &store,
        &mut view,
        ViewPoint::new(140.0, 100.0),
        &policy,
        None,
    );
    store.apply_changes(up.changes()).unwrap();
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

#[test]
fn scale_5000_nodes_two_phase_pipeline_emphasis_knife_cut_and_live_port_compat() {
    use jellyflow::{
        CanvasEngine, EdgeAnchor, EmphasisMode, MiniMapOptions, MiniMapProjection, NodeEmphasis,
        PointerButton, RenderLayoutOptions, ToolMode, build_minimap_scene,
    };

    // 100 x 50 = 5,000 nodes, 9,850 directed edges, 10,000 ports!
    let (mut store, nodes) = build_large_grid_dag(100, 50);
    assert_eq!(store.graph().nodes.len(), 5_000);
    assert_eq!(store.graph().edges.len(), 9_850);

    // Switch to DAG policy (no cycles) so CycleReachCache actively validates port compatibility.
    store.set_policy(GraphPolicy::dag());

    let mut engine = CanvasEngine::new(InteractionConfig::shader_graph());
    engine.sync(&store);

    let vp_size = ViewSize::new(1440.0, 900.0);
    let opts = RenderLayoutOptions::default().with_viewport_size(vp_size);
    let policy = store.policy();

    // 1. Two-phase frame planning on 5,000 nodes virtualizes >98% of cards cleanly.
    let t_frame = Instant::now();
    let (presentation, layout_plan) = engine.plan_frame(&store, &policy, opts);
    let edge_plan = engine.plan_edges_from_layout(&store, vp_size, &presentation, &layout_plan);
    let frame_elapsed = t_frame.elapsed();
    assert!(
        layout_plan.foreground_nodes.len() < 75 && layout_plan.foreground_nodes.len() >= 15,
        "expected ~35 visible nodes in 1440x900 viewport, got {}",
        layout_plan.foreground_nodes.len()
    );
    assert!(
        edge_plan.resting_edges.len() + edge_plan.elevated_edges.len() < 250,
        "expected < 250 visible culled edges"
    );
    assert!(
        frame_elapsed.as_millis() < 250,
        "5,000-node two-phase frame plan took {frame_elapsed:?}"
    );

    // 2. SelectionLineage emphasis highlights upstream/downstream subgraph and elevates those edges.
    let focus_node = nodes[2 * 100 + 2];
    engine
        .view
        .selection
        .select_node(focus_node, SelectionMode::Replace);
    engine
        .view
        .set_emphasis_mode(EmphasisMode::selection_lineage(true, true));
    let (emph_pres, emph_layout) = engine.plan_frame(&store, &policy, opts);
    let emph_edges = engine.plan_edges_from_layout(&store, vp_size, &emph_pres, &emph_layout);
    assert!(
        emph_layout
            .foreground_nodes
            .iter()
            .any(|n| n.id == focus_node && n.emphasis == NodeEmphasis::Highlighted)
    );
    assert!(
        emph_layout
            .foreground_nodes
            .iter()
            .any(|n| n.emphasis == NodeEmphasis::Dimmed),
        "nodes outside focus_node lineage must be Dimmed"
    );
    assert!(
        !emph_edges.elevated_edges.is_empty(),
        "highlighted lineage edges must elevate above dimmed background edges"
    );
    let proj = MiniMapProjection::build(
        MiniMapProjection::world_bounds(&store, &engine.view, &emph_pres, vp_size).unwrap(),
        ViewRect::new(ViewPoint::new(0.0, 0.0), ViewSize::new(200.0, 140.0)),
        8.0,
    )
    .unwrap();
    let minimap = build_minimap_scene(
        &store,
        &engine.view,
        &emph_pres,
        vp_size,
        proj,
        MiniMapOptions::default(),
    );
    assert_eq!(minimap.nodes.len(), 5_000);
    assert!(minimap.edges.len() <= 2_000, "minimap edge cap must hold");

    // 3. Live port compatibility with CycleReachCache rejects upstream ancestor ports in O(1).
    let out_port = store
        .graph()
        .ports
        .values()
        .find(|p| p.node == focus_node && p.direction == PortDirection::Out)
        .unwrap()
        .id;
    let ancestor_in_port = store
        .graph()
        .ports
        .values()
        .find(|p| p.node == nodes[0] && p.direction == PortDirection::In)
        .unwrap()
        .id;
    let downstream_in_port = store
        .graph()
        .ports
        .values()
        .find(|p| p.node == nodes[4 * 100 + 4] && p.direction == PortDirection::In)
        .unwrap()
        .id;
    let start_vp = engine
        .view
        .viewport
        .screen_point_for_canvas(CanvasPoint::new(760.0, 368.0))
        .unwrap();
    {
        let jellyflow::CanvasEngine { view, session } = &mut engine;
        let _ = session.on_port_pointer_down(&store, view, out_port, start_vp, &policy, None);
    }
    assert_eq!(
        engine
            .session
            .controller()
            .port_compatibility(&store, ancestor_in_port, &policy, None),
        Some(false),
        "connecting to ancestor port on 5,000-node DAG must be rejected as cycle-forming"
    );
    assert_eq!(
        engine
            .session
            .controller()
            .port_compatibility(&store, downstream_in_port, &policy, None),
        Some(true),
        "connecting to downstream port on 5,000-node DAG must be allowed"
    );
    let _ = engine.session.on_cancel();

    // 4. Knife Cut severs visible edges cleanly and restores all 9,850 edges in 1 Undo.
    engine.view.set_emphasis_mode(EmphasisMode::None);
    engine.session.set_tool_mode(ToolMode::Cut);
    let cut_effects = {
        let jellyflow::CanvasEngine { view, session } = &mut engine;
        let _ = session.on_canvas_pointer_down(
            &store,
            view,
            PointerButton::Left,
            ViewPoint::new(240.0, 10.0),
            jellyflow::ModifiersState::default(),
            &policy,
        );
        let _ = session.on_pointer_move(
            &store,
            view,
            ViewPoint::new(240.0, 620.0),
            vp_size,
            &policy,
            None,
        );
        session.on_pointer_up(
            &store,
            view,
            Some(PointerButton::Left),
            ViewPoint::new(240.0, 620.0),
            &policy,
            None,
        )
    };
    assert!(
        !cut_effects.changes().is_empty(),
        "vertical knife slash across column 0->1 gap must slice edges"
    );
    let _ = EdgeAnchor::default();
    let report = store.apply_change_batch(&cut_effects.batch);
    assert!(report.applied && !report.summary.removed_edges.is_empty());
    assert!(store.graph().edges.len() < 9_850);
    assert!(store.undo());
    assert_eq!(store.graph().edges.len(), 9_850);
}

#[test]
fn deterministic_chaos_fuzz_1500_ops_preserves_invariants() {
    use jellyflow::{
        BranchSide, CanvasEngine, ConnectionEndpoint, EdgeAnchor, EdgeKind, EmphasisMode,
        MiniMapOptions, MiniMapProjection, ModifiersState, NodeSizing, PointerButton,
        RenderLayoutOptions, ToolMode, ViewportTransform, build_minimap_scene,
    };

    struct Rng(u64);
    impl Rng {
        fn next_u64(&mut self) -> u64 {
            let mut x = self.0;
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            self.0 = x;
            x
        }
        fn usize(&mut self, max: usize) -> usize {
            if max == 0 {
                0
            } else {
                (self.next_u64() as usize) % max
            }
        }
        fn f32_range(&mut self, lo: f32, hi: f32) -> f32 {
            let u = (self.next_u64() >> 40) as f32 / ((1u32 << 24) as f32);
            lo + (hi - lo) * u
        }
        fn bool(&mut self) -> bool {
            (self.next_u64() & 1) == 1
        }
    }

    let mut rng = Rng(0xDEAD_BEEF_CAFE_1337);
    let mut graph = Graph::<String, (), ()>::new();
    let mut node_ids = Vec::new();
    let mut container_ids = Vec::new();

    // Seed 2 backdrop containers + 36 mixed cards with ports and branch tree links.
    for i in 0..2 {
        let mut c = Node::new(
            "group",
            CanvasPoint::new(i as f32 * 900.0, 0.0),
            format!("Group {i}"),
        )
        .with_sizing(NodeSizing::fixed(600.0, 420.0));
        c.is_container = true;
        c.z_index = -10;
        let cid = graph.add_node(c);
        container_ids.push(cid);
        node_ids.push(cid);
    }
    for i in 0..36 {
        let mut n = Node::new(
            "card",
            CanvasPoint::new((i % 6) as f32 * 240.0, (i / 6) as f32 * 140.0),
            format!("Card {i}"),
        )
        .with_sizing(NodeSizing::fixed(180.0, 88.0));
        if i > 0 && i < 18 {
            n.branch_parent = Some(node_ids[2 + (i - 1) / 3]);
            n.sibling_order = i as i64 * 10;
            n.branch_side = if i % 2 == 0 {
                BranchSide::Right
            } else {
                BranchSide::Left
            };
        } else if i >= 24 {
            n.container = Some(container_ids[i % 2]);
        }
        let nid = graph.add_node(n);
        let p_in = graph
            .add_port(Port::new(nid, "in", PortDirection::In).with_capacity(PortCapacity::Multi));
        let p_out = graph.add_port(Port::new(nid, "out", PortDirection::Out));
        if i > 0 && i % 3 != 0 {
            let prev = node_ids[node_ids.len() - 1];
            if let Some(prev_out) = graph
                .ports
                .values()
                .find(|p| p.node == prev && p.direction == PortDirection::Out)
                .map(|p| p.id)
            {
                let _ = (p_out, prev_out);
                graph.add_edge(Edge::between_ports(prev, prev_out, nid, p_in));
            }
        }
        node_ids.push(nid);
    }

    let mut store = GraphStore::new(graph).with_policy(GraphPolicy::dag());
    let mut engine = CanvasEngine::new(InteractionConfig::mindmap());
    engine.sync(&store);

    let vp_size = ViewSize::new(1280.0, 800.0);
    let opts = RenderLayoutOptions::default()
        .with_viewport_size(vp_size)
        .with_lod_thresholds(Some(0.50), Some(0.26));

    for step in 0..1_500 {
        let policy = store.policy();
        let all_nodes: Vec<_> = store.graph().nodes.keys().copied().collect();
        let all_edges: Vec<_> = store.graph().edges.keys().copied().collect();
        let op = rng.usize(16);

        match op {
            0 => {
                // Add node with ports (sometimes at extreme coordinates ±100_000).
                let extreme = rng.usize(12) == 0;
                let pos = if extreme {
                    CanvasPoint::new(
                        rng.f32_range(-100_000.0, 100_000.0),
                        rng.f32_range(-100_000.0, 100_000.0),
                    )
                } else {
                    CanvasPoint::new(
                        rng.f32_range(-1200.0, 2400.0),
                        rng.f32_range(-800.0, 1600.0),
                    )
                };
                if all_nodes.len() < 120 {
                    let n = Node::new("card", pos, format!("Fuzz {step}"))
                        .with_sizing(NodeSizing::fixed(180.0, 80.0));
                    let nid = n.id;
                    let ports = vec![
                        Port::new(nid, "in", PortDirection::In).with_capacity(PortCapacity::Multi),
                        Port::new(nid, "out", PortDirection::Out),
                    ];
                    let _ = store.add_node_with_ports(n, ports);
                }
            }
            1 => {
                // Move random subset of nodes.
                if !all_nodes.is_empty() {
                    let id = all_nodes[rng.usize(all_nodes.len())];
                    let _ = store.move_nodes([(
                        id,
                        CanvasPoint::new(
                            rng.f32_range(-2000.0, 3000.0),
                            rng.f32_range(-1500.0, 2000.0),
                        ),
                    )]);
                }
            }
            2 => {
                // Connect two random ports (cycle/self-loop rejected safely by policy).
                if all_nodes.len() >= 2 {
                    let a = all_nodes[rng.usize(all_nodes.len())];
                    let b = all_nodes[rng.usize(all_nodes.len())];
                    let pa = store
                        .graph()
                        .ports
                        .values()
                        .find(|p| p.node == a && p.direction == PortDirection::Out)
                        .map(|p| p.id);
                    let pb = store
                        .graph()
                        .ports
                        .values()
                        .find(|p| p.node == b && p.direction == PortDirection::In)
                        .map(|p| p.id);
                    if let (Some(pa), Some(pb)) = (pa, pb) {
                        let _ = store.connect(
                            ConnectionEndpoint::port(a, pa),
                            ConnectionEndpoint::port(b, pb),
                            EdgeKind::Flow,
                        );
                    }
                }
            }
            3 => {
                // Splice a random node onto a random edge.
                if !all_edges.is_empty() && !all_nodes.is_empty() {
                    let eid = all_edges[rng.usize(all_edges.len())];
                    let nid = all_nodes[rng.usize(all_nodes.len())];
                    let pin = store
                        .graph()
                        .ports
                        .values()
                        .find(|p| p.node == nid && p.direction == PortDirection::In)
                        .map(|p| p.id);
                    let pout = store
                        .graph()
                        .ports
                        .values()
                        .find(|p| p.node == nid && p.direction == PortDirection::Out)
                        .map(|p| p.id);
                    if let (Some(pin), Some(pout)) = (pin, pout) {
                        let _ = store.splice_node_onto_edge(
                            eid,
                            nid,
                            EdgeAnchor::Port(pin),
                            EdgeAnchor::Port(pout),
                        );
                    }
                }
            }
            4 => {
                // Dissolve a random node (must keep graph valid and bridge compatible wires).
                if all_nodes.len() > 8 {
                    let nid = all_nodes[rng.usize(all_nodes.len())];
                    let _ = store.dissolve_node(nid);
                }
            }
            5 => {
                // Delete a random node or edge.
                if all_nodes.len() > 10 && rng.bool() {
                    let nid = all_nodes[rng.usize(all_nodes.len())];
                    let _ = store.delete([nid], std::iter::empty());
                } else if !all_edges.is_empty() {
                    let eid = all_edges[rng.usize(all_edges.len())];
                    let _ = store.delete(std::iter::empty(), [eid]);
                }
            }
            6 => {
                // Copy/paste a small random subgraph.
                if !all_nodes.is_empty() && all_nodes.len() < 110 {
                    let pick = all_nodes[rng.usize(all_nodes.len())];
                    if store.copy_to_clipboard([pick]) {
                        let _ = store.paste_from_clipboard(CanvasPoint::new(36.0, 36.0));
                    }
                }
            }
            7 => {
                let _ = store.undo();
            }
            8 => {
                let _ = store.redo();
            }
            9 => {
                // Toggle view-local collapse on random node.
                if !all_nodes.is_empty() {
                    let nid = all_nodes[rng.usize(all_nodes.len())];
                    let collapsed = engine.view.is_collapsed(nid);
                    engine
                        .view
                        .set_view_collapsed(&store, nid, Some(!collapsed));
                }
            }
            10 => {
                // Toggle focus root hoist on/off.
                if rng.bool() && !all_nodes.is_empty() {
                    let nid = all_nodes[rng.usize(all_nodes.len())];
                    engine.view.set_focus_root(&store, Some(nid));
                } else {
                    engine.view.set_focus_root(&store, None);
                }
            }
            11 => {
                // Switch EmphasisMode across all variants.
                let mode = match rng.usize(4) {
                    0 => EmphasisMode::None,
                    1 => EmphasisMode::selection_neighborhood(1 + rng.usize(2)),
                    2 => EmphasisMode::selection_lineage(rng.bool(), rng.bool()),
                    _ => {
                        let subset = all_nodes.iter().take(4).copied();
                        EmphasisMode::custom_nodes(subset)
                    }
                };
                engine.view.set_emphasis_mode(mode);
            }
            12 => {
                // Extreme zoom & pan sweeps (`0.05..4.0`).
                let zoom = rng.f32_range(0.05, 4.0);
                let pan = CanvasPoint::new(
                    rng.f32_range(-3000.0, 3000.0),
                    rng.f32_range(-2000.0, 2000.0),
                );
                if let Some(vp) = ViewportTransform::new(pan, zoom) {
                    let jellyflow::CanvasEngine { view, session } = &mut engine;
                    let _ = session.set_viewport(view, vp);
                }
            }
            13 => {
                // Interactive drag with random Shift/Alt modifiers!
                if !all_nodes.is_empty() {
                    let nid = all_nodes[rng.usize(all_nodes.len())];
                    let mods = ModifiersState {
                        shift: rng.bool(),
                        alt: rng.bool(),
                        ..ModifiersState::default()
                    };
                    let p0 = ViewPoint::new(rng.f32_range(40.0, 800.0), rng.f32_range(40.0, 600.0));
                    let p1 = ViewPoint::new(
                        p0.x + rng.f32_range(-160.0, 160.0),
                        p0.y + rng.f32_range(-160.0, 160.0),
                    );
                    let effects = {
                        let jellyflow::CanvasEngine { view, session } = &mut engine;
                        let _ = session.on_node_drag_down(&store, view, nid, p0, mods, &policy);
                        let _ = session.on_pointer_move_with_modifiers(
                            &store, view, p1, vp_size, mods, &policy, None,
                        );
                        session.on_pointer_up(
                            &store,
                            view,
                            Some(PointerButton::Left),
                            p1,
                            &policy,
                            None,
                        )
                    };
                    if !effects.changes().is_empty() {
                        let _ = store.apply_change_batch(&effects.batch);
                    }
                }
            }
            14 => {
                // Knife Cut sweep across random line.
                engine.session.set_tool_mode(ToolMode::Cut);
                let p0 = ViewPoint::new(rng.f32_range(20.0, 900.0), rng.f32_range(20.0, 700.0));
                let p1 = ViewPoint::new(rng.f32_range(20.0, 900.0), rng.f32_range(20.0, 700.0));
                let effects = {
                    let jellyflow::CanvasEngine { view, session } = &mut engine;
                    let _ = session.on_canvas_pointer_down(
                        &store,
                        view,
                        PointerButton::Left,
                        p0,
                        ModifiersState::default(),
                        &policy,
                    );
                    let _ = session.on_pointer_move(&store, view, p1, vp_size, &policy, None);
                    session.on_pointer_up(
                        &store,
                        view,
                        Some(PointerButton::Left),
                        p1,
                        &policy,
                        None,
                    )
                };
                if !effects.changes().is_empty() {
                    let _ = store.apply_change_batch(&effects.batch);
                }
                engine.session.set_tool_mode(ToolMode::Select);
            }
            _ => {
                let _ = engine.session.on_cancel();
            }
        }

        // Invariant checks after every chaotic mutation!
        assert!(
            store.graph().validate().is_ok(),
            "graph validation failed at chaos step {step}: {:?}",
            store.graph().validate()
        );
        engine.sync(&store);
        assert!(
            engine.view.viewport.is_valid(),
            "viewport became invalid at chaos step {step}"
        );

        // Run full two-phase scene plan + minimap every 15 steps to assert zero panics/NaNs.
        if step % 15 == 0 {
            let (pres, layout_plan) = engine.plan_frame(&store, &policy, opts);
            let _edge_plan = engine.plan_edges_from_layout(&store, vp_size, &pres, &layout_plan);
            for item in layout_plan
                .backdrop_nodes
                .iter()
                .chain(layout_plan.foreground_nodes.iter())
            {
                assert!(
                    item.screen_top_left.is_finite() && item.screen_size.width.is_finite(),
                    "non-finite node layout item at step {step}"
                );
            }
            if let Some(world) =
                MiniMapProjection::world_bounds(&store, &engine.view, &pres, vp_size)
                && let Some(proj) = MiniMapProjection::build(
                    world,
                    ViewRect::new(ViewPoint::new(0.0, 0.0), ViewSize::new(180.0, 120.0)),
                    6.0,
                )
            {
                let mm = build_minimap_scene(
                    &store,
                    &engine.view,
                    &pres,
                    vp_size,
                    proj,
                    MiniMapOptions::default(),
                );
                for r in mm.nodes.iter().chain(mm.containers.iter()) {
                    assert!(
                        r.rect.origin.is_finite()
                            && r.rect.size.width.is_finite()
                            && r.rect.size.height.is_finite(),
                        "non-finite minimap rect at step {step}"
                    );
                }
            }
        }
    }

    // Settle all gestures & animators and assert strict zero idle frame ticks!
    let _ = engine.session.on_cancel();
    for _ in 0..40 {
        let jellyflow::CanvasEngine { view, session } = &mut engine;
        if !session.needs_tick() {
            break;
        }
        let _ = session.on_tick(&store, view, 0.05, vp_size, &store.policy(), None);
    }
    assert!(
        !engine.session.needs_tick(),
        "CanvasInputSession must return to zero idle ticks after cancel + settle"
    );
}

#[test]
fn ux_primitives_drag_z_lift_shift_alt_modifiers_and_atomic_dissolve_node() {
    use jellyflow::{
        AlignmentAxis, CanvasEngine, EdgeAnchor, EdgeKind, ModifiersState, NodeSizing,
        RenderLayoutOptions, ResizeHandle,
    };

    let mut graph = Graph::<String, (), &'static str>::new();
    let mut a_node = Node::new("n", CanvasPoint::new(100.0, 100.0), "A".into())
        .with_sizing(NodeSizing::fixed(200.0, 100.0));
    a_node.resizable = Some(true);
    let a = graph.add_node(a_node);
    let b = graph.add_node(
        Node::new("n", CanvasPoint::new(400.0, 100.0), "B".into())
            .with_sizing(NodeSizing::fixed(200.0, 100.0)),
    );
    let mut c_node = Node::new("n", CanvasPoint::new(700.0, 60.0), "C".into())
        .with_sizing(NodeSizing::fixed(200.0, 100.0));
    c_node.branch_parent = Some(b);
    let c = graph.add_node(c_node);
    let d = graph.add_node(
        Node::new("n", CanvasPoint::new(700.0, 220.0), "D".into())
            .with_sizing(NodeSizing::fixed(200.0, 100.0)),
    );
    let a_out = graph.add_port(Port::with_data(a, "out", PortDirection::Out, "f32"));
    let b_in = graph.add_port(Port::with_data(b, "in", PortDirection::In, "f32"));
    let b_out = graph.add_port(Port::with_data(b, "out", PortDirection::Out, "f32"));
    let c_in = graph.add_port(Port::with_data(c, "in", PortDirection::In, "f32"));
    let d_in = graph.add_port(Port::with_data(d, "in", PortDirection::In, "f32"));
    graph.add_edge(Edge::between_ports(a, a_out, b, b_in));
    graph.add_edge(Edge::between_ports(b, b_out, c, c_in));
    graph.add_edge(Edge::between_ports(b, b_out, d, d_in));

    let mut store = GraphStore::new(graph)
        .with_policy(GraphPolicy::dag())
        .with_connection_validator(|g, src, dst, _kind| {
            if let (EdgeAnchor::Port(sp), EdgeAnchor::Port(tp)) = (src.anchor, dst.anchor)
                && g.ports.get(&sp).map(|p| p.data) == g.ports.get(&tp).map(|p| p.data)
            {
                Ok(())
            } else {
                Err("type mismatch".into())
            }
        });
    let mut cfg = InteractionConfig::default();
    cfg.grid_snap = Some(CanvasSize::new(50.0, 50.0));
    let mut engine = CanvasEngine::new(cfg);
    engine.sync(&store);
    let vp_size = ViewSize::new(1280.0, 800.0);
    let policy = store.policy();

    // 1. Shift-drag locks movement to horizontal axis, emits horizontal guide, AND lifts dragged
    //    node `a` to the tail of `foreground_nodes` above stationary cards!
    let _ = engine.view.bring_to_front(d);
    let shift_mods = ModifiersState {
        shift: true,
        ..ModifiersState::default()
    };
    {
        let jellyflow::CanvasEngine { view, session } = &mut engine;
        let _ = session.on_node_drag_down(
            &store,
            view,
            a,
            ViewPoint::new(150.0, 150.0),
            shift_mods,
            &policy,
        );
        let _ = session.on_pointer_move_with_modifiers(
            &store,
            view,
            ViewPoint::new(260.0, 185.0),
            vp_size,
            shift_mods,
            &policy,
            None,
        );
    }
    let (drag_pres, drag_plan) = engine.plan_frame(
        &store,
        &policy,
        RenderLayoutOptions::default().with_viewport_size(vp_size),
    );
    assert_eq!(
        drag_pres.drag_delta.y, 0.0,
        "Shift-drag must strictly lock Y axis to 0 when |dx| > |dy|"
    );
    assert!(
        drag_pres
            .alignment_guides
            .iter()
            .any(|g| g.axis == AlignmentAxis::Horizontal),
        "Shift-drag must emit an axis-lock alignment guide"
    );
    assert_eq!(
        drag_plan.foreground_nodes.last().map(|n| n.id),
        Some(a),
        "actively dragged node must be elevated to the tail of foreground_nodes"
    );

    // 2. Alt-drag bypasses 50px grid snap for exact pixel positioning!
    let alt_mods = ModifiersState {
        alt: true,
        ..ModifiersState::default()
    };
    {
        let jellyflow::CanvasEngine { view, session } = &mut engine;
        let _ = session.on_pointer_move_with_modifiers(
            &store,
            view,
            ViewPoint::new(167.0, 163.0),
            vp_size,
            alt_mods,
            &policy,
            None,
        );
    }
    let alt_delta = engine.session.presentation(&store, &engine.view).drag_delta;
    assert!(
        (alt_delta.x - 17.0).abs() < 0.01 && (alt_delta.y - 13.0).abs() < 0.01,
        "Alt-drag must bypass 50px grid snap, got {alt_delta:?}"
    );
    let _ = engine.session.on_cancel();

    // 3. Shift corner resize preserves initial 2:1 aspect ratio!
    {
        let jellyflow::CanvasEngine { view, session } = &mut engine;
        let _ = session.on_resize_handle_down(
            &store,
            view,
            a,
            ResizeHandle::BottomRight,
            ViewPoint::new(300.0, 200.0),
            &policy,
        );
        let _ = session.on_pointer_move_with_modifiers(
            &store,
            view,
            ViewPoint::new(400.0, 212.0),
            vp_size,
            shift_mods,
            &policy,
            None,
        );
    }
    let resized = engine
        .session
        .presentation(&store, &engine.view)
        .resizing_node
        .expect("resizing preview active")
        .rect
        .size;
    let ratio = resized.width / resized.height;
    assert!(
        (ratio - 2.0).abs() < 0.05,
        "Shift corner resize must preserve 2:1 aspect ratio, got {resized:?} (ratio {ratio})"
    );
    let _ = engine.session.on_cancel();

    // 4. Atomic `dissolve_node(b)`: removes `b`, promotes branch child `c` to `None`, bridges
    //    `a -> c` AND `a -> d`, and restores everything in 1 atomic Undo!
    let bridged = store.dissolve_node(b).expect("dissolve middle node B");
    assert_eq!(bridged.len(), 2, "must bridge both fan-out targets C and D");
    assert!(!store.graph().nodes.contains_key(&b));
    assert_eq!(store.graph().nodes[&c].branch_parent, None);
    assert!(
        store
            .graph()
            .edges
            .values()
            .any(|e| { e.source == a && e.target == c && e.kind == EdgeKind::Flow })
    );
    assert!(
        store
            .graph()
            .edges
            .values()
            .any(|e| { e.source == a && e.target == d && e.kind == EdgeKind::Flow })
    );

    assert!(store.undo());
    assert!(store.graph().nodes.contains_key(&b));
    assert_eq!(store.graph().nodes[&c].branch_parent, Some(b));
    assert_eq!(store.graph().edges.len(), 3);
}
