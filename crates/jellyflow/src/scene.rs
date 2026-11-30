//! Framework-neutral scene planning, split at the adapter's geometry flush.

use std::collections::HashSet;

use crate::geometry::include_canvas_rect;
use crate::model::normalized_origin;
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

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RenderLayoutOptions {
    pub viewport_size: ViewSize,
    pub cull_margin_px: f32,
    pub include_unmeasured_offscreen: bool,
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
            overview_zoom_threshold: None,
            include_unlabeled_edge_labels: false,
            min_resize_handle_extent_px: 28.0,
            reconnect_knob_min_span_px: 48.0,
            reconnect_knob_inset_px: 14.0,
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
pub struct NodeLayoutItem {
    pub id: NodeId,
    pub layer: NodeLayer,
    pub pos: CanvasPoint,
    pub canonical_pos: CanvasPoint,
    pub origin: (f32, f32),
    pub explicit_size: Option<CanvasSize>,
    pub known_size: CanvasSize,
    pub screen_top_left: ViewPoint,
    pub screen_size: ViewSize,
    pub z_index: i32,
    pub selected: bool,
    pub resizable: bool,
    pub group: bool,
}

impl NodeLayoutItem {
    #[must_use]
    pub fn screen_rect(&self) -> ViewRect {
        ViewRect::new(self.screen_top_left, self.screen_size)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResizeHandleItem {
    pub node: NodeId,
    pub handle: ResizeHandle,
    pub screen_pos: ViewPoint,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgeLabelItem {
    pub edge: EdgeId,
    pub screen_pos: ViewPoint,
    pub selected: bool,
    pub hovered: bool,
    pub has_bend_handle: bool,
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
pub struct RenderLayoutPlan {
    pub viewport: ViewportTransform,
    pub overview_mode: bool,
    pub backdrop_nodes: Vec<NodeLayoutItem>,
    pub foreground_nodes: Vec<NodeLayoutItem>,
    pub measure_only_nodes: Vec<NodeLayoutItem>,
    pub resize_handles: Vec<ResizeHandleItem>,
    pub edge_labels: Vec<EdgeLabelItem>,
    pub bend_handles: Vec<BendHandleItem>,
    pub reconnect_knobs: Vec<ReconnectKnobItem>,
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
pub struct EdgePaintItem {
    pub edge: EdgeId,
    pub selected: bool,
    pub hovered: bool,
    pub target_marker_backoff_px: f32,
    pub path: EdgePathRef,
}

/// Phase B. Build after flushing measurements and use with the same frame's view cache.
#[derive(Debug, Clone, Default, PartialEq)]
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
        let overview_mode = !options.include_unmeasured_offscreen
            && options
                .overview_zoom_threshold
                .is_some_and(|zoom| zoom.is_finite() && zoom > 0.0 && viewport.zoom < zoom);
        let mut plan = RenderLayoutPlan {
            viewport,
            overview_mode,
            ..RenderLayoutPlan::default()
        };
        let mut ids = if let Some(bounds) = view_rect.to_canvas_rect(viewport) {
            let margin = options.cull_margin_px.max(0.0);
            let mut ids = self.visible_nodes(source, view_rect, margin);
            let expanded = bounds.expand(margin / viewport.zoom).unwrap_or(bounds);
            let visible_count = ids.len();
            for id in presentation
                .dragging_nodes
                .iter()
                .copied()
                .chain(presentation.resizing_node.map(|r| r.node))
            {
                if !ids.contains(&id)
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
            let mut ids = self.draw_order.clone();
            self.sort_nodes_for_paint(&mut ids);
            ids
        };
        let visible_count = ids.len();
        if options.include_unmeasured_offscreen && view_rect.is_positive_finite() {
            let visible: HashSet<_> = ids.iter().copied().collect();
            ids.extend(
                self.draw_order
                    .iter()
                    .copied()
                    .filter(|id| !visible.contains(id) && self.node_size(*id).is_none()),
            );
        }
        for (index, id) in ids.into_iter().enumerate() {
            let measure_only = index >= visible_count;
            let Some(node) = source
                .node(id)
                .filter(|node| !node.hidden && (!measure_only || node.size.is_none()))
            else {
                continue;
            };
            let resize = presentation.resizing_node.filter(|r| r.node == id);
            let canonical_pos = resize.map_or(node.pos, |r| r.pos);
            let pos = if resize.is_none() && presentation.dragging_nodes.contains(&id) {
                canonical_pos.offset(presentation.drag_delta)
            } else {
                canonical_pos
            };
            let explicit_size = resize.map(|r| r.size).or(node.size);
            let known_size = explicit_size
                .or_else(|| self.node_size(id))
                .unwrap_or(self.default_node_size);
            let origin = normalized_origin(node.origin);
            let layer = if measure_only {
                NodeLayer::MeasureOnly
            } else if node.z_index < 0 {
                NodeLayer::Backdrop
            } else {
                NodeLayer::Foreground
            };
            let item = NodeLayoutItem {
                id,
                layer,
                pos,
                canonical_pos,
                origin,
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
                resizable: policy.node_resizable(&node),
                group: node.group,
            };
            match layer {
                NodeLayer::Backdrop => plan.backdrop_nodes.push(item),
                NodeLayer::Foreground => plan.foreground_nodes.push(item),
                NodeLayer::MeasureOnly => plan.measure_only_nodes.push(item),
            }
            let min_extent = options.min_resize_handle_extent_px;
            if !measure_only
                && !overview_mode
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

        for edge in self.scene_edges(source, view_rect, presentation) {
            let Some(facts) = source.edge(edge) else {
                continue;
            };
            let selected = self.selection.edges.contains(&edge);
            let has_label = options.include_unlabeled_edge_labels
                || facts.label.as_deref().is_some_and(|text| !text.is_empty());
            if !selected && !has_label {
                continue;
            }
            let dynamic = self.live_edge_route(source, &facts, presentation);
            let Some(route) = dynamic.as_ref().or_else(|| self.edge_route(edge)) else {
                continue;
            };
            let effective_route = presentation
                .bending_edge
                .filter(|b| b.edge == edge)
                .map_or(facts.route, |b| b.route);
            let has_bend_handle = selected && effective_route.supports_bend_handle();
            if let Some(screen_pos) = viewport.screen_point_for_canvas(route.path.label.point) {
                if has_label {
                    plan.edge_labels.push(EdgeLabelItem {
                        edge,
                        screen_pos,
                        selected,
                        hovered: presentation.hovered_edge == Some(edge),
                        has_bend_handle,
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
            if selected {
                push_reconnect_knobs(
                    &mut plan.reconnect_knobs,
                    policy,
                    &facts,
                    route,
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
        let mut plan = EdgePaintPlan::default();
        let view_rect = ViewRect::new(ViewPoint::default(), viewport_size);
        for edge in self.scene_edges(source, view_rect, presentation) {
            let Some(facts) = source.edge(edge) else {
                continue;
            };
            let path = if let Some(route) = self.live_edge_route(source, &facts, presentation) {
                EdgePathRef::Dynamic(route.path)
            } else if self.edge_route(edge).is_some() {
                EdgePathRef::Cached(edge)
            } else {
                continue;
            };
            let selected = self.selection.edges.contains(&edge);
            let hovered = presentation.hovered_edge == Some(edge);
            let elevated = selected || hovered;
            let item = EdgePaintItem {
                edge,
                selected,
                hovered,
                path,
                target_marker_backoff_px: if elevated {
                    0.0
                } else {
                    self.target_border_backoff_px(source, facts.to)
                },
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
        let dragging =
            (!presentation.dragging_nodes.is_empty()).then_some(&presentation.dragging_nodes);
        let mut edges = self.visible_edge_ids(source, viewport, dragging);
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

    fn live_edge_route<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        edge: &EdgeFacts<'_>,
        presentation: &InteractionPresentation,
    ) -> Option<CachedEdgeRoute> {
        if let Some(bend) = presentation.bending_edge.filter(|b| b.edge == edge.id) {
            self.resolve_edge_with_route(source, edge, bend.route)
        } else {
            self.resolve_edge_if_moved(
                source,
                edge,
                &presentation.dragging_nodes,
                presentation.drag_delta,
            )
        }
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
    out.extend(
        [
            (ResizeHandle::TopLeft, x, y),
            (ResizeHandle::TopRight, x + width, y),
            (ResizeHandle::BottomLeft, x, y + height),
            (ResizeHandle::BottomRight, x + width, y + height),
        ]
        .map(|(handle, x, y)| ResizeHandleItem {
            node: item.id,
            handle,
            screen_pos: ViewPoint::new(x, y),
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
    if presentation.dragging_nodes.contains(&node) {
        rect.translated(presentation.drag_delta)
    } else {
        Some(rect)
    }
}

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

    /// Unions live content and the visible viewport, with breathing room for outlying nodes.
    #[must_use]
    pub fn world_bounds<S: GraphSource + ?Sized>(
        source: &S,
        view: &CanvasView,
        presentation: &InteractionPresentation,
        canvas_viewport_size: ViewSize,
    ) -> Option<CanvasRect> {
        let mut content = None::<CanvasRect>;
        source.for_each_node(&mut |node| {
            if !node.hidden
                && let Some(rect) = live_node_rect(source, view, presentation, node.id)
            {
                include_canvas_rect(&mut content, rect);
            }
        });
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
pub struct MiniMapNodeRect {
    pub node: NodeId,
    pub rect: ViewRect,
    pub selected: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MiniMapScene {
    pub groups: Vec<MiniMapNodeRect>,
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
    show_edges: bool,
) -> MiniMapScene {
    let mut scene = MiniMapScene {
        viewport_rect: ViewRect::new(ViewPoint::default(), canvas_viewport_size)
            .to_canvas_rect(view.viewport)
            .map_or_else(ViewRect::default, |rect| {
                projection.canvas_rect_to_minimap(rect)
            }),
        ..MiniMapScene::default()
    };
    for &id in &view.draw_order {
        let Some(node) = source.node(id).filter(|n| !n.hidden) else {
            continue;
        };
        let Some(rect) = live_node_rect(source, view, presentation, id).filter(|r| r.is_finite())
        else {
            continue;
        };
        let item = MiniMapNodeRect {
            node: id,
            rect: projection.canvas_rect_to_minimap(rect),
            selected: view.selection.nodes.contains(&id),
        };
        if node.z_index < 0 || node.group {
            scene.groups.push(item);
        } else {
            scene.nodes.push(item);
        }
    }

    if show_edges {
        let hidden = reconnecting_edge(presentation);
        source.for_each_edge(&mut |edge| {
            if !edge.hidden
                && Some(edge.id) != hidden
                && let (Some(start), Some(end)) = (
                    minimap_port(source, view, presentation, edge.from),
                    minimap_port(source, view, presentation, edge.to),
                )
            {
                scene.edges.push((
                    projection.canvas_to_minimap(start),
                    projection.canvas_to_minimap(end),
                ));
            }
        });
    }
    scene
}

fn minimap_port<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    presentation: &InteractionPresentation,
    id: PortId,
) -> Option<CanvasPoint> {
    let port = source.port(id)?;
    if source.node(port.node)?.hidden {
        return None;
    }
    let mut point = view.port_anchor(source, id)?.point;
    if presentation.dragging_nodes.contains(&port.node) {
        point = point.offset(presentation.drag_delta);
    }
    point.is_finite().then_some(point)
}
