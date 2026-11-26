use jellyflow::{CanvasSize, SelectionMode};
use open_gpui::{App, Hsla, Modifiers, hsla};

/// Visual palette and screen-space metrics for [`crate::GraphCanvas`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GraphTheme {
    pub background: Hsla,
    pub grid_minor: Hsla,
    pub grid_major: Hsla,
    pub node_bg: Hsla,
    pub node_header_bg: Hsla,
    pub node_border: Hsla,
    pub node_selected_border: Hsla,
    pub node_title: Hsla,
    pub node_text: Hsla,
    pub node_muted: Hsla,
    pub edge_default: Hsla,
    pub edge_hover: Hsla,
    pub edge_selected: Hsla,
    pub edge_preview_neutral: Hsla,
    pub edge_preview_valid: Hsla,
    pub edge_preview_invalid: Hsla,
    pub port_bg: Hsla,
    pub port_border: Hsla,
    pub port_connected: Hsla,
    pub port_hover: Hsla,
    pub marquee_fill: Hsla,
    pub marquee_border: Hsla,
    pub guide_line: Hsla,
    pub grid_size: Option<CanvasSize>,
    pub node_radius: f32,
    pub edge_width: f32,
    pub port_diameter: f32,
    pub port_hit_diameter: f32,
}

impl GraphTheme {
    /// Default dark editor theme tuned for Shader Graph and Workflow canvases.
    #[must_use]
    pub const fn dark() -> Self {
        Self {
            background: hsla(0.62, 0.14, 0.10, 1.0),
            grid_minor: hsla(0.62, 0.12, 0.15, 0.75),
            grid_major: hsla(0.62, 0.14, 0.20, 0.90),
            node_bg: hsla(0.62, 0.14, 0.14, 0.98),
            node_header_bg: hsla(0.62, 0.16, 0.18, 1.0),
            node_border: hsla(0.62, 0.12, 0.28, 1.0),
            node_selected_border: hsla(0.58, 0.85, 0.62, 1.0),
            node_title: hsla(0.0, 0.0, 0.95, 1.0),
            node_text: hsla(0.60, 0.10, 0.84, 1.0),
            node_muted: hsla(0.60, 0.08, 0.60, 1.0),
            edge_default: hsla(0.60, 0.16, 0.62, 0.90),
            edge_hover: hsla(0.56, 0.85, 0.72, 1.0),
            edge_selected: hsla(0.58, 0.90, 0.66, 1.0),
            edge_preview_neutral: hsla(0.58, 0.75, 0.68, 0.90),
            edge_preview_valid: hsla(0.40, 0.78, 0.56, 1.0),
            edge_preview_invalid: hsla(0.0, 0.82, 0.62, 1.0),
            port_bg: hsla(0.62, 0.15, 0.16, 1.0),
            port_border: hsla(0.58, 0.65, 0.64, 1.0),
            port_connected: hsla(0.58, 0.85, 0.64, 1.0),
            port_hover: hsla(0.52, 0.92, 0.72, 1.0),
            marquee_fill: hsla(0.58, 0.85, 0.60, 0.16),
            marquee_border: hsla(0.58, 0.85, 0.64, 0.85),
            guide_line: hsla(0.52, 0.90, 0.64, 0.75),
            grid_size: Some(CanvasSize::new(24.0, 24.0)),
            node_radius: 10.0,
            edge_width: 2.25,
            port_diameter: 12.0,
            port_hit_diameter: 22.0,
        }
    }

    /// Clean light editor theme.
    #[must_use]
    pub const fn light() -> Self {
        Self {
            background: hsla(0.60, 0.14, 0.96, 1.0),
            grid_minor: hsla(0.60, 0.10, 0.89, 0.80),
            grid_major: hsla(0.60, 0.12, 0.82, 0.95),
            node_bg: hsla(0.0, 0.0, 1.0, 0.98),
            node_header_bg: hsla(0.60, 0.18, 0.94, 1.0),
            node_border: hsla(0.60, 0.12, 0.80, 1.0),
            node_selected_border: hsla(0.59, 0.82, 0.48, 1.0),
            node_title: hsla(0.62, 0.18, 0.14, 1.0),
            node_text: hsla(0.62, 0.14, 0.24, 1.0),
            node_muted: hsla(0.62, 0.10, 0.48, 1.0),
            edge_default: hsla(0.60, 0.14, 0.50, 0.90),
            edge_hover: hsla(0.58, 0.82, 0.44, 1.0),
            edge_selected: hsla(0.59, 0.88, 0.46, 1.0),
            edge_preview_neutral: hsla(0.59, 0.75, 0.48, 0.90),
            edge_preview_valid: hsla(0.40, 0.70, 0.40, 1.0),
            edge_preview_invalid: hsla(0.0, 0.78, 0.52, 1.0),
            port_bg: hsla(0.0, 0.0, 1.0, 1.0),
            port_border: hsla(0.59, 0.65, 0.48, 1.0),
            port_connected: hsla(0.59, 0.82, 0.48, 1.0),
            port_hover: hsla(0.54, 0.88, 0.44, 1.0),
            marquee_fill: hsla(0.59, 0.82, 0.50, 0.14),
            marquee_border: hsla(0.59, 0.82, 0.48, 0.80),
            guide_line: hsla(0.54, 0.85, 0.46, 0.75),
            grid_size: Some(CanvasSize::new(24.0, 24.0)),
            node_radius: 10.0,
            edge_width: 2.25,
            port_diameter: 12.0,
            port_hit_diameter: 22.0,
        }
    }
}

impl Default for GraphTheme {
    fn default() -> Self {
        Self::dark()
    }
}

/// Named native input profiles.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum InputPreset {
    /// Wheel zooms, middle-button or Space+left pans, click-to-connect enabled.
    #[default]
    Mouse,
    /// Two-axis wheel/trackpad pans, Cmd/Ctrl+wheel or pinch zooms.
    Trackpad,
    /// Dify-style trackpad/wheel pan, middle-button pan, Space+left pan.
    Dify,
    /// Blueprint/Shader Graph style: wheel zooms, middle or right button pans.
    Blueprint,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WheelMode {
    Zoom,
    Pan,
}

/// Native input binding policy for [`crate::GraphCanvas`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InputBindings {
    pub wheel: WheelMode,
    pub middle_button_pan: bool,
    pub right_button_pan: bool,
    pub space_left_pan: bool,
    pub connect_on_click: bool,
    pub wheel_zoom_sensitivity: f32,
    pub fit_view_padding_px: f32,
}

impl InputBindings {
    #[must_use]
    pub const fn for_preset(preset: InputPreset) -> Self {
        match preset {
            InputPreset::Mouse => Self {
                wheel: WheelMode::Zoom,
                middle_button_pan: true,
                right_button_pan: false,
                space_left_pan: true,
                connect_on_click: true,
                wheel_zoom_sensitivity: 0.005,
                fit_view_padding_px: 48.0,
            },
            InputPreset::Trackpad => Self {
                wheel: WheelMode::Pan,
                middle_button_pan: false,
                right_button_pan: false,
                space_left_pan: true,
                connect_on_click: true,
                wheel_zoom_sensitivity: 0.005,
                fit_view_padding_px: 48.0,
            },
            InputPreset::Dify => Self {
                wheel: WheelMode::Pan,
                middle_button_pan: true,
                right_button_pan: false,
                space_left_pan: true,
                connect_on_click: true,
                wheel_zoom_sensitivity: 0.005,
                fit_view_padding_px: 48.0,
            },
            InputPreset::Blueprint => Self {
                wheel: WheelMode::Zoom,
                middle_button_pan: true,
                right_button_pan: true,
                space_left_pan: true,
                connect_on_click: false,
                wheel_zoom_sensitivity: 0.005,
                fit_view_padding_px: 48.0,
            },
        }
    }

    #[must_use]
    pub fn selection_mode(&self, modifiers: Modifiers, cx: &App) -> SelectionMode {
        if modifiers.secondary(cx) {
            SelectionMode::Toggle
        } else if modifiers.shift {
            SelectionMode::Add
        } else {
            SelectionMode::Replace
        }
    }
}

impl Default for InputBindings {
    fn default() -> Self {
        Self::for_preset(InputPreset::default())
    }
}
