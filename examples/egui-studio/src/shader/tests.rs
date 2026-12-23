use jellyflow::{CommitError, ResolvedSpliceAnchors, resolve_splice_anchors};

use super::*;

#[test]
fn rename_preserves_a_concurrent_title_change() {
    let mut scene = ShaderScene::new();
    let id = scene.color_ramp_node;
    scene.start_rename(id);
    scene.rename.as_mut().unwrap().draft_mut().push('!');
    scene
        .store
        .update_node_data(id, |card| card.title = "Updated".into())
        .unwrap();
    scene.commit_rename(true);
    assert_eq!(scene.store.graph().nodes[&id].data.title, "Updated");
    assert!(scene.rename.is_none());
}

#[test]
fn splice_prefers_free_ports_and_rejects_replacing_an_unrelated_wire() {
    let mut graph = ShaderGraph::new();
    let mut math = |title| {
        let (node, ports) =
            ShaderScene::make_math_node(ShaderKind::Multiply, title, CanvasPoint::default(), None);
        let node = graph.add_node(node);
        (node, ports.map(|port| graph.add_port(port)))
    };
    let (upstream, [_, upstream_out]) = math("Upstream");
    let (downstream, [downstream_in, _]) = math("Downstream");
    let (feeder, [_, feeder_out]) = math("Feeder");
    let (insert, [occupied, output]) = math("Insert");
    let free = graph.add_port(Port::with_data(
        insert,
        "spare",
        PortDirection::In,
        ShaderPort {
            label: "Spare".to_owned(),
            ty: PortType::Float,
            slot: 1,
        },
    ));
    let original = graph.add_edge(Edge::between_ports(
        upstream,
        upstream_out,
        downstream,
        downstream_in,
    ));
    let existing = graph.add_edge(Edge::between_ports(feeder, feeder_out, insert, occupied));
    let mut store = ShaderStore::new(graph)
        .with_policy(GraphPolicy::dag())
        .with_connection_validator(validate_shader_connection);
    let before = store.graph().edges.clone();
    let splice = |input| GraphChange::SpliceNodeOntoEdge {
        edge: original,
        node: insert,
        in_anchor: EdgeAnchor::Port(input),
        out_anchor: EdgeAnchor::Port(output),
        allow_replace_existing: false,
    };
    let mut canvas = FlowCanvasState::default();
    let rejected = canvas.engine.command(&mut store, vec![splice(occupied)]);
    assert!(
        matches!(rejected, ApplyOutcome::Rejected(CommitError::SpliceWouldReplaceEdge { existing_edge }) if existing_edge == existing)
    );
    assert_eq!(store.graph().edges, before);
    assert!(!store.undo());

    assert_eq!(
        resolve_splice_anchors(
            &store,
            original,
            insert,
            SpliceAnchorPolicy::AutoCompatible,
            |out, inp| shader_ports_compatible(&store, out, inp),
        ),
        Some(ResolvedSpliceAnchors {
            in_anchor: EdgeAnchor::Port(free),
            out_anchor: EdgeAnchor::Port(output),
        })
    );
    let request = |roots, payload| {
        DropRequest::new(
            jellyflow::DropPreview::new(
                DropIntent::SpliceEdge {
                    edge: original,
                    canvas_pos: CanvasPoint::new(240., 120.),
                },
                None,
                None,
            ),
            roots,
            Vec::new(),
            CanvasPoint::default(),
            CanvasPoint::default(),
            payload,
            jellyflow::ChangeBatch::default(),
        )
    };
    let committed = ShaderScene::handle_drop(&mut store, request(vec![insert], None));
    assert!(
        matches!(committed, DropCommitOutcome::Committed { receipt, semantic_completed: true }
            if receipt.delta.removed_edges == [original])
    );
    assert_eq!(store.graph().edges[&existing], before[&existing]);
    assert_eq!(store.graph().edges.len(), 3);
    assert!(store.undo());
    assert_eq!(store.graph().edges, before);
    let graph = store.graph().clone();
    let external = ShaderScene::handle_drop(&mut store, request(vec![], Some("inv".into())));
    assert!(
        matches!(external, DropCommitOutcome::Committed { receipt, semantic_completed: true }
            if receipt.delta.added_nodes.len() == 1 && receipt.delta.removed_edges == [original])
    );
    assert!(store.undo());
    assert_eq!(store.graph().edges, graph.edges);
    assert_eq!(store.graph().nodes.len(), graph.nodes.len());
    assert_eq!(store.graph().ports.len(), graph.ports.len());
    assert!(!store.can_undo());
}

#[test]
fn external_splice_rolls_back_on_incompatible_wire() {
    let (mut store, _) = build_seed_shader_store();
    let edge = store
        .graph()
        .edges
        .values()
        .find(|edge| {
            let port = edge.source_anchor.port_id().unwrap();
            store.graph().ports[&port].data.ty == PortType::Texture2D
        })
        .unwrap()
        .id;
    let before = store.revisions();
    let request = DropRequest::new(
        jellyflow::DropPreview::new(
            DropIntent::SpliceEdge {
                edge,
                canvas_pos: CanvasPoint::new(200., 140.),
            },
            None,
            None,
        ),
        vec![],
        vec![],
        CanvasPoint::default(),
        CanvasPoint::default(),
        Some("mul".into()),
        jellyflow::ChangeBatch::default(),
    );
    let outcome = ShaderScene::handle_drop(&mut store, request);
    assert!(
        matches!(outcome, DropCommitOutcome::Rejected(_)),
        "{outcome:?}"
    );
    assert_eq!(store.revisions(), before);
    assert!(store.graph().edges.contains_key(&edge));
    assert!(!store.can_undo());
}

#[test]
fn semantic_cache_ignores_moves_and_search_tracks_history() {
    let mut s = ShaderScene::new();
    let id = s.color_ramp_node;
    let ctx = Context::default();
    s.search_query = "  COLOR RAMP ".into();
    let matched = |s: &mut ShaderScene| {
        s.refresh_search();
        matches!(s.canvas.engine.view().emphasis_mode(), EmphasisMode::Custom {nodes,..} if nodes.contains(&id))
    };
    assert!(matched(&mut s));
    s.refresh_outputs(&ctx);
    let rev = s.cached_rev;
    let pixels = s.sphere_rgba.as_ptr();
    s.store
        .move_nodes([(id, CanvasPoint::new(105., 202.))])
        .unwrap();
    s.refresh_outputs(&ctx);
    assert_eq!(rev, s.cached_rev);
    assert_eq!(pixels, s.sphere_rgba.as_ptr());
    s.store
        .update_node_data(id, |n| n.title = "Gradient".into())
        .unwrap();
    assert!(!matched(&mut s));
    assert!(s.store.undo());
    assert!(matched(&mut s));
    assert!(s.store.redo());
    assert!(!matched(&mut s));
}

#[test]
fn ramp_drag_is_one_undo_per_gesture_and_noop_preserves_redo() {
    let mut s = ShaderScene::new();
    let id = s.color_ramp_node;
    let initial = s.store.graph().nodes[&id].data.param_a;
    for x in [0.4, 0.5, 0.6] {
        s.set_ramp_parameter(true, x, true);
    }
    s.store.seal_undo_group();
    s.set_ramp_parameter(true, 0.7, true);
    s.store.seal_undo_group();
    assert!(s.store.undo());
    assert_eq!(s.store.graph().nodes[&id].data.param_a, 0.6);
    assert!(s.store.undo());
    assert_eq!(s.store.graph().nodes[&id].data.param_a, initial);
    s.set_ramp_parameter(true, initial, false);
    assert!(s.store.can_redo());
    assert!(!s.store.can_undo());
}

#[test]
fn starting_a_slider_drag_seals_an_unfinished_parameter_group() {
    use egui::{Event, Modifiers, PointerButton};
    let ctx = Context::default();
    let mut scene = ShaderScene::new();
    scene.set_ramp_parameter(true, 0.45, true);
    let frame = |scene: &mut ShaderScene, events| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(300., 720.))),
                events,
                ..Default::default()
            },
            |ui| scene.ui_inspector(&ctx, ui),
        );
        output.textures_delta.clear();
        output
    };
    let output = frame(&mut scene, vec![]);
    let y = output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(t) if t.galley.text() == "Hue Shift" => {
                Some(t.pos.y + t.galley.size().y * 0.5)
            }
            _ => None,
        })
        .unwrap();
    let pos = egui::pos2(82., y);
    let button = |pressed| Event::PointerButton {
        pos,
        pressed,
        button: PointerButton::Primary,
        modifiers: Modifiers::NONE,
    };
    frame(&mut scene, vec![Event::PointerMoved(pos), button(true)]);
    frame(&mut scene, vec![button(false)]);
    assert_ne!(
        scene.store.graph().nodes[&scene.color_ramp_node]
            .data
            .param_a,
        0.45
    );
    assert!(scene.store.undo());
    assert_eq!(
        scene.store.graph().nodes[&scene.color_ramp_node]
            .data
            .param_a,
        0.45
    );
}

#[test]
fn leaving_shader_during_drag_separates_the_next_parameter_change() {
    let mut scene = ShaderScene::new();
    scene.set_ramp_parameter(true, 0.45, true);
    scene.leave_scene();
    scene.set_ramp_parameter(true, 0.8, true);
    assert!(scene.store.undo());
    assert_eq!(
        scene.store.graph().nodes[&scene.color_ramp_node]
            .data
            .param_a,
        0.45
    );
}

#[test]
fn muted_noise_broadcasts_one_scalar_before_the_muted_ramp() {
    let scene = ShaderScene::new();
    let mut graph = scene.store.graph().clone();
    for node in graph.nodes.values_mut() {
        node.muted = matches!(
            node.data.kind,
            ShaderKind::SimplexNoise | ShaderKind::ColorRamp
        );
    }
    let steps = eval::plan(&graph).unwrap();
    let (index, noise) = steps
        .iter()
        .enumerate()
        .find(|(_, s)| s.kind == ShaderKind::Reroute(PortType::Float))
        .unwrap();
    let eval::Arg::Register(input) = noise.args[0] else {
        panic!()
    };
    let mut registers = vec![[0.; 3]; steps.len()];
    eval::pixel(&steps, &mut registers, [0.25, 0.8, 0.5], [0., 0., 1.]);
    assert_ne!(registers[input][0], registers[input][1]);
    assert_eq!(registers[index], [registers[input][0]; 3]);
    let (_, code) = evaluate_shader(&graph);
    assert!(code.contains(&format!("let r{index} = vec3f(r{input}.x);")));
}

#[test]
fn fragment_and_preview_follow_reachable_wires_and_long_chains() {
    let s = ShaderScene::new();
    let mut g = s.store.graph().clone();
    let ramp = s.color_ramp_node;
    let master = g
        .nodes
        .values()
        .find(|n| n.data.kind == ShaderKind::PbrMaster)
        .unwrap()
        .id;
    let base = g
        .edges
        .values()
        .find(|e| e.source == ramp && e.target == master)
        .unwrap()
        .id;
    let (pixels, code) = evaluate_shader(&g);
    if let Some(dir) = std::env::var_os("JELLYFLOW_CAPTURE_EGUI_DIR") {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(std::path::Path::new(&dir).join("preview.wgsl"), &code).unwrap();
    }
    g.edges.remove(&base);
    let (disconnected, default_code) = evaluate_shader(&g);
    assert_ne!(pixels, disconnected);
    assert!(default_code.contains("let base = vec3f(0.4, 0.6, 0.9)"));
    let input = g.edges.values().find(|e| e.target == ramp).unwrap().clone();
    g.edges.remove(&input.id);
    let EdgeAnchor::Port(mut out) = input.source_anchor else {
        panic!()
    };
    let EdgeAnchor::Port(dest) = input.target_anchor else {
        panic!()
    };
    let mut src = input.source;
    for _ in 0..17 {
        let (node, [a, b]) =
            ShaderScene::make_math_node(ShaderKind::Invert, "Invert", CanvasPoint::default(), None);
        let id = g.add_node(node);
        let a = g.add_port(a);
        let b = g.add_port(b);
        g.add_edge(Edge::between_ports(src, out, id, a));
        src = id;
        out = b;
    }
    g.add_edge(Edge::between_ports(src, out, ramp, dest));
    let (inverted, chain) = evaluate_shader(&g);
    assert_ne!(inverted, disconnected);
    assert_eq!(chain.matches("vec3f(1.0) - r").count(), 17);
    g.nodes.get_mut(&src).unwrap().muted = true;
    let (bypassed, code) = evaluate_shader(&g);
    assert_eq!(code.matches("vec3f(1.0) - r").count(), 16);
    assert!(
        bypassed
            .iter()
            .zip(&disconnected)
            .all(|(a, b)| a.abs_diff(*b) <= 1)
    );
    g.nodes.get_mut(&ramp).unwrap().muted = true;
    assert!(!evaluate_shader(&g).1.contains("irid_ramp"));
    // Replace the last math input with the ramp output to create a real cycle.
    g.edges.retain(|_, edge| edge.target != src);
    let port = |id, dir| {
        g.ports
            .values()
            .find(|p| p.node == id && p.direction == dir)
            .unwrap()
            .id
    };
    g.add_edge(Edge::between_ports(
        ramp,
        port(ramp, PortDirection::Out),
        src,
        port(src, PortDirection::In),
    ));
    assert!(matches!(
        eval::plan(&g),
        Err("Cycle in reachable shader inputs")
    ));
}

#[test]
fn f2_reveals_a_shader_node_and_blur_commits_before_double_click_rename() {
    use egui::{Event, Modifiers, PointerButton, RawInput};

    let ctx = Context::default();
    let mut scene = ShaderScene::new();
    scene.canvas.reduce_motion = true;
    let mut time = 0.0;
    let mut step = |scene: &mut ShaderScene, events, focus_canvas| {
        time += 0.03;
        ctx.run_ui(
            RawInput {
                events,
                time: Some(time),
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1440., 900.))),
                ..Default::default()
            },
            |ui| {
                if focus_canvas {
                    ctx.memory_mut(|m| m.request_focus(ui.next_auto_id()));
                }
                scene.ui_canvas(&ctx, ui);
            },
        )
        .textures_delta
        .clear();
    };
    for _ in 0..4 {
        step(&mut scene, vec![], false);
    }
    let id = scene.color_ramp_node;
    let rect = |scene: &ShaderScene| {
        scene
            .canvas
            .engine
            .view()
            .node_rect(&scene.store, id)
            .unwrap()
    };
    let center = rect(&scene).center().unwrap();
    assert!(scene.canvas.center_on(center, 0.18, None));
    scene.canvas.select_node(&scene.store, Some(id));
    step(&mut scene, vec![], false);
    step(
        &mut scene,
        vec![Event::Key {
            key: Key::F2,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
        true,
    );
    step(&mut scene, vec![], false);
    assert_eq!(scene.canvas.editing_node(), Some(id));
    assert!(scene.canvas.engine.viewport().zoom >= 1.);
    step(&mut scene, vec![Event::Text(" Gradient".into())], false);

    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    let outside = pos2(8., 8.);
    step(
        &mut scene,
        vec![Event::PointerMoved(outside), button(outside, true)],
        false,
    );
    step(&mut scene, vec![button(outside, false)], false);
    assert!(scene.rename.is_none());
    assert!(
        scene.store.graph().nodes[&id]
            .data
            .title
            .contains("Gradient")
    );

    let node_rect = rect(&scene);
    let at = scene
        .canvas
        .engine
        .viewport()
        .screen_point_for_canvas(CanvasPoint::new(
            node_rect.center().unwrap().x,
            node_rect.bottom() - 5.,
        ))
        .unwrap();
    let point = pos2(at.x, at.y);
    for _ in 0..2 {
        step(
            &mut scene,
            vec![Event::PointerMoved(point), button(point, true)],
            false,
        );
        step(&mut scene, vec![button(point, false)], false);
    }
    assert_eq!(scene.canvas.editing_node(), Some(id));
}

#[test]
fn ime_candidate_enter_does_not_commit_shader_rename() {
    let ctx = Context::default();
    let mut scene = ShaderScene::new();
    let step = |scene: &mut ShaderScene, events| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                events,
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1440., 900.))),
                ..Default::default()
            },
            |ui| scene.ui_canvas(&ctx, ui),
        );
        output.textures_delta.clear();
    };
    for _ in 0..4 {
        step(&mut scene, vec![]);
    }
    let id = scene.color_ramp_node;
    let title = scene.store.graph().nodes[&id].data.title.clone();
    scene.start_rename(id);
    step(&mut scene, vec![]);
    step(
        &mut scene,
        vec![egui::Event::Ime(egui::ImeEvent::Preedit {
            text: "go".into(),
            active_range_chars: None,
        })],
    );
    let enter = || egui::Event::Key {
        key: Key::Enter,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    step(
        &mut scene,
        vec![
            egui::Event::Ime(egui::ImeEvent::Commit("語".into())),
            enter(),
        ],
    );
    step(&mut scene, vec![]);
    assert_eq!(scene.canvas.editing_node(), Some(id));
    assert_eq!(scene.store.graph().nodes[&id].data.title, title);
    assert!(scene.rename.as_ref().unwrap().draft().contains("語"));
    step(&mut scene, vec![enter()]);
    assert!(scene.store.graph().nodes[&id].data.title.contains("語"));
}
