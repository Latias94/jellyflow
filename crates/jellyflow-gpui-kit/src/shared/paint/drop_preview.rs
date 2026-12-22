use super::{canvas_to_window, view_to_window};
use crate::CanvasAppearance;
use crate::backend::{
    BorderStyle, Bounds, Corners, Edges, Hsla, PaintQuad, PathBuilder, Pixels, Point, Size, Window,
    fill, point, px, size,
};
use jellyflow::{
    BranchSide, CanvasPoint, CanvasRect, DEFAULT_AS_CHILD_STUB_PX, DropIntent, DropPreview,
    ViewRect, ViewportTransform,
};

fn paint_side_badge(
    origin: Point<Pixels>,
    viewport: ViewportTransform,
    badge: CanvasRect,
    active: bool,
    alpha: f32,
    appearance: &CanvasAppearance,
    window: &mut Window,
) {
    let theme = &appearance.theme;
    let chrome = &appearance.chrome;
    let fill_color = if active {
        Hsla {
            a: 0.16 * alpha,
            ..theme.drop_attach
        }
    } else {
        Hsla {
            a: 0.86 * alpha,
            ..theme.handle_fill
        }
    };
    let border_color = if active {
        theme.drop_attach
    } else {
        Hsla {
            a: theme.drop_attach.a * 0.55,
            ..theme.drop_attach
        }
    };
    paint_canvas_box(
        origin,
        viewport,
        badge,
        CanvasBoxPaint {
            bg: fill_color,
            border: border_color,
            border_width: if active { 2.0 } else { 1.5 },
            radius: chrome.drop_side_badge_corner_radius,
            border_style: if active {
                BorderStyle::Solid
            } else {
                BorderStyle::Dashed
            },
        },
        window,
    );
    if let Some(center) = badge
        .center()
        .and_then(|center| canvas_to_window(origin, viewport, center))
    {
        let arm = px(5.0);
        let thickness = px(1.0);
        window.paint_quad(fill(
            Bounds::new(
                point(center.x - arm, center.y - thickness),
                size(arm * 2.0, thickness * 2.0),
            ),
            border_color,
        ));
        window.paint_quad(fill(
            Bounds::new(
                point(center.x - thickness, center.y - arm),
                size(thickness * 2.0, arm * 2.0),
            ),
            border_color,
        ));
    }
}

pub(super) fn paint_drop_preview(
    origin: Point<Pixels>,
    viewport: ViewportTransform,
    preview: DropPreview,
    attach_label: Option<ViewRect>,
    appearance: &CanvasAppearance,
    progress: f32,
    window: &mut Window,
) {
    // Keep semantic outlines and endpoint caps visible on the first drag frame.
    let alpha = super::opacity(progress);
    let fade = |ink: Hsla| Hsla {
        a: ink.a * alpha,
        ..ink
    };
    let theme = &appearance.theme;
    let chrome = &appearance.chrome;
    let mut painted_side_badge = false;
    for side_badge in preview.side_badges_iter() {
        paint_side_badge(
            origin,
            viewport,
            side_badge.rect,
            side_badge.active,
            alpha,
            appearance,
            window,
        );
        painted_side_badge = true;
    }
    if !painted_side_badge && let Some(badge) = preview.badge_rect {
        paint_side_badge(origin, viewport, badge, true, alpha, appearance, window);
    }
    match preview.intent {
        DropIntent::InsertSibling {
            indicator_start,
            indicator_end,
            ..
        } => {
            // The core supplies both endpoints in canvas space for either sibling axis.
            if let (Some(a), Some(b)) = (
                canvas_to_window(origin, viewport, indicator_start),
                canvas_to_window(origin, viewport, indicator_end),
            ) {
                let mut builder = PathBuilder::stroke(px(3.0));
                builder.move_to(a);
                builder.line_to(b);
                if let Ok(path) = builder.build() {
                    window.paint_path(
                        path,
                        Hsla {
                            a: theme.drop_insert.a * (0.6 + 0.4 * alpha),
                            ..theme.drop_insert
                        },
                    );
                }
                for cap in [a, b] {
                    window.paint_quad(
                        fill(
                            Bounds::new(
                                point(cap.x - px(4.0), cap.y - px(4.0)),
                                size(px(8.0), px(8.0)),
                            ),
                            theme.drop_insert,
                        )
                        .corner_radii(px(4.0)),
                    );
                }
            }
        }
        DropIntent::AsChild { side, .. } => {
            if let Some(rect) = preview.target_rect {
                paint_canvas_box(
                    origin,
                    viewport,
                    rect,
                    CanvasBoxPaint {
                        bg: Hsla {
                            a: 0.08 * alpha,
                            ..theme.drop_attach
                        },
                        border: theme.drop_attach,
                        border_width: chrome.drop_ring_border_width,
                        radius: chrome.drop_ring_corner_radius,
                        border_style: BorderStyle::Solid,
                    },
                    window,
                );
                if preview.badge_rect.is_some() || painted_side_badge {
                    return;
                }
                let anchor_x = match side {
                    BranchSide::Left => rect.left(),
                    BranchSide::Right | BranchSide::Auto => rect.right(),
                };
                let stub_x = match side {
                    BranchSide::Left => rect.left() - DEFAULT_AS_CHILD_STUB_PX / viewport.zoom,
                    BranchSide::Right | BranchSide::Auto => {
                        rect.right() + DEFAULT_AS_CHILD_STUB_PX / viewport.zoom
                    }
                };
                let mid_y = rect.top() + rect.size.height * 0.5;
                if let (Some(start), Some(end)) = (
                    canvas_to_window(origin, viewport, CanvasPoint::new(anchor_x, mid_y)),
                    canvas_to_window(origin, viewport, CanvasPoint::new(stub_x, mid_y)),
                ) {
                    let mut builder = PathBuilder::stroke(px(3.0));
                    builder.move_to(start);
                    builder.line_to(end);
                    if let Ok(path) = builder.build() {
                        window.paint_path(path, theme.drop_attach);
                    }
                    window.paint_quad(
                        fill(
                            Bounds::new(
                                point(end.x - px(5.0), end.y - px(5.0)),
                                size(px(10.0), px(10.0)),
                            ),
                            theme.drop_attach,
                        )
                        .corner_radii(px(5.0)),
                    );
                }
            }
        }
        DropIntent::MergeInto { .. } => {
            if let Some(rect) = preview.target_rect {
                paint_canvas_box(
                    origin,
                    viewport,
                    rect,
                    CanvasBoxPaint {
                        bg: fade(theme.drop_merge_fill),
                        border: theme.drop_merge_stroke,
                        border_width: 2.5,
                        radius: chrome.drop_merge_corner_radius,
                        border_style: BorderStyle::Solid,
                    },
                    window,
                );
            }
        }
        DropIntent::InsideContainer { .. } => {
            if let Some(rect) = preview.target_rect {
                paint_canvas_box(
                    origin,
                    viewport,
                    rect,
                    CanvasBoxPaint {
                        bg: fade(theme.drop_container_fill),
                        border: theme.drop_container_stroke,
                        border_width: chrome.drop_ring_border_width,
                        radius: chrome.drop_container_corner_radius,
                        border_style: BorderStyle::Dashed,
                    },
                    window,
                );
            }
        }
        DropIntent::AttachToEdge { position, .. } => {
            let color = theme.drop_attach;
            // Anchor the bullseye at the pill corner so the label remains readable.
            let center = if let Some(rect) = attach_label {
                let top_left = view_to_window(origin, rect.origin);
                let bounds = Bounds::new(top_left, size(px(rect.size.width), px(rect.size.height)));
                window.paint_quad(
                    fill(
                        bounds,
                        Hsla {
                            a: 0.12 * alpha,
                            ..color
                        },
                    )
                    .corner_radii(px(chrome.edge_label_corner_radius))
                    .border_widths(px(2.))
                    .border_color(color),
                );
                top_left + point(bounds.size.width, px(0.))
            } else if let Some(pt) = canvas_to_window(origin, viewport, position) {
                pt
            } else {
                return;
            };
            let circle = |r: f32, ink| {
                fill(
                    Bounds::new(center - point(px(r), px(r)), size(px(2. * r), px(2. * r))),
                    ink,
                )
                .corner_radii(px(r))
            };
            window.paint_quad(
                circle(8., theme.background)
                    .border_widths(px(2.))
                    .border_color(color),
            );
            window.paint_quad(circle(3.5, color));
        }
        DropIntent::SpliceEdge { canvas_pos, .. } => {
            if let Some(pt) = canvas_to_window(origin, viewport, canvas_pos) {
                let r = 12.0_f32;
                window.paint_quad(PaintQuad {
                    bounds: Bounds::new(
                        point(pt.x - px(r), pt.y - px(r)),
                        size(px(r * 2.0), px(r * 2.0)),
                    ),
                    corner_radii: Corners::all(px(r)),
                    background: Hsla {
                        a: 0.24 * alpha,
                        ..theme.drop_splice
                    }
                    .into(),
                    border_widths: Edges::all(px(2.2)),
                    border_color: theme.drop_splice,
                    border_style: BorderStyle::Solid,
                });
                let arm = 5.0_f32;
                window.paint_quad(fill(
                    Bounds::new(
                        point(pt.x - px(arm), pt.y - px(1.0)),
                        size(px(arm * 2.0), px(2.0)),
                    ),
                    theme.drop_splice,
                ));
                window.paint_quad(fill(
                    Bounds::new(
                        point(pt.x - px(1.0), pt.y - px(arm)),
                        size(px(2.0), px(arm * 2.0)),
                    ),
                    theme.drop_splice,
                ));
            }
        }
        DropIntent::DetachBranch { pos } => {
            if let Some(pt) = canvas_to_window(origin, viewport, pos) {
                // An isolated root surrounded by a broken ring, independent of zoom.
                let color = theme.drop_insert;
                window.paint_quad(PaintQuad {
                    bounds: Bounds::new(
                        point(pt.x - px(14.0), pt.y - px(14.0)),
                        size(px(28.0), px(28.0)),
                    ),
                    corner_radii: Corners::all(px(14.0)),
                    background: Hsla {
                        a: 0.16 * alpha,
                        ..color
                    }
                    .into(),
                    border_widths: Edges::all(px(2.0)),
                    border_color: color,
                    border_style: BorderStyle::Dashed,
                });
                window.paint_quad(
                    fill(
                        Bounds::new(
                            point(pt.x - px(5.0), pt.y - px(4.0)),
                            size(px(10.0), px(8.0)),
                        ),
                        color,
                    )
                    .corner_radii(px(2.0)),
                );
            }
        }
        DropIntent::Canvas { pos } => {
            if let Some(pt) = canvas_to_window(origin, viewport, pos) {
                let r = 6.0_f32;
                window.paint_quad(PaintQuad {
                    bounds: Bounds::new(
                        point(pt.x - px(r), pt.y - px(r)),
                        size(px(r * 2.0), px(r * 2.0)),
                    ),
                    corner_radii: Corners::all(px(r)),
                    background: Hsla {
                        a: 0.16 * alpha,
                        ..theme.drop_insert
                    }
                    .into(),
                    border_widths: Edges::all(px(1.5)),
                    border_color: theme.drop_insert,
                    border_style: BorderStyle::Solid,
                });
            }
        }
        _ => {}
    }
}

pub(super) struct CanvasBoxPaint {
    pub bg: Hsla,
    pub border: Hsla,
    pub border_width: f32,
    pub radius: f32,
    pub border_style: BorderStyle,
}

pub(super) fn paint_canvas_box(
    origin: Point<Pixels>,
    viewport: ViewportTransform,
    rect: CanvasRect,
    paint: CanvasBoxPaint,
    window: &mut Window,
) {
    let Some(tl) = canvas_to_window(origin, viewport, rect.origin) else {
        return;
    };
    let w = rect.size.width * viewport.zoom;
    let h = rect.size.height * viewport.zoom;
    if !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0 {
        return;
    }
    window.paint_quad(PaintQuad {
        bounds: Bounds::new(tl, Size::new(px(w), px(h))),
        corner_radii: Corners::all(px(paint.radius)),
        background: paint.bg.into(),
        border_widths: Edges::all(px(paint.border_width)),
        border_color: paint.border,
        border_style: paint.border_style,
    });
}
