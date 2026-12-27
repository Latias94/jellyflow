use crate::{
    ConnectionPreview, EdgeId, EdgeKind, EdgeMarkerKind, EdgePaintItem, EdgeVisualRole,
    InteractionPresentation, NodeId, PortId, StrokeCap, SummaryBracketPaintItem, ViewEdgeId,
    ViewSize,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum ConnectHandleVisualStyle {
    #[default]
    Progressive,
    AlwaysPlus,
    DotOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum ConnectHandleGlyph {
    #[default]
    Plus,
    DirectionalArrow,
    /// Suppresses the interior glyph so handles expand cleanly without a symbol.
    None,
}

/// Backend-specific interaction overlay paint hints separated from user-configurable chrome
/// dimensions so adapters can apply their renderer defaults without duplicating a mirror struct.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct OverlayRenderHints {
    /// Background and accent ring `(outset, width)` pairs.
    pub focus_rings: [(f32, f32); 2],
    pub focus_replaces_hover: bool,
    pub group_rest_opacity: f32,
    pub reconnect_border_width: f32,
    pub connect_halo: bool,
    pub hover_ring_opacity: f32,
    pub lift_ring_opacity: f32,
    pub emphasis_wash_opacity: f32,
}

impl Default for OverlayRenderHints {
    fn default() -> Self {
        Self::gpui_defaults()
    }
}

impl OverlayRenderHints {
    #[must_use]
    pub const fn gpui_defaults() -> Self {
        Self {
            focus_rings: [(5., 5.), (4., 2.)],
            focus_replaces_hover: true,
            group_rest_opacity: 0.55,
            reconnect_border_width: 1.75,
            connect_halo: true,
            hover_ring_opacity: 0.34,
            lift_ring_opacity: 0.52,
            emphasis_wash_opacity: 0.16,
        }
    }

    #[must_use]
    pub const fn egui_defaults() -> Self {
        Self {
            focus_rings: [(0., 2.), (2., 2.)],
            focus_replaces_hover: false,
            group_rest_opacity: 0.6,
            reconnect_border_width: 1.,
            connect_halo: false,
            hover_ring_opacity: 0.32,
            lift_ring_opacity: 0.55,
            emphasis_wash_opacity: 0.12,
        }
    }
}

/// Screen-space interaction visuals. Handle hit radii remain controlled by the profile.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct CanvasChromeStyle {
    pub overlay: OverlayRenderHints,
    pub resize_handle_radius: f32,
    pub resize_handle_corner_radius: f32,
    pub resize_handle_border_width: f32,
    pub bend_handle_radius: f32,
    pub reconnect_knob_radius: f32,
    pub connect_handle_border_width: f32,
    pub connect_handle_visual_style: ConnectHandleVisualStyle,
    pub connect_handle_hover_glyph: ConnectHandleGlyph,
    pub handle_hover_scale: f32,
    pub marquee_corner_radius: f32,
    pub marquee_border_width: f32,
    pub dimmed_edge_opacity: f32,
    pub dimmed_minimap_opacity: f32,
    pub dimmed_label_opacity: f32,
    pub edge_label_corner_radius: f32,
    pub edge_label_font_size: f32,
    pub edge_label_padding_x: f32,
    pub edge_label_padding_y: f32,
}

impl Default for CanvasChromeStyle {
    fn default() -> Self {
        Self::gpui_defaults()
    }
}

impl CanvasChromeStyle {
    #[must_use]
    pub const fn gpui_defaults() -> Self {
        let hints = OverlayRenderHints::gpui_defaults();
        Self {
            overlay: hints,
            resize_handle_radius: 4.0,
            resize_handle_corner_radius: 2.0,
            resize_handle_border_width: 1.5,
            bend_handle_radius: 5.0,
            reconnect_knob_radius: 4.5,
            connect_handle_border_width: 1.5,
            connect_handle_visual_style: ConnectHandleVisualStyle::Progressive,
            connect_handle_hover_glyph: ConnectHandleGlyph::Plus,
            handle_hover_scale: 1.22,
            marquee_corner_radius: 3.0,
            marquee_border_width: 1.5,
            dimmed_edge_opacity: 0.20,
            dimmed_minimap_opacity: 0.22,
            dimmed_label_opacity: 0.28,
            edge_label_corner_radius: 99.0,
            edge_label_font_size: 10.5,
            edge_label_padding_x: 6.5,
            edge_label_padding_y: 2.5,
        }
    }

    /// Label fields absent from the egui chrome schema inherit the GPUI preset.
    #[must_use]
    pub const fn egui_defaults() -> Self {
        let hints = OverlayRenderHints::egui_defaults();
        Self {
            overlay: hints,
            resize_handle_radius: 3.5,
            resize_handle_corner_radius: 2.0,
            resize_handle_border_width: 1.0,
            bend_handle_radius: 4.5,
            reconnect_knob_radius: 5.0,
            connect_handle_border_width: 1.25,
            handle_hover_scale: 1.22,
            marquee_corner_radius: 3.0,
            marquee_border_width: 1.25,
            dimmed_edge_opacity: 0.24,
            dimmed_minimap_opacity: 0.28,
            ..Self::gpui_defaults()
        }
    }

    #[must_use]
    pub const fn with_overlay_hints(mut self, hints: OverlayRenderHints) -> Self {
        self.overlay = hints;
        self
    }
    #[must_use]
    pub const fn with_focus_rings(mut self, rings: [(f32, f32); 2]) -> Self {
        self.overlay.focus_rings = rings;
        self
    }

    #[must_use]
    pub const fn with_focus_replaces_hover(mut self, value: bool) -> Self {
        self.overlay.focus_replaces_hover = value;
        self
    }

    #[must_use]
    pub const fn with_group_rest_opacity(mut self, value: f32) -> Self {
        self.overlay.group_rest_opacity = value;
        self
    }

    #[must_use]
    pub const fn with_reconnect_border_width(mut self, value: f32) -> Self {
        self.overlay.reconnect_border_width = value;
        self
    }

    #[must_use]
    pub const fn with_connect_halo(mut self, value: bool) -> Self {
        self.overlay.connect_halo = value;
        self
    }

    #[must_use]
    pub const fn with_hover_ring_opacity(mut self, value: f32) -> Self {
        self.overlay.hover_ring_opacity = value;
        self
    }

    #[must_use]
    pub const fn with_lift_ring_opacity(mut self, value: f32) -> Self {
        self.overlay.lift_ring_opacity = value;
        self
    }

    #[must_use]
    pub const fn with_emphasis_wash_opacity(mut self, value: f32) -> Self {
        self.overlay.emphasis_wash_opacity = value;
        self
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
        value: ConnectHandleVisualStyle,
    ) -> Self {
        self.connect_handle_visual_style = value;
        self
    }

    #[must_use]
    pub const fn with_connect_handle_hover_glyph(mut self, value: ConnectHandleGlyph) -> Self {
        self.connect_handle_hover_glyph = value;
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

/// Minimap panel shadow in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct MiniMapShadow<C = [u8; 4]> {
    pub offset_x: f32,
    pub offset_y: f32,
    pub blur_radius: f32,
    pub spread_radius: f32,
    pub color: C,
}

impl Default for MiniMapShadow<[u8; 4]> {
    fn default() -> Self {
        Self::new(0.0, 4.0, 14.0, 0.0, [9, 12, 16, 41])
    }
}

impl<C> MiniMapShadow<C> {
    #[must_use]
    pub const fn new(
        offset_x: f32,
        offset_y: f32,
        blur_radius: f32,
        spread_radius: f32,
        color: C,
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
    pub const fn with_offset(mut self, x: f32, y: f32) -> Self {
        self.offset_x = x;
        self.offset_y = y;
        self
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
    pub fn with_color(mut self, value: C) -> Self {
        self.color = value;
        self
    }

    #[must_use]
    pub fn map_color<D>(self, f: impl FnOnce(C) -> D) -> MiniMapShadow<D> {
        MiniMapShadow {
            offset_x: self.offset_x,
            offset_y: self.offset_y,
            blur_radius: self.blur_radius,
            spread_radius: self.spread_radius,
            color: f(self.color),
        }
    }
}

/// Paint only. Panel geometry belongs to [crate::MiniMapLayout].
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct MiniMapStyle<C = crate::Rgba8> {
    pub corner_radius: f32,
    pub border_width: f32,
    pub shadow: Option<MiniMapShadow<C>>,
    pub top_rim: Option<C>,
    pub node_corner_radius: f32,
    pub viewport_corner_radius: f32,
    pub viewport_border_width: f32,
    pub edge_width: f32,
}

impl<C> Default for MiniMapStyle<C> {
    fn default() -> Self {
        Self::gpui_defaults()
    }
}

impl<C> MiniMapStyle<C> {
    #[must_use]
    pub const fn gpui_defaults() -> Self {
        Self {
            corner_radius: 10.0,
            border_width: 1.0,
            shadow: None,
            top_rim: None,
            node_corner_radius: 2.0,
            viewport_corner_radius: 3.0,
            viewport_border_width: 1.5,
            edge_width: 1.0,
        }
    }

    #[must_use]
    pub const fn egui_defaults() -> Self {
        let mut style = Self::gpui_defaults();
        style.viewport_border_width = 1.4;
        style.edge_width = 0.75;
        style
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
    pub fn with_shadow(mut self, value: impl Into<Option<MiniMapShadow<C>>>) -> Self {
        self.shadow = value.into();
        self
    }

    #[must_use]
    pub fn with_top_rim(mut self, value: impl Into<Option<C>>) -> Self {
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
    pub const fn with_edge_width(mut self, value: f32) -> Self {
        self.edge_width = value;
        self
    }

    #[must_use]
    pub fn map_color<D>(self, mut f: impl FnMut(C) -> D) -> MiniMapStyle<D> {
        MiniMapStyle {
            corner_radius: self.corner_radius,
            border_width: self.border_width,
            shadow: self.shadow.map(|shadow| shadow.map_color(&mut f)),
            top_rim: self.top_rim.map(f),
            node_corner_radius: self.node_corner_radius,
            viewport_corner_radius: self.viewport_corner_radius,
            viewport_border_width: self.viewport_border_width,
            edge_width: self.edge_width,
        }
    }
}

/// Custom per-node minimap fill, border, and top accent strip colors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct MiniMapNodeStyle<C = [u8; 4]> {
    pub fill: Option<C>,
    pub border: Option<C>,
    pub accent_bar: Option<C>,
}

impl<C> Default for MiniMapNodeStyle<C> {
    fn default() -> Self {
        Self {
            fill: None,
            border: None,
            accent_bar: None,
        }
    }
}

impl<C> MiniMapNodeStyle<C> {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            fill: None,
            border: None,
            accent_bar: None,
        }
    }

    #[must_use]
    pub fn with_fill(mut self, color: C) -> Self {
        self.fill = Some(color);
        self
    }

    #[must_use]
    pub fn with_border(mut self, color: C) -> Self {
        self.border = Some(color);
        self
    }

    #[must_use]
    pub fn with_accent_bar(mut self, color: C) -> Self {
        self.accent_bar = Some(color);
        self
    }

    #[must_use]
    pub fn map_color<D>(self, mut f: impl FnMut(C) -> D) -> MiniMapNodeStyle<D> {
        MiniMapNodeStyle {
            fill: self.fill.map(&mut f),
            border: self.border.map(&mut f),
            accent_bar: self.accent_bar.map(f),
        }
    }
}

/// Additional stroke painted behind an edge. `width_px` is **total extra stroke diameter** in
/// logical pixels (capped at [`crate::MAX_HALO_WIDTH_PX`]; half is added to each side via
/// [`crate::halo_per_side_spread_px`]).
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct EdgeHalo<C = [u8; 4]> {
    pub color: C,
    pub width_px: f32,
    pub opacity: f32,
}

impl<C> EdgeHalo<C> {
    /// Creates a halo using the canonical default width (`5.5` logical px total extra diameter)
    /// and full opacity (`1.0`).
    #[must_use]
    pub const fn new(color: C) -> Self {
        Self {
            color,
            width_px: 5.5,
            opacity: 1.0,
        }
    }

    #[must_use]
    pub fn with_color(mut self, color: C) -> Self {
        self.color = color;
        self
    }

    #[must_use]
    pub const fn with_width(mut self, width_px: f32) -> Self {
        self.width_px = width_px;
        self
    }

    #[must_use]
    pub const fn with_opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity;
        self
    }

    #[must_use]
    pub fn map_color<D>(self, f: impl FnOnce(C) -> D) -> EdgeHalo<D> {
        EdgeHalo {
            color: f(self.color),
            width_px: self.width_px,
            opacity: self.opacity,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum LabelKnockout {
    #[default]
    Inherit,
    Disabled,
    Padding(f32),
}
impl LabelKnockout {
    pub fn padding(self) -> Option<f32> {
        match self {
            Self::Inherit => Some(1.),
            Self::Padding(p) if p.is_finite() && p >= 0. => Some(p),
            _ => None,
        }
    }
}

/// An explicit reset discards a retained value and restores the role default.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EdgeStyleField {
    Color,
    TargetColor,
    Width,
    EndWidth,
    Dash,
    Animated,
    Speed,
    Opacity,
    Cap,
    SourceMarker,
    TargetMarker,
    MarkerScale,
    MarkerColor,
    SourceMarkerColor,
    TargetMarkerColor,
    Halo,
    EndpointBackoff,
}

/// Visual override for an edge, summary bracket, or live connection preview.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct EdgeStyle<C = [u8; 4]> {
    pub color: Option<C>,
    pub target_color: Option<C>,
    pub width: Option<f32>,
    pub end_width: Option<f32>,
    /// `None` inherits the canvas/role dash policy, `Some(None)` forces a solid stroke,
    /// and `Some(Some((on_px, off_px)))` forces explicit dashes.
    pub dash: Option<Option<(f32, f32)>>,
    pub animated: Option<bool>,
    pub speed: Option<f32>,
    pub opacity: Option<f32>,
    pub cap: Option<StrokeCap>,
    pub source_marker: Option<EdgeMarkerKind>,
    pub target_marker: Option<EdgeMarkerKind>,
    pub marker_scale: Option<f32>,
    pub marker_color: Option<C>,
    pub source_marker_color: Option<C>,
    pub target_marker_color: Option<C>,
    pub source_backoff_px: f32,
    pub target_backoff_px: f32,
    /// `None` inherits the role's default halo, `Some(None)` suppresses it, and
    /// `Some(Some(halo))` applies a custom halo.
    pub halo: Option<Option<EdgeHalo<C>>>,
    /// Extra screen-space clearance around measured labels in logical pixels.
    pub label_knockout: LabelKnockout,
    resets: u32,
}

impl<C> Default for EdgeStyle<C> {
    fn default() -> Self {
        Self::new()
    }
}

impl<C> EdgeStyle<C> {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            color: None,
            target_color: None,
            width: None,
            end_width: None,
            dash: None,
            animated: None,
            speed: None,
            opacity: None,
            cap: None,
            source_marker: None,
            target_marker: None,
            marker_scale: None,
            marker_color: None,
            source_marker_color: None,
            target_marker_color: None,
            source_backoff_px: 0.0,
            target_backoff_px: 0.0,
            halo: None,
            label_knockout: LabelKnockout::Inherit,
            resets: 0,
        }
    }

    #[must_use]
    pub fn with_color(mut self, color: C) -> Self {
        self.color = Some(color);
        self
    }

    #[must_use]
    pub fn with_gradient(mut self, source: C, target: C) -> Self {
        self.color = Some(source);
        self.target_color = Some(target);
        self
    }

    #[must_use]
    pub const fn with_width(mut self, width_px: f32) -> Self {
        self.width = Some(width_px);
        self
    }

    #[must_use]
    pub const fn with_taper(mut self, start_width_px: f32, end_width_px: f32) -> Self {
        self.width = Some(start_width_px);
        self.end_width = Some(end_width_px);
        self
    }

    #[must_use]
    pub const fn with_dash(mut self, dash_px: f32, gap_px: f32) -> Self {
        self.dash = Some(Some((dash_px, gap_px)));
        self
    }

    #[must_use]
    pub const fn with_solid(mut self) -> Self {
        self.dash = Some(None);
        self
    }

    #[must_use]
    pub const fn with_animated(mut self, animated: bool) -> Self {
        self.animated = Some(animated);
        self
    }

    #[must_use]
    pub const fn with_speed(mut self, speed_px_per_sec: f32) -> Self {
        self.speed = Some(speed_px_per_sec);
        self
    }

    #[must_use]
    pub const fn with_opacity(mut self, opacity: f32) -> Self {
        self.opacity = Some(opacity);
        self
    }

    #[must_use]
    pub const fn with_cap(mut self, cap: StrokeCap) -> Self {
        self.cap = Some(cap);
        self
    }

    #[must_use]
    pub const fn with_markers(mut self, source: EdgeMarkerKind, target: EdgeMarkerKind) -> Self {
        self.source_marker = Some(source);
        self.target_marker = Some(target);
        self
    }

    #[must_use]
    pub const fn with_source_marker(mut self, marker: EdgeMarkerKind) -> Self {
        self.source_marker = Some(marker);
        self
    }

    #[must_use]
    pub const fn with_target_marker(mut self, marker: EdgeMarkerKind) -> Self {
        self.target_marker = Some(marker);
        self
    }

    #[must_use]
    pub const fn with_marker_scale(mut self, scale: f32) -> Self {
        self.marker_scale = Some(scale);
        self
    }

    #[must_use]
    pub fn with_marker_color(mut self, color: C) -> Self {
        self.marker_color = Some(color);
        self
    }

    #[must_use]
    pub fn with_source_marker_color(mut self, color: C) -> Self {
        self.source_marker_color = Some(color);
        self
    }

    #[must_use]
    pub fn with_target_marker_color(mut self, color: C) -> Self {
        self.target_marker_color = Some(color);
        self
    }

    #[must_use]
    pub const fn with_endpoint_backoff(mut self, source_px: f32, target_px: f32) -> Self {
        self.resets |= 1 << EdgeStyleField::EndpointBackoff as u32;
        self.source_backoff_px = source_px;
        self.target_backoff_px = target_px;
        self
    }

    #[must_use]
    pub fn with_halo(mut self, halo: EdgeHalo<C>) -> Self {
        self.halo = Some(Some(halo));
        self
    }

    #[must_use]
    pub fn without_halo(mut self) -> Self {
        self.halo = Some(None);
        self
    }

    /// Negative or non-finite padding disables label knockout.
    #[must_use]
    pub fn with_label_knockout(mut self, padding_px: f32) -> Self {
        self.label_knockout = if padding_px.is_finite() && padding_px >= 0. {
            LabelKnockout::Padding(padding_px)
        } else {
            LabelKnockout::Disabled
        };
        self
    }
    #[must_use]
    pub fn without_label_knockout(mut self) -> Self {
        self.label_knockout = LabelKnockout::Disabled;
        self
    }
    /// Reset this field even when its previous value was explicitly set.
    #[must_use]
    pub fn reset(mut self, field: EdgeStyleField) -> Self {
        self.resets |= 1 << field as u32;
        match field {
            EdgeStyleField::Color => self.color = None,
            EdgeStyleField::TargetColor => self.target_color = None,
            EdgeStyleField::Width => self.width = None,
            EdgeStyleField::EndWidth => self.end_width = None,
            EdgeStyleField::Dash => self.dash = None,
            EdgeStyleField::Animated => self.animated = None,
            EdgeStyleField::Speed => self.speed = None,
            EdgeStyleField::Opacity => self.opacity = None,
            EdgeStyleField::Cap => self.cap = None,
            EdgeStyleField::SourceMarker => self.source_marker = None,
            EdgeStyleField::TargetMarker => self.target_marker = None,
            EdgeStyleField::MarkerScale => self.marker_scale = None,
            EdgeStyleField::MarkerColor => self.marker_color = None,
            EdgeStyleField::SourceMarkerColor => self.source_marker_color = None,
            EdgeStyleField::TargetMarkerColor => self.target_marker_color = None,
            EdgeStyleField::Halo => self.halo = None,
            EdgeStyleField::EndpointBackoff => {
                self.source_backoff_px = 0.;
                self.target_backoff_px = 0.;
            }
        }
        self
    }
    pub(crate) fn resets(&self, field: EdgeStyleField) -> bool {
        self.resets & (1 << field as u32) != 0
    }
    /// Absent fields inherit unless reset. Explicit values (including false,
    /// zero opacity, solid dashes, disabled markers and halos) always win.
    #[must_use]
    pub fn merge_over_retained(retained: &Self, overrides: &Self) -> Self
    where
        C: Copy,
    {
        let mut merged = *overrides;
        let inherit = |field: EdgeStyleField| !overrides.resets(field);
        macro_rules! merge {
            ($($field:ident: $variant:ident),+ $(,)?) => { $(
                if merged.$field.is_none() && inherit(EdgeStyleField::$variant) {
                    merged.$field = retained.$field;
                }
            )+ };
        }
        merge! {
            color: Color,
            target_color: TargetColor,
            width: Width,
            end_width: EndWidth,
            dash: Dash,
            animated: Animated,
            speed: Speed,
            opacity: Opacity,
            cap: Cap,
            source_marker: SourceMarker,
            target_marker: TargetMarker,
            marker_scale: MarkerScale,
            marker_color: MarkerColor,
            source_marker_color: SourceMarkerColor,
            target_marker_color: TargetMarkerColor,
            halo: Halo,
        }
        if inherit(EdgeStyleField::EndpointBackoff) {
            if merged.source_backoff_px == 0. {
                merged.source_backoff_px = retained.source_backoff_px;
            }
            if merged.target_backoff_px == 0. {
                merged.target_backoff_px = retained.target_backoff_px;
            }
        }
        if merged.label_knockout == LabelKnockout::Inherit {
            merged.label_knockout = retained.label_knockout;
        }
        merged.resets |= retained.resets;
        merged
    }

    #[must_use]
    pub fn map_color<D>(self, mut f: impl FnMut(C) -> D) -> EdgeStyle<D> {
        EdgeStyle {
            color: self.color.map(&mut f),
            target_color: self.target_color.map(&mut f),
            width: self.width,
            end_width: self.end_width,
            dash: self.dash,
            animated: self.animated,
            speed: self.speed,
            opacity: self.opacity,
            cap: self.cap,
            source_marker: self.source_marker,
            target_marker: self.target_marker,
            marker_scale: self.marker_scale,
            marker_color: self.marker_color.map(&mut f),
            source_marker_color: self.source_marker_color.map(&mut f),
            target_marker_color: self.target_marker_color.map(&mut f),
            source_backoff_px: self.source_backoff_px,
            target_backoff_px: self.target_backoff_px,
            halo: self.halo.map(|opt| opt.map(|h| h.map_color(&mut f))),
            label_knockout: self.label_knockout,
            resets: self.resets,
        }
    }
}

/// Borrowed paint facts. Previews never copy a path and ghosts need no graph lookup.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub enum EdgeStyleTarget<'a> {
    Edge {
        item: &'a EdgePaintItem,
        role: EdgeVisualRole,
    },
    SharedTrunk {
        item: &'a crate::SharedTrunkPaintItem,
        role: EdgeVisualRole,
    },
    ExitingEdge {
        item: &'a crate::ExitingEdgeItem,
    },
    ExitingTrunk {
        item: &'a crate::ExitingTrunkItem,
    },
    SummaryBracket {
        item: &'a SummaryBracketPaintItem,
    },
    ConnectionPreview {
        source: NodeId,
        target: Option<NodeId>,
        kind: super::ConnectionPreviewKind,
        valid: bool,
        source_port: Option<PortId>,
        target_port: Option<PortId>,
        reconnecting_edge: Option<EdgeId>,
    },
}
impl<'a> EdgeStyleTarget<'a> {
    pub fn from_edge_item(item: &'a EdgePaintItem, presentation: &InteractionPresentation) -> Self {
        Self::Edge {
            item,
            role: crate::resolve_edge_visual_state(item, presentation),
        }
    }
    pub fn from_trunk(item: &'a crate::SharedTrunkPaintItem) -> Self {
        Self::SharedTrunk {
            item,
            role: if item.all_dimmed {
                EdgeVisualRole::Dimmed
            } else {
                EdgeVisualRole::Default
            },
        }
    }
    pub fn from_summary_bracket(item: &'a SummaryBracketPaintItem) -> Self {
        Self::SummaryBracket { item }
    }
    pub fn from_connection_preview(p: &ConnectionPreview) -> Self {
        let target = p.target.as_ref();
        Self::ConnectionPreview {
            source: p.from.node,
            target: target.map(|(e, _)| e.node),
            kind: p.kind,
            valid: target.is_some_and(|(_, d)| d.is_allowed()),
            source_port: p.from.anchor.port_id(),
            target_port: target.and_then(|(e, _)| e.anchor.port_id()),
            reconnecting_edge: p.reconnecting_edge,
        }
    }
    pub fn role(&self) -> EdgeVisualRole {
        match *self {
            Self::Edge { role, .. } | Self::SharedTrunk { role, .. } => role,
            Self::SummaryBracket { item } => crate::resolve_summary_bracket_visual_state(item),
            Self::ExitingTrunk { item } => Self::from_trunk(&item.trunk).role(),
            // Preview validity affects color, independently of selection feedback.
            Self::ConnectionPreview { .. } | Self::ExitingEdge { .. } => EdgeVisualRole::Default,
        }
    }
    pub fn authored_edge(&self) -> Option<EdgeId> {
        if let Self::Edge { item, .. } = self {
            item.authored_edge()
        } else {
            None
        }
    }
    pub fn is_derived_structural(&self) -> bool {
        matches!(self, Self::Edge { item, .. } if matches!(item.view_edge, ViewEdgeId::Structural(_)))
    }
    pub fn kind(&self) -> EdgeKind {
        match *self {
            Self::Edge { item, .. } => item.kind,
            Self::SharedTrunk { item, .. } => item.kind,
            Self::ExitingEdge { item } => item.kind,
            Self::ExitingTrunk { item } => item.trunk.kind,
            Self::SummaryBracket { .. } => EdgeKind::Structural,
            Self::ConnectionPreview { kind, .. } => kind,
        }
    }
    /// Endpoint ports for a live authored edge or a preview, including free ends.
    pub fn ports<S: crate::GraphSource + ?Sized>(
        &self,
        source: &S,
    ) -> Option<(Option<PortId>, Option<PortId>)> {
        self.preview_ports().or_else(|| {
            let edge = source.edge(self.authored_edge()?)?;
            Some((edge.source_anchor.port_id(), edge.target_anchor.port_id()))
        })
    }
    pub fn preview_ports(&self) -> Option<(Option<PortId>, Option<PortId>)> {
        if let Self::ConnectionPreview {
            source_port,
            target_port,
            ..
        } = *self
        {
            Some((source_port, target_port))
        } else {
            None
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MinHitSizes {
    pub host_part: ViewSize,
    pub adornment: ViewSize,
    pub edge_label: ViewSize,
}
impl MinHitSizes {
    pub const ZERO: Self = Self::uniform(ViewSize::ZERO);
    pub const COMFORTABLE: Self = Self::uniform(ViewSize::new(24., 24.));
    pub const fn uniform(size: ViewSize) -> Self {
        Self {
            host_part: size,
            adornment: size,
            edge_label: size,
        }
    }
}
impl Default for MinHitSizes {
    fn default() -> Self {
        Self::ZERO
    }
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContainerHullStyle<C = crate::Rgba8> {
    pub fill: Option<C>,
    pub stroke: Option<C>,
    pub stroke_width: f32,
    pub dash: Option<[f32; 2]>,
}
impl<C> Default for ContainerHullStyle<C> {
    fn default() -> Self {
        Self {
            fill: None,
            stroke: None,
            stroke_width: 1.,
            dash: None,
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct NodeChromeHint {
    /// Card radius in pane-local logical pixels, valid for the current frame only.
    pub corner_radius: Option<f32>,
}
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum ContainerHullOverride<C = crate::Rgba8> {
    #[default]
    Inherit,
    Hide,
    Style(ContainerHullStyle<C>),
}
pub fn resolve_container_hull<C: Copy>(
    global: Option<&ContainerHullStyle<C>>,
    local: ContainerHullOverride<C>,
) -> Option<ContainerHullStyle<C>> {
    match local {
        ContainerHullOverride::Inherit => global.copied(),
        ContainerHullOverride::Hide => None,
        ContainerHullOverride::Style(s) => Some(s),
    }
}
pub fn should_dim_edge_label(
    selected: bool,
    hovered: bool,
    attach_target: bool,
    dimmed: bool,
) -> bool {
    dimmed && !(selected || hovered || attach_target)
}
pub fn concentric_radius_for_rect(card_radius: f32, outset: f32, rect: crate::ViewRect) -> f32 {
    if ![card_radius, outset, rect.size.width, rect.size.height]
        .into_iter()
        .all(f32::is_finite)
    {
        return 0.;
    }
    concentric_radius(card_radius, outset)
        .min(rect.size.width.min(rect.size.height) * 0.5)
        .max(0.)
}
pub fn concentric_radius(card_radius: f32, outset: f32) -> f32 {
    (card_radius.max(0.) + outset).max(0.)
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OffscreenIndicatorStyle {
    pub show_single_count: bool,
    pub corner_radius_px: f32,
    pub font_size_px: f32,
    pub padding_x_px: f32,
    pub padding_y_px: f32,
    pub min_height_px: f32,
}
impl Default for OffscreenIndicatorStyle {
    fn default() -> Self {
        Self {
            show_single_count: false,
            corner_radius_px: 11.,
            font_size_px: 12.,
            padding_x_px: 8.,
            padding_y_px: 3.,
            min_height_px: 22.,
        }
    }
}
