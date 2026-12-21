use super::{Wire, canvas_to_window, opacity, positive, view_to_window};
use crate::backend::{
    BorderStyle, Bounds, Corners, Edges, Hsla, PaintQuad, PathBuilder, Pixels, Point, Window, fill,
    point, px, size,
};
use crate::{CanvasAppearance, EdgeHalo, EdgeStyle};
use jellyflow::{
    AlignmentAxis, AlignmentGuide, CanvasPoint, EdgeMarkerKind, FramePlan, HitTarget,
    MAX_STROKE_WIDTH_PX, ViewPoint, ViewRect, ViewportTransform,
};

use super::drop_preview::{paint_canvas_box, paint_drop_preview};

/// Paints interactive overlays on top of cards: handles, connection wire, guides, marquee, lasso,
/// knife cut stroke and semantic drop preview.
///
/// Returns `true` when an active visible connection preview wire requested flow animation.
#[allow(clippy::too_many_arguments)]
pub(crate) fn paint_overlays(
    bounds: Bounds<Pixels>,
    frame: &FramePlan,
    appearance: &CanvasAppearance,
    preview_style: Option<EdgeStyle>,
    edge_anim_phase: f32,
    show_drop_preview: bool,
    attach_label: Option<ViewRect>,
    window: &mut Window,
) -> bool {
    let viewport = frame.viewport;
    let presentation = &frame.presentation;
    if !viewport.is_valid() {
        return false;
    }
    let origin = bounds.origin;
    let theme = &appearance.theme;
    let chrome = &appearance.chrome;
    let mut preview_animated = false;

    // 1. Alignment snap guides.
    for guide in &presentation.alignment_guides {
        paint_guide(bounds, viewport, *guide, theme.guide, window);
    }

    // 2. Semantic drop preview.
    if show_drop_preview && let Some(preview) = presentation.drop_preview {
        paint_drop_preview(origin, viewport, preview, attach_label, appearance, window);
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
            Some(true) => custom_style.stroke_color.unwrap_or(theme.connection_valid),
            None => custom_style.stroke_color.unwrap_or(theme.edge_selected),
        };
        let target_color = if valid == Some(false) {
            None
        } else {
            custom_style.target_color
        };
        let stroke_width = positive(custom_style.stroke_width)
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
            halo: Some(EdgeHalo::new(
                Hsla {
                    a: opacity(color.a) * 0.24,
                    ..color
                },
                5.0,
            )),
            dash: default_dash,
            phase: 0.,
            source_marker: EdgeMarkerKind::None,
            target_marker: EdgeMarkerKind::None,
            target_marker_backoff: 0.0,
        };
        let (wire, animated) = wire.resolve(valid != Some(false), edge_anim_phase);
        preview_animated = wire.paint(bounds, viewport, path, &[], window) && animated;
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
            theme.marquee_fill,
            theme.marquee_stroke,
            chrome.marquee_border_width,
            chrome.marquee_corner_radius,
            BorderStyle::Solid,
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

    // Keep hover feedback visual only. The hit plan retains the resting hit radius.
    let mut handle = |target: HitTarget,
                      pos: ViewPoint,
                      base: f32,
                      corner: Option<f32>,
                      width: f32,
                      bg: Hsla,
                      border: Hsla| {
        let center = view_to_window(origin, pos);
        let hovered = presentation.hovered_target == target;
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
    for h in &frame.resize_handles {
        handle(
            HitTarget::Resize(h.node, h.handle),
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
    for h in &frame.connect_handles {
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
