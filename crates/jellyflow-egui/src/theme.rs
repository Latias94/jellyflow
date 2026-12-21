use egui::{Color32, Vec2, vec2};
use jellyflow::{GridStyle, MiniMapOptions, MiniMapPlacement, ViewInsets};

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
    pub const fn light() -> Self {
        Self {
            background: Color32::from_rgb(248, 247, 243),
            grid: Color32::from_rgb(212, 211, 202),
            grid_major: Color32::from_rgb(175, 177, 175),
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
            grid_major: Color32::from_rgb(76, 86, 104),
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

/// Canvas styling in logical egui points. Grid spacing follows world zoom and edge
/// widths scale with its square root. See [crate::EdgeStyle].
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct CanvasAppearance {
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
    /// Opt in to a corner placement. The egui adapter starts with the minimap hidden.
    pub minimap: MiniMapPlacement,
    /// Legacy fallback. Explicit style overrides take priority, then non-default scene settings.
    pub minimap_size: Vec2,
    /// Minimum canvas viewport size in screen points required to display the minimap
    /// (defaults to `420 × 260`). Automatically hides the minimap in cramped split panes.
    pub minimap_min_viewport: Vec2,
    pub minimap_options: MiniMapOptions,
}

impl Default for CanvasAppearance {
    fn default() -> Self {
        Self {
            theme: CanvasTheme::default(),
            background: None,
            chrome: CanvasChromeStyle::default(),
            minimap_style: MiniMapStyle::default(),
            grid: GridStyle::Dots,
            grid_spacing: 28.0,
            edge_width: 2.0,
            host_part_min_hit_size: Vec2::ZERO,
            adornment_min_hit_size: Vec2::ZERO,
            edge_label_min_hit_size: Vec2::ZERO,
            minimap: MiniMapPlacement::Hidden,
            minimap_size: vec2(154.0, 98.0),
            minimap_min_viewport: vec2(420.0, 260.0),
            minimap_options: MiniMapOptions::default(),
        }
    }
}

impl CanvasAppearance {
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

    /// Set a 28 × 28 logical-point minimum hit area for adornments, edge labels, and host parts.
    #[must_use]
    pub const fn with_comfortable_hit_targets(self) -> Self {
        let size = Vec2::splat(28.0);
        self.with_adornment_min_hit_size(size)
            .with_edge_label_min_hit_size(size)
            .with_host_part_min_hit_size(size)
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

#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct MiniMapShadow {
    pub offset_x: f32,
    pub offset_y: f32,
    pub blur_radius: f32,
    pub spread_radius: f32,
    pub color: Color32,
}

impl MiniMapShadow {
    pub fn subtle_dark() -> Self {
        Self {
            offset_x: 0.0,
            offset_y: 4.0,
            blur_radius: 16.0,
            spread_radius: 1.0,
            color: Color32::from_black_alpha(96),
        }
    }
    pub fn subtle_light() -> Self {
        Self {
            color: Color32::from_black_alpha(42),
            ..Self::subtle_dark()
        }
    }
    pub const fn with_offset(mut self, x: f32, y: f32) -> Self {
        self.offset_x = x;
        self.offset_y = y;
        self
    }
    pub const fn with_offset_x(mut self, value: f32) -> Self {
        self.offset_x = value;
        self
    }

    pub const fn with_offset_y(mut self, value: f32) -> Self {
        self.offset_y = value;
        self
    }

    pub const fn with_blur_radius(mut self, value: f32) -> Self {
        self.blur_radius = value;
        self
    }

    pub const fn with_spread_radius(mut self, value: f32) -> Self {
        self.spread_radius = value;
        self
    }

    pub const fn with_color(mut self, value: Color32) -> Self {
        self.color = value;
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct MiniMapStyle {
    pub insets: Option<ViewInsets>,
    pub size: Option<Vec2>,
    pub min_viewport: Option<Vec2>,
    pub inner_padding_px: f32,
    pub corner_radius: f32,
    pub border_width: f32,
    pub shadow: Option<MiniMapShadow>,
    pub top_rim: Option<Color32>,
    pub node_corner_radius: f32,
    pub viewport_corner_radius: f32,
    pub viewport_border_width: f32,
    pub show_edges: Option<bool>,
    pub edge_width: f32,
}

impl Default for MiniMapStyle {
    fn default() -> Self {
        Self {
            insets: None,
            size: None,
            min_viewport: None,
            inner_padding_px: 8.0,
            corner_radius: 5.0,
            border_width: 1.0,
            shadow: None,
            top_rim: None,
            node_corner_radius: 2.0,
            viewport_corner_radius: 2.0,
            viewport_border_width: 1.2,
            show_edges: None,
            edge_width: 0.75,
        }
    }
}

impl MiniMapStyle {
    pub fn floating_dark() -> Self {
        Self::default()
            .with_corner_radius(8.0)
            .with_shadow(MiniMapShadow::subtle_dark())
            .with_top_rim(Color32::from_white_alpha(42))
    }
    pub fn floating_light() -> Self {
        Self::default()
            .with_corner_radius(8.0)
            .with_shadow(MiniMapShadow::subtle_light())
            .with_top_rim(Color32::from_white_alpha(210))
    }
    pub const fn with_insets(mut self, value: ViewInsets) -> Self {
        self.insets = Some(value);
        self
    }

    pub const fn with_size(mut self, value: Vec2) -> Self {
        self.size = Some(value);
        self
    }

    pub const fn with_min_viewport(mut self, value: Vec2) -> Self {
        self.min_viewport = Some(value);
        self
    }

    pub const fn with_inner_padding_px(mut self, value: f32) -> Self {
        self.inner_padding_px = value;
        self
    }

    pub const fn with_corner_radius(mut self, value: f32) -> Self {
        self.corner_radius = value;
        self
    }

    pub const fn with_border_width(mut self, value: f32) -> Self {
        self.border_width = value;
        self
    }

    pub const fn with_shadow(mut self, value: MiniMapShadow) -> Self {
        self.shadow = Some(value);
        self
    }

    pub const fn with_top_rim(mut self, value: Color32) -> Self {
        self.top_rim = Some(value);
        self
    }

    pub const fn with_node_corner_radius(mut self, value: f32) -> Self {
        self.node_corner_radius = value;
        self
    }

    pub const fn with_viewport_corner_radius(mut self, value: f32) -> Self {
        self.viewport_corner_radius = value;
        self
    }

    pub const fn with_viewport_border_width(mut self, value: f32) -> Self {
        self.viewport_border_width = value;
        self
    }

    pub const fn with_show_edges(mut self, value: bool) -> Self {
        self.show_edges = Some(value);
        self
    }

    pub const fn with_edge_width(mut self, value: f32) -> Self {
        self.edge_width = value;
        self
    }
}

/// Spacing is in canvas units. Stroke sizes are in screen points.
/// Set major_every to zero to disable the major tier.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
#[non_exhaustive]
pub enum BackgroundPattern {
    #[default]
    None,
    Dots {
        spacing: f32,
        radius: f32,
        major_every: u32,
        major_radius: f32,
    },
    Lines {
        spacing: f32,
        width: f32,
        major_every: u32,
        major_width: f32,
    },
    Cross {
        spacing: f32,
        arm_length: f32,
        width: f32,
        major_every: u32,
    },
}
impl BackgroundPattern {
    pub const fn dots(spacing: f32) -> Self {
        Self::Dots {
            spacing,
            radius: 1.0,
            major_every: 5,
            major_radius: 1.5,
        }
    }
    pub const fn lines(spacing: f32) -> Self {
        Self::Lines {
            spacing,
            width: 1.0,
            major_every: 5,
            major_width: 1.5,
        }
    }
    pub const fn cross(spacing: f32) -> Self {
        Self::Cross {
            spacing,
            arm_length: 2.0,
            width: 1.0,
            major_every: 5,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct BackgroundVignette {
    pub color: Color32,
    pub strength: f32,
    pub extent_ratio: f32,
}

impl BackgroundVignette {
    pub const fn subtle_dark() -> Self {
        Self {
            color: Color32::BLACK,
            strength: 0.24,
            extent_ratio: 0.22,
        }
    }
    pub const fn subtle_light() -> Self {
        Self {
            strength: 0.07,
            ..Self::subtle_dark()
        }
    }
    pub const fn with_color(mut self, value: Color32) -> Self {
        self.color = value;
        self
    }

    pub const fn with_strength(mut self, value: f32) -> Self {
        self.strength = value;
        self
    }

    pub const fn with_extent_ratio(mut self, value: f32) -> Self {
        self.extent_ratio = value;
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct CanvasBackground {
    pub pattern: BackgroundPattern,
    pub fade_at_low_zoom: bool,
    pub vignette: Option<BackgroundVignette>,
}

impl Default for CanvasBackground {
    fn default() -> Self {
        Self {
            pattern: BackgroundPattern::dots(28.0),
            fade_at_low_zoom: true,
            vignette: None,
        }
    }
}

impl CanvasBackground {
    pub fn new(pattern: BackgroundPattern) -> Self {
        Self::default().with_pattern(pattern)
    }
    pub const fn with_pattern(mut self, value: BackgroundPattern) -> Self {
        self.pattern = value;
        self
    }

    pub const fn with_fade_at_low_zoom(mut self, value: bool) -> Self {
        self.fade_at_low_zoom = value;
        self
    }

    pub const fn with_vignette(mut self, value: BackgroundVignette) -> Self {
        self.vignette = Some(value);
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct CanvasChromeStyle {
    pub resize_handle_radius: f32,
    pub resize_handle_corner_radius: f32,
    pub resize_handle_border_width: f32,
    pub bend_handle_radius: f32,
    pub reconnect_knob_radius: f32,
    pub connect_handle_border_width: f32,
    pub connect_handle_show_plus: bool,
    pub handle_hover_scale: f32,
    pub marquee_corner_radius: f32,
    pub marquee_border_width: f32,
    pub drop_ring_corner_radius: f32,
    pub drop_ring_border_width: f32,
    pub drop_merge_corner_radius: f32,
    pub drop_container_corner_radius: f32,
    pub drop_side_badge_corner_radius: f32,
    pub dimmed_edge_opacity: f32,
    pub dimmed_minimap_opacity: f32,
}

impl Default for CanvasChromeStyle {
    fn default() -> Self {
        Self {
            resize_handle_radius: 3.5,
            resize_handle_corner_radius: 1.0,
            resize_handle_border_width: 1.0,
            bend_handle_radius: 4.5,
            reconnect_knob_radius: 5.0,
            connect_handle_border_width: 1.25,
            connect_handle_show_plus: true,
            handle_hover_scale: 1.22,
            marquee_corner_radius: 0.0,
            marquee_border_width: 1.0,
            drop_ring_corner_radius: 5.0,
            drop_ring_border_width: 2.0,
            drop_merge_corner_radius: 6.0,
            drop_container_corner_radius: 7.0,
            drop_side_badge_corner_radius: 6.0,
            dimmed_edge_opacity: 0.27,
            dimmed_minimap_opacity: 0.35,
        }
    }
}

impl CanvasChromeStyle {
    pub const fn with_resize_handle_radius(mut self, value: f32) -> Self {
        self.resize_handle_radius = value;
        self
    }

    pub const fn with_resize_handle_corner_radius(mut self, value: f32) -> Self {
        self.resize_handle_corner_radius = value;
        self
    }

    pub const fn with_resize_handle_border_width(mut self, value: f32) -> Self {
        self.resize_handle_border_width = value;
        self
    }

    pub const fn with_bend_handle_radius(mut self, value: f32) -> Self {
        self.bend_handle_radius = value;
        self
    }

    pub const fn with_reconnect_knob_radius(mut self, value: f32) -> Self {
        self.reconnect_knob_radius = value;
        self
    }

    pub const fn with_connect_handle_border_width(mut self, value: f32) -> Self {
        self.connect_handle_border_width = value;
        self
    }

    pub const fn with_connect_handle_show_plus(mut self, value: bool) -> Self {
        self.connect_handle_show_plus = value;
        self
    }

    pub const fn with_handle_hover_scale(mut self, value: f32) -> Self {
        self.handle_hover_scale = value;
        self
    }

    pub const fn with_marquee_corner_radius(mut self, value: f32) -> Self {
        self.marquee_corner_radius = value;
        self
    }

    pub const fn with_marquee_border_width(mut self, value: f32) -> Self {
        self.marquee_border_width = value;
        self
    }

    pub const fn with_drop_ring_corner_radius(mut self, value: f32) -> Self {
        self.drop_ring_corner_radius = value;
        self
    }

    pub const fn with_drop_ring_border_width(mut self, value: f32) -> Self {
        self.drop_ring_border_width = value;
        self
    }

    pub const fn with_drop_merge_corner_radius(mut self, value: f32) -> Self {
        self.drop_merge_corner_radius = value;
        self
    }

    pub const fn with_drop_container_corner_radius(mut self, value: f32) -> Self {
        self.drop_container_corner_radius = value;
        self
    }

    pub const fn with_drop_side_badge_corner_radius(mut self, value: f32) -> Self {
        self.drop_side_badge_corner_radius = value;
        self
    }

    pub const fn with_dimmed_edge_opacity(mut self, value: f32) -> Self {
        self.dimmed_edge_opacity = value;
        self
    }

    pub const fn with_dimmed_minimap_opacity(mut self, value: f32) -> Self {
        self.dimmed_minimap_opacity = value;
        self
    }
}
