use crate::geometry::include_canvas_rect;
use crate::view::{NodeEmphasis, visual_node_ids};
use crate::{
    CanvasPoint, CanvasRect, CanvasSize, CanvasView, GraphSource, InteractionPresentation, NodeId,
    ViewInsets, ViewPoint, ViewRect, ViewSize, ViewportMetrics, ViewportTransform,
};

use super::edge_paint::reconnecting_edge;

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
            let mut acc = view.extra_content_bounds();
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
    pub fn viewport_pan_for_center_in_rect(
        &self,
        target_canvas_center: CanvasPoint,
        viewport: ViewportTransform,
        rect: ViewRect,
    ) -> CanvasPoint {
        let Some(center) = rect.center() else {
            return viewport.pan;
        };
        Self::pan_to(target_canvas_center, viewport, center)
    }

    #[must_use]
    pub fn viewport_pan_for_center(
        &self,
        target_canvas_center: CanvasPoint,
        viewport: ViewportTransform,
        canvas_viewport_size: ViewSize,
    ) -> CanvasPoint {
        if !canvas_viewport_size.width.is_finite()
            || !canvas_viewport_size.height.is_finite()
            || canvas_viewport_size.width < 0.0
            || canvas_viewport_size.height < 0.0
        {
            return viewport.pan;
        }
        Self::pan_to(
            target_canvas_center,
            viewport,
            ViewPoint::new(
                canvas_viewport_size.width * 0.5,
                canvas_viewport_size.height * 0.5,
            ),
        )
    }

    fn pan_to(target: CanvasPoint, viewport: ViewportTransform, anchor: ViewPoint) -> CanvasPoint {
        if !viewport.is_valid() || !target.is_finite() {
            return viewport.pan;
        }
        let zoom = f64::from(viewport.zoom);
        let pan = CanvasPoint::new(
            (f64::from(anchor.x) / zoom - f64::from(target.x)) as f32,
            (f64::from(anchor.y) / zoom - f64::from(target.y)) as f32,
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

#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct MiniMapOptions {
    pub show_edges: bool,
    /// Optional cap on rendered minimap edge lines to keep huge 5k+ graphs responsive.
    pub max_edges: Option<usize>,
    /// Insets for the viewport lens. Use the camera's insets to align the lens with minimap navigation.
    pub safe_insets: ViewInsets,
}

impl Default for MiniMapOptions {
    fn default() -> Self {
        Self {
            show_edges: true,
            max_edges: Some(2000),
            safe_insets: ViewInsets::ZERO,
        }
    }
}

impl MiniMapOptions {
    #[must_use]
    pub const fn with_safe_insets(mut self, safe_insets: ViewInsets) -> Self {
        self.safe_insets = safe_insets;
        self
    }

    #[must_use]
    pub const fn with_edges(show_edges: bool) -> Self {
        Self {
            show_edges,
            max_edges: Some(2000),
            safe_insets: ViewInsets::ZERO,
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
    let metrics = ViewportMetrics::new(view.viewport, canvas_viewport_size, options.safe_insets);
    let mut scene = MiniMapScene {
        viewport_rect: metrics
            .effective_safe_view_rect()
            .and_then(|rect| metrics.view_rect_to_canvas(rect))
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
            if eff_src == eff_dst && edge.source != edge.target {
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
