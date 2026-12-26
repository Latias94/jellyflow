use rustc_hash::FxHashSet;

use crate::geometry::{CanvasPoint, ViewPoint};
use crate::ids::{EdgeId, NodeId, PortId};
use crate::input::{CanvasEffects, PointerSample};
use crate::model::{
    EdgeAnchor, EdgeEndpoint, EdgeKind, HandlePosition, PortCapacity, PortDirection,
};
use crate::policy::{
    ConnectionDecision, ConnectionEndpoint, ConnectionMode, ConnectionValidator, GraphPolicy,
    creates_cycle, edge_participates_in_cycle_check, evaluate_connection_with_cycle_check,
};
use crate::profile::{CanvasProfile, ConnectTriggerMode, EmptyWireDropPolicy};
use crate::scene::{HitPlan, NodeLod};
use crate::store::{ApplyOutcome, ChangeBatch, CommitError, GraphChange, GraphSource};
use crate::view::CanvasView;

use super::{
    CanvasController, CanvasEvent, ConnectPhase, CursorHint, GestureHits, InteractionMode,
    WireDrop, edge_effectively_visible,
};

fn connect_rect<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    plan: Option<&HitPlan>,
    node: NodeId,
) -> Option<crate::CanvasRect> {
    plan.and_then(|plan| plan.live_node_overrides(source.document_key()))
        .and_then(|rects| rects.get(&node))
        .copied()
        .unwrap_or_else(|| view.node_rect(source, node))
}

impl crate::ConnectionPolicy {
    fn sideless_anchor(&self) -> EdgeAnchor {
        match self.node_connect_anchor_mode {
            crate::NodeConnectAnchorMode::Floating(strategy) => EdgeAnchor::Floating(strategy),
            _ => EdgeAnchor::default(),
        }
    }

    fn body_anchor(
        &self,
        effective_rect: Option<crate::CanvasRect>,
        point: Option<CanvasPoint>,
        kind: EdgeKind,
    ) -> EdgeAnchor {
        effective_rect
            .zip(point)
            .and_then(|(rect, point)| rect.facing_side(point))
            .map_or_else(
                || self.sideless_anchor(),
                |side| self.resolve_node_handle_anchor(side, kind),
            )
    }
}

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

    pub(crate) fn begin_programmatic_node_connect<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &CanvasView,
        node: NodeId,
        side: Option<HandlePosition>,
        initial_canvas: CanvasPoint,
        policy: &GraphPolicy,
    ) -> CanvasEffects {
        if policy.is_read_only() {
            return self.reject_read_only();
        }
        if source.node(node).is_none()
            || !view.is_node_effectively_visible(node)
            || !initial_canvas.is_finite()
        {
            return self.idle_output();
        }
        let kind = self.profile.connection.default_node_edge_kind;
        let connection = self.profile.connection;
        let anchor = side.map_or_else(
            || connection.sideless_anchor(),
            |s| connection.resolve_node_handle_anchor(s, kind),
        );
        self.clear_hover();
        let cycle_cache = build_cycle_reach_cache(source, node, policy, None);
        self.mode = InteractionMode::Connecting {
            origin_handle_side: side,
            from: ConnectionEndpoint::new(node, anchor),
            from_direction: None,
            kind,
            reverse_preview: false,
            phase: ConnectPhase::ClickArmed,
            current_canvas: initial_canvas,
            reconnecting: None,
            snapped_target: None,
            cycle_cache,
        };
        CanvasEffects {
            cursor: Some(self.cursor_hint()),
            redraw: true,
            consumed: true,
            ..CanvasEffects::default()
        }
    }

    pub(crate) fn begin_programmatic_port_connect<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &CanvasView,
        port_id: PortId,
        initial_canvas: CanvasPoint,
        policy: &GraphPolicy,
    ) -> CanvasEffects {
        if policy.is_read_only() {
            return self.reject_read_only();
        }
        let Some(port) = source
            .port(port_id)
            .filter(|p| view.is_node_effectively_visible(p.node))
        else {
            return self.idle_output();
        };
        if !initial_canvas.is_finite() {
            return self.idle_output();
        }
        let kind = self.profile.connection.default_port_edge_kind;
        let reverse_preview =
            policy.connection_mode == ConnectionMode::Strict && port.direction == PortDirection::In;
        self.clear_hover();
        let cycle_cache = build_cycle_reach_cache(source, port.node, policy, None);
        self.mode = InteractionMode::Connecting {
            origin_handle_side: None,
            from: ConnectionEndpoint::port(port.node, port_id),
            from_direction: Some(port.direction),
            kind,
            reverse_preview,
            phase: ConnectPhase::ClickArmed,
            current_canvas: initial_canvas,
            reconnecting: None,
            snapped_target: None,
            cycle_cache,
        };
        CanvasEffects {
            cursor: Some(self.cursor_hint()),
            redraw: true,
            consumed: true,
            ..CanvasEffects::default()
        }
    }

    pub(crate) fn resolve_node_body_connect_anchor<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        view: &CanvasView,
        node: NodeId,
        view_pos: ViewPoint,
        plan: Option<&HitPlan>,
    ) -> EdgeAnchor {
        let connection = self.profile.connection;
        connection.body_anchor(
            connect_rect(source, view, plan, node),
            view_pos.to_canvas_point(view.viewport),
            connection.default_node_edge_kind,
        )
    }

    pub(crate) fn resolve_click_connect_node_anchor<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &CanvasView,
        node: NodeId,
        sample: PointerSample,
        plan: Option<&HitPlan>,
        validator: Option<ConnectionValidator<'_>>,
    ) -> EdgeAnchor {
        if let InteractionMode::Connecting {
            from,
            kind,
            phase: ConnectPhase::ClickArmed,
            snapped_target,
            reconnecting,
            cycle_cache,
            ..
        } = &self.mode
        {
            let view_pos = sample.view_pos;
            let previous = snapped_target
                .as_ref()
                .and_then(|(ep, d)| d.is_allowed().then_some(*ep));
            if let Some((ep, decision)) = resolve_connection_target(
                source,
                view,
                sample,
                *from,
                *kind,
                previous,
                None,
                *reconnecting,
                cycle_cache.as_ref(),
                &source.policy(),
                validator,
                self.profile,
                GestureHits {
                    plan,
                    ..Default::default()
                },
                &mut self.connect_candidates,
            ) && ep.node == node
                && ep.anchor.port_id().is_some()
                && decision.is_allowed()
            {
                return ep.anchor;
            }
            if from.anchor.port_id().is_none() {
                return self.profile.connection.body_anchor(
                    connect_rect(source, view, plan, node),
                    view_pos.to_canvas_point(view.viewport),
                    *kind,
                );
            }
            return EdgeAnchor::default();
        }
        self.profile.connection.sideless_anchor()
    }

    pub(crate) fn finish_click_connect_background<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &CanvasView,
        sample: PointerSample,
        policy: &GraphPolicy,
        validator: Option<ConnectionValidator<'_>>,
        hits: GestureHits<'_>,
    ) -> CanvasEffects {
        if policy.is_read_only() {
            return self.reject_read_only();
        }
        let Some(canvas_pos) = sample.view_pos.to_canvas_point(view.viewport) else {
            return self.cancel();
        };
        let InteractionMode::Connecting {
            from,
            from_direction,
            kind,
            reverse_preview,
            phase: ConnectPhase::ClickArmed,
            reconnecting,
            snapped_target,
            cycle_cache,
            ..
        } = std::mem::replace(&mut self.mode, InteractionMode::Idle)
        else {
            return self.cancel();
        };
        self.last_sample = None;
        let prev = snapped_target
            .as_ref()
            .and_then(|(ep, decision)| decision.is_allowed().then_some(*ep));
        let resolved = resolve_connection_target(
            source,
            view,
            sample,
            from,
            kind,
            prev,
            None,
            reconnecting,
            cycle_cache.as_ref(),
            policy,
            validator,
            self.profile,
            hits,
            &mut self.connect_candidates,
        );
        if let Some((target, _)) = resolved {
            let mut effects = finish_connection(
                source,
                view,
                policy,
                validator,
                from,
                target,
                kind,
                reconnecting,
                self.cursor_hint(),
                &mut self.output.batch,
            );
            effects.consumed = true;
            return effects;
        }
        let mut effects = CanvasEffects {
            cursor: Some(self.cursor_hint()),
            redraw: true,
            consumed: true,
            ..CanvasEffects::default()
        };
        finish_empty_wire_drop(
            self.profile.connection,
            source,
            view,
            policy,
            from,
            from_direction,
            kind,
            reverse_preview,
            reconnecting,
            canvas_pos,
            sample.view_pos,
            &mut self.output.batch,
            &mut effects,
        );
        effects
    }

    pub(crate) fn prune_connecting<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &CanvasView,
    ) -> bool {
        let InteractionMode::Connecting {
            from,
            reconnecting,
            snapped_target,
            ..
        } = &mut self.mode
        else {
            return false;
        };
        let endpoint_live = |ep: ConnectionEndpoint| {
            source.node(ep.node).is_some_and(|n| !n.hidden)
                && view.is_node_effectively_visible(ep.node)
                && ep
                    .anchor
                    .port_id()
                    .is_none_or(|pid| source.port(pid).is_some_and(|p| p.node == ep.node))
        };
        if let Some((edge_id, _)) = *reconnecting
            && !source
                .edge(edge_id)
                .is_some_and(|edge| !edge.hidden && edge_effectively_visible(view, &edge))
        {
            return true;
        }
        if !endpoint_live(*from) {
            return true;
        }
        if snapped_target
            .as_ref()
            .is_some_and(|(ep, _)| !endpoint_live(*ep))
        {
            *snapped_target = None;
        }
        false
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
        origin_handle_side: Option<crate::HandlePosition>,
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
            if from.node == node
                && ((from.anchor.port_id().is_some() && from.anchor == anchor)
                    || (!policy.allow_self_loops
                        && from.anchor.port_id().is_none()
                        && anchor.port_id().is_none()))
            {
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
            origin_handle_side,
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
            origin_handle_side: None,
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
            let mut incident = None;
            let mut multiple = false;
            source.for_each_port_edge(port_id, &mut |id| {
                multiple |= incident.replace(id).is_some()
            });
            if !multiple && let Some(edge) = incident.and_then(|id| source.edge(id)) {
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
            origin_handle_side: None,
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
            || view.has_ancestor(target.node, child))
    {
        return ConnectionDecision::Rejected(crate::ConnectionRejection::CycleDetected);
    }
    let ignoring = reconnecting.map(|(eid, _)| eid);
    let reverse = reconnecting.is_none()
        && policy.connection_mode == ConnectionMode::Strict
        && anchor
            .anchor
            .port_id()
            .and_then(|id| source.port(id))
            .is_some_and(|p| p.direction == PortDirection::In);
    let (a, b) = if reverse {
        (target, anchor)
    } else {
        ordered_connection_pair(anchor, target, reconnecting)
    };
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
pub(super) fn finish_empty_wire_drop<S: GraphSource + ?Sized>(
    connection: crate::ConnectionPolicy,
    source: &S,
    view: &CanvasView,
    policy: &GraphPolicy,
    from: ConnectionEndpoint,
    from_direction: Option<PortDirection>,
    kind: EdgeKind,
    reverse_preview: bool,
    reconnecting: Option<(EdgeId, EdgeEndpoint)>,
    canvas_pos: CanvasPoint,
    view_pos: ViewPoint,
    batch: &mut ChangeBatch,
    effects: &mut CanvasEffects,
) {
    match connection.empty_wire_drop {
        EmptyWireDropPolicy::Cancel => {}
        EmptyWireDropPolicy::EmitWireDrop if source.node(from.node).is_some() => {
            effects.events.push(CanvasEvent::WireDropped(WireDrop {
                existing_is_source: !reverse_preview,
                new_anchor_mode: connection.node_connect_anchor_mode,
                from,
                from_direction,
                kind,
                canvas_pos,
                view_pos,
                reconnecting_edge: reconnecting,
            }));
        }
        EmptyWireDropPolicy::Disconnect => {
            if let Some((edge, _)) = reconnecting
                && source
                    .edge(edge)
                    .is_some_and(|edge| policy.edge_deletable(&edge))
            {
                *batch = ChangeBatch::new(vec![GraphChange::Disconnect(edge)]);
                if let Some(child) = source.edge(edge).and_then(|e| view.explicit_branch(&e)) {
                    batch.changes.extend(super::drag::branch_drop_changes(
                        source,
                        view,
                        &mut vec![child],
                        None,
                        [None, None],
                        Some(crate::BranchSide::Auto),
                    ));
                    effects
                        .events
                        .push(CanvasEvent::BranchesDetached { nodes: vec![child] });
                }
            }
        }
        EmptyWireDropPolicy::EmitWireDrop => {}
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
    cached_port: Option<ConnectionDecision>,
    reconnecting: Option<(EdgeId, EdgeEndpoint)>,
    cycle_cache: Option<&CycleReachCache>,
    policy: &GraphPolicy,
    validator: Option<ConnectionValidator<'_>>,
    profile: CanvasProfile,
    hits: GestureHits<'_>,
    candidates: &mut Vec<NodeId>,
) -> Option<(ConnectionEndpoint, ConnectionDecision)> {
    if hits.pointer_occluded {
        return None;
    }
    let hit_plan = hits.plan;
    let pointer = sample.view_pos;
    let config = profile.connection;
    let acquire = config.acquire_radius_px.max(0.0);
    let release = config.release_radius_px.max(acquire);
    let shows_ports = |id| {
        hit_plan.map_or_else(
            || {
                let options = hits.options;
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
    let node_endpoint = |node| {
        let anchor = config.body_anchor(node_rect(node), Some(canvas), kind);
        ConnectionEndpoint::new(node, anchor)
    };
    let sticky = previous_valid_target.and_then(|prev| {
        if !view.is_node_effectively_visible(prev.node) {
            return None;
        }
        let (ep, distance) = if let Some(pid) = prev.anchor.port_id() {
            if !shows_ports(prev.node) {
                return None;
            }
            (
                prev,
                view.port_hit_distance(&source.port(pid)?, canvas, pointer, release, live)?,
            )
        } else {
            let rect = node_rect(prev.node)?;
            if !rect
                .expand(release / view.viewport.zoom)?
                .contains_point(canvas)
            {
                return None;
            }
            (node_endpoint(prev.node), f32::INFINITY)
        };
        // Reuse the owned replacement list only after the live radius and LOD checks.
        // Host validation may change independently of the document revision.
        let decision = if let Some(
            decision @ ConnectionDecision::Allowed {
                source: a,
                target: b,
                ..
            },
        ) = cached_port
        {
            if let Some(validate) = validator
                && validate(a, b, kind).is_err()
            {
                return None;
            }
            decision
        } else {
            evaluate_connection_for_gesture(
                source,
                view,
                policy,
                from,
                ep,
                kind,
                reconnecting,
                cycle_cache,
                validator,
            )
        };
        decision.is_allowed().then_some((distance, ep, decision))
    });
    let from_port = from.anchor.port_id();
    let reverse_body = reconnecting.is_none()
        && policy.connection_mode == ConnectionMode::Strict
        && from_port
            .and_then(|id| source.port(id))
            .is_some_and(|p| p.direction == PortDirection::In);
    let direct_radius = profile.scene.handle_hit_radius_px.max(0.0).min(acquire);
    let mut nearest = None;
    let mut port_target = None;
    view.nearest_port_by_distance(source, pointer, acquire, live, |p, distance| {
        if Some(p.id) == from_port
            || !shows_ports(p.node)
            || sticky
                .as_ref()
                .is_some_and(|(prev, ..)| distance + 4.0 >= *prev)
        {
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
        // A rejected handle owns a direct hit, even over a previously snapped body.
        // A port merely within the larger snap radius still leaves the card available.
        if decision.is_allowed()
            || reverse_body
                && view
                    .port_hit_distance(p, canvas, pointer, direct_radius, live)
                    .is_some()
        {
            port_target = Some((ep, decision));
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
    if port_target.is_some() {
        return port_target;
    }
    if let Some((_, ep, decision)) = sticky {
        return Some((ep, decision));
    }
    let mut first_rejected = nearest.map(|(_, _, pair)| pair);
    // 3. If connecting node-anchored (no source port), also allow snapping directly onto any
    //    visible target node card under pointer!
    let accepts_node = |node| {
        policy.allow_self_loops
            || node != from.node
            || reconnecting.is_some_and(|(edge, _)| {
                source
                    .edge(edge)
                    .is_some_and(|e| view.explicit_branch(&e).is_some())
            })
    };
    let mut node_hit = || {
        if let (Some(plan), Some(overrides)) = (hit_plan, live) {
            view.pick_live_node(
                pointer,
                profile.scene.min_node_hit_size_px,
                overrides,
                &Default::default(),
                plan.hulls(),
                None,
            )
        } else {
            view.pick_node(source, pointer)
        }
        .filter(|&id| accepts_node(id))
        .or_else(|| {
            let margin = acquire.min(12.) / view.viewport.zoom;
            let query =
                crate::CanvasRect::new(canvas, crate::CanvasSize::default()).expand(margin)?;
            view.live_nodes_in_rect_into(query, live, hit_plan.map(HitPlan::hulls), candidates);
            candidates
                .iter()
                .copied()
                .rev()
                .filter(|&id| accepts_node(id))
                .filter_map(|id| {
                    let rect = node_rect(id)?;
                    let distance = (canvas.x - canvas.x.clamp(rect.left(), rect.right()))
                        .hypot(canvas.y - canvas.y.clamp(rect.top(), rect.bottom()));
                    (distance <= margin).then_some((id, distance))
                })
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(id, _)| id)
        })
    };
    if (from_port.is_none() || reverse_body)
        && let Some(hit_node) = node_hit()
    {
        let ep = if reverse_body {
            ConnectionEndpoint::new(hit_node, EdgeAnchor::default())
        } else {
            node_endpoint(hit_node)
        };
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
