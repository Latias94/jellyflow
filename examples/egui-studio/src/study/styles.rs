use super::*;
use jellyflow_mindmap::{
    ColorPalette, ResolvedNodeTheme, ThemeColor, ThemeGridKind, document_root_branch_index,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Preset {
    Study,
    Organic,
    Balanced,
    OrgChart,
    Midnight,
    Radial,
}

impl Preset {
    pub(super) const ALL: [Self; 6] = [
        Self::Study,
        Self::Organic,
        Self::Balanced,
        Self::OrgChart,
        Self::Midnight,
        Self::Radial,
    ];

    pub(super) fn label(self) -> &'static str {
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
    appearance.theme = theme;
}

pub(super) fn branch_position(store: &StudyStore, id: NodeId) -> (u16, Option<usize>) {
    let nodes = &store.graph().nodes;
    let mut depth = 0u16;
    let mut branch = None;
    let mut current = id;
    while let Some(parent) = nodes[&current].hierarchy_parent() {
        depth = depth.saturating_add(1);
        branch = Some(current);
        current = parent;
    }
    let index = branch.and_then(|root| document_root_branch_index(store, root));
    (depth, index)
}

pub(super) fn node_style(
    theme: &MindmapTheme,
    store: &StudyStore,
    id: NodeId,
) -> ResolvedNodeTheme {
    let (depth, index) = branch_position(store, id);
    if store.graph().nodes[&id].branch_summary.is_some() {
        theme.resolve_summary_style(depth, index).node
    } else {
        theme.resolve_node_style(depth, index)
    }
}

pub(super) fn edge_style(
    theme: &MindmapTheme,
    store: &StudyStore,
    target: EdgeStyleTarget,
) -> EdgeStyle {
    let index =
        |branch: Option<NodeId>| branch.and_then(|id| document_root_branch_index(store, id));
    let style = EdgeStyle::default();
    match target {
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
