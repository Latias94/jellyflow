use rustc_hash::FxHashSet;

use crate::geometry::{CanvasPoint, CanvasRect, CanvasSize, ViewRect, ViewSize};
use crate::ids::{EdgeId, GraphId, NodeId};
use crate::interaction::InteractionPresentation;
use crate::policy::GraphPolicy;
use crate::profile::{CanvasProfile, SceneSettings};
use crate::store::{GraphRevisions, GraphSource};
use crate::view::{CanvasView, MeasuredPort, MeasurementKind};
use crate::viewport::ViewportTransform;

use super::hit::connect_handles;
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

/// Phase B. Post-measurement geometry and the corresponding paint and input plans.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct FramePlan {
    pub viewport: ViewportTransform,
    pub viewport_size: ViewSize,
    pub lod: NodeLod,
    pub frame_rev: u64,
    pub presentation: InteractionPresentation,
    pub backdrop_nodes: Vec<NodeLayoutItem>,
    pub foreground_nodes: Vec<NodeLayoutItem>,
    pub edge_plan: EdgePaintPlan,
    pub resize_handles: Vec<ResizeHandleItem>,
    pub bend_handles: Vec<BendHandleItem>,
    pub reconnect_knobs: Vec<ReconnectKnobItem>,
    /// Parent handles for selected derived branches, in logical screen pixels.
    pub branch_reconnect_knobs: Vec<(NodeId, crate::ViewPoint)>,
    pub connect_handles: Vec<NodeConnectHandleItem>,
    pub edge_labels: Vec<EdgeLabelItem>,
    pub selection_screen_bounds: Option<ViewRect>,
    pub hovered_node_rect: Option<(NodeId, ViewRect)>,
    pub hovered_edge_midpoint: Option<(EdgeId, ViewPoint)>,
    pub minimap_projection: Option<MiniMapProjection>,
    pub hit_plan: HitPlan,
}

impl FramePlan {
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
        self.refresh_dirty_routes(source);
        let live = self.live_geometry(source, &presentation);
        self.fill_edge_chrome(
            source,
            &presentation,
            policy,
            options,
            &mut layout,
            true,
            Some(&live.edges),
        );
        let edge_plan = self.paint_edges(
            &live,
            source,
            &presentation,
            &layout.visible_edges,
            viewport_rect(options.viewport_size).to_canvas_rect(self.viewport),
        );
        let handles = connect_handles(self, source, policy, profile, &layout, &presentation);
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
            viewport: layout.viewport,
            viewport_size: layout.viewport_size,
            lod: layout.lod,
            frame_rev: mount.frame_rev,
            presentation,
            backdrop_nodes: layout.backdrop_nodes,
            foreground_nodes: layout.foreground_nodes,
            edge_plan,
            resize_handles: layout.resize_handles,
            bend_handles: layout.bend_handles,
            reconnect_knobs: layout.reconnect_knobs,
            branch_reconnect_knobs: hit_plan.branch_handles().to_vec(),
            connect_handles: handles,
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
        self.refresh_dirty_routes(source);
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
    if !viewport.is_positive_finite()
        || !settings.minimap_size.is_positive_finite()
        || viewport.width < settings.minimap_min_viewport.width
        || viewport.height < settings.minimap_min_viewport.height
        || !settings.minimap_min_viewport.width.is_finite()
        || !settings.minimap_min_viewport.height.is_finite()
        || (settings.minimap_insets.is_none() && !settings.minimap_margin_px.is_finite())
    {
        return None;
    }
    let insets = settings
        .minimap_insets
        .unwrap_or(crate::ViewInsets::all(settings.minimap_margin_px))
        .sanitized();
    let safe = insets.inset_rect(viewport)?;
    let size = ViewSize::new(
        settings.minimap_size.width.min(safe.size.width),
        settings.minimap_size.height.min(safe.size.height),
    );
    let rect = ViewRect::new(
        ViewPoint::new(
            viewport.width - size.width - insets.right,
            viewport.height - size.height - insets.bottom,
        ),
        size,
    );
    rect.is_positive_finite().then_some(rect)
}
