use std::borrow::Cow;

use crate::view::NodeEmphasis;
use crate::{
    CachedEdgeRoute, CanvasView, EdgeEndpoint, EdgeFacts, EdgePathAnchor, GraphPolicy, GraphSource,
    InteractionPresentation, NodeId, ResizeHandle, ViewPoint, ViewRect, ViewSize,
    ViewportTransform,
};

use super::{
    BendHandleItem, EdgeLabelItem, ReconnectKnobItem, RenderLayoutOptions, RenderLayoutPlan,
    ResizeHandleItem, viewport_rect,
};

const EDGE_LABEL_OVERSCAN_PX: f32 = 160.0;

pub(super) fn edge_label_view_rect(size: ViewSize) -> ViewRect {
    let pad = EDGE_LABEL_OVERSCAN_PX;
    ViewRect::new(
        ViewPoint::new(-pad, -pad),
        ViewSize::new(size.width + 2.0 * pad, size.height + 2.0 * pad),
    )
}

impl CanvasView {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn fill_edge_chrome<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        presentation: &InteractionPresentation,
        policy: &GraphPolicy,
        options: RenderLayoutOptions,
        plan: &mut RenderLayoutPlan,
        assign_emphasis: bool,
        live: Option<&crate::view::LiveEdgeRoutes>,
        offscreen_labels: &[crate::EdgeId],
    ) {
        let emphasis_reach = assign_emphasis
            .then(|| self.cached_emphasis(source))
            .flatten();
        let viewport = self.viewport;
        let hide_labels = options.edge_lod_policy.hides_labels(viewport.zoom);
        let view_rect = viewport_rect(options.viewport_size);
        let label_view_rect = edge_label_view_rect(options.viewport_size);
        let show_chrome = viewport.is_valid()
            && view_rect.is_positive_finite()
            && !presentation.has_active_gesture();
        // The moving wire masks its resting route. Keep only the captured knob visible.
        if let Some(crate::HitTarget::Reconnect(edge, endpoint)) = presentation.pressed_handle
            && !plan.overview_mode
            && options.show_reconnect_knobs
            && let Some(facts) = source.edge(edge)
            && let Some(route) = self.edge_route(edge).filter(|route| !route.proxied)
        {
            push_reconnect_knobs(
                &mut plan.reconnect_knobs,
                self.explicit_branch(&facts).is_some(),
                policy,
                &facts,
                route,
                viewport,
                options,
            );
            plan.reconnect_knobs
                .retain(|item| item.endpoint == endpoint);
        }
        for &edge in plan.visible_edges.iter().chain(offscreen_labels) {
            let Some(facts) = source.edge(edge) else {
                continue;
            };
            let selected = self.selection.edges.contains(&edge);
            let hovered = presentation.hovered_edge == Some(edge);
            let show_labels = !hide_labels
                || selected
                || hovered
                || super::edge_paint::keeps_edge_detail(presentation, edge);
            let has_labels = options.include_unlabeled_edge_labels
                || facts.label.as_deref().is_some_and(|text| !text.is_empty())
                || !facts.extra_labels.is_empty();
            if !(selected || (show_labels && has_labels) || (show_chrome && hovered)) {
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
            let span = route
                .endpoints
                .source
                .point
                .distance_to(route.endpoints.target.point)
                * viewport.zoom;
            let has_bend_handle = !plan.overview_mode
                && span >= 36.0
                && options.show_bend_handles
                && facts.waypoints.is_empty()
                && policy.edge_bendable(&facts)
                && selected
                && !route.proxied
                && !route.derived
                && effective_route.supports_bend_handle();
            if let Some(screen_pos) = viewport.screen_point_for_canvas(route.geometry_midpoint)
                && view_rect.contains_point(screen_pos)
            {
                if show_chrome && hovered && !route.proxied {
                    plan.hovered_edge_midpoint = Some((edge, screen_pos));
                }
                if has_bend_handle {
                    plan.bend_handles.push(BendHandleItem {
                        hover_progress: 0.,
                        edge,
                        screen_pos,
                        has_custom_center: effective_route.center().is_some(),
                    });
                }
            }
            for (label_index, anchor) in route
                .label_anchors
                .iter()
                .enumerate()
                .take_while(|_| show_labels)
            {
                if !options.include_unlabeled_edge_labels
                    && facts
                        .label_at(label_index)
                        .is_none_or(|(text, _)| text.is_empty())
                {
                    continue;
                }
                let canvas_pos = presentation
                    .dragging_edge_label
                    .filter(|drag| drag.edge == edge && drag.label_index == label_index)
                    .map_or(anchor.point, |drag| drag.canvas_pos);
                let Some(screen_pos) = viewport.screen_point_for_canvas(canvas_pos).filter(|p| {
                    view_rect.is_positive_finite() && label_view_rect.contains_point(*p)
                }) else {
                    continue;
                };
                plan.edge_labels.push(EdgeLabelItem {
                    label_index,
                    canvas_pos,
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
            if !plan.overview_mode && options.show_reconnect_knobs && selected && !route.proxied {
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
}

pub(super) fn shows_resize_handles(rect: ViewRect, options: RenderLayoutOptions) -> bool {
    let extent = options.min_resize_handle_extent_px;
    options.show_resize_handles
        && rect.is_positive_finite()
        && extent.is_finite()
        && rect.size.width >= extent.max(0.0)
        && rect.size.height >= extent.max(0.0)
}

pub(super) fn push_resize_handles(
    out: &mut Vec<ResizeHandleItem>,
    bands: &mut Vec<(crate::CanvasPart, ViewRect)>,
    node: NodeId,
    rect: ViewRect,
    container: bool,
    group: bool,
    options: RenderLayoutOptions,
) {
    use crate::{CanvasPart, ResizeHandleStyle};

    let style = options.resize_handle_style;
    if style != ResizeHandleStyle::EightHandles {
        let inward = if container { 3.0 } else { 4.0 };
        let outward = 8.0 - inward;
        let margin = if style == ResizeHandleStyle::EdgeHitOnly {
            0.0
        } else {
            7.0
        };
        let w = rect.size.width - 2.0 * margin;
        let h = rect.size.height - 2.0 * margin;
        for (handle, x, y, width, height) in [
            (
                ResizeHandle::Top,
                rect.left() + margin,
                rect.top() - outward,
                w,
                8.0,
            ),
            (
                ResizeHandle::Bottom,
                rect.left() + margin,
                rect.bottom() - inward,
                w,
                8.0,
            ),
            (
                ResizeHandle::Left,
                rect.left() - outward,
                rect.top() + margin,
                8.0,
                h,
            ),
            (
                ResizeHandle::Right,
                rect.right() - inward,
                rect.top() + margin,
                8.0,
                h,
            ),
        ] {
            let band = ViewRect::new(ViewPoint::new(x, y), ViewSize::new(width, height));
            if let Some(bounds) = band.intersect(viewport_rect(options.viewport_size)) {
                let part = if group {
                    CanvasPart::GroupResizeHandle(handle)
                } else {
                    CanvasPart::NodeResizeHandle { node, handle }
                };
                bands.push((part, bounds));
            }
        }
    }
    if style == ResizeHandleStyle::EdgeHitOnly {
        return;
    }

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
        .into_iter()
        .enumerate()
        .filter(|(i, _)| style == ResizeHandleStyle::EightHandles || i % 2 == 0)
        .filter(|(_, (_, x, y))| {
            viewport_rect(options.viewport_size).contains_point(ViewPoint::new(*x, *y))
        })
        .map(|(_, (handle, hx, hy))| ResizeHandleItem {
            hover_progress: 0.,
            node,
            handle,
            screen_pos: ViewPoint::new(hx, hy),
        }),
    );
}

pub(super) fn fill_group_resize_chrome<S: GraphSource + ?Sized>(
    view: &CanvasView,
    source: &S,
    presentation: &InteractionPresentation,
    policy: &GraphPolicy,
    options: RenderLayoutOptions,
    plan: &mut RenderLayoutPlan,
) {
    if !options.show_resize_handles
        || plan.overview_mode
        || policy.is_read_only()
        || view.selection_has_locked_coordinates()
    {
        return;
    }
    let group = if let Some(resize) = &presentation.group_resize {
        view.selection()
            .nodes
            .iter()
            .copied()
            .find(|&id| {
                !view.is_container_collapsed(id)
                    && source
                        .node(id)
                        .is_some_and(|facts| view.can_resize_node(policy, &facts))
            })
            .map(|node| (resize.bounds, node))
    } else if !presentation.has_active_gesture()
        || matches!(
            presentation.pressed_handle,
            Some(crate::HitTarget::GroupResize(_))
        )
    {
        crate::interaction::group_resize_bounds_and_anchor(
            source,
            view,
            presentation,
            viewport_rect(options.viewport_size),
            policy,
        )
    } else {
        None
    };
    if let Some((bounds, node)) = group
        && let Some(rect) = bounds.to_view_rect(view.viewport())
    {
        plan.group_resize_bounds = Some(rect);
        if shows_resize_handles(rect, options) {
            push_resize_handles(
                &mut plan.group_resize_handles,
                &mut plan.resize_bands,
                node,
                rect,
                false,
                true,
                options,
            );
        }
    }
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
    if start.distance_to(end) < 28.0 {
        return;
    }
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
            let screen_pos = ViewPoint::new(
                screen.x + sample.tangent.x * inset,
                screen.y + sample.tangent.y * inset,
            );
            if viewport_rect(options.viewport_size).contains_point(screen_pos) {
                out.push(ReconnectKnobItem {
                    hover_progress: 0.,
                    edge: edge.id,
                    endpoint,
                    screen_pos,
                });
            }
        }
    }
}
