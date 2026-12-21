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
    /// Backdrop and foreground cards attached to the scene.
    pub mounted_nodes: usize,
    /// Authored edge candidates and visible derived branches.
    pub visible_edges: usize,
    /// Authored and derived edges with a paintable route in this frame.
    pub routed_edges: usize,
    pub lod: NodeLod,
}

/// Phase B. Post-measurement geometry and the corresponding paint and input plans.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct FramePlan {
    pub stats: FrameStats,
    /// This frame's accepted measurements changed canonical geometry.
    pub geometry_measured: bool,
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
        let nodes = self.build_node_layout(source, &presentation, policy, options);
        let visible_edges =
            self.scene_edges(source, viewport_rect(options.viewport_size), &presentation);
        MountPlan {
            viewport: nodes.viewport,
            viewport_size: nodes.viewport_size,
            lod: nodes.lod,
            backdrop_nodes: nodes.backdrop_nodes,
            foreground_nodes: nodes.foreground_nodes,
            measure_only_nodes: nodes.measure_only_nodes,
            visible_edges,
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
            return false;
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
        for measurement in measurements {
            if !canonical.contains(&measurement.node) {
                continue;
            }
            let ports = match &measurement.ports {
                PortMeasurement::Unreported => None,
                PortMeasurement::Empty => Some(&[][..]),
                PortMeasurement::Measured(ports) => Some(ports.as_slice()),
            };
            changed |= self.update_node_geometry(
                source,
                measurement.node,
                CanvasRect::new(CanvasPoint::default(), measurement.size),
                ports,
                MeasurementKind::Canonical,
            );
        }
        self.refresh_hulls([]);
        changed
    }

    pub(crate) fn complete_frame<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        policy: &GraphPolicy,
        profile: &CanvasProfile,
        mount: MountPlan,
        presentation: InteractionPresentation,
        minimap_projection: Option<MiniMapProjection>,
    ) -> FramePlan {
        let options = mount.options;
        let mut layout = self.build_node_layout(source, &presentation, policy, options);
        let can_reuse_edges = self.scene_rev() == mount.scene_rev()
            && layout.viewport == mount.viewport
            && presentation.dragging_nodes == mount.presentation.dragging_nodes
            && presentation.drag_delta == mount.presentation.drag_delta
            && presentation.resizing_node == mount.presentation.resizing_node
            && presentation.group_resize == mount.presentation.group_resize
            && presentation.bending_edge == mount.presentation.bending_edge
            && presentation.node_visual_overrides == mount.presentation.node_visual_overrides
            && presentation.node_size_overrides == mount.presentation.node_size_overrides
            && super::reconnecting_edge(&presentation)
                == super::reconnecting_edge(&mount.presentation);
        layout.visible_edges = if can_reuse_edges {
            mount.visible_edges
        } else {
            self.scene_edges(source, viewport_rect(options.viewport_size), &presentation)
        };
        self.resolve_dirty_edge_ids(source, layout.visible_edges.iter().copied());
        let offscreen_labels =
            self.offscreen_label_edges(source, &presentation, options, &layout.visible_edges);
        let live = self.live_geometry(source, &presentation);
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
        );
        let handles = connect_handles(self, source, policy, profile, &layout, &presentation);
        let active_connect_handle = active_connect_handle(profile, layout.viewport, &presentation);
        let routed_branches = edge_plan
            .resting_edges
            .iter()
            .chain(&edge_plan.elevated_edges)
            .filter(|item| matches!(item.view_edge, crate::ViewEdgeId::Structural(_)))
            .count();
        let stats = FrameStats {
            mounted_nodes: layout.foreground_nodes.len() + layout.backdrop_nodes.len(),
            visible_edges: layout.visible_edges.len() + routed_branches,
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
        FramePlan {
            stats,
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
            self.live_geometry(source, presentation),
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
