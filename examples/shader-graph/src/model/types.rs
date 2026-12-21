use gpui_kit::{Hsla, hsla};
use jellyflow::{
    CanvasPoint, EdgeAnchor, EdgeKind, Graph, GraphStore, HandlePosition, Node, NodeId, NodeSizing,
    Port, PortDirection, PortId,
};

/// Data type carried by a Shader Graph socket.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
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
        let ports = build_shader_ports(node.id, &self.ports());
        (node, ports)
    }
}

pub(super) fn build_shader_ports(
    node: NodeId,
    sockets: &[(&str, &str, PortDirection, PortType)],
) -> Vec<Port<ShaderPort>> {
    // The splice resolver picks the lowest compatible ID. Allocate IDs in visual slot order.
    let mut ids: Vec<_> = (0..sockets.len()).map(|_| PortId::new()).collect();
    ids.sort_unstable();
    let mut in_slot = 0;
    let mut out_slot = 0;
    sockets
        .iter()
        .zip(ids)
        .map(|(&(key, label, direction, ty), id)| {
            let (next_slot, side) = match direction {
                PortDirection::In => (&mut in_slot, HandlePosition::Left),
                PortDirection::Out => (&mut out_slot, HandlePosition::Right),
            };
            let mut port =
                Port::with_data(node, key, direction, ShaderPort::new(label, ty, *next_slot));
            *next_slot += 1;
            port.id = id;
            port.side = Some(side);
            port
        })
        .collect()
}

pub(crate) fn compatible_shader_ports(store: &ShaderStore, output: PortId, input: PortId) -> bool {
    let ports = &store.graph().ports;
    ports
        .get(&output)
        .zip(ports.get(&input))
        .is_some_and(|(from, to)| from.data.ty.can_connect_to(to.data.ty))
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

impl ShaderNode {
    /// Seed groups have authored descriptions. Custom groups display their live membership.
    pub fn display_subtitle<'a>(
        &'a self,
        store: &ShaderStore,
        id: NodeId,
    ) -> std::borrow::Cow<'a, str> {
        if !self.is_comment_group() || !self.subtitle.is_empty() {
            return self.subtitle.as_str().into();
        }
        let mut count = 0;
        jellyflow::GraphSource::for_each_container_child(store, id, &mut |_| count += 1);
        if count == 1 {
            "1 node".into()
        } else {
            format!("{count} nodes").into()
        }
    }
}
