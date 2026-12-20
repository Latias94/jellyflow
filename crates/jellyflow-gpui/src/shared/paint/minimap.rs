use super::{opacity, view_to_window};
use crate::backend::{
    BorderStyle, Bounds, BoxShadow, ContentMask, Corners, Edges, Hsla, PaintQuad, PathBuilder,
    Pixels, Window, fill, point, px, size,
};
use crate::{CanvasAppearance, MiniMapNodeStyle};
use jellyflow::{MiniMapScene, NodeEmphasis, ViewPoint, ViewRect};

pub(in crate::shared) fn paint_minimap(
    bounds: Bounds<Pixels>,
    scene: &MiniMapScene,
    panel_rect: ViewRect,
    appearance: &CanvasAppearance,
    resolve: impl Fn(&jellyflow::MiniMapNodeRect) -> MiniMapNodeStyle,
    window: &mut Window,
) {
    let theme = &appearance.theme;
    let origin = bounds.origin;
    let panel = appearance.minimap_style;
    let dim = opacity(appearance.chrome.dimmed_minimap_opacity);
    let panel_bounds = Bounds::new(
        view_to_window(origin, panel_rect.origin),
        size(px(panel_rect.size.width), px(panel_rect.size.height)),
    );
    let radius = panel
        .corner_radius
        .max(0.0)
        .min(panel_rect.size.width.min(panel_rect.size.height) * 0.5);
    let corners = Corners::all(px(radius));
    if let Some(shadow) = panel.shadow {
        window.paint_drop_shadows(
            panel_bounds,
            corners,
            &[BoxShadow {
                color: shadow.color,
                offset: point(px(shadow.offset_x), px(shadow.offset_y)),
                blur_radius: px(shadow.blur_radius.max(0.0)),
                spread_radius: px(shadow.spread_radius),
                inset: false,
            }],
        );
    }
    let border = panel.border_width.max(0.0);
    window.paint_quad(PaintQuad {
        bounds: panel_bounds,
        corner_radii: corners,
        background: theme.minimap_bg.into(),
        border_widths: Edges::all(px(border)),
        border_color: theme.minimap_border,
        border_style: BorderStyle::Solid,
    });
    if let Some(color) = panel.top_rim {
        let inset = radius.min(panel_rect.size.width * 0.25).max(border);
        if panel_rect.size.width > inset * 2.0 && panel_rect.size.height > border * 2.0 + 1.0 {
            window.paint_quad(fill(
                Bounds::new(
                    panel_bounds.origin + point(px(inset), px(border)),
                    size(panel_bounds.size.width - px(inset * 2.0), px(1.0)),
                ),
                color,
            ));
        }
    }
    let mask = ContentMask {
        bounds: panel_bounds.intersect(&bounds),
    };
    window.with_content_mask(Some(mask), |window| {
        let paint_node = |node: &jellyflow::MiniMapNodeRect, window: &mut Window| {
            let style = resolve(node);
            let container = node.is_container;
            let width = node.rect.size.width.max(if container { 2.0 } else { 3.0 });
            let height = node.rect.size.height.max(if container { 2.0 } else { 2.5 });
            let b = Bounds::new(
                view_to_window(origin, node.rect.origin),
                size(px(width), px(height)),
            );
            let tint = |mut c: Hsla| {
                if node.emphasis == NodeEmphasis::Dimmed && !node.selected {
                    c.a *= dim;
                }
                c
            };
            let bg = style.fill.unwrap_or(if container {
                theme.minimap_container
            } else if node.selected {
                theme.minimap_node_selected
            } else {
                theme.minimap_node
            });
            let border = style.border.or(if container {
                None
            } else if node.selected {
                Some(theme.minimap_node_selected)
            } else if node.emphasis == NodeEmphasis::Highlighted {
                Some(theme.minimap_viewport_stroke)
            } else {
                None
            });
            let r = panel
                .node_corner_radius
                .max(0.0)
                .min(width.min(height) * 0.5);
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
                && height >= 4.0
            {
                let inset = r.min(width * 0.25);
                let top = if border.is_some() { 1.0 } else { 0.0 };
                window.paint_quad(fill(
                    Bounds::new(
                        b.origin + point(px(inset), px(top)),
                        size(px(width - 2.0 * inset), px((height * 0.25).clamp(1.5, 2.0))),
                    ),
                    tint(color),
                ));
            }
        };
        for node in &scene.containers {
            paint_node(node, window);
        }
        if !scene.edges.is_empty() && panel.edge_width.is_finite() && panel.edge_width > 0.0 {
            let mut builder = PathBuilder::stroke(px(panel.edge_width));
            for &(a, b) in &scene.edges {
                builder.move_to(view_to_window(origin, a));
                builder.line_to(view_to_window(origin, b));
            }
            if let Ok(path) = builder.build() {
                window.paint_path(path, theme.minimap_edge);
            }
        }
        for node in &scene.nodes {
            paint_node(node, window);
        }
        if let Some(lens) = lens_rect(panel_rect, scene.viewport_rect) {
            window.paint_quad(PaintQuad {
                bounds: Bounds::new(
                    view_to_window(origin, lens.origin),
                    size(px(lens.size.width), px(lens.size.height)),
                ),
                corner_radii: Corners::all(px(panel.viewport_corner_radius.max(0.0))),
                background: theme.minimap_viewport_fill.into(),
                border_widths: Edges::all(px(panel.viewport_border_width.max(0.0))),
                border_color: theme.minimap_viewport_stroke,
                border_style: BorderStyle::Solid,
            });
        }
    });
}

/// Keep the lens border visible even when the viewport exceeds the frozen projection.
pub(super) fn lens_rect(panel: ViewRect, viewport: ViewRect) -> Option<ViewRect> {
    const INSET: f32 = 2.;
    let left = viewport.origin.x.max(panel.origin.x + INSET);
    let top = viewport.origin.y.max(panel.origin.y + INSET);
    let right =
        (viewport.origin.x + viewport.size.width).min(panel.origin.x + panel.size.width - INSET);
    let bottom =
        (viewport.origin.y + viewport.size.height).min(panel.origin.y + panel.size.height - INSET);
    (right - left > 2. && bottom - top > 2.).then(|| {
        ViewRect::new(
            ViewPoint::new(left, top),
            jellyflow::ViewSize::new(right - left, bottom - top),
        )
    })
}
