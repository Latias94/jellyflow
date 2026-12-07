//! Framework-neutral two-phase scene planning, split at the adapter's geometry flush.

use std::borrow::Cow;

use rustc_hash::FxHashSet;

use crate::geometry::include_canvas_rect;
use crate::model::{EdgeKind, EdgeMarkerKind, NodeSizing, normalized_origin};
use crate::view::{NodeEmphasis, shared_edge_translation};
use crate::{
    CachedEdgeRoute, CanvasPoint, CanvasRect, CanvasSize, CanvasView, EdgeEndpoint, EdgeFacts,
    EdgeId, EdgePath, EdgePathAnchor, GraphPolicy, GraphSource, HandlePosition,
    InteractionPresentation, NodeId, PortId, ResizeHandle, ViewPoint, ViewRect, ViewSize,
    ViewportTransform,
};

/// The topmost canvas target, in visual layer order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CanvasHitTarget {
    Port(PortId),
    ForegroundNode(NodeId),
    Edge(EdgeId),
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
    /// Includes a label anchor for unlabeled edges when an adapter supplies a custom renderer.
    pub include_unlabeled_edge_labels: bool,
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
            include_unlabeled_edge_labels: false,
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
        if self.include_unmeasured_offscreen {
            return NodeLod::Full;
        }
        if self
            .overview_zoom_threshold
            .is_some_and(|t| t.is_finite() && t > 0.0 && zoom < t)
        {
            return NodeLod::Overview;
        }
        if self
            .compact_zoom_threshold
            .is_some_and(|t| t.is_finite() && t > 0.0 && zoom < t)
        {
            return NodeLod::Compact;
        }
        NodeLod::Full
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
        matches!(self.lod, NodeLod::Full) && !self.resizing && !self.animating_size
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResizeHandleItem {
    pub node: NodeId,
    pub handle: ResizeHandle,
    pub screen_pos: ViewPoint,
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct EdgeLabelItem {
    pub edge: EdgeId,
    pub screen_pos: ViewPoint,
    pub selected: bool,
    pub hovered: bool,
    pub proxied: bool,
    pub has_bend_handle: bool,
    pub emphasis: NodeEmphasis,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BendHandleItem {
    pub edge: EdgeId,
    pub screen_pos: ViewPoint,
    pub has_custom_center: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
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
    pub(crate) scene_rev: u64,
    pub resize_handles: Vec<ResizeHandleItem>,
    pub edge_labels: Vec<EdgeLabelItem>,
    pub bend_handles: Vec<BendHandleItem>,
    pub reconnect_knobs: Vec<ReconnectKnobItem>,
    /// Screen-space union of selected cards intersecting the viewport at rest.
    pub selection_screen_bounds: Option<ViewRect>,
    /// Screen-space label point of the hovered, visible, non-proxied edge at rest.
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
    Dynamic(EdgePath),
}

impl EdgePathRef {
    #[must_use]
    pub fn path<'a>(&'a self, view: &'a CanvasView) -> Option<&'a EdgePath> {
        match self {
            Self::Cached(edge) => view.edge_route(*edge).map(|route| &route.path),
            Self::Dynamic(path) => Some(path),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct EdgePaintItem {
    pub edge: EdgeId,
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

/// Phase B. Build after flushing measurements and use with the same frame's view cache.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct EdgePaintPlan {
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
        let viewport = self.viewport;
        let view_rect = ViewRect::new(ViewPoint::default(), options.viewport_size);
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
            let mut seen: FxHashSet<NodeId> = ids.iter().copied().collect();
            let visible_count = ids.len();
            for id in presentation
                .dragging_nodes
                .iter()
                .copied()
                .chain(presentation.resizing_node.map(|r| r.node))
                .chain(presentation.node_visual_overrides.keys().copied())
                .chain(presentation.node_size_overrides.keys().copied())
            {
                if seen.insert(id)
                    && self.is_node_effectively_visible(id)
                    && live_node_rect(source, self, presentation, id)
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

        let emphasis_reach = self.resolve_emphasis(source);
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
            let canonical_pos = resize.map_or(node.pos, |r| r.pos);
            let pos = if resize.is_some() {
                canonical_pos
            } else if presentation.dragging_nodes.contains(&id) {
                canonical_pos.offset(presentation.drag_delta)
            } else if let Some(&animated_pos) = presentation.node_visual_overrides.get(&id) {
                animated_pos
            } else {
                canonical_pos
            };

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
            let known_size = if let Some(r) = resize {
                r.rect.size
            } else if let Some(sz) = animated_size {
                sz
            } else {
                effective_sizing.resolve(self.node_size(id), self.default_node_size)
            };
            let origin = normalized_origin(node.origin);
            let layer = if measure_only {
                NodeLayer::MeasureOnly
            } else if node.z_index < 0 {
                NodeLayer::Backdrop
            } else {
                NodeLayer::Foreground
            };
            let item_lod = if measure_only { NodeLod::Full } else { lod };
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
                    .screen_point_for_canvas(CanvasPoint::new(
                        pos.x - known_size.width * origin.0,
                        pos.y - known_size.height * origin.1,
                    ))
                    .unwrap_or_default(),
                screen_size: ViewSize::new(
                    known_size.width * viewport.zoom,
                    known_size.height * viewport.zoom,
                ),
                z_index: node.z_index,
                selected: self.selection.nodes.contains(&id),
                hovered: presentation.hovered_node == Some(id),
                resizable: policy.node_resizable(&node),
                resizing: resize.is_some(),
                animating_size: animated_size.is_some(),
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
            let min_extent = options.min_resize_handle_extent_px;
            if !measure_only
                && item_lod == NodeLod::Full
                && item.selected
                && item.resizable
                && item.screen_size.is_positive_finite()
                && min_extent.is_finite()
                && item.screen_size.width >= min_extent.max(0.0)
                && item.screen_size.height >= min_extent.max(0.0)
            {
                push_resize_handles(&mut plan.resize_handles, item);
            }
        }

        // Elevate every actively dragged card above stationary cards while preserving internal z-order.
        if !presentation.dragging_nodes.is_empty() && plan.foreground_nodes.len() > 1 {
            plan.foreground_nodes
                .sort_by_key(|item| presentation.dragging_nodes.contains(&item.id));
        }

        let scene_edges = self.scene_edges(source, view_rect, presentation);
        plan.visible_edges = scene_edges.clone();
        plan.scene_rev = self.scene_rev();
        for edge in scene_edges {
            let Some(facts) = source.edge(edge) else {
                continue;
            };
            let selected = self.selection.edges.contains(&edge);
            let hovered = presentation.hovered_edge == Some(edge);
            let has_label = options.include_unlabeled_edge_labels
                || facts.label.as_deref().is_some_and(|text| !text.is_empty());
            if !(selected || has_label || (show_chrome && hovered)) {
                continue;
            }
            let Some(route) = self.scene_edge_route(source, &facts, presentation) else {
                continue;
            };
            let effective_route = presentation
                .bending_edge
                .filter(|b| b.edge == edge)
                .map_or(facts.route, |b| b.route);
            let has_bend_handle =
                selected && !route.proxied && effective_route.supports_bend_handle();
            if let Some(screen_pos) = viewport.screen_point_for_canvas(route.path.label.point) {
                if show_chrome && hovered && !route.proxied {
                    plan.hovered_edge_midpoint = Some((edge, screen_pos));
                }
                if has_label {
                    plan.edge_labels.push(EdgeLabelItem {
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
                if has_bend_handle {
                    plan.bend_handles.push(BendHandleItem {
                        edge,
                        screen_pos,
                        has_custom_center: effective_route.center().is_some(),
                    });
                }
            }
            if selected && !route.proxied {
                push_reconnect_knobs(
                    &mut plan.reconnect_knobs,
                    policy,
                    &facts,
                    &route,
                    viewport,
                    options,
                );
            }
        }
        plan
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
        self.build_edge_paint_plan_for_edges(source, presentation, &scene_edges)
    }

    /// Resolves paths and layer membership from post-flush measurements using a precomputed
    /// visible-edge candidate set from Phase A ([`RenderLayoutPlan::visible_edges`]).
    pub fn build_edge_paint_plan_for_edges<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        presentation: &InteractionPresentation,
        edges: &[EdgeId],
    ) -> EdgePaintPlan {
        self.refresh_dirty_routes(source);
        let emphasis_reach = self.resolve_emphasis(source);
        let mut plan = EdgePaintPlan::default();
        for &edge in edges {
            let Some(facts) = source.edge(edge) else {
                continue;
            };
            let Some(route) = self.scene_edge_route(source, &facts, presentation) else {
                continue;
            };
            let proxied = route.proxied;
            let path = match route {
                Cow::Owned(route) => EdgePathRef::Dynamic(route.path),
                Cow::Borrowed(_) => EdgePathRef::Cached(edge),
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
                    .map_or(0.0, |pid| self.target_border_backoff_px(source, pid))
            };
            let item = EdgePaintItem {
                edge,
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
        let mut active_nodes = FxHashSet::default();
        active_nodes.extend(presentation.dragging_nodes.iter().copied());
        if let Some(r) = presentation.resizing_node {
            active_nodes.insert(r.node);
        }
        active_nodes.extend(presentation.node_visual_overrides.keys().copied());
        active_nodes.extend(presentation.node_size_overrides.keys().copied());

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

    fn scene_edge_route<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        edge: &EdgeFacts<'_>,
        presentation: &InteractionPresentation,
    ) -> Option<Cow<'_, CachedEdgeRoute>> {
        let bend = presentation.bending_edge.filter(|b| b.edge == edge.id);
        let eff_src = self.visible_endpoint_or_proxy(edge.source)?;
        let eff_dst = self.visible_endpoint_or_proxy(edge.target)?;
        let has_drag = (presentation.drag_delta.x != 0.0 || presentation.drag_delta.y != 0.0)
            && (presentation.dragging_nodes.contains(&eff_src)
                || presentation.dragging_nodes.contains(&eff_dst));
        let has_resize = presentation
            .resizing_node
            .is_some_and(|r| r.node == eff_src || r.node == eff_dst);
        let has_anim = presentation.node_visual_overrides.contains_key(&eff_src)
            || presentation.node_visual_overrides.contains_key(&eff_dst)
            || presentation.node_size_overrides.contains_key(&eff_src)
            || presentation.node_size_overrides.contains_key(&eff_dst);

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
        if !has_drag
            && !has_resize
            && !has_anim
            && bend.is_none()
            && shared_edge_translation(edge, translation).is_none()
        {
            return self.edge_route(edge.id).map(Cow::Borrowed);
        }

        self.resolve_edge_live(
            source,
            edge,
            bend.map(|b| b.route),
            |nid| live_node_rect(source, self, presentation, nid),
            translation,
        )
        .map(Cow::Owned)
    }

    fn target_border_backoff_px<S: GraphSource + ?Sized>(&self, source: &S, port: PortId) -> f32 {
        let Some(geom) = self.port_geometry(port) else {
            return 0.0;
        };
        let Some(node) = self.node_rect(source, geom.node) else {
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

fn push_resize_handles(out: &mut Vec<ResizeHandleItem>, item: NodeLayoutItem) {
    let ViewPoint { x, y } = item.screen_top_left;
    let ViewSize { width, height } = item.screen_size;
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
            node: item.id,
            handle,
            screen_pos: ViewPoint::new(hx, hy),
        }),
    );
}

fn push_reconnect_knobs(
    out: &mut Vec<ReconnectKnobItem>,
    policy: &GraphPolicy,
    edge: &EdgeFacts<'_>,
    route: &CachedEdgeRoute,
    viewport: ViewportTransform,
    options: RenderLayoutOptions,
) {
    let (Some(start), Some(end)) = (
        viewport.screen_point_for_canvas(route.endpoints.source.point),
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
        if policy.edge_reconnectable(edge, endpoint)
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

fn live_node_rect<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    presentation: &InteractionPresentation,
    node: NodeId,
) -> Option<CanvasRect> {
    if let Some(resize) = presentation.resizing_node.filter(|r| r.node == node) {
        return Some(resize.rect);
    }
    let rect = view.node_rect(source, node)?;
    let anim_size = presentation.node_size_overrides.get(&node).copied();
    let pos_override = presentation.node_visual_overrides.get(&node).copied();
    if presentation.dragging_nodes.contains(&node) {
        rect.translated(presentation.drag_delta)
    } else if anim_size.is_some() || pos_override.is_some() {
        let facts = source.node(node)?;
        let pos = pos_override.unwrap_or(facts.pos);
        let size = anim_size.unwrap_or(rect.size);
        let origin = normalized_origin(facts.origin);
        let out = CanvasRect::new(
            CanvasPoint::new(
                pos.x - size.width * origin.0,
                pos.y - size.height * origin.1,
            ),
            size,
        );
        out.is_positive_finite().then_some(out)
    } else {
        Some(rect)
    }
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
        let has_live_motion = !presentation.dragging_nodes.is_empty()
            || presentation.resizing_node.is_some()
            || !presentation.node_visual_overrides.is_empty()
            || !presentation.node_size_overrides.is_empty();

        let content = if !has_live_motion {
            view.content_bounds(source, false)
        } else {
            let mut acc = None::<CanvasRect>;
            for &id in &view.draw_order {
                if view.is_node_effectively_visible(id)
                    && let Some(rect) = live_node_rect(source, view, presentation, id)
                {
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
    let emphasis_reach = view.resolve_emphasis(source);
    for &id in &view.draw_order {
        if !view.is_node_effectively_visible(id) {
            continue;
        }
        let Some(node) = source.node(id) else {
            continue;
        };
        let Some(rect) = live_node_rect(source, view, presentation, id).filter(|r| r.is_finite())
        else {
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
        source.for_each_edge(&mut |edge| {
            if scene.edges.len() >= max_edges || edge.hidden || Some(edge.id) == hidden {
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
                live_node_rect(source, view, presentation, eff_src),
                live_node_rect(source, view, presentation, eff_dst),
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
