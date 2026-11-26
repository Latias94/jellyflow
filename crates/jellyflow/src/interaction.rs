use std::cmp::Ordering;
use std::collections::BTreeSet;

use crate::geometry::{CanvasPoint, CanvasRect, CanvasSize, ViewDelta, ViewPoint, ViewSize};
use crate::ids::{EdgeId, NodeId, PortId};
use crate::model::{EdgeEndpoint, HandlePosition, PortCapacity, PortDirection, normalized_origin};
use crate::policy::{
    ConnectionDecision, ConnectionMode, ConnectionRejection, ConnectionValidator, GraphPolicy,
    evaluate_connection,
};
use crate::routing::{EdgeEndpointPosition, EdgePath, EdgePosition, bezier_edge_path};
use crate::store::{GraphChange, GraphSource};
use crate::view::{CanvasView, Selection, SelectionMode};
use crate::viewport::{ViewportConstraints, pan_viewport, zoom_viewport};

/// Configuration for the headless [`CanvasController`].
#[derive(Debug, Clone, Copy, PartialEq)]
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
        }
    }
}

/// Interactive resize handle corner or edge on a selected resizable node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ResizeHandle {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    Right,
    Bottom,
}

/// Live preview geometry for an actively resized node.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NodeResizePreview {
    pub node: NodeId,
    pub rect: CanvasRect,
    pub pos: CanvasPoint,
    pub size: CanvasSize,
}

/// Action initiated when pressing on empty canvas background.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CanvasPressAction {
    /// Start box/marquee selection (or click to clear selection).
    SelectOrMarquee,
    /// Start panning the viewport.
    Pan,
}

/// Semantic keyboard action forwarded by the UI adapter when no text input owns focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CanvasKeyAction {
    Escape,
    DeleteSelection,
    SelectAll,
    Nudge { dx: i8, dy: i8, fast: bool },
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
/// (useful for Dify/Shader Graph "create node from wire" popups).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WireDrop {
    pub from_port: PortId,
    pub from_node: NodeId,
    pub from_direction: PortDirection,
    pub canvas_pos: CanvasPoint,
    pub view_pos: ViewPoint,
}

/// Live preview state of an active connection/reconnection wire.
#[derive(Debug, Clone, PartialEq)]
pub struct ConnectionPreview {
    pub from_port: PortId,
    pub from_node: NodeId,
    pub reconnecting_edge: Option<EdgeId>,
    pub target_port: Option<PortId>,
    pub valid: Option<bool>,
    pub rejection: Option<ConnectionRejection>,
    pub path: Option<EdgePath>,
}

/// Renderable overlay facts projected from the active interaction state.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct InteractionPresentation {
    pub dragging_nodes: BTreeSet<NodeId>,
    pub drag_delta: CanvasPoint,
    pub resizing_node: Option<NodeResizePreview>,
    pub alignment_guides: Vec<AlignmentGuide>,
    pub marquee_rect: Option<CanvasRect>,
    pub connection_preview: Option<ConnectionPreview>,
    pub hovered_edge: Option<EdgeId>,
    pub hovered_port: Option<PortId>,
}

/// Result returned synchronously by every [`CanvasController`] input method.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct InteractionOutput {
    /// Graph changes to apply synchronously (either to [`crate::GraphStore`] or external domain).
    pub changes: Vec<GraphChange>,
    /// Populated when a wire was dropped onto empty canvas space.
    pub dropped_wire: Option<WireDrop>,
    /// True if visual state (selection, drag preview, viewport, hover) changed.
    pub needs_redraw: bool,
    /// True while pointer is near viewport edge during active drag/marquee/wire-drag.
    pub needs_tick: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct AlignmentSnapLocks {
    x: Option<AxisSnapLock>,
    y: Option<AxisSnapLock>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct AxisSnapLock {
    moving: NodeId,
    candidate: NodeId,
    moving_feature: usize,
    candidate_feature: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum ConnectPhase {
    Pressed {
        start_view: ViewPoint,
        dragged: bool,
    },
    ClickArmed,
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
    },
    DraggingNodes {
        origins: Vec<(NodeId, CanvasPoint)>,
        start_canvas: CanvasPoint,
        current_view: ViewPoint,
        delta: CanvasPoint,
        guides: Vec<AlignmentGuide>,
        locks: AlignmentSnapLocks,
    },
    ResizingNode {
        node: NodeId,
        handle: ResizeHandle,
        start_canvas: CanvasPoint,
        current_view: ViewPoint,
        initial_rect: CanvasRect,
        initial_origin: (f32, f32),
        initial_pos: CanvasPoint,
        current_rect: CanvasRect,
        current_pos: CanvasPoint,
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
    Connecting {
        from_port: PortId,
        from_node: NodeId,
        from_direction: PortDirection,
        reverse_preview: bool,
        phase: ConnectPhase,
        current_view: ViewPoint,
        current_canvas: CanvasPoint,
        reconnecting: Option<(EdgeId, EdgeEndpoint)>,
        snapped_target: Option<(PortId, ConnectionDecision)>,
    },
}

/// Synchronous, renderer-neutral canvas interaction state machine.
///
/// Handles node dragging (with grid + hysteresis alignment snap), panning, anchored zooming,
/// marquee box selection, edge picking, wire drag/click-to-connect/reconnect, edge auto-panning,
/// and keyboard shortcuts.
#[derive(Debug, Clone)]
pub struct CanvasController {
    pub config: InteractionConfig,
    pub constraints: ViewportConstraints,
    mode: InteractionMode,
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
            mode: InteractionMode::Idle,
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

    /// True when the controller is actively capturing a held pointer gesture (drag/pan/marquee/
    /// pressed wire). False when idle or waiting in `ClickArmed` click-to-connect mode.
    #[must_use]
    pub fn is_pointer_captured(&self) -> bool {
        !matches!(
            self.mode,
            InteractionMode::Idle
                | InteractionMode::Connecting {
                    phase: ConnectPhase::ClickArmed,
                    ..
                }
        )
    }

    #[must_use]
    pub fn hovered_port(&self) -> Option<PortId> {
        self.hovered_port
    }

    #[must_use]
    pub fn hovered_edge(&self) -> Option<EdgeId> {
        self.hovered_edge
    }

    /// O(1) lookup of the currently snapped connection target and whether it is valid.
    #[must_use]
    pub fn connection_preview_target(&self) -> Option<(PortId, bool)> {
        match &self.mode {
            InteractionMode::Connecting {
                snapped_target: Some((pid, decision)),
                ..
            } => Some((*pid, decision.is_allowed())),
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
                ..
            } => Some(NodeResizePreview {
                node: *node,
                rect: *current_rect,
                pos: *current_pos,
                size: current_rect.size,
            }),
            _ => None,
        }
    }

    /// Starts an interactive node resize from one of its corner or edge handles.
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
            return InteractionOutput::default();
        };
        if !policy.node_resizable(&facts) {
            return InteractionOutput::default();
        }
        let Some(initial_rect) = view.node_rect(source, node) else {
            return InteractionOutput::default();
        };
        let Some(start_canvas) = pos.to_canvas_point(view.viewport) else {
            return InteractionOutput::default();
        };
        if policy.node_selectable(&facts) && !view.selection.nodes.contains(&node) {
            view.selection.select_node(node, SelectionMode::Replace);
        }
        view.bring_to_front(node);
        self.hovered_port = None;
        self.hovered_edge = None;
        self.mode = InteractionMode::ResizingNode {
            node,
            handle,
            start_canvas,
            current_view: pos,
            initial_rect,
            initial_origin: normalized_origin(facts.origin),
            initial_pos: facts.pos,
            current_rect: initial_rect,
            current_pos: facts.pos,
        };
        InteractionOutput {
            needs_redraw: true,
            ..InteractionOutput::default()
        }
    }

    /// Clears transient hover state when the pointer leaves the canvas.
    pub fn on_pointer_leave(&mut self) -> InteractionOutput {
        let changed = self.hovered_port.take().is_some() || self.hovered_edge.take().is_some();
        InteractionOutput {
            needs_redraw: changed,
            ..InteractionOutput::default()
        }
    }

    pub fn cancel(&mut self) -> InteractionOutput {
        if matches!(self.mode, InteractionMode::Idle) {
            return InteractionOutput::default();
        }
        self.mode = InteractionMode::Idle;
        InteractionOutput {
            needs_redraw: true,
            ..InteractionOutput::default()
        }
    }

    /// Selects and raises `node` without starting a drag gesture (ideal for clicks on a node body
    /// or inner widget where the user is interacting with controls, not dragging the card).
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
                needs_redraw,
                ..InteractionOutput::default()
            };
        };
        if policy.node_selectable(&facts) {
            let already_selected = view.selection.nodes.contains(&node);
            if selection_mode != SelectionMode::Replace
                || !already_selected
                || view.selection.nodes.len() > 1
                || !view.selection.edges.is_empty()
            {
                view.selection.select_node(node, selection_mode);
                needs_redraw = true;
            }
            if view.bring_to_front(node) {
                needs_redraw = true;
            }
        }
        InteractionOutput {
            needs_redraw,
            ..InteractionOutput::default()
        }
    }

    /// Handles pointer press on a node card's drag handle (selects, raises, and arms drag).
    pub fn on_node_pointer_down<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &mut CanvasView,
        node: NodeId,
        pos: ViewPoint,
        selection_mode: SelectionMode,
        policy: &GraphPolicy,
    ) -> InteractionOutput {
        let was_active = !self.is_idle();
        let Some(facts) = source.node(node) else {
            self.mode = InteractionMode::Idle;
            return InteractionOutput {
                needs_redraw: was_active,
                ..InteractionOutput::default()
            };
        };
        let Some(start_canvas) = pos.to_canvas_point(view.viewport) else {
            return InteractionOutput::default();
        };

        let mut needs_redraw = was_active;
        let mut deferred_toggle_deselect = false;
        if policy.node_selectable(&facts) {
            let already_selected = view.selection.nodes.contains(&node);
            match selection_mode {
                SelectionMode::Replace => {
                    if !already_selected {
                        view.selection.select_node(node, SelectionMode::Replace);
                        needs_redraw = true;
                    }
                }
                SelectionMode::Add => {
                    if !already_selected {
                        view.selection.select_node(node, SelectionMode::Add);
                        needs_redraw = true;
                    }
                }
                SelectionMode::Toggle => {
                    if already_selected {
                        // Defer deselecting until pointer-up without drag so Cmd/Ctrl+drag still
                        // drags the selected group cleanly.
                        deferred_toggle_deselect = true;
                    } else {
                        view.selection.select_node(node, SelectionMode::Toggle);
                        needs_redraw = true;
                    }
                }
            }
            if view.bring_to_front(node) {
                needs_redraw = true;
            }
        }

        if policy.node_draggable(&facts) {
            self.hovered_port = None;
            self.hovered_edge = None;
            self.mode = InteractionMode::PendingNodeDrag {
                node,
                start_view: pos,
                start_canvas,
                selection_mode,
                deferred_toggle_deselect,
            };
        } else {
            self.mode = InteractionMode::Idle;
        }

        InteractionOutput {
            needs_redraw,
            ..InteractionOutput::default()
        }
    }

    /// Directly begins reconnecting one endpoint of `edge_id` (useful for floating endpoint handles
    /// on selected edges, including `EdgeEndpoint::Source` and `PortCapacity::Multi` ports).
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
            return InteractionOutput::default();
        };
        if !policy.edge_reconnectable(&edge, endpoint) {
            return InteractionOutput::default();
        }
        let anchor_id = match endpoint {
            EdgeEndpoint::Target => edge.from,
            EdgeEndpoint::Source => edge.to,
        };
        let Some(anchor_port) = source.port(anchor_id) else {
            return InteractionOutput::default();
        };
        let Some(start_canvas) = pos.to_canvas_point(view.viewport) else {
            return InteractionOutput::default();
        };
        self.hovered_port = None;
        self.hovered_edge = None;
        let reverse_preview = endpoint == EdgeEndpoint::Source;
        self.mode = InteractionMode::Connecting {
            from_port: anchor_port.id,
            from_node: anchor_port.node,
            from_direction: anchor_port.direction,
            reverse_preview,
            phase: ConnectPhase::Pressed {
                start_view: pos,
                dragged: true,
            },
            current_view: pos,
            current_canvas: start_canvas,
            reconnecting: Some((edge_id, endpoint)),
            snapped_target: None,
        };
        InteractionOutput {
            needs_redraw: true,
            ..InteractionOutput::default()
        }
    }

    /// Handles pointer press on a port handle (starting a new wire, completing click-to-connect,
    /// or detaching/reconnecting an existing edge on a single-capacity port).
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
            return InteractionOutput::default();
        };
        let Some(start_canvas) = pos.to_canvas_point(view.viewport) else {
            return InteractionOutput::default();
        };

        // If already armed in click-to-connect mode, clicking a second port commits (or cancels if same).
        if let InteractionMode::Connecting {
            from_port,
            phase: ConnectPhase::ClickArmed,
            reconnecting,
            ..
        } = self.mode
        {
            self.mode = InteractionMode::Idle;
            if from_port == port_id {
                return InteractionOutput {
                    needs_redraw: true,
                    ..InteractionOutput::default()
                };
            }
            return finish_connection(source, policy, validator, from_port, port_id, reconnecting);
        }

        // If pressing an occupied single-capacity port with a reconnectable edge,
        // pull the existing wire off (works for single-capacity In or Out ports and Loose mode).
        let mut reconnecting = None;
        let mut anchor_port = port.clone();
        if port.capacity == PortCapacity::Single {
            let mut incident = Vec::new();
            source.for_each_port_edge(port_id, &mut |eid| incident.push(eid));
            if incident.len() == 1
                && let Some(edge) = source.edge(incident[0])
            {
                let endpoint = if edge.to == port_id {
                    Some((EdgeEndpoint::Target, edge.from))
                } else if edge.from == port_id {
                    Some((EdgeEndpoint::Source, edge.to))
                } else {
                    None
                };
                if let Some((ep, other_id)) = endpoint
                    && policy.edge_reconnectable(&edge, ep)
                    && let Some(other) = source.port(other_id)
                {
                    reconnecting = Some((edge.id, ep));
                    anchor_port = other;
                }
            }
        }

        let reverse_preview = match reconnecting {
            Some((_, EdgeEndpoint::Source)) => true,
            Some((_, EdgeEndpoint::Target)) => false,
            None => {
                policy.connection_mode == ConnectionMode::Strict
                    && anchor_port.direction == PortDirection::In
            }
        };

        self.hovered_port = None;
        self.hovered_edge = None;
        self.mode = InteractionMode::Connecting {
            from_port: anchor_port.id,
            from_node: anchor_port.node,
            from_direction: anchor_port.direction,
            reverse_preview,
            phase: ConnectPhase::Pressed {
                start_view: pos,
                dragged: false,
            },
            current_view: pos,
            current_canvas: start_canvas,
            reconnecting,
            snapped_target: None,
        };

        InteractionOutput {
            needs_redraw: true,
            ..InteractionOutput::default()
        }
    }

    /// Handles pointer press on empty canvas background (checking edge pick before pan/marquee).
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
                needs_redraw: true,
                ..InteractionOutput::default()
            };
        }

        if action == CanvasPressAction::Pan {
            self.hovered_port = None;
            self.hovered_edge = None;
            self.mode = InteractionMode::Panning { last_view: pos };
            return InteractionOutput::default();
        }

        // Check if clicking an edge first.
        if let Some(edge_id) = view.pick_edge(source, pos, self.config.edge_pick_radius_px)
            && let Some(edge) = source.edge(edge_id)
            && policy.edge_selectable(&edge)
        {
            view.selection.select_edge(edge_id, selection_mode);
            self.mode = InteractionMode::Idle;
            return InteractionOutput {
                needs_redraw: true,
                ..InteractionOutput::default()
            };
        }

        let Some(start_canvas) = pos.to_canvas_point(view.viewport) else {
            return InteractionOutput::default();
        };
        let baseline = view.selection.clone();
        self.hovered_port = None;
        self.hovered_edge = None;
        self.mode = InteractionMode::PendingMarquee {
            start_view: pos,
            start_canvas,
            selection_mode,
            baseline,
        };
        InteractionOutput::default()
    }

    /// Handles pointer movement across idle hover, node drag, pan, marquee, and wire drag.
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
        if !pos.is_finite() {
            return InteractionOutput::default();
        }
        let Some(canvas_pos) = pos.to_canvas_point(view.viewport) else {
            return InteractionOutput::default();
        };

        match &mut self.mode {
            InteractionMode::Idle => {
                let next_port = view.pick_port(
                    source,
                    pos,
                    self.config.connection_acquire_radius_px * 0.7,
                    |_| true,
                );
                let next_edge = if next_port.is_none() && view.pick_node(source, pos).is_none() {
                    view.pick_edge(source, pos, self.config.edge_pick_radius_px)
                } else {
                    None
                };
                let changed = self.hovered_port != next_port || self.hovered_edge != next_edge;
                self.hovered_port = next_port;
                self.hovered_edge = next_edge;
                InteractionOutput {
                    needs_redraw: changed,
                    ..InteractionOutput::default()
                }
            }

            InteractionMode::PendingNodeDrag {
                node,
                start_view,
                start_canvas,
                ..
            } => {
                if start_view.distance_to(pos) < self.config.node_drag_threshold_px {
                    return InteractionOutput::default();
                }
                let node_id = *node;
                let start_canvas = *start_canvas;
                // Put grabbed `node_id` first so multi-node grid snap anchors to the grabbed node.
                let mut moving_ids = Vec::new();
                if view.selection.nodes.contains(&node_id) {
                    moving_ids.push(node_id);
                    for &id in &view.selection.nodes {
                        if id != node_id {
                            moving_ids.push(id);
                        }
                    }
                } else {
                    moving_ids.push(node_id);
                }
                moving_ids.retain(|&id| source.node(id).is_some_and(|n| policy.node_draggable(&n)));
                let origins: Vec<(NodeId, CanvasPoint)> = moving_ids
                    .into_iter()
                    .filter_map(|id| source.node(id).map(|n| (id, n.pos)))
                    .collect();
                if origins.is_empty() {
                    self.mode = InteractionMode::Idle;
                    return InteractionOutput::default();
                }
                let raw_delta =
                    CanvasPoint::new(canvas_pos.x - start_canvas.x, canvas_pos.y - start_canvas.y);
                let (delta, guides, locks) = snap_drag_delta_with_config(
                    self.config,
                    source,
                    view,
                    viewport_size,
                    &origins,
                    raw_delta,
                    AlignmentSnapLocks::default(),
                );
                self.mode = InteractionMode::DraggingNodes {
                    origins,
                    start_canvas,
                    current_view: pos,
                    delta,
                    guides,
                    locks,
                };
                InteractionOutput {
                    needs_redraw: true,
                    needs_tick: !auto_pan_velocity(pos, viewport_size, self.config).is_zero(),
                    ..InteractionOutput::default()
                }
            }

            InteractionMode::DraggingNodes {
                origins,
                start_canvas,
                current_view,
                delta,
                guides,
                locks,
            } => {
                *current_view = pos;
                let raw_delta =
                    CanvasPoint::new(canvas_pos.x - start_canvas.x, canvas_pos.y - start_canvas.y);
                let prev_locks = *locks;
                let (snapped, next_guides, next_locks) = snap_drag_delta_with_config(
                    self.config,
                    source,
                    view,
                    viewport_size,
                    origins,
                    raw_delta,
                    prev_locks,
                );
                *delta = snapped;
                *guides = next_guides;
                *locks = next_locks;
                InteractionOutput {
                    needs_redraw: true,
                    needs_tick: !auto_pan_velocity(pos, viewport_size, self.config).is_zero(),
                    ..InteractionOutput::default()
                }
            }

            InteractionMode::ResizingNode {
                handle,
                start_canvas,
                current_view,
                initial_rect,
                initial_origin,
                current_rect,
                current_pos,
                ..
            } => {
                *current_view = pos;
                let dx = canvas_pos.x - start_canvas.x;
                let dy = canvas_pos.y - start_canvas.y;
                let (next_rect, next_pos) = compute_resized_rect(
                    *initial_rect,
                    *initial_origin,
                    *handle,
                    dx,
                    dy,
                    self.config.min_node_size,
                    self.config.grid_snap,
                );
                *current_rect = next_rect;
                *current_pos = next_pos;
                InteractionOutput {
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
                        needs_redraw: true,
                        ..InteractionOutput::default()
                    };
                }
                InteractionOutput::default()
            }

            InteractionMode::PendingMarquee {
                start_view,
                start_canvas,
                selection_mode,
                baseline,
            } => {
                if start_view.distance_to(pos) < self.config.canvas_drag_threshold_px {
                    return InteractionOutput::default();
                }
                let start_canvas = *start_canvas;
                let selection_mode = *selection_mode;
                let baseline = baseline.clone();
                apply_marquee_selection(
                    source,
                    view,
                    policy,
                    start_canvas,
                    canvas_pos,
                    selection_mode,
                    &baseline,
                );
                self.mode = InteractionMode::Marquee {
                    current_view: pos,
                    start_canvas,
                    current_canvas: canvas_pos,
                    selection_mode,
                    baseline,
                };
                InteractionOutput {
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
                ..
            } => {
                *current_view = pos;
                *current_canvas = canvas_pos;
                apply_marquee_selection(
                    source,
                    view,
                    policy,
                    *start_canvas,
                    canvas_pos,
                    *selection_mode,
                    baseline,
                );
                InteractionOutput {
                    needs_redraw: true,
                    needs_tick: !auto_pan_velocity(pos, viewport_size, self.config).is_zero(),
                    ..InteractionOutput::default()
                }
            }

            InteractionMode::Connecting {
                from_port,
                phase,
                current_view,
                current_canvas,
                reconnecting,
                snapped_target,
                ..
            } => {
                *current_view = pos;
                *current_canvas = canvas_pos;
                if let ConnectPhase::Pressed {
                    start_view,
                    dragged,
                } = phase
                    && !*dragged
                    && start_view.distance_to(pos) >= self.config.connection_drag_threshold_px
                {
                    *dragged = true;
                }
                let from_id = *from_port;
                let ignoring_edge = reconnecting.map(|(eid, _)| eid);
                let prev_valid_target = snapped_target
                    .as_ref()
                    .and_then(|(pid, decision)| decision.is_allowed().then_some(*pid));
                *snapped_target = resolve_connection_target(
                    source,
                    view,
                    pos,
                    from_id,
                    prev_valid_target,
                    ignoring_edge,
                    policy,
                    validator,
                    self.config,
                );
                let allow_auto_pan = matches!(phase, ConnectPhase::Pressed { .. });
                InteractionOutput {
                    needs_redraw: true,
                    needs_tick: allow_auto_pan
                        && !auto_pan_velocity(pos, viewport_size, self.config).is_zero(),
                    ..InteractionOutput::default()
                }
            }
        }
    }

    /// Handles pointer release, committing node drags, marquee, or connections.
    pub fn on_pointer_up<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &mut CanvasView,
        pos: ViewPoint,
        policy: &GraphPolicy,
        validator: Option<ConnectionValidator<'_>>,
    ) -> InteractionOutput {
        // ClickArmed does not have a button held; ignore stray mouse-ups until the next press.
        if matches!(
            self.mode,
            InteractionMode::Connecting {
                phase: ConnectPhase::ClickArmed,
                ..
            }
        ) {
            return InteractionOutput::default();
        }

        let mode = std::mem::replace(&mut self.mode, InteractionMode::Idle);
        match mode {
            InteractionMode::Idle | InteractionMode::Panning { .. } => InteractionOutput::default(),

            InteractionMode::PendingNodeDrag {
                node,
                selection_mode,
                deferred_toggle_deselect,
                ..
            } => {
                if deferred_toggle_deselect
                    && source
                        .node(node)
                        .is_some_and(|n| policy.node_selectable(&n))
                {
                    view.selection.select_node(node, SelectionMode::Toggle);
                    return InteractionOutput {
                        needs_redraw: true,
                        ..InteractionOutput::default()
                    };
                }
                if selection_mode == SelectionMode::Replace
                    && (view.selection.nodes.len() > 1 || !view.selection.edges.is_empty())
                    && source
                        .node(node)
                        .is_some_and(|n| policy.node_selectable(&n))
                {
                    view.selection.select_node(node, SelectionMode::Replace);
                    return InteractionOutput {
                        needs_redraw: true,
                        ..InteractionOutput::default()
                    };
                }
                InteractionOutput::default()
            }

            InteractionMode::DraggingNodes { origins, delta, .. } => {
                if delta.x == 0.0 && delta.y == 0.0 {
                    return InteractionOutput {
                        needs_redraw: true,
                        ..InteractionOutput::default()
                    };
                }
                let moves = origins
                    .into_iter()
                    .map(|(id, orig)| (id, orig.offset(delta)))
                    .collect();
                InteractionOutput {
                    changes: vec![GraphChange::MoveNodes(moves)],
                    needs_redraw: true,
                    ..InteractionOutput::default()
                }
            }

            InteractionMode::ResizingNode {
                node,
                initial_rect,
                initial_pos,
                current_rect,
                current_pos,
                ..
            } => {
                let mut changes = Vec::new();
                if current_pos != initial_pos {
                    changes.push(GraphChange::MoveNodes(vec![(node, current_pos)]));
                }
                if current_rect.size != initial_rect.size {
                    changes.push(GraphChange::ResizeNode {
                        node,
                        size: Some(current_rect.size),
                    });
                }
                InteractionOutput {
                    changes,
                    needs_redraw: true,
                    ..InteractionOutput::default()
                }
            }

            InteractionMode::PendingMarquee { selection_mode, .. } => {
                if selection_mode == SelectionMode::Replace && !view.selection.is_empty() {
                    view.selection.clear();
                    return InteractionOutput {
                        needs_redraw: true,
                        ..InteractionOutput::default()
                    };
                }
                InteractionOutput::default()
            }

            InteractionMode::Marquee { .. } => InteractionOutput {
                needs_redraw: true,
                ..InteractionOutput::default()
            },

            InteractionMode::Connecting {
                from_port,
                from_node,
                from_direction,
                reverse_preview,
                phase,
                reconnecting,
                snapped_target,
                ..
            } => {
                if matches!(phase, ConnectPhase::Pressed { dragged: false, .. })
                    && self.config.connect_on_click
                {
                    // Arm click-to-connect! Moving the cursor now keeps ClickArmed until next click.
                    self.mode = InteractionMode::Connecting {
                        from_port,
                        from_node,
                        from_direction,
                        reverse_preview,
                        phase: ConnectPhase::ClickArmed,
                        current_view: pos,
                        current_canvas: pos.to_canvas_point(view.viewport).unwrap_or_default(),
                        reconnecting,
                        snapped_target,
                    };
                    return InteractionOutput {
                        needs_redraw: true,
                        ..InteractionOutput::default()
                    };
                }

                if let Some((target_port, _)) = snapped_target {
                    return finish_connection(
                        source,
                        policy,
                        validator,
                        from_port,
                        target_port,
                        reconnecting,
                    );
                }

                // Dropped onto empty canvas space: disconnect if reconnecting, or offer WireDrop!
                let mut changes = Vec::new();
                if let Some((edge_id, _)) = reconnecting {
                    changes.push(GraphChange::Disconnect(edge_id));
                }
                let dropped_wire = if reconnecting.is_none() {
                    pos.to_canvas_point(view.viewport)
                        .map(|canvas_pos| WireDrop {
                            from_port,
                            from_node,
                            from_direction,
                            canvas_pos,
                            view_pos: pos,
                        })
                } else {
                    None
                };
                InteractionOutput {
                    changes,
                    dropped_wire,
                    needs_redraw: true,
                    ..InteractionOutput::default()
                }
            }
        }
    }

    /// Pans the viewport by a screen-pixel delta (wheel/trackpad pan).
    pub fn on_wheel_pan(&self, view: &mut CanvasView, delta: ViewDelta) -> InteractionOutput {
        if let Some(next) = pan_viewport(view.viewport, delta, self.constraints)
            && next != view.viewport
        {
            view.viewport = next;
            return InteractionOutput {
                needs_redraw: true,
                ..InteractionOutput::default()
            };
        }
        InteractionOutput::default()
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
                needs_redraw: true,
                ..InteractionOutput::default()
            };
        }
        InteractionOutput::default()
    }

    /// Handles semantic keyboard actions (`Escape`, `DeleteSelection`, `SelectAll`, `Nudge`).
    pub fn on_key<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &mut CanvasView,
        action: CanvasKeyAction,
        policy: &GraphPolicy,
    ) -> InteractionOutput {
        match action {
            CanvasKeyAction::Escape => {
                if !self.is_idle() {
                    return self.cancel();
                }
                if !view.selection.is_empty() {
                    view.selection.clear();
                    return InteractionOutput {
                        needs_redraw: true,
                        ..InteractionOutput::default()
                    };
                }
                InteractionOutput::default()
            }
            CanvasKeyAction::DeleteSelection => {
                if view.selection.is_empty() {
                    return InteractionOutput::default();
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
                    .filter(|&id| source.edge(id).is_some_and(|e| policy.edge_deletable(&e)))
                    .collect();
                if nodes.is_empty() && edges.is_empty() {
                    return InteractionOutput::default();
                }
                InteractionOutput {
                    changes: vec![GraphChange::Delete { nodes, edges }],
                    needs_redraw: true,
                    ..InteractionOutput::default()
                }
            }
            CanvasKeyAction::SelectAll => {
                let mut changed = false;
                source.for_each_node(&mut |node| {
                    if policy.node_selectable(&node) && view.selection.nodes.insert(node.id) {
                        changed = true;
                    }
                });
                source.for_each_edge(&mut |edge| {
                    if policy.edge_selectable(&edge) && view.selection.edges.insert(edge.id) {
                        changed = true;
                    }
                });
                InteractionOutput {
                    needs_redraw: changed,
                    ..InteractionOutput::default()
                }
            }
            CanvasKeyAction::Nudge { dx, dy, fast } => {
                if view.selection.nodes.is_empty() || (dx == 0 && dy == 0) {
                    return InteractionOutput::default();
                }
                let base_step = if self.config.nudge_step_canvas.is_finite()
                    && self.config.nudge_step_canvas > 0.0
                {
                    self.config.nudge_step_canvas
                } else {
                    10.0
                };
                let step = base_step * if fast { 5.0 } else { 1.0 };
                let delta = CanvasPoint::new(f32::from(dx) * step, f32::from(dy) * step);
                let moves: Vec<(NodeId, CanvasPoint)> = view
                    .selection
                    .nodes
                    .iter()
                    .copied()
                    .filter_map(|id| {
                        let node = source.node(id)?;
                        policy
                            .node_draggable(&node)
                            .then_some((id, node.pos.offset(delta)))
                    })
                    .collect();
                if moves.is_empty() {
                    return InteractionOutput::default();
                }
                InteractionOutput {
                    changes: vec![GraphChange::MoveNodes(moves)],
                    needs_redraw: true,
                    ..InteractionOutput::default()
                }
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
            return InteractionOutput::default();
        }
        let pointer = match &self.mode {
            InteractionMode::DraggingNodes { current_view, .. }
            | InteractionMode::ResizingNode { current_view, .. }
            | InteractionMode::Marquee { current_view, .. }
            | InteractionMode::Connecting {
                current_view,
                phase: ConnectPhase::Pressed { .. },
                ..
            } => *current_view,
            _ => return InteractionOutput::default(),
        };
        let velocity = auto_pan_velocity(pointer, viewport_size, self.config);
        if velocity.is_zero() {
            return InteractionOutput::default();
        }
        let step = ViewDelta::new(velocity.x * dt_secs, velocity.y * dt_secs);
        let Some(next_vp) = pan_viewport(view.viewport, step, self.constraints) else {
            return InteractionOutput::default();
        };
        if next_vp == view.viewport {
            return InteractionOutput::default();
        }
        view.viewport = next_vp;
        let mut out = self.on_pointer_move(source, view, pointer, viewport_size, policy, validator);
        out.needs_redraw = true;
        out.needs_tick = true;
        out
    }

    /// Projects active interaction state into render-ready overlays (drag delta, guides, marquee,
    /// preview wire, hover state).
    #[must_use]
    pub fn presentation<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        view: &CanvasView,
    ) -> InteractionPresentation {
        let mut out = InteractionPresentation {
            hovered_edge: self.hovered_edge,
            hovered_port: self.hovered_port,
            ..InteractionPresentation::default()
        };
        match &self.mode {
            InteractionMode::DraggingNodes {
                origins,
                delta,
                guides,
                ..
            } => {
                out.dragging_nodes = origins.iter().map(|(id, _)| *id).collect();
                out.drag_delta = *delta;
                out.alignment_guides = guides.clone();
            }
            InteractionMode::ResizingNode {
                node,
                current_rect,
                current_pos,
                ..
            } => {
                out.resizing_node = Some(NodeResizePreview {
                    node: *node,
                    rect: *current_rect,
                    pos: *current_pos,
                    size: current_rect.size,
                });
            }
            InteractionMode::Marquee {
                start_canvas,
                current_canvas,
                ..
            } => {
                out.marquee_rect = CanvasRect::from_points(*start_canvas, *current_canvas);
            }
            InteractionMode::Connecting {
                from_port,
                from_node,
                reverse_preview,
                current_canvas,
                reconnecting,
                snapped_target,
                ..
            } => {
                let target_port = snapped_target.as_ref().map(|(pid, _)| *pid);
                let (valid, rejection) = match snapped_target {
                    Some((_, ConnectionDecision::Allowed { .. })) => (Some(true), None),
                    Some((_, ConnectionDecision::Rejected(r))) => (Some(false), Some(r.clone())),
                    None => (None, None),
                };
                let path = view
                    .port_anchor(source, *from_port)
                    .and_then(|start_anchor| {
                        let end_anchor = target_port
                            .and_then(|pid| view.port_anchor(source, pid))
                            .unwrap_or(EdgeEndpointPosition {
                                point: *current_canvas,
                                position: opposite_side(start_anchor.position),
                            });
                        let endpoints = if *reverse_preview {
                            EdgePosition {
                                source: end_anchor,
                                target: start_anchor,
                            }
                        } else {
                            EdgePosition {
                                source: start_anchor,
                                target: end_anchor,
                            }
                        };
                        bezier_edge_path(endpoints.source, endpoints.target, 0.25)
                    });
                out.connection_preview = Some(ConnectionPreview {
                    from_port: *from_port,
                    from_node: *from_node,
                    reconnecting_edge: reconnecting.map(|(eid, _)| eid),
                    target_port,
                    valid,
                    rejection,
                    path,
                });
            }
            _ => {}
        }
        out
    }
}

fn finish_connection<S: GraphSource + ?Sized>(
    source: &S,
    policy: &GraphPolicy,
    validator: Option<ConnectionValidator<'_>>,
    from_port: PortId,
    target_port: PortId,
    reconnecting: Option<(EdgeId, EdgeEndpoint)>,
) -> InteractionOutput {
    let ignoring = reconnecting.map(|(eid, _)| eid);
    match evaluate_connection(source, policy, from_port, target_port, ignoring, validator) {
        ConnectionDecision::Allowed { from, to, .. } => {
            let change = match reconnecting {
                Some((edge, endpoint)) => GraphChange::Reconnect {
                    edge,
                    endpoint,
                    to: target_port,
                },
                None => GraphChange::Connect { from, to },
            };
            InteractionOutput {
                changes: vec![change],
                needs_redraw: true,
                ..InteractionOutput::default()
            }
        }
        ConnectionDecision::Rejected(_) => InteractionOutput {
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
    from_port: PortId,
    previous_valid_target: Option<PortId>,
    ignoring_edge: Option<EdgeId>,
    policy: &GraphPolicy,
    validator: Option<ConnectionValidator<'_>>,
    config: InteractionConfig,
) -> Option<(PortId, ConnectionDecision)> {
    let acquire = config.connection_acquire_radius_px.max(0.0);
    let release = config.connection_release_radius_px.max(acquire);

    // Hysteresis: retain a previously VALID target if still inside release radius and still valid.
    if let Some(prev) = previous_valid_target
        && let Some(anchor) = view.port_anchor(source, prev)
        && let Some(screen) = view.viewport.screen_point_for_canvas(anchor.point)
        && screen.distance_to(pointer) <= release
    {
        let decision =
            evaluate_connection(source, policy, from_port, prev, ignoring_edge, validator);
        if decision.is_allowed() {
            return Some((prev, decision));
        }
    }

    // Prefer the closest VALID target within acquire radius; fall back to closest rejected target
    // so invalid ports cannot hijack snapping away from an adjacent valid port.
    let candidates = view.ports_near(source, pointer, acquire, |p| p.id != from_port);
    let mut first_rejected = None;
    for (pid, _) in candidates {
        let decision =
            evaluate_connection(source, policy, from_port, pid, ignoring_edge, validator);
        if decision.is_allowed() {
            return Some((pid, decision));
        }
        if first_rejected.is_none() {
            first_rejected = Some((pid, decision));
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

fn auto_pan_velocity(
    pointer: ViewPoint,
    viewport: ViewSize,
    config: InteractionConfig,
) -> ViewDelta {
    if !viewport.is_positive_finite() || config.auto_pan_band_px <= 0.0 {
        return ViewDelta::default();
    }
    let band = config.auto_pan_band_px;
    let speed = config.auto_pan_speed_px_per_sec;
    let vx = if pointer.x < band {
        ((band - pointer.x) / band).clamp(0.0, 1.0) * speed
    } else if pointer.x > viewport.width - band {
        -((pointer.x - (viewport.width - band)) / band).clamp(0.0, 1.0) * speed
    } else {
        0.0
    };
    let vy = if pointer.y < band {
        ((band - pointer.y) / band).clamp(0.0, 1.0) * speed
    } else if pointer.y > viewport.height - band {
        -((pointer.y - (viewport.height - band)) / band).clamp(0.0, 1.0) * speed
    } else {
        0.0
    };
    ViewDelta::new(vx, vy)
}

#[allow(clippy::too_many_arguments)]
fn snap_drag_delta_with_config<S: GraphSource + ?Sized>(
    config: InteractionConfig,
    source: &S,
    view: &CanvasView,
    viewport_size: ViewSize,
    origins: &[(NodeId, CanvasPoint)],
    raw_delta: CanvasPoint,
    locks: AlignmentSnapLocks,
) -> (CanvasPoint, Vec<AlignmentGuide>, AlignmentSnapLocks) {
    let mut delta = raw_delta;
    let mut guides = Vec::with_capacity(2);
    let mut x_aligned = false;
    let mut y_aligned = false;
    let mut next_locks = AlignmentSnapLocks::default();

    // 1. Evaluate alignment snap per axis against raw_delta FIRST so grid snap never prevents
    // aligning to off-grid neighbor nodes.
    if let Some(tol_px) = config
        .alignment_snap_px
        .filter(|&t| t.is_finite() && t > 0.0)
    {
        let acquire = tol_px / view.viewport.zoom;
        let release = (tol_px * 1.5) / view.viewport.zoom;
        let moving_set: BTreeSet<NodeId> = origins.iter().map(|(id, _)| *id).collect();
        let moving: Vec<NodeFeatures> = origins
            .iter()
            .filter_map(|&(id, _)| node_features(source, view, id, raw_delta))
            .collect();

        if !moving.is_empty() {
            let mut x_snap = locks
                .x
                .and_then(|lock| retained_axis_snap(source, view, &moving, lock, true, release));
            let mut y_snap = locks
                .y
                .and_then(|lock| retained_axis_snap(source, view, &moving, lock, false, release));
            let x_locked = x_snap.is_some();
            let y_locked = y_snap.is_some();

            // Query only nearby/visible nodes when viewport_size is known (avoids O(M*N) full scans
            // and phantom guides against nodes far offscreen).
            let candidate_ids: Vec<NodeId> = if viewport_size.is_positive_finite() {
                view.visible_nodes(
                    source,
                    crate::geometry::ViewRect::new(ViewPoint::default(), viewport_size),
                    200.0,
                )
            } else {
                let mut all = Vec::new();
                source.for_each_node(&mut |n| {
                    if !n.hidden {
                        all.push(n.id);
                    }
                });
                all
            };

            for candidate_id in candidate_ids {
                if moving_set.contains(&candidate_id) {
                    continue;
                }
                let Some(bounds) = view.node_rect(source, candidate_id) else {
                    continue;
                };
                let cx = axis_features(bounds.origin.x, bounds.size.width);
                let cy = axis_features(bounds.origin.y, bounds.size.height);
                for m in &moving {
                    if !x_locked {
                        x_snap = best_axis_snap(x_snap, m.node, candidate_id, m.x, cx, acquire);
                    }
                    if !y_locked {
                        y_snap = best_axis_snap(y_snap, m.node, candidate_id, m.y, cy, acquire);
                    }
                }
            }

            if let Some(x) = x_snap {
                delta.x += x.adjustment;
                x_aligned = true;
                guides.push(AlignmentGuide {
                    axis: AlignmentAxis::Vertical,
                    coordinate: x.coordinate,
                });
                next_locks.x = Some(x.lock());
            }
            if let Some(y) = y_snap {
                delta.y += y.adjustment;
                y_aligned = true;
                guides.push(AlignmentGuide {
                    axis: AlignmentAxis::Horizontal,
                    coordinate: y.coordinate,
                });
                next_locks.y = Some(y.lock());
            }
        }
    }

    // 2. Apply grid snap to any axis that did not snap to an alignment guide.
    if let Some(grid) = config.grid_snap
        && grid.is_positive_finite()
        && let Some((_, anchor)) = origins.first()
    {
        if !x_aligned {
            let snapped_x = ((anchor.x + delta.x) / grid.width).round() * grid.width;
            delta.x = snapped_x - anchor.x;
        }
        if !y_aligned {
            let snapped_y = ((anchor.y + delta.y) / grid.height).round() * grid.height;
            delta.y = snapped_y - anchor.y;
        }
    }

    (delta, guides, next_locks)
}

#[derive(Debug, Clone, Copy)]
struct NodeFeatures {
    node: NodeId,
    x: [f32; 3],
    y: [f32; 3],
}

#[derive(Debug, Clone, Copy)]
struct AxisSnap {
    distance: f32,
    adjustment: f32,
    coordinate: f32,
    moving: NodeId,
    candidate: NodeId,
    moving_feature: usize,
    candidate_feature: usize,
}

impl AxisSnap {
    fn lock(self) -> AxisSnapLock {
        AxisSnapLock {
            moving: self.moving,
            candidate: self.candidate,
            moving_feature: self.moving_feature,
            candidate_feature: self.candidate_feature,
        }
    }

    fn is_better_than(self, other: Self) -> bool {
        self.distance
            .total_cmp(&other.distance)
            .then_with(|| self.candidate.cmp(&other.candidate))
            .then_with(|| self.moving.cmp(&other.moving))
            .then_with(|| self.candidate_feature.cmp(&other.candidate_feature))
            .then_with(|| self.moving_feature.cmp(&other.moving_feature))
            == Ordering::Less
    }
}

fn axis_features(origin: f32, extent: f32) -> [f32; 3] {
    [origin, origin + extent * 0.5, origin + extent]
}

fn node_features<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    node: NodeId,
    delta: CanvasPoint,
) -> Option<NodeFeatures> {
    let rect = view.node_rect(source, node)?;
    Some(NodeFeatures {
        node,
        x: axis_features(rect.origin.x + delta.x, rect.size.width),
        y: axis_features(rect.origin.y + delta.y, rect.size.height),
    })
}

fn retained_axis_snap<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    moving: &[NodeFeatures],
    lock: AxisSnapLock,
    is_x: bool,
    tolerance: f32,
) -> Option<AxisSnap> {
    let m = moving.iter().find(|n| n.node == lock.moving)?;
    let c = node_features(source, view, lock.candidate, CanvasPoint::default())?;
    let mv = *if is_x { &m.x } else { &m.y }.get(lock.moving_feature)?;
    let cv = *if is_x { &c.x } else { &c.y }.get(lock.candidate_feature)?;
    let adjustment = cv - mv;
    (adjustment.abs() <= tolerance).then_some(AxisSnap {
        distance: adjustment.abs(),
        adjustment,
        coordinate: cv,
        moving: lock.moving,
        candidate: lock.candidate,
        moving_feature: lock.moving_feature,
        candidate_feature: lock.candidate_feature,
    })
}

fn best_axis_snap(
    mut best: Option<AxisSnap>,
    moving: NodeId,
    candidate: NodeId,
    moving_features: [f32; 3],
    candidate_features: [f32; 3],
    tolerance: f32,
) -> Option<AxisSnap> {
    for (mf, mv) in moving_features.into_iter().enumerate() {
        for (cf, cv) in candidate_features.into_iter().enumerate() {
            let adjustment = cv - mv;
            let distance = adjustment.abs();
            if distance > tolerance {
                continue;
            }
            let incoming = AxisSnap {
                distance,
                adjustment,
                coordinate: cv,
                moving,
                candidate,
                moving_feature: mf,
                candidate_feature: cf,
            };
            if best.is_none_or(|cur| incoming.is_better_than(cur)) {
                best = Some(incoming);
            }
        }
    }
    best
}

fn compute_resized_rect(
    initial: CanvasRect,
    origin: (f32, f32),
    handle: ResizeHandle,
    dx: f32,
    dy: f32,
    min_size: CanvasSize,
    grid_snap: Option<CanvasSize>,
) -> (CanvasRect, CanvasPoint) {
    let min_w = if min_size.width.is_finite() && min_size.width > 1.0 {
        min_size.width
    } else {
        120.0
    };
    let min_h = if min_size.height.is_finite() && min_size.height > 1.0 {
        min_size.height
    } else {
        64.0
    };
    let mut left = initial.origin.x;
    let mut top = initial.origin.y;
    let mut right = initial.origin.x + initial.size.width;
    let mut bottom = initial.origin.y + initial.size.height;

    let snap_x = |v: f32| match grid_snap {
        Some(g) if g.is_positive_finite() => (v / g.width).round() * g.width,
        _ => v,
    };
    let snap_y = |v: f32| match grid_snap {
        Some(g) if g.is_positive_finite() => (v / g.height).round() * g.height,
        _ => v,
    };

    match handle {
        ResizeHandle::TopLeft => {
            left = snap_x(left + dx).min(right - min_w);
            top = snap_y(top + dy).min(bottom - min_h);
        }
        ResizeHandle::TopRight => {
            right = snap_x(right + dx).max(left + min_w);
            top = snap_y(top + dy).min(bottom - min_h);
        }
        ResizeHandle::BottomLeft => {
            left = snap_x(left + dx).min(right - min_w);
            bottom = snap_y(bottom + dy).max(top + min_h);
        }
        ResizeHandle::BottomRight => {
            right = snap_x(right + dx).max(left + min_w);
            bottom = snap_y(bottom + dy).max(top + min_h);
        }
        ResizeHandle::Right => {
            right = snap_x(right + dx).max(left + min_w);
        }
        ResizeHandle::Bottom => {
            bottom = snap_y(bottom + dy).max(top + min_h);
        }
    }

    let rect = CanvasRect::new(
        CanvasPoint::new(left, top),
        CanvasSize::new((right - left).max(min_w), (bottom - top).max(min_h)),
    );
    let pos = CanvasPoint::new(
        rect.origin.x + rect.size.width * origin.0,
        rect.origin.y + rect.size.height * origin.1,
    );
    (rect, pos)
}

const fn opposite_side(side: HandlePosition) -> HandlePosition {
    match side {
        HandlePosition::Left => HandlePosition::Right,
        HandlePosition::Right => HandlePosition::Left,
        HandlePosition::Top => HandlePosition::Bottom,
        HandlePosition::Bottom => HandlePosition::Top,
    }
}
