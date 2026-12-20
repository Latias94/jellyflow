use super::types::{
    NodeTemplate, PortType, ShaderGraph, ShaderNode, ShaderNodeKind, ShaderPort, ShaderStore,
    validate_shader_connection,
};
use jellyflow::{
    CanvasPoint, Edge, EdgeId, EdgeKind, EdgeMarkerKind, EdgeRoute, GraphPolicy, GraphStore,
    HandlePosition, Node, NodeId, NodeSizing, Port, PortDirection, PortId,
};
use rustc_hash::FxHashMap;

/// Anchors into the initial demo graph used by CLI `--state` presets and unit tests.
pub struct InitialShaderSeed {
    pub store: ShaderStore,
    pub noise_out_port: PortId,
    pub color_ramp_node: NodeId,
    pub cut_target_edges: Vec<EdgeId>,
}

/// Builds the flagship pre-wired **Iridescent Hologram PBR** Shader Graph with
/// zero-crossing horizontal river lanes and deterministic port slots.
#[must_use]
pub fn build_initial_shader_graph() -> InitialShaderSeed {
    let mut graph = ShaderGraph::new();

    // Backdrop Comment Group frames (`z_index = -10`).
    let mut g_uv = Node::new(
        "comment_group",
        CanvasPoint::new(20.0, 20.0),
        ShaderNode {
            title: "UV & Procedural Noise".into(),
            subtitle: "Domain warp + fBm turbulence".into(),
            kind: ShaderNodeKind::CommentGroup,
            param_a: 0.0,
            param_a_label: "",
            param_a_range: (0.0, 1.0, 0.1),
            param_b: 0.0,
            param_b_label: "",
            param_b_range: (0.0, 1.0, 0.1),
        },
    )
    .with_sizing(NodeSizing::fixed(736.0, 440.0));
    g_uv.z_index = -10;
    g_uv.is_container = true;
    let group_uv = graph.add_node(g_uv);

    let mut g_surface = Node::new(
        "comment_group",
        CanvasPoint::new(820.0, 20.0),
        ShaderNode {
            title: "PBR Shading & Emission".into(),
            subtitle: "Iridescent ramp + Fresnel glow".into(),
            kind: ShaderNodeKind::CommentGroup,
            param_a: 0.0,
            param_a_label: "",
            param_a_range: (0.0, 1.0, 0.1),
            param_b: 0.0,
            param_b_label: "",
            param_b_range: (0.0, 1.0, 0.1),
        },
    )
    .with_sizing(NodeSizing::fixed(516.0, 440.0));
    g_surface.z_index = -10;
    g_surface.is_container = true;
    let group_surface = graph.add_node(g_surface);

    fn add_custom_node(
        graph: &mut ShaderGraph,
        node_type: &str,
        pos: CanvasPoint,
        width: f32,
        container: Option<NodeId>,
        data: ShaderNode,
        ports: &[(&'static str, &str, PortDirection, PortType)],
    ) -> (NodeId, FxHashMap<&'static str, PortId>) {
        let mut node = Node::new(node_type, pos, data).with_sizing(NodeSizing::fixed_width(width));
        node.container = container;
        let nid = graph.add_node(node);
        let mut pmap = FxHashMap::default();
        let mut in_slot = 0_u16;
        let mut out_slot = 0_u16;
        for &(key, label, dir, ty) in ports {
            let slot = match dir {
                PortDirection::In => {
                    let s = in_slot;
                    in_slot += 1;
                    s
                }
                PortDirection::Out => {
                    let s = out_slot;
                    out_slot += 1;
                    s
                }
            };
            let mut p = Port::with_data(nid, key, dir, ShaderPort::new(label, ty, slot));
            p.side = Some(match dir {
                PortDirection::In => HandlePosition::Left,
                PortDirection::Out => HandlePosition::Right,
            });
            let pid = graph.add_port(p);
            pmap.insert(key, pid);
        }
        (nid, pmap)
    }

    // Rank 0: Inputs inside group_uv (178px wide so subtitles have generous margin).
    let (uv_node, uv_ports) = add_custom_node(
        &mut graph,
        "uv_coords",
        CanvasPoint::new(46.0, 72.0),
        178.0,
        Some(group_uv),
        ShaderNode {
            title: "UV Coords".into(),
            subtitle: "Mesh TexCoord0".into(),
            kind: ShaderNodeKind::UvCoords,
            param_a: 0.0,
            param_a_label: "",
            param_a_range: (0.0, 1.0, 0.1),
            param_b: 0.0,
            param_b_label: "",
            param_b_range: (0.0, 1.0, 0.1),
        },
        &[("uv", "UV", PortDirection::Out, PortType::Vec2)],
    );

    let (time_node, time_ports) = add_custom_node(
        &mut graph,
        "time",
        CanvasPoint::new(46.0, 184.0),
        178.0,
        Some(group_uv),
        ShaderNode {
            title: "Time".into(),
            subtitle: "Elapsed Sec".into(),
            kind: ShaderNodeKind::Time,
            param_a: 1.4,
            param_a_label: "Speed",
            param_a_range: (0.0, 4.0, 0.2),
            param_b: 0.0,
            param_b_label: "",
            param_b_range: (0.0, 1.0, 0.1),
        },
        &[("sec", "Time", PortDirection::Out, PortType::Float)],
    );

    let (tex_node, tex_ports) = add_custom_node(
        &mut graph,
        "texture_asset",
        CanvasPoint::new(46.0, 326.0),
        178.0,
        Some(group_uv),
        ShaderNode {
            title: "Plasma Map".into(),
            subtitle: "Texture2D".into(),
            kind: ShaderNodeKind::TextureAsset,
            param_a: 1.0,
            param_a_label: "Contrast",
            param_a_range: (0.4, 2.2, 0.2),
            param_b: 0.0,
            param_b_label: "",
            param_b_range: (0.0, 1.0, 0.1),
        },
        &[("tex", "Texture", PortDirection::Out, PortType::Texture2D)],
    );

    // Rank 1: UV Scroll inside group_uv + Fresnel Rim cleanly below.
    let (uv_scroll_node, uv_scroll_ports) = {
        let (mut node, ports) =
            NodeTemplate::UvScroll.build_node_and_ports(CanvasPoint::new(284.0, 96.0));
        node.container = Some(group_uv);
        let nid = graph.add_node(node);
        let mut pmap = FxHashMap::default();
        for p in ports {
            let key: &'static str = match p.key.as_str() {
                "uv_in" => "uv_in",
                "time" => "time",
                _ => "uv_out",
            };
            pmap.insert(key, graph.add_port(p));
        }
        (nid, pmap)
    };

    let (fresnel_node, fresnel_ports) = {
        let (node, ports) =
            NodeTemplate::Fresnel.build_node_and_ports(CanvasPoint::new(284.0, 492.0));
        let nid = graph.add_node(node);
        let mut pmap = FxHashMap::default();
        for p in ports {
            let key: &'static str = if p.key == "pow" { "pow" } else { "rim" };
            pmap.insert(key, graph.add_port(p));
        }
        (nid, pmap)
    };

    // Rank 2: Simplex fBm (top lane) + Sample Tex2D (lower-mid lane) inside group_uv.
    let (noise_node, noise_ports) = {
        let (mut node, ports) =
            NodeTemplate::SimplexNoise.build_node_and_ports(CanvasPoint::new(538.0, 56.0));
        node.container = Some(group_uv);
        let nid = graph.add_node(node);
        let mut pmap = FxHashMap::default();
        for p in ports {
            let key: &'static str = if p.key == "uv" { "uv" } else { "fac" };
            pmap.insert(key, graph.add_port(p));
        }
        (nid, pmap)
    };

    let (sample_node, sample_ports) = {
        let (mut node, ports) =
            NodeTemplate::SampleTexture.build_node_and_ports(CanvasPoint::new(538.0, 296.0));
        node.container = Some(group_uv);
        let nid = graph.add_node(node);
        let mut pmap = FxHashMap::default();
        for p in ports {
            let key: &'static str = match p.key.as_str() {
                "tex" => "tex",
                "uv" => "uv",
                _ => "rgba",
            };
            pmap.insert(key, graph.add_port(p));
        }
        (nid, pmap)
    };

    // Two draggable Reroute Knot dots (`20x20`, centered) forming a clean lower Fresnel bus rail
    // completely underneath both Comment Groups with zero crossings and zero card piercing.
    let (reroute_node, reroute_ports) = {
        let (node, ports) = NodeTemplate::Reroute(PortType::Float)
            .build_node_and_ports(CanvasPoint::new(782.0, 496.0));
        let nid = graph.add_node(node);
        let mut pmap = FxHashMap::default();
        for p in ports {
            let key: &'static str = if p.key == "in" { "in" } else { "out" };
            pmap.insert(key, graph.add_port(p));
        }
        (nid, pmap)
    };

    let (reroute_metallic_node, reroute_metallic_ports) = {
        let (node, ports) = NodeTemplate::Reroute(PortType::Float)
            .build_node_and_ports(CanvasPoint::new(1356.0, 486.0));
        let nid = graph.add_node(node);
        let mut pmap = FxHashMap::default();
        for p in ports {
            let key: &'static str = if p.key == "in" { "in" } else { "out" };
            pmap.insert(key, graph.add_port(p));
        }
        (nid, pmap)
    };

    // Rank 3: Color Ramp (mid-top) & Mix Emission (mid-bottom) inside group_surface, leaving a
    // wide top corridor above `group_surface` for Simplex fBm -> PBR Master Roughness!
    let (color_ramp_node, ramp_ports) = {
        let (mut node, ports) =
            NodeTemplate::ColorRamp.build_node_and_ports(CanvasPoint::new(854.0, 186.0));
        node.container = Some(group_surface);
        let nid = graph.add_node(node);
        let mut pmap = FxHashMap::default();
        for p in ports {
            let key: &'static str = if p.key == "fac" { "fac" } else { "color" };
            pmap.insert(key, graph.add_port(p));
        }
        (nid, pmap)
    };

    let (mix_node, mix_ports) = {
        let (mut node, ports) =
            NodeTemplate::MixRgb.build_node_and_ports(CanvasPoint::new(1110.0, 276.0));
        node.container = Some(group_surface);
        let nid = graph.add_node(node);
        let mut pmap = FxHashMap::default();
        for p in ports {
            let key: &'static str = match p.key.as_str() {
                "a" => "a",
                "b" => "b",
                "fac" => "fac",
                _ => "out",
            };
            pmap.insert(key, graph.add_port(p));
        }
        (nid, pmap)
    };

    // Rank 4: PBR Master Output — input slots strictly match top-to-bottom incoming river order
    // (Roughness -> Base Color -> Emission -> Metallic) for ZERO wire crossings!
    let (pbr_master_node, master_ports) = add_custom_node(
        &mut graph,
        "pbr_master",
        CanvasPoint::new(1424.0, 88.0),
        214.0,
        None,
        ShaderNode {
            title: "PBR Master".into(),
            subtitle: "Fragment Output".into(),
            kind: ShaderNodeKind::PbrMaster,
            param_a: 0.32,
            param_a_label: "Base Rough",
            param_a_range: (0.05, 0.95, 0.08),
            param_b: 0.82,
            param_b_label: "Emission Gain",
            param_b_range: (0.0, 2.0, 0.15),
        },
        &[
            ("roughness", "Roughness", PortDirection::In, PortType::Float),
            ("albedo", "Base Color", PortDirection::In, PortType::Vec3),
            ("emission", "Emission", PortDirection::In, PortType::Vec3),
            ("metallic", "Metallic", PortDirection::In, PortType::Float),
        ],
    );

    // Connect typed shader wires using Jellyflow's smooth Shader Noodle spline preset.
    let mut connect = |src_n: NodeId, src_p: PortId, dst_n: NodeId, dst_p: PortId| -> EdgeId {
        let mut edge = Edge::between_ports(src_n, src_p, dst_n, dst_p);
        edge.kind = EdgeKind::Flow;
        edge.route = EdgeRoute::shader_noodle();
        edge.target_marker = EdgeMarkerKind::None;
        graph.add_edge(edge)
    };

    // UV & Time -> UV Scroll
    connect(
        uv_node,
        uv_ports["uv"],
        uv_scroll_node,
        uv_scroll_ports["uv_in"],
    );
    connect(
        time_node,
        time_ports["sec"],
        uv_scroll_node,
        uv_scroll_ports["time"],
    );

    // UV Scroll -> Simplex Noise & Sample Tex2D
    connect(
        uv_scroll_node,
        uv_scroll_ports["uv_out"],
        noise_node,
        noise_ports["uv"],
    );
    connect(
        uv_scroll_node,
        uv_scroll_ports["uv_out"],
        sample_node,
        sample_ports["uv"],
    );
    // Plasma Map (Texture2D Rose) -> Sample Tex2D
    connect(tex_node, tex_ports["tex"], sample_node, sample_ports["tex"]);

    // Simplex Noise (Float Emerald) -> PBR Master Roughness (top lane) & Color Ramp (mid-top)
    let e_noise_rough = connect(
        noise_node,
        noise_ports["fac"],
        pbr_master_node,
        master_ports["roughness"],
    );
    let e_noise_ramp = connect(
        noise_node,
        noise_ports["fac"],
        color_ramp_node,
        ramp_ports["fac"],
    );

    // Color Ramp (Vec3 Violet) -> PBR Master Base Color & Mix Emission Color A
    connect(
        color_ramp_node,
        ramp_ports["color"],
        pbr_master_node,
        master_ports["albedo"],
    );
    connect(
        color_ramp_node,
        ramp_ports["color"],
        mix_node,
        mix_ports["a"],
    );

    // Sample Tex2D (Vec4 Amber) -> Mix B (Vec3 Violet): TWO-TONE AMBER->VIOLET CAST GRADIENT!
    let e_cast_vec4_vec3 = connect(sample_node, sample_ports["rgba"], mix_node, mix_ports["b"]);

    // Fresnel Rim (Float Emerald) -> Reroute 1 -> Mix Factor & Reroute 2 -> PBR Master Metallic
    connect(
        fresnel_node,
        fresnel_ports["rim"],
        reroute_node,
        reroute_ports["in"],
    );
    connect(
        reroute_node,
        reroute_ports["out"],
        mix_node,
        mix_ports["fac"],
    );
    connect(
        reroute_node,
        reroute_ports["out"],
        reroute_metallic_node,
        reroute_metallic_ports["in"],
    );
    connect(
        reroute_metallic_node,
        reroute_metallic_ports["out"],
        pbr_master_node,
        master_ports["metallic"],
    );

    // Mix Emission (Vec3 Violet) -> PBR Master Emission (Vec3 Violet)
    connect(
        mix_node,
        mix_ports["out"],
        pbr_master_node,
        master_ports["emission"],
    );

    let store = GraphStore::new(graph)
        .with_policy(GraphPolicy::dag())
        .with_edge_defaults(EdgeRoute::shader_noodle(), EdgeMarkerKind::None)
        .with_connection_validator(validate_shader_connection);

    let _ = e_noise_rough;
    InitialShaderSeed {
        store,
        noise_out_port: noise_ports["fac"],
        color_ramp_node,
        cut_target_edges: vec![e_noise_ramp, e_cast_vec4_vec3],
    }
}
