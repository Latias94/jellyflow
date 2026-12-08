use egui::{Color32, Vec2, vec2};
use jellyflow::MiniMapOptions;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum GridStyle {
    #[default]
    Dots,
    Lines,
    Cross,
    None,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum MiniMapPlacement {
    #[default]
    Hidden,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

/// Colors for canvas primitives and interaction feedback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct CanvasTheme {
    pub background: Color32,
    pub grid: Color32,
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
    pub const fn light() -> Self {
        Self {
            background: Color32::from_rgb(248, 247, 243),
            grid: Color32::from_rgb(212, 211, 202),
            structural: Color32::from_rgb(100, 113, 116),
            flow: Color32::from_rgb(82, 101, 126),
            reference: Color32::from_rgb(123, 102, 155),
            proxied: Color32::from_rgb(146, 125, 159),
            accent: Color32::from_rgb(33, 111, 169),
            valid: Color32::from_rgb(26, 130, 94),
            invalid: Color32::from_rgb(172, 79, 55),
            cut: Color32::from_rgb(202, 39, 61),
            surface: Color32::from_rgb(255, 254, 252),
            text: Color32::from_rgb(38, 47, 50),
        }
    }

    pub const fn dark() -> Self {
        Self {
            background: Color32::from_rgb(23, 26, 33),
            grid: Color32::from_rgb(51, 57, 69),
            structural: Color32::from_rgb(137, 156, 168),
            flow: Color32::from_rgb(133, 160, 209),
            reference: Color32::from_rgb(180, 146, 213),
            proxied: Color32::from_rgb(160, 135, 187),
            accent: Color32::from_rgb(110, 191, 248),
            valid: Color32::from_rgb(116, 220, 166),
            invalid: Color32::from_rgb(251, 170, 117),
            cut: Color32::from_rgb(255, 79, 102),
            surface: Color32::from_rgb(36, 40, 50),
            text: Color32::from_rgb(225, 231, 241),
        }
    }
}

impl Default for CanvasTheme {
    fn default() -> Self {
        Self::dark()
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct CanvasAppearance {
    pub theme: CanvasTheme,
    pub grid: GridStyle,
    pub grid_spacing: f32,
    pub edge_width: f32,
    pub minimap: MiniMapPlacement,
    pub minimap_size: Vec2,
    /// Minimum canvas viewport size in screen points required to display the minimap
    /// (defaults to `420 × 260`). Automatically hides the minimap in cramped split panes.
    pub minimap_min_viewport: Vec2,
    pub minimap_options: MiniMapOptions,
    pub show_resize_handles: bool,
    pub show_bend_handles: bool,
    pub show_reconnect_knobs: bool,
}

impl Default for CanvasAppearance {
    fn default() -> Self {
        Self {
            theme: CanvasTheme::default(),
            grid: GridStyle::Dots,
            grid_spacing: 28.0,
            edge_width: 2.0,
            minimap: MiniMapPlacement::Hidden,
            minimap_size: vec2(154.0, 98.0),
            minimap_min_viewport: vec2(420.0, 260.0),
            minimap_options: MiniMapOptions::default(),
            show_resize_handles: true,
            show_bend_handles: true,
            show_reconnect_knobs: true,
        }
    }
}

impl CanvasAppearance {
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

    pub const fn with_minimap(mut self, placement: MiniMapPlacement) -> Self {
        self.minimap = placement;
        self
    }

    pub const fn with_minimap_size(mut self, size: Vec2) -> Self {
        self.minimap_size = size;
        self
    }

    pub const fn with_minimap_min_viewport(mut self, min_size: Vec2) -> Self {
        self.minimap_min_viewport = min_size;
        self
    }
}
