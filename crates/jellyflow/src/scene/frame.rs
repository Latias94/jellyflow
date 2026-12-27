use rustc_hash::FxHashSet;

use crate::geometry::{CanvasPoint, CanvasRect, CanvasSize, ViewRect, ViewSize};
use crate::ids::{EdgeId, GraphId, NodeId};
use crate::interaction::InteractionPresentation;
use crate::policy::GraphPolicy;
use crate::profile::{CanvasProfile, SceneSettings};
use crate::store::{GraphRevisions, GraphSource};
use crate::view::{CanvasView, MeasuredPort, MeasurementKind};
use crate::viewport::ViewportTransform;

use super::MiniMapPlacement;
use super::hit::{active_connect_handle, connect_handles};
use super::{
    BendHandleItem, EdgeLabelItem, EdgePaintPlan, HitPlan, MiniMapProjection,
    NodeConnectHandleItem, NodeLayoutItem, NodeLod, ReconnectKnobItem, RenderLayoutOptions,
    ResizeHandleItem, ViewPoint, viewport_rect,
};

/// Whether a host layout pass reported the card's complete measured port set.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub enum PortMeasurement {
    /// No port geometry was reported during this pass.
    #[default]
    Unreported,
    /// The card reports an empty set. Previous measured ports are cleared.
    Empty,
    /// Complete port rectangles and sides, in node-local canvas coordinates.
    Measured(Vec<MeasuredPort>),
}

/// The measured size and port geometry of a mounted card, in canvas units.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct NodeMeasurement {
    pub node: NodeId,
    pub size: CanvasSize,
    pub ports: PortMeasurement,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
#[non_exhaustive]
pub enum PortMeasurementRef<'a> {
    #[default]
    Unreported,
    Empty,
    Measured(&'a [MeasuredPort]),
}
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct NodeMeasurementRef<'a> {
    pub node: NodeId,
    pub size: CanvasSize,
    pub ports: PortMeasurementRef<'a>,
}
impl<'a> NodeMeasurementRef<'a> {
    pub const fn new(node: NodeId, size: CanvasSize, ports: PortMeasurementRef<'a>) -> Self {
        Self { node, size, ports }
    }
}
pub(crate) trait Measurement {
    fn borrowed(&self) -> NodeMeasurementRef<'_>;
}
impl Measurement for NodeMeasurement {
    fn borrowed(&self) -> NodeMeasurementRef<'_> {
        self.as_ref()
    }
}
impl Measurement for NodeMeasurementRef<'_> {
    fn borrowed(&self) -> NodeMeasurementRef<'_> {
        *self
    }
}
impl NodeMeasurement {
    pub fn as_ref(&self) -> NodeMeasurementRef<'_> {
        NodeMeasurementRef::new(
            self.node,
            self.size,
            match &self.ports {
                PortMeasurement::Unreported => PortMeasurementRef::Unreported,
                PortMeasurement::Empty => PortMeasurementRef::Empty,
                PortMeasurement::Measured(p) => PortMeasurementRef::Measured(p),
            },
        )
    }
    #[must_use]
    pub const fn new(node: NodeId, size: CanvasSize, ports: PortMeasurement) -> Self {
        Self { node, size, ports }
    }
}

/// Phase A. Contains the cards the host should mount or measure before completing a frame.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct MountPlan {
    pub viewport: ViewportTransform,
    pub viewport_size: ViewSize,
    pub lod: NodeLod,
    pub backdrop_nodes: Vec<NodeLayoutItem>,
    pub foreground_nodes: Vec<NodeLayoutItem>,
    pub measure_only_nodes: Vec<NodeLayoutItem>,
    pub visible_edges: Vec<EdgeId>,
    pub presentation: InteractionPresentation,
    pub(crate) token: crate::engine::MountToken,
    pub(crate) redraw: u64,
    pub(crate) handles: super::hit::ConnectHandles,
    active: FxHashSet<EdgeId>,
    canonical: FxHashSet<NodeId>,
    scratch: super::node_layout::NodeScratch,
    pub(crate) frame_rev: u64,
    pub(crate) document: crate::DocumentKey,
    pub(crate) revisions: Option<GraphRevisions>,
    scene_rev: u64,
    pub(crate) presentation_rev: u64,
    pub(crate) pointer_sample: Option<crate::PointerSample>,
    pub(crate) route_budget: crate::view::FrameRouteBudget,
    dirty_before: u64,
    offscreen_labels: Vec<EdgeId>,
    pub(crate) live: crate::view::LiveGeometry,
    options: RenderLayoutOptions,
}

/// Reuse both sides of the geometry swap with the engine's deferred hit plan.
#[derive(Debug, Clone, Default)]
pub(crate) struct InputGeometryScratch {
    live: crate::view::LiveGeometry,
    active: FxHashSet<EdgeId>,
    visible: Vec<EdgeId>,
    extra: Vec<EdgeId>,
    budget: crate::view::FrameRouteBudget,
}

impl Default for MountPlan {
    fn default() -> Self {
        Self {
            viewport: Default::default(),
            viewport_size: Default::default(),
            lod: Default::default(),
            backdrop_nodes: Default::default(),
            foreground_nodes: Default::default(),
            measure_only_nodes: Default::default(),
            visible_edges: Default::default(),
            presentation: Default::default(),
            token: Default::default(),
            frame_rev: Default::default(),
            document: crate::DocumentKey::new(GraphId::default(), None),
            revisions: Default::default(),
            scene_rev: Default::default(),
            presentation_rev: Default::default(),
            pointer_sample: Default::default(),
            route_budget: Default::default(),
            dirty_before: Default::default(),
            offscreen_labels: Default::default(),
            live: Default::default(),
            options: Default::default(),
            handles: Default::default(),
            active: Default::default(),
            canonical: Default::default(),
            scratch: Default::default(),
            redraw: 0,
        }
    }
}
impl MountPlan {
    /// Set the maximum screen-space extent of custom edge ink beyond its centerline.
    /// Call before begin_frame_into. The hint survives reuse, and includes caps,
    /// markers and halo. The default overscan is 32 logical pixels.
    pub fn set_edge_paint_margin_px(&mut self, margin: f32) {
        self.route_budget.paint_margin = if margin.is_finite() {
            margin.max(0.)
        } else {
            0.
        };
    }
    pub fn clear(&mut self) {
        self.clear_geometry();
        self.presentation.clear();
    }
    pub(crate) fn clear_geometry(&mut self) {
        self.viewport = Default::default();
        self.viewport_size = Default::default();
        self.lod = Default::default();
        self.active.clear();
        self.pointer_sample = None;
        self.token = Default::default();
        self.backdrop_nodes.clear();
        self.foreground_nodes.clear();
        self.measure_only_nodes.clear();
        self.visible_edges.clear();
        self.offscreen_labels.clear();
        self.canonical.clear();
        self.handles = Default::default();
        self.route_budget.clear_pending();
        self.route_budget.deferred = false;
        self.frame_rev = 0;
        self.revisions = None;
    }
    #[must_use]
    pub const fn document(&self) -> GraphId {
        self.document.source_id()
    }

    #[must_use]
    pub const fn revisions(&self) -> Option<GraphRevisions> {
        self.revisions
    }

    #[must_use]
    pub const fn frame_rev(&self) -> u64 {
        self.frame_rev
    }

    pub(crate) const fn scene_rev(&self) -> u64 {
        self.scene_rev
    }
}

/// Work represented by a completed frame.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct FrameStats {
    pub total_nodes: usize,
    pub visible_nodes: usize,
    pub culled_nodes: usize,
    pub measure_only_nodes: usize,
    pub total_edges: usize,
    pub culled_edges: usize,
    pub edges_reused_from_mount: usize,
    pub dirty_edges_resolved: usize,
    pub zoom_frozen_nodes: usize,

    /// Backdrop and foreground cards attached to the scene.
    pub mounted_nodes: usize,
    /// Authored edge candidates and visible derived branches.
    pub visible_edges: usize,
    /// Authored and derived edges with a paintable route in this frame.
    pub routed_edges: usize,
    pub lod: NodeLod,
}

/// Owners whose canonical card size or measured port set changed during this frame.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct MeasurementDelta {
    pub nodes: Vec<NodeId>,
    pub ports: Vec<NodeId>,
}

impl MeasurementDelta {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty() && self.ports.is_empty()
    }
}

/// Phase B. Post-measurement geometry and the corresponding paint and input plans.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct FramePlan {
    pub safe_insets: crate::ViewInsets,
    pub mount_accepted: bool,
    pub stats: FrameStats,
    /// This frame's accepted measurements changed canonical geometry.
    pub geometry_measured: bool,
    pub measurement_delta: MeasurementDelta,
    pub viewport: ViewportTransform,
    pub viewport_size: ViewSize,
    pub lod: NodeLod,
    pub frame_rev: u64,
    pub presentation: InteractionPresentation,
    pub backdrop_nodes: Vec<NodeLayoutItem>,
    pub foreground_nodes: Vec<NodeLayoutItem>,
    pub edge_plan: EdgePaintPlan,

    pub group_resize_bounds: Option<ViewRect>,

    /// Source affordance for a wire drawn from a node side.
    pub active_connect_handle: Option<NodeConnectHandleItem>,

    pub selection_screen_bounds: Option<ViewRect>,
    pub container_drag_header_height: Option<f32>,
    pub editing_node: Option<NodeId>,
    pub hovered_node_rect: Option<(NodeId, ViewRect)>,
    pub hovered_edge_midpoint: Option<(EdgeId, ViewPoint)>,
    pub hovered_edge_tangent: Option<ViewPoint>,
    pub minimap_projection: Option<MiniMapProjection>,
    pub hit_plan: HitPlan,
    pub drop_preview_opacity: f32,
    pub exiting_nodes: Vec<super::ExitingNodeItem>,
    pub exiting_edges: Vec<super::ExitingEdgeItem>,
    pub exiting_trunks: Vec<super::ExitingTrunkItem>,

    pub keyboard_focus_visible: bool,
}

impl FramePlan {
    /// Copy cached edge paths into the frame. Returns false if a route is missing.
    pub fn detach(&mut self, view: &crate::CanvasView) -> bool {
        self.edge_plan.detach(view)
    }

    pub(crate) fn handle_radius(&self) -> f32 {
        self.hit_plan.geometry.handle_radius
    }
    pub fn effective_safe_view_rect(&self) -> Option<ViewRect> {
        crate::ViewportMetrics::new(self.viewport, self.viewport_size, self.safe_insets)
            .effective_safe_view_rect()
    }
    pub(super) fn node_obstacles(&self) -> impl Iterator<Item = (ViewRect, bool)> + '_ {
        self.foreground_nodes
            .iter()
            .chain(&self.backdrop_nodes)
            .filter_map(|n| {
                let header = n.is_container && !n.container_collapsed;
                node_obstacle(
                    n.screen_rect(),
                    header,
                    self.container_drag_header_height,
                    self.viewport.zoom,
                )
                .map(|r| (r, header))
            })
    }
    pub(super) fn hud_obstacles(&self) -> impl Iterator<Item = ViewRect> + '_ {
        self.hit_plan
            .occluders
            .iter()
            .copied()
            .chain(self.minimap_projection.map(|p| p.panel_rect))
    }
    pub fn label_obstacles(&self) -> impl Iterator<Item = ViewRect> + '_ {
        self.label_obstacles_with_hits(&self.hit_plan.hits)
    }
    pub fn label_obstacles_with_hits<'a>(
        &'a self,
        hits: &'a super::FrameHits,
    ) -> impl Iterator<Item = ViewRect> + 'a {
        self.node_obstacles()
            .map(|(r, _)| r)
            .chain(hits.header_rects())
            .chain(self.hud_obstacles())
    }
    pub fn indicator_obstacles(&self, safe: ViewRect) -> impl Iterator<Item = ViewRect> + '_ {
        self.label_obstacles()
            .chain(self.hit_plan.hits.visual_labels())
            .filter(move |r| r.intersects(safe))
    }

    /// Copies this frame's offscreen indicators into `out`, collects canonical obstacles into
    /// `obstacles`, and places measured pills inside `safe` without steady-state allocations.
    pub fn place_offscreen_indicators_into(
        &self,
        safe: ViewRect,
        measured: &[ViewSize],
        out: &mut Vec<super::OffscreenIndicatorItem>,
        obstacles: &mut Vec<ViewRect>,
    ) {
        self.place_offscreen_indicators_with_hits_into(
            safe,
            measured,
            &self.hit_plan.hits,
            &[],
            out,
            obstacles,
        );
    }
    /// Retain canonical slot order through measurement, placement and suppression.
    pub fn place_offscreen_indicators_with_hits_into(
        &self,
        safe: ViewRect,
        measured: &[ViewSize],
        hits: &super::FrameHits,
        placed: &[ViewRect],
        out: &mut Vec<super::OffscreenIndicatorItem>,
        obstacles: &mut Vec<ViewRect>,
    ) {
        out.clear();
        obstacles.clear();
        let items = self.offscreen_indicators();
        if items.is_empty() || !safe.is_positive_finite() {
            return;
        }
        out.extend_from_slice(items);
        obstacles.extend(
            self.label_obstacles_with_hits(hits)
                .chain(hits.visual_labels())
                .filter(|r| safe.intersects(*r)),
        );
        obstacles.extend_from_slice(placed);
        place_offscreen_indicators(safe, out, measured, obstacles);
    }

    pub fn clear(&mut self) {
        self.safe_insets = Default::default();
        self.mount_accepted = false;
        self.frame_rev = 0;
        self.stats = Default::default();
        self.geometry_measured = false;
        self.measurement_delta.nodes.clear();
        self.measurement_delta.ports.clear();
        self.backdrop_nodes.clear();
        self.foreground_nodes.clear();
        self.exiting_nodes.clear();
        self.exiting_edges.clear();
        self.exiting_trunks.clear();
        self.presentation.clear();
        self.edge_plan.clear();
        self.hit_plan.clear();
        self.group_resize_bounds = None;
        self.active_connect_handle = None;
        self.selection_screen_bounds = None;
        self.editing_node = None;
        self.hovered_node_rect = None;
        self.hovered_edge_midpoint = None;
        self.hovered_edge_tangent = None;
        self.container_drag_header_height = None;
        self.minimap_projection = None;
        self.keyboard_focus_visible = false;
        self.drop_preview_opacity = 0.;
        self.viewport = Default::default();
        self.viewport_size = Default::default();
        self.lod = Default::default();
    }
    pub fn resize_handles(&self) -> &[ResizeHandleItem] {
        &self.hit_plan.geometry.chrome.resize
    }
    pub fn group_resize_handles(&self) -> &[ResizeHandleItem] {
        &self.hit_plan.geometry.chrome.group_resize
    }
    pub fn bend_handles(&self) -> &[BendHandleItem] {
        &self.hit_plan.geometry.chrome.bends
    }
    pub fn reconnect_knobs(&self) -> &[ReconnectKnobItem] {
        &self.hit_plan.geometry.chrome.reconnect
    }
    pub fn branch_reconnect_knobs(&self) -> &[(NodeId, crate::ViewPoint)] {
        &self.hit_plan.geometry.chrome.branch_handles
    }
    pub fn connect_handles(&self) -> &[NodeConnectHandleItem] {
        &self.hit_plan.geometry.chrome.connects
    }
    pub fn edge_labels(&self) -> &[EdgeLabelItem] {
        &self.hit_plan.geometry.chrome.labels
    }
    pub fn offscreen_indicators(&self) -> &[super::OffscreenIndicatorItem] {
        &self.hit_plan.geometry.chrome.indicators
    }

    #[must_use]
    pub const fn stats(&self) -> FrameStats {
        self.stats
    }

    /// Register only painted bounds. Empty or occluded slots remain explicitly suppressed.
    pub fn publish_indicator_bounds(
        &self,
        hits: &mut super::FrameHits,
        item: &super::OffscreenIndicatorItem,
        placed: &[ViewRect],
    ) -> bool {
        let rect = item.screen_rect;
        if !rect.is_positive_finite()
            || !self
                .effective_safe_view_rect()
                .is_some_and(|safe| crate::geometry::contains_rect(safe, rect))
            || self
                .hud_obstacles()
                .chain(placed.iter().copied())
                .any(|r| r.intersects(rect))
        {
            hits.suppress_offscreen_indicator(item.representative);
            false
        } else {
            hits.push_offscreen_indicator(item.representative, rect);
            true
        }
    }

    /// Final outline using this frame's drag, resize and layout presentation.
    #[must_use]
    pub fn container_hull(&self, container: NodeId) -> Option<&crate::RoundedHull> {
        self.hit_plan.hulls().get(container)
    }

    /// Returns the hovered foreground adornment slot for `node` on this frame, if any.
    #[must_use]
    pub fn hovered_adornment_slot(&self, node: NodeId) -> Option<u32> {
        self.presentation.hovered_adornment_slot(node)
    }
}

impl CanvasView {
    pub(crate) fn mount_plan<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        policy: &GraphPolicy,
        options: RenderLayoutOptions,
        frame_rev: u64,
        out: &mut MountPlan,
    ) {
        out.options = options;
        out.frame_rev = frame_rev;
        out.dirty_before = self.dirty_resolutions();
        if out.document != source.document_key() {
            out.route_budget.spare.clear();
            out.live.structural.spare.clear();
        }
        out.document = source.document_key();
        out.revisions = source.revisions();
        out.scene_rev = self.scene_rev();
        let mut layout = super::RenderLayoutPlan {
            foreground_nodes: std::mem::take(&mut out.foreground_nodes),
            backdrop_nodes: std::mem::take(&mut out.backdrop_nodes),
            measure_only_nodes: std::mem::take(&mut out.measure_only_nodes),
            ..Default::default()
        };
        self.build_node_layout_into(
            source,
            &out.presentation,
            policy,
            options,
            &mut layout,
            &mut out.scratch,
        );
        out.viewport = layout.viewport;
        out.viewport_size = layout.viewport_size;
        out.lod = layout.lod;
        out.foreground_nodes = layout.foreground_nodes;
        out.backdrop_nodes = layout.backdrop_nodes;
        out.measure_only_nodes = layout.measure_only_nodes;
        (out.visible_edges, out.offscreen_labels, out.live) = self.scene_edges_reusing(
            source,
            viewport_rect(options.viewport_size),
            &out.presentation,
            options.include_unlabeled_edge_labels,
            (
                std::mem::take(&mut out.visible_edges),
                std::mem::take(&mut out.offscreen_labels),
                std::mem::take(&mut out.live),
            ),
            &mut out.active,
            &mut out.route_budget,
        );
    }
    pub(crate) fn flush_measurements<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        mount: &mut MountPlan,
        measurements: impl IntoIterator<Item = impl Measurement>,
        delta: &mut MeasurementDelta,
    ) -> bool {
        if mount.document != source.document_key()
            || mount.revisions != source.revisions()
            || mount.viewport != self.viewport()
            || mount.scene_rev() != self.scene_rev()
        {
            return false;
        }
        let mut measurements = measurements.into_iter().peekable();
        if measurements.peek().is_none() {
            return Default::default();
        }
        let canonical = &mut mount.canonical;
        canonical.clear();
        canonical.extend(
            mount
                .foreground_nodes
                .iter()
                .chain(&mount.backdrop_nodes)
                .chain(&mount.measure_only_nodes)
                .filter(|item| item.accepts_canonical_measurement())
                .map(|item| item.id),
        );
        let mut changed = false;
        for measurement in measurements {
            let measurement = measurement.borrowed();
            if !canonical.contains(&measurement.node) {
                continue;
            }
            let ports = match measurement.ports {
                PortMeasurementRef::Unreported => None,
                PortMeasurementRef::Empty => Some(&[][..]),
                PortMeasurementRef::Measured(p) => Some(p),
            };
            let before = self.node_size(measurement.node);
            let update = self.update_node_geometry(
                source,
                measurement.node,
                CanvasRect::new(CanvasPoint::default(), measurement.size),
                ports,
                MeasurementKind::Canonical,
            );
            changed |= update.geometry;
            if before != self.node_size(measurement.node) {
                delta.nodes.push(measurement.node);
            }
            if update.ports {
                delta.ports.push(measurement.node);
            }
        }
        if changed {
            self.refresh_hulls([]);
        }
        for owners in [&mut delta.nodes, &mut delta.ports] {
            owners.sort_unstable();
            owners.dedup();
        }
        changed
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn complete_frame<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        policy: &GraphPolicy,
        profile: &CanvasProfile,
        mount: &mut MountPlan,
        out: &mut FramePlan,
        reuse: bool,
        minimap_projection: Option<MiniMapProjection>,
        occluders: &std::sync::Arc<[ViewRect]>,
    ) {
        let options = mount.options;
        let reuse =
            reuse && self.scene_rev() == mount.scene_rev() && self.viewport() == mount.viewport;
        std::mem::swap(&mut out.presentation, &mut mount.presentation);
        let presentation = &out.presentation;
        let (mut layout, offscreen_labels, mut live) = if reuse {
            let mut layout = super::RenderLayoutPlan {
                viewport: mount.viewport,
                viewport_size: options.viewport_size,
                lod: mount.lod,
                overview_mode: mount.lod == NodeLod::Overview,
                foreground_nodes: std::mem::take(&mut mount.foreground_nodes),
                backdrop_nodes: std::mem::take(&mut mount.backdrop_nodes),
                measure_only_nodes: std::mem::take(&mut mount.measure_only_nodes),
                visible_edges: std::mem::take(&mut mount.visible_edges),
                ..Default::default()
            };
            // The first canonical report may exactly match the fallback. Geometry stays
            // reusable, but the mounted item now has a measurement.
            if !out.measurement_delta.nodes.is_empty() {
                for item in layout
                    .foreground_nodes
                    .iter_mut()
                    .chain(&mut layout.backdrop_nodes)
                {
                    item.measured |= self.node_size(item.id).is_some();
                }
            }
            // A full sync already verified the spatial diff for unversioned
            // sources. Re-read non-spatial card flags without querying the grid.
            if mount.revisions.is_none() {
                for item in layout
                    .foreground_nodes
                    .iter_mut()
                    .chain(&mut layout.backdrop_nodes)
                {
                    if let Some(node) = source.node(item.id) {
                        item.muted = node.muted;
                        item.can_resize = self.can_resize_node(policy, &node);
                        item.can_drag = self.can_drag_node(policy, &node);
                        item.resizable = !item.container_collapsed && item.can_resize;
                        item.locked = node.locked;
                    }
                }
            }
            (
                layout,
                std::mem::take(&mut mount.offscreen_labels),
                std::mem::take(&mut mount.live),
            )
        } else {
            let mut layout = super::RenderLayoutPlan {
                foreground_nodes: std::mem::take(&mut mount.foreground_nodes),
                backdrop_nodes: std::mem::take(&mut mount.backdrop_nodes),
                measure_only_nodes: std::mem::take(&mut mount.measure_only_nodes),
                ..Default::default()
            };
            self.build_node_layout_into(
                source,
                presentation,
                policy,
                options,
                &mut layout,
                &mut mount.scratch,
            );
            let (edges, labels, live) = self.scene_edges_reusing(
                source,
                viewport_rect(options.viewport_size),
                presentation,
                options.include_unlabeled_edge_labels,
                (
                    std::mem::take(&mut mount.visible_edges),
                    std::mem::take(&mut mount.offscreen_labels),
                    std::mem::take(&mut mount.live),
                ),
                &mut mount.active,
                &mut mount.route_budget,
            );
            layout.visible_edges = edges;
            (layout, labels, live)
        };
        let chrome = &mut std::sync::Arc::get_mut(&mut out.hit_plan.geometry)
            .expect("exclusive frame geometry")
            .chrome;
        layout.resize_bands = std::mem::take(&mut chrome.resize_bands);
        layout.resize_bands.clear();
        layout.resize_handles = std::mem::take(&mut chrome.resize);
        layout.resize_handles.clear();
        layout.group_resize_handles = std::mem::take(&mut chrome.group_resize);
        layout.group_resize_handles.clear();
        layout.bend_handles = std::mem::take(&mut chrome.bends);
        layout.bend_handles.clear();
        layout.reconnect_knobs = std::mem::take(&mut chrome.reconnect);
        layout.reconnect_knobs.clear();
        layout.edge_labels = std::mem::take(&mut chrome.labels);
        layout.edge_labels.clear();
        self.fill_node_chrome(source, presentation, policy, options, &mut layout);
        self.fill_edge_chrome(
            source,
            presentation,
            policy,
            options,
            &mut layout,
            profile.scene.handle_hit_radius_px,
            true,
            Some(&live.edges),
            &offscreen_labels,
        );
        self.paint_edges(
            &live,
            source,
            presentation,
            &layout.visible_edges,
            viewport_rect(options.viewport_size).to_canvas_rect(self.viewport),
            options.edge_lod_policy,
            options.edge_crossings,
            &mut out.edge_plan,
        );
        out.hit_plan.occluders.clone_from(occluders);
        let clip = super::HandleClip::new(
            options.viewport_size,
            occluders,
            minimap_projection.map(|p| p.panel_rect),
        );
        let handles = if reuse {
            mount.handles
        } else {
            connect_handles(self, source, &live, profile, &layout, presentation, clip)
        };
        let active_connect_handle =
            active_connect_handle(self, profile, &layout, clip, presentation);
        let edge_plan = &out.edge_plan;
        let routed_branches = edge_plan
            .resting_edges
            .iter()
            .chain(&edge_plan.elevated_edges)
            .filter(|item| matches!(item.view_edge, crate::ViewEdgeId::Structural(_)))
            .count();
        let (total_nodes, total_edges) = self.scene_counts();
        let visible_nodes = layout.foreground_nodes.len() + layout.backdrop_nodes.len();
        let visible_edges = layout.visible_edges.len() + routed_branches;
        let stats = FrameStats {
            total_nodes,
            visible_nodes,
            mounted_nodes: visible_nodes,
            culled_nodes: total_nodes.saturating_sub(visible_nodes),
            measure_only_nodes: layout.measure_only_nodes.len(),
            total_edges,
            visible_edges,
            culled_edges: total_edges.saturating_sub(visible_edges),
            edges_reused_from_mount: if reuse { layout.visible_edges.len() } else { 0 },
            dirty_edges_resolved: self.dirty_resolutions().wrapping_sub(mount.dirty_before)
                as usize,
            zoom_frozen_nodes: if presentation.is_zooming() {
                layout
                    .foreground_nodes
                    .iter()
                    .chain(&layout.backdrop_nodes)
                    .filter(|item| item.zoom_measurement_frozen)
                    .count()
            } else {
                0
            },
            routed_edges: edge_plan.resting_edges.len() + edge_plan.elevated_edges.len(),
            lod: layout.lod,
        };
        self.publish_previews(
            &live,
            profile.frame_budget.max_dirty_routes_per_frame.is_some(),
        );
        out.hit_plan.build(
            &mut live,
            options,
            self,
            source,
            profile,
            &mut layout,
            presentation,
            &handles,
            minimap_projection.map(|projection| projection.panel_rect),
            false,
        );
        mount.live = live;
        let hovered_node_rect = presentation.hovered_node.and_then(|id| {
            if presentation.has_active_gesture() {
                return None;
            }
            layout
                .foreground_nodes
                .iter()
                .chain(&layout.backdrop_nodes)
                .find(|item| item.id == id && item.accepts_adornments())
                .map(|item| item.screen_rect())
                .filter(|rect| rect.intersects(viewport_rect(options.viewport_size)))
                .map(|rect| (id, rect))
        });
        out.editing_node = options.editing_node;
        out.safe_insets = profile.camera.safe_insets;
        out.drop_preview_opacity = f32::from(presentation.drop_preview.is_some());
        out.exiting_nodes.clear();
        out.exiting_edges.clear();
        out.exiting_trunks.clear();
        out.stats = stats;
        out.viewport = layout.viewport;
        out.viewport_size = layout.viewport_size;
        out.lod = layout.lod;
        out.frame_rev = mount.frame_rev;
        out.group_resize_bounds = layout.group_resize_bounds;
        out.active_connect_handle = active_connect_handle;
        out.selection_screen_bounds = layout.selection_screen_bounds;
        out.hovered_node_rect = hovered_node_rect;
        out.hovered_edge_midpoint = layout.hovered_edge_midpoint;
        out.hovered_edge_tangent = layout.hovered_edge_tangent;
        out.container_drag_header_height = profile.gestures.container_drag_header_height;
        out.minimap_projection = minimap_projection;
        mount.foreground_nodes =
            std::mem::replace(&mut out.foreground_nodes, layout.foreground_nodes);
        mount.backdrop_nodes = std::mem::replace(&mut out.backdrop_nodes, layout.backdrop_nodes);
        mount.measure_only_nodes = layout.measure_only_nodes;
        mount.visible_edges = layout.visible_edges;
        mount.offscreen_labels = offscreen_labels;
    }
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn rebuild_hit_plan_into<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        profile: &CanvasProfile,
        options: RenderLayoutOptions,
        presentation: InteractionPresentation,
        minimap: Option<ViewRect>,
        occluders: &std::sync::Arc<[ViewRect]>,
        hit: &mut HitPlan,
        scratch: &mut InputGeometryScratch,
    ) {
        let viewport_size = options.viewport_size;
        let viewport_rect = viewport_rect(viewport_size);
        if profile.frame_budget.max_dirty_routes_per_frame.is_some() {
            // Reserve the entire dirty-route allowance for the two formal frame phases.
            // All probes use the same straight previews as a budget-exhausted frame.
            scratch.budget.remaining = Some(0);
            (scratch.visible, scratch.extra, scratch.live) = self.scene_edges_reusing(
                source,
                viewport_rect,
                &presentation,
                profile.scene.include_unlabeled_edge_labels,
                (
                    std::mem::take(&mut scratch.visible),
                    std::mem::take(&mut scratch.extra),
                    std::mem::take(&mut scratch.live),
                ),
                &mut scratch.active,
                &mut scratch.budget,
            );
        } else {
            self.resolve_viewport_edges(source, viewport_rect);
            self.live_geometry_in_into(
                source,
                &presentation,
                super::chrome::edge_label_view_rect(viewport_size).to_canvas_rect(self.viewport()),
                &mut scratch.live,
                &mut scratch.active,
                &mut Default::default(),
            );
        }
        let viewport = self.viewport();
        let lod = options.resolve_lod(viewport.zoom);
        let mut layout = super::RenderLayoutPlan {
            viewport,
            viewport_size,
            lod,
            overview_mode: lod == NodeLod::Overview,
            ..super::RenderLayoutPlan::default()
        };
        let clip = super::HandleClip::new(viewport_size, occluders, minimap);
        let handles = connect_handles(
            self,
            source,
            &scratch.live,
            profile,
            &layout,
            &presentation,
            clip,
        );
        if std::sync::Arc::get_mut(&mut hit.geometry).is_none() {
            // A host can retain a clone of the previous input snapshot.
            hit.geometry = Default::default();
        }
        hit.occluders.clone_from(occluders);
        self.publish_previews(
            &scratch.live,
            profile.frame_budget.max_dirty_routes_per_frame.is_some(),
        );
        hit.build(
            &mut scratch.live,
            options,
            self,
            source,
            profile,
            &mut layout,
            &presentation,
            &handles,
            minimap,
            true,
        );
        hit.set_deferred_chrome(source.policy(), options, presentation);
    }

    pub(crate) fn project_minimap<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        viewport_size: ViewSize,
        presentation: &InteractionPresentation,
        panel_rect: ViewRect,
        inner_padding_px: f32,
    ) -> Option<MiniMapProjection> {
        if !panel_rect.is_positive_finite() {
            return None;
        }
        if crate::view::visual_node_ids(presentation).next().is_none() {
            self.ensure_content_bounds_cached();
        }
        let world = MiniMapProjection::world_bounds(source, self, presentation, viewport_size)?;
        MiniMapProjection::build(world, panel_rect, inner_padding_px)
    }
}

pub(crate) fn minimap_panel(viewport: ViewSize, settings: SceneSettings) -> Option<ViewRect> {
    settings.minimap.panel_rect(viewport)
}

/// Fit the requested panel to the available inset area. A zero minimum disables the threshold.
#[must_use]
pub fn resolve_minimap_panel_rect(
    viewport: ViewSize,
    placement: MiniMapPlacement,
    requested: ViewSize,
    min_viewport: ViewSize,
    insets: crate::ViewInsets,
) -> Option<ViewRect> {
    if placement == MiniMapPlacement::Hidden
        || !viewport.is_positive_finite()
        || !requested.is_positive_finite()
        || !min_viewport.width.is_finite()
        || !min_viewport.height.is_finite()
        || viewport.width < min_viewport.width
        || viewport.height < min_viewport.height
    {
        return None;
    }
    let safe = insets.sanitized().inset_rect(viewport)?;
    let size = ViewSize::new(
        requested.width.min(safe.size.width),
        requested.height.min(safe.size.height),
    );
    let mut origin = safe.origin;
    if matches!(
        placement,
        MiniMapPlacement::TopRight | MiniMapPlacement::BottomRight
    ) {
        origin.x += safe.size.width - size.width;
    }
    if matches!(
        placement,
        MiniMapPlacement::BottomLeft | MiniMapPlacement::BottomRight
    ) {
        origin.y += safe.size.height - size.height;
    }
    let rect = ViewRect::new(origin, size);
    rect.is_positive_finite().then_some(rect)
}

fn node_obstacle(
    mut rect: ViewRect,
    expanded: bool,
    header: Option<f32>,
    zoom: f32,
) -> Option<ViewRect> {
    if expanded {
        rect.size.height = crate::semantic_zoom_size(header?, zoom, 0., rect.size.height);
    }
    rect.is_positive_finite().then_some(rect)
}

impl CanvasView {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn offscreen_indicators<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        presentation: &InteractionPresentation,
        metrics: crate::ViewportMetrics,
        policy: crate::OffscreenIndicatorPolicy,
        header: Option<f32>,
        clip: super::HandleClip<'_>,
        chrome: &mut super::hit::FrameChrome,
    ) {
        let minimap = clip.minimap;
        let occluders = clip.occluders;
        let clusters = &mut chrome.indicators;
        clusters.clear();
        let candidates = &mut chrome.candidates;
        candidates.clear();
        let obstacles = &mut chrome.obstacles;
        obstacles.clear();
        let crate::OffscreenIndicatorPolicy::Active {
            max_indicators,
            cluster_distance_px,
            selected_only,
            include_containers,
        } = policy
        else {
            return;
        };
        let Some(safe) = metrics
            .effective_safe_view_rect()
            .filter(|_| max_indicators > 0)
        else {
            return;
        };
        let Some(center) = safe.center() else {
            return;
        };
        let half_width = (safe.size.width * 0.5 - 14.0).max(0.0);
        let half_height = (safe.size.height * 0.5 - 14.0).max(0.0);

        obstacles.extend(minimap);
        obstacles.extend_from_slice(occluders);
        let edge_band = indicator_size(self.draw_order().len().max(1)).width + 2.0;
        for &id in self.draw_order() {
            let Some(rect) = self
                .effective_node_rect(id, presentation)
                .and_then(|r| metrics.canvas_rect_to_view(r))
            else {
                continue;
            };
            let Some(node) = source.node(id) else {
                continue;
            };
            let collapsed = self.is_container_collapsed(id);
            let backdrop = node.is_container && !collapsed;
            if safe.intersects(rect) {
                if let Some(rect) = node_obstacle(rect, backdrop, header, metrics.viewport.zoom)
                    && (rect.left() <= safe.left() + edge_band
                        || rect.right() >= safe.right() - edge_band
                        || rect.top() <= safe.top() + edge_band
                        || rect.bottom() >= safe.bottom() - edge_band)
                {
                    obstacles.push(rect);
                }
                continue;
            }
            let selected = self.selection.nodes.contains(&id);
            if (selected_only && !selected) || (!include_containers && backdrop) {
                continue;
            }
            let Some(point) = rect.center() else {
                continue;
            };
            let (dx, dy) = (point.x - center.x, point.y - center.y);
            let distance = dx.hypot(dy);
            if distance == 0.0 || !distance.is_finite() {
                continue;
            }
            let direction = ViewPoint::new(dx / distance, dy / distance);
            let reach = |half: f32, axis: f32| {
                if axis == 0.0 {
                    f32::INFINITY
                } else {
                    half / axis.abs()
                }
            };
            let t = reach(half_width, direction.x).min(reach(half_height, direction.y));
            let screen_pos = ViewPoint::new(center.x + t * direction.x, center.y + t * direction.y);
            let item = super::OffscreenIndicatorItem {
                screen_rect: ViewRect::default(),
                screen_pos,
                direction,
                count: 1,
                includes_selected: selected,
                representative: id,
            };
            candidates.push((item, distance));
        }
        // Keep the projected positions fixed during clustering. Lay out only the final pills.
        candidates.sort_unstable_by(|(a, da), (b, db)| {
            b.includes_selected
                .cmp(&a.includes_selected)
                .then(da.total_cmp(db))
                .then(a.representative.cmp(&b.representative))
        });

        let grid = &mut chrome.cluster_grid;
        let links = &mut chrome.cluster_links;
        grid.clear();
        links.clear();
        let radius = cluster_distance_px.max(0.);
        let cell = |v: f32| {
            if radius == 0. {
                i64::from((v + 0.).to_bits())
            } else {
                (f64::from(v) / f64::from(radius)).floor() as i64
            }
        };
        for (item, _) in candidates.drain(..) {
            let p = item.screen_pos;
            let key = (cell(p.x), cell(p.y));
            let mut first = usize::MAX;
            for dx in -1..=1 {
                for dy in -1..=1 {
                    let mut slot = grid
                        .get(&(key.0.saturating_add(dx), key.1.saturating_add(dy)))
                        .copied();
                    while let Some(i) = slot {
                        let q = clusters[i].screen_pos;
                        if i < first && (p.x - q.x).hypot(p.y - q.y) <= radius {
                            first = i;
                        }
                        slot = links[i];
                    }
                }
            }
            if let Some(cluster) = clusters.get_mut(first) {
                cluster.count += 1;
            } else {
                links.push(grid.insert(key, clusters.len()));
                clusters.push(item);
            }
        }
        clusters.sort_unstable_by_key(|item| {
            (
                !item.includes_selected,
                std::cmp::Reverse(item.count),
                item.representative,
            )
        });
        clusters.truncate(max_indicators);
        place_offscreen_indicators(safe, clusters, &[], obstacles);
        clusters.retain(|item| {
            !occluders
                .iter()
                .chain(&minimap)
                .any(|r| r.intersect(item.screen_rect).is_some())
        });
    }
}
/// Place measured pills inside the safe viewport. Missing sizes use logical-pixel estimates.
pub fn place_offscreen_indicators(
    safe: ViewRect,
    items: &mut [super::OffscreenIndicatorItem],
    measured: &[ViewSize],
    obstacles: &[ViewRect],
) {
    if !safe.is_positive_finite() {
        return;
    }
    for i in 0..items.len() {
        let (prior, rest) = items.split_at_mut(i);
        let item = &mut rest[0];
        let size = measured
            .get(i)
            .copied()
            .filter(|s| s.is_positive_finite())
            .unwrap_or_else(|| indicator_size(item.count.max(1)));
        let pos = item.screen_pos;
        let pill = safe.clamp_child(
            ViewRect::new(
                ViewPoint::new(pos.x - size.width * 0.5, pos.y - size.height * 0.5),
                size,
            ),
            2.,
        );
        let vertical =
            item.direction.x.abs() * safe.size.height >= item.direction.y.abs() * safe.size.width;
        let blocked = obstacles
            .iter()
            .copied()
            .chain(prior.iter().map(|p| p.screen_rect));
        item.screen_rect = place_indicator(safe, pill, vertical, blocked);
        item.screen_pos = item.screen_rect.center().unwrap_or(pos);
    }
}

fn indicator_size(count: usize) -> ViewSize {
    let digits = count.ilog10() + 1;
    ViewSize::new((digits as f32 * 7.5 + 30.0).max(38.0), 22.0)
}

#[derive(Default)]
struct RailScratch {
    events: Vec<(f32, f32)>,
    starts: Vec<(f32, usize, ViewRect)>,
}

fn place_indicator(
    safe: ViewRect,
    pill: ViewRect,
    vertical: bool,
    obstacles: impl Iterator<Item = ViewRect> + Clone,
) -> ViewRect {
    let overlap = |candidate: ViewRect| -> f32 {
        obstacles
            .clone()
            .filter_map(|rect| candidate.intersect(rect))
            .map(|rect| rect.size.width * rect.size.height)
            .sum()
    };
    let mut best = pill;
    let mut cost = (overlap(pill), 0.0);
    if cost.0 == 0.0 {
        return best;
    }
    // Sweep the weighted intervals along each rail. Keep the original
    // candidate ordinal as the final tie breaker after displacement.
    thread_local! {static RAIL:std::cell::RefCell<RailScratch>=Default::default();}
    RAIL.with_borrow_mut(|rail| {
        for (along_y, edge) in [
            (vertical, None),
            (true, Some(safe.left())),
            (true, Some(safe.right() - pill.size.width)),
            (false, Some(safe.top())),
            (false, Some(safe.bottom() - pill.size.height)),
        ] {
            let mut fixed = pill;
            if let Some(edge) = edge {
                if along_y {
                    fixed.origin.x = edge;
                } else {
                    fixed.origin.y = edge;
                }
            }
            fixed = safe.clamp_child(fixed, 2.);
            let axes = |r: ViewRect| {
                if along_y {
                    (r.top(), r.bottom(), r.left(), r.right())
                } else {
                    (r.left(), r.right(), r.top(), r.bottom())
                }
            };
            let (_, _, lo, hi) = axes(fixed);
            let width = if along_y {
                fixed.size.height
            } else {
                fixed.size.width
            };
            rail.events.clear();
            rail.starts.clear();
            for rect in obstacles.clone() {
                let (a, b, l, h) = axes(rect);
                let weight = hi.min(h) - lo.max(l);
                if rect.is_positive_finite() && weight > 0. {
                    for (x, slope) in [
                        (a - width, weight),
                        (b - width, -weight),
                        (a, -weight),
                        (b, weight),
                    ] {
                        rail.events.push((x, slope));
                    }
                }
            }
            for rect in obstacles.clone().chain([safe, pill]) {
                let (a, b, _, _) = axes(rect);
                for start in [a - width, b] {
                    let mut candidate = fixed;
                    if along_y {
                        candidate.origin.y = start;
                    } else {
                        candidate.origin.x = start;
                    }
                    let candidate = safe.clamp_child(candidate, 2.);
                    rail.starts
                        .push((axes(candidate).0, rail.starts.len(), candidate));
                }
            }
            rail.events.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
            rail.starts.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
            let mut events = rail.events.iter().peekable();
            let (mut area, mut slope, mut last) = (0f64, 0f64, 0f64);
            let mut order = 0;
            for &(x, i, candidate) in &rail.starts {
                while let Some(&&(at, delta)) = events.peek()
                    && at <= x
                {
                    area += slope * (f64::from(at) - last);
                    last = f64::from(at);
                    slope += f64::from(delta);
                    events.next();
                }
                let overlap = (area + slope * (f64::from(x) - last)).max(0.) as f32;
                let score = (overlap, candidate.origin.distance_to(pill.origin));
                if score < cost || (score == cost && i < order) {
                    cost = score;
                    best = candidate;
                    order = i;
                }
            }
        }
    });
    best
}

#[test]
fn rail_sweep_retains_first_equal_distance_and_cluster_priority() {
    use crate::*;
    let size = ViewSize::new(600., 400.);
    let safe = ViewRect::new(ViewPoint::default(), size);
    let pill = ViewRect::new(ViewPoint::new(550., 180.), ViewSize::new(40., 20.));
    let obstacle = ViewRect::new(ViewPoint::new(540., 170.), ViewSize::new(60., 40.));
    let result = place_indicator(safe, pill, true, std::iter::repeat_n(obstacle, 2048));
    assert_eq!(result.origin, ViewPoint::new(550., 150.));
    let mut graph: Graph = Graph::new();
    let mut node = |x| {
        graph.add_node(
            Node::new("card", CanvasPoint::new(x, 190.), ())
                .with_fixed_size(CanvasSize::new(20., 20.)),
        )
    };
    let far = node(2000.);
    let near = node(900.);
    let store = GraphStore::new(graph);
    let mut profile = CanvasProfile::default();
    profile.scene.offscreen_indicators = OffscreenIndicatorPolicy::standard();
    let mut engine = CanvasEngine::new(profile);
    let mount = engine.begin_frame(&store, size);
    let frame = engine.finish_frame(&store, mount, []);
    let items = frame.offscreen_indicators();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].count, 2);
    assert_eq!(items[0].representative, near);
    assert_ne!(far, near);
}
