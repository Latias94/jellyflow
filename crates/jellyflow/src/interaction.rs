use std::cmp::Ordering;
use std::collections::BTreeSet;

use crate::geometry::{CanvasPoint, CanvasRect, CanvasSize, ViewDelta, ViewPoint, ViewSize};
use crate::ids::{EdgeId, NodeId, PortId};
use crate::model::{EdgeEndpoint, HandlePosition, PortDirection};
use crate::routing::{EdgeEndpointPosition, EdgePath, EdgePosition, bezier_edge_path};
use crate::store::{
    ConnectionDecision, ConnectionRejection, ConnectionValidator, GraphChange, GraphPolicy,
    GraphSource, evaluate_connection,
};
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
            connect_on_click: true,
        }
    }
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
    /// True while pointer is near viewport edge during drag/marquee/connect and needs tick frames.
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

#[derive(Debug, Clone)]
enum InteractionMode {
    Idle,
    PendingNodeDrag {
        node: NodeId,
        start_view: ViewPoint,
        start_canvas: CanvasPoint,
        selection_mode: SelectionMode,
    },
    DraggingNodes {
        origins: Vec<(NodeId, CanvasPoint)>,
        start_canvas: CanvasPoint,
        current_view: ViewPoint,
        delta: CanvasPoint,
        guides: Vec<AlignmentGuide>,
        locks: AlignmentSnapLocks,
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
        start_view: ViewPoint,
        current_view: ViewPoint,
        current_canvas: CanvasPoint,
        has_dragged: bool,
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

    /// Handles pointer press on a node card or its explicit drag handle.
    pub fn on_node_pointer_down(
        &mut self,
        source: &dyn GraphSource,
        view: &mut CanvasView,
        node: NodeId,
        pos: ViewPoint,
        selection_mode: SelectionMode,
        policy: &GraphPolicy,
    ) -> InteractionOutput {
        let Some(facts) = source.node(node) else {
            return InteractionOutput::default();
        };
        let Some(start_canvas) = pos.to_canvas_point(view.viewport) else {
            return InteractionOutput::default();
        };

        let mut needs_redraw = false;
        if policy.node_selectable(facts) {
            let already_selected = view.selection.nodes.contains(&node);
            if selection_mode != SelectionMode::Replace || !already_selected {
                view.selection.select_node(node, selection_mode);
                needs_redraw = true;
            }
            view.bring_to_front(node);
        }

        if policy.node_draggable(facts) {
            self.mode = InteractionMode::PendingNodeDrag {
                node,
                start_view: pos,
                start_canvas,
                selection_mode,
            };
        } else {
            self.mode = InteractionMode::Idle;
        }

        InteractionOutput {
            needs_redraw,
            ..InteractionOutput::default()
        }
    }

    /// Handles pointer press on a port handle (starting a new wire, completing click-to-connect,
    /// or detaching/reconnecting an existing edge on a single-capacity input port).
    #[allow(clippy::too_many_arguments)]
    pub fn on_port_pointer_down(
        &mut self,
        source: &dyn GraphSource,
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

        // If already in click-to-connect mode, clicking a second port attempts to commit.
        if let InteractionMode::Connecting {
            from_port,
            has_dragged: false,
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

        // If pressing an occupied single-capacity input port with a reconnectable edge,
        // pull the existing wire off (classic Blender/Rete UX!).
        let mut reconnecting = None;
        let mut anchor_port = port;
        if port.direction == PortDirection::In {
            let mut incident = Vec::new();
            source.for_each_port_edge(port_id, &mut |eid| incident.push(eid));
            if incident.len() == 1
                && let Some(edge) = source.edge(incident[0])
                && edge.to == port_id
                && policy.edge_reconnectable(edge, EdgeEndpoint::Target)
                && let Some(other) = source.port(edge.from)
            {
                reconnecting = Some((edge.id, EdgeEndpoint::Target));
                anchor_port = other;
            }
        }

        self.mode = InteractionMode::Connecting {
            from_port: anchor_port.id,
            from_node: anchor_port.node,
            from_direction: anchor_port.direction,
            start_view: pos,
            current_view: pos,
            current_canvas: start_canvas,
            has_dragged: false,
            reconnecting,
            snapped_target: None,
        };

        InteractionOutput {
            needs_redraw: true,
            ..InteractionOutput::default()
        }
    }

    /// Handles pointer press on empty canvas background (checking edge pick before pan/marquee).
    pub fn on_canvas_pointer_down(
        &mut self,
        source: &dyn GraphSource,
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
            self.mode = InteractionMode::Panning { last_view: pos };
            return InteractionOutput {
                needs_redraw: false,
                ..InteractionOutput::default()
            };
        }

        // Check if clicking an edge first.
        if let Some(edge_id) = view.pick_edge(source, pos, self.config.edge_pick_radius_px)
            && let Some(edge) = source.edge(edge_id)
            && policy.edge_selectable(edge)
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
    pub fn on_pointer_move(
        &mut self,
        source: &dyn GraphSource,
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
                let mut moving_ids: Vec<NodeId> = if view.selection.nodes.contains(&node_id) {
                    view.selection.nodes.iter().copied().collect()
                } else {
                    vec![node_id]
                };
                moving_ids.retain(|&id| source.node(id).is_some_and(|n| policy.node_draggable(n)));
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
                let (delta, guides, locks) = self.snap_drag_delta(
                    source,
                    view,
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
                let origins_clone = origins.clone();
                let prev_locks = *locks;
                let (snapped, next_guides, next_locks) = snap_drag_delta_with_config(
                    self.config,
                    source,
                    view,
                    &origins_clone,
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

            InteractionMode::Panning { last_view } => {
                let delta = ViewDelta::between(*last_view, pos);
                *last_view = pos;
                if let Some(next) = pan_viewport(view.viewport, delta, self.constraints) {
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
                start_view,
                current_view,
                current_canvas,
                has_dragged,
                reconnecting,
                snapped_target,
                ..
            } => {
                *current_view = pos;
                *current_canvas = canvas_pos;
                if !*has_dragged
                    && start_view.distance_to(pos) >= self.config.connection_drag_threshold_px
                {
                    *has_dragged = true;
                }
                let from_id = *from_port;
                let ignoring_edge = reconnecting.map(|(eid, _)| eid);
                let prev_target = snapped_target.as_ref().map(|(pid, _)| *pid);
                *snapped_target = resolve_connection_target(
                    source,
                    view,
                    pos,
                    from_id,
                    prev_target,
                    ignoring_edge,
                    policy,
                    validator,
                    self.config,
                );
                InteractionOutput {
                    needs_redraw: true,
                    needs_tick: !auto_pan_velocity(pos, viewport_size, self.config).is_zero(),
                    ..InteractionOutput::default()
                }
            }
        }
    }

    /// Handles pointer release, committing node drags, marquee, or connections.
    pub fn on_pointer_up(
        &mut self,
        source: &dyn GraphSource,
        view: &mut CanvasView,
        pos: ViewPoint,
        policy: &GraphPolicy,
        validator: Option<ConnectionValidator<'_>>,
    ) -> InteractionOutput {
        let mode = std::mem::replace(&mut self.mode, InteractionMode::Idle);
        match mode {
            InteractionMode::Idle | InteractionMode::Panning { .. } => InteractionOutput::default(),

            InteractionMode::PendingNodeDrag {
                node,
                selection_mode,
                ..
            } => {
                if selection_mode == SelectionMode::Replace
                    && view.selection.nodes.len() > 1
                    && source.node(node).is_some_and(|n| policy.node_selectable(n))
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
                has_dragged,
                reconnecting,
                snapped_target,
                start_view,
                ..
            } => {
                if !has_dragged && self.config.connect_on_click {
                    // Stay armed for click-to-connect!
                    self.mode = InteractionMode::Connecting {
                        from_port,
                        from_node,
                        from_direction,
                        start_view,
                        current_view: pos,
                        current_canvas: pos.to_canvas_point(view.viewport).unwrap_or_default(),
                        has_dragged: false,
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
        if let Some(next) = pan_viewport(view.viewport, delta, self.constraints) {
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
        ) {
            view.viewport = next;
            return InteractionOutput {
                needs_redraw: true,
                ..InteractionOutput::default()
            };
        }
        InteractionOutput::default()
    }

    /// Handles semantic keyboard actions (`Escape`, `DeleteSelection`, `SelectAll`, `Nudge`).
    pub fn on_key(
        &mut self,
        source: &dyn GraphSource,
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
                    .filter(|&id| source.node(id).is_some_and(|n| policy.node_deletable(n)))
                    .collect();
                let edges: Vec<EdgeId> = view
                    .selection
                    .edges
                    .iter()
                    .copied()
                    .filter(|&id| source.edge(id).is_some_and(|e| policy.edge_deletable(e)))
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
                    if policy.node_selectable(node) && view.selection.nodes.insert(node.id) {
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
                let step = self.config.nudge_step_canvas * if fast { 5.0 } else { 1.0 };
                let delta = CanvasPoint::new(f32::from(dx) * step, f32::from(dy) * step);
                let moves: Vec<(NodeId, CanvasPoint)> = view
                    .selection
                    .nodes
                    .iter()
                    .copied()
                    .filter_map(|id| {
                        let node = source.node(id)?;
                        policy
                            .node_draggable(node)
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

    /// Advances viewport auto-panning when dragging near the edge of the canvas.
    pub fn on_tick(
        &mut self,
        source: &dyn GraphSource,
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
            | InteractionMode::Marquee { current_view, .. }
            | InteractionMode::Connecting { current_view, .. } => *current_view,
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
        view.viewport = next_vp;
        let mut out = self.on_pointer_move(source, view, pointer, viewport_size, policy, validator);
        out.needs_redraw = true;
        out.needs_tick = true;
        out
    }

    /// Projects active interaction state into render-ready overlays (drag delta, guides, marquee,
    /// preview wire, hover state).
    #[must_use]
    pub fn presentation(
        &self,
        source: &dyn GraphSource,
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
                from_direction,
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
                        let endpoints = match from_direction {
                            PortDirection::Out => EdgePosition {
                                source: start_anchor,
                                target: end_anchor,
                            },
                            PortDirection::In => EdgePosition {
                                source: end_anchor,
                                target: start_anchor,
                            },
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

    fn snap_drag_delta(
        &self,
        source: &dyn GraphSource,
        view: &CanvasView,
        origins: &[(NodeId, CanvasPoint)],
        raw_delta: CanvasPoint,
        locks: AlignmentSnapLocks,
    ) -> (CanvasPoint, Vec<AlignmentGuide>, AlignmentSnapLocks) {
        snap_drag_delta_with_config(self.config, source, view, origins, raw_delta, locks)
    }
}

fn finish_connection(
    source: &dyn GraphSource,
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
fn resolve_connection_target(
    source: &dyn GraphSource,
    view: &CanvasView,
    pointer: ViewPoint,
    from_port: PortId,
    previous_target: Option<PortId>,
    ignoring_edge: Option<EdgeId>,
    policy: &GraphPolicy,
    validator: Option<ConnectionValidator<'_>>,
    config: InteractionConfig,
) -> Option<(PortId, ConnectionDecision)> {
    // Hysteresis: retain previous target if still inside release radius.
    if let Some(prev) = previous_target
        && let Some(anchor) = view.port_anchor(source, prev)
        && let Some(screen) = view.viewport.screen_point_for_canvas(anchor.point)
        && screen.distance_to(pointer) <= config.connection_release_radius_px
    {
        let decision =
            evaluate_connection(source, policy, from_port, prev, ignoring_edge, validator);
        return Some((prev, decision));
    }

    let picked = view.pick_port(source, pointer, config.connection_acquire_radius_px, |p| {
        p.id != from_port
    })?;
    let decision = evaluate_connection(source, policy, from_port, picked, ignoring_edge, validator);
    Some((picked, decision))
}

fn apply_marquee_selection(
    source: &dyn GraphSource,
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
        .filter(|&id| source.node(id).is_some_and(|n| policy.node_selectable(n)))
        .collect();
    match mode {
        SelectionMode::Replace => {
            view.selection.nodes = hit_nodes;
            view.selection.edges.clear();
        }
        SelectionMode::Add => {
            view.selection = baseline.clone();
            view.selection.nodes.extend(hit_nodes);
        }
        SelectionMode::Toggle => {
            view.selection = baseline.clone();
            for id in hit_nodes {
                if !view.selection.nodes.remove(&id) {
                    view.selection.nodes.insert(id);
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

fn snap_drag_delta_with_config(
    config: InteractionConfig,
    source: &dyn GraphSource,
    view: &CanvasView,
    origins: &[(NodeId, CanvasPoint)],
    mut delta: CanvasPoint,
    locks: AlignmentSnapLocks,
) -> (CanvasPoint, Vec<AlignmentGuide>, AlignmentSnapLocks) {
    if let Some(grid) = config.grid_snap
        && grid.is_positive_finite()
        && let Some((_, anchor)) = origins.first()
    {
        let snapped_x = ((anchor.x + delta.x) / grid.width).round() * grid.width;
        let snapped_y = ((anchor.y + delta.y) / grid.height).round() * grid.height;
        delta = CanvasPoint::new(snapped_x - anchor.x, snapped_y - anchor.y);
    }

    let Some(tol_px) = config
        .alignment_snap_px
        .filter(|&t| t.is_finite() && t > 0.0)
    else {
        return (delta, Vec::new(), AlignmentSnapLocks::default());
    };
    let acquire = tol_px / view.viewport.zoom;
    let release = (tol_px * 1.5) / view.viewport.zoom;

    let moving_set: BTreeSet<NodeId> = origins.iter().map(|(id, _)| *id).collect();
    let moving: Vec<NodeFeatures> = origins
        .iter()
        .filter_map(|&(id, _)| node_features(source, view, id, delta))
        .collect();
    if moving.is_empty() {
        return (delta, Vec::new(), AlignmentSnapLocks::default());
    }

    let mut x_snap = locks
        .x
        .and_then(|lock| retained_axis_snap(source, view, &moving, lock, true, release));
    let mut y_snap = locks
        .y
        .and_then(|lock| retained_axis_snap(source, view, &moving, lock, false, release));
    let x_locked = x_snap.is_some();
    let y_locked = y_snap.is_some();

    source.for_each_node(&mut |candidate| {
        if candidate.hidden || moving_set.contains(&candidate.id) {
            return;
        }
        let Some(bounds) = view.node_rect(source, candidate.id) else {
            return;
        };
        let cx = axis_features(bounds.origin.x, bounds.size.width);
        let cy = axis_features(bounds.origin.y, bounds.size.height);
        for m in &moving {
            if !x_locked {
                x_snap = best_axis_snap(x_snap, m.node, candidate.id, m.x, cx, acquire);
            }
            if !y_locked {
                y_snap = best_axis_snap(y_snap, m.node, candidate.id, m.y, cy, acquire);
            }
        }
    });

    let mut guides = Vec::with_capacity(2);
    if let Some(x) = x_snap {
        delta.x += x.adjustment;
        guides.push(AlignmentGuide {
            axis: AlignmentAxis::Vertical,
            coordinate: x.coordinate,
        });
    }
    if let Some(y) = y_snap {
        delta.y += y.adjustment;
        guides.push(AlignmentGuide {
            axis: AlignmentAxis::Horizontal,
            coordinate: y.coordinate,
        });
    }
    (
        delta,
        guides,
        AlignmentSnapLocks {
            x: x_snap.map(AxisSnap::lock),
            y: y_snap.map(AxisSnap::lock),
        },
    )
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

fn node_features(
    source: &dyn GraphSource,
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

fn retained_axis_snap(
    source: &dyn GraphSource,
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

const fn opposite_side(side: HandlePosition) -> HandlePosition {
    match side {
        HandlePosition::Left => HandlePosition::Right,
        HandlePosition::Right => HandlePosition::Left,
        HandlePosition::Top => HandlePosition::Bottom,
        HandlePosition::Bottom => HandlePosition::Top,
    }
}
