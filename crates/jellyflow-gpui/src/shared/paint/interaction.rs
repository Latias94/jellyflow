use super::{Wire, canvas_to_window, opacity, positive, view_rect_to_window, view_to_window};
use crate::backend::{
    App, BorderStyle, Bounds, Corners, Edges, Hsla, PaintQuad, PathBuilder, Pixels, Point, Window,
    fill, point, px, size,
};
use crate::{CanvasAppearance, EdgeHalo, EdgeStyle};
use jellyflow::{
    AlignmentAxis, AlignmentGuide, CanvasPoint, EdgeMarkerKind, FramePlan, HitTarget,
    MAX_STROKE_WIDTH_PX, NodeLayer, SpacingGuide, ViewPoint, ViewRect, ViewportTransform,
};

use super::drop_preview::{CanvasBoxPaint, paint_canvas_box, paint_drop_preview};

fn paint_dim(card: Bounds<Pixels>, background: Hsla, dim: f32, window: &mut Window) {
    window.paint_quad(
        fill(
            card,
            Hsla {
                a: 0.16 * dim,
                ..background
            },
        )
        .corner_radii(px(6.)),
    );
}

// A container's wash must stay below its wires and foreground members.
pub(in crate::shared) fn paint_backdrop_dim(
    bounds: Bounds<Pixels>,
    frame: &FramePlan,
    appearance: &CanvasAppearance,
    window: &mut Window,
) {
    for node in &frame.backdrop_nodes {
        let dim = opacity(node.emphasis_dim);
        if dim > 0. {
            let card = view_rect_to_window(bounds.origin, node.screen_rect());
            if card.intersects(&bounds) {
                paint_dim(card, appearance.theme.background, dim, window);
            }
        }
    }
}

/// Paints interactive overlays on top of cards: handles, connection wire, guides, marquee, lasso,
/// knife cut stroke and semantic drop preview.
///
/// Returns `true` when an active visible connection preview wire requested flow animation.
pub(in crate::shared) struct OverlayPaintContext<'a> {
    pub bounds: Bounds<Pixels>,
    pub frame: &'a FramePlan,
    pub appearance: &'a CanvasAppearance,
    pub preview_style: Option<EdgeStyle>,
    pub edge_anim_phase: f32,
    pub reduce_motion: bool,
    pub show_drop_preview: bool,
    pub attach_label: Option<ViewRect>,
}

pub(in crate::shared) fn paint_overlays(
    context: OverlayPaintContext<'_>,
    window: &mut Window,
) -> bool {
    let OverlayPaintContext {
        bounds,
        frame,
        appearance,
        preview_style,
        edge_anim_phase,
        reduce_motion,
        show_drop_preview,
        attach_label,
    } = context;
    let viewport = frame.viewport;
    let presentation = &frame.presentation;
    if !viewport.is_valid() {
        return false;
    }
    let origin = bounds.origin;
    let theme = &appearance.theme;
    let chrome = &appearance.chrome;
    let mut preview_animated = false;
    let handles_owner = frame
        .connect_handles
        .first()
        .or(frame.active_connect_handle.as_ref())
        .map(|h| h.node);
    let mut handle_progress = 1.;
    for node in frame.backdrop_nodes.iter().chain(&frame.foreground_nodes) {
        if handles_owner == Some(node.id) {
            handle_progress = opacity(node.hover_handle_progress);
        }
        let focus = frame.keyboard_focus_visible && node.selected;
        if !focus
            && node.hover_progress <= 0.
            && node.drag_elevation <= 0.
            && node.emphasis_dim <= 0.
        {
            continue;
        }
        let card = view_rect_to_window(origin, node.screen_rect());
        if !card.intersects(&bounds) {
            continue;
        }
        let dim = opacity(node.emphasis_dim);
        if node.layer == NodeLayer::Foreground && dim > 0. {
            paint_dim(card, theme.background, dim, window);
        }
        let ring = |pad: f32, width: f32, color| {
            fill(card.dilate(px(pad)), Hsla::transparent_black())
                .corner_radii(px(6. + pad))
                .border_widths(px(width))
                .border_color(color)
        };
        if focus {
            window.paint_quad(ring(5., 5., theme.background));
            window.paint_quad(ring(4., 2., theme.edge_selected));
        } else {
            let lift = opacity(node.drag_elevation);
            let alpha = (0.34 * opacity(node.hover_progress) + 0.52 * lift) * (1. - dim);
            if alpha > 0. {
                window.paint_quad(ring(
                    1. + 2. * lift,
                    1. + lift,
                    Hsla {
                        a: theme.edge_hover.a * alpha,
                        ..theme.edge_hover
                    },
                ));
            }
        }
    }

    // 1. Alignment and equal-spacing guides.
    for guide in &presentation.alignment_guides {
        paint_guide(bounds, viewport, *guide, theme.guide, window);
    }
    for &guide in &presentation.spacing_guides {
        paint_spacing_guide(origin, viewport, guide, theme.guide, window);
    }

    // 2. Semantic drop preview.
    if show_drop_preview && let Some(preview) = presentation.drop_preview {
        paint_drop_preview(
            origin,
            viewport,
            preview,
            attach_label,
            appearance,
            frame.drop_preview_opacity,
            window,
        );
    }

    // 3. Active connection wire preview (honoring custom colors, gradients, dashes, and animation).
    if let Some(conn) = &presentation.connection_preview
        && let Some(path) = &conn.path
    {
        let custom_style = preview_style.unwrap_or_default();
        let valid = conn
            .target
            .as_ref()
            .map(|(_, decision)| decision.is_allowed());
        let color = match valid {
            Some(false) => theme.connection_invalid,
            Some(true) => custom_style.color.unwrap_or(theme.connection_valid),
            None => custom_style.color.unwrap_or(theme.edge_selected),
        };
        let target_color = if valid == Some(false) {
            None
        } else {
            custom_style.gradient_end_color
        };
        let stroke_width = positive(custom_style.width)
            .unwrap_or(2.6)
            .min(MAX_STROKE_WIDTH_PX);
        let default_dash = if valid == Some(true) {
            None
        } else {
            Some((6.0, 4.0))
        };
        let wire = Wire {
            style: custom_style,
            bg_fill: theme.background,
            color,
            target: target_color,
            width: stroke_width,
            end_width: positive(custom_style.end_width).map(|width| width.min(MAX_STROKE_WIDTH_PX)),
            halo: Some(
                EdgeHalo::new(Hsla {
                    a: opacity(color.a) * 0.24,
                    ..color
                })
                .with_width(5.0),
            ),
            dash: default_dash,
            phase: 0.,
            source_marker: EdgeMarkerKind::None,
            target_marker: EdgeMarkerKind::None,
            target_marker_backoff: 0.0,
            hide_markers: false,
            simplified: false,
        };
        let (wire, animated) = wire.resolve(valid != Some(false), reduce_motion, edge_anim_phase);
        preview_animated = wire.paint(
            bounds,
            viewport,
            path,
            (&[], &[]),
            &mut Default::default(),
            window,
        ) && animated;
    }

    // 3b. Active knife-cut polyline stroke (Blender Ctrl+RightDrag / ToolMode::Cut).
    if presentation.cut_polyline.len() >= 2 {
        let pts: Vec<Point<Pixels>> = presentation
            .cut_polyline
            .iter()
            .filter_map(|&p| canvas_to_window(origin, viewport, p))
            .collect();
        if pts.len() >= 2 {
            let mut glow_builder = PathBuilder::stroke(px(7.0));
            glow_builder.move_to(pts[0]);
            for &p in &pts[1..] {
                glow_builder.line_to(p);
            }
            if let Ok(path) = glow_builder.build() {
                window.paint_path(
                    path,
                    Hsla {
                        a: theme.cut_line.a * 0.24,
                        ..theme.cut_line
                    },
                );
            }
            let mut stroke_builder = PathBuilder::stroke(px(2.2)).dash_array(&[px(7.0), px(5.0)]);
            stroke_builder.move_to(pts[0]);
            for &p in &pts[1..] {
                stroke_builder.line_to(p);
            }
            if let Ok(path) = stroke_builder.build() {
                window.paint_path(path, theme.cut_line);
            }
            if let Some(&tip) = pts.last() {
                let r = 4.0_f32;
                window.paint_quad(
                    fill(
                        Bounds::new(
                            point(tip.x - px(r), tip.y - px(r)),
                            size(px(r * 2.0), px(r * 2.0)),
                        ),
                        theme.cut_line,
                    )
                    .corner_radii(px(r)),
                );
            }
        }
    }

    // 4. Marquee rectangle.
    if let Some(rect) = presentation.marquee_rect {
        paint_canvas_box(
            origin,
            viewport,
            rect,
            CanvasBoxPaint {
                bg: theme.marquee_fill,
                border: theme.marquee_stroke,
                border_width: chrome.marquee_border_width,
                radius: chrome.marquee_corner_radius,
                border_style: BorderStyle::Solid,
            },
            window,
        );
    }

    // 5. Freehand Lasso polygon.
    if presentation.lasso_polygon.len() >= 2 {
        let pts: Vec<Point<Pixels>> = presentation
            .lasso_polygon
            .iter()
            .filter_map(|&p| canvas_to_window(origin, viewport, p))
            .collect();
        if pts.len() >= 3 {
            let mut fill_builder = PathBuilder::fill();
            fill_builder.move_to(pts[0]);
            for &p in &pts[1..] {
                fill_builder.line_to(p);
            }
            fill_builder.close();
            if let Ok(path) = fill_builder.build() {
                window.paint_path(path, theme.lasso_fill);
            }
        }
        let mut stroke_builder = PathBuilder::stroke(px(1.75));
        stroke_builder.move_to(pts[0]);
        for &p in &pts[1..] {
            stroke_builder.line_to(p);
        }
        if pts.len() >= 3 {
            stroke_builder.line_to(pts[0]);
        }
        if let Ok(path) = stroke_builder.build() {
            window.paint_path(path, theme.lasso_stroke);
        }
    }

    if let Some(rect) = frame.group_resize_bounds {
        let alpha = if presentation.group_resize.is_some() {
            0.9
        } else {
            0.55
        };
        window.paint_quad(PaintQuad {
            bounds: view_rect_to_window(origin, rect),
            corner_radii: Corners::all(px(0.0)),
            background: Hsla::transparent_black().into(),
            border_widths: Edges::all(px(1.0)),
            border_color: Hsla {
                a: theme.edge_selected.a * alpha,
                ..theme.edge_selected
            },
            border_style: BorderStyle::Dashed,
        });
    }

    // Keep hover feedback visual only. The hit plan retains the resting hit radius.
    let mut handle = |target: HitTarget,
                      pos: ViewPoint,
                      base: f32,
                      corner: Option<f32>,
                      width: f32,
                      bg: Hsla,
                      border: Hsla| {
        let center = view_to_window(origin, pos);
        let hovered = presentation.hovered_target == target
            || presentation
                .group_resize
                .as_ref()
                .is_some_and(|resize| target == HitTarget::GroupResize(resize.handle));
        let r = base
            * if hovered {
                chrome.handle_hover_scale
            } else {
                1.0
            };
        if !r.is_finite() || r <= 0.0 {
            return;
        }
        let handle_bounds = |radius| {
            Bounds::new(
                point(center.x - px(radius), center.y - px(radius)),
                size(px(2.0 * radius), px(2.0 * radius)),
            )
        };
        if let HitTarget::Connect(id, _) = target
            && Some(id) == handles_owner
            && handle_progress > 0.
        {
            let halo = r + 3. * handle_progress;
            window.paint_quad(
                fill(
                    handle_bounds(halo),
                    Hsla {
                        a: 0.16 * handle_progress,
                        ..theme.handle_stroke
                    },
                )
                .corner_radii(px(halo)),
            );
        }
        let bend = matches!(target, HitTarget::Bend(_));
        if bend {
            let halo = r + 2.0;
            window.paint_quad(fill(handle_bounds(halo), theme.handle_fill).corner_radii(px(halo)));
        }
        let (bg, border) = if hovered && !bend {
            (theme.handle_stroke, theme.handle_fill)
        } else {
            (bg, border)
        };
        window.paint_quad(PaintQuad {
            bounds: handle_bounds(r),
            corner_radii: Corners::all(px(corner.unwrap_or(r).clamp(0.0, r))),
            background: bg.into(),
            border_widths: Edges::all(px(width.max(0.0))),
            border_color: border,
            border_style: BorderStyle::Solid,
        });
        if chrome.connect_handle_show_plus && matches!(target, HitTarget::Connect(..)) {
            let arm = px((r - width).max(0.0) * 0.72);
            let half = px((r * 0.12).clamp(0.5, 1.0));
            for (x, y) in [(arm, half), (half, arm)] {
                window.paint_quad(fill(
                    Bounds::new(point(center.x - x, center.y - y), size(x * 2.0, y * 2.0)),
                    border,
                ));
            }
        }
    };
    let resize_handles = frame
        .resize_handles
        .iter()
        .map(|h| (HitTarget::Resize(h.node, h.handle), h))
        .chain(
            frame
                .group_resize_handles
                .iter()
                .map(|h| (HitTarget::GroupResize(h.handle), h)),
        );
    for (target, h) in resize_handles {
        handle(
            target,
            h.screen_pos,
            chrome.resize_handle_radius,
            Some(chrome.resize_handle_corner_radius),
            chrome.resize_handle_border_width,
            theme.handle_fill,
            theme.handle_stroke,
        );
    }
    for h in &frame.bend_handles {
        handle(
            HitTarget::Bend(h.edge),
            h.screen_pos,
            chrome.bend_handle_radius,
            None,
            1.5_f32.min(chrome.bend_handle_radius),
            if h.has_custom_center {
                theme.edge_selected
            } else {
                theme.handle_fill
            },
            theme.handle_stroke,
        );
    }
    for h in &frame.reconnect_knobs {
        handle(
            HitTarget::Reconnect(h.edge, h.endpoint),
            h.screen_pos,
            chrome.reconnect_knob_radius,
            None,
            1.75,
            theme.handle_fill,
            theme.edge_selected,
        );
    }
    for &(child, pos) in &frame.branch_reconnect_knobs {
        handle(
            HitTarget::StructuralBranch(child),
            pos,
            chrome.reconnect_knob_radius,
            None,
            1.75,
            theme.handle_fill,
            theme.edge_selected,
        );
    }
    for h in frame
        .connect_handles
        .iter()
        .chain(frame.active_connect_handle.as_ref())
    {
        handle(
            HitTarget::Connect(h.node, h.side),
            h.screen_pos,
            h.radius_px,
            None,
            chrome.connect_handle_border_width,
            theme.handle_fill,
            theme.handle_stroke,
        );
    }

    preview_animated
}

fn paint_spacing_guide(
    origin: Point<Pixels>,
    viewport: ViewportTransform,
    guide: SpacingGuide,
    color: Hsla,
    window: &mut Window,
) {
    let horizontal = match guide.axis {
        AlignmentAxis::Horizontal => true,
        AlignmentAxis::Vertical => false,
        _ => return,
    };
    let line_width = px(1.0);
    let tick_half_length = px(3.0);
    let mut paint_span = |start, cross, length, width| {
        let bounds = if horizontal {
            Bounds::new(point(start, cross), size(length, width))
        } else {
            Bounds::new(point(cross, start), size(width, length))
        };
        window.paint_quad(fill(bounds, color));
    };
    for (start, end) in [guide.span_a, guide.span_b] {
        let (Some(start), Some(end)) = (
            canvas_to_window(origin, viewport, start),
            canvas_to_window(origin, viewport, end),
        ) else {
            continue;
        };
        let (a, b, cross) = if horizontal {
            (start.x, end.x, start.y)
        } else {
            (start.y, end.y, start.x)
        };
        let length = a.max(b) - a.min(b);
        if length > px(0.0) && length.as_f32().is_finite() {
            paint_span(a.min(b), cross - line_width * 0.5, length, line_width);
            for end in [a, b] {
                paint_span(
                    end - line_width * 0.5,
                    cross - tick_half_length,
                    line_width,
                    tick_half_length * 2.0,
                );
            }
        }
    }
}

fn paint_guide(
    bounds: Bounds<Pixels>,
    viewport: ViewportTransform,
    guide: AlignmentGuide,
    color: Hsla,
    window: &mut Window,
) {
    match guide.axis {
        AlignmentAxis::Vertical => {
            if let Some(pt) = canvas_to_window(
                bounds.origin,
                viewport,
                CanvasPoint::new(guide.coordinate, 0.0),
            ) {
                window.paint_quad(fill(
                    Bounds::new(
                        point(pt.x, bounds.origin.y),
                        size(px(1.0), bounds.size.height),
                    ),
                    color,
                ));
            }
        }
        AlignmentAxis::Horizontal => {
            if let Some(pt) = canvas_to_window(
                bounds.origin,
                viewport,
                CanvasPoint::new(0.0, guide.coordinate),
            ) {
                window.paint_quad(fill(
                    Bounds::new(
                        point(bounds.origin.x, pt.y),
                        size(bounds.size.width, px(1.0)),
                    ),
                    color,
                ));
            }
        }
        _ => {}
    }
}

pub(in crate::shared) fn shell_rect(item: &jellyflow::ExitingNodeItem) -> ViewRect {
    let size = jellyflow::ViewSize::new(
        item.screen_size.width * item.scale,
        item.screen_size.height * item.scale,
    );
    ViewRect::new(
        ViewPoint::new(
            item.screen_top_left.x + (item.screen_size.width - size.width) * 0.5,
            item.screen_top_left.y + (item.screen_size.height - size.height) * 0.5,
        ),
        size,
    )
}

// Paint snapshots directly. Their graph rows and native element identities can be gone.
pub(in crate::shared) fn paint_exiting_nodes(
    bounds: Bounds<Pixels>,
    frame: &FramePlan,
    theme: &crate::CanvasTheme,
    window: &mut Window,
) {
    for item in &frame.exiting_nodes {
        let rect = shell_rect(item);
        if !rect.is_positive_finite() || item.opacity <= 0. {
            continue;
        }
        let a = opacity(item.opacity);
        let tint = if item.is_container {
            theme.edge_proxied
        } else {
            theme.edge_structural
        };
        let bg = Hsla {
            a: a * if item.is_container { 0.06 } else { 0.17 },
            ..tint
        };
        window.paint_quad(
            fill(view_rect_to_window(bounds.origin, rect), bg)
                .corner_radii(px(7. * item.scale))
                .border_widths(px(1.5))
                .border_color(Hsla {
                    a: a * tint.a,
                    ..tint
                }),
        );
    }
}

// Find the closest gap along the edge. Sorting blocked spans keeps crowded
// edges from requiring a full obstacle scan for each candidate position.
fn indicator_gap(
    safe: ViewRect,
    pill: ViewRect,
    vertical: bool,
    obstacles: &[ViewRect],
) -> Option<ViewRect> {
    let span = |r: ViewRect| {
        if vertical {
            (r.top(), r.bottom())
        } else {
            (r.left(), r.right())
        }
    };
    let (start, end) = span(safe);
    let (desired, _) = span(pill);
    let extent = if vertical {
        pill.size.height
    } else {
        pill.size.width
    };
    let mut strip = pill;
    if vertical {
        strip.origin.y = start;
        strip.size.height = safe.size.height;
    } else {
        strip.origin.x = start;
        strip.size.width = safe.size.width;
    }
    let mut blocked: Vec<_> = obstacles
        .iter()
        .copied()
        .filter(|r| strip.intersects(*r))
        .map(span)
        .map(|(lo, hi)| (lo - 2., hi + 2.))
        .collect();
    blocked.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let mut cursor = start;
    let mut best = None;
    let mut distance = f32::INFINITY;
    for (lo, hi) in blocked.into_iter().chain([(end, end)]) {
        if cursor <= lo - extent {
            let pos = desired.clamp(cursor, lo - extent);
            if (pos - desired).abs() < distance {
                distance = (pos - desired).abs();
                best = Some(pos);
            }
        }
        cursor = cursor.max(hi);
    }
    let mut result = pill;
    if vertical {
        result.origin.y = best?;
    } else {
        result.origin.x = best?;
    }
    Some(result)
}

pub(in crate::shared) fn paint_indicators(
    origin: Point<Pixels>,
    frame: &FramePlan,
    safe: ViewRect,
    appearance: &CanvasAppearance,
    hits: &mut jellyflow::FrameHits,
    window: &mut Window,
    cx: &mut App,
) {
    let theme = &appearance.theme;
    let scale = appearance.resolved_ui_scale(window);
    let band = frame
        .offscreen_indicators
        .iter()
        .map(|item| item.screen_rect.size.width * scale.max(1.))
        .fold(0., f32::max);
    let visible_edge_cards = frame
        .foreground_nodes
        .iter()
        .map(|node| node.screen_rect())
        .filter(|rect| {
            safe.intersects(*rect)
                && (rect.left() <= safe.left() + band
                    || rect.right() >= safe.right() - band
                    || rect.top() <= safe.top() + band
                    || rect.bottom() >= safe.bottom() - band)
        });
    let mut obstacles: Vec<_> = visible_edge_cards.collect();
    let cards = obstacles.len();
    if let Some(projection) = frame.minimap_projection {
        obstacles.push(projection.panel_rect);
    }
    for item in &frame.offscreen_indicators {
        let hovered =
            frame.presentation.hovered_target == HitTarget::OffscreenIndicator(item.representative);
        let (bg, fg) = if item.includes_selected || hovered {
            (theme.edge_selected, theme.background)
        } else {
            (theme.edge_label_bg, theme.edge_label_text)
        };
        let Some(center) = item.screen_rect.center() else {
            continue;
        };
        let scale = scale
            .min(safe.size.width / item.screen_rect.size.width)
            .min(safe.size.height / item.screen_rect.size.height);
        if !scale.is_finite() || scale <= 0. {
            continue;
        }
        let width = item.screen_rect.size.width * scale;
        let height = item.screen_rect.size.height * scale;
        let rect = safe.clamp_child(
            ViewRect::new(
                ViewPoint::new(center.x - width * 0.5, center.y - height * 0.5),
                jellyflow::ViewSize::new(width, height),
            ),
            0.,
        );
        let rect = if obstacles.iter().any(|r| rect.intersects(*r)) {
            let vertical = (rect.left() - safe.left()).min(safe.right() - rect.right())
                < (rect.top() - safe.top()).min(safe.bottom() - rect.bottom());
            // Try the projected edge first. If cards occupy the entire perimeter,
            // keep the minimap and previously placed pills accessible first.
            let place = |obstacles: &[ViewRect]| {
                indicator_gap(safe, rect, vertical, obstacles).or_else(|| {
                    [
                        (ViewPoint::new(safe.left(), rect.top()), true),
                        (ViewPoint::new(safe.right() - width, rect.top()), true),
                        (ViewPoint::new(rect.left(), safe.top()), false),
                        (ViewPoint::new(rect.left(), safe.bottom() - height), false),
                    ]
                    .into_iter()
                    .filter_map(|(origin, axis)| {
                        indicator_gap(safe, ViewRect::new(origin, rect.size), axis, obstacles)
                    })
                    .min_by(|a, b| {
                        a.origin
                            .distance_to(rect.origin)
                            .total_cmp(&b.origin.distance_to(rect.origin))
                    })
                })
            };
            place(&obstacles)
                .or_else(|| place(&obstacles[cards..]))
                .unwrap_or(rect)
        } else {
            rect
        };
        obstacles.push(rect);
        hits.push_offscreen_indicator(item.representative, rect);
        let count = super::debug::shape(item.count.to_string(), 12. * scale, fg, window);
        let pill = view_rect_to_window(origin, rect);
        window.paint_quad(
            fill(pill, bg)
                .corner_radii(px(height * 0.5))
                .border_color(if item.includes_selected || hovered {
                    theme.edge_selected
                } else {
                    theme.edge_label_border
                })
                .border_widths(px(if hovered { 2. } else { 1. } * scale)),
        );
        let d = item.direction;
        let arrow_right = d.x > 0.;
        let center = pill.origin
            + point(
                px(if arrow_right {
                    width - 11. * scale
                } else {
                    11. * scale
                }),
                px(height * 0.5),
            );
        let at = |along: f32, side: f32| {
            let (along, side) = (along * scale, side * scale);
            center + point(px(d.x * along - d.y * side), px(d.y * along + d.x * side))
        };
        let mut arrow = super::stroke::stroke_builder(2. * scale, crate::StrokeCap::Round);
        arrow.move_to(at(-2.5, -4.));
        arrow.line_to(at(2.5, 0.));
        arrow.line_to(at(-2.5, 4.));
        if let Ok(path) = arrow.build() {
            window.paint_path(path, fg);
        }
        let pos = pill.origin
            + point(
                px((width - count.width.as_f32()) * 0.5
                    + if arrow_right { -7. } else { 7. } * scale),
                px(height * 0.5 - 8. * scale),
            );
        let _ = count.paint(
            pos,
            px(16. * scale),
            crate::backend::TextAlign::Left,
            None,
            window,
            cx,
        );
    }
}
