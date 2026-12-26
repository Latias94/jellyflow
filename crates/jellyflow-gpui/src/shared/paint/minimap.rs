use super::{opacity, view_to_window};
use crate::backend::{
    BorderStyle, Bounds, BoxShadow, ContentMask, Corners, Edges, Hsla, PaintQuad, PathBuilder,
    Pixels, Window, fill, point, px,
};
use crate::{CanvasAppearance, MiniMapNodeStyle, MiniMapPaintContext};
use jellyflow::{
    MiniMapScene, NodeEmphasis, ViewRect, minimap_accent_bar_rect, minimap_node_display_rect,
    minimap_top_rim_rect,
};

pub(super) fn clamp_decoration(value: f32, rect: ViewRect) -> f32 {
    if value.is_finite() {
        let max = (rect.size.width.min(rect.size.height) * 0.5).max(0.0);
        if max.is_finite() {
            value.clamp(0.0, max)
        } else {
            0.0
        }
    } else {
        0.0
    }
}

pub(super) fn sanitize_minimap_shadow(shadow: crate::MiniMapShadow) -> Option<BoxShadow> {
    if !shadow.offset_x.is_finite()
        || !shadow.offset_y.is_finite()
        || !shadow.blur_radius.is_finite()
        || !shadow.spread_radius.is_finite()
    {
        return None;
    }
    Some(BoxShadow {
        color: shadow.color,
        offset: point(
            px(shadow.offset_x.clamp(-128.0, 128.0)),
            px(shadow.offset_y.clamp(-128.0, 128.0)),
        ),
        blur_radius: px(shadow.blur_radius.clamp(0.0, 256.0)),
        spread_radius: px(shadow.spread_radius.clamp(-128.0, 128.0)),
        inset: false,
    })
}

pub(in crate::shared) fn paint_minimap(
    bounds: Bounds<Pixels>,
    scene: &MiniMapScene,
    context: &MiniMapPaintContext,
    appearance: &CanvasAppearance,
    resolve: impl Fn(&jellyflow::MiniMapNodeRect) -> MiniMapNodeStyle,
    overlay: impl FnOnce(&MiniMapPaintContext, &mut Window),
    window: &mut Window,
) {
    let theme = &appearance.theme;
    let origin = bounds.origin;
    let panel = appearance.minimap_style;
    let dim = opacity(appearance.chrome.dimmed_minimap_opacity);
    let panel_rect = context.projection.panel_rect;
    let panel_bounds = context.panel_rect;
    let radius = clamp_decoration(panel.corner_radius, panel_rect);
    let corners = Corners::all(px(radius));
    if let Some(shadow) = panel.shadow.and_then(sanitize_minimap_shadow) {
        window.paint_drop_shadows(panel_bounds, corners, &[shadow]);
    }
    let border = clamp_decoration(panel.border_width, panel_rect);
    window.paint_quad(PaintQuad {
        bounds: panel_bounds,
        corner_radii: corners,
        background: theme.minimap.background.into(),
        border_widths: Edges::all(px(border)),
        border_color: theme.minimap.border,
        border_style: BorderStyle::Solid,
    });
    if let Some(color) = panel.top_rim
        && let Some(rim) = minimap_top_rim_rect(panel_rect, radius, border)
    {
        window.paint_quad(fill(context.view_rect_to_window(rim), color));
    }
    let mask = ContentMask {
        bounds: panel_bounds.intersect(&bounds),
    };
    window.with_content_mask(Some(mask), |window| {
        let paint_node = |node: &jellyflow::MiniMapNodeRect, window: &mut Window| {
            let style = resolve(node);
            let container = node.is_container;
            let display = minimap_node_display_rect(node);
            let b = context.view_rect_to_window(display);
            let tint = |mut c: Hsla| {
                if node.emphasis == NodeEmphasis::Dimmed && !node.selected {
                    c.a *= dim;
                }
                c
            };
            let bg = style.fill.unwrap_or(if container {
                theme.minimap.container
            } else if node.selected {
                theme.minimap.node_selected
            } else {
                theme.minimap.node
            });
            let border = style.border.or(if container {
                None
            } else if node.selected {
                Some(theme.minimap.node_selected)
            } else if node.emphasis == NodeEmphasis::Highlighted {
                Some(theme.minimap.viewport_stroke)
            } else {
                None
            });
            let r = clamp_decoration(panel.node_corner_radius, display);
            if let Some(color) = border {
                window.paint_quad(PaintQuad {
                    bounds: b,
                    corner_radii: Corners::all(px(r)),
                    background: tint(bg).into(),
                    border_widths: Edges::all(px(1.0)),
                    border_color: tint(color),
                    border_style: BorderStyle::Solid,
                });
            } else {
                window.paint_quad(fill(b, tint(bg)).corner_radii(px(r)));
            }
            if let Some(color) = style.accent_bar
                && let Some(strip) = minimap_accent_bar_rect(display, r, border.is_some())
            {
                window.paint_quad(fill(context.view_rect_to_window(strip), tint(color)));
            }
        };
        for node in &scene.containers {
            paint_node(node, window);
        }
        let edge_width = clamp_decoration(panel.edge_width, panel_rect);
        if !scene.edges.is_empty() && edge_width > 0.0 {
            let mut builder = PathBuilder::stroke(px(edge_width));
            for &(a, b) in &scene.edges {
                builder.move_to(view_to_window(origin, a));
                builder.line_to(view_to_window(origin, b));
            }
            if let Ok(path) = builder.build() {
                window.paint_path(path, theme.minimap.edge);
            }
        }
        for node in &scene.nodes {
            paint_node(node, window);
        }
        overlay(context, window);
        if let Some(lens) = scene.clamped_lens_rect_inset(panel_rect, 2.0) {
            window.paint_quad(PaintQuad {
                bounds: context.view_rect_to_window(lens),
                corner_radii: Corners::all(px(clamp_decoration(
                    panel.viewport_corner_radius,
                    lens,
                ))),
                background: theme.minimap.viewport_fill.into(),
                border_widths: Edges::all(px(clamp_decoration(panel.viewport_border_width, lens))),
                border_color: theme.minimap.viewport_stroke,
                border_style: BorderStyle::Solid,
            });
        }
    });
}
