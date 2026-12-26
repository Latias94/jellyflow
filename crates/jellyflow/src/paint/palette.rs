//! Straight-alpha sRGB tokens and renderer-independent canvas colors.
use super::EdgeInkPalette;
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct Rgba8 {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba8 {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self::rgba(r, g, b, 255)
    }
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }
    /// An opaque color from 0xRRGGBB.
    pub const fn from_hex(hex: u32) -> Self {
        let [_, r, g, b] = hex.to_be_bytes();
        Self::rgb(r, g, b)
    }
    /// RGB channels packed as 0xRRGGBB, omitting alpha.
    pub const fn to_hex(self) -> u32 {
        u32::from_be_bytes([0, self.r, self.g, self.b])
    }
    #[must_use]
    pub const fn with_alpha(self, a: u8) -> Self {
        Self { a, ..self }
    }
    #[must_use]
    pub fn mix(self, other: Self, t: f32) -> Self {
        let t = if t.is_finite() { t.clamp(0., 1.) } else { 0. };
        let blend = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
        Self::rgba(
            blend(self.r, other.r),
            blend(self.g, other.g),
            blend(self.b, other.b),
            blend(self.a, other.a),
        )
    }
    #[must_use]
    pub fn lighten(self, t: f32) -> Self {
        self.mix(Self::rgba(255, 255, 255, self.a), t)
    }
    #[must_use]
    pub fn darken(self, t: f32) -> Self {
        self.mix(Self::rgba(0, 0, 0, self.a), t)
    }
    pub fn to_f32_rgba(self) -> [f32; 4] {
        [self.r, self.g, self.b, self.a].map(|v| f32::from(v) / 255.)
    }

    pub const TRANSPARENT: Self = Self::rgba(0, 0, 0, 0);
    pub fn is_dark(self) -> bool {
        2126 * u32::from(self.r) + 7152 * u32::from(self.g) + 722 * u32::from(self.b) < 1_275_000
    }
    #[must_use]
    pub fn with_alpha_f32(self, a: f32) -> Self {
        self.with_alpha((a.clamp(0., 1.) * 255.).round() as u8)
    }
    pub fn to_css_rgba(&self) -> String {
        format!(
            "rgba({},{},{},{})",
            self.r,
            self.g,
            self.b,
            f32::from(self.a) / 255.
        )
    }
}
impl From<[u8; 4]> for Rgba8 {
    fn from([r, g, b, a]: [u8; 4]) -> Self {
        Self { r, g, b, a }
    }
}
impl From<Rgba8> for [u8; 4] {
    fn from(c: Rgba8) -> Self {
        [c.r, c.g, c.b, c.a]
    }
}

macro_rules! colors {
    ($name:ident { $($field:ident),+ $(,)? }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub struct $name<C = Rgba8> { $(pub $field: C),+ }
        impl<C: Copy> $name<C> {
            pub fn map_color<U>(&self, f: impl Fn(C) -> U) -> $name<U> {
                $name { $($field: f(self.$field)),+ }
            }
        }
    };
}
colors!(SemanticPalette {
    surface,
    card,
    ink,
    muted,
    grid,
    accent,
    selection,
    hover,
    focus,
    branch_default,
    danger,
    warning,
    splice,
    success,
    merge,
    lasso,
    external_drop
});
impl SemanticPalette {
    pub fn high_contrast_light() -> Self {
        Self {
            surface: Rgba8::from_hex(0xffffff),
            card: Rgba8::from_hex(0xffffff),
            ink: Rgba8::from_hex(0x000000),
            muted: Rgba8::from_hex(0x39465a),
            grid: Rgba8::from_hex(0x515961),
            accent: Rgba8::from_hex(0x103e9e),
            selection: Rgba8::from_hex(0x142c92),
            hover: Rgba8::from_hex(0x005478),
            focus: Rgba8::from_hex(0x321899),
            branch_default: Rgba8::from_hex(0x283c5e),
            danger: Rgba8::from_hex(0x990024),
            warning: Rgba8::from_hex(0x713d00),
            success: Rgba8::from_hex(0x005438),
            splice: Rgba8::from_hex(0x853000),
            merge: Rgba8::from_hex(0x662283),
            lasso: Rgba8::from_hex(0x005550),
            external_drop: Rgba8::from_hex(0x004581),
        }
    }
    pub fn high_contrast_dark() -> Self {
        Self {
            surface: Rgba8::from_hex(0),
            card: Rgba8::from_hex(0),
            ink: Rgba8::from_hex(0xffffff),
            grid: Rgba8::from_hex(0x969da8),
            ..Self::dark()
        }
    }
    pub fn light() -> Self {
        Self {
            surface: Rgba8::from_hex(0xf7f9fc),
            card: Rgba8::from_hex(0xffffff),
            ink: Rgba8::from_hex(0x182b44),
            muted: Rgba8::from_hex(0x60738b),
            grid: Rgba8::from_hex(0xdce3ef),
            accent: Rgba8::from_hex(0x2861c5),
            selection: Rgba8::from_hex(0x2059ce),
            hover: Rgba8::from_hex(0x1687af),
            focus: Rgba8::from_hex(0x1646ac),
            branch_default: Rgba8::from_hex(0x7186a3),
            danger: Rgba8::from_hex(0xc53445),
            warning: Rgba8::from_hex(0xb36204),
            splice: Rgba8::from_hex(0xb36204),
            success: Rgba8::from_hex(0x08815b),
            merge: Rgba8::from_hex(0x8042bd),
            lasso: Rgba8::from_hex(0x007b78),
            external_drop: Rgba8::from_hex(0x146ca6),
        }
    }
    pub fn dark() -> Self {
        Self {
            surface: Rgba8::from_hex(0x141c28),
            card: Rgba8::from_hex(0x212d3d),
            ink: Rgba8::from_hex(0xedf2fc),
            muted: Rgba8::from_hex(0xa1b3cd),
            grid: Rgba8::from_hex(0x303f54),
            accent: Rgba8::from_hex(0x88baff),
            selection: Rgba8::from_hex(0x75acff),
            hover: Rgba8::from_hex(0x74d6f9),
            focus: Rgba8::from_hex(0xb0cdff),
            branch_default: Rgba8::from_hex(0x8ea6c6),
            danger: Rgba8::from_hex(0xff838f),
            warning: Rgba8::from_hex(0xffbd64),
            splice: Rgba8::from_hex(0xffbd64),
            success: Rgba8::from_hex(0x60dbac),
            merge: Rgba8::from_hex(0xd4a0ff),
            lasso: Rgba8::from_hex(0x57dccc),
            external_drop: Rgba8::from_hex(0x77cfff),
        }
    }
}
colors!(SurfacePalette {
    background,
    card,
    border,
    ink,
    muted,
    grid,
    grid_major
});
colors!(LabelPalette {
    background,
    border,
    text
});
colors!(InteractionPalette {
    accent,
    selection,
    hover,
    focus,
    guide,
    marquee_fill,
    marquee_stroke,
    lasso_fill,
    lasso_stroke,
    cut_line,
    handle_fill,
    handle_stroke
});
colors!(DropPalette {
    insert,
    attach,
    merge_fill,
    merge_stroke,
    container_fill,
    container_stroke,
    splice,
    external_fill,
    external_stroke
});
colors!(MiniMapPalette {
    background,
    border,
    container,
    node,
    node_selected,
    edge,
    viewport_fill,
    viewport_stroke
});
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CanvasPalette<C = Rgba8> {
    pub surface: SurfacePalette<C>,
    pub edges: EdgeInkPalette<C>,
    pub labels: LabelPalette<C>,
    pub interaction: InteractionPalette<C>,
    pub drop: DropPalette<C>,
    pub minimap: MiniMapPalette<C>,
}
impl<C: Copy> CanvasPalette<C> {
    pub fn map_color<U>(&self, f: impl Fn(C) -> U) -> CanvasPalette<U> {
        CanvasPalette {
            surface: self.surface.map_color(&f),
            edges: self.edges.map_color(&f),
            labels: self.labels.map_color(&f),
            interaction: self.interaction.map_color(&f),
            drop: self.drop.map_color(&f),
            minimap: self.minimap.map_color(&f),
        }
    }
}
impl CanvasPalette {
    pub fn high_contrast_light() -> Self {
        Self::high_contrast(SemanticPalette::high_contrast_light())
    }
    pub fn high_contrast_dark() -> Self {
        Self::high_contrast(SemanticPalette::high_contrast_dark())
    }
    fn high_contrast(p: SemanticPalette) -> Self {
        let mut palette = Self::from_semantic(p);
        palette.edges.proxied = p.muted;
        palette.minimap.edge = p.branch_default;
        palette.surface.border = p.muted;
        palette.labels.border = p.muted;
        palette.minimap.border = p.muted;
        palette
    }
    pub fn light() -> Self {
        Self::from_semantic(SemanticPalette::light())
    }
    pub fn dark() -> Self {
        Self::from_semantic(SemanticPalette::dark())
    }
    pub fn from_semantic(p: SemanticPalette) -> Self {
        let border = p.card.mix(p.muted, 0.36);
        Self {
            surface: SurfacePalette {
                background: p.surface,
                card: p.card,
                border,
                ink: p.ink,
                muted: p.muted,
                grid: p.grid,
                grid_major: p.grid.mix(p.muted, 0.3),
            },
            edges: EdgeInkPalette {
                background: p.surface,
                structural: p.branch_default,
                flow: p.muted,
                reference: p.accent,
                proxied: p.muted.with_alpha(170),
                selected: p.selection,
                hover: p.hover,
                cut: p.danger,
                splice: p.splice,
                attach: p.accent,
                valid: p.success,
                invalid: p.danger,
            },
            labels: LabelPalette {
                background: p.card,
                border,
                text: p.ink,
            },
            interaction: InteractionPalette {
                accent: p.accent,
                selection: p.selection,
                hover: p.hover,
                focus: p.focus,
                guide: p.accent,
                marquee_fill: p.selection.with_alpha(32),
                marquee_stroke: p.selection,
                lasso_fill: p.lasso.with_alpha(32),
                lasso_stroke: p.lasso,
                cut_line: p.danger,
                handle_fill: p.card,
                handle_stroke: p.accent,
            },
            drop: DropPalette {
                insert: p.success,
                attach: p.accent,
                merge_fill: p.merge.with_alpha(38),
                merge_stroke: p.merge,
                container_fill: p.accent.with_alpha(28),
                container_stroke: p.accent,
                splice: p.splice,
                external_fill: p.card.mix(p.external_drop, 0.16).with_alpha(232),
                external_stroke: p.external_drop,
            },
            minimap: MiniMapPalette {
                background: p.card.with_alpha(245),
                border,
                container: p.muted.with_alpha(48),
                node: p.muted,
                node_selected: p.selection,
                edge: p.branch_default.with_alpha(168),
                viewport_fill: p.accent.with_alpha(28),
                viewport_stroke: p.accent,
            },
        }
    }
}

#[test]
fn high_contrast_strokes_meet_wcag_aaa() {
    fn luminance(c: Rgba8) -> f64 {
        assert_eq!(c.a, 255);
        let [r, g, b] = [c.r, c.g, c.b].map(|v| {
            let x = f64::from(v) / 255.;
            if x <= 0.04045 {
                x / 12.92
            } else {
                ((x + 0.055) / 1.055).powf(2.4)
            }
        });
        0.2126 * r + 0.7152 * g + 0.0722 * b
    }
    for (s, p) in [
        (
            SemanticPalette::high_contrast_light(),
            CanvasPalette::high_contrast_light(),
        ),
        (
            SemanticPalette::high_contrast_dark(),
            CanvasPalette::high_contrast_dark(),
        ),
    ] {
        let i = p.interaction;
        let d = p.drop;
        let m = p.minimap;
        let e = p.edges;
        for c in [
            s.ink,
            s.muted,
            s.grid,
            s.accent,
            s.selection,
            s.hover,
            s.focus,
            s.branch_default,
            s.danger,
            s.warning,
            s.success,
            s.splice,
            s.merge,
            s.lasso,
            s.external_drop,
            p.surface.border,
            p.surface.grid_major,
            p.labels.border,
            p.labels.text,
            e.structural,
            e.flow,
            e.reference,
            e.proxied,
            e.selected,
            e.hover,
            e.cut,
            e.splice,
            e.attach,
            e.valid,
            e.invalid,
            i.accent,
            i.selection,
            i.hover,
            i.focus,
            i.guide,
            i.marquee_stroke,
            i.lasso_stroke,
            i.cut_line,
            i.handle_stroke,
            d.insert,
            d.attach,
            d.merge_stroke,
            d.container_stroke,
            d.splice,
            d.external_stroke,
            m.border,
            m.node,
            m.node_selected,
            m.edge,
            m.viewport_stroke,
        ] {
            let (a, b) = (luminance(c), luminance(s.surface));
            let contrast = (a.max(b) + 0.05) / (a.min(b) + 0.05);
            assert!(
                contrast >= 7.,
                "{c:?} on {:?} has contrast {contrast}",
                s.surface
            );
        }
    }
}
