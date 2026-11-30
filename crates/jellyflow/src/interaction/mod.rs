mod snap;

use std::collections::{BTreeSet, VecDeque};

use crate::geometry::{CanvasPoint, CanvasRect, CanvasSize, ViewDelta, ViewPoint, ViewSize};
use crate::ids::{EdgeId, NodeId, PortId};
use crate::model::{EdgeEndpoint, EdgeRoute, PortCapacity, PortDirection, normalized_origin};
use crate::policy::{
    ConnectionDecision, ConnectionMode, ConnectionRejection, ConnectionValidator, GraphPolicy,
    creates_cycle, evaluate_connection_with_cycle_check,
};
use crate::routing::{EdgeEndpointPosition, EdgePath, EdgePosition, bezier_edge_path};
use crate::scene::CanvasHitTarget;
use crate::store::{EdgeFacts, GraphChange, GraphSource};
use crate::view::{CanvasView, Selection, SelectionMode};
use crate::viewport::{ViewportConstraints, pan_viewport, zoom_viewport};

use self::snap::{
    AlignmentSnapLocks, auto_pan_velocity, opposite_side, snap_drag_delta_with_config,
    snap_resize_rect_with_config,
};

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
    /// When `true`, dragging a `Node::group` frame also carries contained nodes with higher `z_index`.
    pub group_carry_members: bool,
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
            group_carry_members: true,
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

/// Live preview state for an actively dragged orthogonal or smooth-step edge midpoint bend handle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgeBendPreview {
    pub edge: EdgeId,
    pub route: EdgeRoute,
    pub handle_pos: CanvasPoint,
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
    pub cursor_canvas: CanvasPoint,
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
    pub bending_edge: Option<EdgeBendPreview>,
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
    revision: u64,
    ancestors: BTreeSet<NodeId>,
    descendants: BTreeSet<NodeId>,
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
        carry_group_members: bool,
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
        guides: Vec<AlignmentGuide>,
    },
    BendingEdge {
        edge: EdgeId,
        initial_route: EdgeRoute,
        current_route: EdgeRoute,
        current_view: ViewPoint,
        handle_pos: CanvasPoint,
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
        cycle_cache: Option<CycleReachCache>,
    },
}

/// Synchronous, renderer-neutral canvas interaction state machine.
///
/// Handles node dragging & resizing (with grid + alignment snap), panning, anchored zooming,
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

    /// Returns `(from_port, ignored_reconnecting_edge)` when a connection or reconnection gesture
    /// is active.
    #[must_use]
    pub fn active_connection(&self) -> Option<(PortId, Option<EdgeId>)> {
        match &self.mode {
            InteractionMode::Connecting {
                from_port,
                reconnecting,
                ..
            } => Some((*from_port, reconnecting.map(|(eid, _)| eid))),
            _ => None,
        }
    }

    /// Evaluates whether `port_id` is a valid destination for the currently active connection wire.
    ///
    /// Returns `None` when idle or when `port_id` is the wire's own anchor port; `Some(true)` if
    /// connecting to `port_id` is allowed; `Some(false)` if rejected by policy or validator.
    #[must_use]
    pub fn port_compatibility<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        port_id: PortId,
        policy: &GraphPolicy,
        validator: Option<ConnectionValidator<'_>>,
    ) -> Option<bool> {
        let InteractionMode::Connecting {
            from_port,
            from_node,
            reconnecting,
            cycle_cache,
            ..
        } = &self.mode
        else {
            return None;
        };
        if *from_port == port_id {
            return None;
        }
        Some(
            evaluate_connection_for_gesture(
                source,
                policy,
                *from_port,
                *from_node,
                port_id,
                *reconnecting,
                cycle_cache.as_ref(),
                validator,
            )
            .is_allowed(),
        )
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

    /// Updates idle hover when an adapter hits an interactive label for `edge`.
    pub fn on_edge_label_pointer_move<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        edge: EdgeId,
    ) -> bool {
        self.is_idle()
            && source
                .edge(edge)
                .is_some_and(|edge| edge_effectively_visible(source, &edge))
            && self.set_hover(Some(edge), None)
    }

    fn set_hover(&mut self, edge: Option<EdgeId>, port: Option<PortId>) -> bool {
        let changed = self.hovered_edge != edge || self.hovered_port != port;
        self.hovered_edge = edge;
        self.hovered_port = port;
        changed
    }

    /// Clears hover targets that disappeared or became hidden when the graph changed.
    pub fn prune_hover<S: GraphSource + ?Sized>(&mut self, source: &S) {
        (self.hovered_edge, self.hovered_port) = self.visible_hover(source);
    }

    fn visible_hover<S: GraphSource + ?Sized>(
        &self,
        source: &S,
    ) -> (Option<EdgeId>, Option<PortId>) {
        let edge = self.hovered_edge.filter(|&id| {
            source
                .edge(id)
                .is_some_and(|edge| edge_effectively_visible(source, &edge))
        });
        let port = self.hovered_port.filter(|&id| {
            source
                .port(id)
                .and_then(|port| source.node(port.node))
                .is_some_and(|node| !node.hidden)
        });
        (edge, port)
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
            return InteractionOutput::default();
        };
        if !edge_effectively_visible(source, &edge) || !edge.route.supports_bend_handle() {
            return InteractionOutput::default();
        }
        let Some(start_canvas) = pos.to_canvas_point(view.viewport) else {
            return InteractionOutput::default();
        };
        if policy.edge_selectable(&edge) && !view.selection.edges.contains(&edge_id) {
            view.selection.select_edge(edge_id, SelectionMode::Replace);
        }
        let handle_pos = view
            .resolve_edge_with_route(source, &edge, edge.route)
            .map(|route| route.path.label.point)
            .or_else(|| edge.route.center())
            .unwrap_or(start_canvas);
        self.hovered_port = None;
        self.hovered_edge = None;
        self.mode = InteractionMode::BendingEdge {
            edge: edge_id,
            initial_route: edge.route,
            current_route: edge.route,
            current_view: pos,
            handle_pos,
        };
        InteractionOutput {
            needs_redraw: true,
            ..InteractionOutput::default()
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
            guides: Vec::new(),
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
        self.on_node_pointer_down_with_carry(
            source,
            view,
            node,
            pos,
            selection_mode,
            policy,
            self.config.group_carry_members,
        )
    }

    /// Handles pointer press on a node card's drag handle with explicit control over whether
    /// dragging a `Node::group` frame carries contained higher-`z_index` nodes (pass `false`
    /// when `Alt`/`Option` is held to move the frame independently).
    #[allow(clippy::too_many_arguments)]
    pub fn on_node_pointer_down_with_carry<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &mut CanvasView,
        node: NodeId,
        pos: ViewPoint,
        selection_mode: SelectionMode,
        policy: &GraphPolicy,
        carry_group_members: bool,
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
                carry_group_members,
            };
        } else {
            self.mode = InteractionMode::Idle;
        }

        InteractionOutput {
            needs_redraw,
            ..InteractionOutput::default()
        }
    }

    /// Starts a reconnect gesture on an edge endpoint handle, including `EdgeEndpoint::Source`
    /// and `PortCapacity::Multi` ports. Releasing before dragging leaves the edge in place.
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
        if !edge_effectively_visible(source, &edge) || !policy.edge_reconnectable(&edge, endpoint) {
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
        let cycle_cache = build_cycle_reach_cache(source, anchor_port.node, policy, Some(edge_id));
        self.mode = InteractionMode::Connecting {
            from_port: anchor_port.id,
            from_node: anchor_port.node,
            from_direction: anchor_port.direction,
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

        if let InteractionMode::Connecting {
            from_port,
            phase: ConnectPhase::ClickArmed,
            reconnecting,
            ..
        } = &self.mode
        {
            let from_port = *from_port;
            let reconnecting = *reconnecting;
            self.mode = InteractionMode::Idle;
            if from_port == port_id {
                return InteractionOutput {
                    needs_redraw: true,
                    ..InteractionOutput::default()
                };
            }
            return finish_connection(source, policy, validator, from_port, port_id, reconnecting);
        }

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
                    && edge_effectively_visible(source, &edge)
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
        let cycle_cache = build_cycle_reach_cache(
            source,
            anchor_port.node,
            policy,
            reconnecting.map(|(eid, _)| eid),
        );
        self.mode = InteractionMode::Connecting {
            from_port: anchor_port.id,
            from_node: anchor_port.node,
            from_direction: anchor_port.direction,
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
            if !pos.is_finite() {
                return InteractionOutput::default();
            }
            let had_hover =
                self.hovered_port.take().is_some() || self.hovered_edge.take().is_some();
            self.mode = InteractionMode::Panning { last_view: pos };
            return InteractionOutput {
                needs_redraw: had_hover,
                ..InteractionOutput::default()
            };
        }

        if let Some(edge_id) = view.pick_edge(source, pos, self.config.edge_pick_radius_px)
            && let Some(edge) = source.edge(edge_id)
            && edge_effectively_visible(source, &edge)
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
        let had_hover = self.hovered_port.take().is_some() || self.hovered_edge.take().is_some();
        self.mode = InteractionMode::PendingMarquee {
            start_view: pos,
            start_canvas,
            selection_mode,
            baseline,
        };
        InteractionOutput {
            needs_redraw: had_hover,
            ..InteractionOutput::default()
        }
    }

    /// Handles pointer movement across idle hover, node drag/resize, pan, marquee, and wire drag.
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
                view.refresh_routes(source);
                let target = view.pick_layer(
                    source,
                    pos,
                    self.config.connection_acquire_radius_px * 0.7,
                    self.config.edge_pick_radius_px,
                );
                let (next_port, next_edge) = match target {
                    CanvasHitTarget::Port(port) => (Some(port), None),
                    CanvasHitTarget::Edge(edge) => (None, Some(edge)),
                    _ => (None, None),
                };
                InteractionOutput {
                    needs_redraw: self.set_hover(next_edge, next_port),
                    ..InteractionOutput::default()
                }
            }

            InteractionMode::PendingNodeDrag {
                node,
                start_view,
                start_canvas,
                carry_group_members,
                ..
            } => {
                if start_view.distance_to(pos) < self.config.node_drag_threshold_px {
                    return InteractionOutput::default();
                }
                let node_id = *node;
                let start_canvas = *start_canvas;
                let carry_members = *carry_group_members;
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
                if carry_members {
                    expand_group_carry(source, view, policy, &mut moving_ids);
                }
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
                node,
                handle,
                start_canvas,
                current_view,
                initial_rect,
                initial_origin,
                current_rect,
                current_pos,
                guides,
                ..
            } => {
                *current_view = pos;
                let dx = canvas_pos.x - start_canvas.x;
                let dy = canvas_pos.y - start_canvas.y;
                let (next_rect, next_pos, next_guides) = snap_resize_rect_with_config(
                    self.config,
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
                *guides = next_guides;
                InteractionOutput {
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
            } => {
                *current_view = pos;
                let snapped = match self.config.grid_snap {
                    Some(g) if g.is_positive_finite() => CanvasPoint::new(
                        (canvas_pos.x / g.width).round() * g.width,
                        (canvas_pos.y / g.height).round() * g.height,
                    ),
                    _ => canvas_pos,
                };
                let next_route = initial_route.with_center(Some(snapped));
                *current_route = next_route;
                *handle_pos = source
                    .edge(*edge)
                    .and_then(|facts| view.resolve_edge_with_route(source, &facts, next_route))
                    .map_or(snapped, |route| route.path.label.point);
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
                from_node,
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
                let from_id = *from_port;
                let anchor_node = *from_node;
                let reconn = *reconnecting;
                let prev_valid_target = snapped_target
                    .as_ref()
                    .and_then(|(pid, decision)| decision.is_allowed().then_some(*pid));
                *snapped_target = resolve_connection_target(
                    source,
                    view,
                    pos,
                    from_id,
                    anchor_node,
                    prev_valid_target,
                    reconn,
                    cycle_cache.as_ref(),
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

    /// Handles pointer release, committing node drags/resizes, marquee, or connections.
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
                let moves: Vec<(NodeId, CanvasPoint)> = origins
                    .into_iter()
                    .filter(|&(id, _)| source.node(id).is_some())
                    .map(|(id, orig)| (id, orig.offset(delta)))
                    .collect();
                if moves.is_empty() {
                    return InteractionOutput {
                        needs_redraw: true,
                        ..InteractionOutput::default()
                    };
                }
                let moved_set: BTreeSet<NodeId> = moves.iter().map(|(id, _)| *id).collect();
                let mut changes = vec![GraphChange::MoveNodes(moves)];
                changes.extend(shifted_bent_edge_changes(source, &moved_set, delta));
                InteractionOutput {
                    changes,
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
                if source.node(node).is_some() {
                    if current_pos != initial_pos {
                        changes.push(GraphChange::MoveNodes(vec![(node, current_pos)]));
                    }
                    if current_rect.size != initial_rect.size {
                        changes.push(GraphChange::ResizeNode {
                            node,
                            size: Some(current_rect.size),
                        });
                    }
                }
                InteractionOutput {
                    changes,
                    needs_redraw: true,
                    ..InteractionOutput::default()
                }
            }

            InteractionMode::BendingEdge {
                edge,
                initial_route,
                current_route,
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
                    });
                }
                InteractionOutput {
                    changes,
                    needs_redraw: true,
                    ..InteractionOutput::default()
                }
            }

            InteractionMode::PendingMarquee { selection_mode, .. } => {
                if let Some(backdrop_id) = view.pick_backdrop_node(source, pos)
                    && source
                        .node(backdrop_id)
                        .is_some_and(|n| policy.node_selectable(&n))
                {
                    view.selection.select_node(backdrop_id, selection_mode);
                    if view.selection.nodes.contains(&backdrop_id) {
                        view.bring_to_front(backdrop_id);
                    }
                    return InteractionOutput {
                        needs_redraw: true,
                        ..InteractionOutput::default()
                    };
                }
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
                cycle_cache,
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
                            from_port,
                            from_node,
                            from_direction,
                            reverse_preview,
                            phase: ConnectPhase::ClickArmed,
                            current_view: pos,
                            current_canvas: pos.to_canvas_point(view.viewport).unwrap_or_default(),
                            reconnecting,
                            snapped_target,
                            cycle_cache,
                        };
                    }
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

                let mut changes = Vec::new();
                if let Some((edge_id, _)) = reconnecting
                    && source
                        .edge(edge_id)
                        .is_some_and(|e| policy.edge_deletable(&e))
                {
                    changes.push(GraphChange::Disconnect(edge_id));
                }
                let dropped_wire = if reconnecting.is_none() && source.port(from_port).is_some() {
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
                let canceled = !self.is_idle();
                self.mode = InteractionMode::Idle;
                if view.selection.is_empty() {
                    return InteractionOutput {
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
                            edge_effectively_visible(source, &e) && policy.edge_deletable(&e)
                        })
                    })
                    .collect();
                if nodes.is_empty() && edges.is_empty() {
                    return InteractionOutput {
                        needs_redraw: canceled,
                        ..InteractionOutput::default()
                    };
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
                    if edge_effectively_visible(source, &edge)
                        && policy.edge_selectable(&edge)
                        && view.selection.edges.insert(edge.id)
                    {
                        changed = true;
                    }
                });
                InteractionOutput {
                    needs_redraw: changed,
                    ..InteractionOutput::default()
                }
            }
            CanvasKeyAction::Nudge { dx, dy, fast } => {
                if !self.is_idle() || view.selection.nodes.is_empty() || (dx == 0 && dy == 0) {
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
                let mut moving_ids: Vec<NodeId> = view
                    .selection
                    .nodes
                    .iter()
                    .copied()
                    .filter(|&id| source.node(id).is_some_and(|n| policy.node_draggable(&n)))
                    .collect();
                if self.config.group_carry_members {
                    expand_group_carry(source, view, policy, &mut moving_ids);
                }
                let moves: Vec<(NodeId, CanvasPoint)> = moving_ids
                    .into_iter()
                    .filter_map(|id| source.node(id).map(|node| (id, node.pos.offset(delta))))
                    .collect();
                if moves.is_empty() {
                    return InteractionOutput::default();
                }
                let moved_set: BTreeSet<NodeId> = moves.iter().map(|(id, _)| *id).collect();
                let mut changes = vec![GraphChange::MoveNodes(moves)];
                changes.extend(shifted_bent_edge_changes(source, &moved_set, delta));
                InteractionOutput {
                    changes,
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
            | InteractionMode::BendingEdge { current_view, .. }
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

    /// Projects active interaction state into render-ready overlays (drag/resize preview, guides,
    /// marquee, preview wire, hover state).
    #[must_use]
    pub fn presentation<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        view: &CanvasView,
    ) -> InteractionPresentation {
        let (hovered_edge, hovered_port) = self.visible_hover(source);
        let mut out = InteractionPresentation {
            hovered_edge,
            hovered_port,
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
                guides,
                ..
            } => {
                out.resizing_node = Some(NodeResizePreview {
                    node: *node,
                    rect: *current_rect,
                    pos: *current_pos,
                    size: current_rect.size,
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
                let cursor_canvas = target_port
                    .and_then(|pid| view.port_anchor(source, pid))
                    .map_or(*current_canvas, |a| a.point);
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
}

const fn ordered_connection_pair(
    anchor_port: PortId,
    target_port: PortId,
    reconnecting: Option<(EdgeId, EdgeEndpoint)>,
) -> (PortId, PortId) {
    match reconnecting {
        Some((_, EdgeEndpoint::Source)) => (target_port, anchor_port),
        _ => (anchor_port, target_port),
    }
}

fn edge_effectively_visible<S: GraphSource + ?Sized>(source: &S, edge: &EdgeFacts<'_>) -> bool {
    !edge.hidden
        && source
            .port(edge.from)
            .and_then(|p| source.node(p.node))
            .is_some_and(|n| !n.hidden)
        && source
            .port(edge.to)
            .and_then(|p| source.node(p.node))
            .is_some_and(|n| !n.hidden)
}

fn expand_group_carry<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    policy: &GraphPolicy,
    moving_ids: &mut Vec<NodeId>,
) {
    let mut seen: BTreeSet<NodeId> = moving_ids.iter().copied().collect();
    let mut queue: VecDeque<NodeId> = moving_ids.iter().copied().collect();
    while let Some(seed) = queue.pop_front() {
        if source.node(seed).is_some_and(|n| n.group) {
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
    }
}

fn shifted_bent_edge_changes<S: GraphSource + ?Sized>(
    source: &S,
    moved_nodes: &BTreeSet<NodeId>,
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
        let Some(center) = edge.route.center() else {
            continue;
        };
        let (Some(src_port), Some(dst_port)) = (source.port(edge.from), source.port(edge.to))
        else {
            continue;
        };
        if moved_nodes.contains(&src_port.node) && moved_nodes.contains(&dst_port.node) {
            let shifted = center.offset(delta);
            if shifted.is_finite() {
                changes.push(GraphChange::SetEdgeRoute {
                    edge: eid,
                    route: edge.route.with_center(Some(shifted)),
                });
            }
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
    let revision = source.revision()?;
    let mut descendants = BTreeSet::from([from_node]);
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
            let (Some(src), Some(dst)) = (source.port(edge.from), source.port(edge.to)) else {
                return;
            };
            if src.node == cur {
                next.push(dst.node);
            }
        });
        for node in next {
            if descendants.insert(node) {
                stack.push(node);
            }
        }
    }

    let mut ancestors = BTreeSet::from([from_node]);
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
            let (Some(src), Some(dst)) = (source.port(edge.from), source.port(edge.to)) else {
                return;
            };
            if dst.node == cur {
                prev.push(src.node);
            }
        });
        for node in prev {
            if ancestors.insert(node) {
                stack.push(node);
            }
        }
    }

    Some(CycleReachCache {
        revision,
        ancestors,
        descendants,
    })
}

#[allow(clippy::too_many_arguments)]
fn evaluate_connection_for_gesture<S: GraphSource + ?Sized>(
    source: &S,
    policy: &GraphPolicy,
    anchor_port: PortId,
    anchor_node: NodeId,
    target_port: PortId,
    reconnecting: Option<(EdgeId, EdgeEndpoint)>,
    cycle_cache: Option<&CycleReachCache>,
    validator: Option<ConnectionValidator<'_>>,
) -> ConnectionDecision {
    let ignoring = reconnecting.map(|(eid, _)| eid);
    let (a, b) = ordered_connection_pair(anchor_port, target_port, reconnecting);
    evaluate_connection_with_cycle_check(
        source,
        policy,
        a,
        b,
        ignoring,
        validator,
        |from_node, to_node, replaced| {
            if replaced.is_empty()
                && let Some(cache) = cycle_cache
                && source.revision() == Some(cache.revision)
            {
                if from_node == anchor_node {
                    return cache.ancestors.contains(&to_node);
                }
                if to_node == anchor_node {
                    return cache.descendants.contains(&from_node);
                }
            }
            creates_cycle(source, from_node, to_node, ignoring, replaced)
        },
    )
}

fn finish_connection<S: GraphSource + ?Sized>(
    source: &S,
    policy: &GraphPolicy,
    validator: Option<ConnectionValidator<'_>>,
    from_port: PortId,
    target_port: PortId,
    reconnecting: Option<(EdgeId, EdgeEndpoint)>,
) -> InteractionOutput {
    let anchor_node = source
        .port(from_port)
        .map_or(NodeId::from_u128(0), |p| p.node);
    match evaluate_connection_for_gesture(
        source,
        policy,
        from_port,
        anchor_node,
        target_port,
        reconnecting,
        None,
        validator,
    ) {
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
    from_node: NodeId,
    previous_valid_target: Option<PortId>,
    reconnecting: Option<(EdgeId, EdgeEndpoint)>,
    cycle_cache: Option<&CycleReachCache>,
    policy: &GraphPolicy,
    validator: Option<ConnectionValidator<'_>>,
    config: InteractionConfig,
) -> Option<(PortId, ConnectionDecision)> {
    let acquire = config.connection_acquire_radius_px.max(0.0);
    let release = config.connection_release_radius_px.max(acquire);

    if let Some(prev) = previous_valid_target
        && (view
            .port_anchor(source, prev)
            .and_then(|anchor| view.viewport.screen_point_for_canvas(anchor.point))
            .is_some_and(|screen| screen.distance_to(pointer) <= release)
            || pointer
                .to_canvas_point(view.viewport)
                .is_some_and(|point| view.measured_port_hit_contains(prev, point)))
    {
        let decision = evaluate_connection_for_gesture(
            source,
            policy,
            from_port,
            from_node,
            prev,
            reconnecting,
            cycle_cache,
            validator,
        );
        if decision.is_allowed() {
            return Some((prev, decision));
        }
    }

    let candidates = view.ports_near(source, pointer, acquire, |p| p.id != from_port);
    let mut first_rejected = None;
    for (pid, _) in candidates {
        let decision = evaluate_connection_for_gesture(
            source,
            policy,
            from_port,
            from_node,
            pid,
            reconnecting,
            cycle_cache,
            validator,
        );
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
