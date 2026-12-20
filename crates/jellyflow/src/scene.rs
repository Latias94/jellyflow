//! Framework-neutral two-phase scene planning, split at the adapter's geometry flush.

mod frame;
mod hit;

use std::borrow::Cow;

use rustc_hash::FxHashSet;

use crate::geometry::include_canvas_rect;
use crate::model::{EdgeKind, EdgeMarkerKind, NodeSizing, normalized_origin};
use crate::view::{
    LiveGeometry, NodeEmphasis, has_visual_override, shared_edge_translation, visual_node_ids,
    visual_position_size,
};
use crate::{
    CachedEdgeRoute, CanvasPoint, CanvasRect, CanvasSize, CanvasView, EdgeEndpoint, EdgeFacts,
    EdgeId, EdgePath, EdgePathAnchor, GraphPolicy, GraphSource, HandlePosition,
    InteractionPresentation, NodeId, PortId, ResizeHandle, ViewPoint, ViewRect, ViewSize,
    ViewportTransform,
};

pub(crate) use self::frame::minimap_panel;
pub use self::frame::{
    FramePlan, MountPlan, NodeMeasurement, PortMeasurement, resolve_minimap_panel_rect,
};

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

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum MiniMapPlacement {
    Hidden,
    TopLeft,
    TopRight,
    BottomLeft,
    #[default]
    BottomRight,
}
pub(crate) use self::hit::project_rect;
pub use self::hit::{
    AdornmentPlacement, CanvasPart, FrameHits, HitDetail, HitPlan, HitTarget, HostPartId,
    NodeConnectHandleItem, OverlayId,
};

/// Read interaction fields such as `hovered_part` directly from the frame's presentation.
impl std::ops::Deref for FramePlan {
    type Target = InteractionPresentation;

    fn deref(&self) -> &Self::Target {
        &self.presentation
    }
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

/// Semantic Level-of-Detail tier assigned to mounted nodes so toolkits without GPU subtree scaling
/// (such as upstream GPUI / `gpui-kit`, `egui`, and `iced`) stay crisp and fast across zoom levels.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum NodeLod {
    /// Full rich-text / interactive card rendering; measurements are canonical.
    #[default]
    Full,
    /// Condensed title + key metadata summary card; measurements are presentation-only.
    Compact,
    /// Lightweight colored overview tile / block; measurements are presentation-only.
    Overview,
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct RenderLayoutOptions {
    pub viewport_size: ViewSize,
    pub cull_margin_px: f32,
    pub include_unmeasured_offscreen: bool,
    /// Zoom below this threshold switches cards to [`NodeLod::Compact`] (unless below overview).
    pub compact_zoom_threshold: Option<f32>,
    /// Zoom below this threshold switches cards to [`NodeLod::Overview`].
    pub overview_zoom_threshold: Option<f32>,
    pub lod_hysteresis: f32,
    pub previous_lod: Option<NodeLod>,
    pub keep_selected_full_lod: bool,
    pub editing_node: Option<NodeId>,
    /// Includes a label anchor for unlabeled edges when an adapter supplies a custom renderer.
    pub include_unlabeled_edge_labels: bool,
    pub show_resize_handles: bool,
    pub show_bend_handles: bool,
    pub show_reconnect_knobs: bool,
    pub min_resize_handle_extent_px: f32,
    pub reconnect_knob_min_span_px: f32,
    pub reconnect_knob_inset_px: f32,
}

impl Default for RenderLayoutOptions {
    fn default() -> Self {
        Self {
            viewport_size: ViewSize::default(),
            cull_margin_px: 128.0,
            include_unmeasured_offscreen: false,
            compact_zoom_threshold: None,
            overview_zoom_threshold: None,
            lod_hysteresis: 0.0,
            previous_lod: None,
            keep_selected_full_lod: false,
            editing_node: None,
            include_unlabeled_edge_labels: false,
            show_resize_handles: true,
            show_bend_handles: true,
            show_reconnect_knobs: true,
            min_resize_handle_extent_px: 28.0,
            reconnect_knob_min_span_px: 48.0,
            reconnect_knob_inset_px: 14.0,
        }
    }
}

impl RenderLayoutOptions {
    #[must_use]
    pub fn with_viewport_size(mut self, viewport_size: ViewSize) -> Self {
        self.viewport_size = viewport_size;
        self
    }

    #[must_use]
    pub fn with_lod_thresholds(mut self, compact: Option<f32>, overview: Option<f32>) -> Self {
        self.compact_zoom_threshold = compact;
        self.overview_zoom_threshold = overview;
        self
    }

    #[must_use]
    pub const fn with_lod_hysteresis(mut self, hysteresis: f32) -> Self {
        self.lod_hysteresis = hysteresis;
        self
    }

    #[must_use]
    pub const fn with_previous_lod(mut self, lod: Option<NodeLod>) -> Self {
        self.previous_lod = lod;
        self
    }

    #[must_use]
    pub const fn with_keep_selected_full_lod(mut self, keep: bool) -> Self {
        self.keep_selected_full_lod = keep;
        self
    }

    #[must_use]
    pub const fn with_editing_node(mut self, node: Option<NodeId>) -> Self {
        self.editing_node = node;
        self
    }

    #[must_use]
    pub const fn with_cull_margin(mut self, margin_px: f32) -> Self {
        self.cull_margin_px = margin_px;
        self
    }

    #[must_use]
    pub const fn with_include_unlabeled_edge_labels(mut self, include: bool) -> Self {
        self.include_unlabeled_edge_labels = include;
        self
    }

    #[must_use]
    pub const fn with_include_unmeasured_offscreen(mut self, include: bool) -> Self {
        self.include_unmeasured_offscreen = include;
        self
    }

    #[must_use]
    pub fn resolve_lod(&self, zoom: f32) -> NodeLod {
        let active = |t: &f32| t.is_finite() && *t > 0.0;
        let overview = self.overview_zoom_threshold.filter(active);
        let compact = self
            .compact_zoom_threshold
            .filter(active)
            .filter(|&cp| overview.is_none_or(|ov| ov < cp));
        // Each boundary has its own deadband. An absent tier contributes no boundary.
        let h = if self.lod_hysteresis.is_finite() {
            self.lod_hysteresis.clamp(0.0, 0.25)
        } else {
            0.0
        };
        let below = |threshold: f32, was_below: bool| {
            let margin = match self.previous_lod {
                None => 0.0,
                Some(_) if was_below => h,
                Some(_) => -h,
            };
            zoom < threshold + margin
        };
        if overview.is_some_and(|ov| below(ov, self.previous_lod == Some(NodeLod::Overview))) {
            NodeLod::Overview
        } else if compact.is_some_and(|cp| below(cp, self.previous_lod != Some(NodeLod::Full))) {
            NodeLod::Compact
        } else {
            NodeLod::Full
        }
    }

    pub(crate) fn item_lod(
        &self,
        view: &CanvasView,
        id: NodeId,
        lod: NodeLod,
        selected: bool,
    ) -> NodeLod {
        if let Some(override_lod) = view.node_lod_override(id) {
            override_lod
        } else if self.keep_selected_full_lod
            && lod == NodeLod::Compact
            && (selected || self.editing_node == Some(id))
        {
            NodeLod::Full
        } else {
            lod
        }
    }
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
    /// Whether this item is translated by an active drag or layout animation.
    pub moving: bool,
    pub is_container: bool,
    pub collapsed: bool,
    pub collapsed_descendant_count: usize,
    pub has_branch_children: bool,
    pub locked: bool,
    pub muted: bool,
    pub is_focus_root: bool,
    pub emphasis: NodeEmphasis,
}

impl NodeLayoutItem {
    #[must_use]
    pub fn screen_rect(&self) -> ViewRect {
        ViewRect::new(self.screen_top_left, self.screen_size)
    }

    /// Returns whether this item is eligible to report canonical (`Full`, resting) measurements.
    #[must_use]
    pub const fn accepts_canonical_measurement(&self) -> bool {
        matches!(self.lod, NodeLod::Full) && !self.resizing && !self.animating_size && !self.moving
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct ResizeHandleItem {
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
    pub target_marker: EdgeMarkerKind,
    pub target_marker_backoff_px: f32,
    pub path: EdgePathRef,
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
        self.selected || self.hovered || matches!(self.emphasis, NodeEmphasis::Highlighted)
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

impl CanvasView {
    /// Plans node mounting and element-level chrome from the latest known geometry.
    pub fn build_render_layout_plan<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        presentation: &InteractionPresentation,
        policy: &GraphPolicy,
        options: RenderLayoutOptions,
    ) -> RenderLayoutPlan {
        let mut plan = self.build_node_layout(source, presentation, policy, options);
        plan.visible_edges =
            self.scene_edges(source, viewport_rect(options.viewport_size), presentation);
        self.fill_edge_chrome(source, presentation, policy, options, &mut plan, true, None);
        plan
    }

    fn build_node_layout<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        presentation: &InteractionPresentation,
        policy: &GraphPolicy,
        options: RenderLayoutOptions,
    ) -> RenderLayoutPlan {
        let viewport = self.viewport;
        let view_rect = viewport_rect(options.viewport_size);
        let lod = options.resolve_lod(viewport.zoom);
        let overview_mode = lod == NodeLod::Overview;
        let show_chrome = viewport.is_valid()
            && view_rect.is_positive_finite()
            && !presentation.has_active_gesture();

        let mut plan = RenderLayoutPlan {
            viewport,
            viewport_size: options.viewport_size,
            lod,
            overview_mode,
            ..RenderLayoutPlan::default()
        };

        let mut ids = if let Some(bounds) = view_rect.to_canvas_rect(viewport) {
            let margin = options.cull_margin_px.max(0.0);
            let mut ids = self.visible_nodes(source, view_rect, margin);
            let expanded = bounds.expand(margin / viewport.zoom).unwrap_or(bounds);
            ids.retain(|&id| !has_visual_override(presentation, id));
            let mut seen: FxHashSet<NodeId> = ids.iter().copied().collect();
            let visible_count = ids.len();
            if self.has_container_hulls() {
                let hulls = self.frame_hulls(&self.live_node_overrides(presentation));
                for id in self.hull_candidates(expanded, Some(&hulls)) {
                    if seen.insert(id) {
                        ids.push(id);
                    }
                }
            }
            for id in visual_node_ids(presentation) {
                if seen.insert(id)
                    && self
                        .effective_node_rect(id, presentation)
                        .is_some_and(|rect| rect.intersects(expanded))
                {
                    ids.push(id);
                }
            }
            if ids.len() != visible_count {
                self.sort_nodes_for_paint(&mut ids);
            }
            ids
        } else {
            let mut ids: Vec<NodeId> = self
                .draw_order
                .iter()
                .copied()
                .filter(|&id| self.is_node_effectively_visible(id))
                .collect();
            self.sort_nodes_for_paint(&mut ids);
            ids
        };

        let visible_count = ids.len();
        if options.include_unmeasured_offscreen && view_rect.is_positive_finite() {
            let visible: FxHashSet<_> = ids.iter().copied().collect();
            ids.extend(self.draw_order.iter().copied().filter(|id| {
                !visible.contains(id)
                    && self.is_node_effectively_visible(*id)
                    && self.node_size(*id).is_none()
            }));
        }

        let emphasis_reach = self.cached_emphasis(source);
        for (index, id) in ids.into_iter().enumerate() {
            let measure_only = index >= visible_count;
            if !self.is_node_effectively_visible(id) {
                continue;
            }
            let Some(node) = source
                .node(id)
                .filter(|n| !measure_only || n.sizing.explicit_size().is_none())
            else {
                continue;
            };
            let resize = presentation.resizing_node.filter(|r| r.node == id);
            let canonical_pos =
                resize.map_or(self.view_resting_pos(id).unwrap_or(node.pos), |r| r.pos);
            let animated_size = if resize.is_none() {
                presentation.node_size_overrides.get(&id).copied()
            } else {
                None
            };
            let effective_sizing = if let Some(sz) = animated_size {
                NodeSizing::fixed_size(sz)
            } else {
                resize.map_or(node.sizing, |r| r.sizing)
            };
            let explicit_size = resize
                .map(|r| r.rect.size)
                .or(animated_size)
                .or_else(|| effective_sizing.explicit_size());
            let Some(rect) = self.effective_node_rect(id, presentation) else {
                continue;
            };
            let pos = resize.map_or_else(
                || visual_position_size(presentation, id, canonical_pos, rect.size).0,
                |resize| resize.pos,
            );
            let known_size = rect.size;
            let origin = normalized_origin(node.origin);
            let layer = if measure_only {
                NodeLayer::MeasureOnly
            } else if node.z_index < 0 {
                NodeLayer::Backdrop
            } else {
                NodeLayer::Foreground
            };
            let selected = self.selection.nodes.contains(&id);
            let item_lod = if measure_only {
                NodeLod::Full
            } else {
                options.item_lod(self, id, lod, selected)
            };
            let item = NodeLayoutItem {
                id,
                layer,
                lod: item_lod,
                pos,
                canonical_pos,
                origin,
                sizing: effective_sizing,
                explicit_size,
                known_size,
                screen_top_left: viewport
                    .screen_point_for_canvas(rect.origin)
                    .unwrap_or_default(),
                screen_size: ViewSize::new(
                    known_size.width * viewport.zoom,
                    known_size.height * viewport.zoom,
                ),
                z_index: node.z_index,
                selected,
                hovered: presentation.hovered_node == Some(id),
                resizable: policy.node_resizable(&node),
                resizing: resize.is_some(),
                animating_size: animated_size.is_some(),
                moving: presentation.dragging_nodes.contains(&id)
                    || presentation.node_visual_overrides.contains_key(&id),
                is_container: node.is_container,
                collapsed: self.is_collapsed(id),
                collapsed_descendant_count: self.collapsed_descendant_count(id),
                has_branch_children: self.has_branch_children(id),
                locked: !policy.node_draggable(&node),
                muted: node.muted,
                is_focus_root: self.focus_root() == Some(id),
                emphasis: emphasis_reach
                    .as_ref()
                    .map_or(NodeEmphasis::Normal, |r| r.node_emphasis(id)),
            };
            match layer {
                NodeLayer::Backdrop => plan.backdrop_nodes.push(item),
                NodeLayer::Foreground => plan.foreground_nodes.push(item),
                NodeLayer::MeasureOnly => plan.measure_only_nodes.push(item),
            }
            if show_chrome && !measure_only && item.selected {
                let rect = item.screen_rect();
                if rect.intersects(view_rect) {
                    plan.selection_screen_bounds = Some(
                        plan.selection_screen_bounds
                            .map_or(rect, |bounds| bounds.union(rect).unwrap_or(bounds)),
                    );
                }
            }
            if !measure_only
                && item_lod == NodeLod::Full
                && item.selected
                && item.resizable
                && shows_resize_handles(item.screen_rect(), options)
            {
                push_resize_handles(&mut plan.resize_handles, id, item.screen_rect());
            }
        }

        if !presentation.dragging_nodes.is_empty() && plan.foreground_nodes.len() > 1 {
            plan.foreground_nodes
                .sort_by_key(|item| presentation.dragging_nodes.contains(&item.id));
        }
        plan
    }

    #[allow(clippy::too_many_arguments)]
    fn fill_edge_chrome<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        presentation: &InteractionPresentation,
        policy: &GraphPolicy,
        options: RenderLayoutOptions,
        plan: &mut RenderLayoutPlan,
        assign_emphasis: bool,
        live: Option<&crate::view::LiveEdgeRoutes>,
    ) {
        let emphasis_reach = assign_emphasis
            .then(|| self.cached_emphasis(source))
            .flatten();
        let viewport = self.viewport;
        let view_rect = viewport_rect(options.viewport_size);
        let show_chrome = viewport.is_valid()
            && view_rect.is_positive_finite()
            && !presentation.has_active_gesture();
        for &edge in &plan.visible_edges {
            let Some(facts) = source.edge(edge) else {
                continue;
            };
            let selected = self.selection.edges.contains(&edge);
            let hovered = presentation.hovered_edge == Some(edge);
            let has_label = options.include_unlabeled_edge_labels
                || facts.label.as_deref().is_some_and(|text| !text.is_empty());
            if !(selected
                || has_label
                || !facts.extra_labels.is_empty()
                || (show_chrome && hovered))
            {
                continue;
            }
            let route = match live {
                Some(map) => map
                    .get(&edge)
                    .map_or_else(|| self.edge_route(edge), Option::as_ref)
                    .map(Cow::Borrowed),
                None => self.scene_edge_route(source, &facts, presentation),
            };
            let Some(route) = route else {
                continue;
            };
            let effective_route = presentation
                .bending_edge
                .filter(|b| b.edge == edge)
                .map_or(facts.route, |b| b.route);
            let has_bend_handle = options.show_bend_handles
                && facts.waypoints.is_empty()
                && !policy.is_read_only()
                && selected
                && !route.proxied
                && effective_route.supports_bend_handle();
            if let Some(screen_pos) = viewport.screen_point_for_canvas(route.geometry_midpoint)
                && view_rect.contains_point(screen_pos)
            {
                if show_chrome && hovered && !route.proxied {
                    plan.hovered_edge_midpoint = Some((edge, screen_pos));
                }
                if has_bend_handle {
                    plan.bend_handles.push(BendHandleItem {
                        edge,
                        screen_pos,
                        has_custom_center: effective_route.center().is_some(),
                    });
                }
            }
            for (label_index, anchor) in route.label_anchors.iter().enumerate() {
                if !options.include_unlabeled_edge_labels
                    && facts
                        .label_at(label_index)
                        .is_none_or(|(text, _)| text.is_empty())
                {
                    continue;
                }
                let Some(screen_pos) = viewport
                    .screen_point_for_canvas(anchor.point)
                    .filter(|p| view_rect.contains_point(*p))
                else {
                    continue;
                };
                plan.edge_labels.push(EdgeLabelItem {
                    label_index,
                    canvas_pos: anchor.point,
                    tangent: anchor.tangent,
                    kind: facts.kind,
                    edge,
                    screen_pos,
                    selected,
                    hovered,
                    proxied: route.proxied,
                    has_bend_handle,
                    emphasis: emphasis_reach
                        .as_ref()
                        .map_or(NodeEmphasis::Normal, |r| r.edge_emphasis(edge)),
                });
            }
            if options.show_reconnect_knobs && selected && !route.proxied {
                push_reconnect_knobs(
                    &mut plan.reconnect_knobs,
                    self.explicit_branch(&facts).is_some(),
                    policy,
                    &facts,
                    &route,
                    viewport,
                    options,
                );
            }
        }
    }

    /// Resolves paths and layer membership from post-flush measurements.
    pub fn build_edge_paint_plan<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        viewport_size: ViewSize,
        presentation: &InteractionPresentation,
    ) -> EdgePaintPlan {
        let view_rect = ViewRect::new(ViewPoint::default(), viewport_size);
        let scene_edges = self.scene_edges(source, view_rect, presentation);
        self.resolve_dirty_edge_ids(source, scene_edges.iter().copied());
        let live = self.live_geometry(source, presentation);
        self.paint_edges(
            &live,
            source,
            presentation,
            &scene_edges,
            view_rect.to_canvas_rect(self.viewport),
        )
    }

    /// Resolves paths and layer membership from post-flush measurements using a precomputed
    /// visible-edge candidate set from Phase A ([`RenderLayoutPlan::visible_edges`]).
    pub fn build_edge_paint_plan_for_edges<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        presentation: &InteractionPresentation,
        edges: &[EdgeId],
    ) -> EdgePaintPlan {
        self.resolve_dirty_edge_ids(source, edges.iter().copied());
        let live = self.live_geometry(source, presentation);
        self.paint_edges(&live, source, presentation, edges, None)
    }

    fn paint_edges<S: GraphSource + ?Sized>(
        &self,
        live: &LiveGeometry,
        source: &S,
        presentation: &InteractionPresentation,
        edges: &[EdgeId],
        bounds: Option<CanvasRect>,
    ) -> EdgePaintPlan {
        let emphasis_reach = self.cached_emphasis(source);
        let mut plan = EdgePaintPlan::default();
        let mut stems = FxHashSet::default();
        let mut spines = rustc_hash::FxHashMap::default();
        // Quantize subpixel noise without conflating distinct ports or offsets on a wing.
        let key = |p: CanvasPoint| {
            (
                (f64::from(p.x) * 1024.).round() as i64,
                (f64::from(p.y) * 1024.).round() as i64,
            )
        };
        let mut trunk =
            |parent, side, segment: Option<(CanvasPoint, CanvasPoint)>, path: &EdgePath| {
                let Some((start, end)) = segment else {
                    return;
                };
                if start != end && stems.insert((parent, side, key(start), key(end))) {
                    plan.fork_trunks.push(ForkTrunkPaintItem {
                        parent,
                        side,
                        start,
                        end,
                    });
                }
                let Some(&crate::PathCommand::MoveTo(leg)) = path.commands.first() else {
                    return;
                };
                if leg == end {
                    return;
                }
                // Collinear runs on the same ray overlap. Paint their union only once.
                let ray = (
                    parent,
                    side,
                    key(end),
                    leg.x.total_cmp(&end.x),
                    leg.y.total_cmp(&end.y),
                );
                let index = *spines.entry(ray).or_insert_with(|| {
                    plan.fork_trunks.push(ForkTrunkPaintItem {
                        parent,
                        side,
                        start: end,
                        end: leg,
                    });
                    plan.fork_trunks.len() - 1
                });
                let spine = &mut plan.fork_trunks[index];
                if end.distance_to(leg) > end.distance_to(spine.end) {
                    spine.end = leg;
                }
            };
        for &edge in edges {
            let Some(facts) = source.edge(edge) else {
                continue;
            };
            let Some(route) = live
                .edges
                .get(&edge)
                .map_or_else(|| self.edge_route(edge), Option::as_ref)
            else {
                continue;
            };
            let proxied = route.proxied;
            let has_fork_trunk = route.trunk_segment.is_some();
            let effective_source = route.effective_source;
            let effective_target = route.effective_target;
            let source_side = route.endpoints.source.position;
            trunk(
                effective_source,
                source_side,
                route.trunk_segment,
                &route.path,
            );
            let (branch_depth, root_branch) = self.branch_metadata(facts.target);
            let path = if live.edges.contains_key(&edge) {
                EdgePathRef::Dynamic(route.path.clone())
            } else {
                EdgePathRef::Cached(edge)
            };
            let selected = self.selection.edges.contains(&edge);
            let hovered = presentation.hovered_edge == Some(edge);
            let emphasis = emphasis_reach
                .as_ref()
                .map_or(NodeEmphasis::Normal, |r| r.edge_emphasis(edge));
            let elevated = selected || hovered || emphasis == NodeEmphasis::Highlighted;
            let target_backoff = if elevated || proxied {
                0.0
            } else {
                facts
                    .target_anchor
                    .port_id()
                    .map_or(0.0, |pid| self.target_border_backoff_px(pid, presentation))
            };
            let item = EdgePaintItem {
                has_fork_trunk,
                view_edge: crate::ViewEdgeId::Authored(edge),
                source: facts.source,
                target: facts.target,
                effective_source,
                effective_target,
                branch_depth,
                root_branch,
                source_side,
                kind: facts.kind,
                proxied,
                selected,
                hovered,
                emphasis,
                source_marker: facts.source_marker,
                target_marker: facts.target_marker,
                target_marker_backoff_px: target_backoff,
                path,
            };
            if elevated {
                plan.elevated_edges.push(item);
            } else {
                plan.resting_edges.push(item);
            }
        }
        plan.summary_brackets = self.summary_brackets(&live.nodes, bounds);
        for item in &mut plan.summary_brackets {
            item.hovered = presentation.hovered_node == Some(item.summary_node);
            item.emphasis = emphasis_reach
                .as_ref()
                .map_or(NodeEmphasis::Normal, |reach| {
                    reach.node_emphasis(item.summary_node)
                });
        }
        if self.derived_route().is_some() {
            let live = &live.structural;
            let ids = if let Some(bounds) = bounds {
                self.structural_candidates(
                    bounds.expand(32.0 / self.viewport.zoom).unwrap_or(bounds),
                    Some(live),
                )
            } else {
                self.draw_order.clone()
            };
            for child in ids {
                let Some(route) = live
                    .get(&child)
                    .map_or_else(|| self.structural_route(child), Option::as_ref)
                else {
                    continue;
                };
                let parent = route.parent;
                trunk(
                    parent,
                    route.endpoints.source.position,
                    route.trunk_segment,
                    &route.path,
                );
                let (branch_depth, root_branch) = self.branch_metadata(child);
                let selected = self.selection.structural_branches.contains(&child);
                let hovered = presentation.hovered_structural_branch == Some(child);
                let emphasis = emphasis_reach.as_ref().map_or(NodeEmphasis::Normal, |r| {
                    if !matches!(self.emphasis_mode(),crate::EmphasisMode::Custom{edges,..} if !edges.is_empty()) && r.nodes.contains(&parent) && r.nodes.contains(&child) {
                        NodeEmphasis::Highlighted
                    } else {
                        NodeEmphasis::Dimmed
                    }
                });
                let item = EdgePaintItem {
                    has_fork_trunk: route.trunk_segment.is_some(),
                    view_edge: crate::ViewEdgeId::Structural(child),
                    source_side: route.endpoints.source.position,
                    kind: EdgeKind::Structural,
                    source: parent,
                    target: child,
                    effective_source: parent,
                    effective_target: child,
                    branch_depth,
                    root_branch,
                    selected,
                    hovered,
                    emphasis,
                    proxied: false,
                    source_marker: EdgeMarkerKind::None,
                    target_marker: EdgeMarkerKind::None,
                    target_marker_backoff_px: 0.0,
                    path: if live.contains_key(&child) {
                        EdgePathRef::Dynamic(route.path.clone())
                    } else {
                        EdgePathRef::Structural(child)
                    },
                };
                if selected || hovered || emphasis == NodeEmphasis::Highlighted {
                    plan.elevated_edges.push(item);
                } else {
                    plan.resting_edges.push(item);
                }
            }
        }
        plan
    }

    fn scene_edges<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        viewport: ViewRect,
        presentation: &InteractionPresentation,
    ) -> Vec<EdgeId> {
        if !viewport.is_positive_finite() {
            return Vec::new();
        }
        let active_nodes: FxHashSet<_> = visual_node_ids(presentation).collect();

        let extra = (!active_nodes.is_empty()).then_some(&active_nodes);
        let mut edges = self.visible_edge_ids(source, viewport, extra);
        if let Some(bend) = presentation.bending_edge
            && let Err(index) = edges.binary_search(&bend.edge)
            && self.edge_route(bend.edge).is_some()
        {
            edges.insert(index, bend.edge);
        }
        if let Some(hidden) = reconnecting_edge(presentation) {
            edges.retain(|&edge| edge != hidden);
        }
        edges
    }

    pub(crate) fn live_geometry<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        presentation: &InteractionPresentation,
    ) -> LiveGeometry {
        let mut active_edges = self.incident_route_ids(visual_node_ids(presentation));
        active_edges.extend(presentation.bending_edge.map(|bend| bend.edge));
        let mut edges = active_edges
            .into_iter()
            .filter_map(|edge| {
                match source
                    .edge(edge)
                    .and_then(|facts| self.scene_edge_route(source, &facts, presentation))
                {
                    Some(Cow::Borrowed(_)) => None,
                    Some(Cow::Owned(route)) => Some((edge, Some(route))),
                    None => Some((edge, None)),
                }
            })
            .collect::<crate::view::LiveEdgeRoutes>();
        if let Some(hidden) = reconnecting_edge(presentation) {
            edges.insert(hidden, None);
        }
        let nodes = self.live_node_overrides(presentation);
        LiveGeometry {
            hulls: self.frame_hulls(&nodes),
            structural: self.live_structural(presentation, &nodes),
            nodes,
            edges,
        }
    }

    fn scene_edge_route<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        edge: &EdgeFacts<'_>,
        presentation: &InteractionPresentation,
    ) -> Option<Cow<'_, CachedEdgeRoute>> {
        if self.suppresses(edge.kind) {
            return None;
        }
        let bend = presentation.bending_edge.filter(|b| b.edge == edge.id);
        let eff_src = self.visible_endpoint_or_proxy(edge.source)?;
        let eff_dst = self.visible_endpoint_or_proxy(edge.target)?;
        let translation = |nid| {
            if presentation.resizing_node.is_some_and(|r| r.node == nid)
                || presentation.node_size_overrides.contains_key(&nid)
            {
                None
            } else if presentation.dragging_nodes.contains(&nid) {
                Some(presentation.drag_delta)
            } else if let Some(&anim_pos) = presentation.node_visual_overrides.get(&nid) {
                source.node(nid).map(|n| anim_pos - n.pos)
            } else {
                None
            }
        };
        if !has_visual_override(presentation, eff_src)
            && !has_visual_override(presentation, eff_dst)
            && bend.is_none()
            && shared_edge_translation(edge, translation).is_none()
        {
            return self.edge_route(edge.id).map(Cow::Borrowed);
        }

        self.resolve_edge_live(
            source,
            edge,
            bend.map(|b| b.route),
            |nid| self.effective_node_rect(nid, presentation),
            translation,
        )
        .map(Cow::Owned)
    }

    fn target_border_backoff_px(
        &self,
        port: PortId,
        presentation: &InteractionPresentation,
    ) -> f32 {
        let Some(geom) = self.port_geometry(port) else {
            return 0.0;
        };
        let Some(node) = self.effective_node_rect(geom.node, presentation) else {
            return 0.0;
        };
        let Some(geom) = self.port_geometry_for_rect(port, geom.node, node) else {
            return 0.0;
        };
        let r = geom.rect_in_node;
        let inset = match geom.anchor.position {
            HandlePosition::Left => r.origin.x,
            HandlePosition::Right => node.size.width - (r.origin.x + r.size.width),
            HandlePosition::Top => r.origin.y,
            HandlePosition::Bottom => node.size.height - (r.origin.y + r.size.height),
        };
        if inset > 0.5 {
            inset * self.viewport.zoom + 1.5
        } else {
            0.0
        }
    }
}

fn shows_resize_handles(rect: ViewRect, options: RenderLayoutOptions) -> bool {
    let extent = options.min_resize_handle_extent_px;
    options.show_resize_handles
        && rect.is_positive_finite()
        && extent.is_finite()
        && rect.size.width >= extent.max(0.0)
        && rect.size.height >= extent.max(0.0)
}

fn push_resize_handles(out: &mut Vec<ResizeHandleItem>, node: NodeId, rect: ViewRect) {
    let ViewPoint { x, y } = rect.origin;
    let ViewSize { width, height } = rect.size;
    let mx = x + width * 0.5;
    let my = y + height * 0.5;
    out.extend(
        [
            (ResizeHandle::TopLeft, x, y),
            (ResizeHandle::Top, mx, y),
            (ResizeHandle::TopRight, x + width, y),
            (ResizeHandle::Right, x + width, my),
            (ResizeHandle::BottomRight, x + width, y + height),
            (ResizeHandle::Bottom, mx, y + height),
            (ResizeHandle::BottomLeft, x, y + height),
            (ResizeHandle::Left, x, my),
        ]
        .map(|(handle, hx, hy)| ResizeHandleItem {
            node,
            handle,
            screen_pos: ViewPoint::new(hx, hy),
        }),
    );
}

fn push_reconnect_knobs(
    out: &mut Vec<ReconnectKnobItem>,
    parent_only: bool,
    policy: &GraphPolicy,
    edge: &EdgeFacts<'_>,
    route: &CachedEdgeRoute,
    viewport: ViewportTransform,
    options: RenderLayoutOptions,
) {
    // The reconnect handle belongs to the exclusive leg, never the shared stem.
    let Some(&crate::PathCommand::MoveTo(first)) = route.path.commands.first() else {
        return;
    };
    let (Some(start), Some(end)) = (
        viewport.screen_point_for_canvas(first),
        viewport.screen_point_for_canvas(route.endpoints.target.point),
    ) else {
        return;
    };
    let inset = if options.reconnect_knob_inset_px.is_finite()
        && start.distance_to(end) > options.reconnect_knob_min_span_px.max(0.0)
    {
        options.reconnect_knob_inset_px.max(0.0)
    } else {
        0.0
    };
    for (endpoint, anchor, screen, inset) in [
        (EdgeEndpoint::Source, EdgePathAnchor::Source, start, inset),
        (EdgeEndpoint::Target, EdgePathAnchor::Target, end, -inset),
    ] {
        if (!parent_only || endpoint == EdgeEndpoint::Source)
            && policy.edge_reconnectable(edge, endpoint)
            && let Ok(sample) = route.path.sample(anchor)
        {
            out.push(ReconnectKnobItem {
                edge: edge.id,
                endpoint,
                screen_pos: ViewPoint::new(
                    screen.x + sample.tangent.x * inset,
                    screen.y + sample.tangent.y * inset,
                ),
            });
        }
    }
}

fn reconnecting_edge(presentation: &InteractionPresentation) -> Option<EdgeId> {
    presentation
        .connection_preview
        .as_ref()
        .and_then(|preview| preview.reconnecting_edge)
}

fn viewport_rect(size: ViewSize) -> ViewRect {
    ViewRect::new(ViewPoint::default(), size)
}

// ---------------------------------------------------------------------------
// MiniMap Projection & Scene
// ---------------------------------------------------------------------------

/// Aspect-preserving world-to-panel projection. Keep a copy for the duration of a minimap drag.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MiniMapProjection {
    pub world: CanvasRect,
    pub panel_rect: ViewRect,
    pub scale: f32,
    pub offset_x: f32,
    pub offset_y: f32,
}

impl MiniMapProjection {
    #[must_use]
    pub fn build(world: CanvasRect, panel_rect: ViewRect, padding_px: f32) -> Option<Self> {
        if !world.is_positive_finite()
            || !panel_rect.is_positive_finite()
            || !padding_px.is_finite()
        {
            return None;
        }
        let padding = padding_px.max(0.0);
        let width = panel_rect.size.width;
        let height = panel_rect.size.height;
        let available = |extent: f32| (extent - 2.0 * padding).max(8.0_f32.min(extent));
        let scale =
            (available(width) / world.size.width).min(available(height) / world.size.height);
        if !scale.is_finite() || scale <= 0.0 {
            return None;
        }
        Some(Self {
            world,
            panel_rect,
            scale,
            offset_x: panel_rect.origin.x + (width - world.size.width * scale) * 0.5,
            offset_y: panel_rect.origin.y + (height - world.size.height * scale) * 0.5,
        })
    }

    /// Unions live content and the visible viewport, using cached `O(1)` content bounds when no
    /// drag/resize/animation is in flight.
    #[must_use]
    pub fn world_bounds<S: GraphSource + ?Sized>(
        source: &S,
        view: &CanvasView,
        presentation: &InteractionPresentation,
        canvas_viewport_size: ViewSize,
    ) -> Option<CanvasRect> {
        let has_live_motion = visual_node_ids(presentation).next().is_some();

        let content = if !has_live_motion {
            view.content_bounds(source, false)
        } else {
            let mut acc = None::<CanvasRect>;
            for &id in &view.draw_order {
                if let Some(rect) = view.effective_node_rect(id, presentation) {
                    include_canvas_rect(&mut acc, rect);
                }
            }
            acc
        };

        let visible =
            ViewRect::new(ViewPoint::default(), canvas_viewport_size).to_canvas_rect(view.viewport);
        let bounds = match (content, visible) {
            (Some(a), Some(b)) => a.union(b).unwrap_or(a),
            (Some(rect), None) | (None, Some(rect)) => rect,
            (None, None) => CanvasRect::new(
                CanvasPoint::new(-200.0, -150.0),
                CanvasSize::new(400.0, 300.0),
            ),
        };
        bounds
            .expand(60.0)
            .or(Some(bounds).filter(|rect| rect.is_positive_finite()))
    }

    #[must_use]
    pub fn canvas_to_minimap(&self, point: CanvasPoint) -> ViewPoint {
        ViewPoint::new(
            self.offset_x + (point.x - self.world.origin.x) * self.scale,
            self.offset_y + (point.y - self.world.origin.y) * self.scale,
        )
    }

    #[must_use]
    pub fn canvas_rect_to_minimap(&self, rect: CanvasRect) -> ViewRect {
        let origin = self.canvas_to_minimap(rect.origin);
        let panel = self.panel_rect;
        let min_width = (panel.origin.x + panel.size.width - origin.x).clamp(0.0, 2.0);
        let min_height = (panel.origin.y + panel.size.height - origin.y).clamp(0.0, 2.0);
        ViewRect::new(
            origin,
            ViewSize::new(
                (rect.size.width * self.scale).max(min_width),
                (rect.size.height * self.scale).max(min_height),
            ),
        )
    }

    #[must_use]
    pub fn minimap_to_canvas(&self, point: ViewPoint) -> CanvasPoint {
        CanvasPoint::new(
            self.world.origin.x + (point.x - self.offset_x) / self.scale,
            self.world.origin.y + (point.y - self.offset_y) / self.scale,
        )
    }

    #[must_use]
    pub fn viewport_pan_for_center(
        &self,
        target_canvas_center: CanvasPoint,
        viewport: ViewportTransform,
        canvas_viewport_size: ViewSize,
    ) -> CanvasPoint {
        if !viewport.is_valid()
            || !target_canvas_center.is_finite()
            || !canvas_viewport_size.width.is_finite()
            || !canvas_viewport_size.height.is_finite()
            || canvas_viewport_size.width < 0.0
            || canvas_viewport_size.height < 0.0
        {
            return viewport.pan;
        }
        let zoom = f64::from(viewport.zoom);
        let pan = CanvasPoint::new(
            (f64::from(canvas_viewport_size.width) * 0.5 / zoom - f64::from(target_canvas_center.x))
                as f32,
            (f64::from(canvas_viewport_size.height) * 0.5 / zoom
                - f64::from(target_canvas_center.y)) as f32,
        );
        if pan.is_finite() { pan } else { viewport.pan }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct MiniMapNodeRect {
    pub node: NodeId,
    pub rect: ViewRect,
    pub selected: bool,
    pub is_container: bool,
    pub emphasis: NodeEmphasis,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct MiniMapOptions {
    pub show_edges: bool,
    /// Optional cap on rendered minimap edge lines to keep huge 5k+ graphs responsive.
    pub max_edges: Option<usize>,
}

impl Default for MiniMapOptions {
    fn default() -> Self {
        Self {
            show_edges: true,
            max_edges: Some(2000),
        }
    }
}

impl MiniMapOptions {
    #[must_use]
    pub const fn with_edges(show_edges: bool) -> Self {
        Self {
            show_edges,
            max_edges: Some(2000),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MiniMapScene {
    pub containers: Vec<MiniMapNodeRect>,
    pub nodes: Vec<MiniMapNodeRect>,
    pub edges: Vec<(ViewPoint, ViewPoint)>,
    pub viewport_rect: ViewRect,
}

/// Projects post-flush node bounds, edge endpoints, and the viewport into a minimap panel.
#[must_use]
pub fn build_minimap_scene<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    presentation: &InteractionPresentation,
    canvas_viewport_size: ViewSize,
    projection: MiniMapProjection,
    options: MiniMapOptions,
) -> MiniMapScene {
    let mut scene = MiniMapScene {
        viewport_rect: ViewRect::new(ViewPoint::default(), canvas_viewport_size)
            .to_canvas_rect(view.viewport)
            .map_or_else(ViewRect::default, |rect| {
                projection.canvas_rect_to_minimap(rect)
            }),
        ..MiniMapScene::default()
    };
    let emphasis_reach = view.cached_emphasis(source);
    for &id in &view.draw_order {
        if !view.is_node_effectively_visible(id) {
            continue;
        }
        let Some(node) = source.node(id) else {
            continue;
        };
        let Some(rect) = view.effective_node_rect(id, presentation) else {
            continue;
        };
        let is_container = node.z_index < 0 || node.is_container;
        let item = MiniMapNodeRect {
            node: id,
            rect: projection.canvas_rect_to_minimap(rect),
            selected: view.selection.nodes.contains(&id),
            is_container,
            emphasis: emphasis_reach
                .as_ref()
                .map_or(NodeEmphasis::Normal, |r| r.node_emphasis(id)),
        };
        if is_container {
            scene.containers.push(item);
        } else {
            scene.nodes.push(item);
        }
    }

    if options.show_edges {
        let hidden = reconnecting_edge(presentation);
        let max_edges = options.max_edges.unwrap_or(usize::MAX);
        if view.derived_route().is_some() {
            for &id in view.draw_order() {
                if scene.edges.len() >= max_edges {
                    break;
                }
                if presentation
                    .branch_reconnect
                    .is_some_and(|(child, _)| child == id)
                {
                    continue;
                }
                if let Some(route) = view.structural_route(id)
                    && let Some(a) = view
                        .effective_node_rect(route.parent, presentation)
                        .and_then(CanvasRect::center)
                    && let Some(b) = view
                        .effective_node_rect(id, presentation)
                        .and_then(CanvasRect::center)
                {
                    scene.edges.push((
                        projection.canvas_to_minimap(a),
                        projection.canvas_to_minimap(b),
                    ));
                }
            }
        }
        source.for_each_edge(&mut |edge| {
            if view.suppresses(edge.kind)
                || scene.edges.len() >= max_edges
                || edge.hidden
                || Some(edge.id) == hidden
            {
                return;
            }
            let (Some(eff_src), Some(eff_dst)) = (
                view.visible_endpoint_or_proxy(edge.source),
                view.visible_endpoint_or_proxy(edge.target),
            ) else {
                return;
            };
            if eff_src == eff_dst && (eff_src != edge.source || eff_dst != edge.target) {
                return;
            }
            let (Some(src_rect), Some(dst_rect)) = (
                view.effective_node_rect(eff_src, presentation),
                view.effective_node_rect(eff_dst, presentation),
            ) else {
                return;
            };
            if let (Some(start), Some(end)) = (src_rect.center(), dst_rect.center()) {
                scene.edges.push((
                    projection.canvas_to_minimap(start),
                    projection.canvas_to_minimap(end),
                ));
            }
        });
    }
    scene
}
