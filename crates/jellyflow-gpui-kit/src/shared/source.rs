//! Unstyled canvas palette and visual configuration.

use crate::backend::{Hsla, hsla};
use jellyflow::{ViewInsets, ViewSize};

pub use jellyflow::{
    BackgroundPattern, CanvasChromeStyle, DropPreviewLabels, GridStyle, MiniMapPlacement,
};

pub type BackgroundVignette = jellyflow::BackgroundVignette<Hsla>;
pub type CanvasBackground = jellyflow::CanvasBackground<Hsla>;
pub type MiniMapShadow = jellyflow::MiniMapShadow<Hsla>;
pub type MiniMapStyle = jellyflow::MiniMapStyle<Hsla>;

/// Semantic color and stroke palette used by [`crate::FlowCanvas`] vector layers.
///
/// Applications can customize the palette with their native theme colors.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct CanvasTheme {
    pub background: Hsla,
    pub grid: Hsla,
    pub grid_major: Hsla,
    pub edge_structural: Hsla,
    pub edge_flow: Hsla,
    pub edge_reference: Hsla,
    pub edge_proxied: Hsla,
    pub edge_hover: Hsla,
    pub edge_selected: Hsla,
    pub edge_label_bg: Hsla,
    pub edge_label_border: Hsla,
    pub edge_label_text: Hsla,
    pub connection_valid: Hsla,
    pub connection_invalid: Hsla,
    pub guide: Hsla,
    pub marquee_fill: Hsla,
    pub marquee_stroke: Hsla,
    pub lasso_fill: Hsla,
    pub lasso_stroke: Hsla,
    pub drop_insert: Hsla,
    pub drop_attach: Hsla,
    pub drop_merge_fill: Hsla,
    pub drop_merge_stroke: Hsla,
    pub drop_container_fill: Hsla,
    pub drop_container_stroke: Hsla,
    pub drop_splice: Hsla,
    pub cut_line: Hsla,
    pub cut_edge: Hsla,
    pub handle_fill: Hsla,
    pub handle_stroke: Hsla,
    pub minimap_bg: Hsla,
    pub minimap_border: Hsla,
    pub minimap_container: Hsla,
    pub minimap_node: Hsla,
    pub minimap_node_selected: Hsla,
    pub minimap_edge: Hsla,
    pub minimap_viewport_fill: Hsla,
    pub minimap_viewport_stroke: Hsla,
}

impl CanvasTheme {
    /// Opaque semantic ink with AAA contrast on white surfaces.
    #[must_use]
    pub fn high_contrast_light() -> Self {
        Self::high_contrast(false)
    }

    /// Opaque semantic ink with AAA contrast on black surfaces.
    #[must_use]
    pub fn high_contrast_dark() -> Self {
        Self::high_contrast(true)
    }

    #[must_use]
    pub fn high_contrast_for_window_appearance(
        appearance: crate::backend::WindowAppearance,
    ) -> Self {
        use crate::backend::WindowAppearance::*;
        match appearance {
            Dark | VibrantDark => Self::high_contrast_dark(),
            Light | VibrantLight => Self::high_contrast_light(),
        }
    }

    fn high_contrast(dark: bool) -> Self {
        let ink = |light, night| Hsla::from(crate::backend::rgb(if dark { night } else { light }));
        let surface = ink(0xffffff, 0x000000);
        let text = ink(0x000000, 0xffffff);
        let accent = ink(0x003e99, 0x68dcff);
        let valid = ink(0x005032, 0x5fffa4);
        let invalid = ink(0x881b00, 0xffb477);
        let cut = ink(0x90002f, 0xff94b4);
        let reference = ink(0x502079, 0xdbb2ff);
        let fill = |color| Hsla { a: 0.12, ..color };
        Self {
            background: surface,
            grid: Hsla { a: 0.12, ..text },
            grid_major: Hsla { a: 0.23, ..text },
            edge_structural: text,
            edge_flow: ink(0x173465, 0xa9caff),
            edge_reference: reference,
            edge_proxied: ink(0x663600, 0xffdc75),
            edge_hover: accent,
            edge_selected: accent,
            edge_label_bg: surface,
            edge_label_border: text,
            edge_label_text: text,
            connection_valid: valid,
            connection_invalid: invalid,
            guide: accent,
            marquee_fill: fill(accent),
            marquee_stroke: accent,
            lasso_fill: fill(reference),
            lasso_stroke: reference,
            drop_insert: accent,
            drop_attach: valid,
            drop_merge_fill: fill(valid),
            drop_merge_stroke: valid,
            drop_container_fill: fill(accent),
            drop_container_stroke: accent,
            drop_splice: valid,
            cut_line: cut,
            cut_edge: cut,
            handle_fill: surface,
            handle_stroke: accent,
            minimap_bg: surface,
            minimap_border: text,
            minimap_container: fill(text),
            minimap_node: text,
            minimap_node_selected: accent,
            minimap_edge: reference,
            minimap_viewport_fill: fill(accent),
            minimap_viewport_stroke: accent,
        }
    }

    /// Clean daylight study palette tuned for reading & mindmap annotation.
    #[must_use]
    pub fn light() -> Self {
        Self {
            background: hsla(0.11, 0.16, 0.968, 1.0),
            grid: hsla(0.11, 0.09, 0.78, 0.44),
            grid_major: hsla(0.11, 0.10, 0.66, 0.56),
            edge_structural: hsla(0.57, 0.14, 0.43, 0.92),
            edge_flow: hsla(0.58, 0.24, 0.44, 0.92),
            edge_reference: hsla(0.75, 0.42, 0.50, 0.88),
            edge_proxied: hsla(0.08, 0.68, 0.48, 0.92),
            edge_hover: hsla(0.57, 0.76, 0.46, 1.0),
            edge_selected: hsla(0.57, 0.82, 0.43, 1.0),
            edge_label_bg: hsla(0.0, 0.0, 1.0, 0.96),
            edge_label_border: hsla(0.11, 0.10, 0.84, 0.95),
            edge_label_text: hsla(0.59, 0.20, 0.18, 1.0),
            connection_valid: hsla(0.42, 0.68, 0.38, 0.95),
            connection_invalid: hsla(0.02, 0.68, 0.48, 0.92),
            guide: hsla(0.57, 0.80, 0.48, 0.76),
            marquee_fill: hsla(0.57, 0.80, 0.50, 0.11),
            marquee_stroke: hsla(0.57, 0.80, 0.44, 0.84),
            lasso_fill: hsla(0.75, 0.68, 0.54, 0.11),
            lasso_stroke: hsla(0.75, 0.68, 0.48, 0.88),
            drop_insert: hsla(0.57, 0.86, 0.45, 0.96),
            drop_attach: hsla(0.42, 0.74, 0.38, 0.96),
            drop_merge_fill: hsla(0.10, 0.88, 0.52, 0.16),
            drop_merge_stroke: hsla(0.10, 0.84, 0.45, 0.96),
            drop_container_fill: hsla(0.57, 0.68, 0.52, 0.09),
            drop_container_stroke: hsla(0.57, 0.74, 0.45, 0.86),
            drop_splice: hsla(0.44, 0.82, 0.40, 0.96),
            cut_line: hsla(0.99, 0.84, 0.52, 0.96),
            cut_edge: hsla(0.99, 0.86, 0.50, 1.0),
            handle_fill: hsla(0.0, 0.0, 1.0, 1.0),
            handle_stroke: hsla(0.57, 0.82, 0.43, 1.0),
            minimap_bg: hsla(0.0, 0.0, 1.0, 0.95),
            minimap_border: hsla(0.11, 0.10, 0.85, 0.95),
            minimap_container: hsla(0.57, 0.24, 0.86, 0.62),
            minimap_node: hsla(0.58, 0.18, 0.66, 0.90),
            minimap_node_selected: hsla(0.57, 0.82, 0.45, 1.0),
            minimap_edge: hsla(0.58, 0.14, 0.64, 0.52),
            minimap_viewport_fill: hsla(0.57, 0.80, 0.48, 0.09),
            minimap_viewport_stroke: hsla(0.57, 0.80, 0.44, 0.82),
        }
    }

    /// Low-glare obsidian dark canvas palette for extended study or shader-graph sessions.
    #[must_use]
    pub fn dark() -> Self {
        Self {
            background: hsla(0.61, 0.15, 0.084, 1.0),
            grid: hsla(0.61, 0.14, 0.23, 0.48),
            grid_major: hsla(0.61, 0.16, 0.34, 0.62),
            edge_structural: hsla(0.58, 0.20, 0.60, 0.90),
            edge_flow: hsla(0.57, 0.34, 0.64, 0.92),
            edge_reference: hsla(0.76, 0.64, 0.70, 0.90),
            edge_proxied: hsla(0.09, 0.80, 0.62, 0.92),
            edge_hover: hsla(0.57, 0.88, 0.68, 1.0),
            edge_selected: hsla(0.57, 0.90, 0.64, 1.0),
            edge_label_bg: hsla(0.61, 0.15, 0.135, 0.96),
            edge_label_border: hsla(0.61, 0.14, 0.27, 0.95),
            edge_label_text: hsla(0.60, 0.18, 0.93, 1.0),
            connection_valid: hsla(0.42, 0.70, 0.56, 0.95),
            connection_invalid: hsla(0.02, 0.76, 0.62, 0.95),
            guide: hsla(0.57, 0.88, 0.66, 0.80),
            marquee_fill: hsla(0.57, 0.86, 0.60, 0.14),
            marquee_stroke: hsla(0.57, 0.88, 0.66, 0.88),
            lasso_fill: hsla(0.76, 0.74, 0.66, 0.15),
            lasso_stroke: hsla(0.76, 0.78, 0.70, 0.90),
            drop_insert: hsla(0.57, 0.90, 0.66, 0.98),
            drop_attach: hsla(0.42, 0.76, 0.56, 0.98),
            drop_merge_fill: hsla(0.10, 0.88, 0.56, 0.20),
            drop_merge_stroke: hsla(0.10, 0.90, 0.60, 0.98),
            drop_container_fill: hsla(0.57, 0.70, 0.58, 0.12),
            drop_container_stroke: hsla(0.57, 0.84, 0.66, 0.90),
            drop_splice: hsla(0.46, 0.84, 0.56, 0.98),
            cut_line: hsla(0.99, 0.90, 0.62, 0.98),
            cut_edge: hsla(0.99, 0.92, 0.60, 1.0),
            handle_fill: hsla(0.61, 0.15, 0.135, 1.0),
            handle_stroke: hsla(0.57, 0.90, 0.66, 1.0),
            minimap_bg: hsla(0.61, 0.14, 0.115, 0.94),
            minimap_border: hsla(0.61, 0.13, 0.22, 0.95),
            minimap_container: hsla(0.59, 0.22, 0.27, 0.66),
            minimap_node: hsla(0.60, 0.18, 0.52, 0.90),
            minimap_node_selected: hsla(0.57, 0.90, 0.66, 1.0),
            minimap_edge: hsla(0.60, 0.16, 0.44, 0.52),
            minimap_viewport_fill: hsla(0.57, 0.88, 0.64, 0.13),
            minimap_viewport_stroke: hsla(0.57, 0.90, 0.68, 0.88),
        }
    }

    /// Subtle dark minimap shadow preset.
    #[must_use]
    pub fn subtle_minimap_shadow_dark() -> MiniMapShadow {
        MiniMapShadow::new(0.0, 6.0, 18.0, 0.0, hsla(0.0, 0.0, 0.0, 0.38))
    }

    /// Subtle light minimap shadow preset.
    #[must_use]
    pub fn subtle_minimap_shadow_light() -> MiniMapShadow {
        MiniMapShadow::new(0.0, 4.0, 14.0, 0.0, hsla(0.62, 0.28, 0.05, 0.16))
    }

    /// Floating minimap card preset tuned for dark canvases.
    #[must_use]
    pub fn floating_minimap_dark() -> MiniMapStyle {
        Self::floating_minimap_light()
            .with_shadow(Self::subtle_minimap_shadow_dark())
            .with_top_rim(hsla(0.0, 0.0, 1.0, 0.12))
    }

    /// Floating minimap card preset tuned for light canvases.
    #[must_use]
    pub fn floating_minimap_light() -> MiniMapStyle {
        MiniMapStyle::gpui_defaults()
            .with_corner_radius(12.0)
            .with_viewport_corner_radius(4.0)
            .with_insets(ViewInsets::all(16.0))
            .with_shadow(Self::subtle_minimap_shadow_light())
            .with_top_rim(hsla(0.0, 0.0, 1.0, 0.85))
    }

    /// Floating minimap style matching this theme's surface polarity.
    #[must_use]
    pub fn minimap_style(&self) -> MiniMapStyle {
        if self.background.l < 0.5 {
            Self::floating_minimap_dark()
        } else {
            Self::floating_minimap_light()
        }
    }

    /// Soft edge vignette preset tuned for dark canvases.
    #[must_use]
    pub fn subtle_vignette_dark() -> BackgroundVignette {
        BackgroundVignette::new(hsla(0.0, 0.0, 0.0, 1.0), 0.22, 0.24)
    }

    /// Soft edge vignette preset tuned for light canvases.
    #[must_use]
    pub fn subtle_vignette_light() -> BackgroundVignette {
        BackgroundVignette::new(hsla(0.60, 0.22, 0.40, 1.0), 0.09, 0.22)
    }

    /// Soft edge vignette matching this theme's surface polarity.
    #[must_use]
    pub fn subtle_vignette(&self) -> BackgroundVignette {
        if self.background.l < 0.5 {
            Self::subtle_vignette_dark()
        } else {
            Self::subtle_vignette_light()
        }
    }

    #[must_use]
    pub const fn with_background(mut self, color: Hsla) -> Self {
        self.background = color;
        self
    }

    #[must_use]
    pub const fn with_grid(mut self, color: Hsla) -> Self {
        self.grid = color;
        self
    }

    #[must_use]
    pub const fn with_grid_major(mut self, color: Hsla) -> Self {
        self.grid_major = color;
        self
    }

    /// Updates selection, hover, guide, marquee, handle, and minimap highlight tokens cohesively.
    #[must_use]
    pub const fn with_accent(mut self, color: Hsla) -> Self {
        self.edge_selected = color;
        self.edge_hover = color;
        self.guide = Hsla { a: 0.80, ..color };
        self.marquee_fill = Hsla { a: 0.14, ..color };
        self.marquee_stroke = Hsla { a: 0.88, ..color };
        self.handle_stroke = color;
        self.minimap_node_selected = color;
        self.minimap_viewport_fill = Hsla { a: 0.12, ..color };
        self.minimap_viewport_stroke = Hsla { a: 0.88, ..color };
        self
    }
}

impl Default for CanvasTheme {
    fn default() -> Self {
        Self::light()
    }
}

/// Visual chrome configuration for [`crate::FlowCanvas`].
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct CanvasAppearance {
    pub lock_simplified_lod_size: bool,
    pub ui_scale: Option<f32>,
    pub theme: CanvasTheme,
    /// Overrides the legacy grid settings when provided.
    pub background: Option<CanvasBackground>,
    pub chrome: CanvasChromeStyle,
    pub minimap_style: MiniMapStyle,
    /// Localized captions for the built-in drop preview badges and detach pills.
    pub drop_preview_labels: DropPreviewLabels,
    pub grid: GridStyle,
    /// Grid spacing in canvas units.
    pub grid_spacing: f32,
    /// Base edge stroke width in screen pixels at zoom 1.0.
    pub edge_stroke_width: f32,
    /// Minimum logical size for labels, foreground adornments and host parts.
    /// Defaults to zero. Expansion affects picking only, including drop targeting.
    pub min_hit_size: ViewSize,
    /// Safe-area margin for selection and node hover chrome in logical pixels.
    /// Chrome paints in selection, node, edge order, with the last overlay on top.
    pub overlay_margin_px: f32,
    /// Placement is controlled by the adapter and defaults to the bottom right.
    /// Hidden or undersized panels cancel minimap drags immediately. Changes
    /// between visible panels wait for the captured projection to be released.
    pub minimap: MiniMapPlacement,
    /// Maximum number of edges drawn inside the minimap panel.
    pub minimap_max_edges: Option<usize>,
}

impl Default for CanvasAppearance {
    fn default() -> Self {
        Self {
            theme: CanvasTheme::default(),
            lock_simplified_lod_size: true,
            ui_scale: None,
            background: None,
            chrome: CanvasChromeStyle::gpui_defaults(),
            minimap_style: MiniMapStyle::gpui_defaults(),
            drop_preview_labels: DropPreviewLabels::default(),
            grid: GridStyle::Dots,
            grid_spacing: 28.0,
            edge_stroke_width: 2.0,
            min_hit_size: ViewSize::default(),
            overlay_margin_px: 6.,
            minimap: MiniMapPlacement::BottomRight,
            minimap_max_edges: Some(300),
        }
    }
}

impl CanvasAppearance {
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
        self.min_hit_size = size;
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
        self.background = Some(background);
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
    pub const fn with_theme(mut self, theme: CanvasTheme) -> Self {
        self.theme = theme;
        self
    }

    #[must_use]
    pub const fn with_grid(mut self, grid: GridStyle) -> Self {
        self.grid = grid;
        self
    }

    #[must_use]
    pub const fn with_grid_spacing(mut self, spacing: f32) -> Self {
        self.grid_spacing = spacing;
        self
    }

    #[must_use]
    pub const fn with_edge_stroke_width(mut self, width_px: f32) -> Self {
        self.edge_stroke_width = width_px;
        self
    }

    #[must_use]
    pub const fn with_minimap(mut self, placement: MiniMapPlacement) -> Self {
        self.minimap = placement;
        self
    }
}
