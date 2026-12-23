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
    if let Some(shadow) = panel.shadow
        && shadow.offset_x.is_finite()
        && shadow.offset_y.is_finite()
        && shadow.blur_radius.is_finite()
        && shadow.spread_radius.is_finite()
    {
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
    if let Some(color) = panel.top_rim
        && let Some(rim) = jellyflow::minimap_top_rim_rect(
            context.projection.panel_rect,
            panel.corner_radius,
            panel.border_width,
        )
    {
        let rim = context.view_rect_to_screen(rim);
        painter.hline(
            rim.left()..=rim.right(),
            (rim.top() + 0.5).min(rect.center().y),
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
                crate::CanvasChromeStyle::egui_defaults().dimmed_minimap_opacity,
            )
        } else {
            1.0
        };
        let rect = context.view_rect_to_screen(jellyflow::minimap_node_display_rect(&node));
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
        let snapped_view = ViewRect::new(
            ViewPoint::new(rect.left(), rect.top()),
            ViewSize::new(rect.width(), rect.height()),
        );
        if let Some(bar) = style.accent_bar
            && let Some(strip) =
                jellyflow::minimap_accent_bar_rect(snapped_view, radius, border.is_some())
        {
            let strip = Rect::from_min_size(
                pos2(strip.origin.x, strip.origin.y),
                vec2(strip.size.width, strip.size.height),
            );
            tess.tessellate_rect(
                &egui::epaint::RectShape::filled(
                    strip,
                    radius.min(strip.height() * 0.5),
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
    if let Some(lens) = scene.clamped_lens_rect_inset(context.projection.panel_rect, 2.0) {
        let lens = context.view_rect_to_screen(lens);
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
