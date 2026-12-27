use std::sync::LazyLock;

use gpui_kit::{Hsla, rgba};
use jellyflow::{BranchLayoutMode, NodeId};
use jellyflow_gpui_kit::{CanvasAppearance, CanvasTheme, EdgeStyle, EdgeStyleTarget};
use jellyflow_mindmap::{MindmapTheme, ResolvedNodeTheme, ThemeColor};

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
        CanvasAppearance::default()
            // Compact cards size themselves so centered underline strokes can cross their bounds.
            .with_lock_simplified_lod_size(false)
            // Keep the core structural emphasis scale across all six presets.
            .with_edge_emphasis(jellyflow::EdgeEmphasisMode::Default)
            .with_comfortable_hit_targets()
            .with_theme(CanvasTheme::from_palette(&self.theme.to_canvas_palette()))
            .with_background(self.theme.to_canvas_background())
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
    let mut cache = store.palette.borrow_mut();
    let mut style = theme
        .resolve_node_style_in_layout(store, &mut cache, id, layout)
        .0;
    // Chapter membership is spatial. Only the frame participates in branch ordering.
    if theme.skeleton.branch.color_mode == jellyflow_mindmap::BranchColorMode::RainbowByRootBranch
        && let Some(node) = store.graph().nodes.get(&id)
        && node.branch_parent.is_none()
        && let Some(parent) = node.container
    {
        style.accent = theme
            .resolve_node_style_in_layout(store, &mut cache, parent, layout)
            .0
            .accent;
    }
    style
}

pub fn edge_style(
    store: &StudyStore,
    theme: &MindmapTheme,
    target: EdgeStyleTarget<'_>,
) -> EdgeStyle {
    // Study Cards connects the hub to chapter cards with labeled links instead.
    if let EdgeStyleTarget::Edge { item, .. } = target
        && target.is_derived_structural()
        && theme.skeleton.branch.color_mode == jellyflow_mindmap::BranchColorMode::ByDepth
        && store
            .graph()
            .nodes
            .get(&item.target)
            .is_some_and(|n| n.is_container)
    {
        return EdgeStyle::default().with_opacity(0.);
    }
    theme
        .to_edge_style_with_index(target, 2., |id| store.palette.borrow_mut().index(store, id))
        .map_color(color)
}
