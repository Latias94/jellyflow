pub mod drop_zone;
mod snap;

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use rustc_hash::FxHashSet;

use crate::geometry::{CanvasPoint, CanvasRect, CanvasSize, ViewDelta, ViewPoint, ViewSize};
use crate::ids::{EdgeId, NodeId, PortId};
use crate::input::ModifiersState;
use crate::model::{
    AxisSize, BranchSide, EdgeAnchor, EdgeEndpoint, EdgeKind, EdgeRoute, FloatingStrategy,
    HandlePosition, NodeExtent, NodeSizing, PortCapacity, PortDirection, normalized_origin,
};
use crate::policy::{
    ConnectionDecision, ConnectionEndpoint, ConnectionMode, ConnectionRejection,
    ConnectionValidator, GraphPolicy, creates_cycle, evaluate_connection_with_cycle_check,
};
use crate::routing::{
    EdgeEndpointPosition, EdgePath, EdgePosition, bezier_edge_path, resolve_anchor_position,
};
use crate::scene::CanvasHitTarget;
use crate::store::{ChangeBatch, EdgeFacts, GraphChange, GraphSource, NodeFacts};
use crate::view::{CanvasView, Selection, SelectionMode};
use crate::viewport::{ViewportConstraints, ViewportTransform, pan_viewport, zoom_viewport};

use self::drop_zone::evaluate_drop_zone_with_exclusions;
pub use self::drop_zone::{DropIntent, DropPreview, DropZoneConfig, evaluate_drop_zone};
use self::snap::{
    AlignmentSnapLocks, auto_pan_velocity, clamp_drag_delta_to_extents, opposite_side,
    snap_drag_delta_with_config, snap_resize_rect_with_config,
};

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
}

impl Default for InteractionConfig {
    fn default() -> Self {
        Self {
            node_drag_threshold_px: 2.0,
            connection_drag_threshold_px: 2.0,
            canvas_drag_threshold_px: 3.0,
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

#[derive(Debug, Clone, Copy, PartialEq)]
enum ConnectPhase {
    Pressed {
        start_view: ViewPoint,
        dragged: bool,
        arm_on_click: bool,
    },
    ClickArmed,
}

#[derive(Debug, Clone)]
struct CycleReachCache {
    topology_rev: u64,
    ancestors: FxHashSet<NodeId>,
    descendants: FxHashSet<NodeId>,
}

#[derive(Debug, Clone)]
enum InteractionMode {
    Idle,
    PendingNodeDrag {
        node: NodeId,
        start_view: ViewPoint,
        start_canvas: CanvasPoint,
        selection_mode: SelectionMode,
        deferred_toggle_deselect: bool,
        carry_members: bool,
        base_topology_rev: Option<u64>,
    },
    DraggingNodes {
        /// Primary dragged root nodes (explicitly dragged / selected before carry expansion).
        primary_nodes: Vec<NodeId>,
        origins: Vec<(NodeId, CanvasPoint)>,
        branch_excluded: FxHashSet<NodeId>,
        container_excluded: FxHashSet<NodeId>,
        start_canvas: CanvasPoint,
        current_view: ViewPoint,
        delta: CanvasPoint,
        guides: Vec<AlignmentGuide>,
        locks: AlignmentSnapLocks,
        drop_preview: Option<DropPreview>,
        base_topology_rev: Option<u64>,
    },
    ResizingNode {
        node: NodeId,
        handle: ResizeHandle,
        start_canvas: CanvasPoint,
        current_view: ViewPoint,
        initial_rect: CanvasRect,
        initial_sizing: NodeSizing,
        initial_origin: (f32, f32),
        initial_pos: CanvasPoint,
        current_rect: CanvasRect,
        current_pos: CanvasPoint,
        current_sizing: NodeSizing,
        guides: Vec<AlignmentGuide>,
        base_topology_rev: Option<u64>,
    },
    BendingEdge {
        edge: EdgeId,
        initial_route: EdgeRoute,
        current_route: EdgeRoute,
        current_view: ViewPoint,
        handle_pos: CanvasPoint,
        base_topology_rev: Option<u64>,
    },
    Panning {
        last_view: ViewPoint,
    },
    PendingMarquee {
        start_view: ViewPoint,
        start_canvas: CanvasPoint,
        selection_mode: SelectionMode,
        baseline: Selection,
    },
    Marquee {
        current_view: ViewPoint,
        start_canvas: CanvasPoint,
        current_canvas: CanvasPoint,
        selection_mode: SelectionMode,
        baseline: Selection,
    },
    PendingLasso {
        start_view: ViewPoint,
        start_canvas: CanvasPoint,
        selection_mode: SelectionMode,
        baseline: Selection,
    },
    Lassoing {
        current_view: ViewPoint,
        points: Vec<CanvasPoint>,
        selection_mode: SelectionMode,
        baseline: Selection,
    },
    CuttingEdges {
        current_view: ViewPoint,
        polyline: Vec<CanvasPoint>,
        hit_edges: BTreeSet<EdgeId>,
        base_topology_rev: Option<u64>,
    },
    Connecting {
        from: ConnectionEndpoint,
        from_direction: Option<PortDirection>,
        kind: EdgeKind,
        reverse_preview: bool,
        phase: ConnectPhase,
        current_view: ViewPoint,
        current_canvas: CanvasPoint,
        reconnecting: Option<(EdgeId, EdgeEndpoint)>,
        snapped_target: Option<(ConnectionEndpoint, ConnectionDecision)>,
        cycle_cache: Option<CycleReachCache>,
        base_topology_rev: Option<u64>,
    },
    ExternalDragging {
        payload_id: Option<String>,
        current_view: ViewPoint,
        current_canvas: CanvasPoint,
        drop_preview: DropPreview,
    },
}

/// Synchronous, renderer-neutral canvas interaction state machine.
#[derive(Debug, Clone)]
pub struct CanvasController {
    pub config: InteractionConfig,
    pub constraints: ViewportConstraints,
    pub tool_mode: ToolMode,
    mode: InteractionMode,
    hovered_node: Option<NodeId>,
    hovered_edge: Option<EdgeId>,
    hovered_port: Option<PortId>,
}

impl Default for CanvasController {
    fn default() -> Self {
        Self::new(InteractionConfig::default())
    }
}

impl CanvasController {
    #[must_use]
    pub fn new(config: InteractionConfig) -> Self {
        Self {
            config,
            constraints: ViewportConstraints::unconstrained(),
            tool_mode: ToolMode::Select,
            mode: InteractionMode::Idle,
            hovered_node: None,
            hovered_edge: None,
            hovered_port: None,
        }
    }

    #[must_use]
    pub fn is_idle(&self) -> bool {
        matches!(self.mode, InteractionMode::Idle)
    }

    #[must_use]
    pub fn is_connecting(&self) -> bool {
        matches!(self.mode, InteractionMode::Connecting { .. })
    }

    #[must_use]
    pub fn is_external_dragging(&self) -> bool {
        matches!(self.mode, InteractionMode::ExternalDragging { .. })
    }

    /// Returns `(from_endpoint, ignored_reconnecting_edge)` when a connection or reconnection
    /// gesture is active.
    #[must_use]
    pub fn active_connection(&self) -> Option<(ConnectionEndpoint, Option<EdgeId>)> {
        match &self.mode {
            InteractionMode::Connecting {
                from, reconnecting, ..
            } => Some((*from, reconnecting.map(|(eid, _)| eid))),
            _ => None,
        }
    }

    /// Evaluates whether `port_id` is a valid destination for the currently active connection wire.
    #[must_use]
    pub fn port_compatibility<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        port_id: PortId,
        policy: &GraphPolicy,
        validator: Option<ConnectionValidator<'_>>,
    ) -> Option<bool> {
        let InteractionMode::Connecting {
            from,
            kind,
            reconnecting,
            cycle_cache,
            ..
        } = &self.mode
        else {
            return None;
        };
        if from.anchor == EdgeAnchor::Port(port_id) {
            return None;
        }
        let port = source.port(port_id)?;
        let target = ConnectionEndpoint::port(port.node, port_id);
        Some(
            evaluate_connection_for_gesture(
                source,
                policy,
                *from,
                target,
                *kind,
                *reconnecting,
                cycle_cache.as_ref(),
                validator,
            )
            .is_allowed(),
        )
    }

    /// True when the controller is actively capturing a held pointer gesture.
    #[must_use]
    pub fn is_pointer_captured(&self) -> bool {
        !matches!(
            self.mode,
            InteractionMode::Idle
                | InteractionMode::ExternalDragging { .. }
                | InteractionMode::Connecting {
                    phase: ConnectPhase::ClickArmed,
                    ..
                }
        )
    }

    #[must_use]
    pub fn hovered_node(&self) -> Option<NodeId> {
        self.hovered_node
    }

    #[must_use]
    pub fn hovered_port(&self) -> Option<PortId> {
        self.hovered_port
    }

    #[must_use]
    pub fn hovered_edge(&self) -> Option<EdgeId> {
        self.hovered_edge
    }

    /// Computes the recommended cursor shape for the current state.
    #[must_use]
    pub fn cursor_hint(&self) -> CursorHint {
        match &self.mode {
            InteractionMode::Panning { .. } => CursorHint::Grabbing,
            InteractionMode::DraggingNodes { .. } => CursorHint::Move,
            InteractionMode::ResizingNode { handle, .. } => handle.cursor_hint(),
            InteractionMode::BendingEdge { .. } => CursorHint::Move,
            InteractionMode::Marquee { .. }
            | InteractionMode::Lassoing { .. }
            | InteractionMode::CuttingEdges { .. }
            | InteractionMode::Connecting { .. } => CursorHint::Crosshair,
            InteractionMode::ExternalDragging { drop_preview, .. } => match drop_preview.intent {
                DropIntent::Canvas { .. } => CursorHint::Crosshair,
                _ => CursorHint::Pointer,
            },
            InteractionMode::Idle
            | InteractionMode::PendingNodeDrag { .. }
            | InteractionMode::PendingMarquee { .. }
            | InteractionMode::PendingLasso { .. } => match self.tool_mode {
                ToolMode::Hand => CursorHint::Grab,
                ToolMode::Connect | ToolMode::Lasso | ToolMode::Cut => CursorHint::Crosshair,
                ToolMode::Passthrough => CursorHint::Default,
                ToolMode::Select => {
                    if self.hovered_port.is_some() {
                        CursorHint::Crosshair
                    } else if self.hovered_node.is_some() || self.hovered_edge.is_some() {
                        CursorHint::Pointer
                    } else {
                        CursorHint::Default
                    }
                }
            },
        }
    }

    /// Updates idle hover when an adapter hits an interactive label for `edge`.
    pub fn on_edge_label_pointer_move<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &CanvasView,
        edge: EdgeId,
    ) -> bool {
        self.is_idle()
            && source
                .edge(edge)
                .is_some_and(|edge| edge_effectively_visible(view, &edge))
            && self.set_hover(None, Some(edge), None)
    }

    fn set_hover(
        &mut self,
        node: Option<NodeId>,
        edge: Option<EdgeId>,
        port: Option<PortId>,
    ) -> bool {
        let changed =
            self.hovered_node != node || self.hovered_edge != edge || self.hovered_port != port;
        self.hovered_node = node;
        self.hovered_edge = edge;
        self.hovered_port = port;
        changed
    }

    /// Clears hover targets that disappeared or became hidden when the graph changed.
    pub fn prune_hover<S: GraphSource + ?Sized>(&mut self, source: &S, view: &CanvasView) {
        (self.hovered_node, self.hovered_edge, self.hovered_port) =
            self.visible_hover(source, view);
    }

    fn visible_hover<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        view: &CanvasView,
    ) -> (Option<NodeId>, Option<EdgeId>, Option<PortId>) {
        let node = self
            .hovered_node
            .filter(|&id| view.is_node_effectively_visible(id));
        let edge = self.hovered_edge.filter(|&id| {
            source
                .edge(id)
                .is_some_and(|edge| edge_effectively_visible(view, &edge))
        });
        let port = self.hovered_port.filter(|&id| {
            source
                .port(id)
                .is_some_and(|port| view.is_node_effectively_visible(port.node))
        });
        (node, edge, port)
    }

    #[must_use]
    pub fn connection_preview_target(&self) -> Option<(ConnectionEndpoint, bool)> {
        match &self.mode {
            InteractionMode::Connecting {
                snapped_target: Some((ep, decision)),
                ..
            } => Some((*ep, decision.is_allowed())),
            _ => None,
        }
    }

    #[must_use]
    pub fn is_dragging_nodes(&self) -> bool {
        matches!(self.mode, InteractionMode::DraggingNodes { .. })
    }

    #[must_use]
    pub fn drag_delta(&self) -> CanvasPoint {
        match &self.mode {
            InteractionMode::DraggingNodes { delta, .. } => *delta,
            _ => CanvasPoint::default(),
        }
    }

    #[must_use]
    pub fn resizing_node(&self) -> Option<NodeResizePreview> {
        match &self.mode {
            InteractionMode::ResizingNode {
                node,
                current_rect,
                current_pos,
                current_sizing,
                ..
            } => Some(NodeResizePreview {
                node: *node,
                rect: *current_rect,
                pos: *current_pos,
                sizing: *current_sizing,
            }),
            _ => None,
        }
    }

    #[must_use]
    pub fn bending_edge(&self) -> Option<EdgeBendPreview> {
        match &self.mode {
            InteractionMode::BendingEdge {
                edge,
                current_route,
                handle_pos,
                ..
            } => Some(EdgeBendPreview {
                edge: *edge,
                route: *current_route,
                handle_pos: *handle_pos,
            }),
            _ => None,
        }
    }

    // -----------------------------------------------------------------------
    // External Drag-In Session (e.g., PDF Excerpt Drag from Reader Pane)
    // -----------------------------------------------------------------------

    /// Begins an external drag-in session over the canvas (e.g. dragging an excerpt from a reader
    /// pane onto the mindmap).
    pub fn on_external_drag_enter<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &CanvasView,
        pos: ViewPoint,
        payload_id: Option<String>,
    ) -> InteractionOutput {
        let Some(canvas_pos) = pos.to_canvas_point(view.viewport) else {
            return self.idle_output();
        };
        let empty = FxHashSet::default();
        let drop_preview =
            evaluate_drop_zone(source, view, canvas_pos, &empty, self.config.drop_zone);
        self.mode = InteractionMode::ExternalDragging {
            payload_id,
            current_view: pos,
            current_canvas: canvas_pos,
            drop_preview,
        };
        InteractionOutput {
            cursor: self.cursor_hint(),
            needs_redraw: true,
            ..InteractionOutput::default()
        }
    }

    /// Updates an active external drag-in session and refreshes live [`DropPreview`].
    pub fn on_external_drag_move<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &CanvasView,
        pos: ViewPoint,
        viewport_size: ViewSize,
    ) -> InteractionOutput {
        let Some(canvas_pos) = pos.to_canvas_point(view.viewport) else {
            return self.idle_output();
        };
        if !matches!(self.mode, InteractionMode::ExternalDragging { .. }) {
            return self.on_external_drag_enter(source, view, pos, None);
        }
        let empty = FxHashSet::default();
        let preview = evaluate_drop_zone(source, view, canvas_pos, &empty, self.config.drop_zone);
        if let InteractionMode::ExternalDragging {
            current_view,
            current_canvas,
            drop_preview,
            ..
        } = &mut self.mode
        {
            *current_view = pos;
            *current_canvas = canvas_pos;
            *drop_preview = preview;
        }
        InteractionOutput {
            cursor: self.cursor_hint(),
            needs_redraw: true,
            needs_tick: !auto_pan_velocity(pos, viewport_size, self.config).is_zero(),
            ..InteractionOutput::default()
        }
    }

    /// Commits an active external drag-in session at `pos`, emitting `CanvasEvent::DropCommitted`.
    pub fn on_external_drag_drop<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &CanvasView,
        pos: ViewPoint,
    ) -> InteractionOutput {
        let mode = std::mem::replace(&mut self.mode, InteractionMode::Idle);
        let InteractionMode::ExternalDragging {
            payload_id,
            drop_preview,
            ..
        } = mode
        else {
            return self.idle_output();
        };
        let final_preview = pos
            .to_canvas_point(view.viewport)
            .map(|canvas_pos| {
                let empty = FxHashSet::default();
                evaluate_drop_zone(source, view, canvas_pos, &empty, self.config.drop_zone)
            })
            .unwrap_or(drop_preview);
        InteractionOutput {
            events: vec![CanvasEvent::DropCommitted {
                preview: final_preview,
                dragged_nodes: Vec::new(),
                external_payload_id: payload_id,
            }],
            cursor: self.cursor_hint(),
            needs_redraw: true,
            ..InteractionOutput::default()
        }
    }

    /// Cancels an active external drag-in session without committing.
    pub fn on_external_drag_cancel(&mut self) -> InteractionOutput {
        if matches!(self.mode, InteractionMode::ExternalDragging { .. }) {
            self.mode = InteractionMode::Idle;
            return InteractionOutput {
                cursor: self.cursor_hint(),
                needs_redraw: true,
                ..InteractionOutput::default()
            };
        }
        self.idle_output()
    }

    // -----------------------------------------------------------------------
    // Pointer Down Entry Points
    // -----------------------------------------------------------------------

    /// Starts an interactive midpoint bend drag on an `Orthogonal` or `SmoothStep` edge.
    pub fn on_edge_bend_pointer_down<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &mut CanvasView,
        edge_id: EdgeId,
        pos: ViewPoint,
        policy: &GraphPolicy,
    ) -> InteractionOutput {
        let Some(edge) = source.edge(edge_id) else {
            return self.idle_output();
        };
        if !edge_effectively_visible(view, &edge) || !edge.route.supports_bend_handle() {
            return self.idle_output();
        }
        let Some(start_canvas) = pos.to_canvas_point(view.viewport) else {
            return self.idle_output();
        };
        let mut events = Vec::new();
        if policy.edge_selectable(&edge) && !view.selection.edges.contains(&edge_id) {
            view.selection.select_edge(edge_id, SelectionMode::Replace);
            events.push(CanvasEvent::SelectionChanged {
                selection: view.selection.clone(),
                origin: ChangeOrigin::User,
            });
        }
        let handle_pos = view
            .resolve_edge_with_route(source, &edge, edge.route)
            .map(|route| route.path.label.point)
            .or_else(|| edge.route.center())
            .unwrap_or(start_canvas);
        self.set_hover(None, None, None);
        self.mode = InteractionMode::BendingEdge {
            edge: edge_id,
            initial_route: edge.route,
            current_route: edge.route,
            current_view: pos,
            handle_pos,
            base_topology_rev: source.revisions().map(|r| r.topology),
        };
        InteractionOutput {
            events,
            cursor: self.cursor_hint(),
            needs_redraw: true,
            ..InteractionOutput::default()
        }
    }

    /// Starts an interactive node resize from any of the 8 corner or edge handles.
    pub fn on_resize_handle_pointer_down<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &mut CanvasView,
        node: NodeId,
        handle: ResizeHandle,
        pos: ViewPoint,
        policy: &GraphPolicy,
    ) -> InteractionOutput {
        let Some(facts) = source.node(node) else {
            return self.idle_output();
        };
        if !policy.node_resizable(&facts) {
            return self.idle_output();
        }
        let Some(initial_rect) = view.node_rect(source, node) else {
            return self.idle_output();
        };
        let Some(start_canvas) = pos.to_canvas_point(view.viewport) else {
            return self.idle_output();
        };
        let mut events = Vec::new();
        if policy.node_selectable(&facts) && !view.selection.nodes.contains(&node) {
            view.selection.select_node(node, SelectionMode::Replace);
            events.push(CanvasEvent::SelectionChanged {
                selection: view.selection.clone(),
                origin: ChangeOrigin::User,
            });
        }
        view.bring_to_front(node);
        self.set_hover(None, None, None);
        self.mode = InteractionMode::ResizingNode {
            node,
            handle,
            start_canvas,
            current_view: pos,
            initial_rect,
            initial_sizing: facts.sizing,
            initial_origin: normalized_origin(facts.origin),
            initial_pos: facts.pos,
            current_rect: initial_rect,
            current_pos: facts.pos,
            current_sizing: facts.sizing,
            guides: Vec::new(),
            base_topology_rev: source.revisions().map(|r| r.topology),
        };
        InteractionOutput {
            events,
            cursor: self.cursor_hint(),
            needs_redraw: true,
            ..InteractionOutput::default()
        }
    }

    /// Clears transient hover state when the pointer leaves the canvas.
    pub fn on_pointer_leave(&mut self) -> InteractionOutput {
        let changed = self.set_hover(None, None, None);
        let events = if changed {
            vec![CanvasEvent::HoverChanged {
                node: None,
                edge: None,
                port: None,
            }]
        } else {
            Vec::new()
        };
        InteractionOutput {
            events,
            cursor: self.cursor_hint(),
            needs_redraw: changed,
            ..InteractionOutput::default()
        }
    }

    pub fn cancel(&mut self) -> InteractionOutput {
        if matches!(self.mode, InteractionMode::Idle) {
            return self.idle_output();
        }
        self.mode = InteractionMode::Idle;
        InteractionOutput {
            cursor: self.cursor_hint(),
            needs_redraw: true,
            ..InteractionOutput::default()
        }
    }

    /// Selects and raises `node` without starting a drag gesture.
    pub fn select_node_only<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &mut CanvasView,
        node: NodeId,
        selection_mode: SelectionMode,
        policy: &GraphPolicy,
    ) -> InteractionOutput {
        let mut needs_redraw = !self.is_idle();
        self.mode = InteractionMode::Idle;
        let Some(facts) = source.node(node) else {
            return InteractionOutput {
                cursor: self.cursor_hint(),
                needs_redraw,
                ..InteractionOutput::default()
            };
        };
        let mut events = Vec::new();
        if policy.node_selectable(&facts) && view.is_node_effectively_visible(node) {
            let before = view.selection.clone();
            view.selection.select_node(node, selection_mode);
            if view.selection != before {
                needs_redraw = true;
                events.push(CanvasEvent::SelectionChanged {
                    selection: view.selection.clone(),
                    origin: ChangeOrigin::User,
                });
            }
            if view.bring_to_front(node) {
                needs_redraw = true;
            }
        }
        InteractionOutput {
            events,
            cursor: self.cursor_hint(),
            needs_redraw,
            ..InteractionOutput::default()
        }
    }

    /// Handles pointer press on a node card's drag surface (selects, raises, and arms drag — or
    /// starts a node-anchored connection when `tool_mode == ToolMode::Connect`).
    pub fn on_node_pointer_down<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &mut CanvasView,
        node: NodeId,
        pos: ViewPoint,
        selection_mode: SelectionMode,
        policy: &GraphPolicy,
    ) -> InteractionOutput {
        if self.tool_mode == ToolMode::Connect {
            return self.on_node_connect_down(
                source,
                view,
                node,
                EdgeAnchor::Floating(FloatingStrategy::NearestSide),
                self.config.default_node_edge_kind,
                pos,
                policy,
                None,
            );
        }
        let carry = self.config.carry_container_members || self.config.carry_branch_subtree;
        self.on_node_pointer_down_with_carry(source, view, node, pos, selection_mode, policy, carry)
    }

    /// Handles pointer press on a node card with explicit `carry_members` control (`false` when
    /// holding `Alt` to move a single card without its branch descendants or container children).
    #[allow(clippy::too_many_arguments)]
    pub fn on_node_pointer_down_with_carry<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &mut CanvasView,
        node: NodeId,
        pos: ViewPoint,
        selection_mode: SelectionMode,
        policy: &GraphPolicy,
        carry_members: bool,
    ) -> InteractionOutput {
        let was_active = !self.is_idle();
        let Some(facts) = source.node(node) else {
            self.mode = InteractionMode::Idle;
            return InteractionOutput {
                cursor: self.cursor_hint(),
                needs_redraw: was_active,
                ..InteractionOutput::default()
            };
        };
        let Some(start_canvas) = pos.to_canvas_point(view.viewport) else {
            return self.idle_output();
        };

        let mut needs_redraw = was_active;
        let mut events = Vec::new();
        let mut deferred_toggle_deselect = false;
        if policy.node_selectable(&facts) && view.is_node_effectively_visible(node) {
            let before = view.selection.clone();
            let already_selected = view.selection.nodes.contains(&node);
            match selection_mode {
                SelectionMode::Replace => {
                    if !already_selected {
                        view.selection.select_node(node, SelectionMode::Replace);
                    }
                }
                SelectionMode::Add => {
                    if !already_selected {
                        view.selection.select_node(node, SelectionMode::Add);
                    }
                }
                SelectionMode::Toggle => {
                    if already_selected {
                        deferred_toggle_deselect = true;
                    } else {
                        view.selection.select_node(node, SelectionMode::Toggle);
                    }
                }
            }
            if view.selection != before {
                needs_redraw = true;
                events.push(CanvasEvent::SelectionChanged {
                    selection: view.selection.clone(),
                    origin: ChangeOrigin::User,
                });
            }
            if view.bring_to_front(node) {
                needs_redraw = true;
            }
        }

        if policy.node_draggable(&facts) && view.is_node_effectively_visible(node) {
            self.set_hover(None, None, None);
            self.mode = InteractionMode::PendingNodeDrag {
                node,
                start_view: pos,
                start_canvas,
                selection_mode,
                deferred_toggle_deselect,
                carry_members,
                base_topology_rev: source.revisions().map(|r| r.topology),
            };
        } else {
            self.mode = InteractionMode::Idle;
        }

        InteractionOutput {
            events,
            cursor: self.cursor_hint(),
            needs_redraw,
            ..InteractionOutput::default()
        }
    }

    /// Starts a node-anchored wire connection (without requiring typed ports, ideal for mindmap
    /// conceptual cross-links and mindmap manual wires).
    #[allow(clippy::too_many_arguments)]
    pub fn on_node_connect_down<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &CanvasView,
        node: NodeId,
        anchor: EdgeAnchor,
        kind: EdgeKind,
        pos: ViewPoint,
        policy: &GraphPolicy,
        validator: Option<ConnectionValidator<'_>>,
    ) -> InteractionOutput {
        if source.node(node).is_none() || !view.is_node_effectively_visible(node) {
            return self.idle_output();
        }
        let Some(start_canvas) = pos.to_canvas_point(view.viewport) else {
            return self.idle_output();
        };
        let ep = ConnectionEndpoint::new(node, anchor);

        if let InteractionMode::Connecting {
            from,
            kind: active_kind,
            phase: ConnectPhase::ClickArmed,
            reconnecting,
            base_topology_rev,
            ..
        } = &self.mode
        {
            let from = *from;
            let active_kind = *active_kind;
            let reconnecting = *reconnecting;
            let base_rev = *base_topology_rev;
            self.mode = InteractionMode::Idle;
            if from.node == node && from.anchor == anchor {
                return InteractionOutput {
                    cursor: self.cursor_hint(),
                    needs_redraw: true,
                    ..InteractionOutput::default()
                };
            }
            return finish_connection(
                source,
                policy,
                validator,
                from,
                ep,
                active_kind,
                reconnecting,
                base_rev,
                self.cursor_hint(),
            );
        }

        self.set_hover(None, None, None);
        let cycle_cache = build_cycle_reach_cache(source, node, policy, None);
        self.mode = InteractionMode::Connecting {
            from: ep,
            from_direction: None,
            kind,
            reverse_preview: false,
            phase: ConnectPhase::Pressed {
                start_view: pos,
                dragged: false,
                arm_on_click: true,
            },
            current_view: pos,
            current_canvas: start_canvas,
            reconnecting: None,
            snapped_target: None,
            cycle_cache,
            base_topology_rev: source.revisions().map(|r| r.topology),
        };
        InteractionOutput {
            cursor: self.cursor_hint(),
            needs_redraw: true,
            ..InteractionOutput::default()
        }
    }

    /// Starts a reconnect gesture on an edge endpoint handle (supports both port and node-anchored
    /// edges). Releasing before dragging leaves the edge unchanged.
    pub fn begin_edge_reconnect<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &CanvasView,
        edge_id: EdgeId,
        endpoint: EdgeEndpoint,
        pos: ViewPoint,
        policy: &GraphPolicy,
    ) -> InteractionOutput {
        let Some(edge) = source.edge(edge_id) else {
            return self.idle_output();
        };
        if !edge_effectively_visible(view, &edge) || !policy.edge_reconnectable(&edge, endpoint) {
            return self.idle_output();
        }
        let fixed_ep = match endpoint {
            EdgeEndpoint::Target => ConnectionEndpoint::new(edge.source, edge.source_anchor),
            EdgeEndpoint::Source => ConnectionEndpoint::new(edge.target, edge.target_anchor),
        };
        let from_direction = fixed_ep
            .anchor
            .port_id()
            .and_then(|pid| source.port(pid))
            .map(|p| p.direction);
        let Some(start_canvas) = pos.to_canvas_point(view.viewport) else {
            return self.idle_output();
        };
        self.set_hover(None, None, None);
        let reverse_preview = endpoint == EdgeEndpoint::Source;
        let cycle_cache = build_cycle_reach_cache(source, fixed_ep.node, policy, Some(edge_id));
        self.mode = InteractionMode::Connecting {
            from: fixed_ep,
            from_direction,
            kind: edge.kind,
            reverse_preview,
            phase: ConnectPhase::Pressed {
                start_view: pos,
                dragged: false,
                arm_on_click: false,
            },
            current_view: pos,
            current_canvas: start_canvas,
            reconnecting: Some((edge_id, endpoint)),
            snapped_target: None,
            cycle_cache,
            base_topology_rev: source.revisions().map(|r| r.topology),
        };
        InteractionOutput {
            cursor: self.cursor_hint(),
            needs_redraw: true,
            ..InteractionOutput::default()
        }
    }

    /// Handles pointer press on a typed port handle.
    #[allow(clippy::too_many_arguments)]
    pub fn on_port_pointer_down<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &mut CanvasView,
        port_id: PortId,
        pos: ViewPoint,
        policy: &GraphPolicy,
        validator: Option<ConnectionValidator<'_>>,
    ) -> InteractionOutput {
        let Some(port) = source.port(port_id) else {
            return self.idle_output();
        };
        let Some(start_canvas) = pos.to_canvas_point(view.viewport) else {
            return self.idle_output();
        };
        let clicked_ep = ConnectionEndpoint::port(port.node, port_id);

        if let InteractionMode::Connecting {
            from,
            kind,
            phase: ConnectPhase::ClickArmed,
            reconnecting,
            base_topology_rev,
            ..
        } = &self.mode
        {
            let from = *from;
            let kind = *kind;
            let reconnecting = *reconnecting;
            let base_rev = *base_topology_rev;
            self.mode = InteractionMode::Idle;
            if from.anchor == EdgeAnchor::Port(port_id) {
                return InteractionOutput {
                    cursor: self.cursor_hint(),
                    needs_redraw: true,
                    ..InteractionOutput::default()
                };
            }
            return finish_connection(
                source,
                policy,
                validator,
                from,
                clicked_ep,
                kind,
                reconnecting,
                base_rev,
                self.cursor_hint(),
            );
        }

        let mut reconnecting = None;
        let mut anchor_ep = clicked_ep;
        let mut anchor_dir = Some(port.direction);
        let mut edge_kind = self.config.default_port_edge_kind;

        if port.capacity == PortCapacity::Single {
            let mut incident = Vec::new();
            source.for_each_port_edge(port_id, &mut |eid| incident.push(eid));
            if incident.len() == 1
                && let Some(edge) = source.edge(incident[0])
            {
                let endpoint = if edge.target_anchor == EdgeAnchor::Port(port_id) {
                    Some((
                        EdgeEndpoint::Target,
                        ConnectionEndpoint::new(edge.source, edge.source_anchor),
                    ))
                } else if edge.source_anchor == EdgeAnchor::Port(port_id) {
                    Some((
                        EdgeEndpoint::Source,
                        ConnectionEndpoint::new(edge.target, edge.target_anchor),
                    ))
                } else {
                    None
                };
                if let Some((ep, other_ep)) = endpoint
                    && edge_effectively_visible(view, &edge)
                    && policy.edge_reconnectable(&edge, ep)
                {
                    reconnecting = Some((edge.id, ep));
                    anchor_ep = other_ep;
                    anchor_dir = other_ep
                        .anchor
                        .port_id()
                        .and_then(|pid| source.port(pid))
                        .map(|p| p.direction);
                    edge_kind = edge.kind;
                }
            }
        }

        let reverse_preview = match reconnecting {
            Some((_, EdgeEndpoint::Source)) => true,
            Some((_, EdgeEndpoint::Target)) => false,
            None => {
                policy.connection_mode == ConnectionMode::Strict
                    && anchor_dir == Some(PortDirection::In)
            }
        };

        self.set_hover(None, None, None);
        let cycle_cache = build_cycle_reach_cache(
            source,
            anchor_ep.node,
            policy,
            reconnecting.map(|(eid, _)| eid),
        );
        self.mode = InteractionMode::Connecting {
            from: anchor_ep,
            from_direction: anchor_dir,
            kind: edge_kind,
            reverse_preview,
            phase: ConnectPhase::Pressed {
                start_view: pos,
                dragged: false,
                arm_on_click: true,
            },
            current_view: pos,
            current_canvas: start_canvas,
            reconnecting,
            snapped_target: None,
            cycle_cache,
            base_topology_rev: source.revisions().map(|r| r.topology),
        };

        InteractionOutput {
            cursor: self.cursor_hint(),
            needs_redraw: true,
            ..InteractionOutput::default()
        }
    }

    /// Handles pointer press on empty canvas background.
    pub fn on_canvas_pointer_down<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &mut CanvasView,
        pos: ViewPoint,
        action: CanvasPressAction,
        selection_mode: SelectionMode,
        policy: &GraphPolicy,
    ) -> InteractionOutput {
        if matches!(self.mode, InteractionMode::Connecting { .. }) {
            self.mode = InteractionMode::Idle;
            return InteractionOutput {
                cursor: self.cursor_hint(),
                needs_redraw: true,
                ..InteractionOutput::default()
            };
        }

        if action == CanvasPressAction::Pan {
            if !pos.is_finite() {
                return self.idle_output();
            }
            let had_hover = self.set_hover(None, None, None);
            self.mode = InteractionMode::Panning { last_view: pos };
            return InteractionOutput {
                cursor: self.cursor_hint(),
                needs_redraw: had_hover,
                ..InteractionOutput::default()
            };
        }

        if action == CanvasPressAction::Lasso {
            let Some(start_canvas) = pos.to_canvas_point(view.viewport) else {
                return self.idle_output();
            };
            let had_hover = self.set_hover(None, None, None);
            self.mode = InteractionMode::PendingLasso {
                start_view: pos,
                start_canvas,
                selection_mode,
                baseline: view.selection.clone(),
            };
            return InteractionOutput {
                cursor: self.cursor_hint(),
                needs_redraw: had_hover,
                ..InteractionOutput::default()
            };
        }

        if action == CanvasPressAction::CutEdges {
            let Some(start_canvas) = pos.to_canvas_point(view.viewport) else {
                return self.idle_output();
            };
            self.set_hover(None, None, None);
            let mut hit_edges = BTreeSet::new();
            if let Some(eid) = view.pick_edge(source, pos, self.config.edge_pick_radius_px * 0.5)
                && !view.is_edge_proxied(eid)
                && source.edge(eid).is_some_and(|e| {
                    edge_effectively_visible(view, &e) && policy.edge_deletable(&e)
                })
            {
                hit_edges.insert(eid);
            }
            self.mode = InteractionMode::CuttingEdges {
                current_view: pos,
                polyline: vec![start_canvas],
                hit_edges,
                base_topology_rev: source.revisions().map(|r| r.topology),
            };
            return InteractionOutput {
                cursor: self.cursor_hint(),
                needs_redraw: true,
                ..InteractionOutput::default()
            };
        }

        if let Some(edge_id) = view.pick_edge(source, pos, self.config.edge_pick_radius_px)
            && let Some(edge) = source.edge(edge_id)
            && edge_effectively_visible(view, &edge)
            && policy.edge_selectable(&edge)
        {
            let before = view.selection.clone();
            view.selection.select_edge(edge_id, selection_mode);
            self.mode = InteractionMode::Idle;
            let mut events = vec![CanvasEvent::EdgeClicked {
                edge: edge_id,
                view_pos: pos,
            }];
            if view.selection != before {
                events.push(CanvasEvent::SelectionChanged {
                    selection: view.selection.clone(),
                    origin: ChangeOrigin::User,
                });
            }
            return InteractionOutput {
                events,
                cursor: self.cursor_hint(),
                needs_redraw: true,
                ..InteractionOutput::default()
            };
        }

        let Some(start_canvas) = pos.to_canvas_point(view.viewport) else {
            return self.idle_output();
        };
        let baseline = view.selection.clone();
        let had_hover = self.set_hover(None, None, None);
        self.mode = InteractionMode::PendingMarquee {
            start_view: pos,
            start_canvas,
            selection_mode,
            baseline,
        };
        InteractionOutput {
            cursor: self.cursor_hint(),
            needs_redraw: had_hover,
            ..InteractionOutput::default()
        }
    }

    // -----------------------------------------------------------------------
    // Pointer Move & Release
    // -----------------------------------------------------------------------

    /// Handles pointer movement across idle hover, node drag/resize, pan, marquee, lasso, and wire.
    #[allow(clippy::too_many_arguments)]
    pub fn on_pointer_move<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &mut CanvasView,
        pos: ViewPoint,
        viewport_size: ViewSize,
        policy: &GraphPolicy,
        validator: Option<ConnectionValidator<'_>>,
    ) -> InteractionOutput {
        self.on_pointer_move_with_modifiers(
            source,
            view,
            pos,
            viewport_size,
            ModifiersState::default(),
            policy,
            validator,
        )
    }

    /// Updates hover, active drag/resize/pan/connect/cut gestures with live modifier key state:
    /// - `Shift` during node drag locks movement strictly to the dominant horizontal or vertical
    ///   axis (and emits a visual [`AlignmentGuide`] along the locked axis).
    /// - `Shift` during corner node resize preserves the node's initial aspect ratio.
    /// - `Alt` during drag, resize, or edge-bend temporarily bypasses grid and alignment snapping
    ///   for fine pixel placement.
    #[allow(clippy::too_many_arguments)]
    pub fn on_pointer_move_with_modifiers<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &mut CanvasView,
        pos: ViewPoint,
        viewport_size: ViewSize,
        modifiers: ModifiersState,
        policy: &GraphPolicy,
        validator: Option<ConnectionValidator<'_>>,
    ) -> InteractionOutput {
        if !pos.is_finite() {
            return self.idle_output();
        }
        let Some(canvas_pos) = pos.to_canvas_point(view.viewport) else {
            return self.idle_output();
        };

        match &mut self.mode {
            InteractionMode::Idle => {
                view.refresh_routes(source);
                let target = view.pick_layer(
                    source,
                    pos,
                    self.config.connection_acquire_radius_px * 0.7,
                    self.config.edge_pick_radius_px,
                );
                let (next_node, next_edge, next_port) = match target {
                    CanvasHitTarget::Port(port) => {
                        let owner = source.port(port).map(|p| p.node);
                        (owner, None, Some(port))
                    }
                    CanvasHitTarget::ForegroundNode(node) | CanvasHitTarget::BackdropNode(node) => {
                        (Some(node), None, None)
                    }
                    CanvasHitTarget::Edge(edge) => (None, Some(edge), None),
                    CanvasHitTarget::Background => (None, None, None),
                };
                let changed = self.set_hover(next_node, next_edge, next_port);
                let events = if changed {
                    vec![CanvasEvent::HoverChanged {
                        node: next_node,
                        edge: next_edge,
                        port: next_port,
                    }]
                } else {
                    Vec::new()
                };
                InteractionOutput {
                    events,
                    cursor: self.cursor_hint(),
                    needs_redraw: changed,
                    ..InteractionOutput::default()
                }
            }

            InteractionMode::PendingNodeDrag {
                node,
                start_view,
                start_canvas,
                carry_members,
                base_topology_rev,
                ..
            } => {
                if start_view.distance_to(pos) < self.config.node_drag_threshold_px {
                    return self.idle_output();
                }
                let node_id = *node;
                let start_canvas = *start_canvas;
                let carry_members = *carry_members;
                let base_rev = *base_topology_rev;

                let mut primary_nodes = Vec::new();
                if view.selection.nodes.contains(&node_id) {
                    primary_nodes.push(node_id);
                    for &id in &view.selection.nodes {
                        if id != node_id {
                            primary_nodes.push(id);
                        }
                    }
                } else {
                    primary_nodes.push(node_id);
                }
                primary_nodes.retain(|&id| {
                    view.is_node_effectively_visible(id)
                        && source.node(id).is_some_and(|n| policy.node_draggable(&n))
                });

                let mut moving_ids = primary_nodes.clone();
                if carry_members {
                    expand_drag_carry(source, view, policy, self.config, &mut moving_ids);
                }
                let origins: Vec<(NodeId, CanvasPoint)> = moving_ids
                    .iter()
                    .copied()
                    .filter_map(|id| source.node(id).map(|n| (id, n.pos)))
                    .collect();
                if origins.is_empty() {
                    self.mode = InteractionMode::Idle;
                    return self.idle_output();
                }

                // Exclude the carried nodes and their branch descendants, including folded cards.
                let container_excluded = moving_ids.iter().copied().collect();
                let mut branch_excluded = FxHashSet::default();
                let mut stack = moving_ids;
                while let Some(id) = stack.pop() {
                    if branch_excluded.insert(id) {
                        stack.extend_from_slice(view.branch_children(Some(id)));
                    }
                }

                let mut raw_delta =
                    CanvasPoint::new(canvas_pos.x - start_canvas.x, canvas_pos.y - start_canvas.y);
                let locked_axis = if modifiers.shift {
                    if raw_delta.x.abs() >= raw_delta.y.abs() {
                        raw_delta.y = 0.0;
                        Some(AlignmentAxis::Horizontal)
                    } else {
                        raw_delta.x = 0.0;
                        Some(AlignmentAxis::Vertical)
                    }
                } else {
                    None
                };
                let drag_cfg = if modifiers.alt {
                    InteractionConfig {
                        grid_snap: None,
                        alignment_snap_px: None,
                        ..self.config
                    }
                } else {
                    self.config
                };
                let (mut delta, mut guides, locks) = snap_drag_delta_with_config(
                    drag_cfg,
                    source,
                    view,
                    viewport_size,
                    &origins,
                    raw_delta,
                    AlignmentSnapLocks::default(),
                );
                if let Some(axis) = locked_axis {
                    match axis {
                        AlignmentAxis::Horizontal => {
                            delta.y = 0.0;
                            let y = view
                                .node_rect(source, origins[0].0)
                                .and_then(|r| r.center())
                                .map_or(origins[0].1.y, |c| c.y);
                            guides.push(AlignmentGuide {
                                axis: AlignmentAxis::Horizontal,
                                coordinate: y,
                            });
                        }
                        AlignmentAxis::Vertical => {
                            delta.x = 0.0;
                            let x = view
                                .node_rect(source, origins[0].0)
                                .and_then(|r| r.center())
                                .map_or(origins[0].1.x, |c| c.x);
                            guides.push(AlignmentGuide {
                                axis: AlignmentAxis::Vertical,
                                coordinate: x,
                            });
                        }
                    }
                }
                let drop_preview = self.config.enable_semantic_drop.then(|| {
                    evaluate_drop_zone_with_exclusions(
                        source,
                        view,
                        canvas_pos,
                        primary_nodes.len(),
                        &branch_excluded,
                        &container_excluded,
                        self.config.drop_zone,
                    )
                });
                self.mode = InteractionMode::DraggingNodes {
                    primary_nodes,
                    origins,
                    branch_excluded,
                    container_excluded,
                    start_canvas,
                    current_view: pos,
                    delta,
                    guides,
                    locks,
                    drop_preview,
                    base_topology_rev: base_rev,
                };
                InteractionOutput {
                    cursor: self.cursor_hint(),
                    needs_redraw: true,
                    needs_tick: !auto_pan_velocity(pos, viewport_size, self.config).is_zero(),
                    ..InteractionOutput::default()
                }
            }

            InteractionMode::DraggingNodes {
                primary_nodes,
                origins,
                branch_excluded,
                container_excluded,
                start_canvas,
                current_view,
                delta,
                guides,
                locks,
                drop_preview,
                ..
            } => {
                *current_view = pos;
                let mut raw_delta =
                    CanvasPoint::new(canvas_pos.x - start_canvas.x, canvas_pos.y - start_canvas.y);
                let locked_axis = if modifiers.shift {
                    if raw_delta.x.abs() >= raw_delta.y.abs() {
                        raw_delta.y = 0.0;
                        Some(AlignmentAxis::Horizontal)
                    } else {
                        raw_delta.x = 0.0;
                        Some(AlignmentAxis::Vertical)
                    }
                } else {
                    None
                };
                let drag_cfg = if modifiers.alt {
                    InteractionConfig {
                        grid_snap: None,
                        alignment_snap_px: None,
                        ..self.config
                    }
                } else {
                    self.config
                };
                let prev_locks = if modifiers.alt {
                    AlignmentSnapLocks::default()
                } else {
                    *locks
                };
                let (mut snapped, mut next_guides, next_locks) = snap_drag_delta_with_config(
                    drag_cfg,
                    source,
                    view,
                    viewport_size,
                    origins,
                    raw_delta,
                    prev_locks,
                );
                if let Some(axis) = locked_axis {
                    match axis {
                        AlignmentAxis::Horizontal => {
                            snapped.y = 0.0;
                            let y = view
                                .node_rect(source, origins[0].0)
                                .and_then(|r| r.center())
                                .map_or(origins[0].1.y, |c| c.y);
                            next_guides.push(AlignmentGuide {
                                axis: AlignmentAxis::Horizontal,
                                coordinate: y,
                            });
                        }
                        AlignmentAxis::Vertical => {
                            snapped.x = 0.0;
                            let x = view
                                .node_rect(source, origins[0].0)
                                .and_then(|r| r.center())
                                .map_or(origins[0].1.x, |c| c.x);
                            next_guides.push(AlignmentGuide {
                                axis: AlignmentAxis::Vertical,
                                coordinate: x,
                            });
                        }
                    }
                }
                *delta = snapped;
                *guides = next_guides;
                *locks = next_locks;
                *drop_preview = self.config.enable_semantic_drop.then(|| {
                    evaluate_drop_zone_with_exclusions(
                        source,
                        view,
                        canvas_pos,
                        primary_nodes.len(),
                        branch_excluded,
                        container_excluded,
                        self.config.drop_zone,
                    )
                });
                InteractionOutput {
                    cursor: self.cursor_hint(),
                    needs_redraw: true,
                    needs_tick: !auto_pan_velocity(pos, viewport_size, self.config).is_zero(),
                    ..InteractionOutput::default()
                }
            }

            InteractionMode::ResizingNode {
                node,
                handle,
                start_canvas,
                current_view,
                initial_rect,
                initial_sizing,
                initial_origin,
                current_rect,
                current_pos,
                current_sizing,
                guides,
                ..
            } => {
                *current_view = pos;
                let mut dx = canvas_pos.x - start_canvas.x;
                let mut dy = canvas_pos.y - start_canvas.y;
                if modifiers.shift
                    && matches!(
                        *handle,
                        ResizeHandle::TopLeft
                            | ResizeHandle::TopRight
                            | ResizeHandle::BottomLeft
                            | ResizeHandle::BottomRight
                    )
                    && initial_rect.size.width > 1e-3
                    && initial_rect.size.height > 1e-3
                {
                    let aspect = initial_rect.size.width / initial_rect.size.height;
                    let sx =
                        if matches!(*handle, ResizeHandle::TopRight | ResizeHandle::BottomRight) {
                            1.0_f32
                        } else {
                            -1.0_f32
                        };
                    let sy = if matches!(
                        *handle,
                        ResizeHandle::BottomLeft | ResizeHandle::BottomRight
                    ) {
                        1.0_f32
                    } else {
                        -1.0_f32
                    };
                    let dw = dx * sx;
                    let dh = dy * sy;
                    if (dw / initial_rect.size.width).abs() >= (dh / initial_rect.size.height).abs()
                    {
                        dy = (dw / aspect) * sy;
                    } else {
                        dx = (dh * aspect) * sx;
                    }
                }
                let resize_cfg = if modifiers.alt || modifiers.shift {
                    InteractionConfig {
                        grid_snap: if modifiers.alt {
                            None
                        } else {
                            self.config.grid_snap
                        },
                        alignment_snap_px: None,
                        ..self.config
                    }
                } else {
                    self.config
                };
                let (next_rect, next_pos, next_guides) = snap_resize_rect_with_config(
                    resize_cfg,
                    source,
                    view,
                    viewport_size,
                    *node,
                    *initial_rect,
                    *initial_origin,
                    *handle,
                    dx,
                    dy,
                );
                *current_rect = next_rect;
                *current_pos = next_pos;
                *current_sizing = compute_resized_sizing(*initial_sizing, *handle, next_rect);
                *guides = next_guides;
                InteractionOutput {
                    cursor: self.cursor_hint(),
                    needs_redraw: true,
                    needs_tick: !auto_pan_velocity(pos, viewport_size, self.config).is_zero(),
                    ..InteractionOutput::default()
                }
            }

            InteractionMode::BendingEdge {
                edge,
                initial_route,
                current_route,
                current_view,
                handle_pos,
                ..
            } => {
                *current_view = pos;
                let snapped = if modifiers.alt {
                    canvas_pos
                } else {
                    match self.config.grid_snap {
                        Some(g) if g.is_positive_finite() => CanvasPoint::new(
                            (canvas_pos.x / g.width).round() * g.width,
                            (canvas_pos.y / g.height).round() * g.height,
                        ),
                        _ => canvas_pos,
                    }
                };
                let next_route = initial_route.with_center(Some(snapped));
                *current_route = next_route;
                *handle_pos = source
                    .edge(*edge)
                    .and_then(|facts| view.resolve_edge_with_route(source, &facts, next_route))
                    .map_or(snapped, |route| route.path.label.point);
                InteractionOutput {
                    cursor: self.cursor_hint(),
                    needs_redraw: true,
                    needs_tick: !auto_pan_velocity(pos, viewport_size, self.config).is_zero(),
                    ..InteractionOutput::default()
                }
            }

            InteractionMode::Panning { last_view } => {
                let delta = ViewDelta::between(*last_view, pos);
                *last_view = pos;
                if let Some(next) = pan_viewport(view.viewport, delta, self.constraints)
                    && next != view.viewport
                {
                    view.viewport = next;
                    return InteractionOutput {
                        events: vec![CanvasEvent::ViewportChanged {
                            viewport: next,
                            origin: ChangeOrigin::User,
                        }],
                        cursor: self.cursor_hint(),
                        needs_redraw: true,
                        ..InteractionOutput::default()
                    };
                }
                self.idle_output()
            }

            InteractionMode::PendingMarquee {
                start_view,
                start_canvas,
                selection_mode,
                baseline,
            } => {
                if start_view.distance_to(pos) < self.config.canvas_drag_threshold_px {
                    return self.idle_output();
                }
                let start_canvas = *start_canvas;
                let selection_mode = *selection_mode;
                let baseline = baseline.clone();
                let before = view.selection.clone();
                apply_marquee_selection(
                    source,
                    view,
                    policy,
                    start_canvas,
                    canvas_pos,
                    selection_mode,
                    &baseline,
                );
                let events = if view.selection != before {
                    vec![CanvasEvent::SelectionChanged {
                        selection: view.selection.clone(),
                        origin: ChangeOrigin::User,
                    }]
                } else {
                    Vec::new()
                };
                self.mode = InteractionMode::Marquee {
                    current_view: pos,
                    start_canvas,
                    current_canvas: canvas_pos,
                    selection_mode,
                    baseline,
                };
                InteractionOutput {
                    events,
                    cursor: self.cursor_hint(),
                    needs_redraw: true,
                    needs_tick: !auto_pan_velocity(pos, viewport_size, self.config).is_zero(),
                    ..InteractionOutput::default()
                }
            }

            InteractionMode::Marquee {
                current_view,
                start_canvas,
                current_canvas,
                selection_mode,
                baseline,
            } => {
                *current_view = pos;
                *current_canvas = canvas_pos;
                let before = view.selection.clone();
                apply_marquee_selection(
                    source,
                    view,
                    policy,
                    *start_canvas,
                    canvas_pos,
                    *selection_mode,
                    baseline,
                );
                let events = if view.selection != before {
                    vec![CanvasEvent::SelectionChanged {
                        selection: view.selection.clone(),
                        origin: ChangeOrigin::User,
                    }]
                } else {
                    Vec::new()
                };
                InteractionOutput {
                    events,
                    cursor: self.cursor_hint(),
                    needs_redraw: true,
                    needs_tick: !auto_pan_velocity(pos, viewport_size, self.config).is_zero(),
                    ..InteractionOutput::default()
                }
            }

            InteractionMode::PendingLasso {
                start_view,
                start_canvas,
                selection_mode,
                baseline,
            } => {
                if start_view.distance_to(pos) < self.config.canvas_drag_threshold_px {
                    return self.idle_output();
                }
                let points = vec![*start_canvas, canvas_pos];
                let selection_mode = *selection_mode;
                let baseline = baseline.clone();
                self.mode = InteractionMode::Lassoing {
                    current_view: pos,
                    points,
                    selection_mode,
                    baseline,
                };
                InteractionOutput {
                    cursor: self.cursor_hint(),
                    needs_redraw: true,
                    needs_tick: !auto_pan_velocity(pos, viewport_size, self.config).is_zero(),
                    ..InteractionOutput::default()
                }
            }

            InteractionMode::Lassoing {
                current_view,
                points,
                selection_mode,
                baseline,
            } => {
                *current_view = pos;
                let min_step = 4.0 / view.viewport.zoom.max(0.05);
                if points
                    .last()
                    .is_none_or(|last| last.distance_to(canvas_pos) >= min_step)
                {
                    points.push(canvas_pos);
                }
                let before = view.selection.clone();
                apply_lasso_selection(source, view, policy, points, *selection_mode, baseline);
                let events = if view.selection != before {
                    vec![CanvasEvent::SelectionChanged {
                        selection: view.selection.clone(),
                        origin: ChangeOrigin::User,
                    }]
                } else {
                    Vec::new()
                };
                InteractionOutput {
                    events,
                    cursor: self.cursor_hint(),
                    needs_redraw: true,
                    needs_tick: !auto_pan_velocity(pos, viewport_size, self.config).is_zero(),
                    ..InteractionOutput::default()
                }
            }

            InteractionMode::CuttingEdges {
                current_view,
                polyline,
                hit_edges,
                ..
            } => {
                *current_view = pos;
                let prev = polyline.last().copied().unwrap_or(canvas_pos);
                let min_step = 2.0 / view.viewport.zoom.max(0.05);
                if prev.distance_to(canvas_pos) >= min_step {
                    for eid in view.edges_crossing_segment(source, prev, canvas_pos) {
                        if source.edge(eid).is_some_and(|e| {
                            edge_effectively_visible(view, &e) && policy.edge_deletable(&e)
                        }) {
                            hit_edges.insert(eid);
                        }
                    }
                    polyline.push(canvas_pos);
                }
                InteractionOutput {
                    cursor: self.cursor_hint(),
                    needs_redraw: true,
                    needs_tick: !auto_pan_velocity(pos, viewport_size, self.config).is_zero(),
                    ..InteractionOutput::default()
                }
            }

            InteractionMode::Connecting {
                from,
                kind,
                phase,
                current_view,
                current_canvas,
                reconnecting,
                snapped_target,
                cycle_cache,
                ..
            } => {
                *current_view = pos;
                *current_canvas = canvas_pos;
                if let ConnectPhase::Pressed {
                    start_view,
                    dragged,
                    ..
                } = phase
                    && !*dragged
                    && *start_view != pos
                    && start_view.distance_to(pos) >= self.config.connection_drag_threshold_px
                {
                    *dragged = true;
                }
                let from_ep = *from;
                let edge_kind = *kind;
                let reconn = *reconnecting;
                let prev_valid_target = snapped_target
                    .as_ref()
                    .and_then(|(ep, decision)| decision.is_allowed().then_some(*ep));
                *snapped_target = resolve_connection_target(
                    source,
                    view,
                    pos,
                    from_ep,
                    edge_kind,
                    prev_valid_target,
                    reconn,
                    cycle_cache.as_ref(),
                    policy,
                    validator,
                    self.config,
                );
                let allow_auto_pan = matches!(phase, ConnectPhase::Pressed { .. });
                InteractionOutput {
                    cursor: self.cursor_hint(),
                    needs_redraw: true,
                    needs_tick: allow_auto_pan
                        && !auto_pan_velocity(pos, viewport_size, self.config).is_zero(),
                    ..InteractionOutput::default()
                }
            }

            InteractionMode::ExternalDragging { .. } => {
                self.on_external_drag_move(source, view, pos, viewport_size)
            }
        }
    }

    /// Handles pointer release, sampling final `pos` before committing node drags/resizes, bends,
    /// semantic drops, marquee/lasso, or connections.
    pub fn on_pointer_up<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &mut CanvasView,
        pos: ViewPoint,
        policy: &GraphPolicy,
        validator: Option<ConnectionValidator<'_>>,
    ) -> InteractionOutput {
        if matches!(
            self.mode,
            InteractionMode::Connecting {
                phase: ConnectPhase::ClickArmed,
                ..
            }
        ) {
            return self.idle_output();
        }

        // Sample final pointer coordinates before committing when release moved past the last
        // observed pointer position so fast flicks/releases never lose the final delta while
        // zero-movement clicks remain no-ops.
        let needs_final_sample = pos.is_finite()
            && match &self.mode {
                InteractionMode::DraggingNodes { current_view, .. }
                | InteractionMode::ResizingNode { current_view, .. }
                | InteractionMode::BendingEdge { current_view, .. }
                | InteractionMode::Connecting { current_view, .. } => *current_view != pos,
                _ => false,
            };
        if needs_final_sample {
            let _ = self.on_pointer_move(source, view, pos, ViewSize::default(), policy, validator);
        }

        let mode = std::mem::replace(&mut self.mode, InteractionMode::Idle);
        let cursor = self.cursor_hint();

        match mode {
            InteractionMode::Idle
            | InteractionMode::Panning { .. }
            | InteractionMode::ExternalDragging { .. } => InteractionOutput {
                cursor,
                ..InteractionOutput::default()
            },

            InteractionMode::PendingNodeDrag {
                node,
                selection_mode,
                deferred_toggle_deselect,
                ..
            } => {
                let mut events = vec![CanvasEvent::NodeClicked {
                    node,
                    view_pos: pos,
                }];
                let mut needs_redraw = false;
                if deferred_toggle_deselect
                    && source
                        .node(node)
                        .is_some_and(|n| policy.node_selectable(&n))
                {
                    view.selection.select_node(node, SelectionMode::Toggle);
                    events.push(CanvasEvent::SelectionChanged {
                        selection: view.selection.clone(),
                        origin: ChangeOrigin::User,
                    });
                    needs_redraw = true;
                } else if selection_mode == SelectionMode::Replace
                    && (view.selection.nodes.len() > 1 || !view.selection.edges.is_empty())
                    && source
                        .node(node)
                        .is_some_and(|n| policy.node_selectable(&n))
                {
                    view.selection.select_node(node, SelectionMode::Replace);
                    events.push(CanvasEvent::SelectionChanged {
                        selection: view.selection.clone(),
                        origin: ChangeOrigin::User,
                    });
                    needs_redraw = true;
                }
                InteractionOutput {
                    events,
                    cursor,
                    needs_redraw,
                    ..InteractionOutput::default()
                }
            }

            InteractionMode::DraggingNodes {
                mut primary_nodes,
                origins,
                delta,
                drop_preview,
                base_topology_rev,
                ..
            } => {
                let mut changes = Vec::new();
                let mut events = Vec::new();

                let intent = drop_preview.map(|preview| preview.intent);
                let is_merge = matches!(intent, Some(DropIntent::MergeInto { .. }));
                let has_motion = delta.x != 0.0 || delta.y != 0.0;
                let moved_nodes: FxHashSet<_> = origins
                    .iter()
                    .filter(|_| has_motion && !is_merge)
                    .map(|&(id, _)| id)
                    .collect();
                let mut container_overrides = BTreeMap::new();
                if self.config.drop_zone.enable_container_drop
                    && let Some(intent) = intent
                {
                    match intent {
                        DropIntent::InsideContainer { container } => {
                            for &node in &primary_nodes {
                                if node != container
                                    && source
                                        .node(node)
                                        .is_some_and(|n| n.container != Some(container))
                                {
                                    container_overrides.insert(node, Some(container));
                                }
                            }
                        }
                        DropIntent::Canvas { .. } => {
                            container_overrides = detached_containers(
                                source,
                                view,
                                &primary_nodes,
                                &origins,
                                &moved_nodes,
                                delta,
                            );
                        }
                        _ => {}
                    }
                }

                if !is_merge && has_motion {
                    let moves: Vec<(NodeId, CanvasPoint)> = origins
                        .iter()
                        .copied()
                        .filter(|&(id, _)| source.node(id).is_some())
                        .map(|(id, orig)| (id, orig.offset(delta)))
                        .collect();
                    if !moves.is_empty() {
                        changes.push(GraphChange::MoveNodes(moves));
                        changes.extend(shifted_bent_edge_changes(source, &moved_nodes, delta));
                    }
                }

                changes.extend(
                    container_overrides
                        .iter()
                        .map(|(&node, &container)| GraphChange::SetContainer { node, container }),
                );
                if !is_merge && (has_motion || !container_overrides.is_empty()) {
                    let expansion_candidates = origins.iter().filter(|(id, _)| {
                        has_motion || container_overrides.get(id).is_some_and(Option::is_some)
                    });
                    changes.extend(expand_container_changes(
                        source,
                        view,
                        expansion_candidates,
                        &moved_nodes,
                        delta,
                        &container_overrides,
                    ));
                }

                // Apply semantic drop intents for primary dragged roots.
                if let Some(preview) = drop_preview {
                    let committed = match preview.intent {
                        DropIntent::AsChild { parent, side } => {
                            changes.extend(branch_drop_changes(
                                source,
                                view,
                                &mut primary_nodes,
                                Some(parent),
                                [None, None],
                                Some(side),
                            ));
                            !primary_nodes.is_empty()
                        }
                        DropIntent::InsertSibling {
                            parent,
                            before_node,
                            after_node,
                            ..
                        } => {
                            changes.extend(branch_drop_changes(
                                source,
                                view,
                                &mut primary_nodes,
                                parent,
                                [before_node, after_node],
                                None,
                            ));
                            !primary_nodes.is_empty()
                        }
                        DropIntent::InsideContainer { .. }
                        | DropIntent::MergeInto { .. }
                        | DropIntent::SpliceEdge { .. } => true,
                        DropIntent::Canvas { .. } => !container_overrides.is_empty(),
                    };
                    if committed {
                        events.push(CanvasEvent::DropCommitted {
                            preview,
                            dragged_nodes: primary_nodes,
                            external_payload_id: None,
                        });
                    }
                }

                InteractionOutput {
                    batch: ChangeBatch::new(changes, base_topology_rev),
                    events,
                    cursor,
                    needs_redraw: true,
                    ..InteractionOutput::default()
                }
            }

            InteractionMode::ResizingNode {
                node,
                initial_sizing,
                initial_pos,
                current_sizing,
                current_pos,
                base_topology_rev,
                ..
            } => {
                let mut changes = Vec::new();
                if source.node(node).is_some() {
                    if current_pos != initial_pos {
                        changes.push(GraphChange::MoveNodes(vec![(node, current_pos)]));
                    }
                    if current_sizing != initial_sizing {
                        changes.push(GraphChange::ResizeNode {
                            node,
                            sizing: current_sizing,
                        });
                    }
                }
                InteractionOutput {
                    batch: ChangeBatch::new(changes, base_topology_rev),
                    cursor,
                    needs_redraw: true,
                    ..InteractionOutput::default()
                }
            }

            InteractionMode::BendingEdge {
                edge,
                initial_route,
                current_route,
                base_topology_rev,
                ..
            } => {
                let mut changes = Vec::new();
                if current_route != initial_route
                    && current_route.is_valid()
                    && source.edge(edge).is_some()
                {
                    changes.push(GraphChange::SetEdgeRoute {
                        edge,
                        route: current_route,
                        waypoints: None,
                    });
                }
                InteractionOutput {
                    batch: ChangeBatch::new(changes, base_topology_rev),
                    cursor,
                    needs_redraw: true,
                    ..InteractionOutput::default()
                }
            }

            InteractionMode::PendingMarquee { selection_mode, .. }
            | InteractionMode::PendingLasso { selection_mode, .. } => {
                if let Some(backdrop_id) = view.pick_backdrop_node(source, pos)
                    && source
                        .node(backdrop_id)
                        .is_some_and(|n| policy.node_selectable(&n))
                {
                    let before = view.selection.clone();
                    view.selection.select_node(backdrop_id, selection_mode);
                    if view.selection.nodes.contains(&backdrop_id) {
                        view.bring_to_front(backdrop_id);
                    }
                    let mut events = vec![CanvasEvent::NodeClicked {
                        node: backdrop_id,
                        view_pos: pos,
                    }];
                    if view.selection != before {
                        events.push(CanvasEvent::SelectionChanged {
                            selection: view.selection.clone(),
                            origin: ChangeOrigin::User,
                        });
                    }
                    return InteractionOutput {
                        events,
                        cursor,
                        needs_redraw: true,
                        ..InteractionOutput::default()
                    };
                }
                if selection_mode == SelectionMode::Replace && !view.selection.is_empty() {
                    view.selection.clear();
                    return InteractionOutput {
                        events: vec![CanvasEvent::SelectionChanged {
                            selection: view.selection.clone(),
                            origin: ChangeOrigin::User,
                        }],
                        cursor,
                        needs_redraw: true,
                        ..InteractionOutput::default()
                    };
                }
                InteractionOutput {
                    cursor,
                    ..InteractionOutput::default()
                }
            }

            InteractionMode::Marquee { .. } | InteractionMode::Lassoing { .. } => {
                InteractionOutput {
                    cursor,
                    needs_redraw: true,
                    ..InteractionOutput::default()
                }
            }

            InteractionMode::CuttingEdges {
                polyline,
                mut hit_edges,
                base_topology_rev,
                ..
            } => {
                if pos.is_finite()
                    && let Some(release_canvas) = pos.to_canvas_point(view.viewport)
                    && let Some(&last) = polyline.last()
                    && last != release_canvas
                {
                    for eid in view.edges_crossing_segment(source, last, release_canvas) {
                        hit_edges.insert(eid);
                    }
                }
                let edges: Vec<EdgeId> = hit_edges
                    .into_iter()
                    .filter(|&eid| {
                        !view.is_edge_proxied(eid)
                            && source.edge(eid).is_some_and(|e| {
                                edge_effectively_visible(view, &e) && policy.edge_deletable(&e)
                            })
                    })
                    .collect();
                if edges.is_empty() {
                    return InteractionOutput {
                        cursor,
                        needs_redraw: true,
                        ..InteractionOutput::default()
                    };
                }
                InteractionOutput {
                    batch: ChangeBatch::new(
                        vec![GraphChange::Delete {
                            nodes: Vec::new(),
                            edges: edges.clone(),
                        }],
                        base_topology_rev,
                    ),
                    events: vec![CanvasEvent::EdgesCut { edges }],
                    cursor,
                    needs_redraw: true,
                    ..InteractionOutput::default()
                }
            }

            InteractionMode::Connecting {
                from,
                from_direction,
                kind,
                reverse_preview,
                phase,
                reconnecting,
                snapped_target,
                cycle_cache,
                base_topology_rev,
                ..
            } => {
                if let ConnectPhase::Pressed {
                    dragged: false,
                    arm_on_click,
                    ..
                } = phase
                {
                    if arm_on_click && self.config.connect_on_click {
                        self.mode = InteractionMode::Connecting {
                            from,
                            from_direction,
                            kind,
                            reverse_preview,
                            phase: ConnectPhase::ClickArmed,
                            current_view: pos,
                            current_canvas: pos.to_canvas_point(view.viewport).unwrap_or_default(),
                            reconnecting,
                            snapped_target,
                            cycle_cache,
                            base_topology_rev,
                        };
                    }
                    return InteractionOutput {
                        cursor: self.cursor_hint(),
                        needs_redraw: true,
                        ..InteractionOutput::default()
                    };
                }

                if let Some((target_ep, _)) = snapped_target {
                    return finish_connection(
                        source,
                        policy,
                        validator,
                        from,
                        target_ep,
                        kind,
                        reconnecting,
                        base_topology_rev,
                        cursor,
                    );
                }

                let mut changes = Vec::new();
                if let Some((edge_id, _)) = reconnecting
                    && source
                        .edge(edge_id)
                        .is_some_and(|e| policy.edge_deletable(&e))
                {
                    changes.push(GraphChange::Disconnect(edge_id));
                }
                let dropped_wire = if reconnecting.is_none() && source.node(from.node).is_some() {
                    pos.to_canvas_point(view.viewport)
                        .map(|canvas_pos| WireDrop {
                            from_node: from.node,
                            from_anchor: from.anchor,
                            from_port: from.anchor.port_id(),
                            from_direction,
                            kind,
                            canvas_pos,
                            view_pos: pos,
                        })
                } else {
                    None
                };
                let mut events = Vec::new();
                if let Some(wire) = dropped_wire {
                    events.push(CanvasEvent::WireDropped(wire));
                }
                InteractionOutput {
                    batch: ChangeBatch::new(changes, base_topology_rev),
                    events,
                    dropped_wire,
                    cursor,
                    needs_redraw: true,
                    ..InteractionOutput::default()
                }
            }
        }
    }

    // -----------------------------------------------------------------------
    // Wheel, Keyboard & Tick
    // -----------------------------------------------------------------------

    /// Pans the viewport by a screen-pixel delta.
    pub fn on_wheel_pan(&self, view: &mut CanvasView, delta: ViewDelta) -> InteractionOutput {
        if let Some(next) = pan_viewport(view.viewport, delta, self.constraints)
            && next != view.viewport
        {
            view.viewport = next;
            return InteractionOutput {
                events: vec![CanvasEvent::ViewportChanged {
                    viewport: next,
                    origin: ChangeOrigin::User,
                }],
                cursor: self.cursor_hint(),
                needs_redraw: true,
                ..InteractionOutput::default()
            };
        }
        self.idle_output()
    }

    /// Zooms the viewport anchored at `anchor` screen pixels.
    pub fn on_wheel_zoom(
        &self,
        view: &mut CanvasView,
        anchor: ViewPoint,
        target_zoom: f32,
    ) -> InteractionOutput {
        if let Some(next) = zoom_viewport(
            view.viewport,
            anchor,
            target_zoom,
            self.config.min_zoom,
            self.config.max_zoom,
            self.constraints,
        ) && next != view.viewport
        {
            view.viewport = next;
            return InteractionOutput {
                events: vec![CanvasEvent::ViewportChanged {
                    viewport: next,
                    origin: ChangeOrigin::User,
                }],
                cursor: self.cursor_hint(),
                needs_redraw: true,
                ..InteractionOutput::default()
            };
        }
        self.idle_output()
    }

    /// Handles semantic keyboard actions including topological mindmap navigation, fold, and focus.
    pub fn on_key<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &mut CanvasView,
        action: CanvasKeyAction,
        policy: &GraphPolicy,
    ) -> InteractionOutput {
        let base_rev = source.revisions().map(|r| r.topology);
        match action {
            CanvasKeyAction::Escape => {
                if !self.is_idle() {
                    return self.cancel();
                }
                if !view.selection.is_empty() {
                    view.selection.clear();
                    return InteractionOutput {
                        events: vec![CanvasEvent::SelectionChanged {
                            selection: view.selection.clone(),
                            origin: ChangeOrigin::User,
                        }],
                        cursor: self.cursor_hint(),
                        needs_redraw: true,
                        ..InteractionOutput::default()
                    };
                }
                self.idle_output()
            }
            CanvasKeyAction::DeleteSelection => {
                let canceled = !self.is_idle();
                self.mode = InteractionMode::Idle;
                if view.selection.is_empty() {
                    return InteractionOutput {
                        cursor: self.cursor_hint(),
                        needs_redraw: canceled,
                        ..InteractionOutput::default()
                    };
                }
                let nodes: Vec<NodeId> = view
                    .selection
                    .nodes
                    .iter()
                    .copied()
                    .filter(|&id| source.node(id).is_some_and(|n| policy.node_deletable(&n)))
                    .collect();
                let edges: Vec<EdgeId> = view
                    .selection
                    .edges
                    .iter()
                    .copied()
                    .filter(|&id| {
                        source.edge(id).is_some_and(|e| {
                            edge_effectively_visible(view, &e) && policy.edge_deletable(&e)
                        })
                    })
                    .collect();
                if nodes.is_empty() && edges.is_empty() {
                    return InteractionOutput {
                        cursor: self.cursor_hint(),
                        needs_redraw: canceled,
                        ..InteractionOutput::default()
                    };
                }
                InteractionOutput {
                    batch: ChangeBatch::new(vec![GraphChange::Delete { nodes, edges }], base_rev),
                    cursor: self.cursor_hint(),
                    needs_redraw: true,
                    ..InteractionOutput::default()
                }
            }
            CanvasKeyAction::EditSelection => {
                let mut selected = view.selection.nodes.iter().copied().filter(|&id| {
                    view.is_node_effectively_visible(id) && source.node(id).is_some()
                });
                let mut output = self.idle_output();
                if let Some(node) = selected.next()
                    && selected.next().is_none()
                {
                    output.events.push(CanvasEvent::EditRequested(node));
                }
                output
            }
            CanvasKeyAction::NavigateBack | CanvasKeyAction::NavigateForward => self.idle_output(),
            CanvasKeyAction::SelectAll => {
                let before = view.selection.clone();
                source.for_each_node(&mut |node| {
                    if view.is_node_effectively_visible(node.id) && policy.node_selectable(&node) {
                        view.selection.nodes.insert(node.id);
                    }
                });
                source.for_each_edge(&mut |edge| {
                    if edge_effectively_visible(view, &edge) && policy.edge_selectable(&edge) {
                        view.selection.edges.insert(edge.id);
                    }
                });
                let changed = view.selection != before;
                let events = if changed {
                    vec![CanvasEvent::SelectionChanged {
                        selection: view.selection.clone(),
                        origin: ChangeOrigin::User,
                    }]
                } else {
                    Vec::new()
                };
                InteractionOutput {
                    events,
                    cursor: self.cursor_hint(),
                    needs_redraw: changed,
                    ..InteractionOutput::default()
                }
            }
            CanvasKeyAction::Nudge { dx, dy, fast } => {
                if !self.is_idle() || view.selection.nodes.is_empty() || (dx == 0 && dy == 0) {
                    return self.idle_output();
                }
                let base_step = if self.config.nudge_step_canvas.is_finite()
                    && self.config.nudge_step_canvas > 0.0
                {
                    self.config.nudge_step_canvas
                } else {
                    10.0
                };
                let step = base_step * if fast { 5.0 } else { 1.0 };
                let raw_delta = CanvasPoint::new(f32::from(dx) * step, f32::from(dy) * step);
                let mut moving_ids: Vec<NodeId> = view
                    .selection
                    .nodes
                    .iter()
                    .copied()
                    .filter(|&id| {
                        view.is_node_effectively_visible(id)
                            && source.node(id).is_some_and(|n| policy.node_draggable(&n))
                    })
                    .collect();
                expand_drag_carry(source, view, policy, self.config, &mut moving_ids);
                let origins: Vec<(NodeId, CanvasPoint)> = moving_ids
                    .iter()
                    .copied()
                    .filter_map(|id| source.node(id).map(|node| (id, node.pos)))
                    .collect();
                if origins.is_empty() {
                    return self.idle_output();
                }
                let delta = clamp_drag_delta_to_extents(source, view, &origins, raw_delta);
                if delta.x == 0.0 && delta.y == 0.0 {
                    return self.idle_output();
                }
                let moves: Vec<(NodeId, CanvasPoint)> = origins
                    .iter()
                    .map(|&(id, pos)| (id, pos.offset(delta)))
                    .collect();
                let moved_set: FxHashSet<NodeId> = moves.iter().map(|(id, _)| *id).collect();
                let mut changes = vec![GraphChange::MoveNodes(moves)];
                changes.extend(shifted_bent_edge_changes(source, &moved_set, delta));
                changes.extend(expand_container_changes(
                    source,
                    view,
                    &origins,
                    &moved_set,
                    delta,
                    &BTreeMap::new(),
                ));
                InteractionOutput {
                    batch: ChangeBatch::new(changes, base_rev),
                    cursor: self.cursor_hint(),
                    needs_redraw: true,
                    ..InteractionOutput::default()
                }
            }
            CanvasKeyAction::NavigateParent
            | CanvasKeyAction::NavigateFirstChild
            | CanvasKeyAction::NavigatePrevSibling
            | CanvasKeyAction::NavigateNextSibling => {
                let Some(&current) = view.selection.nodes.iter().next() else {
                    return self.idle_output();
                };
                let (tree_target, dir) = match action {
                    CanvasKeyAction::NavigateParent => (view.navigate_parent(current), (-1.0, 0.0)),
                    CanvasKeyAction::NavigateFirstChild => {
                        (view.navigate_first_child(current), (1.0, 0.0))
                    }
                    CanvasKeyAction::NavigatePrevSibling => {
                        (view.navigate_prev_sibling(current), (0.0, -1.0))
                    }
                    CanvasKeyAction::NavigateNextSibling => {
                        (view.navigate_next_sibling(current), (0.0, 1.0))
                    }
                    _ => (None, (0.0, 0.0)),
                };
                // Fall back to spatial directional navigation on non-branch DAGs / Shader Graphs.
                let target = tree_target
                    .filter(|&n| source.node(n).is_some_and(|f| policy.node_selectable(&f)))
                    .or_else(|| {
                        let has_branch_structure = source
                            .node(current)
                            .is_some_and(|n| n.branch_parent.is_some())
                            || !view.branch_children(Some(current)).is_empty();
                        if has_branch_structure {
                            None
                        } else {
                            view.focus_directional_node(source, policy, dir.0, dir.1)
                        }
                    });
                if let Some(next) = target
                    && source
                        .node(next)
                        .is_some_and(|n| policy.node_selectable(&n))
                {
                    view.selection.select_node(next, SelectionMode::Replace);
                    view.bring_to_front(next);
                    return InteractionOutput {
                        events: vec![CanvasEvent::SelectionChanged {
                            selection: view.selection.clone(),
                            origin: ChangeOrigin::User,
                        }],
                        cursor: self.cursor_hint(),
                        needs_redraw: true,
                        ..InteractionOutput::default()
                    };
                }
                self.idle_output()
            }
            CanvasKeyAction::FocusNext { reverse } => {
                if let Some(next) = view.focus_next_node(source, policy, reverse) {
                    view.selection.select_node(next, SelectionMode::Replace);
                    view.bring_to_front(next);
                    return InteractionOutput {
                        events: vec![CanvasEvent::SelectionChanged {
                            selection: view.selection.clone(),
                            origin: ChangeOrigin::User,
                        }],
                        cursor: self.cursor_hint(),
                        needs_redraw: true,
                        ..InteractionOutput::default()
                    };
                }
                self.idle_output()
            }
            CanvasKeyAction::ToggleCollapse => {
                let Some(&current) = view.selection.nodes.iter().next() else {
                    return self.idle_output();
                };
                if view.toggle_view_collapsed(source, current) {
                    let collapsed = view.is_collapsed(current);
                    return InteractionOutput {
                        events: vec![CanvasEvent::NodeFoldToggled {
                            node: current,
                            collapsed,
                            view_local: true,
                        }],
                        cursor: self.cursor_hint(),
                        needs_redraw: true,
                        ..InteractionOutput::default()
                    };
                }
                self.idle_output()
            }
            CanvasKeyAction::FocusSubtree => {
                let Some(&current) = view.selection.nodes.iter().next() else {
                    return self.idle_output();
                };
                if view.branch_children(Some(current)).is_empty() {
                    return self.idle_output();
                }
                if view.set_focus_root(source, Some(current)) {
                    return InteractionOutput {
                        events: vec![CanvasEvent::FocusRootChanged {
                            root: Some(current),
                            origin: ChangeOrigin::User,
                        }],
                        cursor: self.cursor_hint(),
                        needs_redraw: true,
                        ..InteractionOutput::default()
                    };
                }
                self.idle_output()
            }
            CanvasKeyAction::ExitFocus => {
                if view.set_focus_root(source, None) {
                    return InteractionOutput {
                        events: vec![CanvasEvent::FocusRootChanged {
                            root: None,
                            origin: ChangeOrigin::User,
                        }],
                        cursor: self.cursor_hint(),
                        needs_redraw: true,
                        ..InteractionOutput::default()
                    };
                }
                self.idle_output()
            }
        }
    }

    /// Advances viewport auto-panning when actively dragging near the edge of the canvas.
    pub fn on_tick<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &mut CanvasView,
        dt_secs: f32,
        viewport_size: ViewSize,
        policy: &GraphPolicy,
        validator: Option<ConnectionValidator<'_>>,
    ) -> InteractionOutput {
        if !dt_secs.is_finite() || dt_secs <= 0.0 {
            return self.idle_output();
        }
        let pointer = match &self.mode {
            InteractionMode::DraggingNodes { current_view, .. }
            | InteractionMode::ResizingNode { current_view, .. }
            | InteractionMode::BendingEdge { current_view, .. }
            | InteractionMode::Marquee { current_view, .. }
            | InteractionMode::Lassoing { current_view, .. }
            | InteractionMode::CuttingEdges { current_view, .. }
            | InteractionMode::ExternalDragging { current_view, .. }
            | InteractionMode::Connecting {
                current_view,
                phase: ConnectPhase::Pressed { .. },
                ..
            } => *current_view,
            _ => return self.idle_output(),
        };
        let velocity = auto_pan_velocity(pointer, viewport_size, self.config);
        if velocity.is_zero() {
            return self.idle_output();
        }
        let step = ViewDelta::new(velocity.x * dt_secs, velocity.y * dt_secs);
        let Some(next_vp) = pan_viewport(view.viewport, step, self.constraints) else {
            return self.idle_output();
        };
        if next_vp == view.viewport {
            return self.idle_output();
        }
        view.viewport = next_vp;
        let mut out = self.on_pointer_move(source, view, pointer, viewport_size, policy, validator);
        out.events.push(CanvasEvent::ViewportChanged {
            viewport: next_vp,
            origin: ChangeOrigin::User,
        });
        out.needs_redraw = true;
        out.needs_tick = true;
        out
    }

    /// Projects active interaction state into render-ready overlays.
    #[must_use]
    pub fn presentation<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        view: &CanvasView,
    ) -> InteractionPresentation {
        let (hovered_node, hovered_edge, hovered_port) = self.visible_hover(source, view);
        let mut out = InteractionPresentation {
            gesture_active: !self.is_idle(),
            hovered_node,
            hovered_edge,
            hovered_port,
            cursor: self.cursor_hint(),
            ..InteractionPresentation::default()
        };
        match &self.mode {
            InteractionMode::DraggingNodes {
                origins,
                delta,
                guides,
                drop_preview,
                ..
            } => {
                out.dragging_nodes = origins.iter().map(|(id, _)| *id).collect();
                out.drag_delta = *delta;
                out.alignment_guides = guides.clone();
                out.drop_preview = *drop_preview;
            }
            InteractionMode::ResizingNode {
                node,
                current_rect,
                current_pos,
                current_sizing,
                guides,
                ..
            } => {
                out.resizing_node = Some(NodeResizePreview {
                    node: *node,
                    rect: *current_rect,
                    pos: *current_pos,
                    sizing: *current_sizing,
                });
                out.alignment_guides = guides.clone();
            }
            InteractionMode::BendingEdge {
                edge,
                current_route,
                handle_pos,
                ..
            } => {
                out.bending_edge = Some(EdgeBendPreview {
                    edge: *edge,
                    route: *current_route,
                    handle_pos: *handle_pos,
                });
            }
            InteractionMode::Marquee {
                start_canvas,
                current_canvas,
                ..
            } => {
                out.marquee_rect = CanvasRect::from_points(*start_canvas, *current_canvas);
            }
            InteractionMode::Lassoing { points, .. } => {
                out.lasso_polygon = points.clone();
            }
            InteractionMode::CuttingEdges {
                polyline,
                hit_edges,
                ..
            } => {
                out.cut_polyline = polyline.clone();
                out.cut_edges = hit_edges.clone();
            }
            InteractionMode::ExternalDragging { drop_preview, .. } => {
                out.drop_preview = Some(*drop_preview);
            }
            InteractionMode::Connecting {
                from,
                kind,
                reverse_preview,
                current_canvas,
                reconnecting,
                snapped_target,
                ..
            } => {
                let target_ep = snapped_target.as_ref().map(|(ep, _)| *ep);
                let (valid, rejection) = match snapped_target {
                    Some((_, ConnectionDecision::Allowed { .. })) => (Some(true), None),
                    Some((_, ConnectionDecision::Rejected(r))) => (Some(false), Some(r.clone())),
                    None => (None, None),
                };
                let cursor_rect = CanvasRect::new(*current_canvas, CanvasSize::new(1.0, 1.0));
                let target_rect = target_ep
                    .and_then(|ep| view.node_rect(source, ep.node))
                    .unwrap_or(cursor_rect);
                let start_anchor = resolve_endpoint_position(source, view, *from, target_rect);
                let end_anchor = target_ep
                    .and_then(|ep| {
                        let from_rect = view.node_rect(source, from.node).unwrap_or(cursor_rect);
                        resolve_endpoint_position(source, view, ep, from_rect)
                    })
                    .or_else(|| {
                        start_anchor.map(|sa| EdgeEndpointPosition {
                            point: *current_canvas,
                            position: opposite_side(sa.position),
                        })
                    });
                let cursor_canvas = end_anchor.map_or(*current_canvas, |a| a.point);
                let path = start_anchor.zip(end_anchor).and_then(|(sa, ea)| {
                    let endpoints = if *reverse_preview {
                        EdgePosition {
                            source: ea,
                            target: sa,
                        }
                    } else {
                        EdgePosition {
                            source: sa,
                            target: ea,
                        }
                    };
                    bezier_edge_path(endpoints.source, endpoints.target, 0.25)
                });
                out.connection_preview = Some(ConnectionPreview {
                    from_node: from.node,
                    from_anchor: from.anchor,
                    from_port: from.anchor.port_id(),
                    reconnecting_edge: reconnecting.map(|(eid, _)| eid),
                    target_node: target_ep.map(|ep| ep.node),
                    target_anchor: target_ep.map(|ep| ep.anchor),
                    target_port: target_ep.and_then(|ep| ep.anchor.port_id()),
                    kind: *kind,
                    cursor_canvas,
                    valid,
                    rejection,
                    path,
                });
            }
            _ => {}
        }
        out
    }

    fn idle_output(&self) -> InteractionOutput {
        InteractionOutput {
            cursor: self.cursor_hint(),
            ..InteractionOutput::default()
        }
    }
}

fn resolve_endpoint_position<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    ep: ConnectionEndpoint,
    other_rect: CanvasRect,
) -> Option<EdgeEndpointPosition> {
    if let Some(pid) = ep.anchor.port_id() {
        return view.port_anchor(source, pid);
    }
    let rect = view.node_rect(source, ep.node)?;
    resolve_anchor_position(rect, ep.anchor, other_rect, None, HandlePosition::Right)
}

fn compute_resized_sizing(
    initial: NodeSizing,
    handle: ResizeHandle,
    rect: CanvasRect,
) -> NodeSizing {
    NodeSizing {
        width: if handle.moves_horizontal() {
            AxisSize::fixed(rect.size.width)
        } else {
            initial.width
        },
        height: if handle.moves_vertical() {
            AxisSize::fixed(rect.size.height)
        } else {
            initial.height
        },
    }
}

fn ordered_connection_pair(
    anchor: ConnectionEndpoint,
    target: ConnectionEndpoint,
    reconnecting: Option<(EdgeId, EdgeEndpoint)>,
) -> (ConnectionEndpoint, ConnectionEndpoint) {
    match reconnecting {
        Some((_, EdgeEndpoint::Source)) => (target, anchor),
        _ => (anchor, target),
    }
}

fn edge_effectively_visible(view: &CanvasView, edge: &EdgeFacts<'_>) -> bool {
    if edge.hidden {
        return false;
    }
    let Some(src) = view.visible_endpoint_or_proxy(edge.source) else {
        return false;
    };
    let Some(dst) = view.visible_endpoint_or_proxy(edge.target) else {
        return false;
    };
    let proxied = src != edge.source || dst != edge.target;
    !(proxied && src == dst)
}

fn expand_drag_carry<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    policy: &GraphPolicy,
    config: InteractionConfig,
    moving_ids: &mut Vec<NodeId>,
) {
    let mut seen: FxHashSet<NodeId> = moving_ids.iter().copied().collect();
    let mut queue: VecDeque<NodeId> = moving_ids.iter().copied().collect();
    while let Some(seed) = queue.pop_front() {
        if config.carry_container_members && source.node(seed).is_some_and(|n| n.is_container) {
            for child in view.nodes_contained_in(source, seed) {
                if seen.insert(child)
                    && source
                        .node(child)
                        .is_some_and(|n| policy.node_draggable(&n))
                {
                    moving_ids.push(child);
                    queue.push_back(child);
                }
            }
        }
        if config.carry_branch_subtree {
            for &child in view.branch_children(Some(seed)) {
                if seen.insert(child)
                    && source
                        .node(child)
                        .is_some_and(|n| policy.node_draggable(&n))
                {
                    moving_ids.push(child);
                    queue.push_back(child);
                }
            }
        }
    }
}

fn detached_containers<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    primary_nodes: &[NodeId],
    origins: &[(NodeId, CanvasPoint)],
    moved_nodes: &FxHashSet<NodeId>,
    delta: CanvasPoint,
) -> BTreeMap<NodeId, Option<NodeId>> {
    let primary: FxHashSet<_> = primary_nodes.iter().copied().collect();
    origins
        .iter()
        .filter(|(id, _)| primary.contains(id))
        .filter_map(|&(id, pos)| {
            let node = source.node(id)?;
            let container = node.container?;
            if node.extent == NodeExtent::Container || moved_nodes.contains(&container) {
                return None;
            }
            let frame = view.node_rect(source, container)?;
            let final_rect = drag_node_rect(source, view, &node, pos + delta)?;
            let center = final_rect.center()?;
            (frame.is_positive_finite() && !frame.contains_point(center)).then_some((id, None))
        })
        .collect()
}

fn drag_node_rect<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    node: &NodeFacts<'_>,
    pos: CanvasPoint,
) -> Option<CanvasRect> {
    let size = view.node_rect(source, node.id)?.size;
    let origin = normalized_origin(node.origin);
    let top_left = pos - CanvasPoint::new(size.width * origin.0, size.height * origin.1);
    let rect = CanvasRect::new(top_left, size);
    rect.is_positive_finite().then_some(rect)
}

fn expand_container_changes<'a, S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    origins: impl IntoIterator<Item = &'a (NodeId, CanvasPoint)>,
    moved_set: &FxHashSet<NodeId>,
    delta: CanvasPoint,
    container_overrides: &BTreeMap<NodeId, Option<NodeId>>,
) -> Vec<GraphChange> {
    let mut container_union: BTreeMap<NodeId, CanvasRect> = BTreeMap::new();
    for &(id, pos) in origins {
        let Some(facts) = source.node(id) else {
            continue;
        };
        if !facts.expand_container {
            continue;
        }
        let Some(cid) = container_overrides
            .get(&id)
            .copied()
            .unwrap_or(facts.container)
        else {
            continue;
        };
        if moved_set.contains(&cid) {
            continue;
        }
        let Some(child_rect) = drag_node_rect(source, view, &facts, pos + delta) else {
            continue;
        };
        let Some(padded) = child_rect.expand(16.0) else {
            continue;
        };
        container_union
            .entry(cid)
            .and_modify(|acc| {
                *acc = acc.union(padded).unwrap_or(*acc);
            })
            .or_insert(padded);
    }

    let mut changes = Vec::new();
    for (cid, needed) in container_union {
        let Some(cfacts) = source.node(cid) else {
            continue;
        };
        let Some(cur) = view.node_rect(source, cid) else {
            continue;
        };
        let Some(next) = cur.union(needed) else {
            continue;
        };
        if next != cur {
            let origin = normalized_origin(cfacts.origin);
            let next_pos = CanvasPoint::new(
                next.origin.x + next.size.width * origin.0,
                next.origin.y + next.size.height * origin.1,
            );
            if next_pos != cfacts.pos {
                changes.push(GraphChange::MoveNodes(vec![(cid, next_pos)]));
            }
            changes.push(GraphChange::ResizeNode {
                node: cid,
                sizing: NodeSizing::fixed_size(next.size),
            });
        }
    }
    changes
}

fn branch_drop_changes<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    primary_nodes: &mut Vec<NodeId>,
    parent: Option<NodeId>,
    [before, after]: [Option<NodeId>; 2],
    side: Option<BranchSide>,
) -> Vec<GraphChange> {
    let selected: FxHashSet<_> = primary_nodes.iter().copied().collect();
    let mut dragged: Vec<_> = primary_nodes
        .iter()
        .copied()
        .filter(|&id| {
            Some(id) != parent
                && (selected.len() < 2
                    || !view.ancestors(id).iter().any(|id| selected.contains(id)))
        })
        .filter_map(|id| source.node(id))
        .collect();
    dragged.sort_by_key(|node| (node.branch_parent, node.sibling_order, node.id));
    primary_nodes.clear();
    primary_nodes.extend(dragged.iter().map(|node| node.id));
    if dragged.is_empty() {
        return Vec::new();
    }

    let dragged_ids: FxHashSet<_> = primary_nodes.iter().copied().collect();
    let existing: Vec<_> = view
        .branch_children(parent)
        .iter()
        .copied()
        .filter(|&id| {
            source
                .node(id)
                .is_some_and(|node| node.branch_parent == parent)
        })
        .collect();
    let mut ordered_nodes: Vec<_> = existing
        .iter()
        .copied()
        .filter(|id| !dragged_ids.contains(id))
        .collect();
    let index = after
        .and_then(|id| ordered_nodes.iter().position(|&sibling| sibling == id))
        .or_else(|| {
            before.and_then(|id| {
                ordered_nodes
                    .iter()
                    .position(|&sibling| sibling == id)
                    .map(|index| index + 1)
            })
        })
        .unwrap_or(ordered_nodes.len());
    let same_order = ordered_nodes[..index]
        .iter()
        .chain(primary_nodes.iter())
        .chain(&ordered_nodes[index..])
        .eq(&existing);
    let mut orders = if same_order {
        None
    } else {
        let order_at = |index| {
            ordered_nodes
                .get(index)
                .and_then(|&id| source.node(id))
                .map(|node| node.sibling_order)
        };
        let before = index.checked_sub(1).and_then(order_at);
        sibling_orders(before, order_at(index), dragged.len())
    };
    let normalize = !same_order && orders.is_none();
    let mut changes = Vec::new();
    for node in dragged {
        let sibling_order = orders
            .as_mut()
            .and_then(Iterator::next)
            .unwrap_or(node.sibling_order);
        if node.branch_parent != parent
            || node.sibling_order != sibling_order
            || side.is_some_and(|side| node.branch_side != side)
        {
            changes.push(GraphChange::ReparentBranch {
                node: node.id,
                parent,
                sibling_order,
                side,
            });
        }
    }
    if normalize {
        ordered_nodes.splice(index..index, primary_nodes.iter().copied());
        changes.push(GraphChange::ReorderSiblings {
            parent,
            ordered_nodes,
        });
    }
    changes
}

fn sibling_orders(
    before: Option<i64>,
    after: Option<i64>,
    count: usize,
) -> Option<impl Iterator<Item = i64>> {
    let count = count as i128;
    let (first, step) = match (before.map(i128::from), after.map(i128::from)) {
        (Some(lower), Some(upper)) => {
            let step = (upper - lower) / (count + 1);
            if step < 1 {
                return None;
            }
            ((lower + upper - (count - 1) * step) / 2, step)
        }
        (Some(lower), None) => {
            let step = ((i128::from(i64::MAX) - lower) / count).min(10);
            (lower + step, step)
        }
        (None, Some(upper)) => {
            let step = ((upper - i128::from(i64::MIN)) / count).min(10);
            (upper - count * step, step)
        }
        (None, None) => (0, 10),
    };
    if step < 1 {
        return None;
    }
    i64::try_from(first).ok()?;
    i64::try_from(first + (count - 1) * step).ok()?;
    Some((0..count).map(move |index| (first + index * step) as i64))
}

fn shifted_bent_edge_changes<S: GraphSource + ?Sized>(
    source: &S,
    moved_nodes: &FxHashSet<NodeId>,
    delta: CanvasPoint,
) -> Vec<GraphChange> {
    if moved_nodes.is_empty() || (delta.x == 0.0 && delta.y == 0.0) {
        return Vec::new();
    }
    let mut candidate_edges = BTreeSet::new();
    for &nid in moved_nodes {
        source.for_each_node_edge(nid, &mut |eid| {
            candidate_edges.insert(eid);
        });
    }
    let mut changes = Vec::new();
    for eid in candidate_edges {
        let Some(edge) = source.edge(eid) else {
            continue;
        };
        if !moved_nodes.contains(&edge.source) || !moved_nodes.contains(&edge.target) {
            continue;
        }
        let next_center = edge.route.center().and_then(|c| {
            let s = c.offset(delta);
            s.is_finite().then_some(s)
        });
        let has_waypoints = !edge.waypoints.is_empty();
        if next_center.is_some() || has_waypoints {
            let next_route = if let Some(c) = next_center {
                edge.route.with_center(Some(c))
            } else {
                edge.route
            };
            let next_waypoints = has_waypoints.then(|| {
                edge.waypoints
                    .iter()
                    .map(|p| p.offset(delta))
                    .filter(|p| p.is_finite())
                    .collect()
            });
            changes.push(GraphChange::SetEdgeRoute {
                edge: eid,
                route: next_route,
                waypoints: next_waypoints,
            });
        }
    }
    changes
}

fn build_cycle_reach_cache<S: GraphSource + ?Sized>(
    source: &S,
    from_node: NodeId,
    policy: &GraphPolicy,
    ignoring_edge: Option<EdgeId>,
) -> Option<CycleReachCache> {
    if policy.allow_cycles {
        return None;
    }
    let topology_rev = source.revisions()?.topology;
    let mut descendants = FxHashSet::default();
    descendants.insert(from_node);
    let mut stack = vec![from_node];
    while let Some(cur) = stack.pop() {
        let mut next = Vec::new();
        source.for_each_node_edge(cur, &mut |eid| {
            if Some(eid) == ignoring_edge {
                return;
            }
            let Some(edge) = source.edge(eid) else {
                return;
            };
            if edge.kind == EdgeKind::Reference && !policy.enforce_cycles_on_reference {
                return;
            }
            if edge.source == cur {
                next.push(edge.target);
            }
        });
        for node in next {
            if descendants.insert(node) {
                stack.push(node);
            }
        }
    }

    let mut ancestors = FxHashSet::default();
    ancestors.insert(from_node);
    stack.push(from_node);
    while let Some(cur) = stack.pop() {
        let mut prev = Vec::new();
        source.for_each_node_edge(cur, &mut |eid| {
            if Some(eid) == ignoring_edge {
                return;
            }
            let Some(edge) = source.edge(eid) else {
                return;
            };
            if edge.kind == EdgeKind::Reference && !policy.enforce_cycles_on_reference {
                return;
            }
            if edge.target == cur {
                prev.push(edge.source);
            }
        });
        for node in prev {
            if ancestors.insert(node) {
                stack.push(node);
            }
        }
    }

    Some(CycleReachCache {
        topology_rev,
        ancestors,
        descendants,
    })
}

#[allow(clippy::too_many_arguments)]
fn evaluate_connection_for_gesture<S: GraphSource + ?Sized>(
    source: &S,
    policy: &GraphPolicy,
    anchor: ConnectionEndpoint,
    target: ConnectionEndpoint,
    kind: EdgeKind,
    reconnecting: Option<(EdgeId, EdgeEndpoint)>,
    cycle_cache: Option<&CycleReachCache>,
    validator: Option<ConnectionValidator<'_>>,
) -> ConnectionDecision {
    let ignoring = reconnecting.map(|(eid, _)| eid);
    let (a, b) = ordered_connection_pair(anchor, target, reconnecting);
    evaluate_connection_with_cycle_check(
        source,
        policy,
        a,
        b,
        kind,
        ignoring,
        validator,
        |from_node, to_node, replaced| {
            if replaced.is_empty()
                && let Some(cache) = cycle_cache
                && source.revisions().map(|r| r.topology) == Some(cache.topology_rev)
            {
                if from_node == anchor.node {
                    return cache.ancestors.contains(&to_node);
                }
                if to_node == anchor.node {
                    return cache.descendants.contains(&from_node);
                }
            }
            creates_cycle(source, from_node, to_node, ignoring, replaced)
        },
    )
}

#[allow(clippy::too_many_arguments)]
fn finish_connection<S: GraphSource + ?Sized>(
    source: &S,
    policy: &GraphPolicy,
    validator: Option<ConnectionValidator<'_>>,
    from: ConnectionEndpoint,
    target: ConnectionEndpoint,
    kind: EdgeKind,
    reconnecting: Option<(EdgeId, EdgeEndpoint)>,
    base_topology_rev: Option<u64>,
    cursor: CursorHint,
) -> InteractionOutput {
    match evaluate_connection_for_gesture(
        source,
        policy,
        from,
        target,
        kind,
        reconnecting,
        None,
        validator,
    ) {
        ConnectionDecision::Allowed {
            source: src,
            target: dst,
            ..
        } => {
            let change = match reconnecting {
                Some((edge, endpoint)) => GraphChange::Reconnect {
                    edge,
                    endpoint,
                    node: target.node,
                    anchor: target.anchor,
                },
                None => GraphChange::Connect {
                    source: src.node,
                    source_anchor: src.anchor,
                    target: dst.node,
                    target_anchor: dst.anchor,
                    kind,
                },
            };
            InteractionOutput {
                batch: ChangeBatch::new(vec![change], base_topology_rev),
                cursor,
                needs_redraw: true,
                ..InteractionOutput::default()
            }
        }
        ConnectionDecision::Rejected(_) => InteractionOutput {
            cursor,
            needs_redraw: true,
            ..InteractionOutput::default()
        },
    }
}

#[allow(clippy::too_many_arguments)]
fn resolve_connection_target<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    pointer: ViewPoint,
    from: ConnectionEndpoint,
    kind: EdgeKind,
    previous_valid_target: Option<ConnectionEndpoint>,
    reconnecting: Option<(EdgeId, EdgeEndpoint)>,
    cycle_cache: Option<&CycleReachCache>,
    policy: &GraphPolicy,
    validator: Option<ConnectionValidator<'_>>,
    config: InteractionConfig,
) -> Option<(ConnectionEndpoint, ConnectionDecision)> {
    let acquire = config.connection_acquire_radius_px.max(0.0);
    let release = config.connection_release_radius_px.max(acquire);

    // 1. Sticky hysteresis for previous valid target.
    if let Some(prev) = previous_valid_target {
        let still_within = if let Some(pid) = prev.anchor.port_id() {
            view.port_anchor(source, pid)
                .and_then(|anchor| view.viewport.screen_point_for_canvas(anchor.point))
                .is_some_and(|screen| screen.distance_to(pointer) <= release)
                || pointer
                    .to_canvas_point(view.viewport)
                    .is_some_and(|pt| view.measured_port_hit_contains(pid, pt))
        } else {
            pointer
                .to_canvas_point(view.viewport)
                .zip(view.node_rect(source, prev.node))
                .is_some_and(|(pt, rect)| {
                    rect.expand(release / view.viewport.zoom)
                        .unwrap_or(rect)
                        .contains_point(pt)
                })
        };
        if still_within {
            let decision = evaluate_connection_for_gesture(
                source,
                policy,
                from,
                prev,
                kind,
                reconnecting,
                cycle_cache,
                validator,
            );
            if decision.is_allowed() {
                return Some((prev, decision));
            }
        }
    }

    // 2. Try typed ports near pointer first.
    let from_port = from.anchor.port_id();
    let candidates = view.ports_near(source, pointer, acquire, |p| Some(p.id) != from_port);
    let mut first_rejected = None;
    for (pid, _) in candidates {
        let Some(port) = source.port(pid) else {
            continue;
        };
        let ep = ConnectionEndpoint::port(port.node, pid);
        let decision = evaluate_connection_for_gesture(
            source,
            policy,
            from,
            ep,
            kind,
            reconnecting,
            cycle_cache,
            validator,
        );
        if decision.is_allowed() {
            return Some((ep, decision));
        }
        if first_rejected.is_none() {
            first_rejected = Some((ep, decision));
        }
    }

    // 3. If connecting node-anchored (no source port), also allow snapping directly onto any
    //    visible target node card under pointer!
    if from_port.is_none()
        && let Some(hit_node) = view.pick_node(source, pointer)
        && hit_node != from.node
    {
        let ep = ConnectionEndpoint::new(
            hit_node,
            EdgeAnchor::Floating(FloatingStrategy::NearestSide),
        );
        let decision = evaluate_connection_for_gesture(
            source,
            policy,
            from,
            ep,
            kind,
            reconnecting,
            cycle_cache,
            validator,
        );
        if decision.is_allowed() {
            return Some((ep, decision));
        }
        if first_rejected.is_none() {
            first_rejected = Some((ep, decision));
        }
    }

    first_rejected
}

fn apply_marquee_selection<S: GraphSource + ?Sized>(
    source: &S,
    view: &mut CanvasView,
    policy: &GraphPolicy,
    start: CanvasPoint,
    current: CanvasPoint,
    mode: SelectionMode,
    baseline: &Selection,
) {
    let Some(rect) = CanvasRect::from_points(start, current) else {
        return;
    };
    let hit_nodes: BTreeSet<NodeId> = view
        .nodes_in_rect(source, rect)
        .into_iter()
        .filter(|&id| source.node(id).is_some_and(|n| policy.node_selectable(&n)))
        .collect();
    let hit_edges: BTreeSet<EdgeId> = view
        .edges_in_rect(source, rect)
        .into_iter()
        .filter(|&id| source.edge(id).is_some_and(|e| policy.edge_selectable(&e)))
        .collect();
    apply_hit_selection(view, hit_nodes, hit_edges, mode, baseline);
}

fn apply_lasso_selection<S: GraphSource + ?Sized>(
    source: &S,
    view: &mut CanvasView,
    policy: &GraphPolicy,
    polygon: &[CanvasPoint],
    mode: SelectionMode,
    baseline: &Selection,
) {
    if polygon.len() < 3 {
        return;
    }
    let Some(bounds) = polygon_bounds(polygon) else {
        return;
    };
    let hit_nodes: BTreeSet<NodeId> = view
        .nodes_in_rect(source, bounds)
        .into_iter()
        .filter(|&id| {
            source.node(id).is_some_and(|n| policy.node_selectable(&n))
                && view
                    .node_rect(source, id)
                    .and_then(CanvasRect::center)
                    .is_some_and(|c| point_in_polygon(c, polygon))
        })
        .collect();
    let hit_edges: BTreeSet<EdgeId> = view
        .edges_in_rect(source, bounds)
        .into_iter()
        .filter(|&id| {
            source.edge(id).is_some_and(|e| policy.edge_selectable(&e))
                && view
                    .edge_route(id)
                    .is_some_and(|r| point_in_polygon(r.path.label.point, polygon))
        })
        .collect();
    apply_hit_selection(view, hit_nodes, hit_edges, mode, baseline);
}

fn apply_hit_selection(
    view: &mut CanvasView,
    hit_nodes: BTreeSet<NodeId>,
    hit_edges: BTreeSet<EdgeId>,
    mode: SelectionMode,
    baseline: &Selection,
) {
    match mode {
        SelectionMode::Replace => {
            view.selection.nodes = hit_nodes;
            view.selection.edges = hit_edges;
        }
        SelectionMode::Add => {
            view.selection = baseline.clone();
            view.selection.nodes.extend(hit_nodes);
            view.selection.edges.extend(hit_edges);
        }
        SelectionMode::Toggle => {
            view.selection = baseline.clone();
            for id in hit_nodes {
                if !view.selection.nodes.remove(&id) {
                    view.selection.nodes.insert(id);
                }
            }
            for id in hit_edges {
                if !view.selection.edges.remove(&id) {
                    view.selection.edges.insert(id);
                }
            }
        }
    }
}

fn polygon_bounds(points: &[CanvasPoint]) -> Option<CanvasRect> {
    let first = *points.first()?;
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (first.x, first.y, first.x, first.y);
    for &p in points {
        if !p.is_finite() {
            return None;
        }
        min_x = min_x.min(p.x);
        min_y = min_y.min(p.y);
        max_x = max_x.max(p.x);
        max_y = max_y.max(p.y);
    }
    CanvasRect::from_points(
        CanvasPoint::new(min_x, min_y),
        CanvasPoint::new(max_x, max_y),
    )
}

fn point_in_polygon(point: CanvasPoint, polygon: &[CanvasPoint]) -> bool {
    if polygon.len() < 3 || !point.is_finite() {
        return false;
    }
    let mut inside = false;
    let mut j = polygon.len() - 1;
    for i in 0..polygon.len() {
        let pi = polygon[i];
        let pj = polygon[j];
        let crosses_y = (pi.y > point.y) != (pj.y > point.y);
        if crosses_y {
            let denom = pj.y - pi.y;
            if denom.abs() > f32::EPSILON {
                let x_intersect = (pj.x - pi.x) * (point.y - pi.y) / denom + pi.x;
                if point.x < x_intersect {
                    inside = !inside;
                }
            }
        }
        j = i;
    }
    inside
}
