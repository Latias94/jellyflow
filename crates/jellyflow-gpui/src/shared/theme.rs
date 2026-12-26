//! Native canvas colors derived once from the core sRGB palette.
use super::source::{BackgroundVignette, MiniMapShadow, MiniMapStyle};
use crate::backend::{Hsla, hsla, rgba};
use jellyflow::{CanvasPalette, Rgba8, SemanticPalette};
use std::ops::{Deref, DerefMut};

/// GPUI colors for the canvas. The default is explicitly the light palette.
#[derive(Debug, Clone, PartialEq)]
pub struct CanvasTheme(pub CanvasPalette<Hsla>);

impl Deref for CanvasTheme {
    type Target = CanvasPalette<Hsla>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl DerefMut for CanvasTheme {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

pub(crate) fn straight_rgba8(color: Hsla) -> Rgba8 {
    let c = crate::backend::Rgba::from(color);
    let byte = |v: f32| (v.clamp(0., 1.) * 255.).round() as u8;
    Rgba8::rgba(byte(c.r), byte(c.g), byte(c.b), byte(c.a))
}

#[test]
fn saturated_blue_uses_dark_surface_decorations() {
    let theme = CanvasTheme::light().with_background(crate::backend::rgb(0x0000ff).into());
    assert_eq!(theme.minimap_style(), CanvasTheme::floating_minimap_dark());
    assert_eq!(theme.subtle_vignette(), CanvasTheme::subtle_vignette_dark());
}

impl CanvasTheme {
    #[must_use]
    pub fn from_palette(palette: &CanvasPalette<Rgba8>) -> Self {
        Self(palette.map_color(|c| rgba(u32::from_be_bytes(c.into())).into()))
    }
    #[must_use]
    pub fn from_semantic(semantic: SemanticPalette<Rgba8>) -> Self {
        Self::from_palette(&CanvasPalette::from_semantic(semantic))
    }
    #[must_use]
    pub fn light() -> Self {
        Self::from_palette(&CanvasPalette::light())
    }
    #[must_use]
    pub fn dark() -> Self {
        Self::from_palette(&CanvasPalette::dark())
    }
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
        let mut theme = if dark { Self::dark() } else { Self::light() };
        theme.surface.background = surface;
        theme.surface.border = text;
        theme.surface.muted = text;
        theme.interaction.accent = accent;
        theme.edges.attach = valid;
        theme.edges.splice = valid;
        theme.drop.external_stroke = accent;
        theme.drop.external_fill = fill(accent);
        theme.surface.grid = Hsla { a: 0.12, ..text };
        theme.surface.grid_major = Hsla { a: 0.23, ..text };
        theme.edges.structural = text;
        theme.edges.flow = ink(0x173465, 0xa9caff);
        theme.edges.reference = reference;
        theme.edges.proxied = ink(0x663600, 0xffdc75);
        theme.edges.hover = accent;
        theme.edges.selected = accent;
        theme.labels.background = surface;
        theme.labels.border = text;
        theme.labels.text = text;
        theme.edges.valid = valid;
        theme.edges.invalid = invalid;
        theme.interaction.guide = accent;
        theme.interaction.marquee_fill = fill(accent);
        theme.interaction.marquee_stroke = accent;
        theme.interaction.lasso_fill = fill(reference);
        theme.interaction.lasso_stroke = reference;
        theme.drop.insert = accent;
        theme.drop.attach = valid;
        theme.drop.merge_fill = fill(reference);
        theme.drop.merge_stroke = reference;
        theme.drop.container_fill = fill(accent);
        theme.drop.container_stroke = accent;
        theme.drop.splice = valid;
        theme.interaction.cut_line = cut;
        theme.edges.cut = cut;
        theme.interaction.handle_fill = surface;
        theme.interaction.handle_stroke = accent;
        theme.minimap.background = surface;
        theme.minimap.border = text;
        theme.minimap.container = fill(text);
        theme.minimap.node = text;
        theme.minimap.node_selected = accent;
        theme.minimap.edge = reference;
        theme.minimap.viewport_fill = fill(accent);
        theme.minimap.viewport_stroke = accent;
        theme.surface.card = surface;
        theme.surface.ink = text;
        theme.interaction.focus = accent;
        theme.interaction.hover = accent;
        theme.interaction.selection = accent;
        theme.edges.background = surface;
        theme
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
            .with_shadow(Self::subtle_minimap_shadow_light())
            .with_top_rim(hsla(0.0, 0.0, 1.0, 0.85))
    }

    /// Floating minimap style matching this theme's surface polarity.
    #[must_use]
    pub fn minimap_style(&self) -> MiniMapStyle {
        if straight_rgba8(self.surface.background).is_dark() {
            Self::floating_minimap_dark()
        } else {
            Self::floating_minimap_light()
        }
    }

    /// Soft edge vignette preset tuned for dark canvases.
    #[must_use]
    pub fn subtle_vignette_dark() -> BackgroundVignette {
        BackgroundVignette::new([0, 0, 0, 255], 0.22, 0.24)
    }

    /// Soft edge vignette preset tuned for light canvases.
    #[must_use]
    pub fn subtle_vignette_light() -> BackgroundVignette {
        BackgroundVignette::new([80, 98, 124, 255], 0.09, 0.22)
    }

    /// Soft edge vignette matching this theme's surface polarity.
    #[must_use]
    pub fn subtle_vignette(&self) -> BackgroundVignette {
        if straight_rgba8(self.surface.background).is_dark() {
            Self::subtle_vignette_dark()
        } else {
            Self::subtle_vignette_light()
        }
    }

    #[must_use]
    pub fn with_background(mut self, color: Hsla) -> Self {
        self.surface.background = color;
        self.edges.background = color;
        self
    }

    #[must_use]
    pub fn with_grid(mut self, color: Hsla) -> Self {
        self.surface.grid = color;
        self
    }

    #[must_use]
    pub fn with_grid_major(mut self, color: Hsla) -> Self {
        self.surface.grid_major = color;
        self
    }

    /// Updates selection, hover, guide, marquee, handle, and minimap highlight tokens cohesively.
    #[must_use]
    pub fn with_accent(mut self, color: Hsla) -> Self {
        self.interaction.accent = color;
        self.interaction.focus = color;
        self.interaction.hover = color;
        self.interaction.selection = color;
        self.edges.selected = color;
        self.edges.hover = color;
        self.interaction.guide = Hsla { a: 0.80, ..color };
        self.interaction.marquee_fill = Hsla { a: 0.14, ..color };
        self.interaction.marquee_stroke = Hsla { a: 0.88, ..color };
        self.interaction.handle_stroke = color;
        self.minimap.node_selected = color;
        self.minimap.viewport_fill = Hsla { a: 0.12, ..color };
        self.minimap.viewport_stroke = Hsla { a: 0.88, ..color };
        self
    }
}

impl Default for CanvasTheme {
    fn default() -> Self {
        Self::light()
    }
}
