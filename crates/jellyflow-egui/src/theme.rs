use egui::{Color32, Vec2};
use jellyflow::{
    CanvasChromeStyle, CanvasPalette, DropPreviewLabels, MiniMapOptions, Rgba8, SemanticPalette,
    ViewSize,
};

pub type BackgroundVignette = jellyflow::BackgroundVignette<[u8; 4]>;
pub type CanvasBackground = jellyflow::CanvasBackground;
pub type MiniMapShadow = jellyflow::MiniMapShadow<Color32>;
pub type MiniMapStyle = jellyflow::MiniMapStyle<Color32>;

pub(crate) fn finite_opacity(value: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        fallback
    }
}

/// Native canvas colors. The intentional default is [Self::dark], independent
/// of the host UI. Use [Self::from_visuals] to follow egui instead.
#[derive(Debug, Clone, PartialEq)]
pub struct CanvasTheme(pub CanvasPalette<Color32>);
impl std::ops::Deref for CanvasTheme {
    type Target = CanvasPalette<Color32>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl std::ops::DerefMut for CanvasTheme {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}
impl CanvasTheme {
    pub fn from_palette(palette: &CanvasPalette<Rgba8>) -> Self {
        Self(palette.map_color(|c| Color32::from_rgba_unmultiplied(c.r, c.g, c.b, c.a)))
    }
    pub fn from_semantic(semantic: SemanticPalette<Rgba8>) -> Self {
        Self::from_palette(&CanvasPalette::from_semantic(semantic))
    }
    pub fn light() -> Self {
        Self::from_palette(&CanvasPalette::light())
    }
    pub fn dark() -> Self {
        Self::from_palette(&CanvasPalette::dark())
    }
    pub fn from_visuals(v: &egui::Visuals) -> Self {
        let rgba = |color: Color32| Rgba8::from(color.to_srgba_unmultiplied());
        Self::from_semantic(SemanticPalette {
            surface: rgba(v.panel_fill),
            card: rgba(v.window_fill),
            ink: rgba(v.text_color()),
            muted: rgba(v.weak_text_color()),
            grid: rgba(v.widgets.noninteractive.bg_stroke.color),
            accent: rgba(v.hyperlink_color),
            selection: rgba(v.selection.stroke.color),
            focus: rgba(v.selection.stroke.color),
            hover: rgba(v.widgets.hovered.fg_stroke.color),
            danger: rgba(v.error_fg_color),
            warning: rgba(v.warn_fg_color),
            ..if v.dark_mode {
                SemanticPalette::dark()
            } else {
                SemanticPalette::light()
            }
        })
    }
    pub fn high_contrast_light() -> Self {
        Self::from_palette(&CanvasPalette::high_contrast_light())
    }
    pub fn high_contrast_dark() -> Self {
        Self::from_palette(&CanvasPalette::high_contrast_dark())
    }
    fn is_dark(&self) -> bool {
        Rgba8::from(self.surface.background.to_srgba_unmultiplied()).is_dark()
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
        BackgroundVignette::new([0, 0, 0, 255], 0.24, 0.22)
    }

    #[must_use]
    pub const fn subtle_vignette_light() -> BackgroundVignette {
        BackgroundVignette::new([0, 0, 0, 255], 0.07, 0.22)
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
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct CanvasAppearance {
    pub lock_simplified_lod_size: bool,
    pub drop_preview_labels: DropPreviewLabels,
    pub theme: CanvasTheme,
    pub background: CanvasBackground,
    pub chrome: CanvasChromeStyle,
    pub drop_preview: jellyflow::DropPreviewStyle,
    pub minimap_style: MiniMapStyle,
    /// Traversal budget for the minimap scene. Geometry comes from SceneSettings::minimap.
    pub minimap_show_edges: bool,
    pub minimap_max_edges: Option<usize>,
    pub edge_width: f32,
    pub edge_emphasis: jellyflow::EdgeEmphasisMode,
    /// Optional paint for containers with a live rounded hull.
    pub hull_style: Option<jellyflow::ContainerHullStyle<Color32>>,
    pub indicator_style: jellyflow::OffscreenIndicatorStyle,
    /// Paint nonempty labels when the host supplies no custom label renderer.
    pub default_edge_labels: bool,
    pub min_hit_sizes: jellyflow::MinHitSizes,
    /// Screen-space gap for selection overlays and node hover chrome.
    pub overlay_margin_px: f32,
}

impl Default for CanvasAppearance {
    fn default() -> Self {
        Self {
            lock_simplified_lod_size: true,
            drop_preview_labels: DropPreviewLabels::default(),
            theme: CanvasTheme::default(),
            background: CanvasBackground::legacy_dots(28.),
            chrome: CanvasChromeStyle::egui_defaults(),
            minimap_style: MiniMapStyle::egui_defaults(),
            minimap_show_edges: MiniMapOptions::default().show_edges,
            minimap_max_edges: MiniMapOptions::default().max_edges,
            edge_width: 2.,
            edge_emphasis: Default::default(),
            drop_preview: jellyflow::DropPreviewStyle::egui_defaults(),
            hull_style: None,
            indicator_style: Default::default(),
            default_edge_labels: true,
            min_hit_sizes: jellyflow::MinHitSizes::ZERO,
            overlay_margin_px: 6.0,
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
        self.background = value;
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

    pub const fn with_edge_emphasis(mut self, mode: jellyflow::EdgeEmphasisMode) -> Self {
        self.edge_emphasis = mode;
        self
    }
    pub const fn with_default_edge_labels(mut self, value: bool) -> Self {
        self.default_edge_labels = value;
        self
    }
    pub const fn with_min_hit_sizes(mut self, sizes: jellyflow::MinHitSizes) -> Self {
        self.min_hit_sizes = sizes;
        self
    }
    pub const fn with_edge_width(mut self, width: f32) -> Self {
        self.edge_width = width;
        self
    }

    pub const fn with_edge_label_min_hit_size(mut self, size: Vec2) -> Self {
        self.min_hit_sizes.edge_label = ViewSize::new(size.x, size.y);
        self
    }

    pub const fn with_adornment_min_hit_size(mut self, size: Vec2) -> Self {
        self.min_hit_sizes.adornment = ViewSize::new(size.x, size.y);
        self
    }

    pub const fn with_host_part_min_hit_size(mut self, size: Vec2) -> Self {
        self.min_hit_sizes.host_part = ViewSize::new(size.x, size.y);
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
}
