mod containers;
mod derived_routes;
mod geometry;
mod hierarchy;
mod hulls;
pub(crate) mod live_path;
pub(crate) use hulls::FrameHulls;
mod overrides;
mod queries;
mod routes;
mod selection;
mod structural;
mod sync;

#[cfg(test)]
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};

use crate::geometry::{CanvasPoint, CanvasRect, CanvasSize};
use crate::ids::{EdgeId, GraphId, NodeId, PortId};
use crate::model::{BranchSide, EdgeAnchor, EdgeRoute, HandlePosition, NodeSizing};
use crate::routing::{
    DEFAULT_EDGE_INTERACTION_WIDTH, EdgeEndpointPosition, EdgePath, EdgePosition, FlattenedEdgePath,
};
use crate::spatial::HierarchicalSpatialIndex;
use crate::store::GraphSource;
use crate::viewport::{ViewportBookmark, ViewportTransform};
use crate::{CollapsedContainerSizing, GraphPolicy, LayoutCoordinatePolicy, NodeFacts, NodeLod};

pub(crate) use self::geometry::{has_visual_override, visual_node_ids, visual_position_size};
pub(crate) use self::queries::flattened_touches_rect as branch_touches_rect;
#[cfg(test)]
use self::routes::translated_waypoints;
use self::routes::{DirtyEdges, ParallelPair};
pub(crate) use self::routes::{FrameRouteBudget, RouteMode, shared_edge_translation};

const DEFAULT_FALLBACK_NODE_SIZE: CanvasSize = CanvasSize::new(220.0, 120.0);

pub use derived_routes::DerivedEdgeRoute;
use derived_routes::StampedDerivedRoute;
pub use hierarchy::OutlineOptions;
pub use structural::CachedStructuralRoute;
pub(crate) type LiveNodeRects = FxHashMap<NodeId, Option<CanvasRect>>;

/// Gesture queries can extend beyond the viewport. Defer distant routes until
/// the actual knife, marquee or drop query is known. A solved route stays
/// available for the drop's subsequent projection onto the very same shaft.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct LiveEdgeRoutes {
    pub ready: FxHashMap<EdgeId, Option<CachedEdgeRoute>>,
    pub culled: FxHashSet<EdgeId>,
    pub deferred: Option<Box<DeferredEdges>>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DeferredEdges {
    pub presentation: crate::InteractionPresentation,
    pub candidates: FxHashMap<EdgeId, DeferredEdge>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DeferredEdge {
    pub fan: Option<[f32; 2]>,
    pub bounds: CanvasRect,
    pub route: std::sync::OnceLock<Option<CachedEdgeRoute>>,
}

impl LiveEdgeRoutes {
    pub(crate) fn contains_key(&self, id: &EdgeId) -> bool {
        self.culled.contains(id)
            || self.ready.contains_key(id)
            || self
                .deferred
                .as_ref()
                .is_some_and(|d| d.candidates.contains_key(id))
    }
    pub(crate) fn get(&self, id: &EdgeId) -> Option<&Option<CachedEdgeRoute>> {
        if self.culled.contains(id) {
            return Some(&None);
        }
        self.ready
            .get(id)
            .or_else(|| self.deferred.as_ref()?.candidates.get(id)?.route.get())
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct LiveStructuralRoutes {
    pub spare: Vec<CachedStructuralRoute>,
    pub ready: FxHashMap<NodeId, Option<CachedStructuralRoute>>,
    pub culled: FxHashSet<NodeId>,
    pub deferred: Option<Box<DeferredBranches>>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct DeferredBranches {
    pub nodes: LiveNodeRects,
    pub candidates: FxHashMap<NodeId, DeferredBranch>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DeferredBranch {
    ratios: [f32; 2],
    route: std::sync::OnceLock<Box<Option<CachedStructuralRoute>>>,
}

impl LiveStructuralRoutes {
    pub(crate) fn contains_key(&self, id: &NodeId) -> bool {
        self.culled.contains(id)
            || self.ready.contains_key(id)
            || self
                .deferred
                .as_ref()
                .is_some_and(|d| d.candidates.contains_key(id))
    }
    pub(crate) fn get(&self, id: &NodeId) -> Option<&Option<CachedStructuralRoute>> {
        if self.culled.contains(id) {
            return Some(&None);
        }
        self.ready.get(id).or_else(|| {
            self.deferred
                .as_ref()?
                .candidates
                .get(id)?
                .route
                .get()
                .map(|r| r.as_ref())
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct LiveGeometry {
    pub hulls: FrameHulls,
    pub structural: LiveStructuralRoutes,
    pub nodes: LiveNodeRects,
    pub edges: LiveEdgeRoutes,
}

/// Selection update mode driven by native modifier keys.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum SelectionMode {
    #[default]
    Replace,
    Add,
    Toggle,
}

/// Visual emphasis tier computed per visible node, edge, label, and minimap entry from
/// [`EmphasisMode`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub enum NodeEmphasis {
    /// Default unweighted presentation (when [`EmphasisMode::None`] is active).
    #[default]
    Normal,
    /// Part of the active focus set (selection neighborhood, upstream/downstream lineage, search
    /// hits, or custom filter).
    Highlighted,
    /// The current match within a set of highlighted results.
    Primary,
    /// Outside the active focus set; adapters typically dim opacity so highlighted subgraphs pop.
    Dimmed,
}

/// Result of a headless subgraph traversal (`upstream_subgraph`, `downstream_subgraph`, or
/// `connected_neighborhood`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct SubgraphReach {
    pub nodes: BTreeSet<NodeId>,
    pub edges: BTreeSet<EdgeId>,
    pub primary: Option<NodeId>,
}

/// View-scoped focus/emphasis policy projecting [`NodeEmphasis`] onto nodes, edges, labels, and
/// minimap rects without mutating the underlying graph or Undo history.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum EmphasisMode {
    /// No emphasis filtering (`O(1)` zero-allocation fast path; every element is `Normal`).
    #[default]
    None,
    /// Highlights the active selection and all connected nodes/edges within `hops` undirected steps.
    SelectionNeighborhood { hops: usize },
    /// Highlights directed upstream/downstream dataflow or hierarchy chains from the selection.
    SelectionLineage { upstream: bool, downstream: bool },
    /// Highlights an explicit set of nodes and edges (ideal for search, `#tag` filters, or
    /// workflow execution traces). When `edges` is empty, visible edges whose endpoints are both
    /// in `nodes` are highlighted automatically.
    Custom {
        nodes: BTreeSet<NodeId>,
        edges: BTreeSet<EdgeId>,
    },
    /// Custom emphasis with one node in the primary tier.
    CustomWithPrimary {
        nodes: BTreeSet<NodeId>,
        edges: BTreeSet<EdgeId>,
        primary: NodeId,
    },
}

/// View-local selected nodes and edges.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Selection {
    #[serde(default)]
    pub structural_branches: BTreeSet<NodeId>,
    pub nodes: BTreeSet<NodeId>,
    pub edges: BTreeSet<EdgeId>,
}

/// Distinguishes canonical (`Full` resting) layout measurements from transient presentation-only
/// measurements (`Compact`/`Overview` LOD cards or active resize previews).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum MeasurementKind {
    /// Authoritative measurement from a resting `Full`-LOD card; updates `canonical_size`.
    #[default]
    Canonical,
    /// Presentation-only measurement (LOD summary card or live preview); never corrupts canonical
    /// cached dimensions or routes.
    PresentationOnly,
}

/// Serializable view state separate from graph documents (viewport, selection, draw order,
/// view-local fold overrides, hoist focus root, and viewport bookmarks).
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct ViewState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_id: Option<GraphId>,
    pub viewport: ViewportTransform,
    pub selection: Selection,
    pub draw_order: Vec<NodeId>,
    #[serde(default)]
    pub fold_overrides: BTreeMap<NodeId, bool>,
    #[serde(default)]
    pub container_fold_overrides: BTreeMap<NodeId, bool>,
    #[serde(default)]
    pub view_hidden_nodes: BTreeSet<NodeId>,
    #[serde(default)]
    pub focus_root: Option<NodeId>,
    #[serde(default)]
    pub emphasis_mode: EmphasisMode,
    #[serde(default)]
    pub node_lod_overrides: BTreeMap<NodeId, NodeLod>,
    #[serde(default)]
    pub collapsed_container_sizes: BTreeMap<NodeId, CanvasSize>,
    #[serde(default)]
    pub container_hulls: BTreeMap<NodeId, crate::HullOptions>,
    #[serde(default)]
    pub bookmarks: Vec<ViewportBookmark>,
}

impl ViewState {
    #[must_use]
    pub fn with_bookmarks(mut self, bookmarks: Vec<ViewportBookmark>) -> Self {
        self.bookmarks = bookmarks;
        self
    }
}

/// One row of a synchronized flat outline projection derived from the visible mindmap branch tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutlineRow {
    pub node: NodeId,
    pub depth: usize,
    pub parent: Option<NodeId>,
    pub sibling_index: usize,
    pub has_children: bool,
    pub collapsed: bool,
    pub collapsed_descendant_count: usize,
    pub selected: bool,
    pub is_focus_root: bool,
}

/// Index into the corresponding collection on an edge paint plan, in painter order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EdgePaintOrderItem {
    SharedTrunk(usize),
    RestingEdge(usize),
    RestingBracket(usize),
    ElevatedEdge(usize),
    ElevatedBracket(usize),
}

/// Port bounds reported by a native UI layout pass in node-local canvas coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MeasuredPort {
    pub id: PortId,
    /// Port rectangle relative to the owning node's top-left corner, in canvas units.
    pub rect_in_node: CanvasRect,
    pub side: HandlePosition,
}

impl MeasuredPort {
    /// Convert logical screen pixels to canvas units relative to the node's top left.
    #[must_use]
    pub fn from_view_rect(
        id: PortId,
        side: HandlePosition,
        screen_rect: crate::ViewRect,
        node_screen_origin: crate::ViewPoint,
        zoom: f32,
    ) -> Option<Self> {
        if !zoom.is_finite() || zoom <= 0. || !screen_rect.is_positive_finite() {
            return None;
        }
        let offset = crate::ViewDelta::between(node_screen_origin, screen_rect.origin);
        let rect_in_node = CanvasRect::new(
            CanvasPoint::new(offset.x / zoom, offset.y / zoom),
            CanvasSize::new(
                screen_rect.size.width / zoom,
                screen_rect.size.height / zoom,
            ),
        );
        rect_in_node.is_positive_finite().then_some(Self {
            id,
            side,
            rect_in_node,
        })
    }
}

/// Cached canvas-space geometry for one port.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PortGeometry {
    pub id: PortId,
    pub node: NodeId,
    pub rect_in_node: CanvasRect,
    pub bounds: CanvasRect,
    pub anchor: EdgeEndpointPosition,
}

#[derive(Debug, Clone, Copy)]
struct CachedPortGeometry {
    geometry: PortGeometry,
    graph_side_at_measurement: (Option<HandlePosition>, HandlePosition),
}

/// Cached resolved route for one visible edge, including pre-flattened segments for zero-alloc
/// hover hit-testing and collapsed-branch proxy metadata.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct CachedEdgeRoute {
    /// Bend and hover anchor before applying any label placement.
    pub geometry_midpoint: CanvasPoint,
    pub geometry_tangent: CanvasPoint,
    /// Primary anchor followed by all extra slots, independent of label text.
    pub label_anchors: LabelAnchors,
    pub edge: EdgeId,
    /// Effective source node (differs from `edge.source` when redirected to a collapsed ancestor).
    pub effective_source: NodeId,
    /// Effective target node (differs from `edge.target` when redirected to a collapsed ancestor).
    pub effective_target: NodeId,
    /// `true` when either endpoint is proxied onto a visible collapsed ancestor node.
    pub proxied: bool,
    pub endpoints: EdgePosition,
    pub path: EdgePath,
    pub flattened: FlattenedEdgePath,
    pub(crate) curves: crate::routing::QueryCurves,
    pub(crate) derived: bool,
    pub bounds: CanvasRect,
    pub interaction_width: f32,
    pub trunk_segment: Option<crate::SharedTrunkPart>,
}

impl CachedEdgeRoute {
    fn reuse_from(&mut self, source: &Self) {
        self.path.commands.clone_from(&source.path.commands);
        self.path.label = source.path.label;
        self.flattened
            .segments
            .clone_from(&source.flattened.segments);
        self.flattened.conservative_bounds = source.flattened.conservative_bounds;
        self.curves.reuse_from(&source.curves);
        self.label_anchors.primary = source.label_anchors.primary;
        self.label_anchors
            .extra
            .clone_from(&source.label_anchors.extra);
        self.geometry_midpoint = source.geometry_midpoint;
        self.geometry_tangent = source.geometry_tangent;
        self.edge = source.edge;
        self.effective_source = source.effective_source;
        self.effective_target = source.effective_target;
        self.proxied = source.proxied;
        self.endpoints = source.endpoints;
        self.derived = source.derived;
        self.bounds = source.bounds;
        self.interaction_width = source.interaction_width;
        self.trunk_segment = source.trunk_segment;
    }
}

#[derive(Debug, Clone)]
struct InternalNode {
    doc_pos: CanvasPoint,
    branch_layout: Option<crate::BranchLayoutMode>,
    branch: structural::BranchContext,
    pos: CanvasPoint,
    rect: CanvasRect,
    expanded_rect: CanvasRect,
    measured_axes: [bool; 2],
    canonical_size: Option<CanvasSize>,
    sizing: NodeSizing,
    origin: (f32, f32),
    z_index: i32,
    draw_rank: u64,
    branch_parent: Option<NodeId>,
    branch_connector: Option<crate::BranchConnectorStyle>,
    branch_summary: Option<crate::BranchSummary>,
    sibling_order: i64,
    branch_side: BranchSide,
    doc_collapsed: bool,
    doc_container_collapsed: bool,
    container_block: Option<NodeId>,
    collapsed_member_count: usize,
    container: Option<NodeId>,
    is_container: bool,
    doc_hidden: bool,
    in_focus_scope: bool,
    effectively_visible: bool,
    collapsed_descendant_count: usize,
    visibility_block: Option<hierarchy::VisibilityBlock>,
}

impl InternalNode {
    fn measured_size(&self) -> Option<CanvasSize> {
        self.canonical_size
            .filter(|_| self.measured_axes == [true; 2])
    }

    fn axis_measurements(&self) -> [Option<f32>; 2] {
        [
            self.canonical_size
                .filter(|_| self.measured_axes[0])
                .map(|s| s.width),
            self.canonical_size
                .filter(|_| self.measured_axes[1])
                .map(|s| s.height),
        ]
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PortFallback {
    side: HandlePosition,
    ratio: Option<f32>,
}

impl PortFallback {
    fn new(port: &crate::PortFacts<'_>) -> Self {
        Self {
            side: port.resolved_side(),
            ratio: port.fallback_ratio,
        }
    }

    pub(crate) fn for_anchor<S: GraphSource + ?Sized>(
        source: &S,
        anchor: EdgeAnchor,
        side: HandlePosition,
    ) -> Self {
        anchor
            .port_id()
            .and_then(|id| source.port(id))
            .as_ref()
            .map_or(Self { side, ratio: None }, Self::new)
    }

    fn anchor(&self, rect: CanvasRect) -> Option<EdgeEndpointPosition> {
        Some(EdgeEndpointPosition {
            point: rect.side_anchor(self.side, self.ratio.unwrap_or(0.5))?,
            position: self.side,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
struct EdgeRouteFingerprint {
    kind: crate::EdgeKind,
    source: NodeId,
    target: NodeId,
    effective_source: Option<NodeId>,
    effective_target: Option<NodeId>,
    source_anchor: EdgeAnchor,
    target_anchor: EdgeAnchor,
    route: EdgeRoute,
    label_placement: crate::EdgeLabelPlacement,
    primary_label: bool,
    extra_placements: Vec<crate::EdgeLabelPlacement>,
    waypoints: Vec<CanvasPoint>,
    interaction_width: Option<f32>,
    hidden: bool,
    document_hidden: bool,
    src_port: PortFallback,
    dst_port: PortFallback,
}

// Selection and pointer capture can invalidate click targets while a drag still needs
// the last measured label slots. Share the published data until geometry changes.
#[derive(Debug, Clone)]
struct DropLabels {
    include_empty: bool,
    hits: std::sync::Arc<crate::FrameHits>,
    viewport: ViewportTransform,
    revisions: Option<crate::GraphRevisions>,
}

/// Independent invalidation counters for host caches.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ViewRevisions {
    pub geometry: u64,
    pub camera: u64,
    pub selection: u64,
    pub chrome: u64,
}

/// Work performed by the last graph synchronization.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum SyncKind {
    #[default]
    Noop,
    Delta,
    Full,
}

/// Per-canvas view state and ephemeral geometry, fold/hoist, route, and spatial caches.
///
/// Measured node sizes and port positions live strictly here and are never written back into the
/// authoritative graph document.
#[derive(Debug, Clone)]
pub struct CanvasView {
    pub(crate) pending_frame: crate::engine::PendingFrame,
    pub(crate) viewport: ViewportTransform,
    pub(crate) selection: Selection,
    pub(crate) emphasis_mode: EmphasisMode,
    pub(crate) draw_order: Vec<NodeId>,
    default_node_size: CanvasSize,
    parallel_edge_spacing: f32,
    fan_out: routes::FanOut,
    lineage: Option<selection::LineageCursor>,
    nodes: FxHashMap<NodeId, InternalNode>,
    coordinate_lock_rev: u64,
    fold_compaction: BTreeMap<NodeId, FxHashMap<NodeId, CanvasPoint>>,
    compacted_positions: FxHashMap<NodeId, CanvasPoint>,
    resting_roots: FxHashMap<NodeId, BTreeMap<NodeId, CanvasPoint>>,
    pub(crate) has_valid_custom_drop_regions: bool,
    pub(crate) custom_drop_regions: Vec<crate::CustomDropRegion>,
    layout_coordinate_policy: LayoutCoordinatePolicy,
    internal_drop_enabled: bool,
    manual_container_rect_overrides: FxHashMap<NodeId, CanvasRect>,
    container_rect_overrides: FxHashMap<NodeId, CanvasRect>,
    projected_scopes: overrides::ProjectedScopes,
    // Only the active policy participates in the reverse resting index.
    inactive_layouts: BTreeMap<NodeId, FxHashMap<NodeId, CanvasPoint>>,
    view_layout_overrides: BTreeMap<NodeId, FxHashMap<NodeId, CanvasPoint>>,
    pub(crate) drag_preview_overrides: FxHashMap<NodeId, CanvasPoint>,
    pub(crate) detach_structural_edges: bool,
    pub(crate) summary_bracket_shape: crate::SummaryBracketShape,
    pub(crate) structural_connectors: crate::StructuralConnectorMode,
    orientation: crate::BranchLayoutMode,
    structural_routes: FxHashMap<NodeId, std::sync::Arc<CachedStructuralRoute>>,
    structural_index: HierarchicalSpatialIndex<NodeId>,
    node_document_edges: FxHashMap<NodeId, FxHashSet<EdgeId>>,
    effectively_visible_nodes: usize,
    branch_children: FxHashMap<Option<NodeId>, Vec<NodeId>>,
    summaries_by_parent: FxHashMap<NodeId, Vec<NodeId>>,
    summaries_by_target: FxHashMap<NodeId, Vec<NodeId>>,
    summary_bounds_cache: structural::SummaryBoundsCache,
    outline_cycle_roots: Vec<NodeId>,
    container_children: FxHashMap<NodeId, Vec<NodeId>>,
    fold_overrides: FxHashMap<NodeId, bool>,
    container_fold_overrides: FxHashMap<NodeId, bool>,
    collapsed_container_sizes: FxHashMap<NodeId, CanvasSize>,
    collapsed_containers: FxHashSet<NodeId>,
    collapsed_container_sizing: CollapsedContainerSizing,
    view_hidden_nodes: FxHashSet<NodeId>,
    node_lod_overrides: FxHashMap<NodeId, NodeLod>,
    focus_root: Option<NodeId>,
    bookmarks: Vec<ViewportBookmark>,
    next_draw_rank: u64,
    node_ports: FxHashMap<NodeId, Vec<PortId>>,
    port_geometry: FxHashMap<PortId, CachedPortGeometry>,
    min_measured_port_hit_size: Option<f32>,
    min_node_hit_size: Option<f32>,
    routes: FxHashMap<EdgeId, std::sync::Arc<CachedEdgeRoute>>,
    edge_fingerprints: FxHashMap<EdgeId, EdgeRouteFingerprint>,
    edge_pairs: FxHashMap<ParallelPair, FxHashSet<EdgeId>>,
    parallel_ranks: FxHashMap<EdgeId, f64>,
    label_pairs: FxHashMap<(NodeId, NodeId), BTreeSet<EdgeId>>,
    auto_label_progress: FxHashMap<EdgeId, f32>,
    edge_pair_of: FxHashMap<EdgeId, ParallelPair>,
    node_route_edges: FxHashMap<NodeId, FxHashSet<EdgeId>>,
    max_edge_interaction_width: f32,
    hulls: hulls::HullCache,
    node_index: HierarchicalSpatialIndex<NodeId>,
    edge_index: HierarchicalSpatialIndex<EdgeId>,
    dirty_edges: DirtyEdges,
    external_derived_routes: FxHashMap<EdgeId, StampedDerivedRoute>,
    derived_routes: FxHashMap<EdgeId, StampedDerivedRoute>,
    unbounded_dirty_edges: FxHashSet<EdgeId>,
    port_index: HierarchicalSpatialIndex<PortId>,
    pub(crate) label_generation: u64,
    drop_labels: Option<DropLabels>,
    scene_rev: u64,
    revisions: ViewRevisions,
    last_sync_kind: SyncKind,
    dirty_resolutions: u64,
    edge_scratch: crate::spatial::SpatialQueryScratch<EdgeId>,
    fan_scratch: crate::spatial::SharedScratch<routes::FanScratch>,
    live_scratch: crate::spatial::SharedScratch<LiveGeometryScratch>,
    visibility_scratch: crate::spatial::SharedScratch<(LiveNodeRects, FrameHulls)>,
    pub(crate) drop_probe: crate::spatial::SharedScratch<crate::interaction::DropProbeScratch>,
    node_query: crate::spatial::SharedQuery<NodeId>,
    hull_query: crate::spatial::SharedQuery<NodeId>,
    sync_nodes: FxHashSet<NodeId>,
    sync_edges: FxHashSet<EdgeId>,
    sync_moved: FxHashSet<NodeId>,
    preview_geometry: std::sync::Arc<LiveGeometry>,
    preview_revision: u64,
    edge_query: crate::spatial::SharedQuery<EdgeId>,
    port_query: crate::spatial::SharedQuery<PortId>,
    emphasis_cache: selection::EmphasisCache,
    cached_content_bounds: Option<Option<CanvasRect>>,
    extra_content_bounds: Option<CanvasRect>,

    synced_indexes: bool,
    last_sync: Option<(crate::DocumentKey, Option<(u64, u64)>)>,
}

impl Default for CanvasView {
    fn default() -> Self {
        Self::new()
    }
}

impl CanvasView {
    #[must_use]
    pub fn new() -> Self {
        Self {
            viewport: ViewportTransform::default(),
            selection: Selection::default(),
            emphasis_mode: EmphasisMode::None,
            pending_frame: Default::default(),
            draw_order: Vec::new(),
            default_node_size: DEFAULT_FALLBACK_NODE_SIZE,
            parallel_edge_spacing: crate::routing::DEFAULT_PARALLEL_EDGE_SPACING,
            fan_out: Default::default(),
            lineage: None,
            nodes: FxHashMap::default(),
            coordinate_lock_rev: Default::default(),
            fold_compaction: Default::default(),
            compacted_positions: Default::default(),
            resting_roots: FxHashMap::default(),
            has_valid_custom_drop_regions: false,
            custom_drop_regions: Vec::new(),
            layout_coordinate_policy: LayoutCoordinatePolicy::default(),
            internal_drop_enabled: crate::DropPolicy::default().allows_internal_drop(),
            manual_container_rect_overrides: Default::default(),
            container_rect_overrides: Default::default(),
            projected_scopes: Default::default(),
            inactive_layouts: BTreeMap::new(),
            view_layout_overrides: BTreeMap::new(),
            drag_preview_overrides: FxHashMap::default(),
            detach_structural_edges: false,
            summary_bracket_shape: Default::default(),
            structural_connectors: crate::StructuralConnectorMode::default(),
            orientation: crate::BranchLayoutMode::default(),
            structural_routes: FxHashMap::default(),
            structural_index: HierarchicalSpatialIndex::default(),
            node_document_edges: FxHashMap::default(),
            effectively_visible_nodes: 0,
            branch_children: FxHashMap::default(),
            summaries_by_parent: FxHashMap::default(),
            summaries_by_target: FxHashMap::default(),
            summary_bounds_cache: structural::SummaryBoundsCache::default(),
            outline_cycle_roots: Vec::new(),
            container_children: FxHashMap::default(),
            fold_overrides: FxHashMap::default(),
            container_fold_overrides: FxHashMap::default(),
            collapsed_container_sizes: FxHashMap::default(),
            collapsed_containers: FxHashSet::default(),
            collapsed_container_sizing: CollapsedContainerSizing::default(),
            view_hidden_nodes: FxHashSet::default(),
            node_lod_overrides: FxHashMap::default(),
            focus_root: None,
            bookmarks: Vec::new(),
            next_draw_rank: 0,
            node_ports: FxHashMap::default(),
            port_geometry: FxHashMap::default(),
            min_measured_port_hit_size: None,
            min_node_hit_size: None,
            routes: FxHashMap::default(),
            edge_fingerprints: FxHashMap::default(),
            edge_pairs: FxHashMap::default(),
            parallel_ranks: FxHashMap::default(),
            label_pairs: FxHashMap::default(),
            auto_label_progress: FxHashMap::default(),
            edge_pair_of: FxHashMap::default(),
            node_route_edges: FxHashMap::default(),
            max_edge_interaction_width: DEFAULT_EDGE_INTERACTION_WIDTH,
            hulls: Default::default(),
            node_index: HierarchicalSpatialIndex::default(),
            edge_index: HierarchicalSpatialIndex::default(),
            dirty_edges: DirtyEdges::default(),
            external_derived_routes: FxHashMap::default(),
            derived_routes: FxHashMap::default(),
            unbounded_dirty_edges: FxHashSet::default(),
            port_index: HierarchicalSpatialIndex::default(),
            label_generation: 0,
            drop_labels: None,
            scene_rev: 0,
            revisions: ViewRevisions::default(),
            last_sync_kind: SyncKind::Noop,
            dirty_resolutions: 0,
            edge_scratch: Default::default(),
            fan_scratch: Default::default(),
            live_scratch: Default::default(),
            visibility_scratch: Default::default(),
            drop_probe: Default::default(),
            node_query: Default::default(),
            hull_query: Default::default(),
            sync_nodes: Default::default(),
            sync_edges: Default::default(),
            sync_moved: Default::default(),
            preview_geometry: Default::default(),
            preview_revision: 0,
            edge_query: Default::default(),
            port_query: Default::default(),
            emphasis_cache: Default::default(),
            cached_content_bounds: None,
            extra_content_bounds: None,

            synced_indexes: false,
            last_sync: None,
        }
    }

    #[must_use]
    pub const fn viewport(&self) -> ViewportTransform {
        self.viewport
    }

    /// Sets a valid viewport and reports whether it changed.
    pub fn set_viewport(&mut self, viewport: ViewportTransform) -> bool {
        if !viewport.is_valid() || self.viewport == viewport {
            return false;
        }
        self.viewport = viewport;
        self.clear_drop_labels();
        self.advance_camera();
        true
    }

    /// Set a view-local presentation tier, or clear it to follow scene policy.
    pub fn set_node_lod_override(&mut self, node: NodeId, lod: Option<NodeLod>) -> bool {
        let previous = match lod {
            Some(value) => self.node_lod_overrides.insert(node, value),
            None => self.node_lod_overrides.remove(&node),
        };
        if previous == lod {
            return false;
        }
        self.touch_chrome();
        true
    }

    pub fn clear_node_lod_overrides(&mut self) {
        if !self.node_lod_overrides.is_empty() {
            self.node_lod_overrides.clear();
            self.touch_chrome();
        }
    }

    #[must_use]
    pub fn node_lod_override(&self, node: NodeId) -> Option<NodeLod> {
        self.node_lod_overrides.get(&node).copied()
    }

    #[must_use]
    pub const fn selection(&self) -> &Selection {
        &self.selection
    }

    pub fn selection_mut(&mut self) -> &mut Selection {
        self.lineage = None;
        self.clear_drop_labels();
        self.advance_selection();
        &mut self.selection
    }

    #[must_use]
    pub const fn emphasis_mode(&self) -> &EmphasisMode {
        &self.emphasis_mode
    }

    #[must_use]
    pub fn draw_order(&self) -> &[NodeId] {
        &self.draw_order
    }

    /// Sets back-to-front order, dropping missing and duplicate IDs and appending omitted nodes.
    pub fn set_draw_order(&mut self, order: Vec<NodeId>) {
        self.draw_order = order;
        self.sync_draw_order(true);
        self.touch_chrome();
    }

    #[must_use]
    pub const fn parallel_edge_spacing(&self) -> f32 {
        self.parallel_edge_spacing
    }

    /// Updates parallel route separation in canvas units. Zero allows overlapping routes.
    pub fn set_parallel_edge_spacing(&mut self, spacing: f32) -> bool {
        if !spacing.is_finite() || spacing < 0.0 || spacing == self.parallel_edge_spacing {
            return false;
        }
        self.parallel_edge_spacing = spacing;
        for group in self.edge_pairs.values() {
            if group.len() > 1 {
                self.dirty_edges.extend(group.iter().copied());
            }
        }
        self.index_dirty_edges();
        self.touch_scene();
        true
    }

    #[must_use]
    pub const fn default_node_size(&self) -> CanvasSize {
        self.default_node_size
    }

    pub(crate) fn authored_node_rect(&self, node: &crate::NodeFacts<'_>) -> CanvasRect {
        let size = node.sizing.resolve(None, self.default_node_size);
        let expanded = geometry::node_rect_from_facts(node, size);
        if node.container_collapsed {
            CanvasRect::new(
                expanded.origin,
                self.collapsed_container_sizing.resolve(size),
            )
        } else {
            expanded
        }
    }

    /// Move the document-local state into a cold view. Retain identity for the
    /// next document switch, but force the indexes to be populated on first sync.
    pub(crate) fn inherit_state(&mut self, previous: &mut Self) {
        self.revisions = previous.revisions;
        self.scene_rev = previous.scene_rev;
        self.touch_scene();
        self.last_sync = previous.last_sync.map(|(key, _)| (key, None));
        self.selection = std::mem::take(&mut previous.selection);
        self.draw_order = std::mem::take(&mut previous.draw_order);
        self.fold_overrides = std::mem::take(&mut previous.fold_overrides);
        self.container_fold_overrides = std::mem::take(&mut previous.container_fold_overrides);
        self.collapsed_container_sizes = std::mem::take(&mut previous.collapsed_container_sizes);
        self.view_hidden_nodes = std::mem::take(&mut previous.view_hidden_nodes);
        self.external_derived_routes = std::mem::take(&mut previous.external_derived_routes);
        self.derived_routes = std::mem::take(&mut previous.derived_routes);
        self.extra_content_bounds = previous.extra_content_bounds;
        self.focus_root = previous.focus_root;
        self.bookmarks = std::mem::take(&mut previous.bookmarks);
        self.emphasis_mode = std::mem::take(&mut previous.emphasis_mode);
        self.inactive_layouts = std::mem::take(&mut previous.inactive_layouts);
        self.view_layout_overrides = std::mem::take(&mut previous.view_layout_overrides);
        self.has_valid_custom_drop_regions = previous.has_valid_custom_drop_regions;
        self.custom_drop_regions = std::mem::take(&mut previous.custom_drop_regions);
        self.layout_coordinate_policy = previous.layout_coordinate_policy;
        self.internal_drop_enabled = previous.internal_drop_enabled;
        self.manual_container_rect_overrides =
            std::mem::take(&mut previous.manual_container_rect_overrides);
        self.container_rect_overrides = std::mem::take(&mut previous.container_rect_overrides);
        self.projected_scopes = std::mem::take(&mut previous.projected_scopes);
        self.coordinate_lock_rev = std::mem::take(&mut previous.coordinate_lock_rev);
        self.fold_compaction = std::mem::take(&mut previous.fold_compaction);
        self.compacted_positions = std::mem::take(&mut previous.compacted_positions);
        self.resting_roots = std::mem::take(&mut previous.resting_roots);
        self.hulls = std::mem::take(&mut previous.hulls);
        self.node_lod_overrides = std::mem::take(&mut previous.node_lod_overrides);
    }

    #[must_use]
    pub const fn layout_coordinate_policy(&self) -> LayoutCoordinatePolicy {
        self.layout_coordinate_policy
    }

    #[must_use]
    pub const fn is_projected_view(&self) -> bool {
        self.layout_coordinate_policy.is_projected()
    }

    /// Includes scope roots even when only their descendants have positions.
    #[must_use]
    pub fn is_node_projected(&self, id: NodeId) -> bool {
        self.is_projected_view()
            && (self.resting_roots.contains_key(&id)
                || self.view_layout_overrides.contains_key(&id)
                || self.projected_scopes.contains_key(&id)
                || self.container_rect_overrides.contains_key(&id))
    }

    #[must_use]
    pub fn locks_node_coordinates(&self, id: NodeId) -> bool {
        match self.layout_coordinate_policy {
            LayoutCoordinatePolicy::PersistentDocument => false,
            LayoutCoordinatePolicy::ProjectedView => true,
            LayoutCoordinatePolicy::ProjectedNodesOnly => self.is_node_projected(id),
        }
    }

    /// Publish only deferred shafts. Exact stationary paths already live in the spatial index.
    pub(crate) fn publish_previews(&mut self, live: &LiveGeometry, budgeted: bool) {
        let ready = &live.edges.ready;
        let previews = &self.preview_geometry.edges.ready;
        if !budgeted && previews.is_empty() {
            return;
        }
        let dirty = |id: &EdgeId| {
            budgeted
                && (self.dirty_edges.pending.contains(id)
                    || self.dirty_edges.bounds.contains_key(id)
                    || self.unbounded_dirty_edges.contains(id))
        };
        let current = || ready.iter().filter(|(id, _)| dirty(id));
        if current().count() == previews.len()
            && current().all(|(id, r)| previews.get(id) == Some(r))
            && (previews.is_empty() || self.shares_resting_hulls(&self.preview_geometry.hulls))
        {
            return;
        }
        let hulls = self.frame_hulls(&Default::default());
        let geometry = std::sync::Arc::make_mut(&mut self.preview_geometry);
        geometry.hulls = hulls;
        let paths = &mut geometry.edges.ready;
        paths.retain(|id, _| dirty(id) && ready.contains_key(id));
        for (&id, route) in current() {
            let slot = paths.entry(id).or_default();
            match (slot.as_mut(), route) {
                (Some(old), Some(new)) => old.reuse_from(new),
                _ => slot.clone_from(route),
            }
        }
        self.preview_revision = self.preview_revision.wrapping_add(1);
    }

    pub(crate) fn preview_snapshot(&self) -> (u64, &std::sync::Arc<LiveGeometry>) {
        (self.preview_revision, &self.preview_geometry)
    }

    /// Revision of host projection membership and coordinate policy.
    #[must_use]
    pub const fn coordinate_lock_rev(&self) -> u64 {
        self.coordinate_lock_rev
            .saturating_add(self.projected_scopes.revision)
    }

    /// Canonical measurements on axes whose constraints are still valid.
    #[must_use]
    pub fn canonical_axis_measured_size(&self, node: NodeId) -> Option<(Option<f32>, Option<f32>)> {
        let n = self.nodes.get(&node)?;
        let size = n.canonical_size?;
        Some((
            n.measured_axes[0].then_some(size.width),
            n.measured_axes[1].then_some(size.height),
        ))
    }

    /// First prohibited persisted coordinate write, including implicit collapsed members.
    #[must_use]
    pub fn first_locked_coordinate_write<S: crate::GraphSource + ?Sized>(
        &self,
        source: &S,
        changes: &[crate::GraphChange],
    ) -> Option<NodeId> {
        if !self.is_projected_view() {
            return None;
        }
        for change in changes {
            match change {
                crate::GraphChange::MoveNodes(moves) => {
                    for &(id, _) in moves {
                        if self.locks_node_coordinates(id) {
                            return Some(id);
                        }
                        if self.is_container_collapsed(id)
                            && let Some(member) = self
                                .container_descendants(id)
                                .into_iter()
                                .find(|&id| self.locks_node_coordinates(id))
                        {
                            return Some(member);
                        }
                    }
                }
                crate::GraphChange::ResizeNode { node, .. }
                    if self.locks_node_coordinates(*node)
                        && source.node(*node).is_some_and(|n| n.is_container) =>
                {
                    return Some(*node);
                }
                _ => {}
            }
        }
        None
    }

    pub(crate) fn effective_folds(&self) -> Vec<(NodeId, bool, bool)> {
        self.draw_order()
            .iter()
            .map(|&id| (id, self.is_collapsed(id), self.is_container_collapsed(id)))
            .collect()
    }

    pub(crate) fn report_fold_changes(
        &self,
        before: Vec<(NodeId, bool, bool)>,
        view_local: bool,
        events: &mut Vec<crate::CanvasEvent>,
    ) {
        for (node, branch, container) in before {
            if !self.nodes.contains_key(&node) {
                continue;
            }
            let collapsed = self.is_collapsed(node);
            if branch != collapsed {
                events.push(crate::CanvasEvent::NodeFoldToggled {
                    node,
                    collapsed,
                    view_local,
                });
            }
            let collapsed = self.is_container_collapsed(node);
            if container != collapsed {
                events.push(crate::CanvasEvent::ContainerFoldChanged { node, collapsed });
            }
        }
    }

    pub(crate) fn has_ancestor(&self, mut node: NodeId, ancestor: NodeId) -> bool {
        // Bound malformed cycles without allocating a visited set.
        for _ in 0..self.nodes.len() {
            let Some(parent) = self
                .nodes
                .get(&node)
                .and_then(InternalNode::hierarchy_parent)
            else {
                return false;
            };
            if parent == ancestor {
                return true;
            }
            node = parent;
        }
        false
    }

    pub(crate) fn selection_has_locked_coordinates(&self) -> bool {
        self.is_projected_view()
            && self
                .selection
                .nodes
                .iter()
                .any(|&id| self.locks_node_coordinates(id))
    }

    pub(crate) fn allows_internal_drop(&self) -> bool {
        self.internal_drop_enabled || self.has_valid_custom_drop_regions
    }

    #[must_use]
    pub fn can_drag_node(&self, policy: &GraphPolicy, node: &NodeFacts<'_>) -> bool {
        policy.node_draggable(node)
            && (!self.locks_node_coordinates(node.id) || self.allows_internal_drop())
    }

    #[must_use]
    pub fn can_resize_node(&self, policy: &GraphPolicy, node: &NodeFacts<'_>) -> bool {
        policy.node_resizable(node) && !(node.is_container && self.locks_node_coordinates(node.id))
    }

    /// Exports sanitized persistent view state.
    #[must_use]
    pub fn save_state(&self) -> ViewState {
        let fold_overrides: BTreeMap<NodeId, bool> =
            self.fold_overrides.iter().map(|(&k, &v)| (k, v)).collect();
        ViewState {
            source_id: self.last_sync.map(|(key, _)| key.source_id()),
            viewport: self.viewport,
            selection: self.selection.clone(),
            draw_order: self.draw_order.clone(),
            fold_overrides,
            container_fold_overrides: self
                .container_fold_overrides
                .iter()
                .map(|(&id, &collapsed)| (id, collapsed))
                .collect(),
            view_hidden_nodes: self.view_hidden_nodes.iter().copied().collect(),
            focus_root: self.focus_root,
            emphasis_mode: self.emphasis_mode.clone(),
            node_lod_overrides: self
                .node_lod_overrides
                .iter()
                .map(|(&id, &lod)| (id, lod))
                .collect(),
            collapsed_container_sizes: self
                .collapsed_container_sizes
                .iter()
                .map(|(&id, &size)| (id, size))
                .collect(),
            container_hulls: self
                .hulls
                .options
                .iter()
                .map(|(&id, &options)| (id, options))
                .collect(),
            bookmarks: self.bookmarks.clone(),
        }
    }

    /// Restores view state and prunes any IDs missing from `source`.
    pub fn restore_state<S: GraphSource + ?Sized>(&mut self, state: ViewState, source: &S) {
        self.sync_graph(source);
        let state = if state.source_id.is_some_and(|id| id != source.source_id()) {
            self.clear_node_lod_overrides();
            ViewState::default()
        } else {
            self.set_viewport(state.viewport);
            state
        };
        if self.selection != state.selection {
            *self.selection_mut() = state.selection;
        }
        self.draw_order = state.draw_order;
        let folds: FxHashMap<_, _> = state
            .fold_overrides
            .into_iter()
            .filter(|(id, _)| self.nodes.contains_key(id))
            .collect();
        let containers: FxHashMap<_, _> = state
            .container_fold_overrides
            .into_iter()
            .filter(|(id, _)| self.nodes.contains_key(id))
            .collect();
        self.view_hidden_nodes = state
            .view_hidden_nodes
            .into_iter()
            .filter(|id| self.nodes.contains_key(id))
            .collect();
        let focus = state.focus_root.filter(|id| self.nodes.contains_key(id));
        if self.focus_root != focus && !self.is_projected_view() {
            self.replace_resting(None, FxHashMap::default());
        }
        if self.fold_overrides != folds || self.container_fold_overrides != containers {
            // Legacy resting layouts in document mode predate the explicit compaction layer.
            if !self.is_projected_view() {
                self.replace_all_resting(Default::default());
            }
            self.replace_fold_compaction(Default::default());
        }
        self.focus_root = focus;
        self.fold_overrides = folds;
        self.container_fold_overrides = containers;
        self.set_emphasis_mode(state.emphasis_mode);
        self.node_lod_overrides = state
            .node_lod_overrides
            .into_iter()
            .filter(|(id, _)| self.nodes.contains_key(id))
            .collect();
        self.collapsed_container_sizes = state
            .collapsed_container_sizes
            .into_iter()
            .filter(|(id, size)| {
                self.nodes.get(id).is_some_and(|n| {
                    CanvasRect::new(n.expanded_rect.origin, *size).is_positive_finite()
                })
            })
            .collect();
        self.hulls.clear_host();
        for (id, options) in state.container_hulls {
            self.set_container_hull(id, Some(options));
        }
        self.refresh_hulls([]);
        self.bookmarks = state
            .bookmarks
            .into_iter()
            .filter(|b| {
                b.viewport.is_valid() && b.focus_root.is_none_or(|id| self.nodes.contains_key(&id))
            })
            .collect();
        self.sync_draw_order(true);
        self.recompute_visibility_and_folds(source);
    }

    #[must_use]
    pub fn bookmarks(&self) -> &[ViewportBookmark] {
        &self.bookmarks
    }

    /// Saves the current viewport and focus root under `name`, replacing a bookmark of that name.
    pub fn save_bookmark(&mut self, name: impl Into<String>) {
        let bookmark = ViewportBookmark::new(name, self.viewport).with_focus_root(self.focus_root);
        if let Some(existing) = self.bookmarks.iter_mut().find(|b| b.name == bookmark.name) {
            *existing = bookmark;
        } else {
            self.bookmarks.push(bookmark);
        }
    }

    pub fn remove_bookmark(&mut self, name: &str) -> bool {
        let before = self.bookmarks.len();
        self.bookmarks.retain(|bookmark| bookmark.name != name);
        self.bookmarks.len() != before
    }

    #[must_use]
    pub fn bookmark(&self, name: &str) -> Option<&ViewportBookmark> {
        self.bookmarks.iter().find(|bookmark| bookmark.name == name)
    }

    /// Raises the node within its authored z-index. Returns whether the paint order changed.
    pub fn bring_to_front(&mut self, node: NodeId) -> bool {
        let Some(z_index) = self.nodes.get(&node).map(|n| n.z_index) else {
            return false;
        };
        if let Some(pos) = self.draw_order.iter().position(|&id| id == node)
            && let Some(top) = self
                .draw_order
                .iter()
                .rposition(|id| self.nodes[id].z_index == z_index)
            && pos < top
        {
            let id = self.draw_order.remove(pos);
            self.draw_order.insert(top, id);
            let rank = self.next_draw_rank;
            self.next_draw_rank = self.next_draw_rank.saturating_add(1);
            if let Some(internal) = self.nodes.get_mut(&id) {
                internal.draw_rank = rank;
            }
            // Raising a dragged card leaves the geometry of unrelated labels intact.
            self.advance_scene_rev();
            return true;
        }
        false
    }

    fn rebuild_draw_ranks(&mut self) {
        for (idx, &id) in self.draw_order.iter().enumerate() {
            if let Some(internal) = self.nodes.get_mut(&id) {
                internal.draw_rank = idx as u64;
            }
        }
        self.next_draw_rank = self.draw_order.len() as u64;
    }

    fn sync_draw_order(&mut self, reset_ranks: bool) {
        let mut seen = FxHashSet::default();
        self.draw_order
            .retain(|id| self.nodes.contains_key(id) && seen.insert(*id));
        let mut added: Vec<_> = self
            .nodes
            .keys()
            .filter(|id| !seen.contains(*id))
            .copied()
            .collect();
        added.sort_unstable();
        self.draw_order.extend(added);
        if reset_ranks {
            self.rebuild_draw_ranks();
        } else {
            for id in &self.draw_order {
                let node = self.nodes.get_mut(id).unwrap();
                if node.draw_rank == u64::MAX {
                    node.draw_rank = self.next_draw_rank;
                    self.next_draw_rank += 1;
                }
            }
        }
        self.sort_draw_order();
    }

    fn sort_draw_order(&mut self) {
        self.draw_order.sort_unstable_by_key(|id| {
            let node = &self.nodes[id];
            (node.z_index, node.draw_rank, *id)
        });
    }

    pub(crate) fn sort_nodes_for_paint(&self, nodes: &mut [NodeId]) {
        nodes.sort_unstable_by_key(|id| {
            let internal = self.nodes.get(id);
            (
                internal.map_or(0, |n| n.z_index),
                internal.map_or(u64::MAX, |n| n.draw_rank),
                *id,
            )
        });
    }

    /// Monotonic view-local scene revision (bumps on fold, selection, camera, layout overrides, or sync).
    #[must_use]
    pub const fn scene_rev(&self) -> u64 {
        self.scene_rev
    }

    #[must_use]
    pub const fn revisions(&self) -> ViewRevisions {
        self.revisions
    }
    #[must_use]
    pub const fn last_sync_kind(&self) -> SyncKind {
        self.last_sync_kind
    }

    fn touch_chrome(&mut self) {
        self.clear_drop_labels();
        self.advance_scene_rev();
    }

    /// Camera destination and constraints are checked separately. Advancing
    /// an in-flight camera must not expire a still-valid reveal plan.
    pub(crate) fn reveal_revision(&self) -> u64 {
        self.scene_rev.wrapping_sub(self.revisions.camera)
    }

    pub(crate) fn dirty_resolutions(&self) -> u64 {
        self.dirty_resolutions
    }
    pub(crate) fn collect_diagnostics(&self, d: &mut crate::CanvasDiagnostics) {
        d.revisions = self.revisions;
        d.scene_rev = self.scene_rev;
        d.last_sync_kind = self.last_sync_kind;
        (d.total_nodes, d.total_edges) = self.scene_counts();
        d.selected_nodes = self.selection.nodes.len();
        d.selected_edges = self.selection.edges.len() + self.selection.structural_branches.len();
        d.measured_nodes = self
            .nodes
            .values()
            .filter(|n| n.measured_size().is_some())
            .count();
        d.measured_ports = self.port_geometry.len();
        d.cached_routes = self.routes.len() + self.structural_routes.len();
        d.dirty_edges = self.dirty_edges.bounds.len()
            + self.unbounded_dirty_edges.len()
            + self
                .dirty_edges
                .pending
                .iter()
                .filter(|id| {
                    !self.dirty_edges.bounds.contains_key(id)
                        && !self.unbounded_dirty_edges.contains(id)
                })
                .count();
        d.parallel_ranks = self.parallel_ranks.len();
        d.content_bounds_cached = self.cached_content_bounds.is_some();
        d.node_index_entries = self.node_index.entry_count();
        d.edge_index_entries = self.edge_index.entry_count();
        d.spatial_cells = self.node_index.cell_count()
            + self.edge_index.cell_count()
            + self.port_index.cell_count()
            + self.structural_index.cell_count();
        d.spatial_levels = self.node_index.level_count()
            + self.edge_index.level_count()
            + self.port_index.level_count()
            + self.structural_index.level_count();
    }

    pub(crate) fn scene_counts(&self) -> (usize, usize) {
        (
            self.nodes.len(),
            self.edge_fingerprints.len() + self.structural_routes.len(),
        )
    }

    pub(crate) fn advance_camera(&mut self) {
        self.revisions.camera = self.revisions.camera.wrapping_add(1);
        self.scene_rev = self.scene_rev.wrapping_add(1);
    }

    pub(crate) fn advance_selection(&mut self) {
        self.prune_lineage();
        self.revisions.selection = self.revisions.selection.wrapping_add(1);
        self.scene_rev = self.scene_rev.wrapping_add(1);
    }

    pub(crate) fn advance_scene_rev(&mut self) {
        self.revisions.chrome = self.revisions.chrome.wrapping_add(1);
        self.scene_rev = self.scene_rev.wrapping_add(1);
    }

    pub(crate) fn touch_scene(&mut self) {
        self.clear_drop_labels();
        self.revisions.geometry = self.revisions.geometry.wrapping_add(1);
        self.cached_content_bounds = None;
        self.scene_rev = self.scene_rev.wrapping_add(1);
    }

    pub(crate) fn clear_drop_labels(&mut self) {
        if self.drop_labels.take().is_some() {
            self.label_generation = self.label_generation.wrapping_add(1);
        }
    }

    pub(crate) fn has_label_slot(&self, edge: EdgeId, index: usize, empty: bool) -> bool {
        self.edge_fingerprints.get(&edge).is_some_and(|fp| {
            !fp.hidden
                && if index == 0 {
                    empty || fp.primary_label
                } else {
                    index <= fp.extra_placements.len()
                }
        })
    }

    pub(crate) fn set_drop_labels(
        &mut self,
        hits: &std::sync::Arc<crate::FrameHits>,
        revisions: Option<crate::GraphRevisions>,
        include_empty: bool,
    ) {
        self.label_generation = self.label_generation.wrapping_add(1);
        self.drop_labels = Some(DropLabels {
            include_empty,
            hits: hits.clone(),
            viewport: self.viewport,
            revisions,
        });
    }

    pub(crate) fn drop_label_valid(&self, edge: &crate::EdgeFacts<'_>, slot: usize) -> bool {
        let empty = self.drop_labels.as_ref().is_some_and(|l| l.include_empty);
        edge.label_at(slot)
            .map_or(slot == 0 && empty, |(text, _)| empty || !text.is_empty())
    }

    pub(crate) fn drop_label_hits<S: crate::GraphSource + ?Sized>(
        &self,
        source: &S,
    ) -> Option<&crate::FrameHits> {
        let labels = self.drop_labels.as_ref()?;
        (self.last_sync?.0 == source.document_key()
            && labels.viewport == self.viewport
            && labels.revisions == source.revisions())
        .then_some(&labels.hits)
    }
}

/// Inline primary anchor and optional extra slots in authored order.
#[derive(Debug, Clone, PartialEq)]
pub struct LabelAnchors {
    primary: crate::EdgePathSample,
    extra: Vec<crate::EdgePathSample>,
}
impl LabelAnchors {
    pub fn iter(&self) -> impl Iterator<Item = &crate::EdgePathSample> {
        std::iter::once(&self.primary).chain(&self.extra)
    }
    pub fn len(&self) -> usize {
        1 + self.extra.len()
    }
    pub const fn is_empty(&self) -> bool {
        false
    }
}
impl std::ops::Index<usize> for LabelAnchors {
    type Output = crate::EdgePathSample;
    fn index(&self, i: usize) -> &Self::Output {
        if i == 0 {
            &self.primary
        } else {
            &self.extra[i - 1]
        }
    }
}
impl CanvasView {
    pub(crate) fn retained_route(&self, id: crate::ViewEdgeId) -> Option<RetainedRoute> {
        match id {
            crate::ViewEdgeId::Authored(e) => {
                self.routes.get(&e).cloned().map(RetainedRoute::Authored)
            }
            crate::ViewEdgeId::Structural(n) => self
                .structural_routes
                .get(&n)
                .cloned()
                .map(RetainedRoute::Structural),
        }
    }
}
#[derive(Clone, Debug)]
pub(crate) enum RetainedRoute {
    Authored(std::sync::Arc<CachedEdgeRoute>),
    Structural(std::sync::Arc<CachedStructuralRoute>),
}
impl RetainedRoute {
    pub(crate) fn path(&self) -> &crate::EdgePath {
        match self {
            Self::Authored(r) => &r.path,
            Self::Structural(r) => &r.path,
        }
    }
}

#[derive(Debug, Default)]
struct LiveGeometryScratch {
    affected: rustc_hash::FxHashSet<NodeId>,
    wings: Vec<NodeId>,
    visited: rustc_hash::FxHashSet<NodeId>,
    hull_rects: Vec<CanvasRect>,
    hull_segments: Vec<crate::EdgePathSegment>,
    port_owners: FxHashSet<NodeId>,
    hull: crate::HullScratch,
    recycled_hulls: Vec<crate::RoundedHull>,
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emphasis_reuses_reach_until_selection_topology_or_visibility_changes() {
        use crate::{Edge, Graph, Node};
        use std::sync::Arc;
        let mut graph: Graph = Graph::new();
        let a = graph.add_node(Node::new("a", CanvasPoint::default(), ()));
        let b =
            graph.add_node(Node::new("b", CanvasPoint::new(400., 0.), ()).with_branch_parent(a, 0));
        let e = graph.add_edge(Edge::between_nodes(a, b));
        let mut graph = crate::GraphStore::new(graph);
        let mut view = CanvasView::new();
        view.sync_graph(&graph);
        view.selection_mut().select_node(a, SelectionMode::Replace);
        view.set_emphasis_mode(EmphasisMode::selection_neighborhood(1));
        let first = view.cached_emphasis(&graph).unwrap();
        assert!(first.nodes.contains(&b));
        view.set_viewport(ViewportTransform::new(CanvasPoint::new(70., 30.), 0.7).unwrap());
        view.sync_graph(&graph);
        assert!(Arc::ptr_eq(&first, &view.cached_emphasis(&graph).unwrap()));
        view.set_view_collapsed(&graph, a, Some(true));
        assert!(!view.cached_emphasis(&graph).unwrap().nodes.contains(&b));
        view.set_view_collapsed(&graph, a, None);
        assert!(view.cached_emphasis(&graph).unwrap().nodes.contains(&b));
        let mut raw = graph.graph().clone();
        let initial = view.cached_emphasis(&raw).unwrap();
        assert!(initial.nodes.contains(&b));
        raw.remove_edge(e);
        assert!(!view.cached_emphasis(&raw).unwrap().nodes.contains(&b));
        graph.delete([], [e]);
        view.sync_graph(&graph);
        assert!(!view.cached_emphasis(&graph).unwrap().nodes.contains(&b));
        view.selection_mut().select_node(b, SelectionMode::Replace);
        assert!(view.cached_emphasis(&graph).unwrap().nodes.contains(&b));
        view.set_emphasis_mode(EmphasisMode::None);
        assert!(view.cached_emphasis(&graph).is_none());
    }

    #[test]
    fn coarse_bounds_cover_parallel_controls_trunks_and_label_anchors() {
        use crate::{Edge, EdgeLabelPlacement, Graph, Node};
        let mut graph: Graph = Graph::new();
        let a = graph.add_node(Node::new("card", CanvasPoint::new(1200., -400.), ()));
        let b = graph.add_node(Node::new("card", CanvasPoint::new(-800., 1900.), ()));
        let center = Some(CanvasPoint::new(-7000., 8100.));
        for route in [
            EdgeRoute::Straight,
            EdgeRoute::bezier_with_curvature(2.0),
            EdgeRoute::bezier_with_curvature(2.0).with_center(center),
            EdgeRoute::arc(-4.0),
            EdgeRoute::arc(-4.0).with_center(center),
            EdgeRoute::mindmap_branch(),
            EdgeRoute::orthogonal().with_center(center),
            EdgeRoute::smooth_step().with_center(center),
            EdgeRoute::ForkSpine {
                spine_offset: 5000.,
                border_radius: 80.,
            },
            EdgeRoute::polyline(),
        ] {
            for target_side in [
                HandlePosition::Left,
                HandlePosition::Right,
                HandlePosition::Top,
            ] {
                let mut edge = Edge::with_anchors(
                    a,
                    EdgeAnchor::side(HandlePosition::Right),
                    b,
                    EdgeAnchor::side(target_side),
                    (),
                )
                .with_route(route)
                .with_label_placement(EdgeLabelPlacement::along_path(0.4).with_normal_offset(130.));
                if route == EdgeRoute::polyline() {
                    edge.waypoints = vec![
                        CanvasPoint::new(-9000., 6000.),
                        CanvasPoint::new(1200., -390.),
                    ];
                }
                graph.add_edge(edge);
            }
        }
        let mut view = CanvasView::new();
        view.sync_graph(&graph);
        assert!(view.unbounded_dirty_edges.is_empty());
        let coarse = view.dirty_edges.bounds.clone();
        assert_eq!(coarse.len(), graph.edges.len());
        let rev = view.scene_rev();
        view.refresh_routes(&graph);
        assert_eq!(view.scene_rev(), rev);
        for (id, bounds) in coarse {
            let route = view.edge_route(id).unwrap();
            assert!(
                bounds.contains_rect(route.bounds.expand(route.interaction_width * 0.5).unwrap()),
                "{:?}",
                graph.edges[&id].route
            );
        }
    }

    #[test]
    fn spacing_invalidates_only_parallel_groups_and_placement_only_its_edge() {
        use crate::{Edge, EdgeLabelPlacement, Graph, Node};

        let mut graph: Graph = Graph::new();
        let mut card = |x| graph.add_node(Node::new("card", CanvasPoint::new(x, 0.0), ()));
        let a = card(0.0);
        let b = card(400.0);
        let c = card(800.0);
        let first = graph.add_edge(Edge::between_nodes(a, b).with_route(EdgeRoute::Straight));
        let reverse = graph.add_edge(Edge::between_nodes(b, a).with_route(EdgeRoute::Straight));
        let single = graph.add_edge(Edge::between_nodes(b, c));
        let mut view = CanvasView::new();
        view.sync_graph(&graph);
        view.refresh_routes(&graph);
        let original = view.edge_route(first).unwrap().path.clone();
        let revision = view.scene_rev();
        assert_eq!(view.parallel_edge_spacing(), 22.0);
        for spacing in [22.0, -0.1, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert!(!view.set_parallel_edge_spacing(spacing));
        }
        assert_eq!(view.scene_rev(), revision);
        assert!(view.dirty_edges.bounds.is_empty());
        assert!(view.dirty_edges.pending.is_empty());
        assert!(view.set_parallel_edge_spacing(0.0));
        assert_ne!(view.scene_rev(), revision);
        assert_eq!(view.dirty_edges.bounds.len(), 2);
        assert!(view.dirty_edges.bounds.contains_key(&first));
        assert!(view.dirty_edges.bounds.contains_key(&reverse));
        assert!(!view.dirty_edges.bounds.contains_key(&single));
        view.refresh_routes(&graph);
        let straight = &view.edge_route(first).unwrap().path;
        assert_ne!(straight.commands, original.commands);
        assert_eq!(
            straight.label.point,
            view.edge_route(reverse).unwrap().path.label.point
        );
        assert!(view.set_parallel_edge_spacing(44.0));
        view.refresh_routes(&graph);
        assert_ne!(
            view.edge_route(first).unwrap().path.commands,
            original.commands
        );

        graph.edges.get_mut(&first).unwrap().label_placement = EdgeLabelPlacement::along_path(0.2);
        view.sync_graph(&graph);
        assert_eq!(
            view.dirty_edges.bounds.keys().copied().collect::<Vec<_>>(),
            [first]
        );
        view.refresh_routes(&graph);
        for point in [CanvasPoint::new(120., 20.), CanvasPoint::new(150., 40.)] {
            let edge = graph.edges.get_mut(&first).unwrap();
            edge.route = EdgeRoute::orthogonal().with_center(Some(point));
            edge.waypoints = vec![point];
            view.sync_graph(&graph);
            assert_eq!(
                view.dirty_edges.bounds.keys().copied().collect::<Vec<_>>(),
                [first]
            );
            view.refresh_routes(&graph);
        }
    }

    #[test]
    fn high_vertex_hull_crosses_a_thin_selection_band() {
        let members: Vec<_> = (0..512)
            .map(|i| {
                let angle = std::f32::consts::TAU * i as f32 / 512.;
                CanvasRect::new(
                    CanvasPoint::new(10000. * angle.cos(), 10000. * angle.sin()),
                    CanvasSize::new(2., 2.),
                )
            })
            .collect();
        let hull = crate::compute_rounded_hull(&members, 5., 2.).unwrap();
        assert!(hull.vertices().len() > 256);
        assert!(CanvasView::new().hull_crosses_region(
            &hull,
            &[CanvasPoint::default(), CanvasPoint::new(12000., 0.)]
        ));
    }

    #[test]
    fn unshifted_waypoints_borrow_the_document_slice() {
        let waypoints = [
            CanvasPoint::new(100.0, 90.0),
            CanvasPoint::new(210.0, 170.0),
        ];
        let shift = CanvasPoint::new(20.0, 15.0);
        let Cow::Borrowed(original) = translated_waypoints(&waypoints, None) else {
            panic!("Unchanged waypoints were allocated");
        };
        assert!(std::ptr::eq(original, waypoints.as_slice()));
        assert!(matches!(
            translated_waypoints(&[], Some(shift)),
            Cow::Borrowed([])
        ));
        let Cow::Owned(shifted) = translated_waypoints(&waypoints, Some(shift)) else {
            panic!("Translated waypoints must be owned");
        };
        assert_eq!(shifted, waypoints.map(|point| point + shift));
    }

    #[test]
    fn cold_inherited_view_sync_delta_and_geometry_update_populate_indexes() {
        let mut graph: crate::Graph = crate::Graph::new();
        let a = graph.add_node(
            crate::Node::new("a", CanvasPoint::new(40.0, 100.0), ())
                .with_sizing(crate::NodeSizing::auto()),
        );
        let b = graph.add_node(
            crate::Node::new("b", CanvasPoint::new(240.0, 100.0), ())
                .with_fixed_size(CanvasSize::new(100.0, 60.0)),
        );
        let edge = graph.add_edge(crate::Edge::between_nodes(a, b));
        let store = crate::GraphStore::new(graph);

        let mut parent = CanvasView::new();
        parent.sync_graph(&store);
        parent.set_node_lod_override(a, Some(crate::NodeLod::Compact));

        let mut delta_view = CanvasView::new();
        let mut parent_a = parent.clone();
        delta_view.inherit_state(&mut parent_a);
        assert_eq!(
            delta_view.node_lod_override(a),
            Some(crate::NodeLod::Compact)
        );
        delta_view.sync_delta(&store, &crate::GraphDelta::default());
        assert!(delta_view.is_node_effectively_visible(a));
        assert!(delta_view.is_node_effectively_visible(b));

        let mut geom_view = CanvasView::new();
        let mut parent_b = parent;
        geom_view.inherit_state(&mut parent_b);
        assert!(
            geom_view
                .update_node_geometry(
                    &store,
                    a,
                    CanvasRect::new(CanvasPoint::new(40.0, 100.0), CanvasSize::new(140.0, 72.0)),
                    None,
                    crate::MeasurementKind::Canonical,
                )
                .geometry
        );
        assert!(geom_view.dirty_edges.pending.contains(&edge));
        assert_eq!(geom_view.node_size(a), Some(CanvasSize::new(140.0, 72.0)));
    }
}
