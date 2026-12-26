use crate::view::{NodeEmphasis, visual_node_ids};
use crate::{
    CanvasPoint, CanvasRect, CanvasSize, CanvasView, GraphSource, InteractionPresentation, NodeId,
    ViewInsets, ViewPoint, ViewRect, ViewSize, ViewportMetrics, ViewportTransform,
};

use super::reconnecting_edge;

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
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
            view.motion_content_bounds(presentation)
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

    /// Projects a positive world rectangle at the minimap scale without applying the 2 px
    /// minimum card size clamp.
    #[must_use]
    pub fn canvas_rect_to_minimap_unclamped(&self, rect: CanvasRect) -> Option<ViewRect> {
        if !rect.is_positive_finite() {
            return None;
        }
        let view = ViewRect::new(
            self.canvas_to_minimap(rect.origin),
            rect.size.to_view_size(self.scale)?,
        );
        view.is_positive_finite().then_some(view)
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

impl MiniMapScene {
    #[must_use]
    pub fn clamped_lens_rect(&self, panel: ViewRect) -> Option<ViewRect> {
        self.viewport_rect.intersect(panel)
    }

    /// Intersects the viewport lens with `panel` shrunk inward by `inset_px` on each side.
    #[must_use]
    pub fn clamped_lens_rect_inset(&self, panel: ViewRect, inset_px: f32) -> Option<ViewRect> {
        let inner = if inset_px == 0.0 {
            panel.is_positive_finite().then_some(panel)?
        } else {
            panel.shrink(inset_px)?
        };
        self.clamped_lens_rect(inner)
    }

    /// Resolves the screen-space display rectangle for a minimap card or container marker,
    /// enforcing canonical minimum legibility bounds (`2 × 2 px` for containers, `3 × 2.5 px`
    /// for foreground cards).
    #[must_use]
    pub fn minimap_node_display_rect(node: &MiniMapNodeRect) -> ViewRect {
        minimap_node_display_rect(node)
    }

    /// Resolves the top accent strip rectangle inside a painted minimap card rectangle.
    /// Returns `None` when the card is shorter than `4 px` or invalid.
    #[must_use]
    pub fn minimap_accent_bar_rect(
        rect: ViewRect,
        corner_radius: f32,
        has_border: bool,
    ) -> Option<ViewRect> {
        minimap_accent_bar_rect(rect, corner_radius, has_border)
    }

    /// Resolves the 1 px top-rim highlight strip inset from a minimap panel's rounded corners
    /// and border width.
    #[must_use]
    pub fn minimap_top_rim_rect(
        panel_rect: ViewRect,
        corner_radius: f32,
        border_width: f32,
    ) -> Option<ViewRect> {
        minimap_top_rim_rect(panel_rect, corner_radius, border_width)
    }
}

/// Resolves the screen-space display rectangle for a minimap card or container marker,
/// enforcing canonical minimum legibility bounds (`2 × 2 px` for containers, `3 × 2.5 px`
/// for foreground cards).
#[must_use]
pub fn minimap_node_display_rect(node: &MiniMapNodeRect) -> ViewRect {
    let min_w = if node.is_container { 2.0 } else { 3.0 };
    let min_h = if node.is_container { 2.0 } else { 2.5 };
    ViewRect::new(
        node.rect.origin,
        ViewSize::new(
            node.rect.size.width.max(min_w),
            node.rect.size.height.max(min_h),
        ),
    )
}

/// Resolves the top accent strip rectangle inside a painted minimap card rectangle.
/// Returns `None` when the card is shorter than `4 px` or invalid.
#[must_use]
pub fn minimap_accent_bar_rect(
    rect: ViewRect,
    corner_radius: f32,
    has_border: bool,
) -> Option<ViewRect> {
    if !rect.is_positive_finite() || rect.size.height < 4.0 {
        return None;
    }
    let radius = if corner_radius.is_finite() {
        corner_radius
            .max(0.0)
            .min(rect.size.width.min(rect.size.height) * 0.5)
    } else {
        0.0
    };
    let inset = radius.min(rect.size.width * 0.25);
    let top = if has_border { 1.0 } else { 0.0 };
    let width = rect.size.width - 2.0 * inset;
    let height = (rect.size.height * 0.25).clamp(1.5, 2.0);
    let strip = ViewRect::new(
        ViewPoint::new(rect.origin.x + inset, rect.origin.y + top),
        ViewSize::new(width, height),
    );
    strip.is_positive_finite().then_some(strip)
}

/// Resolves the 1 px top-rim highlight strip inset from a minimap panel's rounded corners and
/// border width.
#[must_use]
pub fn minimap_top_rim_rect(
    panel_rect: ViewRect,
    corner_radius: f32,
    border_width: f32,
) -> Option<ViewRect> {
    if !panel_rect.is_positive_finite() {
        return None;
    }
    let min_dim = panel_rect.size.width.min(panel_rect.size.height);
    let radius = if corner_radius.is_finite() {
        corner_radius.max(0.0).min(min_dim * 0.5)
    } else {
        0.0
    };
    let border = if border_width.is_finite() {
        border_width.max(0.0)
    } else {
        0.0
    };
    let inset = radius.min(panel_rect.size.width * 0.25).max(border);
    if panel_rect.size.width <= inset * 2.0 || panel_rect.size.height <= border * 2.0 + 1.0 {
        return None;
    }
    let rim = ViewRect::new(
        ViewPoint::new(panel_rect.origin.x + inset, panel_rect.origin.y + border),
        ViewSize::new(panel_rect.size.width - inset * 2.0, 1.0),
    );
    rim.is_positive_finite().then_some(rim)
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
    let mut out = MiniMapScene::default();
    build_minimap_scene_into(
        source,
        view,
        presentation,
        canvas_viewport_size,
        projection,
        options,
        &mut out,
    );
    out
}
pub fn build_minimap_scene_into<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    presentation: &InteractionPresentation,
    canvas_viewport_size: ViewSize,
    projection: MiniMapProjection,
    options: MiniMapOptions,
    scene: &mut MiniMapScene,
) {
    scene.containers.clear();
    scene.nodes.clear();
    scene.edges.clear();
    scene.viewport_rect = lens(
        view.viewport,
        canvas_viewport_size,
        projection,
        options.safe_insets,
    );
    visit_world(
        source,
        view,
        presentation,
        options,
        |id, rect, selected, container, emphasis| {
            project_card(
                &mut scene.containers,
                &mut scene.nodes,
                projection,
                (id, rect, selected, container, emphasis),
            );
        },
        |a, b| {
            scene.edges.push((
                projection.canvas_to_minimap(a),
                projection.canvas_to_minimap(b),
            ))
        },
    );
}

fn lens(
    viewport: ViewportTransform,
    size: ViewSize,
    projection: MiniMapProjection,
    insets: ViewInsets,
) -> ViewRect {
    let metrics = ViewportMetrics::new(viewport, size, insets);
    metrics
        .effective_safe_view_rect()
        .and_then(|r| metrics.view_rect_to_canvas(r))
        .map_or_else(ViewRect::default, |r| projection.canvas_rect_to_minimap(r))
}

fn project_card(
    containers: &mut Vec<MiniMapNodeRect>,
    nodes: &mut Vec<MiniMapNodeRect>,
    projection: MiniMapProjection,
    (node, rect, selected, is_container, emphasis): (NodeId, CanvasRect, bool, bool, NodeEmphasis),
) {
    let item = MiniMapNodeRect {
        node,
        rect: projection.canvas_rect_to_minimap(rect),
        selected,
        is_container,
        emphasis,
    };
    if is_container {
        containers.push(item)
    } else {
        nodes.push(item)
    }
}

fn visit_world<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    presentation: &InteractionPresentation,
    options: MiniMapOptions,
    mut card: impl FnMut(NodeId, CanvasRect, bool, bool, NodeEmphasis),
    mut edge_line: impl FnMut(CanvasPoint, CanvasPoint),
) {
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
        card(
            id,
            rect,
            view.selection.nodes.contains(&id),
            is_container,
            emphasis_reach
                .as_ref()
                .map_or(NodeEmphasis::Normal, |r| r.node_emphasis(id)),
        );
    }

    if options.show_edges {
        let hidden = reconnecting_edge(presentation);
        let mut remaining = options.max_edges.unwrap_or(usize::MAX);
        if view.derived_route().is_some() {
            for &id in view.draw_order() {
                if remaining == 0 {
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
                    edge_line(a, b);
                    remaining -= 1;
                }
            }
        }
        if remaining == 0 {
            return;
        }
        use std::ops::ControlFlow;
        let _ = source.try_for_each_edge(&mut |edge| {
            if view.suppresses(edge.kind)
                || remaining == 0
                || edge.hidden
                || Some(edge.id) == hidden
            {
                return ControlFlow::Continue(());
            }
            let Some((eff_src, eff_dst)) = view.scene_endpoints(&edge) else {
                return ControlFlow::Continue(());
            };
            if eff_src == eff_dst && edge.source != edge.target {
                return ControlFlow::Continue(());
            }
            let (Some(src_rect), Some(dst_rect)) = (
                view.effective_node_rect(eff_src, presentation),
                view.effective_node_rect(eff_dst, presentation),
            ) else {
                return ControlFlow::Continue(());
            };
            if let (Some(start), Some(end)) = (src_rect.center(), dst_rect.center()) {
                edge_line(start, end);
                remaining -= 1;
            }
            if remaining == 0 {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        });
    }
}

impl crate::CanvasEngine {
    /// Project a synchronized scene using the supplied frame projection (including
    /// frozen drag projections). A cache hit borrows the arrays and updates only the lens.
    pub fn build_minimap_scene_cached<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        presentation: &InteractionPresentation,
        canvas_viewport_size: ViewSize,
        projection: MiniMapProjection,
        options: MiniMapOptions,
    ) -> &MiniMapScene {
        use crate::engine::{MiniMapCache, MiniMapKey, MiniMapWorld};
        let mut cache = self.minimap_cache.take();
        let view = self.view();
        let revisions = view.revisions();
        let key = MiniMapKey {
            document: source.document_key(),
            geometry: revisions.geometry,
            selection: revisions.selection,
            chrome: revisions.chrome,
            show_edges: options.show_edges,
            max_edges: options.max_edges,
            safe_insets: options.safe_insets,
            reconnecting: reconnecting_edge(presentation),
            detached_branch: presentation.branch_reconnect.map(|p| p.0),
        };
        let viewport = view.viewport();
        let mut changed = cache.is_none();
        let c = cache.get_or_insert_with(|| {
            Box::new(MiniMapCache {
                key,
                motion: Default::default(),
                world: MiniMapWorld::default(),
                projection,
                scene: Default::default(),
            })
        });
        changed |= c.key != key;
        // Check both directions. The same ID may be present in several
        // override maps, so counting iterator entries cannot detect eviction.
        changed |= c
            .motion
            .keys()
            .any(|&id| !crate::view::has_visual_override(presentation, id));
        for id in visual_node_ids(presentation) {
            let rect = view.effective_node_rect(id, presentation);
            if c.motion.get(&id) != Some(&rect) {
                c.motion.insert(id, rect);
                changed = true;
            }
        }
        if changed {
            c.key = key;
            c.motion
                .retain(|&id, _| crate::view::has_visual_override(presentation, id));
            let world = &mut c.world;
            world.cards.clear();
            world.edges.clear();
            visit_world(
                source,
                view,
                presentation,
                options,
                |id, rect, selected, container, emphasis| {
                    world.cards.push((id, rect, selected, container, emphasis))
                },
                |a, b| world.edges.push((a, b)),
            );
            c.project(projection);
        }
        self.minimap_cache = cache;
        let cache = self.minimap_cache.as_mut().expect("initialized above");
        if cache.projection != projection {
            cache.project(projection);
        }
        cache.scene.viewport_rect = lens(
            viewport,
            canvas_viewport_size,
            projection,
            options.safe_insets,
        );
        &cache.scene
    }
}

impl crate::engine::MiniMapCache {
    fn project(&mut self, projection: MiniMapProjection) {
        self.projection = projection;
        let scene = &mut self.scene;
        scene.containers.clear();
        scene.nodes.clear();
        scene.edges.clear();
        for &card in &self.world.cards {
            project_card(&mut scene.containers, &mut scene.nodes, projection, card);
        }
        scene.edges.extend(self.world.edges.iter().map(|&(a, b)| {
            (
                projection.canvas_to_minimap(a),
                projection.canvas_to_minimap(b),
            )
        }));
    }
}
