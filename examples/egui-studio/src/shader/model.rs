use super::*;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortType {
    Float,
    Vec2,
    Vec3,
    Vec4,
    Texture2D,
}

impl PortType {
    pub fn color(self) -> Color32 {
        match self {
            Self::Float => Color32::from_rgb(76, 222, 134),
            Self::Vec2 => Color32::from_rgb(66, 198, 248),
            Self::Vec3 => Color32::from_rgb(176, 122, 255),
            Self::Vec4 => Color32::from_rgb(248, 196, 72),
            Self::Texture2D => Color32::from_rgb(246, 102, 148),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Float => "f32",
            Self::Vec2 => "vec2",
            Self::Vec3 => "vec3",
            Self::Vec4 => "vec4",
            Self::Texture2D => "tex2d",
        }
    }

    pub fn can_connect(src: Self, dst: Self) -> bool {
        if src == dst {
            return true;
        }
        matches!(
            (src, dst),
            (Self::Float, Self::Vec2 | Self::Vec3 | Self::Vec4)
                | (Self::Vec4, Self::Vec3)
                | (Self::Vec3, Self::Vec4)
        )
    }
}

#[derive(Debug, Clone)]
pub struct ShaderPort {
    pub label: String,
    pub ty: PortType,
    pub slot: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShaderKind {
    CommentGroup,
    UvCoords,
    Time,
    TextureAsset,
    UvTransform,
    SimplexNoise,
    SampleTex2D,
    FresnelRim,
    ColorRamp,
    MixEmission,
    Multiply,
    Invert,
    Reroute(PortType),
    PbrMaster,
}

#[derive(Debug, Clone)]
pub struct ShaderNode {
    pub title: String,
    pub subtitle: String,
    pub kind: ShaderKind,
    pub param_a: f32,
    pub param_b: f32,
}

impl ShaderNode {
    pub fn header_color(&self) -> Color32 {
        match self.kind {
            ShaderKind::CommentGroup => Color32::from_rgb(44, 56, 76),
            ShaderKind::UvCoords | ShaderKind::Time => Color32::from_rgb(36, 78, 108),
            ShaderKind::TextureAsset | ShaderKind::SampleTex2D => Color32::from_rgb(112, 46, 74),
            ShaderKind::UvTransform | ShaderKind::Multiply | ShaderKind::Invert => {
                Color32::from_rgb(34, 96, 74)
            }
            ShaderKind::SimplexNoise | ShaderKind::FresnelRim => Color32::from_rgb(46, 72, 118),
            ShaderKind::ColorRamp | ShaderKind::MixEmission => Color32::from_rgb(88, 52, 126),
            ShaderKind::Reroute(ty) => ty.color(),
            ShaderKind::PbrMaster => Color32::from_rgb(132, 44, 58),
        }
    }

    pub fn accent(&self) -> Color32 {
        match self.kind {
            ShaderKind::UvCoords | ShaderKind::Time => PortType::Vec2.color(),
            ShaderKind::TextureAsset | ShaderKind::SampleTex2D => PortType::Texture2D.color(),
            ShaderKind::UvTransform | ShaderKind::Multiply | ShaderKind::Invert => {
                PortType::Float.color()
            }
            ShaderKind::SimplexNoise | ShaderKind::FresnelRim => Color32::from_rgb(100, 174, 255),
            ShaderKind::ColorRamp | ShaderKind::MixEmission => PortType::Vec3.color(),
            ShaderKind::Reroute(ty) => ty.color(),
            ShaderKind::PbrMaster => Color32::from_rgb(248, 102, 124),
            ShaderKind::CommentGroup => Color32::from_rgb(104, 134, 176),
        }
    }
}

pub type ShaderGraph = Graph<ShaderNode, (), ShaderPort>;
pub type ShaderStore = GraphStore<ShaderNode, (), ShaderPort>;

pub(super) fn build_seed_shader_store() -> (ShaderStore, NodeId) {
    let mut g: ShaderGraph = Graph::new();

    let mut cg1 = Node::new(
        "group",
        CanvasPoint::new(40.0, 40.0),
        ShaderNode {
            title: "UV & Procedural Noise".to_owned(),
            subtitle: "Domain warp + fBm".to_owned(),
            kind: ShaderKind::CommentGroup,
            param_a: 0.0,
            param_b: 0.0,
        },
    )
    .with_fixed_size(CanvasSize::new(660.0, 340.0))
    .with_z_index(-1);
    cg1.is_container = true;
    let g1 = g.add_node(cg1.with_id(NodeId::from_u64(1)));

    let mut cg2 = Node::new(
        "group",
        CanvasPoint::new(760.0, 120.0),
        ShaderNode {
            title: "PBR Shading & Emission".to_owned(),
            subtitle: "Iridescent ramp + Fresnel".to_owned(),
            kind: ShaderKind::CommentGroup,
            param_a: 0.0,
            param_b: 0.0,
        },
    )
    .with_fixed_size(CanvasSize::new(440.0, 260.0))
    .with_z_index(-1);
    cg2.is_container = true;
    let g2 = g.add_node(cg2.with_id(NodeId::from_u64(2)));

    let mut add_node = |x: f32,
                        y: f32,
                        w: f32,
                        _h: f32,
                        title: &str,
                        sub: &str,
                        kind: ShaderKind,
                        pa: f32,
                        pb: f32,
                        container: Option<NodeId>|
     -> NodeId {
        let mut n = Node::new(
            "shader",
            CanvasPoint::new(x, y),
            ShaderNode {
                title: title.to_owned(),
                subtitle: sub.to_owned(),
                kind,
                param_a: pa,
                param_b: pb,
            },
        )
        .with_sizing(NodeSizing::fixed_width(w));
        n.container = container;
        g.add_node(n.with_id(NodeId::from_u64(g.nodes.len() as u64 + 1)))
    };

    let uv = add_node(
        70.0,
        90.0,
        152.0,
        64.0,
        "UV Coords",
        "Mesh UV",
        ShaderKind::UvCoords,
        0.0,
        0.0,
        Some(g1),
    );
    let time = add_node(
        70.0,
        185.0,
        152.0,
        64.0,
        "Time",
        "Seconds",
        ShaderKind::Time,
        1.4,
        0.0,
        Some(g1),
    );
    let tex = add_node(
        70.0,
        280.0,
        152.0,
        64.0,
        "Plasma Map",
        "Texture2D",
        ShaderKind::TextureAsset,
        1.0,
        0.0,
        Some(g1),
    );
    let uv_x = add_node(
        265.0,
        120.0,
        166.0,
        88.0,
        "UV Scale & Scroll",
        "Transform",
        ShaderKind::UvTransform,
        3.6,
        0.35,
        Some(g1),
    );
    let fbm = add_node(
        480.0,
        90.0,
        166.0,
        72.0,
        "Simplex fBm",
        "Procedural",
        ShaderKind::SimplexNoise,
        4.0,
        0.55,
        Some(g1),
    );
    let sample = add_node(
        480.0,
        225.0,
        166.0,
        86.0,
        "Sample Tex2D",
        "Sampler",
        ShaderKind::SampleTex2D,
        1.0,
        0.0,
        Some(g1),
    );
    let fresnel = add_node(
        265.0,
        415.0,
        162.0,
        68.0,
        "Fresnel Rim",
        "View Angle",
        ShaderKind::FresnelRim,
        2.8,
        0.0,
        None,
    );
    let ramp = add_node(
        790.0,
        170.0,
        174.0,
        96.0,
        "Color Ramp",
        "Iridescent",
        ShaderKind::ColorRamp,
        0.12,
        0.85,
        Some(g2),
    );
    let mix = add_node(
        1000.0,
        240.0,
        174.0,
        102.0,
        "Mix Emission",
        "Lerp Vec3",
        ShaderKind::MixEmission,
        0.65,
        0.0,
        Some(g2),
    );
    let master = add_node(
        1265.0,
        130.0,
        178.0,
        126.0,
        "PBR Master",
        "Output",
        ShaderKind::PbrMaster,
        0.32,
        0.82,
        None,
    );

    let mut add_port =
        |node: NodeId, dir: PortDirection, slot: u16, label: &str, ty: PortType| -> PortId {
            g.add_port(
                Port::with_data(
                    node,
                    label,
                    dir,
                    ShaderPort {
                        label: label.to_owned(),
                        ty,
                        slot,
                    },
                )
                .with_id(PortId::from_u64(g.ports.len() as u64 + 1)),
            )
        };

    let uv_out = add_port(uv, PortDirection::Out, 0, "UV", PortType::Vec2);
    let time_out = add_port(time, PortDirection::Out, 0, "Time", PortType::Float);
    let tex_out = add_port(tex, PortDirection::Out, 0, "Texture", PortType::Texture2D);

    let uvx_in_uv = add_port(uv_x, PortDirection::In, 0, "UV", PortType::Vec2);
    let uvx_in_t = add_port(uv_x, PortDirection::In, 1, "Time", PortType::Float);
    let uvx_out = add_port(uv_x, PortDirection::Out, 0, "UV", PortType::Vec2);

    let fbm_in = add_port(fbm, PortDirection::In, 0, "UV", PortType::Vec2);
    let fbm_out = add_port(fbm, PortDirection::Out, 0, "Noise", PortType::Float);

    let smp_in_uv = add_port(sample, PortDirection::In, 0, "UV", PortType::Vec2);
    let smp_in_tex = add_port(sample, PortDirection::In, 1, "Texture", PortType::Texture2D);
    let smp_out = add_port(sample, PortDirection::Out, 0, "RGBA", PortType::Vec4);

    let fr_out = add_port(fresnel, PortDirection::Out, 0, "Rim", PortType::Float);

    let ramp_in = add_port(ramp, PortDirection::In, 0, "Factor", PortType::Float);
    let ramp_out = add_port(ramp, PortDirection::Out, 0, "Color", PortType::Vec3);

    let mix_a = add_port(mix, PortDirection::In, 0, "Color A", PortType::Vec3);
    let mix_b = add_port(mix, PortDirection::In, 1, "Color B", PortType::Vec3);
    let mix_f = add_port(mix, PortDirection::In, 2, "Factor", PortType::Float);
    let mix_out = add_port(mix, PortDirection::Out, 0, "Result", PortType::Vec3);

    let m_rough = add_port(master, PortDirection::In, 0, "Roughness", PortType::Float);
    let m_base = add_port(master, PortDirection::In, 1, "Base Color", PortType::Vec3);
    let m_emiss = add_port(master, PortDirection::In, 2, "Emission", PortType::Vec3);
    let m_metal = add_port(master, PortDirection::In, 3, "Metallic", PortType::Float);

    for (sn, sp, tn, tp) in [
        (uv, uv_out, uv_x, uvx_in_uv),
        (time, time_out, uv_x, uvx_in_t),
        (uv_x, uvx_out, fbm, fbm_in),
        (uv_x, uvx_out, sample, smp_in_uv),
        (tex, tex_out, sample, smp_in_tex),
        (fbm, fbm_out, ramp, ramp_in),
        (fbm, fbm_out, master, m_rough),
        (ramp, ramp_out, mix, mix_a),
        (sample, smp_out, mix, mix_b),
        (fresnel, fr_out, mix, mix_f),
        (ramp, ramp_out, master, m_base),
        (mix, mix_out, master, m_emiss),
        (fresnel, fr_out, master, m_metal),
    ] {
        g.add_edge(
            Edge::between_ports(sn, sp, tn, tp)
                .with_id(jellyflow::EdgeId::from_u64(g.edges.len() as u64 + 1))
                .with_route(EdgeRoute::shader_noodle()),
        );
    }

    let store = GraphStore::new(g)
        .with_policy(GraphPolicy::dag())
        .with_edge_defaults(EdgeRoute::shader_noodle(), EdgeMarkerKind::None)
        .with_connection_validator(validate_shader_connection);
    (store, ramp)
}
