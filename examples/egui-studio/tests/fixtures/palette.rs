{
    use jellyflow::*;
    use jellyflow_egui::{CanvasTheme, CanvasAppearance};
    let mut theme = CanvasTheme::dark();
    theme.surface.border = egui::Color32::from_rgba_premultiplied(36, 12, 18, 127);
    theme.edges.attach = egui::Color32::from_rgba_premultiplied(36, 12, 18, 127);
    theme.labels.text = egui::Color32::from_rgba_premultiplied(36, 12, 18, 127);
    theme.interaction.lasso_stroke = egui::Color32::from_rgba_premultiplied(36, 12, 18, 127);
    theme.drop.external_fill = egui::Color32::from_rgba_premultiplied(36, 12, 18, 127);
    theme.minimap.node_selected = egui::Color32::from_rgba_premultiplied(36, 12, 18, 127);
    let mut appearance = CanvasAppearance::default().with_theme(theme)
        .with_background(CanvasBackground::legacy_dots(28.0).with_fade_at_low_zoom(false))
        .with_edge_emphasis(EdgeEmphasisMode::Custom(EdgeEmphasisScale { selected: 1.45, hovered: 1.25, attach_target: 1.65, dimmed: 0.9, emphasized: 1.15, cut_or_splice: 1.55, structural: 2.0 }))
        .with_edge_width(2.0)
        .with_minimap_style(CanvasTheme::floating_minimap_dark());
    appearance.minimap_show_edges = false;
    appearance.minimap_max_edges = Some(42);
    appearance.hull_style = Some(ContainerHullStyle { fill: Some(egui::Color32::from_rgba_premultiplied(36, 12, 18, 127)), stroke: None, stroke_width: 1.5, dash: Some([9.0, 6.0]) });
    appearance
}
