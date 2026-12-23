use rustc_hash::FxHashSet;

use crate::ids::{EdgeId, NodeId, PortId};
use crate::input::{CanvasEffects, PointerSample};
use crate::model::{
    EdgeAnchor, EdgeEndpoint, EdgeKind, FloatingStrategy, PortCapacity, PortDirection,
};
use crate::policy::{
    ConnectionDecision, ConnectionEndpoint, ConnectionMode, ConnectionValidator, GraphPolicy,
    creates_cycle, edge_participates_in_cycle_check, evaluate_connection_with_cycle_check,
};
use crate::profile::{CanvasProfile, ConnectTriggerMode};
use crate::scene::{HitPlan, NodeLod};
use crate::store::{ApplyOutcome, ChangeBatch, CommitError, GraphChange, GraphSource};
use crate::view::CanvasView;

use super::{
    CanvasController, CanvasEvent, ConnectPhase, CursorHint, InteractionMode,
    edge_effectively_visible,
};

#[derive(Debug, Clone)]
pub(super) struct CycleReachCache {
    document: crate::DocumentKey,
    topology_rev: u64,
    uses_reference_edges: bool,
    ancestors: FxHashSet<NodeId>,
    descendants: FxHashSet<NodeId>,
}

impl CanvasController {
    #[must_use]
    pub fn is_connecting(&self) -> bool {
        matches!(self.mode, InteractionMode::Connecting { .. })
    }

    /// Evaluates a typed port against the active wire for renderer compatibility cues.
    #[must_use]
    pub fn port_compatibility<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        view: &CanvasView,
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
                view,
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

    /// Starts a node-anchored wire or completes an armed connection.
    #[allow(clippy::too_many_arguments)]
    pub fn on_node_connect_down<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &CanvasView,
        node: NodeId,
        anchor: EdgeAnchor,
        kind: EdgeKind,
        trigger: ConnectTriggerMode,
        sample: PointerSample,
        policy: &GraphPolicy,
        validator: Option<ConnectionValidator<'_>>,
    ) -> CanvasEffects {
        if policy.is_read_only() {
            return self.reject_read_only();
        }
        let pos = sample.view_pos;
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
            ..
        } = &self.mode
        {
            let from = *from;
            let active_kind = *active_kind;
            let reconnecting = *reconnecting;
            self.mode = InteractionMode::Idle;
            self.last_sample = None;
            if from.node == node && from.anchor == anchor {
                return CanvasEffects {
                    cursor: Some(self.cursor_hint()),
                    redraw: true,
                    ..CanvasEffects::default()
                };
            }
            return finish_connection(
                source,
                view,
                policy,
                validator,
                from,
                ep,
                active_kind,
                reconnecting,
                self.cursor_hint(),
                &mut self.output.batch,
            );
        }

        self.clear_hover();
        let cycle_cache = build_cycle_reach_cache(source, node, policy, None);
        self.mode = InteractionMode::Connecting {
            from: ep,
            from_direction: None,
            kind,
            reverse_preview: false,
            phase: ConnectPhase::Pressed {
                start_view: pos,
                dragged: false,
                trigger,
            },
            current_canvas: start_canvas,
            reconnecting: None,
            snapped_target: None,
            cycle_cache,
        };
        self.track_pointer(sample, view);
        CanvasEffects {
            cursor: Some(self.cursor_hint()),
            redraw: true,
            ..CanvasEffects::default()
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
        sample: PointerSample,
        policy: &GraphPolicy,
    ) -> CanvasEffects {
        if policy.is_read_only() {
            return self.reject_read_only();
        }
        let pos = sample.view_pos;
        let Some(edge) = source.edge(edge_id) else {
            return self.idle_output();
        };
        if !edge_effectively_visible(view, &edge)
            || (endpoint == EdgeEndpoint::Target && view.explicit_branch(&edge).is_some())
            || !policy.edge_reconnectable(&edge, endpoint)
            || view.is_edge_proxied(edge_id)
        {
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
        self.clear_hover();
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
                trigger: ConnectTriggerMode::DragOnly,
            },
            current_canvas: start_canvas,
            reconnecting: Some((edge_id, endpoint)),
            snapped_target: None,
            cycle_cache,
        };
        self.track_pointer(sample, view);
        CanvasEffects {
            cursor: Some(self.cursor_hint()),
            redraw: true,
            ..CanvasEffects::default()
        }
    }

    /// Handles pointer press on a typed port handle.
    pub fn on_port_pointer_down<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &mut CanvasView,
        port_id: PortId,
        sample: PointerSample,
        policy: &GraphPolicy,
        validator: Option<ConnectionValidator<'_>>,
    ) -> CanvasEffects {
        if policy.is_read_only() {
            return self.reject_read_only();
        }
        let pos = sample.view_pos;
        let Some(port) = source
            .port(port_id)
            .filter(|port| view.is_node_effectively_visible(port.node))
        else {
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
            ..
        } = &self.mode
        {
            let from = *from;
            let kind = *kind;
            let reconnecting = *reconnecting;
            self.mode = InteractionMode::Idle;
            self.last_sample = None;
            if from.anchor == EdgeAnchor::Port(port_id) {
                return CanvasEffects {
                    cursor: Some(self.cursor_hint()),
                    redraw: true,
                    ..CanvasEffects::default()
                };
            }
            return finish_connection(
                source,
                view,
                policy,
                validator,
                from,
                clicked_ep,
                kind,
                reconnecting,
                self.cursor_hint(),
                &mut self.output.batch,
            );
        }

        let mut reconnecting = None;
        let mut anchor_ep = clicked_ep;
        let mut anchor_dir = Some(port.direction);
        let mut edge_kind = self.profile.connection.default_port_edge_kind;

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
                    && !view.is_edge_proxied(edge.id)
                    && policy.edge_reconnectable(&edge, ep)
                {
                    if ep == EdgeEndpoint::Target && view.explicit_branch(&edge).is_some() {
                        return self.idle_output();
                    }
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

        self.clear_hover();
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
                trigger: self.profile.connection.port_trigger,
            },
            current_canvas: start_canvas,
            reconnecting,
            snapped_target: None,
            cycle_cache,
        };
        self.track_pointer(sample, view);

        CanvasEffects {
            cursor: Some(self.cursor_hint()),
            redraw: true,
            ..CanvasEffects::default()
        }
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
            if !edge_participates_in_cycle_check(edge.kind, policy) {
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
            if !edge_participates_in_cycle_check(edge.kind, policy) {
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
        document: source.document_key(),
        topology_rev,
        uses_reference_edges: edge_participates_in_cycle_check(EdgeKind::Reference, policy),
        ancestors,
        descendants,
    })
}

#[allow(clippy::too_many_arguments)]
fn evaluate_connection_for_gesture<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    policy: &GraphPolicy,
    anchor: ConnectionEndpoint,
    target: ConnectionEndpoint,
    kind: EdgeKind,
    reconnecting: Option<(EdgeId, EdgeEndpoint)>,
    cycle_cache: Option<&CycleReachCache>,
    validator: Option<ConnectionValidator<'_>>,
) -> ConnectionDecision {
    if let Some((id, endpoint)) = reconnecting
        && let Some(child) = source.edge(id).and_then(|edge| view.explicit_branch(&edge))
        && (endpoint != EdgeEndpoint::Source
            || child == target.node
            || view.ancestors(target.node).contains(&child))
    {
        return ConnectionDecision::Rejected(crate::ConnectionRejection::CycleDetected);
    }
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
                && cache.document == source.document_key()
                && cache.uses_reference_edges
                    == edge_participates_in_cycle_check(EdgeKind::Reference, policy)
                && source.revisions().map(|r| r.topology) == Some(cache.topology_rev)
            {
                if from_node == anchor.node {
                    return cache.ancestors.contains(&to_node);
                }
                if to_node == anchor.node {
                    return cache.descendants.contains(&from_node);
                }
            }
            creates_cycle(source, policy, from_node, to_node, ignoring, replaced)
        },
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn finish_connection<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    policy: &GraphPolicy,
    validator: Option<ConnectionValidator<'_>>,
    from: ConnectionEndpoint,
    target: ConnectionEndpoint,
    kind: EdgeKind,
    reconnecting: Option<(EdgeId, EdgeEndpoint)>,
    cursor: CursorHint,
    batch: &mut ChangeBatch,
) -> CanvasEffects {
    match evaluate_connection_for_gesture(
        source,
        view,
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
            let mut changes = vec![change];
            if let Some((edge, EdgeEndpoint::Source)) = reconnecting
                && let Some(facts) = source.edge(edge)
                && let Some(child) = view.explicit_branch(&facts)
                && facts.source != target.node
            {
                changes.extend(super::drag::branch_drop_changes(
                    source,
                    view,
                    &mut vec![child],
                    Some(target.node),
                    [None, None],
                    Some(crate::BranchSide::Auto),
                ));
            }
            *batch = ChangeBatch::new(changes);
            CanvasEffects {
                cursor: Some(cursor),
                redraw: true,
                ..CanvasEffects::default()
            }
        }
        ConnectionDecision::Rejected(reason) => {
            let error = if matches!(reason, crate::policy::ConnectionRejection::ReadOnly) {
                CommitError::ReadOnly
            } else {
                CommitError::ConnectionRejected(reason)
            };
            CanvasEffects {
                cursor: Some(cursor),
                redraw: true,
                apply_outcomes: vec![ApplyOutcome::Rejected(error.clone())],
                events: vec![CanvasEvent::MutationRejected(error)],
                ..CanvasEffects::default()
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn resolve_connection_target<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    sample: PointerSample,
    from: ConnectionEndpoint,
    kind: EdgeKind,
    previous_valid_target: Option<ConnectionEndpoint>,
    reconnecting: Option<(EdgeId, EdgeEndpoint)>,
    cycle_cache: Option<&CycleReachCache>,
    policy: &GraphPolicy,
    validator: Option<ConnectionValidator<'_>>,
    profile: CanvasProfile,
    hit_plan: Option<&HitPlan>,
    pointer_occluded: bool,
) -> Option<(ConnectionEndpoint, ConnectionDecision)> {
    if pointer_occluded {
        return None;
    }
    let pointer = sample.view_pos;
    let config = profile.connection;
    let acquire = config.acquire_radius_px.max(0.0);
    let release = config.release_radius_px.max(acquire);
    let shows_ports = |id| {
        hit_plan.map_or_else(
            || {
                let options = profile.scene.layout_options(sample.viewport_size);
                options.item_lod(
                    view,
                    id,
                    options.resolve_lod(view.viewport.zoom),
                    view.selection().nodes.contains(&id),
                    view.node_rect(source, id).map(|rect| rect.size),
                ) != NodeLod::Overview
            },
            |plan| plan.shows_ports(view, id),
        )
    };
    let live = hit_plan.and_then(|plan| plan.live_node_overrides(source.document_key()));
    let node_rect = |node| match live.and_then(|rects| rects.get(&node)) {
        Some(rect) => *rect,
        None => view.node_rect(source, node),
    };
    let canvas = pointer.to_canvas_point(view.viewport)?;

    // 1. Sticky hysteresis for previous valid target.
    if let Some(prev) = previous_valid_target {
        let still_within = if let Some(pid) = prev.anchor.port_id() {
            if !shows_ports(prev.node) {
                false
            } else if let Some(overrides) = live {
                source
                    .port(pid)
                    .is_some_and(|port| view.live_port_hit(&port, pointer, release, overrides))
            } else {
                view.port_anchor(source, pid)
                    .and_then(|anchor| view.viewport.screen_point_for_canvas(anchor.point))
                    .is_some_and(|screen| screen.distance_to(pointer) <= release)
                    || view.measured_port_hit_contains(pid, canvas)
            }
        } else {
            view.is_node_effectively_visible(prev.node)
                && node_rect(prev.node).is_some_and(|rect| {
                    rect.expand(release / view.viewport.zoom)
                        .unwrap_or(rect)
                        .contains_point(canvas)
                })
        };
        if still_within {
            let decision = evaluate_connection_for_gesture(
                source,
                view,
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
    let mut nearest = None;
    let mut allowed = None;
    view.nearest_port_by_distance(source, pointer, acquire, live, |p, distance| {
        if Some(p.id) == from_port || !shows_ports(p.node) {
            return false;
        }
        let ep = ConnectionEndpoint::port(p.node, p.id);
        let decision = evaluate_connection_for_gesture(
            source,
            view,
            policy,
            from,
            ep,
            kind,
            reconnecting,
            cycle_cache,
            validator,
        );
        if decision.is_allowed() {
            allowed = Some((ep, decision));
            true
        } else {
            if nearest
                .as_ref()
                .is_none_or(|(d, id, _)| distance.total_cmp(d).then(p.id.cmp(id)).is_lt())
            {
                nearest = Some((distance, p.id, (ep, decision)))
            }
            false
        }
    });
    if allowed.is_some() {
        return allowed;
    }
    let mut first_rejected = nearest.map(|(_, _, pair)| pair);
    // 3. If connecting node-anchored (no source port), also allow snapping directly onto any
    //    visible target node card under pointer!
    let node_hit = || {
        if let Some(overrides) = live {
            view.pick_live_node(
                pointer,
                profile.scene.min_node_hit_size_px,
                overrides,
                &Default::default(),
                &view.frame_hulls(overrides),
                None,
            )
        } else {
            view.pick_node(source, pointer)
        }
        .filter(|&node| {
            node != from.node
                || reconnecting.is_some_and(|(edge, _)| {
                    source
                        .edge(edge)
                        .is_some_and(|e| view.explicit_branch(&e).is_some())
                })
        })
    };
    if from_port.is_none()
        && let Some(hit_node) = node_hit()
    {
        let anchor = node_rect(hit_node)
            .and_then(|rect| rect.facing_side(canvas))
            .map_or(
                EdgeAnchor::Floating(FloatingStrategy::NearestSide),
                |side| profile.connection.resolve_node_handle_anchor(side, kind),
            );
        let ep = ConnectionEndpoint::new(hit_node, anchor);
        let decision = evaluate_connection_for_gesture(
            source,
            view,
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
