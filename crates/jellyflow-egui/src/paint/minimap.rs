use super::*;
use crate::{MiniMapOverlayPainter, MiniMapPaintContext};

pub(crate) fn minimap<S: GraphSource + ?Sized>(
    painter: &Painter,
    source: &S,
    context: MiniMapPaintContext,
    scene: MiniMapScene,
    appearance: CanvasAppearance,
    callbacks: &mut FlowCanvasCallbacks<'_, S>,
    overlay: Option<&mut MiniMapOverlayPainter<'_, S>>,
) {
    let rect = context.panel_rect;
    let panel = appearance.minimap_style;
    if let Some(shadow) = panel.shadow {
        let shadow = egui::epaint::Shadow {
            offset: [shadow.offset_x.round() as i8, shadow.offset_y.round() as i8],
            spread: shadow.spread_radius.round() as u8,
            blur: shadow.blur_radius.round() as u8,
            color: shadow.color,
        };
        painter.add(shadow.as_shape(rect, panel.corner_radius));
    }
    let painter = painter.with_clip_rect(rect);
    let theme = appearance.theme;
    painter.rect(
        rect,
        panel.corner_radius,
        theme.surface,
        Stroke::new(panel.border_width, theme.grid),
        StrokeKind::Inside,
    );
    if let Some(color) = panel.top_rim {
        let inset = panel
            .corner_radius
            .max(panel.border_width)
            .min(rect.width() * 0.5);
        painter.hline(
            rect.left() + inset..=rect.right() - inset,
            rect.top() + panel.border_width + 0.5,
            Stroke::new(1.0, color),
        );
    }
    let mut paint_node = |node: jellyflow::MiniMapNodeRect| {
        let style = callbacks
            .minimap_style
            .as_mut()
            .map_or_else(crate::MiniMapNodeStyle::default, |style| {
                style(source, node)
            });
        let base = if node.selected {
            theme.accent
        } else if node.is_container {
            theme.grid
        } else {
            theme.flow
        };
        let opacity = if node.emphasis == NodeEmphasis::Dimmed && !node.selected {
            finite_opacity(
                appearance.chrome.dimmed_minimap_opacity,
                crate::CanvasChromeStyle::default().dimmed_minimap_opacity,
            )
        } else {
            1.0
        };
        let rect = context.view_rect_to_screen(node.rect);
        let min = if node.is_container {
            Vec2::splat(2.)
        } else {
            vec2(3., 2.5)
        };
        let rect = Rect::from_min_size(rect.min, rect.size().max(min));
        let border = style.border.or_else(|| {
            (!node.is_container && (node.selected || node.emphasis == NodeEmphasis::Highlighted))
                .then_some(theme.accent)
        });
        let radius = if panel.node_corner_radius.is_finite() {
            panel.node_corner_radius.max(0.0)
        } else {
            0.0
        }
        .min(rect.width().min(rect.height()) * 0.5);
        painter.rect(
            rect,
            radius,
            style.fill.unwrap_or(base).gamma_multiply(opacity),
            border.map_or(Stroke::NONE, |color| {
                Stroke::new(1.0, color.gamma_multiply(opacity))
            }),
            StrokeKind::Inside,
        );
        if let Some(bar) = style.accent_bar
            && rect.height() >= 4.0
        {
            let inset = radius.min(rect.width() * 0.25);
            let top = if border.is_some() { 1.0 } else { 0.0 };
            let strip_w = (rect.width() - 2.0 * inset).max(1.0);
            let strip_h = (rect.height() * 0.25).clamp(1.5, 2.0);
            let strip = Rect::from_min_size(rect.min + vec2(inset, top), vec2(strip_w, strip_h));
            painter.rect_filled(
                strip,
                radius.min(strip_h * 0.5),
                bar.gamma_multiply(opacity),
            );
        }
    };
    for node in scene.containers {
        paint_node(node);
    }
    for (from, to) in scene.edges {
        painter.line_segment(
            [context.view_to_screen(from), context.view_to_screen(to)],
            Stroke::new(panel.edge_width, theme.flow.gamma_multiply(0.45)),
        );
    }
    for node in scene.nodes {
        paint_node(node);
    }
    if let Some(overlay) = overlay {
        overlay(&painter, source, &context);
    }
    let lens = context
        .view_rect_to_screen(scene.viewport_rect)
        .intersect(rect.shrink(2.0));
    if lens.width() > 2.0 && lens.height() > 2.0 {
        painter.rect(
            lens,
            panel.viewport_corner_radius,
            theme.accent.gamma_multiply(0.10),
            Stroke::new(panel.viewport_border_width, theme.accent),
            StrokeKind::Inside,
        );
    }
}
