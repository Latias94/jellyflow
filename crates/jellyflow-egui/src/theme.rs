use egui::{Color32, Vec2};
use jellyflow::{
    CanvasChromeStyle, DropPreviewLabels, GridStyle, MiniMapOptions, MiniMapPlacement,
};

pub type BackgroundVignette = jellyflow::BackgroundVignette<Color32>;
pub type CanvasBackground = jellyflow::CanvasBackground<Color32>;
pub type MiniMapShadow = jellyflow::MiniMapShadow<Color32>;
pub type MiniMapStyle = jellyflow::MiniMapStyle<Color32>;

pub(crate) fn finite_opacity(value: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        fallback
    }
}

/// Colors for canvas primitives and interaction feedback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct CanvasTheme {
    pub background: Color32,
    pub grid: Color32,
    pub grid_major: Color32,
    pub structural: Color32,
    pub flow: Color32,
    pub reference: Color32,
    pub proxied: Color32,
    pub accent: Color32,
    pub valid: Color32,
    pub invalid: Color32,
    pub cut: Color32,
    pub surface: Color32,
    pub text: Color32,
}

impl CanvasTheme {
    /// Black text and AAA semantic colors on white.
    pub const fn high_contrast_light() -> Self {
        Self {
            background: Color32::WHITE,
            grid: Color32::from_gray(118),
            grid_major: Color32::from_gray(76),
            surface: Color32::WHITE,
            text: Color32::BLACK,
            structural: Color32::from_rgb(34, 45, 58),
            flow: Color32::from_rgb(0, 68, 108),
            reference: Color32::from_rgb(76, 36, 132),
            proxied: Color32::from_rgb(96, 48, 96),
            accent: Color32::from_rgb(0, 53, 180),
            valid: Color32::from_rgb(0, 82, 56),
            invalid: Color32::from_rgb(132, 42, 0),
            cut: Color32::from_rgb(155, 0, 48),
        }
    }

    /// White text and AAA semantic colors on black.
    pub const fn high_contrast_dark() -> Self {
        Self {
            background: Color32::BLACK,
            grid: Color32::from_gray(138),
            grid_major: Color32::from_gray(184),
            surface: Color32::BLACK,
            text: Color32::WHITE,
            structural: Color32::from_rgb(220, 232, 246),
            flow: Color32::from_rgb(128, 201, 255),
            reference: Color32::from_rgb(214, 175, 255),
            proxied: Color32::from_rgb(248, 168, 240),
            accent: Color32::from_rgb(64, 230, 255),
            valid: Color32::from_rgb(89, 243, 165),
            invalid: Color32::from_rgb(255, 185, 87),
            cut: Color32::from_rgb(255, 123, 145),
        }
    }

    pub const fn light() -> Self {
        Self {
            background: Color32::from_rgb(248, 247, 243),
            grid: Color32::from_rgb(224, 223, 215),
            grid_major: Color32::from_rgb(197, 196, 187),
            structural: Color32::from_rgb(96, 108, 114),
            flow: Color32::from_rgb(79, 99, 124),
            reference: Color32::from_rgb(122, 100, 156),
            proxied: Color32::from_rgb(146, 125, 159),
            accent: Color32::from_rgb(33, 111, 169),
            valid: Color32::from_rgb(24, 130, 93),
            invalid: Color32::from_rgb(176, 76, 56),
            cut: Color32::from_rgb(204, 41, 63),
            surface: Color32::from_rgb(255, 255, 254),
            text: Color32::from_rgb(30, 39, 46),
        }
    }

    pub const fn dark() -> Self {
        Self {
            background: Color32::from_rgb(18, 20, 24),
            grid: Color32::from_rgb(40, 45, 56),
            grid_major: Color32::from_rgb(62, 70, 86),
            structural: Color32::from_rgb(138, 156, 170),
            flow: Color32::from_rgb(130, 160, 212),
            reference: Color32::from_rgb(180, 146, 216),
            proxied: Color32::from_rgb(162, 136, 190),
            accent: Color32::from_rgb(102, 184, 246),
            valid: Color32::from_rgb(106, 216, 162),
            invalid: Color32::from_rgb(248, 164, 112),
            cut: Color32::from_rgb(255, 82, 104),
            surface: Color32::from_rgb(27, 30, 37),
            text: Color32::from_rgb(232, 236, 243),
        }
    }

    fn is_dark(&self) -> bool {
        let bg = self.background;
        0.2126 * f32::from(bg.r()) + 0.7152 * f32::from(bg.g()) + 0.0722 * f32::from(bg.b()) < 128.0
    }

    #[must_use]
    pub fn floating_minimap_dark() -> MiniMapStyle {
        MiniMapStyle::egui_defaults()
            .with_corner_radius(12.0)
            .with_viewport_corner_radius(4.0)
            .with_shadow(MiniMapShadow::new(
                0.0,
                6.0,
                20.0,
                0.0,
                Color32::from_black_alpha(112),
            ))
            .with_top_rim(Color32::from_white_alpha(18))
    }

    #[must_use]
    pub fn floating_minimap_light() -> MiniMapStyle {
        MiniMapStyle::egui_defaults()
            .with_corner_radius(12.0)
            .with_viewport_corner_radius(4.0)
            .with_shadow(MiniMapShadow::new(
                0.0,
                4.0,
                18.0,
                0.0,
                Color32::from_black_alpha(28),
            ))
            .with_top_rim(Color32::from_white_alpha(180))
    }

    #[must_use]
    pub fn minimap_style(&self) -> MiniMapStyle {
        if self.is_dark() {
            Self::floating_minimap_dark()
        } else {
            Self::floating_minimap_light()
        }
    }

    #[must_use]
    pub const fn subtle_vignette_dark() -> BackgroundVignette {
        BackgroundVignette::new(Color32::BLACK, 0.24, 0.22)
    }

    #[must_use]
    pub const fn subtle_vignette_light() -> BackgroundVignette {
        BackgroundVignette::new(Color32::BLACK, 0.07, 0.22)
    }

    #[must_use]
    pub fn subtle_vignette(&self) -> BackgroundVignette {
        if self.is_dark() {
            Self::subtle_vignette_dark()
        } else {
            Self::subtle_vignette_light()
        }
    }
}

impl Default for CanvasTheme {
    fn default() -> Self {
        Self::dark()
    }
}

/// Canvas styling in logical egui points. Grid spacing follows world zoom and edge
/// widths scale with its square root. See [crate::EdgeStyle].
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct CanvasAppearance {
    pub lock_simplified_lod_size: bool,
    pub drop_preview_labels: DropPreviewLabels,
    pub theme: CanvasTheme,
    /// Overrides the legacy grid and grid spacing when present.
    pub background: Option<CanvasBackground>,
    pub chrome: CanvasChromeStyle,
    pub minimap_style: MiniMapStyle,
    pub grid: GridStyle,
    pub grid_spacing: f32,
    pub edge_width: f32,
    /// Minimum host part hit size in logical points. Zero preserves visual bounds.
    pub host_part_min_hit_size: Vec2,
    /// Minimum adornment hit size in logical points. Zero preserves visual bounds.
    pub adornment_min_hit_size: Vec2,
    /// Minimum edge label hit size in logical points. Zero preserves visual bounds.
    pub edge_label_min_hit_size: Vec2,
    /// Screen-space gap for selection overlays and node hover chrome.
    pub overlay_margin_px: f32,
    /// Opt in to a corner placement. The egui adapter starts with the minimap hidden.
    pub minimap: MiniMapPlacement,
    pub minimap_options: MiniMapOptions,
}

impl Default for CanvasAppearance {
    fn default() -> Self {
        Self {
            lock_simplified_lod_size: true,
            drop_preview_labels: DropPreviewLabels::default(),
            theme: CanvasTheme::default(),
            background: None,
            chrome: CanvasChromeStyle::egui_defaults(),
            minimap_style: MiniMapStyle::egui_defaults(),
            grid: GridStyle::Dots,
            grid_spacing: 28.0,
            edge_width: 2.0,
            host_part_min_hit_size: Vec2::ZERO,
            adornment_min_hit_size: Vec2::ZERO,
            edge_label_min_hit_size: Vec2::ZERO,
            overlay_margin_px: 6.0,
            minimap: MiniMapPlacement::Hidden,
            minimap_options: MiniMapOptions::default(),
        }
    }
}

impl CanvasAppearance {
    pub const fn with_lock_simplified_lod_size(mut self, lock: bool) -> Self {
        self.lock_simplified_lod_size = lock;
        self
    }

    pub const fn with_drop_preview_labels(mut self, labels: DropPreviewLabels) -> Self {
        self.drop_preview_labels = labels;
        self
    }

    pub const fn with_background(mut self, value: CanvasBackground) -> Self {
        self.background = Some(value);
        self
    }

    pub const fn with_chrome(mut self, value: CanvasChromeStyle) -> Self {
        self.chrome = value;
        self
    }

    pub const fn with_minimap_style(mut self, value: MiniMapStyle) -> Self {
        self.minimap_style = value;
        self
    }

    pub const fn with_theme(mut self, theme: CanvasTheme) -> Self {
        self.theme = theme;
        self
    }

    pub const fn with_grid(mut self, grid: GridStyle) -> Self {
        self.grid = grid;
        self
    }

    pub const fn with_grid_spacing(mut self, spacing: f32) -> Self {
        self.grid_spacing = spacing;
        self
    }

    pub const fn with_edge_width(mut self, width: f32) -> Self {
        self.edge_width = width;
        self
    }

    pub const fn with_edge_label_min_hit_size(mut self, size: Vec2) -> Self {
        self.edge_label_min_hit_size = size;
        self
    }

    pub const fn with_adornment_min_hit_size(mut self, size: Vec2) -> Self {
        self.adornment_min_hit_size = size;
        self
    }

    pub const fn with_host_part_min_hit_size(mut self, size: Vec2) -> Self {
        self.host_part_min_hit_size = size;
        self
    }

    /// Set a uniform minimum hit area in logical points for adornments, edge labels, and host parts.
    #[must_use]
    pub const fn with_min_hit_size(self, size: Vec2) -> Self {
        self.with_adornment_min_hit_size(size)
            .with_edge_label_min_hit_size(size)
            .with_host_part_min_hit_size(size)
    }

    /// Set a 28 × 28 logical-point minimum hit area for adornments, edge labels, and host parts.
    #[must_use]
    pub const fn with_comfortable_hit_targets(self) -> Self {
        self.with_min_hit_size(Vec2::splat(28.0))
    }

    pub const fn with_minimap(mut self, placement: MiniMapPlacement) -> Self {
        self.minimap = placement;
        self
    }
}
