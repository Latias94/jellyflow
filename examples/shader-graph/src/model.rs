//! Shader Graph domain model, strict port typing, deterministic slot ordering,
//! non-crossing procedural PBR graph, real-time CPU material sphere evaluator,
//! and topological WGSL fragment shader generator with cycle diagnostics.

use std::collections::VecDeque;
use std::fmt::Write as _;

use gpui_kit::{Hsla, hsla};
use jellyflow::{
    CanvasPoint, Edge, EdgeAnchor, EdgeId, EdgeKind, EdgeMarkerKind, EdgeRoute, Graph, GraphPolicy,
    GraphStore, HandlePosition, Node, NodeId, NodeSizing, Port, PortDirection, PortId,
};
use rustc_hash::{FxHashMap, FxHashSet};

/// Data type carried by a Shader Graph socket.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PortType {
    Float,
    Vec2,
    Vec3,
    Vec4,
    Texture2D,
}

impl PortType {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Float => "f32",
            Self::Vec2 => "vec2",
            Self::Vec3 => "vec3",
            Self::Vec4 => "vec4",
            Self::Texture2D => "tex2d",
        }
    }

    #[must_use]
    pub const fn wgsl_type(self) -> &'static str {
        match self {
            Self::Float => "f32",
            Self::Vec2 => "vec2<f32>",
            Self::Vec3 => "vec3<f32>",
            Self::Vec4 => "vec4<f32>",
            Self::Texture2D => "texture_2d<f32>",
        }
    }

    #[must_use]
    pub const fn wgsl_zero(self) -> &'static str {
        match self {
            Self::Float => "0.0",
            Self::Vec2 => "vec2<f32>(0.0)",
            Self::Vec3 => "vec3<f32>(0.0)",
            Self::Vec4 => "vec4<f32>(0.0)",
            Self::Texture2D => "t_plasma",
        }
    }

    /// Vibrant Blender/Unreal-inspired socket & wire color per data type.
    #[must_use]
    pub fn color(self) -> Hsla {
        match self {
            Self::Float => hsla(0.43, 0.78, 0.56, 1.0),     // Emerald
            Self::Vec2 => hsla(0.53, 0.88, 0.56, 1.0),      // Cyan
            Self::Vec3 => hsla(0.73, 0.88, 0.72, 1.0),      // Violet
            Self::Vec4 => hsla(0.11, 0.94, 0.60, 1.0),      // Amber
            Self::Texture2D => hsla(0.96, 0.88, 0.66, 1.0), // Rose
        }
    }

    /// Strict Shader Graph type compatibility:
    /// - Exact matches always connect.
    /// - `Float` broadcasts implicitly into `Vec2`, `Vec3`, or `Vec4`.
    /// - `Vec4` narrows (`rgb`) into `Vec3`, and `Vec3` promotes (`vec4(v, 1.0)`) into `Vec4`.
    /// - `Texture2D` only connects to `Texture2D`.
    #[must_use]
    pub const fn can_connect_to(self, target: Self) -> bool {
        matches!(
            (self, target),
            (
                Self::Float,
                Self::Float | Self::Vec2 | Self::Vec3 | Self::Vec4
            ) | (Self::Vec2, Self::Vec2)
                | (Self::Vec3, Self::Vec3 | Self::Vec4)
                | (Self::Vec4, Self::Vec4 | Self::Vec3)
                | (Self::Texture2D, Self::Texture2D)
        )
    }
}

/// Visual category tinting node header bars.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeCategory {
    Input,
    Math,
    Procedural,
    Color,
    Output,
    Utility,
}

impl NodeCategory {
    #[must_use]
    pub fn header_tint(self) -> Hsla {
        match self {
            Self::Input => hsla(0.54, 0.58, 0.24, 1.0),
            Self::Math => hsla(0.44, 0.52, 0.23, 1.0),
            Self::Procedural => hsla(0.60, 0.52, 0.25, 1.0),
            Self::Color => hsla(0.74, 0.50, 0.27, 1.0),
            Self::Output => hsla(0.96, 0.56, 0.27, 1.0),
            Self::Utility => hsla(0.62, 0.16, 0.22, 1.0),
        }
    }

    #[must_use]
    pub fn badge_color(self) -> Hsla {
        match self {
            Self::Input => hsla(0.53, 0.86, 0.62, 1.0),
            Self::Math => hsla(0.43, 0.78, 0.58, 1.0),
            Self::Procedural => hsla(0.60, 0.84, 0.68, 1.0),
            Self::Color => hsla(0.74, 0.86, 0.74, 1.0),
            Self::Output => hsla(0.96, 0.88, 0.68, 1.0),
            Self::Utility => hsla(0.60, 0.20, 0.68, 1.0),
        }
    }
}

/// Typed socket payload attached to every `Port<ShaderPort>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShaderPort {
    pub label: String,
    pub ty: PortType,
    /// Deterministic vertical declaration slot index (0 = top).
    pub slot: u16,
}

impl ShaderPort {
    #[must_use]
    pub fn new(label: impl Into<String>, ty: PortType, slot: u16) -> Self {
        Self {
            label: label.into(),
            ty,
            slot,
        }
    }
}

/// Domain payload stored on each `Node<ShaderNode>`.
#[derive(Debug, Clone)]
pub struct ShaderNode {
    pub title: String,
    pub subtitle: String,
    pub kind: ShaderNodeKind,
    /// Primary editable scalar parameter (scale, speed, octaves, power, hue shift, gain...).
    pub param_a: f32,
    pub param_a_label: &'static str,
    pub param_a_range: (f32, f32, f32), // (min, max, step)
    /// Secondary editable scalar parameter (used when non-empty label).
    pub param_b: f32,
    pub param_b_label: &'static str,
    pub param_b_range: (f32, f32, f32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShaderNodeKind {
    UvCoords,
    Time,
    TextureAsset,
    UvScroll,
    SimplexNoise,
    SampleTexture,
    Fresnel,
    ColorRamp,
    MixRgb,
    Multiply,
    Invert,
    PbrMaster,
    Reroute(PortType),
    CommentGroup,
}

impl ShaderNode {
    #[must_use]
    pub fn category(&self) -> NodeCategory {
        match self.kind {
            ShaderNodeKind::UvCoords | ShaderNodeKind::Time | ShaderNodeKind::TextureAsset => {
                NodeCategory::Input
            }
            ShaderNodeKind::UvScroll | ShaderNodeKind::Multiply | ShaderNodeKind::Invert => {
                NodeCategory::Math
            }
            ShaderNodeKind::SimplexNoise
            | ShaderNodeKind::SampleTexture
            | ShaderNodeKind::Fresnel => NodeCategory::Procedural,
            ShaderNodeKind::ColorRamp | ShaderNodeKind::MixRgb => NodeCategory::Color,
            ShaderNodeKind::PbrMaster => NodeCategory::Output,
            ShaderNodeKind::Reroute(_) | ShaderNodeKind::CommentGroup => NodeCategory::Utility,
        }
    }

    #[must_use]
    pub fn is_comment_group(&self) -> bool {
        self.kind == ShaderNodeKind::CommentGroup
    }

    #[must_use]
    pub fn has_param_a(&self) -> bool {
        !self.param_a_label.is_empty()
    }

    #[must_use]
    pub fn has_param_b(&self) -> bool {
        !self.param_b_label.is_empty()
    }
}

pub type ShaderGraph = Graph<ShaderNode, (), ShaderPort>;
pub type ShaderStore = GraphStore<ShaderNode, (), ShaderPort>;

/// Blueprint template for spawning new shader nodes via toolbar or wire-drop quick search.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeTemplate {
    UvScroll,
    SimplexNoise,
    SampleTexture,
    Fresnel,
    ColorRamp,
    MixRgb,
    Multiply,
    Invert,
    Reroute(PortType),
}

impl NodeTemplate {
    pub const ALL: &'static [Self] = &[
        Self::Multiply,
        Self::Invert,
        Self::ColorRamp,
        Self::MixRgb,
        Self::SimplexNoise,
        Self::UvScroll,
        Self::SampleTexture,
        Self::Fresnel,
    ];

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::UvScroll => "UV Scale & Scroll",
            Self::SimplexNoise => "Simplex Noise (fBm)",
            Self::SampleTexture => "Sample Texture2D",
            Self::Fresnel => "Fresnel Rim",
            Self::ColorRamp => "Iridescent Color Ramp",
            Self::MixRgb => "Mix / Lerp (Vec3)",
            Self::Multiply => "Multiply (Scalar)",
            Self::Invert => "One Minus (Invert)",
            Self::Reroute(_) => "Reroute Knot",
        }
    }

    #[must_use]
    pub fn category(self) -> NodeCategory {
        match self {
            Self::UvScroll | Self::Multiply | Self::Invert => NodeCategory::Math,
            Self::SimplexNoise | Self::SampleTexture | Self::Fresnel => NodeCategory::Procedural,
            Self::ColorRamp | Self::MixRgb => NodeCategory::Color,
            Self::Reroute(_) => NodeCategory::Utility,
        }
    }

    /// Port templates `(key, label, direction, type)` ordered top-to-bottom for zero-crossing flow.
    #[must_use]
    pub fn ports(self) -> Vec<(&'static str, &'static str, PortDirection, PortType)> {
        match self {
            Self::UvScroll => vec![
                ("uv_in", "UV", PortDirection::In, PortType::Vec2),
                ("time", "Time", PortDirection::In, PortType::Float),
                ("uv_out", "UV", PortDirection::Out, PortType::Vec2),
            ],
            Self::SimplexNoise => vec![
                ("uv", "UV", PortDirection::In, PortType::Vec2),
                ("fac", "Noise", PortDirection::Out, PortType::Float),
            ],
            Self::SampleTexture => vec![
                // UV on top (arrives from UV Scroll above-left), Texture below (from Plasma Map).
                ("uv", "UV", PortDirection::In, PortType::Vec2),
                ("tex", "Texture", PortDirection::In, PortType::Texture2D),
                ("rgba", "RGBA", PortDirection::Out, PortType::Vec4),
            ],
            Self::Fresnel => vec![
                ("pow", "Power", PortDirection::In, PortType::Float),
                ("rim", "Rim", PortDirection::Out, PortType::Float),
            ],
            Self::ColorRamp => vec![
                ("fac", "Factor", PortDirection::In, PortType::Float),
                ("color", "Color", PortDirection::Out, PortType::Vec3),
            ],
            Self::MixRgb => vec![
                ("a", "Color A", PortDirection::In, PortType::Vec3),
                ("b", "Color B", PortDirection::In, PortType::Vec3),
                ("fac", "Factor", PortDirection::In, PortType::Float),
                ("out", "Result", PortDirection::Out, PortType::Vec3),
            ],
            Self::Multiply => vec![
                ("a", "Value", PortDirection::In, PortType::Float),
                ("b", "Factor", PortDirection::In, PortType::Float),
                ("out", "Product", PortDirection::Out, PortType::Float),
            ],
            Self::Invert => vec![
                ("in", "Value", PortDirection::In, PortType::Float),
                ("out", "1 - X", PortDirection::Out, PortType::Float),
            ],
            Self::Reroute(ty) => vec![
                ("in", "", PortDirection::In, ty),
                ("out", "", PortDirection::Out, ty),
            ],
        }
    }

    /// Returns whether this template has a port that can connect with a dragged wire from
    /// `(origin_dir, origin_ty)`.
    #[must_use]
    pub fn matches_wire(self, origin_dir: PortDirection, origin_ty: PortType) -> bool {
        self.find_matching_port_key(origin_dir, origin_ty).is_some()
    }

    #[must_use]
    pub fn find_matching_port_key(
        self,
        origin_dir: PortDirection,
        origin_ty: PortType,
    ) -> Option<&'static str> {
        self.ports()
            .into_iter()
            .find_map(|(key, _, dir, ty)| match origin_dir {
                PortDirection::Out if dir == PortDirection::In && origin_ty.can_connect_to(ty) => {
                    Some(key)
                }
                PortDirection::In if dir == PortDirection::Out && ty.can_connect_to(origin_ty) => {
                    Some(key)
                }
                _ => None,
            })
    }

    /// Builds a `(Node<ShaderNode>, Vec<Port<ShaderPort>>)` pair ready for atomic insertion.
    #[must_use]
    pub fn build_node_and_ports(
        self,
        pos: CanvasPoint,
    ) -> (Node<ShaderNode>, Vec<Port<ShaderPort>>) {
        let (node_type, data, sizing) = match self {
            Self::UvScroll => (
                "uv_scroll",
                ShaderNode {
                    title: "UV Scale & Scroll".into(),
                    subtitle: "Transform".into(),
                    kind: ShaderNodeKind::UvScroll,
                    param_a: 3.6,
                    param_a_label: "Scale",
                    param_a_range: (0.5, 10.0, 0.4),
                    param_b: 0.35,
                    param_b_label: "Scroll",
                    param_b_range: (0.0, 2.0, 0.1),
                },
                NodeSizing::fixed_width(190.0),
            ),
            Self::SimplexNoise => (
                "simplex_noise",
                ShaderNode {
                    title: "Simplex fBm".into(),
                    subtitle: "Procedural".into(),
                    kind: ShaderNodeKind::SimplexNoise,
                    param_a: 4.0,
                    param_a_label: "Octaves",
                    param_a_range: (1.0, 6.0, 1.0),
                    param_b: 0.55,
                    param_b_label: "Gain",
                    param_b_range: (0.2, 0.9, 0.05),
                },
                NodeSizing::fixed_width(192.0),
            ),
            Self::SampleTexture => (
                "sample_tex",
                ShaderNode {
                    title: "Sample Tex2D".into(),
                    subtitle: "Sampler".into(),
                    kind: ShaderNodeKind::SampleTexture,
                    param_a: 1.0,
                    param_a_label: "Exposure",
                    param_a_range: (0.2, 2.5, 0.2),
                    param_b: 0.0,
                    param_b_label: "",
                    param_b_range: (0.0, 1.0, 0.1),
                },
                NodeSizing::fixed_width(190.0),
            ),
            Self::Fresnel => (
                "fresnel",
                ShaderNode {
                    title: "Fresnel Rim".into(),
                    subtitle: "View Angle".into(),
                    kind: ShaderNodeKind::Fresnel,
                    param_a: 2.8,
                    param_a_label: "Power",
                    param_a_range: (0.8, 7.0, 0.4),
                    param_b: 0.0,
                    param_b_label: "",
                    param_b_range: (0.0, 1.0, 0.1),
                },
                NodeSizing::fixed_width(184.0),
            ),
            Self::ColorRamp => (
                "color_ramp",
                ShaderNode {
                    title: "Color Ramp".into(),
                    subtitle: "Iridescent".into(),
                    kind: ShaderNodeKind::ColorRamp,
                    param_a: 0.12,
                    param_a_label: "Hue Shift",
                    param_a_range: (0.0, 1.0, 0.06),
                    param_b: 0.85,
                    param_b_label: "Saturation",
                    param_b_range: (0.2, 1.0, 0.08),
                },
                NodeSizing::fixed_width(204.0),
            ),
            Self::MixRgb => (
                "mix_rgb",
                ShaderNode {
                    title: "Mix Emission".into(),
                    subtitle: "Lerp Vec3".into(),
                    kind: ShaderNodeKind::MixRgb,
                    param_a: 0.65,
                    param_a_label: "Default Fac",
                    param_a_range: (0.0, 1.0, 0.08),
                    param_b: 0.0,
                    param_b_label: "",
                    param_b_range: (0.0, 1.0, 0.1),
                },
                NodeSizing::fixed_width(198.0),
            ),
            Self::Multiply => (
                "multiply",
                ShaderNode {
                    title: "Multiply".into(),
                    subtitle: "Scalar Math".into(),
                    kind: ShaderNodeKind::Multiply,
                    param_a: 1.5,
                    param_a_label: "Factor",
                    param_a_range: (0.1, 4.0, 0.2),
                    param_b: 0.0,
                    param_b_label: "",
                    param_b_range: (0.0, 1.0, 0.1),
                },
                NodeSizing::fixed_width(176.0),
            ),
            Self::Invert => (
                "invert",
                ShaderNode {
                    title: "One Minus".into(),
                    subtitle: "1.0 - x".into(),
                    kind: ShaderNodeKind::Invert,
                    param_a: 0.0,
                    param_a_label: "",
                    param_a_range: (0.0, 1.0, 0.1),
                    param_b: 0.0,
                    param_b_label: "",
                    param_b_range: (0.0, 1.0, 0.1),
                },
                NodeSizing::fixed_width(168.0),
            ),
            Self::Reroute(ty) => (
                "reroute",
                ShaderNode {
                    title: "Reroute".into(),
                    subtitle: ty.label().into(),
                    kind: ShaderNodeKind::Reroute(ty),
                    param_a: 0.0,
                    param_a_label: "",
                    param_a_range: (0.0, 1.0, 0.1),
                    param_b: 0.0,
                    param_b_label: "",
                    param_b_range: (0.0, 1.0, 0.1),
                },
                NodeSizing::fixed(20.0, 20.0),
            ),
        };

        let mut node = Node::new(node_type, pos, data).with_sizing(sizing);
        if matches!(self, Self::Reroute(_)) {
            node.origin = (0.5, 0.5);
            node.resizable = Some(false);
        }
        let nid = node.id;
        let mut in_slot = 0_u16;
        let mut out_slot = 0_u16;
        let ports = self
            .ports()
            .into_iter()
            .map(|(key, label, dir, ty)| {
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
                let mut port = Port::with_data(nid, key, dir, ShaderPort::new(label, ty, slot));
                port.side = Some(match dir {
                    PortDirection::In => HandlePosition::Left,
                    PortDirection::Out => HandlePosition::Right,
                });
                port
            })
            .collect();
        (node, ports)
    }
}

/// Anchors into the initial demo graph used by CLI `--state` presets and unit tests.
pub struct InitialShaderSeed {
    pub store: ShaderStore,
    pub noise_out_port: PortId,
    pub color_ramp_node: NodeId,
    pub cut_target_edges: Vec<EdgeId>,
}

/// Validates shader socket connections using `PortType::can_connect_to`.
pub fn validate_shader_connection(
    graph: &ShaderGraph,
    source: jellyflow::ConnectionEndpoint,
    target: jellyflow::ConnectionEndpoint,
    _kind: EdgeKind,
) -> Result<(), String> {
    let (EdgeAnchor::Port(sp), EdgeAnchor::Port(tp)) = (source.anchor, target.anchor) else {
        return Err("Shader Graph edges must connect typed ports".into());
    };
    let Some(src_port) = graph.ports.get(&sp) else {
        return Err("Missing source port".into());
    };
    let Some(dst_port) = graph.ports.get(&tp) else {
        return Err("Missing target port".into());
    };
    if src_port.data.ty.can_connect_to(dst_port.data.ty) {
        Ok(())
    } else {
        Err(format!(
            "Incompatible types: {} -> {}",
            src_port.data.ty.label(),
            dst_port.data.ty.label()
        ))
    }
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

/// Evaluates the iridescent color ramp at factor `t` with hue shift & saturation.
#[must_use]
pub fn sample_color_ramp_rgb(t: f32, hue_shift: f32, saturation: f32) -> [f32; 3] {
    let t = t.clamp(0.0, 1.0);
    // Smooth cosine palette inspired by Inigo Quilez iridescent shader ramps.
    let phase = t * 1.15 + hue_shift;
    let r = (0.52 + 0.48 * (std::f32::consts::TAU * (phase + 0.00)).cos()).clamp(0.0, 1.0);
    let g = (0.48 + 0.48 * (std::f32::consts::TAU * (phase + 0.28)).cos()).clamp(0.0, 1.0);
    let b = (0.56 + 0.44 * (std::f32::consts::TAU * (phase + 0.58)).cos()).clamp(0.0, 1.0);
    let luma = 0.299 * r + 0.587 * g + 0.114 * b;
    let s = saturation.clamp(0.0, 1.0);
    [
        (luma + (r - luma) * s).clamp(0.0, 1.0),
        (luma + (g - luma) * s).clamp(0.0, 1.0),
        (luma + (b - luma) * s).clamp(0.0, 1.0),
    ]
}

/// Converts linear RGB `[0..1]` to GPUI `Hsla`.
#[must_use]
pub fn rgb_to_hsla(rgb: [f32; 3]) -> Hsla {
    let r = rgb[0].clamp(0.0, 1.0);
    let g = rgb[1].clamp(0.0, 1.0);
    let b = rgb[2].clamp(0.0, 1.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) * 0.5;
    let d = max - min;
    if d <= 1e-5 {
        return hsla(0.0, 0.0, l, 1.0);
    }
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let mut h = if (max - r).abs() <= 1e-6 {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if (max - g).abs() <= 1e-6 {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    h /= 6.0;
    hsla(h.rem_euclid(1.0), s.clamp(0.0, 1.0), l.clamp(0.0, 1.0), 1.0)
}

#[derive(Debug, Clone, Copy)]
enum EvalVal {
    Float(f32),
    Vec2([f32; 2]),
    Vec3([f32; 3]),
    Vec4([f32; 4]),
    Texture2D(f32),
}

impl EvalVal {
    fn zero(ty: PortType) -> Self {
        match ty {
            PortType::Float => Self::Float(0.0),
            PortType::Vec2 => Self::Vec2([0.0; 2]),
            PortType::Vec3 => Self::Vec3([0.0; 3]),
            PortType::Vec4 => Self::Vec4([0.0; 4]),
            PortType::Texture2D => Self::Texture2D(1.0),
        }
    }

    fn cast(self, target: PortType) -> Self {
        match (self, target) {
            (Self::Float(value), PortType::Vec2) => Self::Vec2([value; 2]),
            (Self::Float(value), PortType::Vec3) => Self::Vec3([value; 3]),
            (Self::Float(value), PortType::Vec4) => Self::Vec4([value; 4]),
            (Self::Vec4([red, green, blue, _]), PortType::Vec3) => Self::Vec3([red, green, blue]),
            (Self::Vec3([red, green, blue]), PortType::Vec4) => Self::Vec4([red, green, blue, 1.0]),
            _ => self,
        }
    }

    fn as_f32(self) -> f32 {
        match self {
            Self::Float(v) | Self::Texture2D(v) => v,
            Self::Vec2(v) => v[0],
            Self::Vec3(v) => 0.299 * v[0] + 0.587 * v[1] + 0.114 * v[2],
            Self::Vec4(v) => 0.299 * v[0] + 0.587 * v[1] + 0.114 * v[2],
        }
    }

    fn as_vec2(self) -> [f32; 2] {
        match self {
            Self::Float(v) | Self::Texture2D(v) => [v, v],
            Self::Vec2(v) => v,
            Self::Vec3(v) => [v[0], v[1]],
            Self::Vec4(v) => [v[0], v[1]],
        }
    }

    fn as_vec3(self) -> [f32; 3] {
        match self {
            Self::Float(v) | Self::Texture2D(v) => [v, v, v],
            Self::Vec2(v) => [v[0], v[1], 0.0],
            Self::Vec3(v) => v,
            Self::Vec4(v) => [v[0], v[1], v[2]],
        }
    }
}

#[derive(Clone, Copy)]
struct ShaderInput<'graph> {
    source: &'graph Port<ShaderPort>,
    target: &'graph Port<ShaderPort>,
}

impl ShaderInput<'_> {
    fn evaluate(self, values: &FxHashMap<PortId, EvalVal>) -> Option<EvalVal> {
        Some(values.get(&self.source.id)?.cast(self.target.data.ty))
    }

    fn wgsl(self, var_names: &FxHashMap<PortId, String>) -> Option<String> {
        Some(cast_wgsl(
            var_names.get(&self.source.id)?,
            self.source.data.ty,
            self.target.data.ty,
        ))
    }
}

#[derive(Default)]
struct ShaderWiring<'graph> {
    inputs: FxHashMap<NodeId, FxHashMap<&'graph str, ShaderInput<'graph>>>,
    outputs: FxHashMap<NodeId, Vec<&'graph Port<ShaderPort>>>,
    bypass: FxHashMap<PortId, ShaderInput<'graph>>,
}

impl<'graph> ShaderWiring<'graph> {
    fn new(graph: &'graph ShaderGraph) -> Self {
        let mut wiring = Self::default();
        for edge in graph
            .edges
            .values()
            .filter(|edge| edge.kind == EdgeKind::Flow)
        {
            if let (EdgeAnchor::Port(source_id), EdgeAnchor::Port(target_id)) =
                (edge.source_anchor, edge.target_anchor)
                && let (Some(source), Some(target)) =
                    (graph.ports.get(&source_id), graph.ports.get(&target_id))
                && source.node == edge.source
                && target.node == edge.target
                && source.direction == PortDirection::Out
                && target.direction == PortDirection::In
                && source.data.ty.can_connect_to(target.data.ty)
            {
                wiring
                    .inputs
                    .entry(target.node)
                    .or_default()
                    .entry(target.key.as_str())
                    .or_insert(ShaderInput { source, target });
            }
        }
        for port in graph
            .ports
            .values()
            .filter(|port| port.direction == PortDirection::Out)
        {
            wiring.outputs.entry(port.node).or_default().push(port);
        }
        for (&node_id, outputs) in &mut wiring.outputs {
            outputs.sort_by_key(|port| (port.data.slot, port.id));
            if graph.nodes.get(&node_id).is_some_and(|node| node.muted)
                && let Some(inputs) = wiring.inputs.get(&node_id)
            {
                for output in outputs {
                    if let Some(input) = inputs
                        .values()
                        .copied()
                        .filter(|input| input.target.data.ty.can_connect_to(output.data.ty))
                        .min_by_key(|input| (input.target.data.slot, input.target.id))
                    {
                        wiring.bypass.insert(output.id, input);
                    }
                }
            }
        }
        wiring
    }

    fn input(&self, node: NodeId, key: &str) -> Option<ShaderInput<'graph>> {
        self.inputs.get(&node)?.get(key).copied()
    }

    fn outputs(&self, node: NodeId) -> &[&'graph Port<ShaderPort>] {
        self.outputs.get(&node).map_or(&[], Vec::as_slice)
    }
}

fn hash2(x: f32, y: f32) -> f32 {
    let s = (x * 127.1 + y * 311.7).sin() * 43_758.547;
    s - s.floor()
}

fn value_noise(x: f32, y: f32) -> f32 {
    let ix = x.floor();
    let iy = y.floor();
    let fx = x - ix;
    let fy = y - iy;
    let ux = fx * fx * (3.0 - 2.0 * fx);
    let uy = fy * fy * (3.0 - 2.0 * fy);
    let a = hash2(ix, iy);
    let b = hash2(ix + 1.0, iy);
    let c = hash2(ix, iy + 1.0);
    let d = hash2(ix + 1.0, iy + 1.0);
    a + (b - a) * ux + (c - a) * uy + (a - b - c + d) * ux * uy
}

fn fbm(x: f32, y: f32, octaves: usize, gain: f32) -> f32 {
    let mut sum = 0.0_f32;
    let mut amp = 0.5_f32;
    let mut freq = 1.0_f32;
    let mut norm = 0.0_f32;
    for _ in 0..octaves.clamp(1, 6) {
        sum += amp * value_noise(x * freq, y * freq);
        norm += amp;
        freq *= 2.02;
        amp *= gain.clamp(0.2, 0.9);
    }
    if norm > 1e-5 { sum / norm } else { 0.5 }
}

/// Topologically sorts non-comment shader nodes along `EdgeKind::Flow` edges and reports whether
/// any cycle exists in the dataflow subgraph.
#[must_use]
pub fn topological_shader_order(graph: &ShaderGraph) -> (Vec<NodeId>, bool) {
    let mut nodes: Vec<NodeId> = graph
        .nodes
        .values()
        .filter(|n| !n.data.is_comment_group())
        .map(|n| n.id)
        .collect();
    nodes.sort_by(|a, b| {
        let na = &graph.nodes[a];
        let nb = &graph.nodes[b];
        na.pos
            .x
            .total_cmp(&nb.pos.x)
            .then_with(|| na.pos.y.total_cmp(&nb.pos.y))
            .then_with(|| a.cmp(b))
    });

    let node_set: FxHashSet<NodeId> = nodes.iter().copied().collect();
    let mut in_deg: FxHashMap<NodeId, usize> = nodes.iter().map(|&id| (id, 0)).collect();
    let mut adj: FxHashMap<NodeId, Vec<NodeId>> = FxHashMap::default();
    let mut has_self_loop = false;

    for edge in graph.edges.values() {
        if edge.kind != EdgeKind::Flow {
            continue;
        }
        if !node_set.contains(&edge.source) || !node_set.contains(&edge.target) {
            continue;
        }
        if edge.source == edge.target {
            has_self_loop = true;
            continue;
        }
        adj.entry(edge.source).or_default().push(edge.target);
        *in_deg.entry(edge.target).or_insert(0) += 1;
    }
    for nbrs in adj.values_mut() {
        nbrs.sort_by(|a, b| {
            let na = &graph.nodes[a];
            let nb = &graph.nodes[b];
            na.pos
                .x
                .total_cmp(&nb.pos.x)
                .then_with(|| na.pos.y.total_cmp(&nb.pos.y))
                .then_with(|| a.cmp(b))
        });
    }

    let mut queue: VecDeque<NodeId> = nodes
        .iter()
        .copied()
        .filter(|id| in_deg.get(id).copied().unwrap_or(0) == 0)
        .collect();
    let mut order = Vec::with_capacity(nodes.len());
    while let Some(u) = queue.pop_front() {
        order.push(u);
        if let Some(nbrs) = adj.get(&u) {
            for &v in nbrs {
                if let Some(d) = in_deg.get_mut(&v) {
                    *d = d.saturating_sub(1);
                    if *d == 0 {
                        queue.push_back(v);
                    }
                }
            }
        }
    }
    let has_cycle = has_self_loop || order.len() < nodes.len();
    for id in nodes {
        if !order.contains(&id) {
            order.push(id);
        }
    }
    (order, has_cycle)
}

/// Shared deterministic selection of the active `PbrMaster` node used by both CPU preview and WGSL.
fn active_pbr_master(graph: &ShaderGraph, order: &[NodeId]) -> Option<NodeId> {
    order.iter().copied().find(|id| {
        let node = &graph.nodes[id];
        node.data.kind == ShaderNodeKind::PbrMaster && !node.muted
    })
}

/// Evaluates the live PBR Shader Graph on a `grid_size x grid_size` lit sphere swatch.
#[must_use]
pub fn evaluate_pbr_preview_sphere(graph: &ShaderGraph, grid_size: usize) -> Vec<Option<Hsla>> {
    let (order, _has_cycle) = topological_shader_order(graph);
    let wiring = ShaderWiring::new(graph);

    let master_id = active_pbr_master(graph, &order);
    let mut pixels = Vec::with_capacity(grid_size * grid_size);
    let light_dir = normalize3([0.52, -0.58, 0.63]);
    let view_dir = [0.0_f32, 0.0, 1.0];

    for py in 0..grid_size {
        for px_idx in 0..grid_size {
            let nx = ((px_idx as f32 + 0.5) / grid_size as f32) * 2.0 - 1.0;
            let ny = ((py as f32 + 0.5) / grid_size as f32) * 2.0 - 1.0;
            let r2 = nx * nx + ny * ny;
            if r2 > 0.99 {
                pixels.push(None);
                continue;
            }
            let edge_alpha = ((0.99 - r2) / 0.08).clamp(0.0, 1.0);
            let nz = (1.0 - r2).max(0.0).sqrt();
            let normal = [nx, ny, nz];
            let u = 0.5 + nx.atan2(nz) / std::f32::consts::TAU;
            let v = 0.5 + ny.asin() / std::f32::consts::PI;
            let ndotv = dot3(normal, view_dir).clamp(0.0, 1.0);

            let mut values: FxHashMap<PortId, EvalVal> = FxHashMap::default();
            for &nid in &order {
                let node = &graph.nodes[&nid];
                let outputs = wiring.outputs(nid);
                if node.muted {
                    for output in outputs {
                        let ty = output.data.ty;
                        let value = wiring
                            .bypass
                            .get(&output.id)
                            .and_then(|input| input.evaluate(&values))
                            .map_or_else(|| EvalVal::zero(ty), |value| value.cast(ty));
                        values.insert(output.id, value);
                    }
                    continue;
                }
                let Some((output, remaining)) = outputs.split_first() else {
                    continue;
                };
                let read_in = |key: &str| {
                    wiring
                        .input(nid, key)
                        .and_then(|input| input.evaluate(&values))
                };
                let val = match node.data.kind {
                    ShaderNodeKind::UvCoords => EvalVal::Vec2([u, v]),
                    ShaderNodeKind::Time => EvalVal::Float(1.25 * node.data.param_a),
                    ShaderNodeKind::TextureAsset => EvalVal::Texture2D(node.data.param_a),
                    ShaderNodeKind::UvScroll => {
                        let uv = read_in("uv_in").map_or([u, v], EvalVal::as_vec2);
                        let t = read_in("time").map_or(0.0, EvalVal::as_f32);
                        let s = node.data.param_a;
                        let scroll = node.data.param_b * t;
                        EvalVal::Vec2([uv[0] * s + scroll, uv[1] * s - scroll * 0.6])
                    }
                    ShaderNodeKind::SimplexNoise => {
                        let uv = read_in("uv").map_or([u * 3.0, v * 3.0], EvalVal::as_vec2);
                        let n = fbm(
                            uv[0],
                            uv[1],
                            node.data.param_a.round() as usize,
                            node.data.param_b,
                        );
                        EvalVal::Float(n)
                    }
                    ShaderNodeKind::SampleTexture => {
                        let contrast = read_in("tex").map_or(1.0, EvalVal::as_f32);
                        let uv = read_in("uv").map_or([u * 4.0, v * 4.0], EvalVal::as_vec2);
                        let wave = 0.5 + 0.5 * ((uv[0] * 3.1).sin() * (uv[1] * 2.7).cos());
                        let bands = (wave * contrast * node.data.param_a).clamp(0.0, 1.0);
                        EvalVal::Vec4([
                            (0.95 * bands).clamp(0.0, 1.0),
                            (0.42 + 0.50 * (1.0 - bands)).clamp(0.0, 1.0),
                            (0.28 + 0.68 * bands).clamp(0.0, 1.0),
                            1.0,
                        ])
                    }
                    ShaderNodeKind::Fresnel => {
                        let power = read_in("pow").map_or(node.data.param_a, EvalVal::as_f32);
                        EvalVal::Float((1.0 - ndotv).powf(power.clamp(0.4, 8.0)))
                    }
                    ShaderNodeKind::ColorRamp => {
                        let fac = read_in("fac").map_or(0.5, EvalVal::as_f32);
                        EvalVal::Vec3(sample_color_ramp_rgb(
                            fac,
                            node.data.param_a,
                            node.data.param_b,
                        ))
                    }
                    ShaderNodeKind::MixRgb => {
                        let a = read_in("a").map_or([0.2, 0.4, 0.8], EvalVal::as_vec3);
                        let b = read_in("b").map_or([0.9, 0.5, 0.2], EvalVal::as_vec3);
                        let f = read_in("fac")
                            .map_or(node.data.param_a, EvalVal::as_f32)
                            .clamp(0.0, 1.0);
                        EvalVal::Vec3([
                            a[0] + (b[0] - a[0]) * f,
                            a[1] + (b[1] - a[1]) * f,
                            a[2] + (b[2] - a[2]) * f,
                        ])
                    }
                    ShaderNodeKind::Multiply => {
                        let a = read_in("a").map_or(0.5, EvalVal::as_f32);
                        let b = read_in("b").map_or(node.data.param_a, EvalVal::as_f32);
                        EvalVal::Float((a * b).clamp(0.0, 1.0))
                    }
                    ShaderNodeKind::Invert => {
                        let x = read_in("in").map_or(0.5, EvalVal::as_f32);
                        EvalVal::Float((1.0 - x).clamp(0.0, 1.0))
                    }
                    ShaderNodeKind::Reroute(ty) => read_in("in").unwrap_or(EvalVal::zero(ty)),
                    ShaderNodeKind::PbrMaster | ShaderNodeKind::CommentGroup => EvalVal::Float(0.0),
                };
                values.insert(output.id, val);
                for output in remaining {
                    values.insert(output.id, EvalVal::zero(output.data.ty));
                }
            }

            let (albedo, emission, roughness, metallic, emission_gain) =
                if let Some(mid) = master_id {
                    let m = &graph.nodes[&mid].data;
                    let read_m = |key: &str| {
                        wiring
                            .input(mid, key)
                            .and_then(|input| input.evaluate(&values))
                    };
                    let albedo = read_m("albedo").map_or([0.22, 0.25, 0.32], EvalVal::as_vec3);
                    let emission = read_m("emission").map_or([0.0, 0.0, 0.0], EvalVal::as_vec3);
                    let roughness = read_m("roughness").map_or(m.param_a, |v| {
                        (v.as_f32() * 0.65 + m.param_a * 0.35).clamp(0.06, 0.96)
                    });
                    let metallic = read_m("metallic")
                        .map_or(0.25, EvalVal::as_f32)
                        .clamp(0.0, 1.0);
                    (albedo, emission, roughness, metallic, m.param_b)
                } else {
                    ([0.3, 0.32, 0.36], [0.0, 0.0, 0.0], 0.5, 0.2, 0.0)
                };

            let ndotl = dot3(normal, light_dir).max(0.0);
            let half = normalize3([
                light_dir[0] + view_dir[0],
                light_dir[1] + view_dir[1],
                light_dir[2] + view_dir[2],
            ]);
            let ndoth = dot3(normal, half).max(0.0);
            let shininess = (1.0 - roughness).max(0.05).powf(2.0) * 64.0 + 4.0;
            let spec = ndoth.powf(shininess) * (0.25 + 0.75 * metallic);
            let rim = (1.0 - ndotv).powf(3.0) * 0.24;

            let shaded = [
                (albedo[0] * (0.20 + 0.85 * ndotl)
                    + spec * (0.45 + 0.55 * albedo[0])
                    + emission[0] * emission_gain * 0.62
                    + rim * 0.35)
                    .clamp(0.0, 1.0),
                (albedo[1] * (0.20 + 0.85 * ndotl)
                    + spec * (0.45 + 0.55 * albedo[1])
                    + emission[1] * emission_gain * 0.62
                    + rim * 0.45)
                    .clamp(0.0, 1.0),
                (albedo[2] * (0.20 + 0.85 * ndotl)
                    + spec * (0.45 + 0.55 * albedo[2])
                    + emission[2] * emission_gain * 0.62
                    + rim * 0.65)
                    .clamp(0.0, 1.0),
            ];
            // Soft circular silhouette antialiasing blended against the swatch backdrop.
            let bg = [0.044_f32, 0.052, 0.076];
            let blended = [
                bg[0] + (shaded[0] - bg[0]) * edge_alpha,
                bg[1] + (shaded[1] - bg[1]) * edge_alpha,
                bg[2] + (shaded[2] - bg[2]) * edge_alpha,
            ];
            pixels.push(Some(rgb_to_hsla(blended)));
        }
    }
    pixels
}

fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn normalize3(v: [f32; 3]) -> [f32; 3] {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if len > 1e-6 {
        [v[0] / len, v[1] / len, v[2] / len]
    } else {
        [0.0, 0.0, 1.0]
    }
}

/// Output of live topological WGSL generation plus DAG health diagnostic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WgslCodegen {
    pub source: String,
    pub has_cycle: bool,
}

fn cast_wgsl(value: &str, source: PortType, target: PortType) -> String {
    match (source, target) {
        (PortType::Float, PortType::Vec2) => format!("vec2({value})"),
        (PortType::Float, PortType::Vec3) => format!("vec3({value})"),
        (PortType::Float, PortType::Vec4) => format!("vec4({value})"),
        (PortType::Vec4, PortType::Vec3) => format!("{value}.rgb"),
        (PortType::Vec3, PortType::Vec4) => format!("vec4({value}, 1.0)"),
        _ => value.to_owned(),
    }
}

/// Generates live topological WGSL fragment shader code from the current graph wiring.
#[must_use]
pub fn generate_wgsl_with_diagnostics(graph: &ShaderGraph) -> WgslCodegen {
    let (order, has_cycle) = topological_shader_order(graph);
    let wiring = ShaderWiring::new(graph);

    // Compact, readable SSA variable names so WGSL stays cleanly within the inspector column.
    let mut var_names = FxHashMap::default();
    for (idx, &nid) in order.iter().enumerate() {
        let prefix = match graph.nodes[&nid].data.kind {
            ShaderNodeKind::UvCoords => "uv",
            ShaderNodeKind::Time => "t",
            ShaderNodeKind::TextureAsset => "tex",
            ShaderNodeKind::UvScroll => "uv_s",
            ShaderNodeKind::SimplexNoise => "n",
            ShaderNodeKind::SampleTexture => "smp",
            ShaderNodeKind::Fresnel => "fr",
            ShaderNodeKind::ColorRamp => "ramp",
            ShaderNodeKind::MixRgb => "mix",
            ShaderNodeKind::Multiply => "mul",
            ShaderNodeKind::Invert => "inv",
            ShaderNodeKind::Reroute(_) => "rr",
            ShaderNodeKind::PbrMaster | ShaderNodeKind::CommentGroup => "out",
        };
        for (output_idx, port) in wiring.outputs(nid).iter().enumerate() {
            let name = if output_idx == 0 {
                format!("{prefix}{idx}")
            } else {
                format!("{prefix}{idx}_{output_idx}")
            };
            var_names.insert(port.id, name);
        }
    }

    // Resolve Texture2D chains through any Reroute(Texture2D) knots to the bound texture binding
    // (WGSL forbids assigning `texture_2d<f32>` handles to local `let` variables).
    let resolve_texture_binding = |start: &Port<ShaderPort>| -> (&'static str, f32) {
        let mut current = start;
        let mut visited = FxHashSet::default();
        while visited.insert(current.id) {
            let Some(node) = graph.nodes.get(&current.node) else {
                break;
            };
            let input = if node.muted {
                wiring.bypass.get(&current.id).copied()
            } else {
                match node.data.kind {
                    ShaderNodeKind::TextureAsset => return ("t_plasma", node.data.param_a),
                    ShaderNodeKind::Reroute(PortType::Texture2D) => wiring.input(node.id, "in"),
                    _ => None,
                }
            };
            let Some(input) = input else { break };
            current = input.source;
        }
        ("t_plasma", 1.0)
    };

    let input_expression = |node: NodeId, key: &str| {
        wiring
            .input(node, key)
            .and_then(|input| input.wgsl(&var_names))
    };

    let mut out = String::new();
    if has_cycle {
        out.push_str("// WARNING: cycle detected in Flow graph; order is partial\n");
    }
    out.push_str("@fragment\nfn fs_main(input: VertexOut) -> @location(0) vec4<f32> {\n");

    let master_id = active_pbr_master(graph, &order);
    for &nid in &order {
        let node = &graph.nodes[&nid];
        let outputs = wiring.outputs(nid);
        if node.muted {
            let title = node.data.title.replace(
                [
                    '\n', '\r', '\u{000b}', '\u{000c}', '\u{0085}', '\u{2028}', '\u{2029}',
                ],
                " ",
            );
            let _ = writeln!(out, "  // bypassed {title}");
            for output in outputs
                .iter()
                .filter(|port| port.data.ty != PortType::Texture2D)
            {
                let ty = output.data.ty;
                let value = wiring.bypass.get(&output.id).and_then(|input| {
                    let expr = input.wgsl(&var_names)?;
                    Some(cast_wgsl(&expr, input.target.data.ty, ty))
                });
                let vname = &var_names[&output.id];
                let expr = value.as_deref().unwrap_or(ty.wgsl_zero());
                let _ = writeln!(out, "  let {vname}: {} = {expr};", ty.wgsl_type());
            }
            continue;
        }
        let Some((output, remaining)) = outputs.split_first() else {
            continue;
        };
        let vname = &var_names[&output.id];
        let read_wgsl = |key: &str, fallback: &str| -> String {
            input_expression(nid, key).unwrap_or_else(|| fallback.to_owned())
        };
        match node.data.kind {
            ShaderNodeKind::UvCoords => {
                out.push_str(&format!("  let {vname}: vec2<f32> = input.uv;\n"));
            }
            ShaderNodeKind::Time => {
                out.push_str(&format!(
                    "  let {vname}: f32 = u_time * {:.2};\n",
                    node.data.param_a
                ));
            }
            ShaderNodeKind::TextureAsset => {
                out.push_str(&format!(
                    "  // tex binding t_plasma (contrast {:.2})\n",
                    node.data.param_a
                ));
            }
            ShaderNodeKind::UvScroll => {
                let uv = read_wgsl("uv_in", "input.uv");
                let t = read_wgsl("time", "0.0");
                let sc = format!("({t} * {:.2})", node.data.param_b);
                out.push_str(&format!(
                    "  let {vname} = {uv} * {:.2} + vec2({sc}, -{sc} * 0.6);\n",
                    node.data.param_a
                ));
            }
            ShaderNodeKind::SimplexNoise => {
                let uv = read_wgsl("uv", "input.uv");
                out.push_str(&format!(
                    "  let {vname}: f32 = fbm({uv}, {}u, {:.2});\n",
                    node.data.param_a.round() as u32,
                    node.data.param_b
                ));
            }
            ShaderNodeKind::SampleTexture => {
                let uv = read_wgsl("uv", "input.uv");
                let (tex_ident, contrast) =
                    wiring.input(nid, "tex").map_or(("t_plasma", 1.0), |input| {
                        resolve_texture_binding(input.source)
                    });
                let gain = contrast * node.data.param_a;
                out.push_str(&format!(
                    "  let {vname} = textureSample({tex_ident}, s_lin, {uv}) * {gain:.2};\n",
                ));
            }
            ShaderNodeKind::Fresnel => {
                let pow = read_wgsl("pow", &format!("{:.2}", node.data.param_a));
                out.push_str(&format!(
                    "  let {vname}: f32 = pow(1.0 - max(dot(input.n, input.v), 0.0), {pow});\n"
                ));
            }
            ShaderNodeKind::ColorRamp => {
                let fac = read_wgsl("fac", "0.5");
                out.push_str(&format!(
                    "  let {vname} = irid_ramp({fac}, {:.2}, {:.2});\n",
                    node.data.param_a, node.data.param_b
                ));
            }
            ShaderNodeKind::MixRgb => {
                let a = read_wgsl("a", "vec3(0.2, 0.4, 0.8)");
                let b = read_wgsl("b", "vec3(0.9, 0.5, 0.2)");
                let f = read_wgsl("fac", &format!("{:.2}", node.data.param_a));
                out.push_str(&format!("  let {vname}: vec3<f32> = mix({a}, {b}, {f});\n"));
            }
            ShaderNodeKind::Multiply => {
                let a = read_wgsl("a", "0.5");
                let b = read_wgsl("b", &format!("{:.2}", node.data.param_a));
                out.push_str(&format!(
                    "  let {vname}: f32 = clamp({a} * {b}, 0.0, 1.0);\n"
                ));
            }
            ShaderNodeKind::Invert => {
                let x = read_wgsl("in", "0.5");
                out.push_str(&format!(
                    "  let {vname}: f32 = clamp(1.0 - {x}, 0.0, 1.0);\n"
                ));
            }
            ShaderNodeKind::Reroute(PortType::Texture2D) => {
                // Texture2D reroutes forward their binding transitively without illegal `let`.
                out.push_str("  // reroute texture_2d<f32> binding pass-through\n");
            }
            ShaderNodeKind::Reroute(ty) => {
                let src = read_wgsl("in", ty.wgsl_zero());
                out.push_str(&format!("  let {vname}: {} = {src};\n", ty.wgsl_type()));
            }
            ShaderNodeKind::PbrMaster | ShaderNodeKind::CommentGroup => {}
        }
        for port in remaining
            .iter()
            .filter(|port| port.data.ty != PortType::Texture2D)
        {
            let ty = port.data.ty;
            let name = &var_names[&port.id];
            let _ = writeln!(
                out,
                "  let {name}: {} = {};",
                ty.wgsl_type(),
                ty.wgsl_zero()
            );
        }
    }

    if let Some(mid) = master_id {
        let m = &graph.nodes[&mid].data;
        let read_m = |key: &str, fallback: &str| -> String {
            input_expression(mid, key).unwrap_or_else(|| fallback.to_owned())
        };
        let albedo = read_m("albedo", "vec3(0.22, 0.25, 0.32)");
        let emission = read_m("emission", "vec3(0.0)");
        let rough = input_expression(mid, "roughness").map_or_else(
            || format!("{:.2}", m.param_a),
            |r_in| format!("clamp({r_in} * 0.65 + {:.2} * 0.35, 0.06, 0.96)", m.param_a),
        );
        let metal = read_m("metallic", "0.25");
        out.push_str(&format!("  let r = {rough};\n"));
        out.push_str(&format!(
            "  let lit = pbr_brdf({albedo}, r, {metal}, input.n, input.v);\n"
        ));
        out.push_str(&format!(
            "  return vec4(lit + {emission} * {:.2}, 1.0);\n",
            m.param_b
        ));
    } else {
        out.push_str("  return vec4(0.2, 0.2, 0.25, 1.0);\n");
    }
    out.push('}');
    WgslCodegen {
        source: out,
        has_cycle,
    }
}

/// Convenience helper returning just the generated WGSL fragment shader source.
#[cfg(test)]
#[must_use]
pub fn generate_wgsl(graph: &ShaderGraph) -> String {
    generate_wgsl_with_diagnostics(graph).source
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
