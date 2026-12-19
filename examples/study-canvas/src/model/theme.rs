use std::sync::LazyLock;

use gpui_kit::{Hsla, rgba};
use jellyflow::{BranchAttachment, GraphSource, NodeId};
use jellyflow_gpui_kit::{CanvasAppearance, CanvasTheme, EdgeStyle, EdgeStyleTarget, GridStyle};
use jellyflow_mindmap::{
    MindmapTheme, NodeShape, ResolvedNodeTheme, ThemeColor, ThemeGridKind,
    document_root_branch_index,
};

use super::StudyStore;

pub struct StudyPreset {
    pub label: &'static str,
    pub theme: MindmapTheme,
}

impl StudyPreset {
    pub fn study_cards() -> &'static Self {
        &Self::all()[0]
    }

    pub fn midnight_dark() -> &'static Self {
        &Self::all()[4]
    }

    pub fn all() -> &'static [Self] {
        static PRESETS: LazyLock<[StudyPreset; 6]> = LazyLock::new(|| {
            [
                StudyPreset {
                    label: "Study Cards",
                    theme: MindmapTheme::structured_study(),
                },
                StudyPreset {
                    label: "Organic Underline",
                    theme: MindmapTheme::organic_underline_light(),
                },
                StudyPreset {
                    label: "Balanced Rainbow",
                    theme: MindmapTheme::balanced_rainbow(),
                },
                StudyPreset {
                    label: "Org Chart",
                    theme: MindmapTheme::org_chart_clean(),
                },
                StudyPreset {
                    label: "Midnight Dark",
                    theme: MindmapTheme::organic_underline_dark(),
                },
                StudyPreset {
                    label: "Radial Bloom",
                    theme: MindmapTheme::radial_bloom_dark(),
                },
            ]
        });
        PRESETS.as_slice()
    }

    pub fn appearance(&self) -> CanvasAppearance {
        let palette = &self.theme.palette;
        let surface = palette.surface;
        let mut appearance = CanvasAppearance::default();
        appearance.theme = if surface.dark {
            CanvasTheme::dark()
        } else {
            CanvasTheme::light()
        };
        appearance.theme.background = color(surface.background);
        appearance.theme.grid = color(surface.grid_color);
        appearance.theme.grid_major = color(surface.grid_color);
        appearance.theme.edge_structural = color(palette.neutral_trunk);
        appearance.theme.edge_reference = color(palette.reference_edge);
        appearance.grid = match surface.grid_kind {
            ThemeGridKind::Dots => GridStyle::Dots,
            ThemeGridKind::Lines => GridStyle::Lines,
            _ => GridStyle::None,
        };
        appearance
    }
}

pub fn color(value: ThemeColor) -> Hsla {
    rgba(u32::from_be_bytes([value.r, value.g, value.b, value.a])).into()
}

pub fn node_style(store: &impl GraphSource, theme: &MindmapTheme, id: NodeId) -> ResolvedNodeTheme {
    // Walk the document hierarchy, including summary owners, even when focus hides ancestors.
    let mut depth = 0_u16;
    let mut root_branch = None;
    let mut attachment = None;
    let mut current = id;
    while let Some(node) = store.node(current) {
        attachment =
            attachment.or_else(|| node.branch_connector.and_then(|style| style.attachment));
        let Some(parent) = node.hierarchy_parent() else {
            break;
        };
        depth = depth.saturating_add(1);
        root_branch = Some(current);
        current = parent;
    }
    let index = root_branch.and_then(|branch| document_root_branch_index(store, branch));
    if store
        .node(id)
        .is_some_and(|node| node.branch_summary.is_some())
    {
        return theme.resolve_summary_style(depth, index).node;
    }
    let mut style = theme.resolve_node_style(depth, index);
    // A branch override can put an underline beneath an otherwise opaque study card.
    if let Some(BranchAttachment::BottomUnderline { min_depth, .. }) = attachment
        && depth >= min_depth
    {
        style.shape = NodeShape::Underline;
        style.underlined = true;
        style.fill = style.fill.with_alpha(0);
        style.border = style.border.with_alpha(0);
        style.border_width_px = 0.;
        style.radius_px = 0.;
    }
    style
}

pub fn edge_style(store: &StudyStore, theme: &MindmapTheme, target: &EdgeStyleTarget) -> EdgeStyle {
    let index =
        |branch: Option<NodeId>| branch.and_then(|id| document_root_branch_index(store, id));
    let style = EdgeStyle::default();
    match *target {
        EdgeStyleTarget::Edge {
            branch_depth,
            root_branch,
            marked_for_cut: false,
            ..
        } if target.is_derived_structural() => {
            let edge =
                theme.resolve_edge_style(branch_depth, index(root_branch).unwrap_or_default());
            let style = style.with_color(color(edge.start_color));
            if edge.is_tapered {
                style.with_taper(edge.start_width_px, edge.end_width_px)
            } else {
                style.with_width(edge.start_width_px)
            }
        }
        EdgeStyleTarget::SummaryBracket {
            branch_depth,
            root_branch,
            ..
        } => {
            let bracket = theme.resolve_summary_style(branch_depth, index(root_branch));
            style
                .with_color(color(bracket.stroke_color))
                .with_width(bracket.stroke_width_px)
        }
        _ => style,
    }
}
