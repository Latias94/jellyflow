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

impl NodeMeasurement {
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
    pub(crate) token: std::sync::Arc<()>,
    pub(crate) frame_rev: u64,
    pub(crate) document: crate::DocumentKey,
    pub(crate) revisions: Option<GraphRevisions>,
    scene_rev: u64,
    pub(crate) presentation_rev: u64,
    pub(crate) pointer_sample: Option<crate::PointerSample>,
    dirty_before: u64,
    offscreen_labels: Vec<EdgeId>,
    live: crate::view::LiveGeometry,
    options: RenderLayoutOptions,
}

impl MountPlan {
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
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct FramePlan {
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
    pub resize_handles: Vec<ResizeHandleItem>,
    pub group_resize_bounds: Option<ViewRect>,
    pub group_resize_handles: Vec<ResizeHandleItem>,
    pub bend_handles: Vec<BendHandleItem>,
    pub reconnect_knobs: Vec<ReconnectKnobItem>,
    /// Parent handles for selected derived branches, in logical screen pixels.
    pub branch_reconnect_knobs: Vec<(NodeId, crate::ViewPoint)>,
    pub connect_handles: Vec<NodeConnectHandleItem>,
    /// Source affordance for a wire drawn from a node side.
    pub active_connect_handle: Option<NodeConnectHandleItem>,
    pub edge_labels: Vec<EdgeLabelItem>,
    pub selection_screen_bounds: Option<ViewRect>,
    pub hovered_node_rect: Option<(NodeId, ViewRect)>,
    pub hovered_edge_midpoint: Option<(EdgeId, ViewPoint)>,
    pub minimap_projection: Option<MiniMapProjection>,
    pub hit_plan: HitPlan,
    pub drop_preview_opacity: f32,
    pub exiting_nodes: Vec<super::ExitingNodeItem>,
    pub exiting_edges: Vec<super::ExitingEdgeItem>,
    pub offscreen_indicators: Vec<super::OffscreenIndicatorItem>,
    pub keyboard_focus_visible: bool,
}

impl FramePlan {
    #[must_use]
    pub const fn stats(&self) -> FrameStats {
        self.stats
    }

    /// Right-align hover chrome above the card, leaving a four-pixel gap.
    #[must_use]
    pub fn place_node_hover_chrome(
        &self,
        safe: ViewRect,
        size: ViewSize,
        margin_px: f32,
    ) -> Option<(NodeId, ViewRect, ViewRect)> {
        let (node, rect) = self.hovered_node_rect?;
        let x = rect.origin.x + rect.size.width - size.width;
        let chrome = self.place_above(
            safe,
            ViewRect::new(ViewPoint::new(x, rect.origin.y), size),
            margin_px,
            4.0,
            |id| id == node,
        )?;
        Some((node, rect, chrome))
    }

    /// Center the selection toolbar above its bounds with an eight-pixel gap.
    #[must_use]
    pub fn place_selection_overlay(
        &self,
        safe: ViewRect,
        size: ViewSize,
        margin_px: f32,
    ) -> Option<ViewRect> {
        let bounds = self.selection_screen_bounds?;
        let x = bounds.center()?.x - size.width * 0.5;
        self.place_above(
            safe,
            ViewRect::new(ViewPoint::new(x, bounds.origin.y), size),
            margin_px,
            8.0,
            |id| {
                self.foreground_nodes
                    .iter()
                    .chain(&self.backdrop_nodes)
                    .any(|item| item.id == id && item.selected)
            },
        )
    }

    fn place_above(
        &self,
        safe: ViewRect,
        anchor: ViewRect,
        margin: f32,
        gap: f32,
        owns: impl Fn(NodeId) -> bool,
    ) -> Option<ViewRect> {
        if self.presentation.has_active_gesture()
            || !safe.is_positive_finite()
            || !anchor.is_positive_finite()
        {
            return None;
        }
        // Horizontal clamping can move the overlay into a handle's hit area.
        let mut rect = safe.clamp_child(anchor, margin);
        let top = anchor.origin.y;
        let mut bottom = top - gap;
        for handle in &self.connect_handles {
            let center = handle.screen_pos;
            let radius = handle.hit_radius_px;
            if handle.side == crate::HandlePosition::Top
                && center.y <= top
                && center.x + radius >= rect.origin.x
                && center.x - radius <= rect.origin.x + rect.size.width
                && owns(handle.node)
            {
                bottom = bottom.min(center.y - radius - gap);
            }
        }
        rect.origin.y = bottom - rect.size.height;
        Some(safe.clamp_child(rect, margin))
    }

    #[must_use]
    pub fn place_edge_hover_action(
        &self,
        safe: ViewRect,
        size: ViewSize,
    ) -> Option<(EdgeId, ViewPoint, ViewRect)> {
        let (edge, pos) = self.hovered_edge_midpoint?;
        if self.presentation.has_active_gesture()
            || !safe.is_positive_finite()
            || !size.is_positive_finite()
            || !viewport_rect(self.viewport_size).contains_point(pos)
        {
            return None;
        }
        let origin = ViewPoint::new(pos.x - size.width * 0.5, pos.y - size.height * 0.5);
        Some((
            edge,
            pos,
            safe.clamp_child(ViewRect::new(origin, size), 0.0),
        ))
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
        presentation: InteractionPresentation,
    ) -> MountPlan {
        let dirty_before = self.dirty_resolutions();
        let nodes = self.build_node_layout(source, &presentation, policy, options);
        let (visible_edges, offscreen_labels, live) = self.scene_edges(
            source,
            viewport_rect(options.viewport_size),
            &presentation,
            options.include_unlabeled_edge_labels,
        );
        MountPlan {
            viewport: nodes.viewport,
            viewport_size: nodes.viewport_size,
            lod: nodes.lod,
            backdrop_nodes: nodes.backdrop_nodes,
            foreground_nodes: nodes.foreground_nodes,
            measure_only_nodes: nodes.measure_only_nodes,
            visible_edges,
            offscreen_labels,
            live,
            dirty_before,
            presentation_rev: 0,
            pointer_sample: None,
            presentation,
            token: std::sync::Arc::new(()),
            frame_rev,
            document: source.document_key(),
            revisions: source.revisions(),
            scene_rev: self.scene_rev(),
            options,
        }
    }

    pub(crate) fn flush_measurements<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        mount: &MountPlan,
        measurements: impl IntoIterator<Item = NodeMeasurement>,
    ) -> (bool, MeasurementDelta) {
        if mount.document != source.document_key()
            || mount.revisions != source.revisions()
            || mount.viewport != self.viewport()
            || mount.scene_rev() != self.scene_rev()
        {
            return Default::default();
        }
        let mut measurements = measurements.into_iter().peekable();
        if measurements.peek().is_none() {
            return Default::default();
        }
        let canonical: FxHashSet<_> = mount
            .foreground_nodes
            .iter()
            .chain(&mount.backdrop_nodes)
            .chain(&mount.measure_only_nodes)
            .filter(|item| item.accepts_canonical_measurement())
            .map(|item| item.id)
            .collect();
        let mut changed = false;
        let mut delta = MeasurementDelta::default();
        for measurement in measurements {
            if !canonical.contains(&measurement.node) {
                continue;
            }
            let ports = match &measurement.ports {
                PortMeasurement::Unreported => None,
                PortMeasurement::Empty => Some(&[][..]),
                PortMeasurement::Measured(ports) => Some(ports.as_slice()),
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
        (changed, delta)
    }

    pub(crate) fn complete_frame<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        policy: &GraphPolicy,
        profile: &CanvasProfile,
        mount: MountPlan,
        reuse: bool,
        minimap_projection: Option<MiniMapProjection>,
    ) -> FramePlan {
        let options = mount.options;
        let reuse =
            reuse && self.scene_rev() == mount.scene_rev() && self.viewport() == mount.viewport;
        let presentation = mount.presentation;
        let (mut layout, offscreen_labels, live) = if reuse {
            let mut layout = super::RenderLayoutPlan {
                viewport: mount.viewport,
                viewport_size: options.viewport_size,
                lod: mount.lod,
                overview_mode: mount.lod == NodeLod::Overview,
                foreground_nodes: mount.foreground_nodes,
                backdrop_nodes: mount.backdrop_nodes,
                measure_only_nodes: mount.measure_only_nodes,
                visible_edges: mount.visible_edges,
                ..Default::default()
            };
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
                        item.can_resize = policy.node_resizable(&node);
                        item.can_drag = policy.node_draggable(&node);
                        item.resizable = !item.container_collapsed && item.can_resize;
                        item.locked = node.locked;
                    }
                }
            }
            (layout, mount.offscreen_labels, mount.live)
        } else {
            let mut layout = self.build_node_layout(source, &presentation, policy, options);
            let (edges, labels, live) = self.scene_edges(
                source,
                viewport_rect(options.viewport_size),
                &presentation,
                options.include_unlabeled_edge_labels,
            );
            layout.visible_edges = edges;
            (layout, labels, live)
        };
        self.fill_node_chrome(source, &presentation, policy, options, &mut layout);
        self.fill_edge_chrome(
            source,
            &presentation,
            policy,
            options,
            &mut layout,
            true,
            Some(&live.edges),
            &offscreen_labels,
        );
        let edge_plan = self.paint_edges(
            &live,
            source,
            &presentation,
            &layout.visible_edges,
            viewport_rect(options.viewport_size).to_canvas_rect(self.viewport),
            options.edge_lod_policy,
            options.edge_crossings,
        );
        let handles = connect_handles(self, source, policy, profile, &layout, &presentation);
        let active_connect_handle = active_connect_handle(profile, layout.viewport, &presentation);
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
        let hit_plan = HitPlan::build(
            live,
            options,
            self,
            source,
            profile,
            &layout,
            &presentation,
            &handles,
            minimap_projection.map(|projection| projection.panel_rect),
        );
        let hovered_node_rect = presentation.hovered_node.and_then(|id| {
            if presentation.has_active_gesture() || layout.lod == NodeLod::Overview {
                return None;
            }
            self.effective_node_rect(id, &presentation)
                .and_then(|rect| super::hit::project_rect(layout.viewport, rect))
                .filter(|rect| rect.intersects(viewport_rect(options.viewport_size)))
                .map(|rect| (id, rect))
        });
        let offscreen_indicators = hit_plan.offscreen_indicators().to_vec();
        FramePlan {
            drop_preview_opacity: f32::from(presentation.drop_preview.is_some()),
            exiting_nodes: Vec::new(),
            exiting_edges: Vec::new(),
            stats,
            measurement_delta: MeasurementDelta::default(),
            geometry_measured: false,
            viewport: layout.viewport,
            viewport_size: layout.viewport_size,
            lod: layout.lod,
            frame_rev: mount.frame_rev,
            presentation,
            backdrop_nodes: layout.backdrop_nodes,
            foreground_nodes: layout.foreground_nodes,
            edge_plan,
            resize_handles: layout.resize_handles,
            group_resize_bounds: layout.group_resize_bounds,
            group_resize_handles: layout.group_resize_handles,
            bend_handles: layout.bend_handles,
            reconnect_knobs: layout.reconnect_knobs,
            branch_reconnect_knobs: hit_plan.branch_handles().to_vec(),
            connect_handles: handles,
            active_connect_handle,
            edge_labels: layout.edge_labels,
            selection_screen_bounds: layout.selection_screen_bounds,
            hovered_node_rect,
            hovered_edge_midpoint: layout.hovered_edge_midpoint,
            minimap_projection,
            hit_plan,
            offscreen_indicators,
            keyboard_focus_visible: false,
        }
    }

    pub(crate) fn rebuild_hit_plan<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        policy: &GraphPolicy,
        profile: &CanvasProfile,
        options: RenderLayoutOptions,
        presentation: &InteractionPresentation,
        minimap: Option<ViewRect>,
    ) -> HitPlan {
        let viewport_size = options.viewport_size;
        self.resolve_viewport_edges(source, viewport_rect(viewport_size));
        let viewport = self.viewport();
        let lod = options.resolve_lod(viewport.zoom);
        let layout = super::RenderLayoutPlan {
            viewport,
            viewport_size,
            lod,
            overview_mode: lod == NodeLod::Overview,
            ..super::RenderLayoutPlan::default()
        };
        let handles = connect_handles(self, source, policy, profile, &layout, presentation);
        HitPlan::build(
            self.live_geometry_in(
                source,
                presentation,
                super::chrome::edge_label_view_rect(viewport_size).to_canvas_rect(viewport),
            ),
            options,
            self,
            source,
            profile,
            &layout,
            presentation,
            &handles,
            minimap,
        )
        .with_deferred_chrome(*policy, options, presentation)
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
    let insets = settings.minimap_insets.or_else(|| {
        settings
            .minimap_margin_px
            .is_finite()
            .then(|| crate::ViewInsets::all(settings.minimap_margin_px))
    })?;
    resolve_minimap_panel_rect(
        viewport,
        MiniMapPlacement::BottomRight,
        settings.minimap_size,
        settings.minimap_min_viewport,
        insets,
    )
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

impl CanvasView {
    pub(super) fn offscreen_indicators<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        presentation: &InteractionPresentation,
        metrics: crate::ViewportMetrics,
        policy: crate::OffscreenIndicatorPolicy,
        minimap: Option<ViewRect>,
    ) -> Vec<super::OffscreenIndicatorItem> {
        let crate::OffscreenIndicatorPolicy::Active {
            max_indicators,
            cluster_distance_px,
            selected_only,
            include_containers,
        } = policy
        else {
            return Vec::new();
        };
        let Some(safe) = metrics
            .effective_safe_view_rect()
            .filter(|_| max_indicators > 0)
        else {
            return Vec::new();
        };
        let Some(center) = safe.center() else {
            return Vec::new();
        };
        let half_width = (safe.size.width * 0.5 - 14.0).max(0.0);
        let half_height = (safe.size.height * 0.5 - 14.0).max(0.0);
        let mut candidates = Vec::new();
        let mut obstacles = Vec::new();
        obstacles.extend(minimap);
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
                if (collapsed || (!backdrop && node.z_index >= 0))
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
        let mut clusters: Vec<super::OffscreenIndicatorItem> = Vec::new();
        for (item, _) in candidates {
            if let Some(current) = clusters.iter_mut().find(|c| {
                (c.screen_pos.x - item.screen_pos.x).hypot(c.screen_pos.y - item.screen_pos.y)
                    <= cluster_distance_px.max(0.0)
            }) {
                current.count += 1;
            } else {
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
        for item in &mut clusters {
            let size = indicator_size(item.count);
            let pos = item.screen_pos;
            let origin = ViewPoint::new(pos.x - size.width * 0.5, pos.y - size.height * 0.5);
            let pill = safe.clamp_child(ViewRect::new(origin, size), 2.0);
            let vertical =
                item.direction.x.abs() * half_height >= item.direction.y.abs() * half_width;
            item.screen_rect = place_indicator(safe, pill, vertical, &obstacles);
            item.screen_pos = item.screen_rect.center().unwrap_or(pos);
            obstacles.push(item.screen_rect);
        }
        clusters
    }
}

fn indicator_size(count: usize) -> ViewSize {
    let digits = count.ilog10() + 1;
    ViewSize::new((digits as f32 * 7.5 + 30.0).max(38.0), 22.0)
}

fn place_indicator(
    safe: ViewRect,
    pill: ViewRect,
    vertical: bool,
    obstacles: &[ViewRect],
) -> ViewRect {
    let overlap = |candidate: ViewRect| -> f32 {
        obstacles
            .iter()
            .filter_map(|&rect| candidate.intersect(rect))
            .map(|rect| rect.size.width * rect.size.height)
            .sum()
    };
    let mut best = pill;
    let mut cost = (overlap(pill), 0.0);
    if cost.0 == 0.0 {
        return best;
    }
    // Along one edge, overlap is piecewise linear. Its minima occur at a boundary
    // of the allowed interval or where the pill clears an obstacle.
    for &rect in obstacles.iter().chain([&safe]) {
        let starts = if vertical {
            [rect.top() - pill.size.height, rect.bottom()]
        } else {
            [rect.left() - pill.size.width, rect.right()]
        };
        for start in starts {
            let mut candidate = pill;
            if vertical {
                candidate.origin.y = start;
            } else {
                candidate.origin.x = start;
            }
            let candidate = safe.clamp_child(candidate, 2.0);
            let score = (
                overlap(candidate),
                candidate.origin.distance_to(pill.origin),
            );
            if score < cost {
                cost = score;
                best = candidate;
            }
        }
    }
    best
}
