use std::collections::{BTreeMap, BTreeSet};

use crate::geometry::{CanvasPoint, CanvasRect, CanvasSize, ViewPoint};
use crate::ids::{EdgeId, NodeId, PortId};
use crate::model::{EdgeAnchor, EdgeKind, EdgeRoute, NodeSizing, PortDirection};
use crate::policy::ConnectionRejection;
use crate::routing::EdgePath;
use crate::store::{ChangeBatch, GraphChange};
use crate::view::Selection;
use crate::viewport::ViewportTransform;

#[cfg(doc)]
use super::CanvasController;
use super::{DropPreview, DropZoneConfig};

/// Active high-level canvas interaction tool.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ToolMode {
    /// Standard selection, node drag, resize, marquee, and semantic drop.
    #[default]
    Select,
    /// Left-drag pans the viewport; nodes are not accidentally dragged.
    Hand,
    /// Clicking/dragging a node or port immediately starts a connection wire.
    Connect,
    /// Freehand polygon lasso selection on empty canvas drag.
    Lasso,
    /// Freehand knife stroke slicing through and disconnecting any intersected edges.
    Cut,
    /// Canvas ignores primary pointer gestures (e.g. when ink drawing overlay is active).
    Passthrough,
}

/// Recommended platform cursor shape derived from current tool, hover, and active gesture.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum CursorHint {
    #[default]
    Default,
    Pointer,
    Grab,
    Grabbing,
    Crosshair,
    Move,
    ResizeNs,
    ResizeEw,
    ResizeNesw,
    ResizeNwse,
    NotAllowed,
}

/// Distinguishes user-driven mutations from programmatic host calls so bidirectional observers
/// (such as a PDF reader or outline sidebar) never enter infinite feedback loops.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum ChangeOrigin {
    #[default]
    User,
    Programmatic,
}

/// Structured lifecycle and semantic events emitted synchronously in [`InteractionOutput`] and
/// [`crate::SessionEffects`].
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum CanvasEvent {
    SelectionChanged {
        selection: Selection,
        origin: ChangeOrigin,
    },
    ViewportChanged {
        viewport: ViewportTransform,
        origin: ChangeOrigin,
    },
    HoverChanged {
        node: Option<NodeId>,
        edge: Option<EdgeId>,
        port: Option<PortId>,
    },
    NodeClicked {
        node: NodeId,
        view_pos: ViewPoint,
    },
    NodeDoubleClicked {
        node: NodeId,
        view_pos: ViewPoint,
    },
    EditRequested(NodeId),
    EdgeClicked {
        edge: EdgeId,
        view_pos: ViewPoint,
    },
    EdgeDoubleClicked {
        edge: EdgeId,
        view_pos: ViewPoint,
    },
    CanvasDoubleClicked {
        canvas_pos: CanvasPoint,
        view_pos: ViewPoint,
    },
    DropCommitted {
        preview: DropPreview,
        dragged_nodes: Vec<NodeId>,
        external_payload_id: Option<String>,
    },
    WireDropped(WireDrop),
    FocusRootChanged {
        root: Option<NodeId>,
        origin: ChangeOrigin,
    },
    NodeFoldToggled {
        node: NodeId,
        collapsed: bool,
        view_local: bool,
    },
    /// One or more edges were sliced and disconnected via the Knife / Cut gesture.
    EdgesCut {
        edges: Vec<EdgeId>,
    },
}

/// Configuration for the headless [`CanvasController`].
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct InteractionConfig {
    pub node_drag_threshold_px: f32,
    pub connection_drag_threshold_px: f32,
    pub canvas_drag_threshold_px: f32,
    pub connection_acquire_radius_px: f32,
    pub connection_release_radius_px: f32,
    pub edge_pick_radius_px: f32,
    pub auto_pan_band_px: f32,
    pub auto_pan_speed_px_per_sec: f32,
    pub grid_snap: Option<CanvasSize>,
    pub alignment_snap_px: Option<f32>,
    pub min_zoom: f32,
    pub max_zoom: f32,
    pub nudge_step_canvas: f32,
    pub min_node_size: CanvasSize,
    pub connect_on_click: bool,
    /// When `true`, dragging a container node carries its explicit & spatial members.
    pub carry_container_members: bool,
    /// When `true`, dragging a mindmap branch node carries its branch descendants.
    pub carry_branch_subtree: bool,
    /// When `true`, node drags compute semantic [`DropPreview`] intents (reparent / sibling /
    /// container / merge).
    pub enable_semantic_drop: bool,
    pub drop_zone: DropZoneConfig,
    /// Default [`EdgeKind`] for port-to-port connections.
    pub default_port_edge_kind: EdgeKind,
    /// Default [`EdgeKind`] for node-to-node portless connections (e.g. mindmap cross-links).
    pub default_node_edge_kind: EdgeKind,
    /// Optional top header height (in canvas units) acting as the drag handle on container /
    /// backdrop frames (`is_container || z_index < 0`).
    ///
    /// When `Some(height)` (default `Some(36.0)`), dragging the top header strip or outer border
    /// band moves the container frame (and its members), whereas dragging inside the empty
    /// interior initiates Marquee box selection (plain clicks still select the frame). Set to
    /// `None` to allow dragging from anywhere inside a backdrop frame.
    pub container_drag_header_height: Option<f32>,
    /// Outer border width (in screen pixels) around a container / backdrop frame that also starts
    /// a container drag when [`Self::container_drag_header_height`] is `Some(_)`. Defaults to `8.0`.
    pub container_drag_border_px: f32,
}

impl Default for InteractionConfig {
    fn default() -> Self {
        Self {
            node_drag_threshold_px: 4.0,
            connection_drag_threshold_px: 4.0,
            canvas_drag_threshold_px: 5.0,
            connection_acquire_radius_px: 20.0,
            connection_release_radius_px: 26.0,
            edge_pick_radius_px: 12.0,
            auto_pan_band_px: 36.0,
            auto_pan_speed_px_per_sec: 420.0,
            grid_snap: None,
            alignment_snap_px: Some(6.0),
            min_zoom: 0.1,
            max_zoom: 4.0,
            nudge_step_canvas: 10.0,
            min_node_size: CanvasSize::new(120.0, 64.0),
            connect_on_click: true,
            carry_container_members: true,
            carry_branch_subtree: true,
            enable_semantic_drop: true,
            drop_zone: DropZoneConfig::default(),
            default_port_edge_kind: EdgeKind::Flow,
            default_node_edge_kind: EdgeKind::Reference,
            container_drag_header_height: Some(36.0),
            container_drag_border_px: 8.0,
        }
    }
}

impl InteractionConfig {
    /// Ergonomic preset for mindmaps and spatial study boards.
    #[must_use]
    pub fn mindmap() -> Self {
        Self {
            carry_container_members: true,
            carry_branch_subtree: true,
            enable_semantic_drop: true,
            drop_zone: DropZoneConfig::mindmap(),
            default_node_edge_kind: EdgeKind::Reference,
            ..Self::default()
        }
    }

    /// Ergonomic preset for Shader Graph, Blueprint, and ComfyUI typed dataflow canvases.
    #[must_use]
    pub fn shader_graph() -> Self {
        Self {
            connection_acquire_radius_px: 18.0,
            connection_release_radius_px: 26.0,
            edge_pick_radius_px: 14.0,
            carry_container_members: true,
            carry_branch_subtree: false,
            enable_semantic_drop: true,
            drop_zone: DropZoneConfig::shader_graph(),
            default_port_edge_kind: EdgeKind::Flow,
            ..Self::default()
        }
    }

    /// Ergonomic preset for AI workflow / automation node pipelines (Dify, n8n).
    #[must_use]
    pub fn workflow() -> Self {
        Self {
            carry_container_members: true,
            carry_branch_subtree: false,
            enable_semantic_drop: true,
            drop_zone: DropZoneConfig::workflow(),
            default_port_edge_kind: EdgeKind::Flow,
            ..Self::default()
        }
    }

    #[must_use]
    pub const fn with_grid_snap(mut self, snap: Option<CanvasSize>) -> Self {
        self.grid_snap = snap;
        self
    }

    #[must_use]
    pub const fn with_alignment_snap(mut self, tolerance_px: Option<f32>) -> Self {
        self.alignment_snap_px = tolerance_px;
        self
    }

    #[must_use]
    pub const fn with_zoom_range(mut self, min_zoom: f32, max_zoom: f32) -> Self {
        self.min_zoom = min_zoom;
        self.max_zoom = max_zoom;
        self
    }

    #[must_use]
    pub const fn with_min_node_size(mut self, size: CanvasSize) -> Self {
        self.min_node_size = size;
        self
    }

    #[must_use]
    pub const fn with_drop_zone(mut self, drop_zone: DropZoneConfig) -> Self {
        self.drop_zone = drop_zone;
        self
    }

    #[must_use]
    pub const fn with_container_drag_header_height(mut self, height: Option<f32>) -> Self {
        self.container_drag_header_height = height;
        self
    }

    #[must_use]
    pub const fn with_container_drag_border_px(mut self, px: f32) -> Self {
        self.container_drag_border_px = px;
        self
    }

    /// Returns `true` if pressing `view_pos` on a backdrop/container frame with `rect` hits its
    /// drag handle (top header strip or outer border band) rather than its empty interior.
    #[must_use]
    pub fn hits_container_drag_handle(
        self,
        rect: CanvasRect,
        view_pos: ViewPoint,
        viewport: ViewportTransform,
    ) -> bool {
        let Some(header_h) = self.container_drag_header_height else {
            return true;
        };
        if !header_h.is_finite() || header_h <= 0.0 || !rect.is_positive_finite() {
            return true;
        }
        let Some(canvas_pos) = view_pos.to_canvas_point(viewport) else {
            return true;
        };
        let header_h = header_h.min(rect.size.height);
        if canvas_pos.y <= rect.top() + header_h {
            return true;
        }
        let border_px = if self.container_drag_border_px.is_finite() {
            self.container_drag_border_px.max(0.0)
        } else {
            0.0
        };
        if border_px > 0.0 {
            let border_canvas = border_px / viewport.zoom.max(0.001);
            if canvas_pos.x <= rect.left() + border_canvas
                || canvas_pos.x >= rect.right() - border_canvas
                || canvas_pos.y >= rect.bottom() - border_canvas
            {
                return true;
            }
        }
        false
    }

    #[must_use]
    pub const fn with_connect_on_click(mut self, enabled: bool) -> Self {
        self.connect_on_click = enabled;
        self
    }

    #[must_use]
    pub const fn with_semantic_drop(mut self, enabled: bool) -> Self {
        self.enable_semantic_drop = enabled;
        self
    }

    #[must_use]
    pub const fn with_carry_container_members(mut self, enabled: bool) -> Self {
        self.carry_container_members = enabled;
        self
    }

    #[must_use]
    pub const fn with_carry_branch_subtree(mut self, enabled: bool) -> Self {
        self.carry_branch_subtree = enabled;
        self
    }
}

/// Interactive resize handle corner or edge on a selected resizable node (full 8-way).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ResizeHandle {
    TopLeft,
    Top,
    TopRight,
    Right,
    BottomRight,
    Bottom,
    BottomLeft,
    Left,
}

impl ResizeHandle {
    #[must_use]
    pub const fn moves_horizontal(self) -> bool {
        matches!(
            self,
            Self::TopLeft
                | Self::Left
                | Self::BottomLeft
                | Self::TopRight
                | Self::Right
                | Self::BottomRight
        )
    }

    #[must_use]
    pub const fn moves_vertical(self) -> bool {
        matches!(
            self,
            Self::TopLeft
                | Self::Top
                | Self::TopRight
                | Self::BottomLeft
                | Self::Bottom
                | Self::BottomRight
        )
    }

    #[must_use]
    pub const fn cursor_hint(self) -> CursorHint {
        match self {
            Self::Top | Self::Bottom => CursorHint::ResizeNs,
            Self::Left | Self::Right => CursorHint::ResizeEw,
            Self::TopLeft | Self::BottomRight => CursorHint::ResizeNwse,
            Self::TopRight | Self::BottomLeft => CursorHint::ResizeNesw,
        }
    }
}

/// Live preview geometry for an actively resized node.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NodeResizePreview {
    pub node: NodeId,
    pub rect: CanvasRect,
    pub pos: CanvasPoint,
    pub sizing: NodeSizing,
}

impl NodeResizePreview {
    #[must_use]
    pub const fn size(&self) -> CanvasSize {
        self.rect.size
    }
}

/// Live preview state for an actively dragged orthogonal or smooth-step edge midpoint bend handle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgeBendPreview {
    pub edge: EdgeId,
    pub route: EdgeRoute,
    pub handle_pos: CanvasPoint,
}

/// Action initiated when pressing on empty canvas background.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum CanvasPressAction {
    /// Start box/marquee selection (or click to clear selection).
    SelectOrMarquee,
    /// Start panning the viewport.
    Pan,
    /// Start freehand polygon lasso selection.
    Lasso,
    /// Start a freehand edge-cutting knife stroke.
    CutEdges,
}

/// Keymap-agnostic semantic keyboard action forwarded by the UI adapter when no text editor owns
/// focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum CanvasKeyAction {
    Escape,
    DeleteSelection,
    EditSelection,
    SelectAll,
    Nudge {
        dx: i8,
        dy: i8,
        fast: bool,
    },
    NavigateParent,
    NavigateFirstChild,
    NavigatePrevSibling,
    NavigateNextSibling,
    NavigateBack,
    NavigateForward,
    /// Cycles focus to the next (or previous when `reverse = true`) selectable node on the canvas.
    FocusNext {
        reverse: bool,
    },
    ToggleCollapse,
    FocusSubtree,
    ExitFocus,
}

/// Alignment guide axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlignmentAxis {
    Vertical,
    Horizontal,
}

/// Active alignment guide line in canvas coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AlignmentGuide {
    pub axis: AlignmentAxis,
    pub coordinate: f32,
}

/// Context emitted when the user drops an active wire onto empty canvas space
/// (useful for Dify/Shader Graph "create node from wire" or mindmap quick-branch popups).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WireDrop {
    pub from_node: NodeId,
    pub from_anchor: EdgeAnchor,
    pub from_port: Option<PortId>,
    pub from_direction: Option<PortDirection>,
    pub kind: EdgeKind,
    pub canvas_pos: CanvasPoint,
    pub view_pos: ViewPoint,
}

/// Live preview state of an active connection/reconnection wire.
#[derive(Debug, Clone, PartialEq)]
pub struct ConnectionPreview {
    pub from_node: NodeId,
    pub from_anchor: EdgeAnchor,
    pub from_port: Option<PortId>,
    pub reconnecting_edge: Option<EdgeId>,
    pub target_node: Option<NodeId>,
    pub target_anchor: Option<EdgeAnchor>,
    pub target_port: Option<PortId>,
    pub kind: EdgeKind,
    pub cursor_canvas: CanvasPoint,
    pub valid: Option<bool>,
    pub rejection: Option<ConnectionRejection>,
    pub path: Option<EdgePath>,
}

/// Renderable overlay facts projected from the active interaction and animation state.
#[derive(Debug, Default, Clone, PartialEq)]
#[non_exhaustive]
pub struct InteractionPresentation {
    pub(crate) gesture_active: bool,
    pub dragging_nodes: BTreeSet<NodeId>,
    pub drag_delta: CanvasPoint,
    pub resizing_node: Option<NodeResizePreview>,
    pub bending_edge: Option<EdgeBendPreview>,
    pub alignment_guides: Vec<AlignmentGuide>,
    pub marquee_rect: Option<CanvasRect>,
    pub lasso_polygon: Vec<CanvasPoint>,
    /// Active knife polyline in canvas coordinates during [`ToolMode::Cut`] or Ctrl+Right-Drag cut.
    pub cut_polyline: Vec<CanvasPoint>,
    /// Edges currently intersected by `cut_polyline` that will disconnect on pointer release.
    pub cut_edges: BTreeSet<EdgeId>,
    pub connection_preview: Option<ConnectionPreview>,
    pub drop_preview: Option<DropPreview>,
    pub hovered_node: Option<NodeId>,
    pub hovered_edge: Option<EdgeId>,
    pub hovered_port: Option<PortId>,
    pub node_visual_overrides: BTreeMap<NodeId, CanvasPoint>,
    /// Active interpolated visual sizes (e.g. smooth container frame reflow transitions).
    pub node_size_overrides: BTreeMap<NodeId, CanvasSize>,
    pub cursor: CursorHint,
}

impl InteractionPresentation {
    /// Whether a pointer gesture owns the canvas, including panning and pending drags.
    #[must_use]
    pub fn has_active_gesture(&self) -> bool {
        self.gesture_active
            || !self.dragging_nodes.is_empty()
            || self.resizing_node.is_some()
            || self.bending_edge.is_some()
            || self.marquee_rect.is_some()
            || !self.lasso_polygon.is_empty()
            || !self.cut_polyline.is_empty()
            || self.connection_preview.is_some()
            || self.drop_preview.is_some()
    }
}

/// Result returned synchronously by every [`CanvasController`] input method.
#[derive(Debug, Default, Clone, PartialEq)]
#[non_exhaustive]
pub struct InteractionOutput {
    /// Version-stamped batch of graph changes to apply synchronously.
    pub batch: ChangeBatch,
    /// Structured semantic events emitted during this dispatch.
    pub events: Vec<CanvasEvent>,
    /// Populated when a wire was dropped onto empty canvas space.
    pub dropped_wire: Option<WireDrop>,
    /// Recommended platform cursor shape after this dispatch.
    pub cursor: CursorHint,
    /// True if visual state (selection, drag preview, viewport, hover) changed.
    pub needs_redraw: bool,
    /// True while pointer is near viewport edge during active drag/marquee/lasso/wire/external drag.
    pub needs_tick: bool,
}

impl InteractionOutput {
    #[must_use]
    pub fn changes(&self) -> &[GraphChange] {
        &self.batch.changes
    }
}
