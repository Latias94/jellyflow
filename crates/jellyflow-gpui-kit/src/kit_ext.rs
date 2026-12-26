use crate::backend::{ElementId, SelectableText, SharedString, ThemeAppearance};
use crate::{CanvasTheme, NodeRenderContext};

impl CanvasTheme {
    /// Map GPUI Kit's application tokens, including custom palettes of the same polarity.
    #[must_use]
    pub fn for_kit_theme(theme: &gpui_kit::base::Theme) -> Self {
        use crate::shared::theme::straight_rgba8 as convert;
        use jellyflow::SemanticPalette;
        let c = &theme.tokens.colors;
        let surface = convert(c.background);
        // Kit 1.1 has no warning, success, merge or lasso tokens.
        let defaults = if surface.is_dark() {
            SemanticPalette::dark()
        } else {
            SemanticPalette::light()
        };
        let border = convert(c.border);
        let mut palette = Self::from_semantic(SemanticPalette {
            surface,
            card: convert(c.surface),
            ink: convert(c.foreground),
            muted: convert(c.muted_foreground),
            grid: border,
            // Kit's accent is a background wash. Canvas strokes need foreground contrast.
            accent: convert(c.primary),
            // Kit selection is a translucent text wash. Wires need opaque ink.
            selection: convert(c.selection).with_alpha(255),
            hover: convert(c.accent_foreground),
            focus: convert(c.ring),
            branch_default: convert(c.muted_foreground),
            danger: convert(c.destructive),
            external_drop: convert(c.primary),
            ..defaults
        });
        palette.surface.border = c.border;
        palette.labels.border = c.border;
        palette.labels.text = c.surface_foreground;
        if convert(c.surface).is_dark() != surface.is_dark() {
            palette.minimap.viewport_stroke = c.surface_foreground;
        }
        palette.minimap.border = c.border;
        palette
    }

    /// Derives a canvas palette from GPUI Kit's theme appearance.
    #[must_use]
    pub fn for_appearance(appearance: ThemeAppearance) -> Self {
        match appearance {
            ThemeAppearance::Dark => Self::dark(),
            ThemeAppearance::Light => Self::light(),
        }
    }
}

impl NodeRenderContext {
    /// Creates a selectable text run tinted with the canvas selection color.
    /// The active [`jellyflow::TextDragPolicy`] decides whether pressing the run selects
    /// text or starts a card gesture. The canvas supplies a standalone selection layer
    /// automatically when the window does not have a `gpui_kit::base::Root`.
    #[must_use]
    pub fn selectable_text(
        &self,
        id: impl Into<ElementId>,
        text: impl Into<SharedString>,
    ) -> SelectableText {
        SelectableText::new(id, text).selection_color(self.selection_highlight())
    }
}

#[test]
fn kit_colors_follow_custom_tokens_without_an_appearance_change() {
    let mut kit = gpui_kit::base::Theme::default();
    let before = CanvasTheme::for_kit_theme(&kit);
    kit.tokens.colors.primary = gpui_kit::rgb(0x2288ff).into();
    kit.tokens.colors.destructive = gpui_kit::rgb(0xcc1133).into();
    kit.tokens.colors.border = gpui_kit::rgb(0xabc123).into();
    let after = CanvasTheme::for_kit_theme(&kit);
    assert_ne!(before.interaction.accent, after.interaction.accent);
    assert_eq!(after.interaction.accent, kit.tokens.colors.primary);
    assert_eq!(after.edges.invalid, kit.tokens.colors.destructive);
    assert_eq!(after.labels.border, kit.tokens.colors.border);
}

#[test]
fn kit_strokes_and_labels_meet_wcag_contrast_on_their_own_surfaces() {
    use gpui_kit::base::{ColorTokens, Theme};
    fn luminance(color: gpui_kit::Hsla) -> f32 {
        let c = gpui_kit::Rgba::from(color);
        let linear = |v: f32| {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
    }
    let contrast = |fg, bg| {
        let (a, b) = (luminance(fg), luminance(bg));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    };
    let mut inverted = ColorTokens::light();
    inverted.surface = ColorTokens::dark().surface;
    inverted.surface_foreground = ColorTokens::dark().surface_foreground;
    for colors in [ColorTokens::light(), ColorTokens::dark(), inverted] {
        let mut theme = Theme::default();
        theme.tokens.colors = colors;
        let p = CanvasTheme::for_kit_theme(&theme);
        for stroke in [
            p.interaction.accent,
            p.edges.reference,
            p.edges.attach,
            p.drop.attach,
            p.interaction.guide,
            p.interaction.handle_stroke,
        ] {
            assert!(contrast(stroke, p.surface.background) >= 3.);
        }
        assert!(contrast(p.minimap.viewport_stroke, p.minimap.background) >= 3.);
        assert!(contrast(p.labels.text, p.labels.background) >= 4.5);
    }
}
