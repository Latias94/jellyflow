use rustc_hash::FxHashSet;

use crate::geometry::{CanvasPoint, ViewDelta, ViewPoint, ViewSize};
use crate::ids::NodeId;
use crate::input::ModifiersState;
use crate::policy::{ConnectionValidator, GraphPolicy};
use crate::scene::CanvasHitTarget;
use crate::store::GraphSource;
use crate::view::CanvasView;
use crate::viewport::pan_viewport;

use super::connect::resolve_connection_target;
use super::drag::expand_drag_carry;
use super::drop_zone::evaluate_drop_zone_with_exclusions;
use super::resize_bend::compute_resized_sizing;
use super::selection::{apply_lasso_selection, apply_marquee_selection};
use super::snap::{
    AlignmentSnapLocks, auto_pan_velocity, snap_drag_delta_with_config,
    snap_resize_rect_with_config,
};
use super::{
    AlignmentAxis, AlignmentGuide, CanvasController, CanvasEvent, ChangeOrigin, ConnectPhase,
    InteractionConfig, InteractionMode, InteractionOutput, ResizeHandle, edge_effectively_visible,
};

impl CanvasController {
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
                let (next_node, next_edge, next_port, next_backdrop_interior) = match target {
                    CanvasHitTarget::Port(port) => {
                        let owner = source.port(port).map(|p| p.node);
                        (owner, None, Some(port), false)
                    }
                    CanvasHitTarget::ForegroundNode(node) => (Some(node), None, None, false),
                    CanvasHitTarget::BackdropNode(node) => {
                        let interior = view.node_rect(source, node).is_some_and(|rect| {
                            !self
                                .config
                                .hits_container_drag_handle(rect, pos, view.viewport)
                        });
                        (Some(node), None, None, interior)
                    }
                    CanvasHitTarget::Edge(edge) => (None, Some(edge), None, false),
                    CanvasHitTarget::Background => (None, None, None, false),
                };
                let hover_changed = self.set_hover(next_node, next_edge, next_port);
                let interior_changed = self.hovered_backdrop_interior != next_backdrop_interior;
                self.hovered_backdrop_interior = next_backdrop_interior;
                let events = if hover_changed {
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
                    needs_redraw: hover_changed || interior_changed,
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
                        modifiers,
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
                        modifiers,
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
}
