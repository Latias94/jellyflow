use super::{ScreenPoint, view_rect_to_window, view_to_window};
use crate::{
    CanvasAppearance,
    backend::{
        BorderStyle, Bounds, Corners, Edges, Hsla, PaintQuad, PathBuilder, Pixels, Window, fill,
        point, px, size,
    },
};
use jellyflow::{
    DropIntent, ViewPoint,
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
pub(super) fn paint_drop_preview(
    origin: ScreenPoint,
    scene: &DropPreviewScene,
    appearance: &CanvasAppearance,
    window: &mut Window,
) {
    let theme = &appearance.theme;
    let Some(intent) = scene.intent else {
        return;
    };
    let (bg, ink) = match intent {
        DropIntent::MergeInto { .. } => (theme.drop_merge_fill, theme.drop_merge_stroke),
        DropIntent::InsideContainer { .. } => {
            (theme.drop_container_fill, theme.drop_container_stroke)
        }
        DropIntent::SpliceEdge { .. } => (theme.background, theme.drop_splice),
        DropIntent::AsChild { .. } | DropIntent::AttachToEdge { .. } => {
            (faded(theme.drop_attach, 0.12), theme.drop_attach)
        }
        _ => (faded(theme.drop_insert, 0.16), theme.drop_insert),
    };
    let bg = faded(bg, scene.opacity);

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
                window.paint_quad(PaintQuad {
                    bounds: view_rect_to_window(origin, rect),
                    corner_radii: Corners::all(px(radius)),
                    background: if active {
                        bg
                    } else {
                        faded(theme.handle_fill, 0.86 * scene.opacity)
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
                if let Some(center) = rect.center() {
                    plus(view_to_window(origin, center), 5., 2., color, window);
                }
            }
            _ => {}
        }
    }
}
