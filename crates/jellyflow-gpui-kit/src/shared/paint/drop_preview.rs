use super::{ScreenPoint, view_rect_to_window, view_to_window};
use crate::{
    CanvasAppearance, CanvasTheme,
    backend::{
        App, BorderStyle, Bounds, Corners, Edges, Hsla, PaintQuad, PathBuilder, Pixels, ShapedLine,
        TextAlign, Window, fill, point, px, size,
    },
};
use jellyflow::{
    DropIntent, ViewPoint, ViewRect, ViewSize,
    paint::{DropPreviewPrimitive as P, DropPreviewScene},
};

pub(super) fn faded(mut color: Hsla, alpha: f32) -> Hsla {
    color.a *= super::opacity(alpha);
    color
}

pub(super) fn circle(origin: ScreenPoint, center: ViewPoint, r: f32) -> Bounds<Pixels> {
    let p = view_to_window(origin, center);
    Bounds::new(
        point(p.x - px(r), p.y - px(r)),
        size(px(2. * r), px(2. * r)),
    )
}

pub(super) fn plus(center: ScreenPoint, arm: f32, width: f32, color: Hsla, window: &mut Window) {
    for (x, y) in [(arm, width * 0.5), (width * 0.5, arm)] {
        window.paint_quad(fill(
            Bounds::new(
                point(center.x - px(x), center.y - px(y)),
                size(px(2. * x), px(2. * y)),
            ),
            color,
        ));
    }
}

pub(super) fn line(a: ScreenPoint, b: ScreenPoint, width: f32, color: Hsla, window: &mut Window) {
    if a.x == b.x || a.y == b.y {
        let half = px(width * 0.5);
        let bounds = if a.x == b.x {
            Bounds::new(
                point(a.x - half, a.y.min(b.y)),
                size(px(width), (a.y - b.y).abs()),
            )
        } else {
            Bounds::new(
                point(a.x.min(b.x), a.y - half),
                size((a.x - b.x).abs(), px(width)),
            )
        };
        window.paint_quad(fill(bounds, color));
        return;
    }
    let mut path = PathBuilder::stroke(px(width));
    path.move_to(a);
    path.line_to(b);
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

pub(super) fn drop_preview_colors(
    intent: DropIntent,
    theme: &CanvasTheme,
    opacity: f32,
) -> (Hsla, Hsla) {
    let (bg, ink) = match intent {
        DropIntent::Canvas { .. } => (theme.drop.external_fill, theme.drop.external_stroke),
        DropIntent::MergeInto { .. } => (theme.drop.merge_fill, theme.drop.merge_stroke),
        DropIntent::InsideContainer { .. } => {
            (theme.drop.container_fill, theme.drop.container_stroke)
        }
        DropIntent::SpliceEdge { .. } => (theme.surface.background, theme.drop.splice),
        DropIntent::AsChild { .. } | DropIntent::AttachToEdge { .. } => {
            (faded(theme.drop.attach, 0.12), theme.drop.attach)
        }
        _ => (faded(theme.drop.insert, 0.16), theme.drop.insert),
    };
    (faded(bg, opacity), faded(ink, opacity))
}

pub(in crate::shared) fn measure_detach_pill(
    caption: &str,
    scale: f32,
    window: &Window,
) -> Option<ViewSize> {
    if caption.is_empty() || !scale.is_finite() || scale <= 0.0 {
        return None;
    }
    let shaped = super::debug::shape(
        caption.to_owned(),
        11.5 * scale,
        Hsla::transparent_black(),
        window,
    );
    let pill = ViewSize::new(
        (66.0 * scale).max(shaped.width.as_f32() + 16.0 * scale),
        (22.0 * scale).max(16.0 * scale + 6.0 * scale),
    );
    pill.is_positive_finite().then_some(pill)
}

pub(in crate::shared) fn shape_badge_caption(
    rect: ViewRect,
    caption: &str,
    scale: f32,
    color: Hsla,
    window: &Window,
) -> Option<(ShapedLine, f32)> {
    if caption.is_empty() || !scale.is_finite() || scale <= 0.0 || !rect.is_positive_finite() {
        return None;
    }
    let line_height = 16.0 * scale;
    if line_height > rect.size.height {
        return None;
    }
    let shaped = super::debug::shape(caption.to_owned(), 11.5 * scale, color, window);
    let padding_x = 8.0 * scale;
    (shaped.width.as_f32() + padding_x <= rect.size.width).then_some((shaped, line_height))
}

pub(super) fn paint_drop_preview(
    origin: ScreenPoint,
    scene: &DropPreviewScene,
    appearance: &CanvasAppearance,
    window: &mut Window,
    cx: &mut App,
) {
    let theme = &appearance.theme;
    let Some(intent) = scene.intent else {
        return;
    };
    let (bg, ink) = drop_preview_colors(intent, theme, scene.opacity);

    for &primitive in &scene.primitives {
        match primitive {
            P::RingRect {
                rect,
                radius,
                width,
            }
            | P::DashedRect {
                rect,
                radius,
                width,
            } => {
                window.paint_quad(PaintQuad {
                    bounds: view_rect_to_window(origin, rect),
                    corner_radii: Corners::all(px(radius)),
                    background: bg.into(),
                    border_widths: Edges::all(px(width)),
                    border_color: ink,
                    border_style: if matches!(primitive, P::DashedRect { .. }) {
                        BorderStyle::Dashed
                    } else {
                        BorderStyle::Solid
                    },
                });
            }
            P::SolidRect { rect, radius } => window
                .paint_quad(fill(view_rect_to_window(origin, rect), ink).corner_radii(px(radius))),
            P::Circle {
                center,
                radius,
                width,
            } => window.paint_quad(
                fill(
                    circle(origin, center, radius),
                    if width > 0. { bg } else { ink },
                )
                .corner_radii(px(radius))
                .border_widths(px(width))
                .border_color(ink),
            ),
            P::Crosshair { center, arm, width } => {
                plus(view_to_window(origin, center), arm, width, ink, window)
            }
            P::LineWithCaps {
                start,
                end,
                width,
                start_radius,
                end_radius,
            } => {
                line(
                    view_to_window(origin, start),
                    view_to_window(origin, end),
                    width,
                    ink,
                    window,
                );
                for (center, r) in [(start, start_radius), (end, end_radius)] {
                    if r > 0. {
                        window.paint_quad(fill(circle(origin, center, r), ink).corner_radii(px(r)));
                    }
                }
            }
            P::BadgeSlot {
                rect,
                radius,
                active,
                ..
            } => {
                let color = if active { ink } else { faded(ink, 0.55) };
                let badge = view_rect_to_window(origin, rect);
                window.paint_quad(PaintQuad {
                    bounds: badge,
                    corner_radii: Corners::all(px(radius)),
                    background: if active {
                        bg
                    } else {
                        faded(theme.interaction.handle_fill, 0.86 * scene.opacity)
                    }
                    .into(),
                    border_widths: Edges::all(px(if active { 2. } else { 1.5 })),
                    border_color: color,
                    border_style: if active {
                        BorderStyle::Solid
                    } else {
                        BorderStyle::Dashed
                    },
                });
                let scale = appearance.resolved_ui_scale(window);
                if let Some((shaped, line_height)) = shape_badge_caption(
                    rect,
                    appearance.drop_preview_labels.child,
                    scale,
                    color,
                    window,
                ) {
                    let pos = badge.origin
                        + point(
                            px(((rect.size.width - shaped.width.as_f32()) * 0.5).max(0.0)),
                            px(((rect.size.height - line_height) * 0.5).max(0.0)),
                        );
                    let _ = shaped.paint(pos, px(line_height), TextAlign::Left, None, window, cx);
                } else if let Some(center) = rect.center() {
                    plus(view_to_window(origin, center), 5., 2., color, window);
                }
            }
            P::PillAnchor { rect, radius } => {
                let pill = view_rect_to_window(origin, rect);
                window.paint_quad(PaintQuad {
                    bounds: pill,
                    corner_radii: Corners::all(px(radius)),
                    background: faded(theme.labels.background, scene.opacity).into(),
                    border_widths: Edges::all(px(1.5)),
                    border_color: ink,
                    border_style: BorderStyle::Solid,
                });
                let caption = appearance.drop_preview_labels.detach;
                if !caption.is_empty() {
                    let scale = appearance.resolved_ui_scale(window);
                    let line_height = 16.0 * scale;
                    let shaped = super::debug::shape(
                        caption.to_owned(),
                        11.5 * scale,
                        faded(theme.labels.text, scene.opacity),
                        window,
                    );
                    let pos = pill.origin
                        + point(
                            px(((rect.size.width - shaped.width.as_f32()) * 0.5).max(0.0)),
                            px(((rect.size.height - line_height) * 0.5).max(0.0)),
                        );
                    let _ = shaped.paint(pos, px(line_height), TextAlign::Left, None, window, cx);
                }
            }
            _ => {}
        }
    }
}
