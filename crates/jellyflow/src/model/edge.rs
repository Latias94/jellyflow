use serde::{Deserialize, Serialize};

use crate::geometry::CanvasPoint;
use crate::ids::PortId;

use super::HandlePosition;

/// One end of an edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeEndpoint {
    Source,
    Target,
}

/// Which endpoints of an edge may be interactively reconnected.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeReconnectable {
    #[default]
    Both,
    None,
    SourceOnly,
    TargetOnly,
}

impl EdgeReconnectable {
    #[must_use]
    pub const fn allows(self, endpoint: EdgeEndpoint) -> bool {
        match (self, endpoint) {
            (Self::Both, _) => true,
            (Self::None, _) => false,
            (Self::SourceOnly, EdgeEndpoint::Source) => true,
            (Self::TargetOnly, EdgeEndpoint::Target) => true,
            _ => false,
        }
    }
}

/// Dynamic floating anchor strategy when an edge attaches directly to a node perimeter without a port.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FloatingStrategy {
    /// Picks the nearest of the four sides based on the relative vector between node centers.
    #[default]
    NearestSide,
    /// Intersects the exact center-to-center ray with the node's bounding rectangle.
    RectIntersection,
    /// Horizontal mindmap/flow preference: picks `Right` or `Left` automatically.
    HorizontalAuto,
    /// Vertical org-chart preference: picks `Bottom` or `Top` automatically.
    VerticalAuto,
}

const fn default_anchor_ratio() -> f32 {
    0.5
}

/// Attachment point specification for one endpoint of an [`Edge`](crate::model::Edge).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum EdgeAnchor {
    /// Explicit typed port belonging to the endpoint's node.
    Port(PortId),
    /// Fixed side on the endpoint's node rectangle at normalized `ratio` in `[0.0, 1.0]`.
    NodeSide {
        side: HandlePosition,
        #[serde(default = "default_anchor_ratio")]
        ratio: f32,
    },
    /// Dynamically computed perimeter attachment point.
    Floating(#[serde(default)] FloatingStrategy),
}

impl Default for EdgeAnchor {
    fn default() -> Self {
        Self::Floating(FloatingStrategy::NearestSide)
    }
}

impl EdgeAnchor {
    #[must_use]
    pub const fn port(id: PortId) -> Self {
        Self::Port(id)
    }

    #[must_use]
    pub const fn side(side: HandlePosition) -> Self {
        Self::NodeSide { side, ratio: 0.5 }
    }

    #[must_use]
    pub const fn side_at(side: HandlePosition, ratio: f32) -> Self {
        Self::NodeSide { side, ratio }
    }

    #[must_use]
    pub const fn floating(strategy: FloatingStrategy) -> Self {
        Self::Floating(strategy)
    }

    #[must_use]
    pub const fn port_id(self) -> Option<PortId> {
        match self {
            Self::Port(id) => Some(id),
            Self::NodeSide { .. } | Self::Floating(_) => None,
        }
    }

    #[must_use]
    pub fn is_valid(self) -> bool {
        match self {
            Self::Port(_) | Self::Floating(_) => true,
            Self::NodeSide { ratio, .. } => ratio.is_finite() && (0.0..=1.0).contains(&ratio),
        }
    }
}

/// Semantic role of an edge.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeKind {
    /// Standard directed dataflow or workflow connection.
    #[default]
    Flow,
    /// Structural parent-child branch connector.
    Structural,
    /// Associative cross-reference link (excluded from tree layout; supports fold proxying).
    Reference,
}

/// Built-in semantic marker shape for an edge endpoint.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum EdgeMarkerKind {
    #[default]
    None,
    Arrow,
    ArrowClosed,
    Circle,
    Diamond,
    /// Hollow circle.
    CircleOpen,
    /// Hollow diamond.
    DiamondOpen,
    /// Stop bar perpendicular to the path.
    Bar,
    /// Open three-pronged marker with the tines pointing toward the endpoint.
    CrowFoot,
}

/// Controls where an edge's label anchor is resolved along or near its routed path.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EdgeLabelPlacement {
    /// Route-default midpoint anchor computed by the edge path resolver.
    #[default]
    Auto,
    /// Samples the route at normalized arc-length `progress` in `0.0..=1.0`.
    /// Offsets are in canvas units along the left normal and source-to-target tangent.
    AlongPath {
        progress: f32,
        #[serde(default)]
        normal_offset: f32,
        #[serde(default)]
        tangent_offset: f32,
    },
    /// Explicit canvas-space anchor, such as a label center returned by Shoal.
    /// Translates with shared endpoint drags.
    CanvasPoint(CanvasPoint),
}

impl EdgeLabelPlacement {
    #[must_use]
    pub const fn is_auto(self) -> bool {
        matches!(self, Self::Auto)
    }

    #[must_use]
    pub const fn along_path(progress: f32) -> Self {
        Self::AlongPath {
            progress,
            normal_offset: 0.0,
            tangent_offset: 0.0,
        }
    }

    #[must_use]
    pub const fn with_normal_offset(mut self, offset: f32) -> Self {
        if let Self::AlongPath { normal_offset, .. } = &mut self {
            *normal_offset = offset;
        }
        self
    }

    #[must_use]
    pub const fn with_tangent_offset(mut self, offset: f32) -> Self {
        if let Self::AlongPath { tangent_offset, .. } = &mut self {
            *tangent_offset = offset;
        }
        self
    }

    #[must_use]
    pub const fn canvas_point(point: CanvasPoint) -> Self {
        Self::CanvasPoint(point)
    }

    #[must_use]
    pub fn is_valid(self) -> bool {
        match self {
            Self::Auto => true,
            Self::AlongPath {
                progress,
                normal_offset,
                tangent_offset,
            } => {
                progress.is_finite()
                    && (0.0..=1.0).contains(&progress)
                    && normal_offset.is_finite()
                    && tangent_offset.is_finite()
            }
            Self::CanvasPoint(point) => point.is_finite(),
        }
    }
}

pub(super) fn is_auto_label(placement: &EdgeLabelPlacement) -> bool {
    placement.is_auto()
}

/// An independently positioned edge annotation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct EdgeLabel {
    pub text: String,
    #[serde(default, skip_serializing_if = "is_auto_label")]
    pub placement: EdgeLabelPlacement,
}

impl EdgeLabel {
    #[must_use]
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            placement: EdgeLabelPlacement::Auto,
        }
    }

    #[must_use]
    pub const fn with_placement(mut self, placement: EdgeLabelPlacement) -> Self {
        self.placement = placement;
        self
    }

    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.placement.is_valid()
    }
}

/// Visual routing style for an edge.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum EdgeRoute {
    Straight,
    /// Signed quadratic bulge as a fraction of chord length, with an optional dragged midpoint.
    Arc {
        #[serde(default = "default_arc_curvature")]
        curvature: f32,
        #[serde(default)]
        center: Option<CanvasPoint>,
    },
    Bezier {
        #[serde(default = "default_bezier_curvature")]
        curvature: f32,
        #[serde(default)]
        center: Option<CanvasPoint>,
    },
    Orthogonal {
        #[serde(default = "default_orthogonal_offset")]
        offset: f32,
        #[serde(default = "default_step_position")]
        step_position: f32,
        #[serde(default)]
        center: Option<CanvasPoint>,
    },
    SmoothStep {
        #[serde(default = "default_orthogonal_offset")]
        offset: f32,
        #[serde(default = "default_step_position")]
        step_position: f32,
        #[serde(default = "default_smooth_step_radius")]
        border_radius: f32,
        #[serde(default)]
        center: Option<CanvasPoint>,
    },
    /// A shared parent stem followed by an orthogonal branch.
    ForkSpine {
        #[serde(default = "default_fork_spine_offset")]
        spine_offset: f32,
        #[serde(default = "default_smooth_step_radius")]
        border_radius: f32,
    },
    /// Organic mindmap S-curve branch with optional rounded spine junction.
    MindmapBranch {
        #[serde(default = "default_mindmap_curvature")]
        curvature: f32,
        #[serde(default)]
        underline: bool,
    },
    /// A shared straight stem with a tangent-continuous cubic leg.
    OrganicTrunk {
        #[serde(default = "default_organic_stem_offset")]
        stem_offset: f32,
        #[serde(default = "default_organic_curvature")]
        curvature: f32,
        #[serde(default = "default_organic_min_tangent_run")]
        min_tangent_run: f32,
        #[serde(default)]
        underline: bool,
    },
    /// Piecewise polyline connecting source, optional waypoints, and target.
    Polyline {
        #[serde(default, skip_serializing_if = "is_zero_f32")]
        border_radius: f32,
    },
}

fn is_zero_f32(value: &f32) -> bool {
    *value == 0.0
}

const fn default_organic_stem_offset() -> f32 {
    24.
}
const fn default_organic_curvature() -> f32 {
    0.48
}
const fn default_organic_min_tangent_run() -> f32 {
    14.
}
const fn default_fork_spine_offset() -> f32 {
    EdgeRoute::DEFAULT_FORK_SPINE_OFFSET
}

const fn default_arc_curvature() -> f32 {
    EdgeRoute::DEFAULT_ARC_CURVATURE
}

fn default_bezier_curvature() -> f32 {
    EdgeRoute::DEFAULT_BEZIER_CURVATURE
}

const fn default_mindmap_curvature() -> f32 {
    EdgeRoute::DEFAULT_MINDMAP_CURVATURE
}

const fn default_orthogonal_offset() -> f32 {
    EdgeRoute::DEFAULT_ORTHOGONAL_OFFSET
}

const fn default_step_position() -> f32 {
    EdgeRoute::DEFAULT_STEP_POSITION
}

const fn default_smooth_step_radius() -> f32 {
    EdgeRoute::DEFAULT_SMOOTH_STEP_RADIUS
}

impl EdgeRoute {
    /// Translates an authored absolute bend, preserving automatic routing.
    #[must_use]
    pub fn translated(self, delta: CanvasPoint) -> Option<Self> {
        if !delta.is_finite() || !self.is_valid() {
            return None;
        }
        let Some(center) = self.center() else {
            return Some(self);
        };
        let next = center.offset(delta);
        next.is_finite().then(|| self.with_center(Some(next)))
    }

    pub const DEFAULT_FORK_SPINE_OFFSET: f32 = 28.0;
    pub const DEFAULT_ARC_CURVATURE: f32 = 0.22;

    #[must_use]
    pub const fn arc(curvature: f32) -> Self {
        Self::Arc {
            curvature,
            center: None,
        }
    }

    pub const DEFAULT_BEZIER_CURVATURE: f32 = 0.48;
    pub const DEFAULT_MINDMAP_CURVATURE: f32 = 0.45;
    pub const DEFAULT_ORTHOGONAL_OFFSET: f32 = 20.0;
    pub const DEFAULT_STEP_POSITION: f32 = 0.5;
    pub const DEFAULT_SMOOTH_STEP_RADIUS: f32 = 10.0;

    #[must_use]
    pub const fn bezier() -> Self {
        Self::Bezier {
            curvature: Self::DEFAULT_BEZIER_CURVATURE,
            center: None,
        }
    }

    #[must_use]
    pub const fn bezier_with_curvature(curvature: f32) -> Self {
        Self::Bezier {
            curvature,
            center: None,
        }
    }

    /// Fluid Blender/Unreal-inspired Shader Graph & Blueprint spline wire (`curvature = 0.50`).
    #[must_use]
    pub const fn shader_noodle() -> Self {
        Self::Bezier {
            curvature: 0.50,
            center: None,
        }
    }

    /// Low-curving taut Shader Graph wire for dense multi-port patches (`curvature = 0.18`).
    #[must_use]
    pub const fn shader_taut() -> Self {
        Self::Bezier {
            curvature: 0.18,
            center: None,
        }
    }

    /// Clean medium-tension Bezier wire for AI workflows and pipelines (`curvature = 0.38`).
    #[must_use]
    pub const fn workflow_bezier() -> Self {
        Self::Bezier {
            curvature: 0.38,
            center: None,
        }
    }

    /// Soft conceptual cross-link wire paired with floating perimeter anchors (`curvature = 0.32`).
    #[must_use]
    pub const fn reference_link() -> Self {
        Self::Bezier {
            curvature: 0.32,
            center: None,
        }
    }

    /// Modern rounded orthogonal connector for structured workflows and architecture diagrams.
    #[must_use]
    pub const fn workflow_smooth_step() -> Self {
        Self::SmoothStep {
            offset: 22.0,
            step_position: Self::DEFAULT_STEP_POSITION,
            border_radius: 12.0,
            center: None,
        }
    }

    #[must_use]
    pub const fn smooth_step() -> Self {
        Self::SmoothStep {
            offset: Self::DEFAULT_ORTHOGONAL_OFFSET,
            step_position: Self::DEFAULT_STEP_POSITION,
            border_radius: Self::DEFAULT_SMOOTH_STEP_RADIUS,
            center: None,
        }
    }

    #[must_use]
    pub const fn orthogonal() -> Self {
        Self::Orthogonal {
            offset: Self::DEFAULT_ORTHOGONAL_OFFSET,
            step_position: Self::DEFAULT_STEP_POSITION,
            center: None,
        }
    }

    #[must_use]
    pub const fn fork_spine() -> Self {
        Self::ForkSpine {
            spine_offset: Self::DEFAULT_FORK_SPINE_OFFSET,
            border_radius: Self::DEFAULT_SMOOTH_STEP_RADIUS,
        }
    }

    #[must_use]
    pub const fn organic_trunk() -> Self {
        Self::OrganicTrunk {
            stem_offset: default_organic_stem_offset(),
            curvature: default_organic_curvature(),
            min_tangent_run: default_organic_min_tangent_run(),
            underline: false,
        }
    }
    #[must_use]
    pub const fn mindmap_branch() -> Self {
        Self::MindmapBranch {
            curvature: Self::DEFAULT_MINDMAP_CURVATURE,
            underline: false,
        }
    }

    #[must_use]
    pub const fn polyline() -> Self {
        Self::polyline_rounded(0.0)
    }

    #[must_use]
    pub const fn polyline_rounded(border_radius: f32) -> Self {
        Self::Polyline { border_radius }
    }

    #[must_use]
    pub const fn supports_bend_handle(self) -> bool {
        matches!(
            self,
            Self::Arc { .. }
                | Self::Bezier { .. }
                | Self::Orthogonal { .. }
                | Self::SmoothStep { .. }
        )
    }

    #[must_use]
    pub const fn is_orthogonal_step(self) -> bool {
        matches!(self, Self::Orthogonal { .. } | Self::SmoothStep { .. })
    }

    #[must_use]
    pub const fn center(self) -> Option<CanvasPoint> {
        match self {
            Self::Arc { center, .. }
            | Self::Bezier { center, .. }
            | Self::Orthogonal { center, .. }
            | Self::SmoothStep { center, .. } => center,
            Self::Straight
            | Self::OrganicTrunk { .. }
            | Self::MindmapBranch { .. }
            | Self::ForkSpine { .. }
            | Self::Polyline { .. } => None,
        }
    }

    #[must_use]
    pub fn is_valid(self) -> bool {
        match self {
            Self::Straight => true,
            Self::Polyline { border_radius } => border_radius.is_finite() && border_radius >= 0.0,
            Self::Arc { curvature, center } => {
                curvature.is_finite()
                    && curvature.abs() <= 4.0
                    && center.is_none_or(CanvasPoint::is_finite)
            }
            Self::ForkSpine {
                spine_offset,
                border_radius,
            } => {
                spine_offset.is_finite()
                    && spine_offset >= 0.0
                    && border_radius.is_finite()
                    && border_radius >= 0.0
            }
            Self::Bezier { curvature, center } => {
                curvature.is_finite()
                    && curvature >= 0.0
                    && center.is_none_or(CanvasPoint::is_finite)
            }
            Self::OrganicTrunk {
                stem_offset,
                curvature,
                min_tangent_run,
                ..
            } => {
                stem_offset.is_finite()
                    && stem_offset >= 0.
                    && (0.0..=1.0).contains(&curvature)
                    && min_tangent_run.is_finite()
                    && min_tangent_run >= 0.
            }
            Self::MindmapBranch { curvature, .. } => {
                curvature.is_finite() && (0.0..=1.0).contains(&curvature)
            }
            Self::Orthogonal {
                offset,
                step_position,
                center,
            } => {
                offset.is_finite()
                    && offset >= 0.0
                    && step_position.is_finite()
                    && (0.0..=1.0).contains(&step_position)
                    && center.is_none_or(CanvasPoint::is_finite)
            }
            Self::SmoothStep {
                offset,
                step_position,
                border_radius,
                center,
            } => {
                offset.is_finite()
                    && offset >= 0.0
                    && step_position.is_finite()
                    && (0.0..=1.0).contains(&step_position)
                    && border_radius.is_finite()
                    && border_radius >= 0.0
                    && center.is_none_or(CanvasPoint::is_finite)
            }
        }
    }

    #[must_use]
    pub const fn with_center(self, center: Option<CanvasPoint>) -> Self {
        match self {
            Self::Arc { curvature, .. } => Self::Arc { curvature, center },
            Self::Bezier { curvature, .. } => Self::Bezier { curvature, center },
            Self::Orthogonal {
                offset,
                step_position,
                ..
            } => Self::Orthogonal {
                offset,
                step_position,
                center,
            },
            Self::SmoothStep {
                offset,
                step_position,
                border_radius,
                ..
            } => Self::SmoothStep {
                offset,
                step_position,
                border_radius,
                center,
            },
            other => other,
        }
    }
}

impl Default for EdgeRoute {
    fn default() -> Self {
        Self::bezier()
    }
}
