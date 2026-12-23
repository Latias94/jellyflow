use super::*;
use crate::{MiniMapOverlayPainter, MiniMapPaintContext};

pub(crate) fn minimap<S: GraphSource + ?Sized>(
    painter: &Painter,
    source: &S,
    context: MiniMapPaintContext,
    scene: &MiniMapScene,
    appearance: CanvasAppearance,
    callbacks: &mut FlowCanvasCallbacks<'_, S>,
    overlay: Option<&mut MiniMapOverlayPainter<'_, S>>,
) {
    let rect = context.panel_rect;
    let panel = appearance.minimap_style;
    let corner = clamp_decoration(panel.corner_radius, rect);
    let border = clamp_decoration(panel.border_width, rect);
    if let Some(shadow) = panel.shadow {
        let shadow = egui::epaint::Shadow {
            offset: [shadow.offset_x.round() as i8, shadow.offset_y.round() as i8],
            spread: shadow.spread_radius.round() as u8,
            blur: shadow.blur_radius.round() as u8,
            color: shadow.color,
        };
        painter.add(shadow.as_shape(rect, corner));
    }
    let painter = painter.with_clip_rect(rect);
    let theme = appearance.theme;
    painter.rect(
        rect,
        corner,
        theme.surface,
        Stroke::new(border, theme.grid),
        StrokeKind::Inside,
    );
    if let Some(color) = panel.top_rim {
        let inset = corner.max(border);
        painter.hline(
            rect.left() + inset..=rect.right() - inset,
            (rect.top() + border + 0.5).min(rect.center().y),
            Stroke::new(1.0, color),
        );
    }
    let mut mesh = egui::Mesh::default();
    let mut tess = tessellator(&painter);
    let snap = painter
        .ctx()
        .tessellation_options(|o| o.round_rects_to_pixels);
    let mut paint_node = |node: jellyflow::MiniMapNodeRect,
                          tess: &mut egui::epaint::Tessellator,
                          mesh: &mut egui::Mesh| {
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
        // Epaint draws thin strips as lines with different endpoint rounding.
        // Snap the common parent first to keep their ends inside the card.
        let rect = if snap {
            use egui::emath::GuiRounding as _;
            rect.round_to_pixels(painter.pixels_per_point())
        } else {
            rect
        };
        let border = style.border.or_else(|| {
            (!node.is_container && (node.selected || node.emphasis == NodeEmphasis::Highlighted))
                .then_some(theme.accent)
        });
        let radius = clamp_decoration(panel.node_corner_radius, rect);
        tess.tessellate_rect(
            &egui::epaint::RectShape::new(
                rect,
                radius,
                style.fill.unwrap_or(base).gamma_multiply(opacity),
                border.map_or(Stroke::NONE, |color| {
                    Stroke::new(1.0, color.gamma_multiply(opacity))
                }),
                StrokeKind::Inside,
            ),
            mesh,
        );
        if let Some(bar) = style.accent_bar
            && rect.height() >= 4.0
        {
            let inset = radius.min(rect.width() * 0.25);
            let top = if border.is_some() { 1.0 } else { 0.0 };
            let strip_w = (rect.width() - 2.0 * inset).max(1.0);
            let strip_h = (rect.height() * 0.25).clamp(1.5, 2.0);
            let strip = Rect::from_min_size(rect.min + vec2(inset, top), vec2(strip_w, strip_h));
            tess.tessellate_rect(
                &egui::epaint::RectShape::filled(
                    strip,
                    radius.min(strip_h * 0.5),
                    bar.gamma_multiply(opacity),
                ),
                mesh,
            );
        }
    };
    for &node in &scene.containers {
        paint_node(node, &mut tess, &mut mesh);
    }
    if panel.edge_width.is_finite() && panel.edge_width > 0.0 {
        let stroke = Stroke::new(
            clamp_decoration(panel.edge_width, rect),
            theme.flow.gamma_multiply(0.45),
        );
        for &(from, to) in &scene.edges {
            tess.tessellate_line_segment(
                [context.view_to_screen(from), context.view_to_screen(to)],
                stroke,
                &mut mesh,
            );
        }
    }
    for &node in &scene.nodes {
        paint_node(node, &mut tess, &mut mesh);
    }
    if !mesh.is_empty() {
        painter.add(Shape::mesh(mesh));
    }
    if let Some(overlay) = overlay {
        overlay(&painter, source, &context);
    }
    if let Some(lens) = context
        .projection
        .panel_rect
        .shrink(2.)
        .and_then(|panel| scene.clamped_lens_rect(panel))
    {
        let lens = context.view_rect_to_screen(lens);
        if lens.width() <= 2. || lens.height() <= 2. {
            return;
        }
        painter.rect(
            lens,
            clamp_decoration(panel.viewport_corner_radius, lens),
            theme.accent.gamma_multiply(0.10),
            Stroke::new(
                clamp_decoration(panel.viewport_border_width, lens),
                theme.accent,
            ),
            StrokeKind::Inside,
        );
    }
}

fn clamp_decoration(value: f32, rect: Rect) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, (rect.size().min_elem() * 0.5).max(0.0))
    } else {
        0.0
    }
}
