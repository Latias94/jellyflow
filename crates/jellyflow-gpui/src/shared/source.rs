//! Unstyled canvas palette and visual configuration.

use super::CanvasTheme;
use crate::backend::Hsla;
use jellyflow::{
    ContainerHullStyle, DropPreviewStyle, EdgeEmphasisMode, MinHitSizes, OffscreenIndicatorStyle,
    ViewSize,
};

pub use jellyflow::{BackgroundPattern, CanvasChromeStyle, DropPreviewLabels, MiniMapPlacement};

pub use jellyflow::{BackgroundVignette, CanvasBackground};
pub type MiniMapShadow = jellyflow::MiniMapShadow<Hsla>;
pub type MiniMapStyle = jellyflow::MiniMapStyle<Hsla>;

/// Visual chrome configuration for [`crate::FlowCanvas`].
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct CanvasAppearance {
    pub lock_simplified_lod_size: bool,
    pub ui_scale: Option<f32>,
    pub theme: CanvasTheme,
    pub background: CanvasBackground,
    /// Render built-in labels when the host has not installed a label renderer.
    pub default_edge_labels: bool,
    pub chrome: CanvasChromeStyle,
    /// Visuals only. Configure panel geometry through SceneSettings::minimap.
    pub minimap_style: MiniMapStyle,
    /// Localized captions for the built-in drop preview badges and detach pills.
    pub drop_preview_labels: DropPreviewLabels,
    pub edge_emphasis: EdgeEmphasisMode,
    /// Optional default paint for containers with a computed rounded hull.
    pub hull_style: Option<ContainerHullStyle<Hsla>>,
    pub indicator_style: OffscreenIndicatorStyle,
    pub drop_preview: DropPreviewStyle,
    /// Include edge traversal in the minimap scene.
    pub minimap_show_edges: bool,
    /// Base edge stroke width in screen pixels at zoom 1.0.
    pub edge_width: f32,
    /// Minimum logical size for labels, foreground adornments and host parts.
    /// Defaults to zero. Expansion affects picking only, including drop targeting.
    pub min_hit_sizes: MinHitSizes,
    /// Safe-area margin for selection and node hover chrome in logical pixels.
    /// Chrome paints in selection, node, edge order, with the last overlay on top.
    pub overlay_margin_px: f32,
    /// Maximum number of edges drawn inside the minimap panel.
    pub minimap_max_edges: Option<usize>,
}

impl Default for CanvasAppearance {
    fn default() -> Self {
        Self {
            theme: CanvasTheme::default(),
            lock_simplified_lod_size: true,
            ui_scale: None,
            background: CanvasBackground::legacy_dots(28.),
            default_edge_labels: true,
            chrome: CanvasChromeStyle::gpui_defaults(),
            minimap_style: MiniMapStyle::gpui_defaults(),
            drop_preview_labels: DropPreviewLabels::default(),
            edge_emphasis: Default::default(),
            hull_style: None,
            indicator_style: Default::default(),
            drop_preview: DropPreviewStyle::gpui_defaults(),
            minimap_show_edges: true,
            edge_width: 2.0,
            min_hit_sizes: MinHitSizes::ZERO,
            overlay_margin_px: 6.,
            minimap_max_edges: Some(300),
        }
    }
}

impl CanvasAppearance {
    #[must_use]
    pub const fn with_default_edge_labels(mut self, enabled: bool) -> Self {
        self.default_edge_labels = enabled;
        self
    }

    #[must_use]
    pub const fn with_lock_simplified_lod_size(mut self, lock: bool) -> Self {
        self.lock_simplified_lod_size = lock;
        self
    }

    #[must_use]
    pub fn with_ui_scale(mut self, scale: impl Into<Option<f32>>) -> Self {
        self.ui_scale = scale.into();
        self
    }

    pub(super) fn resolved_ui_scale(&self, window: &crate::backend::Window) -> f32 {
        self.ui_scale
            .filter(|s| s.is_finite() && *s > 0.)
            .unwrap_or_else(|| (window.rem_size().as_f32() / 16.).clamp(0.75, 2.5))
    }

    #[must_use]
    pub const fn with_min_hit_size(mut self, size: ViewSize) -> Self {
        self.min_hit_sizes = MinHitSizes::uniform(size);
        self
    }

    /// Set a 28 × 28 logical-pixel minimum hit area for labels, foreground adornments, and host parts.
    #[must_use]
    pub const fn with_comfortable_hit_targets(self) -> Self {
        self.with_min_hit_size(ViewSize::new(28.0, 28.0))
    }

    #[must_use]
    pub const fn with_overlay_margin_px(mut self, margin: f32) -> Self {
        self.overlay_margin_px = margin;
        self
    }

    #[must_use]
    pub const fn with_background(mut self, background: CanvasBackground) -> Self {
        self.background = background;
        self
    }

    #[must_use]
    pub const fn with_chrome(mut self, chrome: CanvasChromeStyle) -> Self {
        self.chrome = chrome;
        self
    }

    #[must_use]
    pub const fn with_minimap_style(mut self, style: MiniMapStyle) -> Self {
        self.minimap_style = style;
        self
    }

    #[must_use]
    pub const fn with_drop_preview_labels(mut self, labels: DropPreviewLabels) -> Self {
        self.drop_preview_labels = labels;
        self
    }

    #[must_use]
    pub fn with_theme(mut self, theme: CanvasTheme) -> Self {
        self.theme = theme;
        self
    }

    #[must_use]
    pub const fn with_edge_width(mut self, width_px: f32) -> Self {
        self.edge_width = width_px;
        self
    }

    #[must_use]
    pub fn with_edge_emphasis(mut self, value: EdgeEmphasisMode) -> Self {
        self.edge_emphasis = value;
        self
    }

    #[must_use]
    pub fn with_drop_preview(mut self, value: DropPreviewStyle) -> Self {
        self.drop_preview = value;
        self
    }

    #[must_use]
    pub fn with_min_hit_sizes(mut self, value: MinHitSizes) -> Self {
        self.min_hit_sizes = value;
        self
    }

    #[must_use]
    pub fn with_indicator_style(mut self, value: OffscreenIndicatorStyle) -> Self {
        self.indicator_style = value;
        self
    }

    #[must_use]
    pub fn with_hull_style(mut self, value: ContainerHullStyle<Hsla>) -> Self {
        self.hull_style = Some(value);
        self
    }

    #[must_use]
    pub fn with_minimap_show_edges(mut self, value: bool) -> Self {
        self.minimap_show_edges = value;
        self
    }
}
