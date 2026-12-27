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
    pub is_summary: bool,
    /// Document depth including summary nodes, absent for standalone cards.
    pub hierarchy_depth: Option<u16>,
    /// A canonical measurement or authored fixed size is available on both axes.
    pub measured: bool,
    /// Zero for a tree root or summary, absent for standalone cards.
    pub branch_depth: Option<u16>,
    /// First branch below the tree root, when available.
    pub root_branch: Option<NodeId>,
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
    pub const fn fold_badge_count(&self) -> Option<usize> {
        if self.collapsed {
            Some(self.collapsed_descendant_count)
        } else if self.has_branch_children {
            Some(0)
        } else {
            None
        }
    }

    pub fn resolve_screen_rect_for_measured_size(&self, size: ViewSize) -> ViewRect {
        if !size.is_positive_finite() || !self.accepts_canonical_measurement() {
            return self.screen_rect();
        }
        ViewRect::new(
            ViewPoint::new(
                self.screen_top_left.x + (self.screen_size.width - size.width) * self.origin.0,
                self.screen_top_left.y + (self.screen_size.height - size.height) * self.origin.1,
            ),
            size,
        )
    }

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

    /// Scales a canvas-space length into logical screen pixels at `zoom`.
    /// Non-finite inputs or non-positive zoom return `0.0`.
    #[must_use]
    pub fn scale_px(&self, canvas_px: f32, zoom: f32) -> f32 {
        if !canvas_px.is_finite() || !zoom.is_finite() || zoom <= 0.0 {
            return 0.0;
        }
        let scaled = canvas_px * zoom;
        if scaled.is_finite() { scaled } else { 0.0 }
    }

    /// Scales a canvas-space length into logical screen pixels at `zoom`, clamped to
    /// `[min_px, max_px]`. Non-finite bounds fall back safely (`min_px -> 0.0`,
    /// `max_px -> f32::MAX`), and `max_px < min_px` clamps to `min_px`.
    #[must_use]
    pub fn scale_clamped(&self, canvas_px: f32, zoom: f32, min_px: f32, max_px: f32) -> f32 {
        crate::semantic_zoom_size(canvas_px, zoom, min_px, max_px)
    }

    /// Scales a logical font size into screen pixels clamped to `[min_px, max_px]`.
    #[must_use]
    pub fn font_px(&self, base_px: f32, zoom: f32, min_px: f32, max_px: f32) -> f32 {
        self.scale_clamped(base_px, zoom, min_px, max_px)
    }

    /// Rounds `zoom` to the nearest positive multiple of `step` (at least `step`).
    /// Invalid `step` leaves `zoom` unchanged; invalid `zoom` falls back to `1.0`.
    #[must_use]
    pub fn quantized_zoom(&self, zoom: f32, step: f32) -> f32 {
        if !zoom.is_finite() || zoom <= 0.0 {
            return 1.0;
        }
        if !step.is_finite() || step <= 0.0 {
            return zoom;
        }
        let quantized =
            ((f64::from(zoom) / f64::from(step)).round().max(1.0) * f64::from(step)) as f32;
        if quantized.is_finite() && quantized > 0.0 {
            quantized
        } else {
            zoom
        }
    }

    /// Returns whether the card's current screen bounds are at least `(min_w, min_h)` logical
    /// pixels. Non-finite dimensions return `false`.
    #[must_use]
    pub fn fits_screen_px(&self, min_w: f32, min_h: f32) -> bool {
        min_w.is_finite()
            && min_h.is_finite()
            && self.screen_size.width.is_finite()
            && self.screen_size.height.is_finite()
            && self.screen_size.width >= min_w
            && self.screen_size.height >= min_h
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct ResizeHandleItem {
    /// Paint-only hover intensity in the unit interval.
    pub hover_progress: f32,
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
    /// Paint-only hover intensity in the unit interval.
    pub hover_progress: f32,
    pub edge: EdgeId,
    pub screen_pos: ViewPoint,
    pub has_custom_center: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct ReconnectKnobItem {
    /// Paint-only hover intensity in the unit interval.
    pub hover_progress: f32,
    pub edge: EdgeId,
    pub endpoint: EdgeEndpoint,
    pub screen_pos: ViewPoint,
    pub(crate) group: Option<TrunkGroupKey>,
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
    pub(crate) resize_bands: Vec<(crate::CanvasPart, ViewRect)>,
    pub group_resize_bounds: Option<ViewRect>,
    pub group_resize_handles: Vec<ResizeHandleItem>,
    pub edge_labels: Vec<EdgeLabelItem>,
    pub bend_handles: Vec<BendHandleItem>,
    pub reconnect_knobs: Vec<ReconnectKnobItem>,
    /// Screen-space union of selected cards intersecting the viewport at rest.
    pub selection_screen_bounds: Option<ViewRect>,
    /// Screen-space geometric midpoint of the hovered, visible, non-proxied edge at rest.
    pub hovered_edge_midpoint: Option<(EdgeId, ViewPoint)>,
    pub hovered_edge_tangent: Option<ViewPoint>,
}

impl RenderLayoutPlan {
    #[must_use]
    pub fn has_edge_chrome(&self) -> bool {
        !self.edge_labels.is_empty()
            || !self.bend_handles.is_empty()
            || !self.reconnect_knobs.is_empty()
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ArenaSpan {
    start: u32,
    len: u32,
}
impl ArenaSpan {
    pub(super) fn append<T: Copy>(out: &mut Vec<T>, data: &[T]) -> Self {
        let start = u32::try_from(out.len()).expect("arena offset exceeds u32");
        let len = u32::try_from(data.len()).expect("arena length exceeds u32");
        start.checked_add(len).expect("arena exceeds u32");
        out.extend_from_slice(data);
        Self { start, len }
    }
    pub(super) fn get<T>(self, pool: &[T]) -> Option<&[T]> {
        pool.get(self.start as usize..self.start.checked_add(self.len)? as usize)
    }
    pub(super) fn push<T: Copy>(&mut self, out: &mut Vec<T>, value: T) {
        let next = Self::append(out, &[value]);
        if self.len == 0 {
            *self = next
        } else {
            debug_assert_eq!(self.start + self.len, next.start);
            self.len += 1;
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgePathView<'a> {
    pub commands: &'a [crate::PathCommand],
    pub label: crate::EdgePathLabel,
}
impl EdgePathView<'_> {
    pub fn to_owned(self) -> EdgePath {
        EdgePath {
            commands: self.commands.to_vec(),
            label: self.label,
        }
    }

    /// Analytic unit source-to-target tangent at the path's start endpoint without cloning.
    #[must_use]
    pub fn source_tangent(&self) -> Option<CanvasPoint> {
        crate::routing::commands_source_tangent(self.commands)
    }

    /// Analytic unit source-to-target tangent at the path's end endpoint without cloning.
    #[must_use]
    pub fn target_tangent(&self) -> Option<CanvasPoint> {
        crate::routing::commands_target_tangent(self.commands)
    }

    /// Conservative canvas-space bounding box of all command control points without cloning.
    #[must_use]
    pub fn conservative_bounds(&self) -> Option<crate::CanvasRect> {
        crate::routing::commands_conservative_bounds(self.commands)
    }
}
impl<'a> From<&'a EdgePath> for EdgePathView<'a> {
    fn from(p: &'a EdgePath) -> Self {
        Self {
            commands: &p.commands,
            label: p.label,
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DynamicPath {
    generation: u64,
    commands: ArenaSpan,
    query: ArenaSpan,
    label: crate::EdgePathLabel,
}
impl DynamicPath {
    pub(crate) fn resolve(
        self,
        generation: u64,
        commands: &[crate::PathCommand],
    ) -> Option<EdgePathView<'_>> {
        if self.generation != generation {
            return None;
        }
        Some(EdgePathView {
            commands: self.commands.get(commands)?,
            label: self.label,
        })
    }
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EdgePathRef {
    Cached(EdgeId),
    Structural(NodeId),
    Dynamic(DynamicPath),
}
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct EdgePaintItem {
    pub(crate) generation: u64,
    pub trunk_group: Option<TrunkGroupKey>,
    pub trunk_taper_ratio: f32,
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
    pub source_marker_backoff_px: f32,
    pub target_marker_backoff_px: f32,
    pub path: EdgePathRef,
    pub hover_progress: f32,
    pub emphasis_dim: f32,
    pub(crate) crossing_gaps: ArenaSpan,
    pub(crate) paint: EdgePaintGeometry,
}

/// Resolved paint geometry. The segment span belongs to the current plan generation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgePaintGeometry {
    pub target_side: HandlePosition,
    pub has_underline_segment: bool,
    pub(super) segments: ArenaSpan,
}

impl Default for EdgePaintGeometry {
    fn default() -> Self {
        Self {
            target_side: HandlePosition::Left,
            has_underline_segment: false,
            segments: ArenaSpan::default(),
        }
    }
}

impl std::ops::Deref for EdgePaintItem {
    type Target = EdgePaintGeometry;
    fn deref(&self) -> &Self::Target {
        &self.paint
    }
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
pub struct SharedTrunkPaintItem {
    pub parent_branch_depth: Option<u16>,
    pub parent_is_summary: bool,
    pub root_branch: Option<NodeId>,
    pub group: TrunkGroupKey,
    pub geometry: TrunkGeometryKind,
    pub kind: EdgeKind,
    pub stem_taper_ratio: f32,
    pub source_marker: EdgeMarkerKind,
    pub source_marker_backoff_px: f32,
    pub member_count: u32,
    pub all_dimmed: bool,
    pub all_simplified: bool,
    pub(crate) stem_length: f32,
    pub hide_markers: bool,
    pub lod_opacity: f32,
    pub(super) generation: u64,
    pub(super) commands: ArenaSpan,
    pub(super) crossing_gaps: ArenaSpan,
}
impl SharedTrunkPaintItem {
    #[must_use]
    pub const fn is_root_trunk(&self) -> bool {
        matches!(self.kind, EdgeKind::Structural)
            && !self.parent_is_summary
            && matches!(self.parent_branch_depth, Some(0))
            && self.root_branch.is_none()
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TrunkGeometryKind {
    OrthogonalFork { junction: CanvasPoint },
    ContinuousPath,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TrunkFamily {
    ForkSpine,
    OrganicTrunk,
    OutlineRail,
}
/// Quantization is only a bucket hint. Confirm exact geometry even within one bucket.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TrunkGroupKey {
    pub parent: NodeId,
    pub side: HandlePosition,
    pub family: TrunkFamily,
    pub source_port: Option<crate::PortId>,
    pub quantized_anchor: [i64; 2],
    pub(crate) geometry: [u32; 5],
}

#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct SummaryBracketPaintItem {
    pub shape: crate::SummaryBracketShape,
    pub hover_progress: f32,
    pub emphasis_dim: f32,
    pub summary_node: NodeId,
    pub parent: NodeId,
    pub side: HandlePosition,
    pub branch_depth: u16,
    pub root_branch: Option<NodeId>,
    pub selected: bool,
    pub hovered: bool,
    pub emphasis: NodeEmphasis,
    path: BracketPath,
}
#[derive(Debug, Clone, PartialEq)]
enum BracketPath {
    Owned(EdgePath),
    Arena {
        generation: u64,
        commands: ArenaSpan,
        label: crate::EdgePathLabel,
    },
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
            hover_progress: 0.,
            emphasis_dim: 0.,
            summary_node,
            shape: Default::default(),
            parent,
            side,
            path: BracketPath::Owned(path),
            branch_depth: 0,
            root_branch: None,
            selected: false,
            hovered: false,
            emphasis: NodeEmphasis::Normal,
        }
    }
}

/// Phase B. Build after flushing measurements and use with the same frame's view cache.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct EdgePaintPlan {
    pub edge_crossings: crate::EdgeCrossingPolicy,
    pub(super) scratch: super::edge_paint::EdgePaintScratch,
    pub(crate) generation: u64,
    pub(crate) dynamic_commands: std::sync::Arc<Vec<crate::PathCommand>>,
    pub(super) dynamic_query_segments: Vec<crate::EdgePathSegment>,
    pub(super) dynamic_paint_segments: Vec<crate::EdgePathSegment>,
    pub(super) crossing_gaps: Vec<EdgeCrossingGap>,
    pub(super) bracket_commands: Vec<crate::PathCommand>,

    pub summary_brackets: Vec<SummaryBracketPaintItem>,
    pub shared_trunks: Vec<SharedTrunkPaintItem>,
    pub(super) trunk_commands: Vec<crate::PathCommand>,
    pub(super) trunk_crossings: Vec<EdgeCrossingGap>,
    pub resting_edges: Vec<EdgePaintItem>,
    pub elevated_edges: Vec<EdgePaintItem>,
}

// Generations guard lookups, but independent builds can have identical paint content.
impl PartialEq for EdgePaintPlan {
    fn eq(&self, other: &Self) -> bool {
        let normalize_bracket = |item: &SummaryBracketPaintItem| {
            let mut copy = item.clone();
            if let BracketPath::Arena { generation, .. } = &mut copy.path {
                *generation = 0;
            }
            copy
        };
        let normalize = |item: &EdgePaintItem| {
            let mut copy = *item;
            copy.generation = 0;
            if let EdgePathRef::Dynamic(p) = &mut copy.path {
                p.generation = 0
            }
            copy
        };
        self.edge_crossings == other.edge_crossings
            && self
                .resting_edges
                .iter()
                .map(normalize)
                .eq(other.resting_edges.iter().map(normalize))
            && self
                .elevated_edges
                .iter()
                .map(normalize)
                .eq(other.elevated_edges.iter().map(normalize))
            && self
                .shared_trunks
                .iter()
                .copied()
                .map(|mut t| {
                    t.generation = 0;
                    t
                })
                .eq(other.shared_trunks.iter().copied().map(|mut t| {
                    t.generation = 0;
                    t
                }))
            && self.trunk_commands == other.trunk_commands
            && self.trunk_crossings == other.trunk_crossings
            && self
                .summary_brackets
                .iter()
                .map(normalize_bracket)
                .eq(other.summary_brackets.iter().map(normalize_bracket))
            && self.crossing_gaps == other.crossing_gaps
            && self.dynamic_commands == other.dynamic_commands
            && self.dynamic_query_segments == other.dynamic_query_segments
            && self.dynamic_paint_segments == other.dynamic_paint_segments
            && self.bracket_commands == other.bracket_commands
    }
}
impl EdgePaintPlan {
    pub fn trunk_commands(&self, item: &SharedTrunkPaintItem) -> Option<&[crate::PathCommand]> {
        if item.generation != self.generation {
            return None;
        }
        item.commands.get(&self.trunk_commands)
    }
    pub fn trunk_crossing_gaps(&self, item: &SharedTrunkPaintItem) -> &[EdgeCrossingGap] {
        if item.generation != self.generation {
            return &[];
        }
        item.crossing_gaps
            .get(&self.trunk_crossings)
            .unwrap_or_default()
    }
    pub fn bracket_path<'a>(
        &'a self,
        item: &'a SummaryBracketPaintItem,
    ) -> Option<EdgePathView<'a>> {
        match &item.path {
            BracketPath::Owned(path) => Some(path.into()),
            BracketPath::Arena {
                generation,
                commands,
                label,
            } if *generation == self.generation => Some(EdgePathView {
                commands: commands.get(&self.bracket_commands)?,
                label: *label,
            }),
            _ => None,
        }
    }
    pub(crate) fn push_bracket(
        &mut self,
        summary_node: NodeId,
        parent: NodeId,
        side: HandlePosition,
        path: &EdgePath,
    ) -> &mut SummaryBracketPaintItem {
        let path = BracketPath::Arena {
            generation: self.generation,
            commands: ArenaSpan::append(&mut self.bracket_commands, &path.commands),
            label: path.label,
        };
        self.summary_brackets.push(SummaryBracketPaintItem {
            summary_node,
            shape: Default::default(),
            parent,
            side,
            path,
            hover_progress: 0.,
            emphasis_dim: 0.,
            branch_depth: 0,
            root_branch: None,
            selected: false,
            hovered: false,
            emphasis: NodeEmphasis::Normal,
        });
        self.summary_brackets.last_mut().unwrap()
    }
    pub(crate) fn arena_capacity(&self) -> usize {
        self.dynamic_commands.capacity()
            + self.dynamic_paint_segments.capacity()
            + self.dynamic_query_segments.capacity()
            + self.crossing_gaps.capacity()
            + self.bracket_commands.capacity()
            + self.trunk_commands.capacity()
            + self.trunk_crossings.capacity()
            + self.shared_trunks.capacity()
            + self.resting_edges.capacity()
            + self.elevated_edges.capacity()
    }
    pub fn generation(&self) -> u64 {
        self.generation
    }
    pub fn path<'a>(
        &'a self,
        item: &EdgePaintItem,
        view: &'a CanvasView,
    ) -> Option<EdgePathView<'a>> {
        if item.generation != self.generation {
            return None;
        }
        match item.path {
            EdgePathRef::Cached(e) => Some((&view.edge_route(e)?.path).into()),
            EdgePathRef::Structural(n) => Some((&view.structural_route(n)?.path).into()),
            EdgePathRef::Dynamic(p) => p.resolve(self.generation, &self.dynamic_commands),
        }
    }
    pub fn paint_commands<'a>(
        &'a self,
        item: &EdgePaintItem,
        view: &'a CanvasView,
    ) -> Option<&'a [crate::PathCommand]> {
        Some(self.path(item, view)?.commands)
    }
    pub fn query_segments<'a>(
        &'a self,
        item: &EdgePaintItem,
        view: &'a CanvasView,
    ) -> Option<&'a [crate::EdgePathSegment]> {
        if item.generation != self.generation {
            return None;
        }
        match item.path {
            EdgePathRef::Cached(e) => Some(&view.edge_route(e)?.flattened.segments),
            EdgePathRef::Structural(n) => Some(&view.structural_route(n)?.flattened.segments),
            EdgePathRef::Dynamic(p) if p.generation == self.generation => {
                p.query.get(&self.dynamic_query_segments)
            }
            _ => None,
        }
    }
    /// Screen-precision segments in canvas coordinates, including decorative underlines.
    pub fn paint_segments<'a>(
        &'a self,
        item: &EdgePaintItem,
        _view: &CanvasView,
    ) -> Option<&'a [crate::EdgePathSegment]> {
        self.paint_span(item)
    }
    pub(crate) fn paint_span(&self, item: &EdgePaintItem) -> Option<&[crate::EdgePathSegment]> {
        if item.generation != self.generation {
            return None;
        }
        item.paint.segments.get(&self.dynamic_paint_segments)
    }
    pub fn crossing_gaps(&self, item: &EdgePaintItem) -> &[EdgeCrossingGap] {
        if item.generation != self.generation {
            return &[];
        }
        item.crossing_gaps
            .get(&self.crossing_gaps)
            .unwrap_or_default()
    }
    pub(crate) fn dynamic(
        &mut self,
        path: &EdgePath,
        query: &[crate::EdgePathSegment],
    ) -> EdgePathRef {
        let commands = std::sync::Arc::make_mut(&mut self.dynamic_commands);
        EdgePathRef::Dynamic(DynamicPath {
            generation: self.generation,
            label: path.label,
            commands: ArenaSpan::append(commands, &path.commands),
            query: ArenaSpan::append(&mut self.dynamic_query_segments, query),
        })
    }
    /// Copy cached paths into this generation, leaving unresolved references available for retry.
    /// Returns true once all paths are independent of the view.
    pub fn detach(&mut self, view: &CanvasView) -> bool {
        let mut complete = true;
        for i in 0..self.resting_edges.len() + self.elevated_edges.len() {
            let n = self.resting_edges.len();
            let item = if i < n {
                self.resting_edges[i]
            } else {
                self.elevated_edges[i - n]
            };
            if item.generation != self.generation {
                complete = false;
                continue;
            }
            let path = match item.path {
                EdgePathRef::Cached(e) => view
                    .edge_route(e)
                    .map(|r| self.dynamic(&r.path, &r.flattened.segments)),
                EdgePathRef::Structural(n) => view
                    .structural_route(n)
                    .map(|r| self.dynamic(&r.path, &r.flattened.segments)),
                EdgePathRef::Dynamic(_) => continue,
            };
            if let Some(path) = path {
                if i < n {
                    self.resting_edges[i].path = path;
                } else {
                    self.elevated_edges[i - n].path = path;
                }
            } else {
                complete = false;
            }
        }
        complete
    }

    /// Resolve an arena-backed path without consulting a live view.
    pub fn path_detached(&self, item: &EdgePaintItem) -> Option<EdgePathView<'_>> {
        if item.generation != self.generation {
            return None;
        }
        let EdgePathRef::Dynamic(path) = item.path else {
            return None;
        };
        path.resolve(self.generation, &self.dynamic_commands)
    }

    /// The final decorative line is excluded from interactive query geometry.
    pub fn structural_underline_segment(
        &self,
        item: &EdgePaintItem,
        view: &CanvasView,
    ) -> Option<(CanvasPoint, CanvasPoint)> {
        use crate::PathCommand::{CubicTo, LineTo, MoveTo};
        if !item.has_underline_segment {
            return None;
        }
        let [.., previous, LineTo(end)] = self.paint_commands(item, view)? else {
            return None;
        };
        let (MoveTo(start) | LineTo(start) | CubicTo { to: start, .. }) = previous;
        Some((*start, *end))
    }

    /// Bottom to top. Both bracket variants index the same summary bracket collection.
    pub fn draw_order(&self) -> impl Iterator<Item = crate::EdgePaintOrderItem> + '_ {
        use crate::EdgePaintOrderItem::*;
        let brackets = |elevated| {
            self.summary_brackets
                .iter()
                .enumerate()
                .filter_map(move |(i, item)| (item.is_elevated() == elevated).then_some(i))
        };
        (0..self.shared_trunks.len())
            .map(SharedTrunk)
            .chain((0..self.resting_edges.len()).map(RestingEdge))
            .chain(brackets(false).map(RestingBracket))
            .chain((0..self.elevated_edges.len()).map(ElevatedEdge))
            .chain(brackets(true).map(ElevatedBracket))
    }
    pub fn clear(&mut self) {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        self.edge_crossings = crate::EdgeCrossingPolicy::Off;
        self.generation = NEXT.fetch_add(1, Ordering::Relaxed);
        self.dynamic_query_segments.clear();
        self.dynamic_paint_segments.clear();
        self.crossing_gaps.clear();
        self.bracket_commands.clear();
        if let Some(c) = std::sync::Arc::get_mut(&mut self.dynamic_commands) {
            c.clear()
        } else {
            self.dynamic_commands = Default::default()
        }
        self.summary_brackets.clear();
        self.resting_edges.clear();
        self.elevated_edges.clear();
        self.shared_trunks.clear();
        self.trunk_commands.clear();
        self.trunk_crossings.clear();
    }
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

impl ExitingNodeItem {
    pub fn scaled_screen_rect(&self) -> ViewRect {
        let s = ViewSize::new(
            self.screen_size.width * self.scale,
            self.screen_size.height * self.scale,
        );
        ViewRect::new(
            ViewPoint::new(
                self.screen_top_left.x + (self.screen_size.width - s.width) * 0.5,
                self.screen_top_left.y + (self.screen_size.height - s.height) * 0.5,
            ),
            s,
        )
    }
}
/// An owned canvas-space path that never participates in hit testing.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct ExitingEdgeItem {
    pub trunk_group: Option<TrunkGroupKey>,
    pub view_edge: crate::ViewEdgeId,
    pub reason: ExitGhostReason,
    pub kind: EdgeKind,
    pub path: std::sync::Arc<EdgePath>,
    pub opacity: f32,
    pub lod_opacity: f32,
    pub proxied: bool,
    pub hide_markers: bool,
    pub simplified_lod: bool,
    pub source_marker: EdgeMarkerKind,
    pub target_marker: EdgeMarkerKind,
    pub source_marker_backoff_px: f32,
    pub target_marker_backoff_px: f32,
    pub branch_depth: u16,
    pub root_branch: Option<NodeId>,
}

/// A fork has at most a stem and two rays. Inline storage keeps the snapshot
/// independent of the live arena without allocating a path per group.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExitingTrunkItem {
    pub trunk: SharedTrunkPaintItem,
    pub reason: ExitGhostReason,
    pub opacity: f32,
    pub(crate) commands: [crate::PathCommand; 6],
    pub(crate) len: usize,
}
impl ExitingTrunkItem {
    pub(crate) fn capture(plan: &EdgePaintPlan, trunk: SharedTrunkPaintItem) -> Self {
        let src = plan
            .trunk_commands(&trunk)
            .expect("current trunk generation");
        let mut commands = [crate::PathCommand::MoveTo(CanvasPoint::default()); 6];
        commands[..src.len()].copy_from_slice(src);
        Self {
            trunk,
            commands,
            len: src.len(),
            opacity: 1.,
            reason: ExitGhostReason::Deleted,
        }
    }
    pub fn commands(&self) -> &[crate::PathCommand] {
        &self.commands[..self.len]
    }
}
/// A screen-space interruption centered on the lower route's normalized arc length.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct EdgeCrossingGap {
    pub center_canvas: CanvasPoint,
    pub arc_fraction: f32,
    pub width_px: f32,
    precise_fraction: Option<f64>,
}
impl PartialEq for EdgeCrossingGap {
    fn eq(&self, other: &Self) -> bool {
        self.center_canvas == other.center_canvas
            && self.arc_fraction == other.arc_fraction
            && self.width_px == other.width_px
    }
}
impl EdgeCrossingGap {
    pub(crate) fn at_distance(
        point: CanvasPoint,
        distance: f64,
        total: f64,
        width_px: f32,
    ) -> Self {
        let fraction = distance / total;
        Self {
            precise_fraction: ((fraction - f64::from(fraction as f32)).abs() * total > 1e-3)
                .then_some(fraction),
            ..Self::new(point, fraction as f32, width_px)
        }
    }
    pub fn fraction(self) -> f64 {
        self.precise_fraction
            .filter(|v| *v as f32 == self.arc_fraction)
            .unwrap_or(f64::from(self.arc_fraction))
    }
    #[must_use]
    pub const fn new(center_canvas: CanvasPoint, arc_fraction: f32, width_px: f32) -> Self {
        Self {
            center_canvas,
            arc_fraction,
            precise_fraction: None,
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
