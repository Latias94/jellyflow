use super::*;
use jellyflow_mindmap::{ColorPalette, ResolvedNodeTheme, ThemeColor, ThemeGridKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Preset {
    Study,
    Organic,
    Balanced,
    OrgChart,
    Midnight,
    Radial,
}

impl Preset {
    pub(crate) const ALL: [Self; 6] = [
        Self::Organic,
        Self::Balanced,
        Self::Radial,
        Self::OrgChart,
        Self::Midnight,
        Self::Study,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Study => "Study Cards",
            Self::Organic => "Organic Underline",
            Self::Balanced => "Balanced Rainbow",
            Self::OrgChart => "Org Chart",
            Self::Midnight => "Midnight Dark",
            Self::Radial => "Radial Bloom",
        }
    }

    pub(super) fn theme(self) -> MindmapTheme {
        match self {
            Self::Study => MindmapTheme::structured_study(),
            Self::Organic => MindmapTheme::organic_underline_light(),
            Self::Balanced => MindmapTheme::balanced_rainbow(),
            Self::OrgChart => MindmapTheme::org_chart_clean(),
            Self::Midnight => MindmapTheme::organic_underline_dark(),
            Self::Radial => MindmapTheme::radial_bloom_dark(),
        }
    }
}

pub(super) fn color(c: ThemeColor) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r, c.g, c.b, c.a)
}

pub(super) fn apply_palette(appearance: &mut CanvasAppearance, palette: &ColorPalette) {
    let surface = palette.surface;
    appearance.grid = match surface.grid_kind {
        ThemeGridKind::Dots => GridStyle::Dots,
        ThemeGridKind::Lines => GridStyle::Lines,
        _ => GridStyle::None,
    };
    appearance.theme = canvas_theme(palette);
    appearance.minimap_style = if surface.dark {
        CanvasTheme::floating_minimap_dark()
    } else {
        CanvasTheme::floating_minimap_light()
    }
    .with_size(ViewSize::new(160.0, 102.0));
}

pub(crate) fn canvas_theme(palette: &ColorPalette) -> CanvasTheme {
    let surface = palette.surface;
    let mut theme = if surface.dark {
        CanvasTheme::dark()
    } else {
        CanvasTheme::light()
    };
    theme.background = color(surface.background);
    theme.grid = color(surface.grid_color);
    theme.grid_major = theme.grid;
    theme.text = color(palette.text_primary);
    theme.surface = color(palette.card_surface);
    theme.structural = color(palette.neutral_trunk);
    theme.reference = color(palette.reference_edge);
    theme.accent = color(palette.accent);
    theme
}

/// Measure title-only topics in canvas units, independent of camera zoom.
pub(crate) fn topic_size(
    painter: &egui::Painter,
    title: &str,
    style: ResolvedNodeTheme,
    has_children: bool,
) -> CanvasSize {
    let text = painter.layout(
        title.to_owned(),
        FontId::proportional(style.font_size_px),
        Color32::WHITE,
        230.0,
    );
    // Give foldable topics room for the wider collapsed badge at their resting size.
    let badge = if has_children { 30.0 } else { 0.0 };
    CanvasSize::new(
        (text.size().x + badge + 2.0 * style.padding_x_px + 8.0).ceil(),
        (text.size().y + 2.0 * style.padding_y_px).ceil(),
    )
}

/// Predict the resting full-size text layout before committing a document edit.
pub(super) fn measure_card(
    painter: &egui::Painter,
    node: &Node<StudyCard>,
    style: ResolvedNodeTheme,
    geometry: &LayoutGeometry,
) -> CanvasSize {
    let sizing = node.sizing;
    let size = sizing.resolve(
        geometry.node_sizes.get(&node.id).copied(),
        geometry.default_node_size,
    );
    if sizing.height.fixed_value().is_some() {
        return size;
    }
    let text_height = |text: &str, font: f32, width: f32| {
        painter
            .layout(
                text.to_owned(),
                FontId::proportional(font),
                Color32::WHITE,
                width.max(1.),
            )
            .size()
            .y
    };
    let card = &node.data;
    let width = size.width - 2. * style.padding_x_px;
    let mut height = 2. * style.padding_y_px;
    if style.shape == NodeShape::Card {
        // Match the frame border, accent stripe, title/citation row and inset excerpt.
        let content = (width - 2.).max(40.);
        height += 2. + 3.5 + 4. + text_height(&card.title, style.font_size_px, content);
        if !card.citation.is_empty() {
            height += text_height(&card.citation, 9., content);
        }
        if !card.excerpt.is_empty() {
            height += 3. + 12. + text_height(&card.excerpt, 10.5, content - 12.);
        }
        let spacing = painter.ctx().global_style().spacing.clone();
        let mut rows = 1;
        let mut used = 0.;
        for tag in &card.tags {
            let label =
                painter.layout_no_wrap(format!("#{tag}"), FontId::proportional(9.), Color32::WHITE);
            let button = label.size().x + 2. * spacing.button_padding.x;
            if used + button > content {
                rows += 1;
                used = 0.;
            }
            used += button + spacing.item_spacing.x;
        }
        height +=
            4. + rows as f32 * spacing.interact_size.y + (rows + 5) as f32 * spacing.item_spacing.y;
    } else {
        // Reserve the fold control even when merging the first children into a leaf.
        height += text_height(&card.title, style.font_size_px, width - 20.);
    }
    sizing.resolve(
        Some(CanvasSize::new(size.width, height.ceil())),
        geometry.default_node_size,
    )
}

pub(super) fn paint_flat_card(
    painter: &egui::Painter,
    rect: Rect,
    lod: NodeLod,
    accent: Color32,
    highlighted: bool,
    underline: Option<f32>,
) {
    if lod == NodeLod::Overview {
        let height = rect.height().clamp(3.0, 8.0);
        let bar = Rect::from_center_size(rect.center(), vec2(rect.width().max(6.0), height));
        painter.rect_filled(
            bar,
            4,
            accent.gamma_multiply(if highlighted { 1.0 } else { 0.78 }),
        );
    }
    if highlighted {
        painter.rect_filled(rect, 3, accent.gamma_multiply(0.16));
        let marker = Rect::from_min_size(rect.min, vec2(2.5, rect.height().max(4.0)));
        painter.rect_filled(marker, 1, accent);
    }
    if let Some(width) = underline {
        painter.line_segment(
            [rect.left_bottom(), rect.right_bottom()],
            Stroke::new(width, accent),
        );
    }
}

pub(crate) fn node_style(
    cache: &RefCell<BranchPaletteCache>,
    theme: &MindmapTheme,
    store: &StudyStore,
    id: NodeId,
    active_layout: BranchLayoutMode,
) -> ResolvedNodeTheme {
    theme
        .resolve_node_style_in_layout(store, &mut cache.borrow_mut(), id, Some(active_layout))
        .0
}

pub(super) fn edge_style(
    cache: &RefCell<BranchPaletteCache>,
    theme: &MindmapTheme,
    store: &StudyStore,
    target: EdgeStyleTarget,
) -> EdgeStyle {
    let index = |branch: Option<NodeId>| branch.and_then(|id| cache.borrow_mut().index(store, id));
    let style = EdgeStyle::default();
    match target {
        EdgeStyleTarget::SharedTrunk { .. } => style.with_color(color(theme.palette.neutral_trunk)),
        EdgeStyleTarget::Edge {
            root_branch,
            branch_depth,
            ..
        } if target.is_derived_structural() => {
            let edge =
                theme.resolve_edge_style(branch_depth, index(root_branch).unwrap_or_default());
            let style = style.with_gradient(color(edge.start_color), color(edge.end_color));
            if edge.is_tapered {
                style.with_taper(edge.start_width_px, edge.end_width_px)
            } else {
                style.with_width(edge.start_width_px)
            }
        }
        EdgeStyleTarget::SummaryBracket {
            root_branch,
            branch_depth,
            ..
        } => {
            let summary = theme.resolve_summary_style(branch_depth, index(root_branch));
            style
                .with_color(color(summary.stroke_color))
                .with_width(summary.stroke_width_px)
        }
        EdgeStyleTarget::Edge {
            kind: EdgeKind::Reference,
            ..
        } => {
            let style = style
                .with_color(color(theme.palette.reference_edge))
                .with_width(1.9);
            if theme.skeleton.reference_dashed {
                style.with_dash(6.0, 5.0)
            } else {
                style.with_solid()
            }
        }
        _ => style,
    }
}
