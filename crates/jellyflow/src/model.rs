use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::geometry::{CanvasPoint, CanvasRect, CanvasSize};
use crate::ids::{EdgeId, GraphId, NodeId, PortId};

/// Sizing mode along one axis (width or height) for a node.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum AxisSize {
    /// Content-measured dimension owned by the UI layout pass.
    #[default]
    Auto,
    /// Explicit authored dimension in canvas units.
    Fixed { value: f32 },
    /// Content-measured dimension clamped within optional `[min, max]` bounds.
    Range {
        #[serde(default)]
        min: Option<f32>,
        #[serde(default)]
        max: Option<f32>,
    },
}

impl AxisSize {
    #[must_use]
    pub const fn fixed(value: f32) -> Self {
        Self::Fixed { value }
    }

    #[must_use]
    pub const fn range(min: Option<f32>, max: Option<f32>) -> Self {
        Self::Range { min, max }
    }

    #[must_use]
    pub const fn fixed_value(self) -> Option<f32> {
        match self {
            Self::Fixed { value } => Some(value),
            Self::Auto | Self::Range { .. } => None,
        }
    }

    #[must_use]
    pub fn is_valid(self) -> bool {
        match self {
            Self::Auto => true,
            Self::Fixed { value } => value.is_finite() && value > 0.0,
            Self::Range { min, max } => {
                let min_ok = min.is_none_or(|v| v.is_finite() && v > 0.0);
                let max_ok = max.is_none_or(|v| v.is_finite() && v > 0.0);
                let order_ok = match (min, max) {
                    (Some(lo), Some(hi)) => lo <= hi,
                    _ => true,
                };
                min_ok && max_ok && order_ok
            }
        }
    }

    /// Resolves this axis given an optional measured extent and fallback default.
    #[must_use]
    pub fn resolve(self, measured: Option<f32>, fallback: f32) -> f32 {
        match self {
            Self::Fixed { value } => value,
            Self::Range { min, max } => {
                let mut value = measured
                    .filter(|v| v.is_finite() && *v > 0.0)
                    .unwrap_or(fallback);
                if let Some(lo) = min.filter(|v| v.is_finite() && *v > 0.0) {
                    value = value.max(lo);
                }
                if let Some(hi) = max.filter(|v| v.is_finite() && *v > 0.0) {
                    value = value.min(hi);
                }
                value
            }
            Self::Auto => measured
                .filter(|v| v.is_finite() && *v > 0.0)
                .unwrap_or(fallback),
        }
    }
}

/// Per-axis authored sizing constraints for a node.
///
/// Enables both fully auto-sized cards, fully fixed frames, and fixed-width / auto-height
/// rich-text excerpt cards (`NodeSizing::fixed_width(320.0)`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct NodeSizing {
    #[serde(default)]
    pub width: AxisSize,
    #[serde(default)]
    pub height: AxisSize,
}

impl NodeSizing {
    pub(crate) fn fits_at(self, pos: CanvasPoint, origin: (f32, f32)) -> bool {
        let size = self.resolve(None, CanvasSize::new(1.0, 1.0));
        node_bounds(pos, origin, size).is_positive_finite()
    }

    #[must_use]
    pub const fn auto() -> Self {
        Self {
            width: AxisSize::Auto,
            height: AxisSize::Auto,
        }
    }

    #[must_use]
    pub const fn fixed(width: f32, height: f32) -> Self {
        Self {
            width: AxisSize::Fixed { value: width },
            height: AxisSize::Fixed { value: height },
        }
    }

    #[must_use]
    pub const fn fixed_size(size: CanvasSize) -> Self {
        Self::fixed(size.width, size.height)
    }

    /// Fixed width with content-driven auto height (ideal for note and excerpt cards).
    #[must_use]
    pub const fn fixed_width(width: f32) -> Self {
        Self {
            width: AxisSize::Fixed { value: width },
            height: AxisSize::Auto,
        }
    }

    #[must_use]
    pub const fn fixed_height(height: f32) -> Self {
        Self {
            width: AxisSize::Auto,
            height: AxisSize::Fixed { value: height },
        }
    }

    #[must_use]
    pub const fn explicit_width(self) -> Option<f32> {
        self.width.fixed_value()
    }

    #[must_use]
    pub const fn explicit_height(self) -> Option<f32> {
        self.height.fixed_value()
    }

    /// Returns `Some(size)` only when both axes are explicitly `Fixed`.
    #[must_use]
    pub const fn explicit_size(self) -> Option<CanvasSize> {
        match (self.width.fixed_value(), self.height.fixed_value()) {
            (Some(width), Some(height)) => Some(CanvasSize::new(width, height)),
            _ => None,
        }
    }

    #[must_use]
    pub fn is_valid(self) -> bool {
        self.width.is_valid() && self.height.is_valid()
    }

    #[must_use]
    pub fn resolve(self, measured: Option<CanvasSize>, fallback: CanvasSize) -> CanvasSize {
        CanvasSize::new(
            self.width
                .resolve(measured.map(|s| s.width), fallback.width),
            self.height
                .resolve(measured.map(|s| s.height), fallback.height),
        )
    }
}

/// Preferred horizontal wing for bilateral mindmap branches.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BranchSide {
    #[default]
    Auto,
    Left,
    Right,
}

/// Orientation of a branch and its descendants.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
#[serde(rename_all = "snake_case")]
pub enum BranchLayoutMode {
    #[default]
    Right,
    Left,
    Bilateral,
    TopDown,
    BottomUp,
    IndentOutline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BranchAxis {
    Vertical,
    Horizontal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct BranchAxes {
    pub sibling_axis: BranchAxis,
    pub growth_handle: HandlePosition,
    pub incoming_handle: HandlePosition,
}

impl BranchLayoutMode {
    /// Unresolved bilateral wings grow to the right until a layout assigns a side.
    #[must_use]
    pub const fn resolve_axes(self, effective_wing: Option<BranchSide>) -> BranchAxes {
        use HandlePosition::{Bottom, Left, Right, Top};
        let growth_handle = match self {
            Self::Bilateral if matches!(effective_wing, Some(BranchSide::Left)) => Left,
            Self::Left => Left,
            Self::Right | Self::Bilateral | Self::IndentOutline => Right,
            Self::TopDown => Bottom,
            Self::BottomUp => Top,
        };
        BranchAxes {
            sibling_axis: match growth_handle {
                Left | Right => BranchAxis::Vertical,
                Top | Bottom => BranchAxis::Horizontal,
            },
            growth_handle,
            incoming_handle: growth_handle.opposite(),
        }
    }
}

/// Movement boundary constraint for a node on the canvas.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum NodeExtent {
    #[default]
    Unbounded,
    /// Clamps node movement inside its assigned `container` node rectangle.
    Container,
    /// Clamps node movement inside an explicit canvas-space rectangle.
    Rect(CanvasRect),
}

impl NodeExtent {
    #[must_use]
    pub fn is_valid(self) -> bool {
        match self {
            Self::Unbounded | Self::Container => true,
            Self::Rect(rect) => rect.is_positive_finite(),
        }
    }
}

/// Port connection direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PortDirection {
    In,
    Out,
}

/// Port connection capacity.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PortCapacity {
    /// At most one connected edge; connecting a new edge may replace the existing one depending on policy.
    Single,
    /// Arbitrary number of connected edges.
    #[default]
    Multi,
}

impl PortCapacity {
    #[must_use]
    pub const fn default_for_direction(direction: PortDirection) -> Self {
        match direction {
            PortDirection::In => Self::Single,
            PortDirection::Out => Self::Multi,
        }
    }
}

/// Side of a node or port handle where an edge attaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HandlePosition {
    Top,
    Right,
    Bottom,
    Left,
}

impl HandlePosition {
    #[must_use]
    pub const fn fallback_for_direction(direction: PortDirection) -> Self {
        match direction {
            PortDirection::In => Self::Left,
            PortDirection::Out => Self::Right,
        }
    }

    #[must_use]
    pub const fn opposite(self) -> Self {
        match self {
            Self::Top => Self::Bottom,
            Self::Right => Self::Left,
            Self::Bottom => Self::Top,
            Self::Left => Self::Right,
        }
    }
}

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

/// Attachment point specification for one endpoint of an [`Edge`].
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

fn is_auto_label(placement: &EdgeLabelPlacement) -> bool {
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
    /// Signed quadratic bulge as a fraction of chord length.
    Arc {
        #[serde(default = "default_arc_curvature")]
        curvature: f32,
    },
    Bezier {
        #[serde(default = "default_bezier_curvature")]
        curvature: f32,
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
    /// Piecewise polyline connecting source, optional waypoints, and target.
    Polyline,
}

/// Endpoint placement for derived branch connectors.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
#[serde(rename_all = "snake_case")]
pub enum BranchAttachment {
    #[default]
    SideCenter,
    BottomUnderline {
        min_depth: u16,
        inset_px: f32,
    },
    Floating(FloatingStrategy),
}

impl BranchAttachment {
    /// Underlines run horizontally below cards in vertical sibling lists.
    #[must_use]
    pub const fn applies_underline_at(self, depth: usize, sibling_axis_is_vertical: bool) -> bool {
        sibling_axis_is_vertical
            && matches!(self, Self::BottomUnderline {min_depth, ..} if depth >= min_depth as usize)
    }

    pub const fn bottom_underline(min_depth: u16) -> Self {
        Self::BottomUnderline {
            min_depth,
            inset_px: 0.0,
        }
    }

    pub fn is_valid(self) -> bool {
        match self {
            Self::BottomUnderline { inset_px, .. } => inset_px.is_finite() && inset_px >= 0.0,
            _ => true,
        }
    }
}

/// Each absent field inherits independently from the enclosing branch.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct BranchConnectorStyle {
    pub route: Option<EdgeRoute>,
    pub attachment: Option<BranchAttachment>,
}

impl BranchConnectorStyle {
    pub const fn new() -> Self {
        Self {
            route: None,
            attachment: None,
        }
    }
    #[must_use]
    pub const fn with_route(mut self, route: EdgeRoute) -> Self {
        self.route = Some(route);
        self
    }
    #[must_use]
    pub const fn with_attachment(mut self, attachment: BranchAttachment) -> Self {
        self.attachment = Some(attachment);
        self
    }
    pub fn is_valid(self) -> bool {
        self.route.is_none_or(EdgeRoute::is_valid)
            && self.attachment.is_none_or(BranchAttachment::is_valid)
    }
}

/// A sibling range owned by a separate summary subtree.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub struct BranchSummary {
    pub parent: NodeId,
    pub targets: Vec<NodeId>,
}

impl BranchSummary {
    pub fn new(parent: NodeId, targets: impl IntoIterator<Item = NodeId>) -> Self {
        let mut seen = BTreeSet::new();
        Self {
            parent,
            targets: targets.into_iter().filter(|id| seen.insert(*id)).collect(),
        }
    }

    /// Checks target membership, wing compatibility and sibling contiguity.
    pub fn valid_range(&self, owner: NodeId, source: &dyn crate::GraphSource) -> bool {
        if self.parent == owner || self.targets.is_empty() || source.node(self.parent).is_none() {
            return false;
        }
        let mut ids = BTreeSet::new();
        let mut orders = BTreeSet::new();
        let mut wing = BranchSide::Auto;
        for &id in &self.targets {
            let Some(target) = source.node(id) else {
                return false;
            };
            if id == owner || target.branch_parent != Some(self.parent) || !ids.insert(id) {
                return false;
            }
            if target.branch_side != BranchSide::Auto {
                if wing != BranchSide::Auto && wing != target.branch_side {
                    return false;
                }
                wing = target.branch_side;
            }
            orders.insert((target.sibling_order, id));
        }
        if ids.len() == 1 {
            return true;
        }
        let mut gap = false;
        source.for_each_branch_child(Some(self.parent), &mut |id| {
            if !ids.contains(&id)
                && let Some(sibling) = source.node(id)
            {
                let key = (sibling.sibling_order, id);
                gap |= (wing == BranchSide::Auto
                    || sibling.branch_side == wing
                    || sibling.branch_side == BranchSide::Auto)
                    && orders.first() < Some(&key)
                    && Some(&key) < orders.last();
            }
        });
        !gap
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StructuralConnectorMode {
    #[default]
    ExplicitEdges,
    DerivedFromBranchHierarchy {
        route: EdgeRoute,
        #[serde(default)]
        attachment: BranchAttachment,
    },
}

impl StructuralConnectorMode {
    pub const fn derived(route: EdgeRoute) -> Self {
        Self::derived_with_attachment(route, BranchAttachment::SideCenter)
    }
    pub const fn derived_with_attachment(route: EdgeRoute, attachment: BranchAttachment) -> Self {
        Self::DerivedFromBranchHierarchy { route, attachment }
    }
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
        Self::Arc { curvature }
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
        }
    }

    /// Fluid Blender/Unreal-inspired Shader Graph & Blueprint spline wire (`curvature = 0.50`).
    #[must_use]
    pub const fn shader_noodle() -> Self {
        Self::Bezier { curvature: 0.50 }
    }

    /// Low-curving taut Shader Graph wire for dense multi-port patches (`curvature = 0.18`).
    #[must_use]
    pub const fn shader_taut() -> Self {
        Self::Bezier { curvature: 0.18 }
    }

    /// Clean medium-tension Bezier wire for AI workflows and pipelines (`curvature = 0.38`).
    #[must_use]
    pub const fn workflow_bezier() -> Self {
        Self::Bezier { curvature: 0.38 }
    }

    /// Soft conceptual cross-link wire paired with floating perimeter anchors (`curvature = 0.32`).
    #[must_use]
    pub const fn reference_link() -> Self {
        Self::Bezier { curvature: 0.32 }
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
    pub const fn mindmap_branch() -> Self {
        Self::MindmapBranch {
            curvature: Self::DEFAULT_MINDMAP_CURVATURE,
            underline: false,
        }
    }

    #[must_use]
    pub const fn supports_bend_handle(self) -> bool {
        matches!(self, Self::Orthogonal { .. } | Self::SmoothStep { .. })
    }

    #[must_use]
    pub const fn center(self) -> Option<CanvasPoint> {
        match self {
            Self::Orthogonal { center, .. } | Self::SmoothStep { center, .. } => center,
            Self::Straight
            | Self::Arc { .. }
            | Self::Bezier { .. }
            | Self::MindmapBranch { .. }
            | Self::ForkSpine { .. }
            | Self::Polyline => None,
        }
    }

    #[must_use]
    pub fn is_valid(self) -> bool {
        match self {
            Self::Straight | Self::Polyline => true,
            Self::Arc { curvature } => curvature.is_finite() && curvature.abs() <= 4.0,
            Self::ForkSpine {
                spine_offset,
                border_radius,
            } => {
                spine_offset.is_finite()
                    && spine_offset >= 0.0
                    && border_radius.is_finite()
                    && border_radius >= 0.0
            }
            Self::Bezier { curvature } => curvature.is_finite() && curvature >= 0.0,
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

/// An optional typed graph port belonging to a node, with generic application metadata `P`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Port<P = ()> {
    pub id: PortId,
    pub node: NodeId,
    /// Stable node-local key (e.g. `"a"`, `"result"`, `"branch_0"`).
    pub key: String,
    pub direction: PortDirection,
    pub capacity: PortCapacity,
    #[serde(default)]
    pub side: Option<HandlePosition>,
    /// Application-owned port metadata (type tags, default value, UI hints).
    pub data: P,
}

impl<P: Default> Port<P> {
    #[must_use]
    pub fn new(node: NodeId, key: impl Into<String>, direction: PortDirection) -> Self {
        Self::with_data(node, key, direction, P::default())
    }
}

impl<P> Port<P> {
    #[must_use]
    pub fn with_data(
        node: NodeId,
        key: impl Into<String>,
        direction: PortDirection,
        data: P,
    ) -> Self {
        Self {
            id: PortId::new(),
            node,
            key: key.into(),
            direction,
            capacity: PortCapacity::default_for_direction(direction),
            side: None,
            data,
        }
    }

    #[must_use]
    pub const fn with_id(mut self, id: PortId) -> Self {
        self.id = id;
        self
    }

    #[must_use]
    pub const fn with_capacity(mut self, capacity: PortCapacity) -> Self {
        self.capacity = capacity;
        self
    }

    #[must_use]
    pub const fn with_side(mut self, side: HandlePosition) -> Self {
        self.side = Some(side);
        self
    }

    #[must_use]
    pub fn resolved_side(&self) -> HandlePosition {
        self.side
            .unwrap_or_else(|| HandlePosition::fallback_for_direction(self.direction))
    }
}

/// A graph node with generic application payload `N` and orthogonal tri-axis topology metadata.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Node<N = ()> {
    pub id: NodeId,
    /// Open application-defined kind identifier (e.g. `"note.excerpt"`, `"shader.multiply"`).
    pub kind: String,
    /// Position in canvas space (always canonical world coordinates).
    pub pos: CanvasPoint,
    /// Per-axis authored sizing constraints (`Auto`, `Fixed`, or `Range`).
    #[serde(default)]
    pub sizing: NodeSizing,
    /// Normalized anchor origin in `[0.0, 1.0]` (`(0.0, 0.0)` = top-left).
    #[serde(default)]
    pub origin: (f32, f32),
    /// Axis 1: Optional ordered mindmap/tree parent node.
    #[serde(default)]
    pub branch_parent: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch_connector: Option<BranchConnectorStyle>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch_summary: Option<BranchSummary>,
    /// Axis 1: Explicit deterministic sibling order under `branch_parent` (or among roots).
    #[serde(default)]
    pub sibling_order: i64,
    /// Axis 1: Preferred horizontal wing in bilateral mindmap layouts.
    #[serde(default)]
    pub branch_side: BranchSide,
    /// Manual displacement relative to the computed branch layout.
    #[serde(default)]
    pub branch_offset: CanvasPoint,
    #[serde(default)]
    pub branch_layout: Option<BranchLayoutMode>,
    #[serde(default)]
    pub branch_side_locked: bool,
    /// Axis 1: Document-persisted default fold state for descendants under `branch_parent`.
    #[serde(default)]
    pub collapsed: bool,
    /// Axis 2: Optional enclosing canvas container/frame node.
    #[serde(default)]
    pub container: Option<NodeId>,
    /// Axis 2: Movement clamp boundary (`Unbounded`, `Container`, or `Rect`).
    #[serde(default)]
    pub extent: NodeExtent,
    /// Axis 2: Automatically grows `container` bounds when this node moves/resizes past its edge.
    #[serde(default)]
    pub expand_container: bool,
    /// Marks this node as a canvas container/frame capable of owning child nodes.
    #[serde(default)]
    pub is_container: bool,
    #[serde(default)]
    pub hidden: bool,
    /// Application-level bypass flag. The node and its connections remain in the graph.
    #[serde(default)]
    pub muted: bool,
    #[serde(default)]
    pub draggable: Option<bool>,
    #[serde(default)]
    pub selectable: Option<bool>,
    #[serde(default)]
    pub deletable: Option<bool>,
    #[serde(default)]
    pub resizable: Option<bool>,
    /// Base layer band (`< 0` = backdrop frames; `0` = standard nodes; `> 0` = foreground).
    #[serde(default)]
    pub z_index: i32,
    pub data: N,
}

impl<N> Node<N> {
    pub fn hierarchy_parent(&self) -> Option<NodeId> {
        self.branch_parent
            .or_else(|| self.branch_summary.as_ref().map(|summary| summary.parent))
    }
    #[must_use]
    pub fn with_branch_connector(mut self, style: impl Into<Option<BranchConnectorStyle>>) -> Self {
        self.branch_connector = style.into();
        self
    }
    #[must_use]
    pub fn with_branch_summary(mut self, summary: impl Into<Option<BranchSummary>>) -> Self {
        self.branch_summary = summary.into();
        self
    }

    #[must_use]
    pub fn new(kind: impl Into<String>, pos: CanvasPoint, data: N) -> Self {
        Self {
            id: NodeId::new(),
            kind: kind.into(),
            pos,
            sizing: NodeSizing::auto(),
            origin: (0.0, 0.0),
            branch_parent: None,
            branch_connector: None,
            branch_summary: None,
            sibling_order: 0,
            branch_side: BranchSide::Auto,
            branch_offset: CanvasPoint::default(),
            branch_layout: None,
            branch_side_locked: false,
            collapsed: false,
            container: None,
            extent: NodeExtent::Unbounded,
            expand_container: false,
            is_container: false,
            hidden: false,
            muted: false,
            draggable: None,
            selectable: None,
            deletable: None,
            resizable: None,
            z_index: 0,
            data,
        }
    }

    /// Creates a resizable backdrop container/group frame spanning `bounds` at `z_index = -1`.
    #[must_use]
    pub fn container_frame(kind: impl Into<String>, bounds: CanvasRect, data: N) -> Self {
        Self::new(kind, bounds.origin, data)
            .with_fixed_size(bounds.size)
            .with_z_index(-1)
            .with_resizable(true)
            .with_is_container(true)
    }

    #[must_use]
    pub const fn with_id(mut self, id: NodeId) -> Self {
        self.id = id;
        self
    }

    #[must_use]
    pub const fn with_sizing(mut self, sizing: NodeSizing) -> Self {
        self.sizing = sizing;
        self
    }

    #[must_use]
    pub const fn with_fixed_size(mut self, size: CanvasSize) -> Self {
        self.sizing = NodeSizing::fixed_size(size);
        self
    }

    #[must_use]
    pub const fn with_fixed_width(mut self, width: f32) -> Self {
        self.sizing = NodeSizing::fixed_width(width);
        self
    }

    #[must_use]
    pub const fn with_origin(mut self, origin: (f32, f32)) -> Self {
        self.origin = origin;
        self
    }

    #[must_use]
    pub const fn with_branch_parent(mut self, parent: NodeId, sibling_order: i64) -> Self {
        self.branch_parent = Some(parent);
        self.sibling_order = sibling_order;
        self
    }

    #[must_use]
    pub const fn with_sibling_order(mut self, sibling_order: i64) -> Self {
        self.sibling_order = sibling_order;
        self
    }

    #[must_use]
    pub fn with_branch_offset(mut self, offset: CanvasPoint) -> Self {
        self.branch_offset = offset;
        self
    }

    #[must_use]
    pub fn with_branch_layout(mut self, layout: impl Into<Option<BranchLayoutMode>>) -> Self {
        self.branch_layout = layout.into();
        self
    }

    #[must_use]
    pub fn with_branch_side_locked(mut self, side_locked: bool) -> Self {
        self.branch_side_locked = side_locked;
        self
    }

    #[must_use]
    pub const fn with_branch_side(mut self, side: BranchSide) -> Self {
        self.branch_side = side;
        self
    }

    #[must_use]
    pub const fn with_collapsed(mut self, collapsed: bool) -> Self {
        self.collapsed = collapsed;
        self
    }

    #[must_use]
    pub const fn with_container(mut self, container: NodeId) -> Self {
        self.container = Some(container);
        self
    }

    #[must_use]
    pub const fn with_extent(mut self, extent: NodeExtent) -> Self {
        self.extent = extent;
        self
    }

    #[must_use]
    pub const fn with_expand_container(mut self, expand: bool) -> Self {
        self.expand_container = expand;
        self
    }

    #[must_use]
    pub const fn with_is_container(mut self, is_container: bool) -> Self {
        self.is_container = is_container;
        self
    }

    #[must_use]
    pub const fn with_muted(mut self, muted: bool) -> Self {
        self.muted = muted;
        self
    }

    #[must_use]
    pub const fn with_resizable(mut self, resizable: bool) -> Self {
        self.resizable = Some(resizable);
        self
    }

    #[must_use]
    pub const fn with_z_index(mut self, z_index: i32) -> Self {
        self.z_index = z_index;
        self
    }

    /// Computes this node's canvas rectangle given optional measured dimensions and a fallback size.
    #[must_use]
    pub fn rect_with_fallback(
        &self,
        measured: Option<CanvasSize>,
        fallback: CanvasSize,
    ) -> CanvasRect {
        let size = self.sizing.resolve(measured, fallback);
        let origin = normalized_origin(self.origin);
        node_bounds(self.pos, origin, size)
    }
}

/// A directed edge anchored on two nodes, with optional port handles or dynamic perimeter anchors.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Edge<E = ()> {
    pub id: EdgeId,
    pub source: NodeId,
    pub target: NodeId,
    #[serde(default)]
    pub source_anchor: EdgeAnchor,
    #[serde(default)]
    pub target_anchor: EdgeAnchor,
    #[serde(default)]
    pub kind: EdgeKind,
    #[serde(default)]
    pub route: EdgeRoute,
    #[serde(default)]
    pub waypoints: Vec<CanvasPoint>,
    #[serde(default)]
    pub source_marker: EdgeMarkerKind,
    #[serde(default)]
    pub target_marker: EdgeMarkerKind,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "is_auto_label")]
    pub label_placement: EdgeLabelPlacement,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_labels: Vec<EdgeLabel>,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub selectable: Option<bool>,
    #[serde(default)]
    pub deletable: Option<bool>,
    #[serde(default)]
    pub reconnectable: Option<EdgeReconnectable>,
    #[serde(default)]
    pub interaction_width: Option<f32>,
    #[serde(default)]
    pub z_index: Option<i32>,
    pub data: E,
}

impl<E: Default> Edge<E> {
    /// Creates a floating node-to-node flow edge without requiring any ports.
    #[must_use]
    pub fn between_nodes(source: NodeId, target: NodeId) -> Self {
        Self::with_anchors(
            source,
            EdgeAnchor::Floating(FloatingStrategy::NearestSide),
            target,
            EdgeAnchor::Floating(FloatingStrategy::NearestSide),
            E::default(),
        )
    }

    /// Creates a floating cross-reference link (`EdgeKind::Reference`) with a target arrow marker.
    #[must_use]
    pub fn reference(source: NodeId, target: NodeId) -> Self {
        Self::between_nodes(source, target)
            .with_kind(EdgeKind::Reference)
            .with_target_marker(EdgeMarkerKind::Arrow)
    }

    /// Creates a typed port-to-port edge between two owning nodes.
    #[must_use]
    pub fn between_ports(
        source_node: NodeId,
        source_port: PortId,
        target_node: NodeId,
        target_port: PortId,
    ) -> Self {
        Self::with_anchors(
            source_node,
            EdgeAnchor::Port(source_port),
            target_node,
            EdgeAnchor::Port(target_port),
            E::default(),
        )
    }
}

impl<E> Edge<E> {
    #[must_use]
    pub fn with_anchors(
        source: NodeId,
        source_anchor: EdgeAnchor,
        target: NodeId,
        target_anchor: EdgeAnchor,
        data: E,
    ) -> Self {
        Self {
            id: EdgeId::new(),
            source,
            target,
            source_anchor,
            target_anchor,
            kind: EdgeKind::Flow,
            route: EdgeRoute::default(),
            waypoints: Vec::new(),
            source_marker: EdgeMarkerKind::None,
            target_marker: EdgeMarkerKind::Arrow,
            label: None,
            label_placement: EdgeLabelPlacement::Auto,
            extra_labels: Vec::new(),
            hidden: false,
            selectable: None,
            deletable: None,
            reconnectable: None,
            interaction_width: None,
            z_index: None,
            data,
        }
    }

    #[must_use]
    pub const fn with_id(mut self, id: EdgeId) -> Self {
        self.id = id;
        self
    }

    #[must_use]
    pub const fn with_kind(mut self, kind: EdgeKind) -> Self {
        self.kind = kind;
        self
    }

    #[must_use]
    pub const fn with_route(mut self, route: EdgeRoute) -> Self {
        self.route = route;
        self
    }

    #[must_use]
    pub fn with_waypoints(mut self, waypoints: Vec<CanvasPoint>) -> Self {
        self.waypoints = waypoints;
        self
    }

    #[must_use]
    pub const fn with_source_marker(mut self, marker: EdgeMarkerKind) -> Self {
        self.source_marker = marker;
        self
    }

    #[must_use]
    pub const fn with_target_marker(mut self, marker: EdgeMarkerKind) -> Self {
        self.target_marker = marker;
        self
    }

    #[must_use]
    pub fn with_extra_label(mut self, label: EdgeLabel) -> Self {
        self.extra_labels.push(label);
        self
    }

    #[must_use]
    pub const fn with_label_placement(mut self, placement: EdgeLabelPlacement) -> Self {
        self.label_placement = placement;
        self
    }

    #[must_use]
    pub const fn with_label_progress(self, progress: f32) -> Self {
        self.with_label_placement(EdgeLabelPlacement::along_path(progress))
    }

    #[must_use]
    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    #[must_use]
    pub const fn with_z_index(mut self, z_index: i32) -> Self {
        self.z_index = Some(z_index);
        self
    }
}

/// Portable, serializable node-graph and spatial-knowledge document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(bound(
    serialize = "N: Serialize, E: Serialize, P: Serialize",
    deserialize = "N: Deserialize<'de>, E: Deserialize<'de>, P: Deserialize<'de>"
))]
pub struct Graph<N = (), E = (), P = ()> {
    pub id: GraphId,
    pub nodes: BTreeMap<NodeId, Node<N>>,
    #[serde(default = "BTreeMap::new")]
    pub ports: BTreeMap<PortId, Port<P>>,
    pub edges: BTreeMap<EdgeId, Edge<E>>,
}

impl<N, E, P> Default for Graph<N, E, P> {
    fn default() -> Self {
        Self::new()
    }
}

impl<N, E, P> Graph<N, E, P> {
    #[must_use]
    pub fn new() -> Self {
        Self::with_id(GraphId::new())
    }

    #[must_use]
    pub fn with_id(id: GraphId) -> Self {
        Self {
            id,
            nodes: BTreeMap::new(),
            ports: BTreeMap::new(),
            edges: BTreeMap::new(),
        }
    }

    /// Inserts or replaces a node and returns its ID.
    pub fn add_node(&mut self, node: Node<N>) -> NodeId {
        let id = node.id;
        self.nodes.insert(id, node);
        id
    }

    /// Inserts or replaces a port and returns its ID.
    pub fn add_port(&mut self, port: Port<P>) -> PortId {
        let id = port.id;
        self.ports.insert(id, port);
        id
    }

    /// Inserts or replaces an edge and returns its ID.
    pub fn add_edge(&mut self, edge: Edge<E>) -> EdgeId {
        let id = edge.id;
        self.edges.insert(id, edge);
        id
    }

    /// Removes a node along with its ports and incident edges, and clears any child pointers
    /// referencing it (`branch_parent` / `container`).
    pub fn remove_node(&mut self, id: NodeId) -> Option<Node<N>> {
        let removed = self.nodes.remove(&id)?;
        for node in self.nodes.values_mut() {
            if let Some(summary) = &mut node.branch_summary {
                summary.targets.retain(|&target| target != id);
                if summary.parent == id || summary.targets.is_empty() {
                    node.branch_summary = None;
                }
            }
            if node.branch_parent == Some(id) {
                node.branch_parent = removed.branch_parent;
            }
            if node.container == Some(id) {
                node.container = removed.container;
            }
        }
        if let Some(parent) = removed.branch_parent {
            let invalid: Vec<_> = self
                .nodes
                .values()
                .filter_map(|node| {
                    let summary = node.branch_summary.as_ref()?;
                    (summary.parent == parent && !summary.valid_range(node.id, self))
                        .then_some(node.id)
                })
                .collect();
            for owner in invalid {
                self.nodes.get_mut(&owner).unwrap().branch_summary = None;
            }
        }
        let port_ids: BTreeSet<PortId> = self
            .ports
            .values()
            .filter(|port| port.node == id)
            .map(|port| port.id)
            .collect();
        self.ports.retain(|pid, _| !port_ids.contains(pid));
        self.edges.retain(|_, edge| {
            edge.source != id
                && edge.target != id
                && !edge
                    .source_anchor
                    .port_id()
                    .is_some_and(|p| port_ids.contains(&p))
                && !edge
                    .target_anchor
                    .port_id()
                    .is_some_and(|p| port_ids.contains(&p))
        });
        Some(removed)
    }

    /// Removes a port and any edges anchored to it.
    pub fn remove_port(&mut self, id: PortId) -> Option<Port<P>> {
        let removed = self.ports.remove(&id)?;
        self.edges.retain(|_, edge| {
            edge.source_anchor.port_id() != Some(id) && edge.target_anchor.port_id() != Some(id)
        });
        Some(removed)
    }

    /// Removes a single edge.
    pub fn remove_edge(&mut self, id: EdgeId) -> Option<Edge<E>> {
        self.edges.remove(&id)
    }

    /// Iterates all ports owned by a node.
    pub fn node_ports(&self, node: NodeId) -> impl Iterator<Item = &Port<P>> {
        self.ports.values().filter(move |port| port.node == node)
    }

    /// Looks up a node's port by its node-local string key.
    #[must_use]
    pub fn find_port(&self, node: NodeId, key: &str) -> Option<&Port<P>> {
        self.ports
            .values()
            .find(|port| port.node == node && port.key == key)
    }

    /// Validates structural, hierarchical, and numeric integrity of the graph.
    pub fn validate(&self) -> Result<(), Vec<GraphValidationError>> {
        let mut errors = Vec::new();
        let branch_cycles =
            cyclic_paths(self.nodes.iter().map(|(&id, n)| (id, n.hierarchy_parent())));
        let container_cycles = cyclic_paths(self.nodes.iter().map(|(&id, n)| (id, n.container)));

        for (&id, node) in &self.nodes {
            if node.id != id {
                errors.push(GraphValidationError::NodeIdMismatch {
                    key: id,
                    embedded: node.id,
                });
            }
            if !node.pos.is_finite() || !node.branch_offset.is_finite() {
                errors.push(GraphValidationError::NonFiniteNodePosition(id));
            }
            if !node.sizing.is_valid()
                || (node.pos.is_finite()
                    && valid_origin(node.origin)
                    && !node.sizing.fits_at(node.pos, node.origin))
            {
                errors.push(GraphValidationError::InvalidNodeSize(id));
            }
            if !valid_origin(node.origin) {
                errors.push(GraphValidationError::InvalidNodeOrigin(id));
            }
            if !node.extent.is_valid() {
                errors.push(GraphValidationError::InvalidNodeExtent(id));
            }
            if node.branch_connector.is_some_and(|style| !style.is_valid()) {
                errors.push(GraphValidationError::InvalidBranchConnector(id));
            }
            if let Some(summary) = &node.branch_summary
                && (node.branch_parent.is_some() || !summary.valid_range(id, self))
            {
                errors.push(GraphValidationError::InvalidBranchSummary(id));
            }
            if let Some(parent) = node.hierarchy_parent() {
                if parent == id {
                    errors.push(GraphValidationError::BranchCycle(id));
                } else if !self.nodes.contains_key(&parent) {
                    errors.push(GraphValidationError::MissingBranchParent { node: id, parent });
                } else if branch_cycles.contains(&id) {
                    errors.push(GraphValidationError::BranchCycle(id));
                }
            }
            if let Some(container) = node.container {
                if container == id {
                    errors.push(GraphValidationError::ContainerCycle(id));
                } else if !self.nodes.contains_key(&container) {
                    errors.push(GraphValidationError::MissingContainer {
                        node: id,
                        container,
                    });
                } else if container_cycles.contains(&id) {
                    errors.push(GraphValidationError::ContainerCycle(id));
                }
            }
        }

        let mut seen_port_keys: BTreeSet<(NodeId, &str)> = BTreeSet::new();
        for (&id, port) in &self.ports {
            if port.id != id {
                errors.push(GraphValidationError::PortIdMismatch {
                    key: id,
                    embedded: port.id,
                });
            }
            if !self.nodes.contains_key(&port.node) {
                errors.push(GraphValidationError::MissingPortOwner {
                    port: id,
                    node: port.node,
                });
            }
            if port.key.trim().is_empty() {
                errors.push(GraphValidationError::EmptyPortKey(id));
            } else if !seen_port_keys.insert((port.node, port.key.as_str())) {
                errors.push(GraphValidationError::DuplicatePortKey {
                    node: port.node,
                    key: port.key.clone(),
                });
            }
        }

        for (&id, edge) in &self.edges {
            if edge.id != id {
                errors.push(GraphValidationError::EdgeIdMismatch {
                    key: id,
                    embedded: edge.id,
                });
            }
            if !self.nodes.contains_key(&edge.source) {
                errors.push(GraphValidationError::MissingEdgeSourceNode {
                    edge: id,
                    node: edge.source,
                });
            }
            if !self.nodes.contains_key(&edge.target) {
                errors.push(GraphValidationError::MissingEdgeTargetNode {
                    edge: id,
                    node: edge.target,
                });
            }
            if !edge.source_anchor.is_valid() || !edge.target_anchor.is_valid() {
                errors.push(GraphValidationError::InvalidEdgeAnchor(id));
            }
            if let EdgeAnchor::Port(pid) = edge.source_anchor {
                match self.ports.get(&pid) {
                    None => errors.push(GraphValidationError::MissingEdgeSourcePort {
                        edge: id,
                        port: pid,
                    }),
                    Some(p) if p.node != edge.source => {
                        errors.push(GraphValidationError::EdgePortOwnerMismatch {
                            edge: id,
                            port: pid,
                            expected_node: edge.source,
                            actual_node: p.node,
                        });
                    }
                    Some(_) => {}
                }
            }
            if let EdgeAnchor::Port(pid) = edge.target_anchor {
                match self.ports.get(&pid) {
                    None => errors.push(GraphValidationError::MissingEdgeTargetPort {
                        edge: id,
                        port: pid,
                    }),
                    Some(p) if p.node != edge.target => {
                        errors.push(GraphValidationError::EdgePortOwnerMismatch {
                            edge: id,
                            port: pid,
                            expected_node: edge.target,
                            actual_node: p.node,
                        });
                    }
                    Some(_) => {}
                }
            }
            if let Some(width) = edge.interaction_width
                && (!width.is_finite() || width <= 0.0)
            {
                errors.push(GraphValidationError::InvalidEdgeInteractionWidth(id));
            }
            if !edge.route.is_valid() || edge.waypoints.iter().any(|p| !p.is_finite()) {
                errors.push(GraphValidationError::InvalidEdgeRoute(id));
            }
            if !edge.label_placement.is_valid()
                || !edge.extra_labels.iter().all(EdgeLabel::is_valid)
            {
                errors.push(GraphValidationError::InvalidEdgeLabelPlacement(id));
            }
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }
}

/// Resolve a positive node rectangle with a normalized fractional origin.
#[must_use]
pub fn node_bounds_checked(
    pos: CanvasPoint,
    size: CanvasSize,
    origin: (f32, f32),
) -> Option<CanvasRect> {
    if !origin.0.is_finite() || !origin.1.is_finite() {
        return None;
    }
    let rect = node_bounds(pos, normalized_origin(origin), size);
    rect.is_positive_finite().then_some(rect)
}

pub(crate) fn node_bounds(pos: CanvasPoint, origin: (f32, f32), size: CanvasSize) -> CanvasRect {
    CanvasRect::new(
        CanvasPoint::new(
            (f64::from(pos.x) - f64::from(size.width) * f64::from(origin.0)) as f32,
            (f64::from(pos.y) - f64::from(size.height) * f64::from(origin.1)) as f32,
        ),
        size,
    )
}

// Absent marks are unvisited. Propagate a cycle to every path leading into it,
// preserving the per-start diagnostics of independent ancestor walks.
fn cyclic_paths(
    parents: impl Iterator<Item = (NodeId, Option<NodeId>)>,
) -> rustc_hash::FxHashSet<NodeId> {
    use rustc_hash::{FxHashMap, FxHashSet};
    let parents: FxHashMap<_, _> = parents.collect();
    enum Mark {
        Visiting,
        Done,
    }
    let mut marks = FxHashMap::default();
    let mut path = Vec::new();
    let mut cyclic = FxHashSet::default();
    for &start in parents.keys() {
        let mut current = Some(start);
        while let Some(id) = current {
            if let Some(mark) = marks.get(&id) {
                if matches!(mark, Mark::Visiting) || cyclic.contains(&id) {
                    cyclic.extend(path.iter().copied());
                }
                break;
            }
            marks.insert(id, Mark::Visiting);
            path.push(id);
            current = parents.get(&id).copied().flatten();
        }
        for id in path.drain(..) {
            marks.insert(id, Mark::Done);
        }
    }
    cyclic
}

/// Structural or numeric integrity error reported by [`Graph::validate`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum GraphValidationError {
    #[error("node map key {key} does not match embedded node id {embedded}")]
    NodeIdMismatch { key: NodeId, embedded: NodeId },
    #[error("node {0} has non-finite position")]
    NonFiniteNodePosition(NodeId),
    #[error("node {0} has invalid sizing constraint")]
    InvalidNodeSize(NodeId),
    #[error("node {0} has invalid origin outside [0.0, 1.0]")]
    InvalidNodeOrigin(NodeId),
    #[error("node {0} has invalid extent constraint")]
    InvalidNodeExtent(NodeId),
    #[error("node {node} references missing branch parent {parent}")]
    MissingBranchParent { node: NodeId, parent: NodeId },
    #[error("invalid summary on node {0}")]
    InvalidBranchSummary(NodeId),
    #[error("invalid branch connector on node {0}")]
    InvalidBranchConnector(NodeId),
    #[error("node {0} participates in a hierarchy cycle")]
    BranchCycle(NodeId),
    #[error("node {node} references missing container {container}")]
    MissingContainer { node: NodeId, container: NodeId },
    #[error("node {0} participates in a container cycle")]
    ContainerCycle(NodeId),
    #[error("port map key {key} does not match embedded port id {embedded}")]
    PortIdMismatch { key: PortId, embedded: PortId },
    #[error("port {port} references missing owner node {node}")]
    MissingPortOwner { port: PortId, node: NodeId },
    #[error("port {0} has an empty key")]
    EmptyPortKey(PortId),
    #[error("node {node} has duplicate port key {key:?}")]
    DuplicatePortKey { node: NodeId, key: String },
    #[error("edge map key {key} does not match embedded edge id {embedded}")]
    EdgeIdMismatch { key: EdgeId, embedded: EdgeId },
    #[error("edge {edge} references missing source node {node}")]
    MissingEdgeSourceNode { edge: EdgeId, node: NodeId },
    #[error("edge {edge} references missing target node {node}")]
    MissingEdgeTargetNode { edge: EdgeId, node: NodeId },
    #[error("edge {edge} references missing source port {port}")]
    MissingEdgeSourcePort { edge: EdgeId, port: PortId },
    #[error("edge {edge} references missing target port {port}")]
    MissingEdgeTargetPort { edge: EdgeId, port: PortId },
    #[error(
        "edge {edge} port {port} belongs to node {actual_node} instead of expected node {expected_node}"
    )]
    EdgePortOwnerMismatch {
        edge: EdgeId,
        port: PortId,
        expected_node: NodeId,
        actual_node: NodeId,
    },
    #[error("edge {0} has invalid anchor parameters")]
    InvalidEdgeAnchor(EdgeId),
    #[error("edge {0} has invalid interaction width")]
    InvalidEdgeInteractionWidth(EdgeId),
    #[error("edge {0} has invalid route or waypoint parameters")]
    InvalidEdgeRoute(EdgeId),
    #[error("edge {0} has invalid label placement")]
    InvalidEdgeLabelPlacement(EdgeId),
}

#[must_use]
pub fn valid_origin(origin: (f32, f32)) -> bool {
    origin.0.is_finite()
        && origin.1.is_finite()
        && (0.0..=1.0).contains(&origin.0)
        && (0.0..=1.0).contains(&origin.1)
}

#[must_use]
pub fn normalized_origin(origin: (f32, f32)) -> (f32, f32) {
    (
        if origin.0.is_finite() {
            origin.0.clamp(0.0, 1.0)
        } else {
            0.0
        },
        if origin.1.is_finite() {
            origin.1.clamp(0.0, 1.0)
        } else {
            0.0
        },
    )
}
