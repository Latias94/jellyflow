use super::wiring::ShaderWiring;
use super::*;
use jellyflow::{CanvasPoint, EdgeAnchor, NodeId, Port, PortDirection, PortId};

fn output_port(graph: &ShaderGraph, node: NodeId) -> PortId {
    graph
        .ports
        .values()
        .filter(|port| port.node == node && port.direction == PortDirection::Out)
        .min_by_key(|port| (port.data.slot, port.id))
        .unwrap()
        .id
}

fn first_wgsl_assignment<'a>(wgsl: &'a str, prefix: &str) -> (&'a str, &'a str) {
    let line = wgsl
        .lines()
        .find_map(|line| {
            line.trim_start()
                .strip_prefix("let ")
                .filter(|line| line.starts_with(prefix))
        })
        .unwrap();
    let (declaration, expr) = line.split_once(" = ").unwrap();
    let name = declaration
        .split_once(':')
        .map_or(declaration, |(name, _)| name);
    (name, expr.strip_suffix(';').unwrap())
}

#[test]
fn muted_color_ramp_matches_a_direct_float_to_color_connection_in_preview_and_wgsl() {
    let mut seed = build_initial_shader_graph();
    let ramp = seed.color_ramp_node;
    let original = evaluate_pbr_preview_sphere(seed.store.graph(), 16);
    let mut direct = seed.store.graph().clone();
    let noise = direct.ports[&seed.noise_out_port].node;
    let downstream: Vec<_> = direct
        .edges
        .values()
        .filter(|edge| edge.source == ramp)
        .cloned()
        .collect();
    direct.remove_node(ramp).unwrap();
    for mut edge in downstream {
        edge.source = noise;
        edge.source_anchor = EdgeAnchor::Port(seed.noise_out_port);
        direct.add_edge(edge);
    }
    let expected = evaluate_pbr_preview_sphere(&direct, 16);
    assert_ne!(original, expected);

    assert!(seed.store.set_nodes_muted([ramp], true).unwrap());
    let muted = seed.store.graph();
    assert_eq!(evaluate_pbr_preview_sphere(muted, 16), expected);
    let generated = generate_wgsl_with_diagnostics(muted);
    assert!(!generated.has_cycle);
    let wgsl = &generated.source;
    assert!(wgsl.contains("// bypassed Color Ramp"));
    assert!(!wgsl.contains("irid_ramp("));
    let (noise_name, _) = first_wgsl_assignment(wgsl, "n");
    let (ramp_name, expression) = first_wgsl_assignment(wgsl, "ramp");
    assert_eq!(expression, format!("vec3({noise_name})"));
    assert!(wgsl.contains(&format!("pbr_brdf({ramp_name},")));
    assert!(wgsl.contains(&format!("mix({ramp_name},")));
    assert!(seed.store.undo());
    assert_eq!(
        evaluate_pbr_preview_sphere(seed.store.graph(), 16),
        original
    );
}

#[test]
fn bypass_uses_the_first_compatible_wired_slot_for_each_output() {
    let mut seed = build_initial_shader_graph();
    let mix = seed
        .store
        .graph()
        .nodes
        .values()
        .find(|node| node.data.kind == ShaderNodeKind::MixRgb)
        .unwrap()
        .id;
    let mut graph = seed.store.graph().clone();
    let ramp_output = output_port(&graph, seed.color_ramp_node);
    let color_a = graph
        .edges
        .values()
        .find(|edge| edge.source == seed.color_ramp_node && edge.target == mix)
        .unwrap()
        .id;
    let alternate_output = graph.add_port(Port::with_data(
        mix,
        "scalar",
        PortDirection::Out,
        ShaderPort::new("Scalar", PortType::Float, 1),
    ));
    graph.nodes.get_mut(&mix).unwrap().muted = true;

    let wiring = ShaderWiring::new(&graph);
    assert_eq!(
        wiring.bypass[&output_port(&graph, mix)].source.id,
        ramp_output
    );
    assert_eq!(wiring.bypass[&alternate_output].target.key, "fac");

    graph.remove_edge(color_a).unwrap();
    let generated = generate_wgsl_with_diagnostics(&graph);
    let wgsl = &generated.source;
    let (sample, _) = first_wgsl_assignment(wgsl, "smp");
    let (mix_name, expr) = first_wgsl_assignment(wgsl, "mix");
    assert_eq!(expr, format!("{sample}.rgb"));
    let (_, scalar) = first_wgsl_assignment(wgsl, &format!("{mix_name}_1"));
    assert!(scalar.starts_with("rr"));

    seed.store.set_nodes_muted([mix], true).unwrap();
    let muted = evaluate_pbr_preview_sphere(seed.store.graph(), 16);
    assert_ne!(evaluate_pbr_preview_sphere(&graph, 16), muted);
}

#[test]
fn muted_texture_knot_forwards_the_upstream_binding_without_a_local_handle() {
    let mut seed = build_initial_shader_graph();
    let graph = seed.store.graph();
    let tex_edge = graph
        .edges
        .values()
        .find(|edge| graph.nodes[&edge.source].data.kind == ShaderNodeKind::TextureAsset)
        .unwrap()
        .id;
    let (node, ports) = NodeTemplate::Reroute(PortType::Texture2D)
        .build_node_and_ports(CanvasPoint::new(400.0, 300.0));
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
    let original_sphere = evaluate_pbr_preview_sphere(graph, 16);
    let original_wgsl = generate_wgsl(graph);
    let (knot, _, _) = seed
        .store
        .insert_node_onto_edge(tex_edge, node, ports, in_anchor, out_anchor)
        .unwrap();
    assert!(seed.store.set_nodes_muted([knot], true).unwrap());
    let graph = seed.store.graph();
    assert_eq!(evaluate_pbr_preview_sphere(graph, 16), original_sphere);
    let wgsl = generate_wgsl(graph);
    assert!(wgsl.contains("// bypassed Reroute"));
    assert!(!wgsl.contains(": texture_2d<f32> ="));
    let gain = |wgsl: &str| {
        wgsl.lines()
            .find(|line| line.contains("textureSample(t_plasma,"))
            .unwrap()
            .rsplit_once(" * ")
            .unwrap()
            .1
            .to_owned()
    };
    assert_eq!(gain(&wgsl), gain(&original_wgsl));
}
