// The fast nextest profile filters test paths, which include this module name.
mod scale_stress {
    use std::collections::BTreeSet;
    use std::time::{Duration, Instant};

    use jellyflow::{
        AlignmentAxis, ApplyOutcome, BranchSide, CanvasEngine, CanvasInput, CanvasPoint,
        CanvasProfile, CanvasSize, CanvasView, ChangeReceipt, ConnectionDecision,
        ConnectionEndpoint, ConnectionRejection, Edge, EdgeAnchor, EdgeKind, EmphasisMode,
        FramePlan, Graph, GraphPolicy, GraphSource, GraphStore, HitTarget, InputContext,
        MiniMapOptions, ModifiersState, Node, NodeEmphasis, NodeId, NodeSizing, PasteOutcome,
        PointerButton, PointerCaptureEffect, PointerSample, Port, PortCapacity, PortDirection,
        ResizeHandle, ToolMode, ViewPoint, ViewRect, ViewSize, ViewportTransform, ZoomRange,
        build_minimap_scene,
    };

    fn check_budget(operation: &str, elapsed: Duration, budget_ms: u64) {
        eprintln!("{operation} took {:.2} ms", elapsed.as_secs_f64() * 1000.0);
        if std::env::var("JELLYFLOW_ENFORCE_PERF_BUDGET").as_deref() == Ok("1") {
            assert!(
                elapsed < Duration::from_millis(budget_ms),
                "{operation} took {elapsed:?}"
            );
        }
    }

    fn pointer(view_pos: ViewPoint, viewport_size: ViewSize, time: f64) -> PointerSample {
        PointerSample::new(
            view_pos,
            PointerButton::Left,
            ModifiersState::default(),
            viewport_size,
            time,
            1,
        )
    }

    fn frame(
        engine: &mut CanvasEngine,
        source: &impl GraphSource,
        viewport_size: ViewSize,
    ) -> FramePlan {
        let mount = engine.begin_frame(source, viewport_size);
        engine.finish_frame(source, mount, [])
    }

    fn expect_applied(outcome: Option<ApplyOutcome>) -> ChangeReceipt {
        match outcome {
            Some(ApplyOutcome::Applied(receipt)) => receipt,
            other => panic!("expected an applied change, got {other:?}"),
        }
    }

    fn build_large_grid_dag(cols: usize, rows: usize) -> (GraphStore<String>, Vec<NodeId>) {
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
        #[allow(clippy::disallowed_methods, reason = "stress harness timing")]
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
        let typing_elapsed = t_typing.elapsed();

        // 2. Viewport culling returns only local window nodes in exact draw_order
        let viewport = ViewRect::new(ViewPoint::new(0.0, 0.0), ViewSize::new(1280.0, 720.0));
        let visible = view.visible_nodes(&store, viewport, 64.0);
        assert!(
            (16..40).contains(&visible.len()),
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

        // 4. Time interactive drag with viewport-culled alignment snapping over 2,000 nodes.
        let mut engine = CanvasEngine::default();
        let _ = frame(&mut engine, &store, viewport.size);
        let context = InputContext::default();
        let down = engine.dispatch(
            &mut store,
            CanvasInput::PointerDown(pointer(ViewPoint::new(40.0, 40.0), viewport.size, 0.0)),
            context,
        );
        assert_eq!(
            down.capture,
            PointerCaptureEffect::Capture(PointerButton::Left)
        );
        #[allow(clippy::disallowed_methods, reason = "stress harness timing")]
        let t_drag = Instant::now();
        for step in 1..=20 {
            let sample = pointer(
                ViewPoint::new(40.0 + step as f32 * 5.0, 40.0 + step as f32 * 3.0),
                viewport.size,
                f64::from(step) / 60.0,
            );
            let effects = engine.dispatch(&mut store, CanvasInput::PointerMove(sample), context);
            assert!(effects.redraw);
        }
        let drag_elapsed = t_drag.elapsed();
        let up = engine.dispatch(
            &mut store,
            CanvasInput::PointerUp(pointer(ViewPoint::new(140.0, 100.0), viewport.size, 0.4)),
            context,
        );
        let receipt = expect_applied(up.last_apply_outcome().cloned());
        assert_eq!(receipt.delta.dirty_nodes, [nodes[0]]);
        assert!(!receipt.full_resync);
        assert_eq!(
            engine.view().node_rect(&store, nodes[0]).unwrap().origin,
            store.graph().nodes[&nodes[0]].pos
        );

        // 5. Copy and paste a 25-node slice, then restore the graph with one undo.
        assert!(store.copy_to_clipboard(nodes[..25].iter().copied()));
        let pasted = store.paste_from_clipboard(CanvasPoint::new(40.0, 40.0));
        let PasteOutcome::Inserted {
            nodes: pasted_nodes,
            edges: pasted_edges,
            ..
        } = pasted
        else {
            panic!("expected a pasted subgraph, got {pasted:?}");
        };
        assert_eq!(pasted_nodes.len(), 25);
        assert_eq!(pasted_edges.len(), 24);
        assert_eq!(store.graph().nodes.len(), 2_025);
        assert!(store.undo());
        assert_eq!(store.graph().nodes.len(), 2_000);
        assert_eq!(store.graph().edges.len(), 3_910);
        check_budget(
            "200 content-only typing syncs on 2000 nodes",
            typing_elapsed,
            100,
        );
        check_budget("20 drag frames over 2000 nodes", drag_elapsed, 300);
    }

    #[test]
    fn scale_5000_nodes_two_phase_pipeline_emphasis_knife_cut_and_live_port_compat() {
        // 100 x 50 = 5,000 nodes, 9,850 directed edges, and 10,000 ports.
        let (mut store, nodes) = build_large_grid_dag(100, 50);
        assert_eq!(store.graph().nodes.len(), 5_000);
        assert_eq!(store.graph().edges.len(), 9_850);
        store.set_policy(GraphPolicy::dag());

        let mut engine = CanvasEngine::new(CanvasProfile::shader_graph());
        engine.sync(&store);
        let vp_size = ViewSize::new(1440.0, 900.0);
        let context = InputContext::default();

        // The two-phase frame virtualizes over 98% of cards in this viewport.
        #[allow(clippy::disallowed_methods, reason = "stress harness timing")]
        let t_frame = Instant::now();
        let mount = engine.begin_frame(&store, vp_size);
        let mounted = mount.foreground_nodes.len();
        let scene = engine.finish_frame(&store, mount, []);
        let frame_elapsed = t_frame.elapsed();
        assert!(
            (15..75).contains(&mounted),
            "expected about 35 visible nodes, got {mounted}"
        );
        assert_eq!(scene.foreground_nodes.len(), mounted);
        assert!(scene.edge_plan.resting_edges.len() + scene.edge_plan.elevated_edges.len() < 250);
        let cached = store
            .graph()
            .edges
            .keys()
            .filter(|&&id| engine.view().edge_route(id).is_some())
            .count();
        assert!(cached < 400, "first frame cached {cached} routes");

        let focus_node = nodes[2 * 100 + 2];
        engine.select_node(&store, Some(focus_node));
        engine.set_emphasis_mode(EmphasisMode::selection_lineage(true, true));
        let emphasized = frame(&mut engine, &store, vp_size);
        assert!(
            emphasized
                .foreground_nodes
                .iter()
                .any(|n| n.id == focus_node && n.emphasis == NodeEmphasis::Highlighted)
        );
        assert!(
            emphasized
                .foreground_nodes
                .iter()
                .any(|n| n.emphasis == NodeEmphasis::Dimmed)
        );
        assert!(
            !emphasized.edge_plan.elevated_edges.is_empty(),
            "lineage edges must be elevated"
        );
        let minimap = build_minimap_scene(
            &store,
            engine.view(),
            &emphasized.presentation,
            vp_size,
            emphasized
                .minimap_projection
                .expect("minimap projection for the grid"),
            MiniMapOptions::default(),
        );
        assert_eq!(minimap.nodes.len(), 5_000);
        assert!(minimap.edges.len() <= 2_000, "minimap edge cap must hold");

        // Start a real wire at a port, then query compatibility from the active gesture's cycle cache.
        let port_on = |node, direction| {
            store
                .graph()
                .ports
                .values()
                .find(|port| port.node == node && port.direction == direction)
                .unwrap()
                .id
        };
        let out_port = port_on(focus_node, PortDirection::Out);
        let ancestor_in = port_on(nodes[0], PortDirection::In);
        let downstream_in = port_on(nodes[4 * 100 + 4], PortDirection::In);
        let screen_port = |port| {
            engine
                .viewport()
                .screen_point_for_canvas(engine.view().port_anchor(&store, port).unwrap().point)
                .unwrap()
        };
        let start = screen_port(out_port);
        let ancestor_pos = screen_port(ancestor_in);
        let downstream_pos = screen_port(downstream_in);
        assert_eq!(
            emphasized.hit_plan.pick(engine.view(), &store, start),
            HitTarget::Port(out_port)
        );
        let down = engine.dispatch(
            &mut store,
            CanvasInput::PointerDown(pointer(start, vp_size, 1.0)),
            context,
        );
        assert_eq!(
            down.capture,
            PointerCaptureEffect::Capture(PointerButton::Left)
        );
        engine.dispatch(
            &mut store,
            CanvasInput::PointerMove(pointer(ancestor_pos, vp_size, 1.1)),
            context,
        );
        assert_eq!(engine.port_compatibility(&store, ancestor_in), Some(false));
        assert!(
            matches!(engine.presentation(&store).connection_preview.unwrap().target,
                Some((endpoint, ConnectionDecision::Rejected(ConnectionRejection::CycleDetected)))
                    if endpoint.anchor == EdgeAnchor::Port(ancestor_in)
            )
        );
        engine.dispatch(
            &mut store,
            CanvasInput::PointerMove(pointer(downstream_pos, vp_size, 1.2)),
            context,
        );
        assert_eq!(engine.port_compatibility(&store, downstream_in), Some(true));
        assert!(
            matches!(engine.presentation(&store).connection_preview.unwrap().target,
                Some((endpoint, decision)) if endpoint.anchor == EdgeAnchor::Port(downstream_in) && decision.is_allowed()
            )
        );
        engine.dispatch(&mut store, CanvasInput::PointerCancel, context);
        assert_eq!(engine.port_compatibility(&store, downstream_in), None);
        assert_eq!(store.graph().edges.len(), 9_850);

        engine.set_emphasis_mode(EmphasisMode::None);
        engine.set_tool_mode(ToolMode::Cut);
        let start = ViewPoint::new(240.0, 10.0);
        let end = ViewPoint::new(240.0, 620.0);
        engine.dispatch(
            &mut store,
            CanvasInput::PointerDown(pointer(start, vp_size, 2.0)),
            context,
        );
        engine.dispatch(
            &mut store,
            CanvasInput::PointerMove(pointer(end, vp_size, 2.1)),
            context,
        );
        let cut = engine.dispatch(
            &mut store,
            CanvasInput::PointerUp(pointer(end, vp_size, 2.2)),
            context,
        );
        let receipt = expect_applied(cut.last_apply_outcome().cloned());
        assert!(!receipt.delta.removed_edges.is_empty());
        assert_eq!(receipt.summary.removed_edges, receipt.delta.removed_edges);
        assert_eq!(
            store.graph().edges.len(),
            9_850 - receipt.delta.removed_edges.len()
        );
        assert!(store.undo());
        assert_eq!(store.graph().edges.len(), 9_850);
        check_budget("5,000-node two-phase frame plan", frame_elapsed, 250);
    }

    #[test]
    fn deterministic_chaos_fuzz_1500_ops_preserves_invariants() {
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
            let p_in = graph.add_port(
                Port::new(nid, "in", PortDirection::In).with_capacity(PortCapacity::Multi),
            );
            graph.add_port(Port::new(nid, "out", PortDirection::Out));
            if i > 0 && i % 3 != 0 {
                let prev = node_ids[node_ids.len() - 1];
                if let Some(prev_out) = graph
                    .ports
                    .values()
                    .find(|p| p.node == prev && p.direction == PortDirection::Out)
                    .map(|p| p.id)
                {
                    graph.add_edge(Edge::between_ports(prev, prev_out, nid, p_in));
                }
            }
            node_ids.push(nid);
        }

        let mut store = GraphStore::new(graph).with_policy(GraphPolicy::dag());
        let mut profile = CanvasProfile::mindmap();
        profile.camera.zoom_range = ZoomRange::new(0.05, 4.0);
        profile.scene.overview_zoom = Some(0.26);
        profile.scene.minimap.size = ViewSize::new(180.0, 120.0);
        // Exercise semantic drop handling for groups as well as for single cards.
        profile.drop.single_node_reparent_only = false;
        profile.drop.single_node_merge_only = false;
        let mut engine = CanvasEngine::new(profile);
        engine.sync(&store);
        let vp_size = ViewSize::new(1280.0, 800.0);
        let context = InputContext::default();
        let mut applied_drags = 0;

        for step in 0..1_500 {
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
                            Port::new(nid, "in", PortDirection::In)
                                .with_capacity(PortCapacity::Multi),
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
                    if !all_nodes.is_empty() {
                        let node = all_nodes[rng.usize(all_nodes.len())];
                        engine.toggle_view_collapsed(&store, node);
                    }
                }
                10 => {
                    let root = (rng.bool() && !all_nodes.is_empty())
                        .then(|| all_nodes[rng.usize(all_nodes.len())]);
                    engine.set_focus_root(&store, root);
                }
                11 => {
                    let mode = match rng.usize(4) {
                        0 => EmphasisMode::None,
                        1 => EmphasisMode::selection_neighborhood(1 + rng.usize(2)),
                        2 => EmphasisMode::selection_lineage(rng.bool(), rng.bool()),
                        _ => EmphasisMode::custom_nodes(all_nodes.iter().take(4).copied()),
                    };
                    engine.set_emphasis_mode(mode);
                }
                12 => {
                    // Sweep the full zoom range and pan through negative coordinates.
                    let zoom = rng.f32_range(0.05, 4.0);
                    let pan = CanvasPoint::new(
                        rng.f32_range(-3000.0, 3000.0),
                        rng.f32_range(-2000.0, 2000.0),
                    );
                    engine.set_viewport(ViewportTransform::new(pan, zoom).unwrap());
                }
                13 => {
                    // Choose a point the engine actually picks as a card, including during animations.
                    if engine.is_content_offscreen(vp_size) {
                        engine.back_to_content(&store, vp_size, 32.0, None);
                    }
                    let scene = frame(&mut engine, &store, vp_size);
                    let points: Vec<_> = scene
                        .foreground_nodes
                        .iter()
                        .filter_map(|card| {
                            let center = ViewPoint::new(
                                card.screen_top_left.x + card.screen_size.width * 0.5,
                                card.screen_top_left.y + card.screen_size.height * 0.5,
                            );
                            ((0.0..vp_size.width).contains(&center.x)
                                && (0.0..vp_size.height).contains(&center.y)
                                && scene.hit_plan.pick(engine.view(), &store, center)
                                    == HitTarget::Node(card.id))
                            .then_some(center)
                        })
                        .collect();
                    if let Some(&start) = points.get(rng.usize(points.len())) {
                        let time = f64::from(step);
                        let mut sample = pointer(start, vp_size, time);
                        sample.modifiers.shift = rng.bool();
                        sample.modifiers.alt = rng.bool();
                        let down =
                            engine.dispatch(&mut store, CanvasInput::PointerDown(sample), context);
                        assert_eq!(
                            down.capture,
                            PointerCaptureEffect::Capture(PointerButton::Left),
                            "drag capture at chaos step {step}"
                        );
                        sample.view_pos = ViewPoint::new(
                            start.x + rng.f32_range(-160.0, 160.0),
                            start.y + rng.f32_range(-160.0, 160.0),
                        );
                        sample.timestamp_secs = time + 0.1;
                        engine.dispatch(&mut store, CanvasInput::PointerMove(sample), context);
                        sample.timestamp_secs = time + 0.2;
                        let up =
                            engine.dispatch(&mut store, CanvasInput::PointerUp(sample), context);
                        if let Some(ApplyOutcome::Applied(receipt)) =
                            up.last_apply_outcome().cloned()
                        {
                            applied_drags += 1;
                            assert_eq!(receipt.document, store.source_id());
                            assert_eq!(receipt.revisions, store.revisions());
                        }
                    }
                }
                14 => {
                    engine.set_tool_mode(ToolMode::Cut);
                    let start =
                        ViewPoint::new(rng.f32_range(20.0, 900.0), rng.f32_range(20.0, 700.0));
                    let end =
                        ViewPoint::new(rng.f32_range(20.0, 900.0), rng.f32_range(20.0, 700.0));
                    let time = f64::from(step);
                    engine.dispatch(
                        &mut store,
                        CanvasInput::PointerDown(pointer(start, vp_size, time)),
                        context,
                    );
                    engine.dispatch(
                        &mut store,
                        CanvasInput::PointerMove(pointer(end, vp_size, time + 0.1)),
                        context,
                    );
                    engine.dispatch(
                        &mut store,
                        CanvasInput::PointerUp(pointer(end, vp_size, time + 0.2)),
                        context,
                    );
                    engine.set_tool_mode(ToolMode::Select);
                }
                _ => {
                    engine.dispatch(&mut store, CanvasInput::PointerCancel, context);
                }
            }

            assert!(
                store.graph().validate().is_ok(),
                "graph validation failed at chaos step {step}: {:?}",
                store.graph().validate()
            );
            engine.sync(&store);
            assert!(
                engine.viewport().is_valid(),
                "viewport became invalid at chaos step {step}"
            );
            assert_eq!(
                engine.captured_button(),
                None,
                "pointer left captured at chaos step {step}"
            );
            if engine.needs_tick() {
                engine.dispatch(
                    &mut store,
                    CanvasInput::Tick {
                        dt_secs: 1.0 / 60.0,
                    },
                    context,
                );
            }

            // Exercise the complete frame and minimap every 15 steps.
            if step % 15 == 0 {
                let scene = frame(&mut engine, &store, vp_size);
                for item in scene.backdrop_nodes.iter().chain(&scene.foreground_nodes) {
                    assert!(
                        item.screen_rect().is_positive_finite(),
                        "invalid node layout item at step {step}"
                    );
                }
                if let Some(projection) = scene.minimap_projection {
                    let minimap = build_minimap_scene(
                        &store,
                        engine.view(),
                        &scene.presentation,
                        vp_size,
                        projection,
                        MiniMapOptions::default(),
                    );
                    for item in minimap.nodes.iter().chain(&minimap.containers) {
                        assert!(
                            item.rect.is_positive_finite(),
                            "invalid minimap rect at step {step}"
                        );
                    }
                }
            }
        }
        assert!(
            applied_drags > 0,
            "the chaos run must commit real pointer drags"
        );

        engine.dispatch(&mut store, CanvasInput::PointerCancel, context);
        for _ in 0..40 {
            if !engine.needs_tick() {
                break;
            }
            engine.dispatch(&mut store, CanvasInput::Tick { dt_secs: 0.05 }, context);
        }
        assert!(
            !engine.needs_tick(),
            "the engine must settle to zero idle ticks"
        );
    }

    #[test]
    fn ux_primitives_drag_z_lift_shift_alt_modifiers_and_atomic_dissolve_node() {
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
        let mut original_edges = [
            graph.add_edge(Edge::between_ports(a, a_out, b, b_in)),
            graph.add_edge(Edge::between_ports(b, b_out, c, c_in)),
            graph.add_edge(Edge::between_ports(b, b_out, d, d_in)),
        ];
        original_edges.sort_unstable();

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
        let mut profile = CanvasProfile::spatial_hypertext();
        profile.gestures.grid_snap = Some(CanvasSize::new(50.0, 50.0));
        let mut engine = CanvasEngine::new(profile);
        let vp_size = ViewSize::new(1280.0, 800.0);
        let context = InputContext::default();
        let _ = frame(&mut engine, &store, vp_size);

        // Put D above A using a regular click, then clear selection before the Shift-drag.
        let front = ViewPoint::new(800.0, 270.0);
        engine.dispatch(
            &mut store,
            CanvasInput::PointerDown(pointer(front, vp_size, 1.0)),
            context,
        );
        engine.dispatch(
            &mut store,
            CanvasInput::PointerUp(pointer(front, vp_size, 1.1)),
            context,
        );
        assert_eq!(
            frame(&mut engine, &store, vp_size)
                .foreground_nodes
                .last()
                .map(|n| n.id),
            Some(d)
        );
        engine.select_node(&store, None);

        let mut sample = pointer(ViewPoint::new(150.0, 150.0), vp_size, 2.0);
        sample.modifiers.shift = true;
        engine.dispatch(&mut store, CanvasInput::PointerDown(sample), context);
        sample.view_pos = ViewPoint::new(260.0, 185.0);
        sample.timestamp_secs = 2.1;
        engine.dispatch(&mut store, CanvasInput::PointerMove(sample), context);
        let live = frame(&mut engine, &store, vp_size);
        assert_eq!(
            live.presentation.drag_delta.y, 0.0,
            "Shift locks the horizontal drag axis"
        );
        assert!(
            live.presentation
                .alignment_guides
                .iter()
                .any(|guide| guide.axis == AlignmentAxis::Horizontal)
        );
        assert_eq!(
            live.foreground_nodes.last().map(|n| n.id),
            Some(a),
            "the dragged card paints on top"
        );

        sample.view_pos = ViewPoint::new(167.0, 163.0);
        sample.modifiers.shift = false;
        sample.modifiers.alt = true;
        sample.timestamp_secs = 2.2;
        engine.dispatch(&mut store, CanvasInput::PointerMove(sample), context);
        let delta = engine.presentation(&store).drag_delta;
        assert!(
            (delta.x - 17.0).abs() < 0.01 && (delta.y - 13.0).abs() < 0.01,
            "Alt-drag bypasses the 50px grid, got {delta:?}"
        );
        let canceled = engine.dispatch(&mut store, CanvasInput::PointerCancel, context);
        assert_eq!(canceled.capture, PointerCaptureEffect::Release);
        assert!(canceled.last_apply_outcome().cloned().is_none());
        assert_eq!(store.graph().nodes[&a].pos, CanvasPoint::new(100.0, 100.0));

        let resting = frame(&mut engine, &store, vp_size);
        let corner = resting
            .resize_handles()
            .iter()
            .find(|handle| handle.node == a && handle.handle == ResizeHandle::BottomRight)
            .expect("card A has a bottom-right resize handle")
            .screen_pos;
        engine.dispatch(
            &mut store,
            CanvasInput::PointerDown(pointer(corner, vp_size, 3.0)),
            context,
        );
        let mut sample = pointer(
            ViewPoint::new(corner.x + 100.0, corner.y + 12.0),
            vp_size,
            3.1,
        );
        sample.modifiers.shift = true;
        engine.dispatch(&mut store, CanvasInput::PointerMove(sample), context);
        let resized = engine
            .presentation(&store)
            .resizing_node
            .expect("live corner resize")
            .rect
            .size;
        assert!(
            (resized.width / resized.height - 2.0).abs() < 0.05,
            "Shift preserves the 2:1 aspect ratio: {resized:?}"
        );
        let canceled = engine.dispatch(&mut store, CanvasInput::PointerCancel, context);
        assert_eq!(canceled.capture, PointerCaptureEffect::Release);
        assert!(canceled.last_apply_outcome().cloned().is_none());
        assert_eq!(
            store.graph().nodes[&a].sizing,
            NodeSizing::fixed(200.0, 100.0)
        );

        // Dissolve B, promote C, bridge both fan-out targets, and undo the change atomically.
        let outcome = engine.dissolve_node(&mut store, b);
        let ApplyOutcome::Applied(receipt) = outcome else {
            panic!("expected to dissolve B, got {outcome:?}");
        };
        assert_eq!(receipt.delta.removed_nodes, [b]);
        assert_eq!(receipt.delta.removed_edges, original_edges);
        assert_eq!(receipt.delta.added_edges.len(), 2);
        assert_eq!(receipt.summary.added_edges, receipt.delta.added_edges);
        assert_eq!(receipt.summary.removed_edges, original_edges);
        assert!(receipt.delta.hierarchy_changed);
        assert!(!store.graph().nodes.contains_key(&b));
        assert_eq!(store.graph().nodes[&c].branch_parent, None);
        let targets: BTreeSet<_> = receipt
            .delta
            .added_edges
            .iter()
            .map(|edge| {
                let facts = &store.graph().edges[edge];
                assert_eq!(facts.source, a);
                assert_eq!(facts.kind, EdgeKind::Flow);
                facts.target
            })
            .collect();
        assert_eq!(targets, BTreeSet::from([c, d]));

        assert!(store.undo());
        assert!(store.graph().nodes.contains_key(&b));
        assert_eq!(store.graph().nodes[&c].branch_parent, Some(b));
        assert_eq!(
            store.graph().edges.keys().copied().collect::<Vec<_>>(),
            original_edges
        );
        assert!(!store.undo());
    }
}
