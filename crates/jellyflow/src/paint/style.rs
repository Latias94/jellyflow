use crate::{
    ConnectionPreview, EdgeId, EdgeKind, EdgeMarkerKind, EdgePaintItem, InteractionPresentation,
    NodeEmphasis, NodeId, PortId, StrokeCap, SummaryBracketPaintItem, ViewEdgeId, ViewInsets,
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
    /// Background and accent ring (outset, width) pairs.
    pub focus_rings: [(f32, f32); 2],
    pub focus_replaces_hover: bool,
    pub group_rest_opacity: f32,
    pub reconnect_border_width: f32,
    pub connect_halo: bool,
    pub hover_ring_opacity: f32,
    pub lift_ring_opacity: f32,
    pub emphasis_wash_opacity: f32,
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
        Self::gpui_defaults()
    }
}

impl CanvasChromeStyle {
    #[must_use]
    pub const fn gpui_defaults() -> Self {
        let hints = OverlayRenderHints::gpui_defaults();
        Self {
            focus_rings: hints.focus_rings,
            focus_replaces_hover: hints.focus_replaces_hover,
            group_rest_opacity: hints.group_rest_opacity,
            reconnect_border_width: hints.reconnect_border_width,
            connect_halo: hints.connect_halo,
            hover_ring_opacity: hints.hover_ring_opacity,
            lift_ring_opacity: hints.lift_ring_opacity,
            emphasis_wash_opacity: hints.emphasis_wash_opacity,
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
            drop_ring_corner_radius: 8.0,
            drop_ring_border_width: 2.0,
            drop_merge_corner_radius: 10.0,
            drop_container_corner_radius: 12.0,
            drop_side_badge_corner_radius: 8.0,
            dimmed_edge_opacity: 0.20,
            dimmed_minimap_opacity: 0.22,
            dimmed_label_opacity: 0.28,
            edge_label_corner_radius: 99.0,
            edge_label_font_size: 10.5,
        }
    }

    /// Label fields absent from the egui chrome schema inherit the GPUI preset.
    #[must_use]
    pub const fn egui_defaults() -> Self {
        let hints = OverlayRenderHints::egui_defaults();
        Self {
            focus_rings: hints.focus_rings,
            focus_replaces_hover: hints.focus_replaces_hover,
            group_rest_opacity: hints.group_rest_opacity,
            reconnect_border_width: hints.reconnect_border_width,
            connect_halo: hints.connect_halo,
            emphasis_wash_opacity: hints.emphasis_wash_opacity,
            hover_ring_opacity: hints.hover_ring_opacity,
            lift_ring_opacity: hints.lift_ring_opacity,
            resize_handle_radius: 3.5,
            resize_handle_corner_radius: 2.0,
            resize_handle_border_width: 1.0,
            bend_handle_radius: 4.5,
            reconnect_knob_radius: 5.0,
            connect_handle_border_width: 1.25,
            handle_hover_scale: 1.22,
            marquee_corner_radius: 3.0,
            marquee_border_width: 1.25,
            drop_ring_corner_radius: 8.0,
            drop_ring_border_width: 2.0,
            drop_merge_corner_radius: 10.0,
            drop_container_corner_radius: 12.0,
            drop_side_badge_corner_radius: 8.0,
            dimmed_edge_opacity: 0.24,
            dimmed_minimap_opacity: 0.28,
            ..Self::gpui_defaults()
        }
    }

    #[must_use]
    pub const fn overlay_hints(&self) -> OverlayRenderHints {
        OverlayRenderHints {
            focus_rings: self.focus_rings,
            focus_replaces_hover: self.focus_replaces_hover,
            group_rest_opacity: self.group_rest_opacity,
            reconnect_border_width: self.reconnect_border_width,
            connect_halo: self.connect_halo,
            hover_ring_opacity: self.hover_ring_opacity,
            lift_ring_opacity: self.lift_ring_opacity,
            emphasis_wash_opacity: self.emphasis_wash_opacity,
        }
    }

    #[must_use]
    pub const fn with_overlay_hints(mut self, hints: OverlayRenderHints) -> Self {
        self.focus_rings = hints.focus_rings;
        self.focus_replaces_hover = hints.focus_replaces_hover;
        self.group_rest_opacity = hints.group_rest_opacity;
        self.reconnect_border_width = hints.reconnect_border_width;
        self.connect_halo = hints.connect_halo;
        self.hover_ring_opacity = hints.hover_ring_opacity;
        self.lift_ring_opacity = hints.lift_ring_opacity;
        self.emphasis_wash_opacity = hints.emphasis_wash_opacity;
        self
    }

    #[must_use]
    pub const fn with_focus_rings(mut self, rings: [(f32, f32); 2]) -> Self {
        self.focus_rings = rings;
        self
    }

    #[must_use]
    pub const fn with_focus_replaces_hover(mut self, value: bool) -> Self {
        self.focus_replaces_hover = value;
        self
    }

    #[must_use]
    pub const fn with_group_rest_opacity(mut self, value: f32) -> Self {
        self.group_rest_opacity = value;
        self
    }

    #[must_use]
    pub const fn with_reconnect_border_width(mut self, value: f32) -> Self {
        self.reconnect_border_width = value;
        self
    }

    #[must_use]
    pub const fn with_connect_halo(mut self, value: bool) -> Self {
        self.connect_halo = value;
        self
    }

    #[must_use]
    pub const fn with_hover_ring_opacity(mut self, value: f32) -> Self {
        self.hover_ring_opacity = value;
        self
    }

    #[must_use]
    pub const fn with_lift_ring_opacity(mut self, value: f32) -> Self {
        self.lift_ring_opacity = value;
        self
    }

    #[must_use]
    pub const fn with_emphasis_wash_opacity(mut self, value: f32) -> Self {
        self.emphasis_wash_opacity = value;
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

/// Visual and layout styling for the interactive minimap panel.
/// Explicit `size`, `min_viewport`, and `insets` override [`crate::SceneSettings`] defaults.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct MiniMapStyle<C = [u8; 4]> {
    pub insets: Option<ViewInsets>,
    pub size: Option<ViewSize>,
    pub min_viewport: Option<ViewSize>,
    pub inner_padding_px: f32,
    pub corner_radius: f32,
    pub border_width: f32,
    pub shadow: Option<MiniMapShadow<C>>,
    pub top_rim: Option<C>,
    pub node_corner_radius: f32,
    pub viewport_corner_radius: f32,
    pub viewport_border_width: f32,
    /// `None` inherits adapter/options default (`true` in GPUI, `minimap_options.show_edges` in egui).
    pub show_edges: Option<bool>,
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
            show_edges: None,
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
    pub const fn show_edges_or(&self, fallback: bool) -> bool {
        match self.show_edges {
            Some(value) => value,
            None => fallback,
        }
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
    pub const fn with_show_edges(mut self, value: bool) -> Self {
        self.show_edges = Some(value);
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
            insets: self.insets,
            size: self.size,
            min_viewport: self.min_viewport,
            inner_padding_px: self.inner_padding_px,
            corner_radius: self.corner_radius,
            border_width: self.border_width,
            shadow: self.shadow.map(|shadow| shadow.map_color(&mut f)),
            top_rim: self.top_rim.map(f),
            node_corner_radius: self.node_corner_radius,
            viewport_corner_radius: self.viewport_corner_radius,
            viewport_border_width: self.viewport_border_width,
            show_edges: self.show_edges,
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
    pub label_knockout: Option<f32>,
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
            label_knockout: None,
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
        self.label_knockout = (padding_px.is_finite() && padding_px >= 0.0).then_some(padding_px);
        self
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
        }
    }
}

/// Target passed to host edge style resolvers for an authored/structural edge, summary bracket,
/// or live connection preview.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
#[allow(clippy::large_enum_variant)]
pub enum EdgeStyleTarget {
    /// One paint-only group across resting and elevated branches.
    SharedTrunk {
        group: crate::TrunkGroupKey,
        kind: crate::EdgeKind,
        member_count: u32,
        all_dimmed: bool,
    },
    Edge {
        /// Stable identity for both authored edges and branch-derived connectors.
        view_edge: ViewEdgeId,
        source: NodeId,
        target: NodeId,
        effective_source: NodeId,
        effective_target: NodeId,
        branch_depth: u16,
        root_branch: Option<NodeId>,
        kind: EdgeKind,
        selected: bool,
        hovered: bool,
        proxied: bool,
        marked_for_cut: bool,
        splice_target: bool,
        emphasis: NodeEmphasis,
    },
    /// Paint-only connector owned by a summary node.
    SummaryBracket {
        summary_node: NodeId,
        parent: NodeId,
        branch_depth: u16,
        root_branch: Option<NodeId>,
        selected: bool,
        hovered: bool,
        emphasis: NodeEmphasis,
    },
    ConnectionPreview(ConnectionPreview),
}

impl EdgeStyleTarget {
    pub fn from_trunk(item: &crate::SharedTrunkPaintItem) -> Self {
        Self::SharedTrunk {
            group: item.group,
            kind: item.kind,
            member_count: item.member_count,
            all_dimmed: item.all_dimmed,
        }
    }
    /// Builds a target from a planned edge paint item and active interaction presentation.
    #[must_use]
    pub fn from_edge_item(item: &EdgePaintItem, presentation: &InteractionPresentation) -> Self {
        Self::Edge {
            view_edge: item.view_edge,
            source: item.source,
            target: item.target,
            effective_source: item.effective_source,
            effective_target: item.effective_target,
            branch_depth: item.branch_depth,
            root_branch: item.root_branch,
            kind: item.kind,
            selected: item.selected,
            hovered: item.hovered,
            proxied: item.proxied,
            marked_for_cut: presentation.is_edge_marked_for_cut(item.view_edge),
            splice_target: presentation.is_edge_splice_target(item.view_edge),
            emphasis: item.emphasis,
        }
    }

    /// Builds a target from a planned summary bracket paint item.
    #[must_use]
    pub fn from_summary_bracket(item: &SummaryBracketPaintItem) -> Self {
        Self::SummaryBracket {
            summary_node: item.summary_node,
            parent: item.parent,
            branch_depth: item.branch_depth,
            root_branch: item.root_branch,
            selected: item.selected,
            hovered: item.hovered,
            emphasis: item.emphasis,
        }
    }

    #[must_use]
    pub const fn authored_edge(&self) -> Option<EdgeId> {
        match self {
            Self::Edge {
                view_edge: ViewEdgeId::Authored(id),
                ..
            } => Some(*id),
            _ => None,
        }
    }

    /// Branch-derived connectors have no backing graph edge row.
    #[must_use]
    pub const fn is_derived_structural(&self) -> bool {
        matches!(
            self,
            Self::Edge {
                view_edge: ViewEdgeId::Structural(_),
                ..
            }
        )
    }

    #[must_use]
    pub const fn kind(&self) -> EdgeKind {
        match self {
            Self::Edge { kind, .. } | Self::SharedTrunk { kind, .. } => *kind,
            Self::SummaryBracket { .. } => EdgeKind::Structural,
            Self::ConnectionPreview(preview) => preview.kind,
        }
    }

    /// Returns `(from_port, target_port)` when this target is a [`Self::ConnectionPreview`].
    #[must_use]
    pub fn preview_ports(&self) -> Option<(Option<PortId>, Option<PortId>)> {
        match self {
            Self::ConnectionPreview(preview) => Some((
                preview.from.anchor.port_id(),
                preview
                    .target
                    .as_ref()
                    .and_then(|(endpoint, _)| endpoint.anchor.port_id()),
            )),
            _ => None,
        }
    }
}
