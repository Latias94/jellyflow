use std::sync::LazyLock;

use gpui_kit::{Hsla, rgba};
use jellyflow::NodeId;
use jellyflow_gpui_kit::{CanvasAppearance, CanvasTheme, EdgeStyle, EdgeStyleTarget, GridStyle};
use jellyflow_mindmap::{MindmapTheme, ResolvedNodeTheme, ThemeColor, ThemeGridKind};

use super::StudyStore;

pub struct StudyPreset {
    pub slug: &'static str,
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
                    slug: "study",
                    label: "Study Cards",
                    theme: MindmapTheme::structured_study(),
                },
                StudyPreset {
                    slug: "organic",
                    label: "Organic Underline",
                    theme: MindmapTheme::organic_underline_light(),
                },
                StudyPreset {
                    slug: "balanced",
                    label: "Balanced Rainbow",
                    theme: MindmapTheme::balanced_rainbow(),
                },
                StudyPreset {
                    slug: "org",
                    label: "Org Chart",
                    theme: MindmapTheme::org_chart_clean(),
                },
                StudyPreset {
                    slug: "midnight",
                    label: "Midnight Dark",
                    theme: MindmapTheme::organic_underline_dark(),
                },
                StudyPreset {
                    slug: "radial",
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

pub fn node_style(store: &StudyStore, theme: &MindmapTheme, id: NodeId) -> ResolvedNodeTheme {
    super::shared::card_style(&store.palette, store, theme, id).0
}

pub fn edge_style(store: &StudyStore, theme: &MindmapTheme, target: &EdgeStyleTarget) -> EdgeStyle {
    let index = |branch: Option<NodeId>| {
        branch.and_then(|id| super::shared::palette_index(&store.palette, store, id))
    };
    let style = EdgeStyle::default();
    match *target {
        EdgeStyleTarget::Edge {
            branch_depth,
            root_branch,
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
