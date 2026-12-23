use super::commands::dissolve_shader_nodes;
use super::editing::{rename_shader_node, shader_search_hits};
use crate::model::{
    NodeTemplate, PortType, ShaderNodeKind, ShaderStore, build_initial_shader_graph,
    compatible_shader_ports, evaluate_pbr_preview_sphere, generate_wgsl,
    generate_wgsl_with_diagnostics,
};
use jellyflow::{
    ApplyOutcome, CanvasEffects, CanvasEngine, CanvasEvent, CanvasInput, CanvasPoint,
    CanvasProfile, CommitError, ConnectionEndpoint, EdgeAnchor, EdgeId, EdgeKind, EdgePathAnchor,
    InputContext, ModifiersState, NodeId, PointerButton, PointerSample, PortDirection, ViewSize,
    commit_splice_drop, resolve_splice_ports,
};

fn drag_onto_wire(store: &mut ShaderStore, node: NodeId, edge: EdgeId) -> CanvasEffects {
    let mut engine = CanvasEngine::new(CanvasProfile::shader_graph());
    let viewport_size = ViewSize::new(1760.0, 940.0);
    let mount = engine.begin_frame(store, viewport_size);
    engine.finish_frame(store, mount, []);
    let start = engine
        .view()
        .node_rect(store, node)
        .and_then(|rect| rect.center())
        .expect("the dragged node has a canvas rect");
    let target = engine
        .view()
        .edge_route(edge)
        .expect("the wire is routed")
        .path
        .sample(EdgePathAnchor::Center)
        .expect("the wire has a midpoint")
        .point;
    let viewport = engine.viewport();
    let pointer = |pos, timestamp_secs| {
        PointerSample::new(
            viewport.screen_point_for_canvas(pos).unwrap(),
            PointerButton::Left,
            ModifiersState::default(),
            viewport_size,
            timestamp_secs,
            1,
        )
    };
    let context = InputContext::default();
    engine.dispatch(
        store,
        CanvasInput::PointerDown(pointer(start, 1.0)),
        context,
    );
    engine.dispatch(
        store,
        CanvasInput::PointerMove(pointer(target, 1.1)),
        context,
    );
    engine.dispatch_with_drop_handler(
        store,
        CanvasInput::PointerUp(pointer(target, 1.2)),
        context,
        |store, _view, request| commit_splice_drop(store, request, compatible_shader_ports),
    )
}

#[test]
fn port_type_compatibility_rules_enforce_shader_casts_and_reject_invalid_pairs() {
    assert!(PortType::Float.can_connect_to(PortType::Float));
    assert!(PortType::Float.can_connect_to(PortType::Vec3));
    assert!(PortType::Float.can_connect_to(PortType::Vec4));
    assert!(PortType::Vec4.can_connect_to(PortType::Vec3));
    assert!(PortType::Vec3.can_connect_to(PortType::Vec4));
    assert!(PortType::Texture2D.can_connect_to(PortType::Texture2D));

    assert!(!PortType::Vec2.can_connect_to(PortType::Vec3));
    assert!(!PortType::Float.can_connect_to(PortType::Texture2D));
    assert!(!PortType::Texture2D.can_connect_to(PortType::Vec4));
}

#[test]
fn double_click_reroute_insertion_and_undo_redo_are_atomic() {
    let mut seed = build_initial_shader_graph();
    let edge_id = seed.cut_target_edges[0];
    let orig_nodes = seed.store.graph().nodes.len();
    let orig_edges = seed.store.graph().edges.len();

    let (node, ports) =
        NodeTemplate::Reroute(PortType::Float).build_node_and_ports(CanvasPoint::new(760.0, 120.0));
    let in_p = ports
        .iter()
        .find(|p| p.direction == PortDirection::In)
        .unwrap()
        .id;
    let out_p = ports
        .iter()
        .find(|p| p.direction == PortDirection::Out)
        .unwrap()
        .id;

    let (nid, e1, e2) = seed
        .store
        .insert_node_onto_edge(
            edge_id,
            node,
            ports,
            EdgeAnchor::Port(in_p),
            EdgeAnchor::Port(out_p),
        )
        .expect("insert reroute onto edge");
    assert_eq!(seed.store.graph().nodes.len(), orig_nodes + 1);
    assert_eq!(seed.store.graph().edges.len(), orig_edges + 1);
    assert!(seed.store.graph().edges.contains_key(&e1));
    assert!(seed.store.graph().edges.contains_key(&e2));
    assert!(!seed.store.graph().edges.contains_key(&edge_id));

    assert!(seed.store.undo());
    assert_eq!(seed.store.graph().nodes.len(), orig_nodes);
    assert_eq!(seed.store.graph().edges.len(), orig_edges);
    assert!(seed.store.graph().edges.contains_key(&edge_id));
    assert!(!seed.store.graph().nodes.contains_key(&nid));

    assert!(seed.store.redo());
    assert!(seed.store.graph().nodes.contains_key(&nid));
    assert!(seed.store.graph().edges.contains_key(&e1));
    assert!(seed.store.graph().edges.contains_key(&e2));
}

#[test]
fn drop_on_edge_splice_prefers_free_slot_and_rejects_already_occupied_inputs() {
    let mut seed = build_initial_shader_graph();
    let edge_id = seed.cut_target_edges[0]; // Simplex Noise (Float) -> Color Ramp (Float)
    let original_pos = CanvasPoint::new(670.0, 615.0);
    let (node, ports) = NodeTemplate::Multiply.build_node_and_ports(original_pos);
    let mul_in_a = ports.iter().find(|p| p.key == "a").unwrap().id;
    let mul_in_b = ports.iter().find(|p| p.key == "b").unwrap().id;
    let mul_id = seed
        .store
        .add_node_with_ports(node, ports)
        .expect("add multiply node");

    // Fresh Multiply selects slot 0 (`a`) deterministically.
    let resolve = |store: &ShaderStore| {
        resolve_splice_ports(store, edge_id, mul_id, |out, input| {
            compatible_shader_ports(store, out, input)
        })
    };
    let (in_p, _) =
        resolve(&seed.store).expect("multiply node must be splice-compatible with Float wire");
    assert_eq!(in_p, mul_in_a, "must select free slot 0 first");

    // If slot 0 (`a`) is already wired, splice skips to free slot 1 (`b`) non-destructively!
    let noise_src = seed.store.graph().ports[&seed.noise_out_port].node;
    let (wire_a, _) = seed
        .store
        .connect(
            ConnectionEndpoint::port(noise_src, seed.noise_out_port),
            ConnectionEndpoint::port(mul_id, mul_in_a),
            EdgeKind::Flow,
        )
        .expect("wire slot a");
    let (in_p2, _) = resolve(&seed.store).expect("must fall back to free slot b");
    assert_eq!(
        in_p2, mul_in_b,
        "must skip occupied slot a and use free slot b"
    );

    // Once BOTH compatible single inputs are occupied, splice returns None (non-destructive).
    let (wire_b, _) = seed
        .store
        .connect(
            ConnectionEndpoint::port(noise_src, seed.noise_out_port),
            ConnectionEndpoint::port(mul_id, mul_in_b),
            EdgeKind::Flow,
        )
        .expect("wire slot b");
    assert!(
        resolve(&seed.store).is_none(),
        "must refuse destructive splice when all compatible single inputs are wired"
    );

    let before = seed.store.revisions();
    let rejected = drag_onto_wire(&mut seed.store, mul_id, edge_id);
    assert!(matches!(
        rejected.last_apply_outcome(),
        Some(ApplyOutcome::Rejected(CommitError::NoSplicePorts))
    ));
    assert!(
        rejected
            .events
            .iter()
            .all(|event| !matches!(event, CanvasEvent::DropCommitted { .. }))
    );
    assert_eq!(seed.store.revisions(), before);
    assert_eq!(seed.store.graph().nodes[&mul_id].pos, original_pos);
    for edge in [edge_id, wire_a, wire_b] {
        assert!(seed.store.graph().edges.contains_key(&edge));
    }

    // Free just slot B and complete the same gesture in one undo step.
    assert!(seed.store.undo());
    assert!(!seed.store.graph().edges.contains_key(&wire_b));
    let applied = drag_onto_wire(&mut seed.store, mul_id, edge_id);
    let Some(ApplyOutcome::Applied(receipt)) = applied.last_apply_outcome() else {
        panic!("splice must apply: {applied:?}");
    };
    assert!(applied.events.iter().any(|event| matches!(event,
        CanvasEvent::DropCommitted { preview, .. } if preview.target_edge == Some(edge_id)
    )));
    assert_eq!(receipt.summary.removed_edges, [edge_id]);
    assert_eq!(receipt.summary.added_edges.len(), 2);
    let graph = seed.store.graph();
    assert!(graph.edges.contains_key(&wire_a));
    assert!(
        receipt
            .summary
            .added_edges
            .iter()
            .any(|id| graph.edges[id].target_anchor == EdgeAnchor::Port(mul_in_b))
    );
    assert_ne!(graph.nodes[&mul_id].pos, original_pos);

    let wgsl = generate_wgsl(graph);
    assert!(wgsl.contains("mul"), "WGSL must emit spliced Multiply node");
    assert!(wgsl.contains("irid_ramp("));
    assert!(
        wgsl.contains(".rgb"),
        "WGSL must emit Vec4->Vec3 implicit cast"
    );

    assert!(seed.store.undo());
    let graph = seed.store.graph();
    assert_eq!(graph.nodes[&mul_id].pos, original_pos);
    assert!(graph.edges.contains_key(&edge_id));
    assert!(graph.edges.contains_key(&wire_a));
    assert!(
        receipt
            .summary
            .added_edges
            .iter()
            .all(|id| !graph.edges.contains_key(id))
    );
}

#[test]
fn search_matches_titles_subtitles_and_socket_labels() {
    let seed = build_initial_shader_graph();
    let graph = seed.store.graph();
    let master = graph
        .nodes
        .values()
        .find(|node| node.data.kind == ShaderNodeKind::PbrMaster)
        .unwrap();
    assert_eq!(
        shader_search_hits(&seed.store, "  cOLOr rAMp  "),
        vec![seed.color_ramp_node]
    );
    assert_eq!(
        shader_search_hits(&seed.store, "fragment output"),
        vec![master.id]
    );
    assert_eq!(
        shader_search_hits(&seed.store, "BASE COLOR"),
        vec![master.id]
    );
    assert!(shader_search_hits(&seed.store, " ").is_empty());
    assert!(shader_search_hits(&seed.store, "not present").is_empty());
}

#[test]
fn rename_commit_trims_draft_and_records_only_actual_changes() {
    let mut seed = build_initial_shader_graph();
    let node = seed.color_ramp_node;
    let original = seed.store.graph().nodes[&node].data.title.clone();
    assert!(!rename_shader_node(&mut seed.store, node, "   ").unwrap());
    assert!(!rename_shader_node(&mut seed.store, node, &original).unwrap());
    assert!(!seed.store.can_undo());

    assert!(rename_shader_node(&mut seed.store, node, "  New Ramp  ").unwrap());
    assert_eq!(seed.store.graph().nodes[&node].data.title, "New Ramp");
    assert!(seed.store.undo());
    assert_eq!(seed.store.graph().nodes[&node].data.title, original);
    assert!(!seed.store.can_undo());
}

#[test]
fn multi_node_mute_lock_and_dissolve_each_use_one_undo_step() {
    let mut seed = build_initial_shader_graph();
    let edge = seed.cut_target_edges[0];
    let (node, ports) =
        NodeTemplate::Reroute(PortType::Float).build_node_and_ports(CanvasPoint::new(760.0, 120.0));
    let in_anchor = EdgeAnchor::Port(
        ports
            .iter()
            .find(|p| p.direction == PortDirection::In)
            .unwrap()
            .id,
    );
    let out_anchor = EdgeAnchor::Port(
        ports
            .iter()
            .find(|p| p.direction == PortDirection::Out)
            .unwrap()
            .id,
    );
    let (knot, upstream, downstream) = seed
        .store
        .insert_node_onto_edge(edge, node, ports, in_anchor, out_anchor)
        .unwrap();
    let nodes = [seed.color_ramp_node, knot];
    seed.store.set_nodes_muted([knot], true).unwrap();
    seed.store
        .set_nodes_locked([seed.color_ramp_node], true)
        .unwrap();
    seed.store.clear_history();
    let wired = seed.store.graph().edges.clone();
    let ports = seed.store.graph().ports.clone();

    let capabilities = nodes.map(|id| {
        let node = &seed.store.graph().nodes[&id];
        (node.draggable, node.resizable)
    });
    assert!(seed.store.set_nodes_muted(nodes, true).unwrap());
    assert!(seed.store.set_nodes_locked(nodes, true).unwrap());
    for (id, original) in nodes.into_iter().zip(capabilities) {
        let node = &seed.store.graph().nodes[&id];
        assert!(node.muted && node.locked);
        assert_eq!((node.draggable, node.resizable), original);
    }
    assert!(seed.store.undo());
    assert!(seed.store.graph().nodes[&seed.color_ramp_node].locked);
    assert!(!seed.store.graph().nodes[&knot].locked);
    assert!(nodes.iter().all(|id| seed.store.graph().nodes[id].muted));
    assert!(seed.store.undo());
    assert!(!seed.store.graph().nodes[&seed.color_ramp_node].muted);
    assert!(seed.store.graph().nodes[&knot].muted);
    assert!(!seed.store.can_undo());

    dissolve_shader_nodes(&mut seed.store, &[knot]).unwrap();
    assert!(!seed.store.graph().nodes.contains_key(&knot));
    assert!(!seed.store.graph().edges.contains_key(&upstream));
    assert!(!seed.store.graph().edges.contains_key(&downstream));
    assert!(seed.store.graph().edges.values().any(|edge| {
        edge.source_anchor == wired[&upstream].source_anchor
            && edge.target_anchor == wired[&downstream].target_anchor
    }));
    assert!(seed.store.undo());
    assert_eq!(seed.store.graph().edges, wired);
    assert_eq!(seed.store.graph().ports, ports);
    assert!(seed.store.graph().nodes[&knot].muted);
    assert!(!seed.store.can_undo());
    assert!(seed.store.redo());
    assert!(!seed.store.graph().nodes.contains_key(&knot));
}

#[test]
fn wgsl_avoids_reserved_in_handles_texture_reroute_and_reports_cycles() {
    let mut seed = build_initial_shader_graph();
    let codegen = generate_wgsl_with_diagnostics(seed.store.graph());
    assert!(
        !codegen.has_cycle,
        "initial shader graph must be a valid DAG"
    );
    assert!(
        codegen.source.contains("fn fs_main(input: VertexOut)"),
        "WGSL must avoid reserved keyword `in`"
    );
    assert!(
        !codegen.source.contains("(in: VertexOut)") && !codegen.source.contains("in.uv"),
        "WGSL must never emit reserved identifier `in`"
    );
    assert!(
        codegen.source.contains("clamp(") && codegen.source.contains("-("),
        "WGSL must match CPU preview UVScroll Y-offset and PBR roughness blend"
    );

    // Insert a disconnected Vec2 Reroute and a Texture2D Reroute onto the Plasma Map wire:
    // neither may emit invalid WGSL `let ...: vec2<f32> = 0.0` or `let ...: texture_2d<f32>`.
    let (vec2_rr, vec2_ports) =
        NodeTemplate::Reroute(PortType::Vec2).build_node_and_ports(CanvasPoint::new(100.0, 500.0));
    seed.store
        .add_node_with_ports(vec2_rr, vec2_ports)
        .expect("add disconnected vec2 reroute");

    let tex_edge = seed
        .store
        .graph()
        .edges
        .values()
        .find(|e| {
            matches!(e.source_anchor, EdgeAnchor::Port(pid)
                if seed.store.graph().ports.get(&pid).is_some_and(|p| p.data.ty == PortType::Texture2D))
        })
        .expect("texture edge exists")
        .id;
    let (tex_rr, tex_ports) = NodeTemplate::Reroute(PortType::Texture2D)
        .build_node_and_ports(CanvasPoint::new(300.0, 340.0));
    let tex_in = tex_ports
        .iter()
        .find(|p| p.direction == PortDirection::In)
        .unwrap()
        .id;
    let tex_out = tex_ports
        .iter()
        .find(|p| p.direction == PortDirection::Out)
        .unwrap()
        .id;
    seed.store
        .insert_node_onto_edge(
            tex_edge,
            tex_rr,
            tex_ports,
            EdgeAnchor::Port(tex_in),
            EdgeAnchor::Port(tex_out),
        )
        .expect("insert Texture2D reroute");

    let wgsl = generate_wgsl(seed.store.graph());
    assert!(
        wgsl.contains("vec2<f32> = vec2<f32>(0.0)"),
        "disconnected Vec2 reroute must use typed zero fallback: {wgsl}"
    );
    assert!(
        !wgsl.contains("let rr") || !wgsl.contains(": texture_2d<f32> ="),
        "Texture2D reroute must never emit illegal `let ...: texture_2d<f32>` binding: {wgsl}"
    );

    // Non-Flow Reference edge creating a back-link must NOT trip cycle detection;
    // a Flow cycle in a raw graph MUST set `has_cycle == true`.
    let mut cyc_graph = seed.store.graph().clone();
    let (n1, p1) = NodeTemplate::Invert.build_node_and_ports(CanvasPoint::new(50.0, 600.0));
    let (n2, p2) = NodeTemplate::Invert.build_node_and_ports(CanvasPoint::new(250.0, 600.0));
    let n1_id = cyc_graph.add_node(n1);
    let n2_id = cyc_graph.add_node(n2);
    for p in p1.into_iter().chain(p2) {
        cyc_graph.add_port(p);
    }
    let mut e_a = jellyflow::Edge::between_nodes(n1_id, n2_id);
    e_a.kind = EdgeKind::Flow;
    let mut e_b = jellyflow::Edge::between_nodes(n2_id, n1_id);
    e_b.kind = EdgeKind::Flow;
    cyc_graph.add_edge(e_a);
    cyc_graph.add_edge(e_b);
    let cyc_codegen = generate_wgsl_with_diagnostics(&cyc_graph);
    assert!(
        cyc_codegen.has_cycle,
        "Flow cycle must report has_cycle == true"
    );
    assert!(cyc_codegen.source.contains("WARNING: cycle detected"));
}

#[test]
fn pbr_preview_sphere_and_wgsl_reflect_live_graph_wiring() {
    let seed = build_initial_shader_graph();
    let sphere = evaluate_pbr_preview_sphere(seed.store.graph(), 16);
    assert_eq!(sphere.len(), 256);
    let lit_pixels = sphere.iter().filter(|p| p.is_some()).count();
    assert!(
        lit_pixels > 150,
        "sphere must cover circular center of swatch"
    );

    let wgsl = generate_wgsl(seed.store.graph());
    assert!(wgsl.contains("@fragment"));
    assert!(wgsl.contains("fbm("));
    assert!(wgsl.contains("pbr_brdf("));
    assert!(wgsl.contains("mix("));
}
