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

impl CanvasChromeStyle {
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
            resize_handle_radius: 4.0,
            resize_handle_corner_radius: 2.0,
            resize_handle_border_width: 1.5,
            bend_handle_radius: 5.0,
            reconnect_knob_radius: 4.5,
            connect_handle_border_width: 1.5,
            connect_handle_visual_style: ConnectHandleVisualStyle::Progressive,
            connect_handle_hover_glyph: ConnectHandleGlyph::Plus,
            connect_handle_show_plus: true,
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
    pub const fn egui_defaults() -> Self {
        Self {
            focus_rings: [(0., 2.), (2., 2.)],
            focus_replaces_hover: false,
            group_rest_opacity: 0.6,
            reconnect_border_width: 1.,
            connect_halo: false,
            emphasis_wash_opacity: 0.12,
            hover_ring_opacity: 0.32,
            lift_ring_opacity: 0.55,
            resize_handle_radius: 3.5,
            resize_handle_corner_radius: 2.0,
            resize_handle_border_width: 1.0,
            bend_handle_radius: 4.5,
            reconnect_knob_radius: 5.0,
            connect_handle_border_width: 1.25,
            connect_handle_show_plus: true,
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
}
