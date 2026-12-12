//! Unstyled canvas palette and visual configuration.

use crate::backend::{Hsla, hsla};

/// Background grid pattern painted behind edges and nodes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum GridStyle {
    None,
    #[default]
    Dots,
    Lines,
    Cross,
}

/// Placement of the built-in interactive minimap overlay.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum MiniMapPlacement {
    #[default]
    BottomRight,
    BottomLeft,
    TopRight,
    TopLeft,
    Hidden,
}

/// Semantic color and stroke palette used by [`crate::FlowCanvas`] vector layers.
///
/// Applications can customize the palette with their native theme colors.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct CanvasTheme {
    pub background: Hsla,
    pub grid: Hsla,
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
    /// Clean daylight study palette tuned for reading & mindmap annotation.
    #[must_use]
    pub fn light() -> Self {
        Self {
            background: hsla(0.60, 0.22, 0.975, 1.0),
            grid: hsla(0.60, 0.14, 0.80, 0.55),
            edge_structural: hsla(0.59, 0.24, 0.46, 0.92),
            edge_flow: hsla(0.58, 0.30, 0.48, 0.92),
            edge_reference: hsla(0.75, 0.58, 0.52, 0.88),
            edge_proxied: hsla(0.08, 0.72, 0.48, 0.92),
            edge_hover: hsla(0.58, 0.82, 0.50, 1.0),
            edge_selected: hsla(0.58, 0.88, 0.46, 1.0),
            edge_label_bg: hsla(0.0, 0.0, 1.0, 0.94),
            edge_label_border: hsla(0.60, 0.18, 0.82, 0.95),
            edge_label_text: hsla(0.62, 0.24, 0.24, 1.0),
            connection_valid: hsla(0.39, 0.68, 0.42, 0.95),
            connection_invalid: hsla(0.0, 0.74, 0.52, 0.92),
            guide: hsla(0.58, 0.86, 0.52, 0.78),
            marquee_fill: hsla(0.58, 0.85, 0.54, 0.12),
            marquee_stroke: hsla(0.58, 0.85, 0.48, 0.85),
            lasso_fill: hsla(0.75, 0.74, 0.56, 0.12),
            lasso_stroke: hsla(0.75, 0.74, 0.50, 0.90),
            drop_insert: hsla(0.58, 0.90, 0.48, 0.96),
            drop_attach: hsla(0.41, 0.78, 0.40, 0.96),
            drop_merge_fill: hsla(0.11, 0.92, 0.54, 0.18),
            drop_merge_stroke: hsla(0.11, 0.88, 0.46, 0.96),
            drop_container_fill: hsla(0.58, 0.72, 0.54, 0.10),
            drop_container_stroke: hsla(0.58, 0.76, 0.48, 0.88),
            drop_splice: hsla(0.45, 0.86, 0.42, 0.96),
            cut_line: hsla(0.99, 0.88, 0.54, 0.96),
            cut_edge: hsla(0.99, 0.90, 0.52, 1.0),
            handle_fill: hsla(0.0, 0.0, 1.0, 1.0),
            handle_stroke: hsla(0.58, 0.88, 0.46, 1.0),
            minimap_bg: hsla(0.0, 0.0, 1.0, 0.92),
            minimap_border: hsla(0.60, 0.16, 0.84, 0.95),
            minimap_container: hsla(0.58, 0.30, 0.86, 0.65),
            minimap_node: hsla(0.60, 0.22, 0.66, 0.90),
            minimap_node_selected: hsla(0.58, 0.88, 0.48, 1.0),
            minimap_edge: hsla(0.60, 0.18, 0.64, 0.55),
            minimap_viewport_fill: hsla(0.58, 0.85, 0.52, 0.10),
            minimap_viewport_stroke: hsla(0.58, 0.85, 0.46, 0.85),
        }
    }

    /// Low-glare dark canvas palette for extended study or shader-graph sessions.
    #[must_use]
    pub fn dark() -> Self {
        Self {
            background: hsla(0.62, 0.20, 0.11, 1.0),
            grid: hsla(0.62, 0.16, 0.28, 0.55),
            edge_structural: hsla(0.59, 0.26, 0.62, 0.90),
            edge_flow: hsla(0.57, 0.34, 0.62, 0.90),
            edge_reference: hsla(0.76, 0.72, 0.68, 0.90),
            edge_proxied: hsla(0.09, 0.84, 0.62, 0.92),
            edge_hover: hsla(0.57, 0.90, 0.66, 1.0),
            edge_selected: hsla(0.57, 0.92, 0.62, 1.0),
            edge_label_bg: hsla(0.62, 0.22, 0.16, 0.94),
            edge_label_border: hsla(0.62, 0.20, 0.34, 0.95),
            edge_label_text: hsla(0.0, 0.0, 0.92, 1.0),
            connection_valid: hsla(0.40, 0.74, 0.54, 0.95),
            connection_invalid: hsla(0.0, 0.78, 0.62, 0.95),
            guide: hsla(0.57, 0.90, 0.64, 0.82),
            marquee_fill: hsla(0.57, 0.88, 0.60, 0.16),
            marquee_stroke: hsla(0.57, 0.90, 0.64, 0.90),
            lasso_fill: hsla(0.76, 0.78, 0.66, 0.16),
            lasso_stroke: hsla(0.76, 0.82, 0.68, 0.92),
            drop_insert: hsla(0.57, 0.92, 0.64, 0.98),
            drop_attach: hsla(0.41, 0.78, 0.56, 0.98),
            drop_merge_fill: hsla(0.11, 0.92, 0.58, 0.22),
            drop_merge_stroke: hsla(0.11, 0.92, 0.60, 0.98),
            drop_container_fill: hsla(0.57, 0.72, 0.58, 0.14),
            drop_container_stroke: hsla(0.57, 0.86, 0.64, 0.92),
            drop_splice: hsla(0.46, 0.88, 0.56, 0.98),
            cut_line: hsla(0.99, 0.92, 0.62, 0.98),
            cut_edge: hsla(0.99, 0.92, 0.60, 1.0),
            handle_fill: hsla(0.62, 0.20, 0.16, 1.0),
            handle_stroke: hsla(0.57, 0.92, 0.64, 1.0),
            minimap_bg: hsla(0.62, 0.20, 0.14, 0.92),
            minimap_border: hsla(0.62, 0.18, 0.28, 0.95),
            minimap_container: hsla(0.59, 0.26, 0.30, 0.68),
            minimap_node: hsla(0.60, 0.20, 0.52, 0.90),
            minimap_node_selected: hsla(0.57, 0.92, 0.64, 1.0),
            minimap_edge: hsla(0.60, 0.18, 0.45, 0.55),
            minimap_viewport_fill: hsla(0.57, 0.90, 0.62, 0.14),
            minimap_viewport_stroke: hsla(0.57, 0.92, 0.66, 0.90),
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
    pub theme: CanvasTheme,
    pub grid: GridStyle,
    /// Grid spacing in canvas units.
    pub grid_spacing: f32,
    /// Base edge stroke width in screen pixels at zoom 1.0.
    pub edge_stroke_width: f32,
    pub minimap: MiniMapPlacement,
    /// Maximum number of edges drawn inside the minimap panel.
    pub minimap_max_edges: Option<usize>,
}

impl Default for CanvasAppearance {
    fn default() -> Self {
        Self {
            theme: CanvasTheme::default(),
            grid: GridStyle::Dots,
            grid_spacing: 28.0,
            edge_stroke_width: 2.0,
            minimap: MiniMapPlacement::BottomRight,
            minimap_max_edges: Some(300),
        }
    }
}

impl CanvasAppearance {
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
