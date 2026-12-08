mod connect;
mod drag;
pub mod drop_zone;
mod keyboard;
mod pointer_move;
mod pointer_up;
mod resize_bend;
mod selection;
mod snap;
mod types;

use std::collections::BTreeSet;

use rustc_hash::FxHashSet;

use crate::geometry::{CanvasPoint, CanvasRect, CanvasSize, ViewDelta, ViewPoint, ViewSize};
use crate::ids::{EdgeId, NodeId, PortId};
use crate::model::{EdgeEndpoint, EdgeKind, EdgeRoute, HandlePosition, NodeSizing, PortDirection};
use crate::policy::{ConnectionDecision, ConnectionEndpoint, ConnectionValidator, GraphPolicy};
use crate::routing::{
    EdgeEndpointPosition, EdgePosition, bezier_edge_path, resolve_anchor_position,
};
use crate::store::{EdgeFacts, GraphSource};
use crate::view::{CanvasView, Selection, SelectionMode};
use crate::viewport::{ViewportConstraints, pan_viewport, zoom_viewport};

use self::connect::CycleReachCache;
pub use self::drop_zone::{
    DropIntent, DropMergeMode, DropPreview, DropZoneConfig, evaluate_drop_zone,
    evaluate_drop_zone_with_modifiers,
};
use self::snap::{AlignmentSnapLocks, auto_pan_velocity, opposite_side};
pub use self::types::{
    AlignmentAxis, AlignmentGuide, CanvasEvent, CanvasKeyAction, CanvasPressAction, ChangeOrigin,
    ConnectionPreview, CursorHint, EdgeBendPreview, InteractionConfig, InteractionOutput,
    InteractionPresentation, NodeResizePreview, ResizeHandle, ToolMode, WireDrop,
};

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
    hovered_backdrop_interior: bool,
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
            hovered_backdrop_interior: false,
            hovered_edge: None,
            hovered_port: None,
        }
    }

    #[must_use]
    pub fn is_idle(&self) -> bool {
        matches!(self.mode, InteractionMode::Idle)
    }

    /// True when no drag/marquee/resize/connect gesture has crossed its activation threshold yet.
    #[must_use]
    pub fn is_pending_click_or_idle(&self) -> bool {
        matches!(
            self.mode,
            InteractionMode::Idle
                | InteractionMode::PendingNodeDrag { .. }
                | InteractionMode::PendingMarquee { .. }
                | InteractionMode::PendingLasso { .. }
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
                    } else if (self.hovered_node.is_some() && !self.hovered_backdrop_interior)
                        || self.hovered_edge.is_some()
                    {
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
        if node.is_none() {
            self.hovered_backdrop_interior = false;
        }
        self.hovered_edge = edge;
        self.hovered_port = port;
        changed
    }

    /// Clears hover targets that disappeared or became hidden when the graph changed.
    pub fn prune_hover<S: GraphSource + ?Sized>(&mut self, source: &S, view: &CanvasView) {
        (self.hovered_node, self.hovered_edge, self.hovered_port) =
            self.visible_hover(source, view);
        if self.hovered_node.is_none() {
            self.hovered_backdrop_interior = false;
        }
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
