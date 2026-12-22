use crate::model::{EdgeKind, EdgeMarkerKind, NodeSizing};
use crate::view::NodeEmphasis;
use crate::{
    CanvasPoint, CanvasSize, CanvasView, EdgeEndpoint, EdgeId, EdgePath, HandlePosition, NodeId,
    PortId, ResizeHandle, ViewPoint, ViewRect, ViewSize, ViewportTransform,
};

use super::NodeLod;

/// Z-order layer for host-supplied world-space custom canvas drawing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CanvasPaintLayer {
    /// After the built-in background and grid, before backdrop containers (`z_index < 0`).
    BehindBackdrop,
    /// After backdrop containers, before edges and foreground nodes.
    AboveBackdrop,
    /// After foreground nodes and edge labels, before interaction overlays and minimap.
    AboveForeground,
}

/// The topmost canvas target, in visual layer order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CanvasHitTarget {
    Port(PortId),
    ForegroundNode(NodeId),
    Edge(EdgeId),
    StructuralBranch(NodeId),
    BackdropNode(NodeId),
    Background,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeLayer {
    Backdrop,
    Foreground,
    MeasureOnly,
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct NodeLayoutItem {
    pub id: NodeId,
    pub layer: NodeLayer,
    pub lod: NodeLod,
    pub pos: CanvasPoint,
    pub canonical_pos: CanvasPoint,
    pub origin: (f32, f32),
    pub sizing: NodeSizing,
    pub explicit_size: Option<CanvasSize>,
    pub known_size: CanvasSize,
    pub screen_top_left: ViewPoint,
    pub screen_size: ViewSize,
    pub z_index: i32,
    pub selected: bool,
    pub hovered: bool,
    pub resizable: bool,
    /// Whether this item is showing an active resize preview.
    pub resizing: bool,
    /// Whether this item is showing an in-flight visual size animation from [`crate::LayoutAnimator`].
    pub animating_size: bool,
    pub zoom_measurement_frozen: bool,
    /// Whether this item is translated by an active drag or layout animation.
    pub moving: bool,
    pub is_container: bool,
    pub collapsed: bool,
    pub collapsed_descendant_count: usize,
    pub container_collapsed: bool,
    pub collapsed_member_count: usize,
    pub has_branch_children: bool,
    pub has_structural_underline: bool,
    pub can_drag: bool,
    pub can_resize: bool,
    pub locked: bool,
    pub muted: bool,
    pub is_focus_root: bool,
    pub emphasis: NodeEmphasis,
    pub hover_progress: f32,
    pub emphasis_dim: f32,
    pub drag_elevation: f32,
    pub hover_handle_progress: f32,
}

impl NodeLayoutItem {
    #[must_use]
    pub fn screen_rect(&self) -> ViewRect {
        ViewRect::new(self.screen_top_left, self.screen_size)
    }

    /// Returns whether this item should render full semantic card detail (`NodeLod::Full`).
    ///
    /// Use this predicate for choosing rich card rendering rather than
    /// [`Self::accepts_canonical_measurement`], which also excludes animating/moving cards.
    #[must_use]
    pub const fn shows_full_detail(&self) -> bool {
        matches!(self.lod, NodeLod::Full)
    }

    /// Returns whether host adornments (such as fold badges and hover tooltips) remain visible
    /// and interactive on this item.
    #[must_use]
    pub const fn accepts_adornments(&self) -> bool {
        matches!(self.lod, NodeLod::Full) && !self.resizing
    }

    /// Returns whether this item is eligible to report canonical (`Full`, resting) measurements.
    #[must_use]
    pub const fn accepts_canonical_measurement(&self) -> bool {
        matches!(self.lod, NodeLod::Full)
            && !self.resizing
            && !self.animating_size
            && !self.zoom_measurement_frozen
            && !self.moving
            && !self.container_collapsed
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct ResizeHandleItem {
    /// For a group handle, identifies the first resizable member of the selection.
    pub node: NodeId,
    pub handle: ResizeHandle,
    pub screen_pos: ViewPoint,
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct EdgeLabelItem {
    pub label_index: usize,
    pub canvas_pos: CanvasPoint,
    pub tangent: CanvasPoint,
    pub kind: EdgeKind,
    pub edge: EdgeId,
    pub screen_pos: ViewPoint,
    pub selected: bool,
    pub hovered: bool,
    pub proxied: bool,
    pub has_bend_handle: bool,
    pub emphasis: NodeEmphasis,
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct BendHandleItem {
    pub edge: EdgeId,
    pub screen_pos: ViewPoint,
    pub has_custom_center: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct ReconnectKnobItem {
    pub edge: EdgeId,
    pub endpoint: EdgeEndpoint,
    pub screen_pos: ViewPoint,
}

/// Phase A. Compute before mounting nodes and screen-space elements.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct RenderLayoutPlan {
    pub viewport: ViewportTransform,
    /// Viewport dimensions used when collecting visible nodes and `visible_edges`.
    pub viewport_size: ViewSize,
    pub lod: NodeLod,
    pub overview_mode: bool,
    pub backdrop_nodes: Vec<NodeLayoutItem>,
    pub foreground_nodes: Vec<NodeLayoutItem>,
    pub measure_only_nodes: Vec<NodeLayoutItem>,
    /// Visible edge candidates collected during Phase A so Phase B can reuse them on the same
    /// frame without re-querying the edge spatial index.
    pub visible_edges: Vec<EdgeId>,
    pub resize_handles: Vec<ResizeHandleItem>,
    pub group_resize_bounds: Option<ViewRect>,
    pub group_resize_handles: Vec<ResizeHandleItem>,
    pub edge_labels: Vec<EdgeLabelItem>,
    pub bend_handles: Vec<BendHandleItem>,
    pub reconnect_knobs: Vec<ReconnectKnobItem>,
    /// Screen-space union of selected cards intersecting the viewport at rest.
    pub selection_screen_bounds: Option<ViewRect>,
    /// Screen-space geometric midpoint of the hovered, visible, non-proxied edge at rest.
    pub hovered_edge_midpoint: Option<(EdgeId, ViewPoint)>,
}

impl RenderLayoutPlan {
    #[must_use]
    pub fn has_edge_chrome(&self) -> bool {
        !self.edge_labels.is_empty()
            || !self.bend_handles.is_empty()
            || !self.reconnect_knobs.is_empty()
    }
}

/// A stationary path is borrowed from the frame's view cache when painted.
#[derive(Debug, Clone, PartialEq)]
pub enum EdgePathRef {
    Cached(EdgeId),
    /// Cached branch paths have a separate identity and storage from authored paths.
    Structural(NodeId),
    Dynamic(EdgePath),
}

impl EdgePathRef {
    #[must_use]
    pub fn path<'a>(&'a self, view: &'a CanvasView) -> Option<&'a EdgePath> {
        match self {
            Self::Cached(edge) => view.edge_route(*edge).map(|route| &route.path),
            Self::Structural(child) => view.structural_route(*child).map(|route| &route.path),
            Self::Dynamic(path) => Some(path),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct EdgePaintItem {
    pub has_fork_trunk: bool,
    pub view_edge: crate::ViewEdgeId,
    pub source: NodeId,
    pub target: NodeId,
    pub effective_source: NodeId,
    pub effective_target: NodeId,
    pub branch_depth: u16,
    pub root_branch: Option<NodeId>,
    /// Source side of the resolved route, including live geometry overrides.
    pub source_side: HandlePosition,
    pub kind: EdgeKind,
    pub proxied: bool,
    pub selected: bool,
    pub hovered: bool,
    pub emphasis: NodeEmphasis,
    pub source_marker: EdgeMarkerKind,
    pub simplified_lod: bool,
    pub hide_markers: bool,
    pub lod_opacity: f32,
    pub target_marker: EdgeMarkerKind,
    pub target_marker_backoff_px: f32,
    pub path: EdgePathRef,
    pub hover_progress: f32,
    pub emphasis_dim: f32,
    pub crossing_gaps: Vec<EdgeCrossingGap>,
}

impl EdgePaintItem {
    #[must_use]
    pub const fn authored_edge(&self) -> Option<EdgeId> {
        match self.view_edge {
            crate::ViewEdgeId::Authored(id) => Some(id),
            crate::ViewEdgeId::Structural(_) => None,
        }
    }

    /// Derived items have no graph edge row. Use view_edge for identity and source/target for styling.
    #[must_use]
    pub const fn is_derived_structural(&self) -> bool {
        matches!(self.view_edge, crate::ViewEdgeId::Structural(_))
    }
}

/// Paint once behind the interactive branches. A trunk is never a hit or cut target.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct ForkTrunkPaintItem {
    pub parent: NodeId,
    pub side: HandlePosition,
    pub start: CanvasPoint,
    pub end: CanvasPoint,
}

#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct SummaryBracketPaintItem {
    pub summary_node: NodeId,
    pub parent: NodeId,
    pub side: HandlePosition,
    pub branch_depth: u16,
    pub root_branch: Option<NodeId>,
    pub selected: bool,
    pub hovered: bool,
    pub emphasis: NodeEmphasis,
    pub path: EdgePath,
}

impl SummaryBracketPaintItem {
    #[must_use]
    pub const fn is_elevated(&self) -> bool {
        self.selected
            || self.hovered
            || matches!(
                self.emphasis,
                NodeEmphasis::Highlighted | NodeEmphasis::Primary
            )
    }

    pub fn new(summary_node: NodeId, parent: NodeId, side: HandlePosition, path: EdgePath) -> Self {
        Self {
            summary_node,
            parent,
            side,
            path,
            branch_depth: 0,
            root_branch: None,
            selected: false,
            hovered: false,
            emphasis: NodeEmphasis::Normal,
        }
    }
}

/// Phase B. Build after flushing measurements and use with the same frame's view cache.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct EdgePaintPlan {
    pub summary_brackets: Vec<SummaryBracketPaintItem>,
    pub fork_trunks: Vec<ForkTrunkPaintItem>,
    pub resting_edges: Vec<EdgePaintItem>,
    pub elevated_edges: Vec<EdgePaintItem>,
}

/// Why a previously painted item is leaving the live scene.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ExitGhostReason {
    BranchFold,
    ContainerFold,
    FocusHoist,
    Deleted,
}

/// Paint-only snapshot. Screen geometry is reprojected each frame.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct ExitingNodeItem {
    pub id: NodeId,
    pub reason: ExitGhostReason,
    pub is_container: bool,
    pub canvas_rect: crate::CanvasRect,
    pub screen_top_left: ViewPoint,
    pub screen_size: ViewSize,
    pub opacity: f32,
    pub scale: f32,
    pub branch_depth: u16,
    pub root_branch: Option<NodeId>,
}

/// An owned canvas-space path that never participates in hit testing.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct ExitingEdgeItem {
    pub view_edge: crate::ViewEdgeId,
    pub reason: ExitGhostReason,
    pub kind: EdgeKind,
    pub path: EdgePath,
    pub opacity: f32,
    pub branch_depth: u16,
    pub root_branch: Option<NodeId>,
}

/// A screen-space interruption centered on the lower route's normalized arc length.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct EdgeCrossingGap {
    pub center_canvas: CanvasPoint,
    pub arc_fraction: f32,
    pub width_px: f32,
}
impl EdgeCrossingGap {
    #[must_use]
    pub const fn new(center_canvas: CanvasPoint, arc_fraction: f32, width_px: f32) -> Self {
        Self {
            center_canvas,
            arc_fraction,
            width_px,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct OffscreenIndicatorItem {
    /// Canonical paint and hit bounds in logical pixels.
    pub screen_rect: ViewRect,
    pub screen_pos: ViewPoint,
    pub direction: ViewPoint,
    pub count: usize,
    pub includes_selected: bool,
    pub representative: NodeId,
}
