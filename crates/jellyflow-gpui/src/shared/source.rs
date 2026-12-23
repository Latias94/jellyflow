//! Unstyled canvas palette and visual configuration.

use crate::backend::{Hsla, hsla};
use jellyflow::{ViewInsets, ViewSize};

pub use jellyflow::{GridStyle, MiniMapPlacement};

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
            chrome: CanvasChromeStyle::default(),
            minimap_style: MiniMapStyle::default(),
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

/// Panel shadow in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct MiniMapShadow {
    pub offset_x: f32,
    pub offset_y: f32,
    pub blur_radius: f32,
    pub spread_radius: f32,
    pub color: Hsla,
}

impl Default for MiniMapShadow {
    fn default() -> Self {
        Self {
            offset_x: 0.0,
            offset_y: 4.0,
            blur_radius: 14.0,
            spread_radius: 0.0,
            color: hsla(0.62, 0.28, 0.05, 0.16),
        }
    }
}

impl MiniMapShadow {
    #[must_use]
    pub const fn new(
        offset_x: f32,
        offset_y: f32,
        blur_radius: f32,
        spread_radius: f32,
        color: Hsla,
    ) -> Self {
        Self {
            offset_x,
            offset_y,
            blur_radius,
            spread_radius,
            color,
        }
    }

    #[must_use]
    pub fn subtle_dark() -> Self {
        Self::new(0.0, 6.0, 18.0, 0.0, hsla(0.0, 0.0, 0.0, 0.38))
    }

    #[must_use]
    pub fn subtle_light() -> Self {
        Self::default()
    }

    #[must_use]
    pub const fn with_offset(self, x: f32, y: f32) -> Self {
        self.with_offset_x(x).with_offset_y(y)
    }

    #[must_use]
    pub const fn with_offset_x(mut self, value: f32) -> Self {
        self.offset_x = value;
        self
    }

    #[must_use]
    pub const fn with_offset_y(mut self, value: f32) -> Self {
        self.offset_y = value;
        self
    }

    #[must_use]
    pub const fn with_blur_radius(mut self, value: f32) -> Self {
        self.blur_radius = value;
        self
    }

    #[must_use]
    pub const fn with_spread_radius(mut self, value: f32) -> Self {
        self.spread_radius = value;
        self
    }

    #[must_use]
    pub const fn with_color(mut self, value: Hsla) -> Self {
        self.color = value;
        self
    }
}

/// Explicit size, minimum viewport and insets override scene settings. Scene
/// insets take priority over the uniform scene margin. Containers paint below
/// edges, then nodes and a lens inset by two logical pixels. Selection overrides dimming.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct MiniMapStyle {
    pub insets: Option<ViewInsets>,
    pub size: Option<ViewSize>,
    pub min_viewport: Option<ViewSize>,
    pub inner_padding_px: f32,
    pub corner_radius: f32,
    pub border_width: f32,
    pub shadow: Option<MiniMapShadow>,
    pub top_rim: Option<Hsla>,
    pub node_corner_radius: f32,
    pub viewport_corner_radius: f32,
    pub viewport_border_width: f32,
    pub show_edges: bool,
    pub edge_width: f32,
}

impl Default for MiniMapStyle {
    fn default() -> Self {
        Self {
            insets: None,
            size: None,
            min_viewport: None,
            inner_padding_px: 8.0,
            corner_radius: 10.0,
            border_width: 1.0,
            shadow: None,
            top_rim: None,
            node_corner_radius: 2.0,
            viewport_corner_radius: 3.0,
            viewport_border_width: 1.5,
            show_edges: true,
            edge_width: 1.0,
        }
    }
}

impl MiniMapStyle {
    #[must_use]
    pub fn floating_dark() -> Self {
        Self::floating_light()
            .with_shadow(MiniMapShadow::subtle_dark())
            .with_top_rim(hsla(0.0, 0.0, 1.0, 0.12))
    }

    #[must_use]
    pub fn floating_light() -> Self {
        Self::default()
            .with_corner_radius(12.0)
            .with_viewport_corner_radius(4.0)
            .with_insets(ViewInsets::all(16.0))
            .with_shadow(MiniMapShadow::subtle_light())
            .with_top_rim(hsla(0.0, 0.0, 1.0, 0.85))
    }

    #[must_use]
    pub fn with_insets(mut self, value: impl Into<Option<ViewInsets>>) -> Self {
        self.insets = value.into();
        self
    }

    #[must_use]
    pub fn with_size(mut self, value: impl Into<Option<ViewSize>>) -> Self {
        self.size = value.into();
        self
    }

    #[must_use]
    pub fn with_min_viewport(mut self, value: impl Into<Option<ViewSize>>) -> Self {
        self.min_viewport = value.into();
        self
    }

    #[must_use]
    pub const fn with_inner_padding_px(mut self, value: f32) -> Self {
        self.inner_padding_px = value;
        self
    }

    #[must_use]
    pub const fn with_corner_radius(mut self, value: f32) -> Self {
        self.corner_radius = value;
        self
    }

    #[must_use]
    pub const fn with_border_width(mut self, value: f32) -> Self {
        self.border_width = value;
        self
    }

    #[must_use]
    pub fn with_shadow(mut self, value: impl Into<Option<MiniMapShadow>>) -> Self {
        self.shadow = value.into();
        self
    }

    #[must_use]
    pub fn with_top_rim(mut self, value: impl Into<Option<Hsla>>) -> Self {
        self.top_rim = value.into();
        self
    }

    #[must_use]
    pub const fn with_node_corner_radius(mut self, value: f32) -> Self {
        self.node_corner_radius = value;
        self
    }

    #[must_use]
    pub const fn with_viewport_corner_radius(mut self, value: f32) -> Self {
        self.viewport_corner_radius = value;
        self
    }

    #[must_use]
    pub const fn with_viewport_border_width(mut self, value: f32) -> Self {
        self.viewport_border_width = value;
        self
    }

    #[must_use]
    pub const fn with_show_edges(mut self, value: bool) -> Self {
        self.show_edges = value;
        self
    }

    #[must_use]
    pub const fn with_edge_width(mut self, value: f32) -> Self {
        self.edge_width = value;
        self
    }
}

/// Screen-space interaction visuals. Handle hit radii remain controlled by the profile.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct CanvasChromeStyle {
    pub connect_handle_visual_style: jellyflow::ConnectHandleVisualStyle,
    pub connect_handle_hover_glyph: jellyflow::ConnectHandleGlyph,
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
    pub dimmed_label_opacity: f32,
    pub edge_label_corner_radius: f32,
    pub edge_label_font_size: f32,
}

impl Default for CanvasChromeStyle {
    fn default() -> Self {
        let preset = jellyflow::paint::CanvasChromeStyle::gpui_defaults();
        Self {
            resize_handle_radius: preset.resize_handle_radius,
            resize_handle_corner_radius: preset.resize_handle_corner_radius,
            resize_handle_border_width: preset.resize_handle_border_width,
            bend_handle_radius: preset.bend_handle_radius,
            reconnect_knob_radius: preset.reconnect_knob_radius,
            connect_handle_border_width: preset.connect_handle_border_width,
            connect_handle_show_plus: preset.connect_handle_show_plus,
            handle_hover_scale: preset.handle_hover_scale,
            marquee_corner_radius: preset.marquee_corner_radius,
            marquee_border_width: preset.marquee_border_width,
            drop_ring_corner_radius: preset.drop_ring_corner_radius,
            drop_ring_border_width: preset.drop_ring_border_width,
            drop_merge_corner_radius: preset.drop_merge_corner_radius,
            drop_container_corner_radius: preset.drop_container_corner_radius,
            drop_side_badge_corner_radius: preset.drop_side_badge_corner_radius,
            dimmed_edge_opacity: preset.dimmed_edge_opacity,
            dimmed_minimap_opacity: preset.dimmed_minimap_opacity,
            dimmed_label_opacity: preset.dimmed_label_opacity,
            edge_label_corner_radius: preset.edge_label_corner_radius,
            edge_label_font_size: preset.edge_label_font_size,
            connect_handle_visual_style: preset.connect_handle_visual_style,
            connect_handle_hover_glyph: preset.connect_handle_hover_glyph,
        }
    }
}
impl CanvasChromeStyle {
    pub(crate) fn core(self) -> jellyflow::paint::CanvasChromeStyle {
        let mut style = jellyflow::paint::CanvasChromeStyle::gpui_defaults();
        style.resize_handle_radius = self.resize_handle_radius;
        style.resize_handle_corner_radius = self.resize_handle_corner_radius;
        style.resize_handle_border_width = self.resize_handle_border_width;
        style.bend_handle_radius = self.bend_handle_radius;
        style.reconnect_knob_radius = self.reconnect_knob_radius;
        style.connect_handle_border_width = self.connect_handle_border_width;
        style.connect_handle_show_plus = self.connect_handle_show_plus;
        style.handle_hover_scale = self.handle_hover_scale;
        style.marquee_corner_radius = self.marquee_corner_radius;
        style.marquee_border_width = self.marquee_border_width;
        style.drop_ring_corner_radius = self.drop_ring_corner_radius;
        style.drop_ring_border_width = self.drop_ring_border_width;
        style.drop_merge_corner_radius = self.drop_merge_corner_radius;
        style.drop_container_corner_radius = self.drop_container_corner_radius;
        style.drop_side_badge_corner_radius = self.drop_side_badge_corner_radius;
        style.dimmed_edge_opacity = self.dimmed_edge_opacity;
        style.dimmed_minimap_opacity = self.dimmed_minimap_opacity;
        style.dimmed_label_opacity = self.dimmed_label_opacity;
        style.edge_label_corner_radius = self.edge_label_corner_radius;
        style.edge_label_font_size = self.edge_label_font_size;
        style.connect_handle_visual_style = self.connect_handle_visual_style;
        style.connect_handle_hover_glyph = self.connect_handle_hover_glyph;
        style
    }
    #[must_use]
    pub const fn with_resize_handle_radius(mut self, value: f32) -> Self {
        self.resize_handle_radius = value;
        self
    }

    #[must_use]
    pub const fn with_resize_handle_corner_radius(mut self, value: f32) -> Self {
        self.resize_handle_corner_radius = value;
        self
    }

    #[must_use]
    pub const fn with_resize_handle_border_width(mut self, value: f32) -> Self {
        self.resize_handle_border_width = value;
        self
    }

    #[must_use]
    pub const fn with_bend_handle_radius(mut self, value: f32) -> Self {
        self.bend_handle_radius = value;
        self
    }

    #[must_use]
    pub const fn with_reconnect_knob_radius(mut self, value: f32) -> Self {
        self.reconnect_knob_radius = value;
        self
    }

    #[must_use]
    pub const fn with_connect_handle_border_width(mut self, value: f32) -> Self {
        self.connect_handle_border_width = value;
        self
    }

    #[must_use]
    pub const fn with_connect_handle_visual_style(
        mut self,
        value: jellyflow::ConnectHandleVisualStyle,
    ) -> Self {
        self.connect_handle_visual_style = value;
        self
    }

    #[must_use]
    pub const fn with_connect_handle_hover_glyph(
        mut self,
        value: jellyflow::ConnectHandleGlyph,
    ) -> Self {
        self.connect_handle_hover_glyph = value;
        self
    }

    #[must_use]
    pub const fn with_connect_handle_show_plus(mut self, value: bool) -> Self {
        self.connect_handle_show_plus = value;
        self
    }

    #[must_use]
    pub const fn with_handle_hover_scale(mut self, value: f32) -> Self {
        self.handle_hover_scale = value;
        self
    }

    #[must_use]
    pub const fn with_marquee_corner_radius(mut self, value: f32) -> Self {
        self.marquee_corner_radius = value;
        self
    }

    #[must_use]
    pub const fn with_marquee_border_width(mut self, value: f32) -> Self {
        self.marquee_border_width = value;
        self
    }

    #[must_use]
    pub const fn with_drop_ring_corner_radius(mut self, value: f32) -> Self {
        self.drop_ring_corner_radius = value;
        self
    }

    #[must_use]
    pub const fn with_drop_ring_border_width(mut self, value: f32) -> Self {
        self.drop_ring_border_width = value;
        self
    }

    #[must_use]
    pub const fn with_drop_merge_corner_radius(mut self, value: f32) -> Self {
        self.drop_merge_corner_radius = value;
        self
    }

    #[must_use]
    pub const fn with_drop_container_corner_radius(mut self, value: f32) -> Self {
        self.drop_container_corner_radius = value;
        self
    }

    #[must_use]
    pub const fn with_drop_side_badge_corner_radius(mut self, value: f32) -> Self {
        self.drop_side_badge_corner_radius = value;
        self
    }

    #[must_use]
    pub const fn with_dimmed_edge_opacity(mut self, value: f32) -> Self {
        self.dimmed_edge_opacity = value;
        self
    }

    #[must_use]
    pub const fn with_dimmed_minimap_opacity(mut self, value: f32) -> Self {
        self.dimmed_minimap_opacity = value;
        self
    }

    #[must_use]
    pub const fn with_dimmed_label_opacity(mut self, value: f32) -> Self {
        self.dimmed_label_opacity = value;
        self
    }

    #[must_use]
    pub const fn with_edge_label_corner_radius(mut self, value: f32) -> Self {
        self.edge_label_corner_radius = value;
        self
    }

    #[must_use]
    pub const fn with_edge_label_font_size(mut self, value: f32) -> Self {
        self.edge_label_font_size = value;
        self
    }
}

/// World-aligned grid. Spacing is in canvas units, mark dimensions are logical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum BackgroundPattern {
    None,
    Dots {
        spacing: f32,
        radius: f32,
        major_every: Option<u32>,
        major_radius: f32,
    },
    Lines {
        spacing: f32,
        width: f32,
        major_every: Option<u32>,
        major_width: f32,
    },
    Cross {
        spacing: f32,
        arm_length: f32,
        width: f32,
        major_every: Option<u32>,
    },
}

/// Soft edge shading. Extent is a fraction of the corresponding viewport dimension.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct BackgroundVignette {
    pub color: Hsla,
    pub strength: f32,
    pub extent_ratio: f32,
}

impl BackgroundVignette {
    #[must_use]
    pub const fn new(color: Hsla, strength: f32, extent_ratio: f32) -> Self {
        Self {
            color,
            strength,
            extent_ratio,
        }
    }

    #[must_use]
    pub fn subtle_dark() -> Self {
        Self::new(hsla(0.0, 0.0, 0.0, 1.0), 0.22, 0.24)
    }

    #[must_use]
    pub fn subtle_light() -> Self {
        Self::new(hsla(0.60, 0.22, 0.40, 1.0), 0.09, 0.22)
    }

    #[must_use]
    pub const fn with_color(mut self, color: Hsla) -> Self {
        self.color = color;
        self
    }

    #[must_use]
    pub const fn with_strength(mut self, strength: f32) -> Self {
        self.strength = strength;
        self
    }

    #[must_use]
    pub const fn with_extent_ratio(mut self, ratio: f32) -> Self {
        self.extent_ratio = ratio;
        self
    }
}

/// Background layers above the theme fill and below the graph.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct CanvasBackground {
    pub pattern: BackgroundPattern,
    pub fade_at_low_zoom: bool,
    pub vignette: Option<BackgroundVignette>,
}

impl CanvasBackground {
    #[must_use]
    pub const fn new(pattern: BackgroundPattern) -> Self {
        Self {
            pattern,
            fade_at_low_zoom: true,
            vignette: None,
        }
    }

    #[must_use]
    pub const fn none() -> Self {
        Self::new(BackgroundPattern::None)
    }

    #[must_use]
    pub const fn dots(spacing: f32, radius: f32) -> Self {
        Self::new(BackgroundPattern::Dots {
            spacing,
            radius,
            major_every: None,
            major_radius: radius * 1.5,
        })
    }

    #[must_use]
    pub const fn lines(spacing: f32, width: f32) -> Self {
        Self::new(BackgroundPattern::Lines {
            spacing,
            width,
            major_every: None,
            major_width: width * 1.5,
        })
    }

    #[must_use]
    pub const fn cross(spacing: f32, arm_length: f32, width: f32) -> Self {
        Self::new(BackgroundPattern::Cross {
            spacing,
            arm_length,
            width,
            major_every: None,
        })
    }

    #[must_use]
    pub fn with_major_every(mut self, every: impl Into<Option<u32>>) -> Self {
        match &mut self.pattern {
            BackgroundPattern::None => {}
            BackgroundPattern::Dots { major_every, .. }
            | BackgroundPattern::Lines { major_every, .. }
            | BackgroundPattern::Cross { major_every, .. } => {
                *major_every = every.into().filter(|n| *n > 0)
            }
        }
        self
    }

    #[must_use]
    pub const fn with_fade_at_low_zoom(mut self, fade: bool) -> Self {
        self.fade_at_low_zoom = fade;
        self
    }

    #[must_use]
    pub fn with_vignette(mut self, vignette: impl Into<Option<BackgroundVignette>>) -> Self {
        self.vignette = vignette.into();
        self
    }
}
