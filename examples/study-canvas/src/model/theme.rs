use std::sync::LazyLock;

use gpui_kit::{Hsla, rgba};
use jellyflow::{BranchLayoutMode, NodeId};
use jellyflow_gpui_kit::{CanvasAppearance, CanvasTheme, EdgeStyle, EdgeStyleTarget, GridStyle};
use jellyflow_mindmap::{MindmapTheme, ResolvedNodeTheme, ThemeColor, ThemeGridKind};

use super::StudyStore;

#[derive(Clone)]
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
        let mut appearance = CanvasAppearance::default().with_comfortable_hit_targets();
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

pub fn node_style(
    store: &StudyStore,
    theme: &MindmapTheme,
    id: NodeId,
    layout: Option<BranchLayoutMode>,
) -> ResolvedNodeTheme {
    theme
        .resolve_node_style_in_layout(store, &mut store.palette.borrow_mut(), id, layout)
        .0
}

pub fn edge_style(store: &StudyStore, theme: &MindmapTheme, target: &EdgeStyleTarget) -> EdgeStyle {
    let index =
        |branch: Option<NodeId>| branch.and_then(|id| store.palette.borrow_mut().index(store, id));
    let dark = theme.palette.surface.dark;
    let style = EdgeStyle::default();
    match *target {
        EdgeStyleTarget::SharedTrunk { .. } => style.with_color(color(theme.palette.neutral_trunk)),
        EdgeStyleTarget::Edge {
            target: dst,
            branch_depth,
            root_branch,
            ..
        } if target.is_derived_structural() => {
            // In Study Cards mode, sweeping labeled links connect the hub directly to cluster cards.
            if theme.skeleton.branch.color_mode == jellyflow_mindmap::BranchColorMode::ByDepth
                && store
                    .graph()
                    .nodes
                    .get(&dst)
                    .is_some_and(|n| n.is_container)
            {
                return style
                    .with_color(gpui_kit::hsla(0.0, 0.0, 0.0, 0.0))
                    .with_width(0.0);
            }
            let edge =
                theme.resolve_edge_style(branch_depth, index(root_branch).unwrap_or_default());
            let style = style.with_color(color(edge.start_color));
            if edge.is_tapered {
                style.with_taper(edge.start_width_px, edge.end_width_px)
            } else {
                style.with_width(edge.start_width_px)
            }
        }
        EdgeStyleTarget::Edge {
            target: dst,
            kind: jellyflow::EdgeKind::Reference,
            ..
        } => {
            if let Some(node) = store.graph().nodes.get(&dst) {
                let mut stroke = node.data.accent.stripe(dark);
                stroke.a = if dark { 0.72 } else { 0.62 };
                style.with_color(stroke).with_width(1.65).with_solid()
            } else {
                style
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
