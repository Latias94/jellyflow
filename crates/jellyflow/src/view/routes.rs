#[cfg(test)]
use std::borrow::Cow;
use std::collections::BTreeSet;

use rustc_hash::{FxHashMap, FxHashSet};

use crate::geometry::{CanvasPoint, CanvasRect};
use crate::ids::{EdgeId, NodeId, PortId, ViewEdgeId};
use crate::model::{EdgeAnchor, EdgeLabelPlacement, EdgeRoute, FloatingStrategy, HandlePosition};
use crate::routing::{
    DEFAULT_EDGE_INTERACTION_WIDTH, EdgePathSample, EdgePosition, PathLengths,
    resolve_anchor_position,
};
use crate::store::{EdgeFacts, GraphSource};

use super::derived_routes::{RouteEndpoints, relative_port_offset};
use super::{CachedEdgeRoute, CanvasView, EdgeRouteFingerprint};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) struct ParallelAnchor {
    node: NodeId,
    port: Option<PortId>,
}

impl ParallelAnchor {
    fn effective(node: NodeId, document_node: NodeId, anchor: EdgeAnchor) -> Self {
        Self {
            node,
            port: if node == document_node {
                anchor.port_id()
            } else {
                None
            },
        }
    }
}

pub(super) type ParallelPair = (ParallelAnchor, ParallelAnchor);

fn parallel_pair(
    src: NodeId,
    dst: NodeId,
    source: NodeId,
    target: NodeId,
    source_anchor: EdgeAnchor,
    target_anchor: EdgeAnchor,
) -> ParallelPair {
    let a = ParallelAnchor::effective(src, source, source_anchor);
    let b = ParallelAnchor::effective(dst, target, target_anchor);
    (a.min(b), a.max(b))
}

pub(super) fn effective_route_anchor(
    node: NodeId,
    original: NodeId,
    anchor: EdgeAnchor,
) -> EdgeAnchor {
    if node == original {
        anchor
    } else {
        EdgeAnchor::Floating(FloatingStrategy::NearestSide)
    }
}

fn authored_route(
    route: EdgeRoute,
    has_waypoints: bool,
    anchors: [EdgeAnchor; 2],
    source: crate::EdgeEndpointPosition,
    target: crate::EdgeEndpointPosition,
) -> EdgeRoute {
    if let EdgeRoute::OrganicTrunk {
        stem_offset,
        curvature,
        underline,
        ..
    } = route
        && !has_waypoints
        && !crate::routing::organic_eligible(source, target, stem_offset)
    {
        return EdgeRoute::MindmapBranch {
            curvature,
            underline,
        };
    }
    if let EdgeRoute::ForkSpine { spine_offset, .. } = route
        && !has_waypoints
        && (!crate::routing::fork_endpoints_compatible(source, target, spine_offset)
            || anchors
                .into_iter()
                .any(|a| matches!(a, EdgeAnchor::Floating(FloatingStrategy::RectIntersection))))
    {
        EdgeRoute::mindmap_branch()
    } else {
        route
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum RouteMode {
    AllowDerived,
    Authored,
    StraightPreview,
}

/// Shared by both phases, including a second query after native measurement.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct FrameRouteBudget {
    pub(crate) paint_margin: f32,
    pub remaining: Option<usize>,
    pub deferred: bool,
    pub spare: Vec<CachedEdgeRoute>,
    pending: Vec<EdgeId>,
}
impl FrameRouteBudget {
    pub(crate) fn clear_pending(&mut self) {
        self.pending.clear();
    }
    fn claim(&mut self) -> bool {
        if let Some(left) = &mut self.remaining {
            if *left == 0 {
                self.deferred = true;
                return false;
            }
            *left -= 1;
        }
        true
    }
    pub fn claim_live(&mut self, id: EdgeId) -> bool {
        if !self.claim() {
            return false;
        }
        self.pending.push(id);
        true
    }
}

/// Geometry changes can invalidate an already coarse-indexed edge again. Only drain
/// these new invalidations before a query, never scan the offscreen backlog.
#[derive(Debug, Clone, Default)]
pub(super) struct DirtyEdges {
    label_prefix: crate::spatial::SharedScratch<Vec<f64>>,
    pub(super) pending: FxHashSet<EdgeId>,
    pub(super) bounds: FxHashMap<EdgeId, CanvasRect>,
    // A cold view restores projected scopes independently of its route index.
    pub(super) scope_owners: Option<FxHashMap<EdgeId, Vec<NodeId>>>,
}

impl DirtyEdges {
    pub(super) fn insert(&mut self, edge: EdgeId) {
        self.pending.insert(edge);
    }

    pub(super) fn extend(&mut self, edges: impl IntoIterator<Item = EdgeId>) {
        self.pending.extend(edges);
    }
}

/// Pair membership is tracked separately. Only direction and effective curve class
/// affect the ordering of peers within a pair.
#[derive(Clone, Copy, PartialEq)]
struct ParallelRankKey {
    direction: f64,
    curvature: Option<f64>,
}

impl ParallelRankKey {
    fn new(
        pair: ParallelPair,
        source: ParallelAnchor,
        route: EdgeRoute,
        waypoints: &[CanvasPoint],
    ) -> Self {
        let direction = if source == pair.0 { 1.0 } else { -1.0 };
        let curvature = match route {
            EdgeRoute::Arc {
                curvature,
                center: None,
            } if waypoints.is_empty() && curvature.abs() > 1e-4 => {
                Some(direction * f64::from(curvature))
            }
            _ => None,
        };
        Self {
            direction,
            curvature,
        }
    }
}

/// Upper bound on the excursion beyond the endpoint/waypoint box. Self-edges
/// use the same two handle positions and route formulas as any other edge.
pub(super) fn route_bounding_margin(
    route: EdgeRoute,
    has_waypoints: bool,
    bounds: CanvasRect,
    lane: f32,
) -> f32 {
    // offset_into caps the miter multiplier at 0.5 / 0.0625,
    // applied to the sum of two unit normals scaled by at most one lane each.
    if has_waypoints {
        return 16.0 * lane;
    }
    let span = bounds.size.width.max(bounds.size.height);
    match route {
        EdgeRoute::Straight | EdgeRoute::Polyline { .. } => lane,
        EdgeRoute::Arc { curvature, center } => {
            if center.is_some() {
                // Elevated quadratic controls sit at (2/3) of Q = 2*mid - 0.5*(P0+P1),
                // bounded within one span of the box containing endpoints and center.
                span + 2.0 * lane
            } else {
                // The elevated quadratic controls lie inside the hull of the
                // endpoints and mid + normal * (curvature * chord + 2 * lane).
                curvature.abs() * bounds.size.width.hypot(bounds.size.height) + 2.0 * lane
            }
        }
        EdgeRoute::Bezier { curvature, center } => {
            // control_offset_2d: forward handles can spend the entire along
            // distance inside the box. Backward handles start outside it.
            let c = curvature.min(2.0);
            let forward = (0.15 + 0.70 * c - 1.0).max(0.0) * span + 96.0 * c;
            let backward = 28.0 * c * span.sqrt().max(1.0) + 0.22 * span * c;
            let base = forward.max(backward) + 1.35 * lane;
            if center.is_some() {
                // Bounds both the shifted single-cubic controls (within 4/3 * base + span)
                // and the C1 two-segment fallback controls through `mid` (including min 8 px handle).
                2.4 * base + span.max(8.0)
            } else {
                base
            }
        }
        // The stem lies inside the canonical endpoint box. Bound both outward
        // controls for non-opposing handles, including backward departures.
        EdgeRoute::MindmapBranch {
            curvature,
            underline,
        }
        | EdgeRoute::OrganicTrunk {
            curvature,
            underline,
            ..
        } => {
            let c = curvature.clamp(0.05, 0.95);
            (span * c.min(0.65).max(1. - 0.5 * c) + lane).max(if underline { 16. } else { 0. })
        }
        // Rounded corners interpolate inside the adjacent legs. Step gaps
        // only retract, and all split coordinates come from gaps or center.
        EdgeRoute::Orthogonal { offset, .. } | EdgeRoute::SmoothStep { offset, .. } => {
            offset + 16.0 * lane
        }
        EdgeRoute::ForkSpine { spine_offset, .. } => spine_offset,
    }
}

impl EdgeRouteFingerprint {
    fn projection_nodes(&self, endpoints: Option<(NodeId, NodeId)>) -> [Option<NodeId>; 4] {
        projection_nodes(
            endpoints,
            [self.source, self.target],
            has_bends_or_canvas_label(self.route, &self.waypoints, self.label_placement)
                || self
                    .extra_placements
                    .iter()
                    .any(|p| matches!(p, EdgeLabelPlacement::CanvasPoint(_))),
        )
    }

    fn rank_key(&self, pair: ParallelPair) -> ParallelRankKey {
        let source = ParallelAnchor::effective(
            self.effective_source.unwrap_or(self.source),
            self.source,
            self.source_anchor,
        );
        ParallelRankKey::new(pair, source, self.route, &self.waypoints)
    }
}

#[derive(Debug, Clone, Default)]
pub(super) struct FanOut {
    policy: crate::SideAnchorFanOutPolicy,
    ratios: FxHashMap<ViewEdgeId, [f32; 2]>,
    pub(super) branches: FxHashSet<NodeId>,
    pending: FxHashSet<NodeId>,
}

impl FanOut {
    pub(super) fn reset(&mut self) {
        self.pending.clear();
        self.ratios.clear();
        self.branches.clear();
    }

    pub(super) fn invalidate_branch_peers(&mut self, nodes: impl Iterator<Item = NodeId>) {
        if self.policy != crate::SideAnchorFanOutPolicy::Off {
            self.pending.extend(nodes);
        }
    }

    pub(super) fn reset_branches(&mut self) {
        self.ratios
            .retain(|id, _| matches!(id, ViewEdgeId::Authored(_)));
        self.branches.clear();
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum FanPeer {
    Authored(ParallelAnchor),
    Structural(NodeId),
}

#[derive(Debug, Default)]
pub(super) struct FanScratch {
    nodes: FxHashSet<NodeId>,
    sides: FxHashMap<HandlePosition, Vec<(f32, FanPeer, ViewEdgeId)>>,
    ratios: FxHashMap<ViewEdgeId, (usize, f32)>,
    changes: FxHashMap<ViewEdgeId, [f32; 2]>,
}
impl CanvasView {
    /// Changes how centered side anchors share space with other logical peers.
    pub fn set_side_anchor_fan_out(&mut self, policy: crate::SideAnchorFanOutPolicy) -> bool {
        if self.fan_out.policy == policy {
            return false;
        }
        self.fan_out.policy = policy;
        self.fan_out
            .pending
            .extend(self.node_route_edges.keys().copied());
        if self.derived_route().is_some() {
            for (&child, node) in &self.nodes {
                if let Some(parent) = node.branch_parent {
                    self.fan_out.pending.extend([parent, child]);
                }
            }
        }
        self.index_dirty_edges();
        self.touch_scene();
        true
    }

    pub(crate) fn fan_ratios(&self, id: ViewEdgeId) -> [f32; 2] {
        self.fan_out.ratios.get(&id).copied().unwrap_or([0.5; 2])
    }

    // A moved peer can change the order on the opposite node. Visit each affected
    // node once and only return endpoints whose cached ratio actually changed.
    fn fan_deltas_into(
        &self,
        scratch: &mut FanScratch,
        dirty: impl IntoIterator<Item = EdgeId>,
        branches: &FxHashSet<NodeId>,
        rect: impl Fn(NodeId) -> Option<CanvasRect>,
        route_override: Option<(EdgeId, EdgeRoute)>,
        branch_reconnect: Option<(NodeId, CanvasPoint)>,
    ) {
        use crate::SideAnchorFanOutPolicy::*;
        let FanScratch {
            nodes,
            sides,
            ratios,
            changes,
        } = scratch;
        changes.clear();
        if self.fan_out.policy == Off && self.fan_out.ratios.is_empty() {
            return;
        }
        for edge in dirty {
            if let Some(fp) = self.edge_fingerprints.get(&edge) {
                nodes.extend(fp.effective_source);
                nodes.extend(fp.effective_target);
            }
        }
        for &child in branches {
            nodes.insert(child);
            nodes.extend(self.nodes.get(&child).and_then(|n| n.branch_parent));
            // A reparent or removal also closes a slot on the old parent.
            nodes.extend(self.structural_route(child).map(|r| r.parent));
        }
        for node in nodes.drain() {
            let Some(bounds) = rect(node) else { continue };
            let Some(center) = bounds.center() else {
                continue;
            };
            for entries in sides.values_mut() {
                entries.clear();
            }
            ratios.clear();
            let mut add = |side: HandlePosition, target: CanvasPoint, peer, id| {
                let d = target - center;
                let angle = match side {
                    HandlePosition::Right => d.y.atan2(d.x),
                    HandlePosition::Left => d.y.atan2(-d.x),
                    HandlePosition::Top => d.x.atan2(-d.y),
                    HandlePosition::Bottom => d.x.atan2(d.y),
                };
                sides.entry(side).or_default().push((angle, peer, id));
            };
            for &id in self.node_route_edges.get(&node).into_iter().flatten() {
                let Some(fp) = self.edge_fingerprints.get(&id) else {
                    continue;
                };
                let Some((src, dst)) = fp.effective_source.zip(fp.effective_target) else {
                    continue;
                };
                if src == dst || (node != src && node != dst) {
                    continue;
                }
                let index = usize::from(node == dst);
                let key = ViewEdgeId::Authored(id);
                ratios.insert(key, (index, 0.5));
                if self.fan_out.policy == Off || self.suppresses(fp.kind) {
                    continue;
                }
                let temporary = route_override.filter(|&(edge, _)| edge == id);
                let route = temporary.map_or(fp.route, |(_, route)| route);
                let (anchor, peer) = if index == 0 {
                    (
                        effective_route_anchor(src, fp.source, fp.source_anchor),
                        ParallelAnchor::effective(dst, fp.target, fp.target_anchor),
                    )
                } else {
                    (
                        effective_route_anchor(dst, fp.target, fp.target_anchor),
                        ParallelAnchor::effective(src, fp.source, fp.source_anchor),
                    )
                };
                let Some(other) = rect(peer.node) else {
                    continue;
                };
                let Some(target) = other.center() else {
                    continue;
                };
                let fallback = [HandlePosition::Right, HandlePosition::Left][index];
                let Some(side) = anchor.centered_cardinal_side(bounds, target, fallback) else {
                    continue;
                };
                if index == 0
                    && fp.waypoints.is_empty()
                    && matches!(
                        route,
                        EdgeRoute::ForkSpine { .. } | EdgeRoute::OrganicTrunk { .. }
                    )
                {
                    let dst_anchor = effective_route_anchor(dst, fp.target, fp.target_anchor);
                    let port = dst_anchor
                        .port_id()
                        .and_then(|id| self.port_geometry_for_rect(id, dst, other))
                        .map(|p| p.anchor);
                    if let Some(start) = crate::handle_anchor_position(bounds, None, side)
                        && let Some(end) = resolve_anchor_position(
                            other,
                            dst_anchor,
                            bounds,
                            port,
                            fp.dst_port_side.unwrap_or(HandlePosition::Left),
                        )
                        && matches!(
                            authored_route(route, false, [anchor, dst_anchor], start, end),
                            EdgeRoute::ForkSpine { .. } | EdgeRoute::OrganicTrunk { .. }
                        )
                    {
                        continue;
                    }
                }
                if temporary.is_none()
                    && self.derived_routes.contains_key(&id)
                    && let Some(mut ep) = self.resting_route_endpoints(fp)
                {
                    (ep.src_rect, ep.dst_rect) = if index == 0 {
                        (bounds, other)
                    } else {
                        (other, bounds)
                    };
                    if self
                        .active_derived_route(
                            id,
                            ep,
                            !fp.waypoints.is_empty() || fp.route.center().is_some(),
                        )
                        .is_some()
                    {
                        continue;
                    }
                }
                add(side, target, FanPeer::Authored(peer), key);
            }
            if self.derived_route().is_some() {
                for child in std::iter::once(node).chain(self.hierarchy_children(node).copied()) {
                    let Some(parent) = self.nodes.get(&child).and_then(|n| n.branch_parent) else {
                        continue;
                    };
                    let index = usize::from(child == node);
                    let key = ViewEdgeId::Structural(child);
                    ratios.insert(key, (index, 0.5));
                    if self.fan_out.policy == Off {
                        continue;
                    }
                    let peer = if index == 0 { child } else { parent };
                    let drag = branch_reconnect
                        .filter(|(id, _)| *id == child)
                        .map(|(_, pos)| pos);
                    if let Some(geometry) = self.branch_geometry(child, &rect, drag)
                        && let Some(side) = geometry.centered[index]
                        && let Some(target) = drag.or_else(|| rect(peer)?.center())
                    {
                        add(side, target, FanPeer::Structural(peer), key);
                    }
                }
            }
            if let SpreadPeers {
                corner_inset,
                preferred_spacing,
                max_span_ratio,
            } = self.fan_out.policy
            {
                let inset = if corner_inset.is_finite() {
                    corner_inset.clamp(0.0, 0.45)
                } else {
                    0.0
                };
                let span = (1.0 - 2.0 * inset)
                    .min(max_span_ratio.filter(|&r| r > 0. && r <= 1.).unwrap_or(1.));
                for (&side, entries) in sides.iter_mut() {
                    entries.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
                    let steps = entries
                        .windows(2)
                        .filter(|pair| pair[0].1 != pair[1].1)
                        .count();
                    if steps == 0 {
                        continue;
                    }
                    let len = match side {
                        HandlePosition::Left | HandlePosition::Right => bounds.size.height,
                        _ => bounds.size.width,
                    };
                    let step = (preferred_spacing.max(0.0) / len.max(1.0)).min(span / steps as f32);
                    let mut rank = 0;
                    let mut prev = entries[0].1;
                    for &(_, peer, id) in entries.iter() {
                        rank += usize::from(prev != peer);
                        prev = peer;
                        ratios.get_mut(&id).unwrap().1 =
                            0.5 + (rank as f32 - steps as f32 * 0.5) * step;
                    }
                }
            }
            for (id, (index, ratio)) in ratios.drain() {
                let old = self.fan_ratios(id);
                if (old[index] - ratio).abs() > 1e-5 {
                    changes.entry(id).or_insert(old)[index] = ratio;
                }
            }
        }
    }
    pub(crate) fn with_live_fan<R>(
        &self,
        active: &mut FxHashSet<EdgeId>,
        nodes: &super::LiveNodeRects,
        presentation: &crate::InteractionPresentation,
        f: impl FnOnce(
            &mut FxHashSet<EdgeId>,
            &mut FxHashSet<NodeId>,
            &FxHashMap<ViewEdgeId, [f32; 2]>,
        ) -> R,
    ) -> R {
        self.live_scratch.with(|live| {
            self.fan_scratch.with(|scratch| {
                live.affected.clear();
                if self.derived_route().is_some() {
                    self.collect_incident(nodes.keys().copied(), live);
                    live.affected
                        .extend(presentation.branch_reconnect.map(|(child, _)| child));
                }
                let branches = &mut live.affected;
                active.extend(presentation.bending_edge.map(|bend| bend.edge));
                scratch.nodes.clear();
                self.fan_deltas_into(
                    scratch,
                    active.iter().copied(),
                    branches,
                    |id| self.rect_at(id, Some(nodes)),
                    presentation.bending_edge.map(|b| (b.edge, b.route)),
                    presentation.branch_reconnect,
                );
                for &id in scratch.changes.keys() {
                    match id {
                        ViewEdgeId::Authored(edge) => {
                            active.insert(edge);
                        }
                        ViewEdgeId::Structural(child) => {
                            branches.insert(child);
                        }
                    }
                }
                f(active, branches, &scratch.changes)
            })
        })
    }
    pub(crate) fn edge_fan_delta(
        &self,
        edge: EdgeId,
        rect: impl Fn(NodeId) -> Option<CanvasRect>,
        route_override: Option<EdgeRoute>,
    ) -> Option<[f32; 2]> {
        #[cfg(test)]
        SINGLE_FAN_QUERIES.set(SINGLE_FAN_QUERIES.get() + 1);
        self.fan_scratch.with(|scratch| {
            scratch.nodes.clear();
            self.fan_deltas_into(
                scratch,
                [edge],
                &FxHashSet::default(),
                rect,
                route_override.map(|route| (edge, route)),
                None,
            );
            scratch.changes.get(&ViewEdgeId::Authored(edge)).copied()
        })
    }
}

impl CanvasView {
    pub(crate) fn incident_route_ids(
        &self,
        nodes: impl Iterator<Item = NodeId>,
    ) -> FxHashSet<EdgeId> {
        let mut out = FxHashSet::default();
        self.incident_route_ids_into(nodes, &mut out);
        out
    }
    pub(crate) fn incident_route_ids_into(
        &self,
        nodes: impl Iterator<Item = NodeId>,
        out: &mut FxHashSet<EdgeId>,
    ) {
        out.extend(nodes.flat_map(|id| {
            self.node_route_edges
                .get(&id)
                .into_iter()
                .flatten()
                .copied()
        }));
    }

    /// Borrows an exact route if it has been resolved since the last invalidation.
    #[must_use]
    pub fn edge_route(&self, edge: EdgeId) -> Option<&CachedEdgeRoute> {
        self.cached_edge_route(edge)
    }

    /// Inspects the exact cache without resolving an offscreen edge.
    #[must_use]
    pub fn cached_edge_route(&self, edge: EdgeId) -> Option<&CachedEdgeRoute> {
        self.routes
            .get(&edge)
            .filter(|_| !self.dirty_edges.pending.contains(&edge))
            .map(AsRef::as_ref)
    }

    /// Resolves a single resting route, including edges outside the viewport.
    pub fn resolve_edge_route<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        edge: EdgeId,
    ) -> Option<&CachedEdgeRoute> {
        self.resolve_dirty_edge_ids(source, [edge]);
        self.edge_route(edge)
    }

    /// Projects a world point onto the resting edge, using normalized arc length along its
    /// flattened source-to-target segments. Offscreen routes are resolved on demand.
    #[must_use]
    pub fn project_point_on_edge<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        edge: EdgeId,
        point: CanvasPoint,
    ) -> Option<crate::EdgePathProjection> {
        let facts = source.edge(edge)?;
        if self.last_sync
            == Some((
                source.document_key(),
                source.revisions().map(|rev| rev.spatial_key()),
            ))
            && let Some(route) = self.cached_edge_route(edge)
        {
            return route.flattened.project_point(point);
        }
        self.resolve_edge_with_route(source, &facts, facts.route)?
            .flattened
            .project_point(point)
    }

    /// Flushes any pending dirty edge routes immediately.
    pub fn refresh_routes<S: GraphSource + ?Sized>(&mut self, source: &S) {
        self.index_dirty_edges();
        let ids: Vec<_> = self.dirty_edges.bounds.keys().copied().collect();
        self.resolve_dirty_edge_ids(source, ids);
    }

    /// Returns `true` when `edge` is currently routed via a collapsed-ancestor proxy endpoint.
    #[must_use]
    pub fn is_edge_proxied(&self, edge: EdgeId) -> bool {
        self.edge_fingerprints.get(&edge).is_some_and(|fp| {
            !fp.hidden
                && (fp.effective_source != Some(fp.source)
                    || fp.effective_target != Some(fp.target))
        })
    }

    /// Resolves a live route for `edge` using an ephemeral `route_override` (e.g. while dragging
    /// a bend handle).
    #[must_use]
    pub fn resolve_edge_with_route<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        edge: &EdgeFacts<'_>,
        route_override: EdgeRoute,
    ) -> Option<CachedEdgeRoute> {
        let rect = |id| self.node_rect(source, id);
        let (mode, fan) = if route_override == edge.route {
            (RouteMode::AllowDerived, None)
        } else {
            (
                RouteMode::Authored,
                self.edge_fan_delta(edge.id, rect, Some(route_override)),
            )
        };
        self.resolve_edge_live(
            source,
            edge,
            Some(route_override),
            mode,
            rect,
            |_| None,
            fan.unwrap_or_else(|| self.fan_ratios(ViewEdgeId::Authored(edge.id))),
            None,
        )
    }

    pub(crate) fn resolve_bend_preview_into<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        edge: &EdgeFacts<'_>,
        route: EdgeRoute,
        scratch: &mut Option<CachedEdgeRoute>,
    ) -> Option<CanvasPoint> {
        let resolved = self.resolve_edge_live(
            source,
            edge,
            Some(route),
            RouteMode::Authored,
            |id| self.node_rect(source, id),
            |_| None,
            self.fan_ratios(ViewEdgeId::Authored(edge.id)),
            scratch.take(),
        );
        let midpoint = resolved.as_ref().map(|r| r.geometry_midpoint);
        if resolved.is_some() {
            *scratch = resolved;
        }
        midpoint
    }

    /// Resolves a route for `edge` with arbitrary per-node live rectangle overrides (supporting
    /// simultaneous node drags, live resize previews, and `LayoutAnimator` visual interpolation).
    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn resolve_edge_live<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        edge: &EdgeFacts<'_>,
        route_override: Option<EdgeRoute>,
        mode: RouteMode,
        rect_for_node: impl Fn(NodeId) -> Option<CanvasRect>,
        delta_for_node: impl Fn(NodeId) -> Option<CanvasPoint>,
        ratios: [f32; 2],
        reusable: Option<CachedEdgeRoute>,
    ) -> Option<CachedEdgeRoute> {
        let resolved = self.resolve_effective_edge_endpoints(edge)?;
        self.resolve_edge_at(
            source,
            edge,
            resolved,
            route_override,
            mode,
            rect_for_node,
            delta_for_node,
            ratios,
            reusable,
        )
    }
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn resolve_edge_at<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        edge: &EdgeFacts<'_>,
        (eff_src, eff_dst): (NodeId, NodeId),
        route_override: Option<EdgeRoute>,
        mode: RouteMode,
        rect_for_node: impl Fn(NodeId) -> Option<CanvasRect>,
        delta_for_node: impl Fn(NodeId) -> Option<CanvasPoint>,
        ratios: [f32; 2],
        reusable: Option<CachedEdgeRoute>,
    ) -> Option<CachedEdgeRoute> {
        let proxied = eff_src != edge.source || eff_dst != edge.target;

        let src_rect = rect_for_node(eff_src)?;
        let dst_rect = rect_for_node(eff_dst)?;

        let src_anchor_spec = effective_route_anchor(eff_src, edge.source, edge.source_anchor);
        let dst_anchor_spec = effective_route_anchor(eff_dst, edge.target, edge.target_anchor);

        let src_port = src_anchor_spec
            .port_id()
            .and_then(|pid| self.port_geometry_for_rect(pid, eff_src, src_rect));
        let dst_port = dst_anchor_spec
            .port_id()
            .and_then(|pid| self.port_geometry_for_rect(pid, eff_dst, dst_rect));

        let src_fallback = src_anchor_spec
            .port_id()
            .and_then(|pid| source.port(pid))
            .map_or(HandlePosition::Right, |p| p.resolved_side());
        let dst_fallback = dst_anchor_spec
            .port_id()
            .and_then(|pid| source.port(pid))
            .map_or(HandlePosition::Left, |p| p.resolved_side());

        let mut src_ep = resolve_anchor_position(
            src_rect,
            src_anchor_spec,
            dst_rect,
            src_port.map(|port| port.anchor),
            src_fallback,
        )?;
        let mut dst_ep = resolve_anchor_position(
            dst_rect,
            dst_anchor_spec,
            src_rect,
            dst_port.map(|port| port.anchor),
            dst_fallback,
        )?;

        let mut route = route_override.unwrap_or(edge.route);
        let translation = shared_edge_translation(edge, delta_for_node);
        if route_override.is_none()
            && let Some(delta) = translation
            && let Some(center) = route
                .center()
                .map(|point| point + delta)
                .filter(|p| p.is_finite())
        {
            route = route.with_center(Some(center));
        }

        let rank = self
            .parallel_ranks
            .get(&edge.id)
            .copied()
            .unwrap_or_default();
        let spacing = f64::from(self.parallel_edge_spacing);
        let derived = if mode == RouteMode::AllowDerived
            && self
                .last_sync
                .is_some_and(|(doc, _)| doc == source.document_key())
        {
            self.active_derived_route(
                edge.id,
                RouteEndpoints {
                    src_node: eff_src,
                    dst_node: eff_dst,
                    src_rect,
                    dst_rect,
                    src_anchor: src_anchor_spec,
                    dst_anchor: dst_anchor_spec,
                    src_port_offset: relative_port_offset(
                        src_anchor_spec,
                        src_rect,
                        src_port,
                        src_fallback,
                    ),
                    dst_port_offset: relative_port_offset(
                        dst_anchor_spec,
                        dst_rect,
                        dst_port,
                        dst_fallback,
                    ),
                    route,
                },
                !edge.waypoints.is_empty() || route.center().is_some(),
            )
        } else {
            None
        };
        if derived.is_none() {
            route = authored_route(
                route,
                !edge.waypoints.is_empty(),
                [src_anchor_spec, dst_anchor_spec],
                src_ep,
                dst_ep,
            );
            for (ep, bounds, ratio) in [
                (&mut src_ep, src_rect, ratios[0]),
                (&mut dst_ep, dst_rect, ratios[1]),
            ] {
                if ratio != 0.5 {
                    ep.point = bounds.side_anchor(ep.position, ratio)?;
                }
            }
        }
        let endpoints = EdgePosition {
            source: src_ep,
            target: dst_ep,
        };
        let (waypoints, delta, lane): (&[CanvasPoint], _, _) = if mode == RouteMode::StraightPreview
        {
            (&[], None, 0.)
        } else if let Some((derived, delta)) = derived {
            route = EdgeRoute::polyline_rounded(derived.border_radius);
            (&derived.waypoints, Some(delta), 0.)
        } else {
            let spacing = if matches!(route, EdgeRoute::Arc { .. }) && edge.waypoints.is_empty() {
                let dx = f64::from(dst_ep.point.x) - f64::from(src_ep.point.x);
                let dy = f64::from(dst_ep.point.y) - f64::from(src_ep.point.y);
                spacing.min(1.5 * dx.hypot(dy))
            } else {
                spacing
            };
            (&edge.waypoints, translation, rank * spacing)
        };
        let (path, flat, curves, mut extra) = reusable
            .map(|old| (old.path, old.flattened, old.curves, old.label_anchors.extra))
            .unwrap_or_else(|| {
                (
                    crate::EdgePath::empty(),
                    Default::default(),
                    Default::default(),
                    Vec::new(),
                )
            });
        extra.clear();
        let (mut path, trunk_segment) = if matches!(route, EdgeRoute::OrganicTrunk { .. })
            && waypoints.is_empty()
        {
            let mut path = path;
            let part = crate::routing::refill_organic(&mut path, route, endpoints, lane as f32)?;
            (path, Some(part))
        } else if let EdgeRoute::ForkSpine {
            spine_offset,
            border_radius,
        } = route
            && waypoints.is_empty()
        {
            let split =
                crate::routing::refill_fork(src_ep, dst_ep, spine_offset, border_radius, path)?;
            (split.branch_path, split.trunk_segment)
        } else {
            (
                crate::routing::refill_route(path, route, endpoints, waypoints, delta, lane)?,
                None,
            )
        };
        let (flattened, curves) =
            crate::routing::refill_flattened_into(&path.commands, Default::default(), flat, curves)
                .ok()?;
        if matches!(route,EdgeRoute::Polyline{border_radius} if border_radius>0.) {
            path.recenter_rounded(&flattened, src_ep.point)?;
        }
        let geometry_midpoint = path.label.point;
        let tangent = if matches!(route, EdgeRoute::Arc { .. }) && waypoints.is_empty() {
            crate::routing::unit_tangent(src_ep.point, dst_ep.point)
                .unwrap_or(CanvasPoint::new(1.0, 0.0))
        } else {
            crate::routing::label_tangent(&flattened, geometry_midpoint)
        };
        let midpoint = EdgePathSample {
            point: geometry_midpoint,
            tangent,
        };
        let mut resolve_labels = |prefix: Option<&mut Vec<f64>>| {
            let mut lengths = prefix.map(|p| PathLengths::build(&path, &flattened, Some(p)));
            let mut sample_at = |progress| {
                lengths
                    .get_or_insert_with(|| PathLengths::new(&path, &flattened))
                    .sample(progress)
                    .ok()
            };
            let auto = self
                .auto_label_progress
                .get(&edge.id)
                .filter(|_| {
                    edge.label.as_deref().is_some_and(|label| !label.is_empty())
                        || !edge.extra_labels.is_empty()
                })
                .and_then(|&canonical_t| {
                    let local_t = if eff_src <= eff_dst {
                        canonical_t
                    } else {
                        1.0 - canonical_t
                    };
                    sample_at(local_t)
                })
                .unwrap_or(midpoint);
            let mut resolve = |placement: EdgeLabelPlacement| {
                let mut anchor = auto;
                match placement {
                    EdgeLabelPlacement::AlongPath {
                        progress,
                        normal_offset,
                        tangent_offset,
                    } if placement.is_valid() => {
                        if let Some(sample) = sample_at(progress) {
                            let tangent = sample.tangent;
                            let normal = CanvasPoint::new(-tangent.y, tangent.x);
                            anchor.point = sample.point
                                + tangent.scale(tangent_offset)
                                + normal.scale(normal_offset);
                            anchor.tangent = tangent;
                        }
                    }
                    EdgeLabelPlacement::CanvasPoint(point) => {
                        anchor.point = point + translation.unwrap_or_default();
                    }
                    _ => {}
                }
                if anchor.point.is_finite() {
                    anchor
                } else {
                    auto
                }
            };
            let mut primary_anchor = resolve(edge.label_placement);
            if edge.label_placement.is_auto()
                && let Some((derived, delta)) = derived
                && let Some(center) = derived.label_center
            {
                primary_anchor.point = center + delta;
            }
            extra.extend(edge.extra_labels.iter().map(|l| resolve(l.placement)));
            primary_anchor
        };
        let multiple = std::iter::once(edge.label_placement)
            .chain(edge.extra_labels.iter().map(|label| label.placement))
            .filter(|p| matches!(p, EdgeLabelPlacement::AlongPath { .. }))
            .nth(1)
            .is_some();
        let primary_anchor = if multiple && flattened.segments.len() > 1 {
            self.dirty_edges
                .label_prefix
                .with(|prefix| resolve_labels(Some(prefix)))
        } else {
            resolve_labels(None)
        };
        let label_anchors = super::LabelAnchors {
            primary: primary_anchor,
            extra,
        };
        path.label.point = label_anchors[0].point;
        let mut bounds = flattened
            .conservative_bounds
            .or_else(|| path.conservative_bounds())?;

        if let Some(stem) = trunk_segment.and_then(crate::SharedTrunkPart::bounds) {
            bounds = bounds.union(stem).unwrap_or(bounds);
        }

        if let Some((derived, delta)) = derived {
            for point in derived.points() {
                bounds = bounds.union(CanvasRect::from_points(point + delta, point + delta)?)?;
            }
        }

        // Include displaced labels in broad-phase queries only. The segments stay unchanged.
        for anchor in label_anchors.iter() {
            if let Some(label) = CanvasRect::from_points(anchor.point, anchor.point)
                .and_then(|rect| rect.expand(1.0))
            {
                bounds = bounds.union(label).unwrap_or(bounds);
            }
        }
        Some(CachedEdgeRoute {
            geometry_midpoint,
            geometry_tangent: tangent,
            label_anchors,
            trunk_segment,
            edge: edge.id,
            effective_source: eff_src,
            effective_target: eff_dst,
            proxied,
            endpoints,
            path,
            flattened,
            curves,
            derived: derived.is_some(),
            bounds,
            interaction_width: edge
                .interaction_width
                .unwrap_or(DEFAULT_EDGE_INTERACTION_WIDTH),
        })
    }

    /// Computes a live edge route when a nonzero `delta` translates an effective endpoint
    /// or translates both document endpoints of an edge with persisted bends or a canvas label.
    #[must_use]
    pub fn resolve_edge_if_moved<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        edge: &EdgeFacts<'_>,
        moving_nodes: &BTreeSet<NodeId>,
        delta: CanvasPoint,
    ) -> Option<CachedEdgeRoute> {
        if moving_nodes.is_empty() || (delta.x == 0.0 && delta.y == 0.0) || edge.hidden {
            return None;
        }
        let (eff_src, eff_dst) = self.resolve_effective_edge_endpoints(edge)?;
        let translation = |node| moving_nodes.contains(&node).then_some(delta);
        let rect = |nid| {
            let rect = self.node_rect(source, nid)?;
            if moving_nodes.contains(&nid) {
                rect.translated(delta)
            } else {
                Some(rect)
            }
        };
        let fan = self.edge_fan_delta(edge.id, rect, None);
        if !moving_nodes.contains(&eff_src)
            && !moving_nodes.contains(&eff_dst)
            && fan.is_none()
            && shared_edge_translation(edge, translation).is_none()
        {
            return None;
        }
        self.resolve_edge_at(
            source,
            edge,
            (eff_src, eff_dst),
            None,
            RouteMode::AllowDerived,
            rect,
            translation,
            fan.unwrap_or_else(|| self.fan_ratios(ViewEdgeId::Authored(edge.id))),
            None,
        )
    }

    fn coarse_edge_bounds(&self, id: EdgeId, fp: &EdgeRouteFingerprint) -> Option<CanvasRect> {
        self.route_envelope(id, fp, None, None)
    }

    /// Synchronized route facts suffice for the broad phase. Absolute bends
    /// and labels follow a shared translation of the document endpoints.
    pub(crate) fn live_route_envelope(
        &self,
        id: EdgeId,
        nodes: &super::LiveNodeRects,
        translation: impl Fn(NodeId) -> Option<CanvasPoint>,
    ) -> Option<CanvasRect> {
        let fp = self.edge_fingerprints.get(&id)?;

        let absolute = has_bends_or_canvas_label(fp.route, &fp.waypoints, fp.label_placement)
            || fp
                .extra_placements
                .iter()
                .any(|p| matches!(p, EdgeLabelPlacement::CanvasPoint(_)));
        let delta = if absolute {
            shared_translation(fp.source, fp.target, translation)
        } else {
            None
        };
        self.route_envelope(id, fp, Some(nodes), delta)
    }

    // Use the same control-hull bounds as dirty indexing. A failed union,
    // projection or translation means the caller must run the exact solver.
    fn route_envelope(
        &self,
        id: EdgeId,
        fp: &EdgeRouteFingerprint,
        live: Option<&super::LiveNodeRects>,
        translation: Option<CanvasPoint>,
    ) -> Option<CanvasRect> {
        if !fp.route.is_valid()
            || !fp.source_anchor.is_valid()
            || !fp.target_anchor.is_valid()
            || fp
                .interaction_width
                .is_some_and(|w| !w.is_finite() || w < 0.)
        {
            return None;
        }
        let src = fp.effective_source?;
        let dst = fp.effective_target?;
        let rect = |id| {
            live.and_then(|m| m.get(&id))
                .copied()
                .unwrap_or_else(|| self.nodes.get(&id).map(|n| n.rect))
        };
        let src_rect = rect(src)?;
        let dst_rect = rect(dst)?;
        let mut bounds = src_rect.union(dst_rect)?;
        let point_rect = |point| CanvasRect::from_points(point, point);
        // A measured port can be arbitrarily far outside the node. Proxy
        // endpoints instead use a floating anchor on the proxy rectangle.
        for (node, original, anchor, rect) in [
            (src, fp.source, fp.source_anchor, src_rect),
            (dst, fp.target, fp.target_anchor, dst_rect),
        ] {
            if node == original
                && let Some(port) = anchor
                    .port_id()
                    .and_then(|id| self.port_geometry_for_rect(id, node, rect))
            {
                bounds = bounds.union(point_rect(port.anchor.point)?)?;
            }
        }
        let rank = self.parallel_ranks.get(&id).copied().unwrap_or_default();
        let lane = (rank.abs() * f64::from(self.parallel_edge_spacing)) as f32;
        for point in fp.waypoints.iter().copied().chain(fp.route.center()) {
            bounds = bounds.union(point_rect(point + translation.unwrap_or_default())?)?;
        }
        let corridor = if live.is_some() && self.derived_routes.contains_key(&id) {
            let src_anchor = effective_route_anchor(src, fp.source, fp.source_anchor);
            let dst_anchor = effective_route_anchor(dst, fp.target, fp.target_anchor);
            let offset = |anchor: EdgeAnchor, node, rect, fallback| {
                relative_port_offset(
                    anchor,
                    rect,
                    anchor
                        .port_id()
                        .and_then(|pid| self.port_geometry_for_rect(pid, node, rect)),
                    fallback,
                )
            };
            self.active_derived_route(
                id,
                RouteEndpoints {
                    src_node: src,
                    dst_node: dst,
                    src_rect,
                    dst_rect,
                    src_anchor,
                    dst_anchor,
                    src_port_offset: offset(
                        src_anchor,
                        src,
                        src_rect,
                        fp.src_port_side.unwrap_or(HandlePosition::Right),
                    ),
                    dst_port_offset: offset(
                        dst_anchor,
                        dst,
                        dst_rect,
                        fp.dst_port_side.unwrap_or(HandlePosition::Left),
                    ),
                    route: fp.route,
                },
                !fp.waypoints.is_empty() || fp.route.center().is_some(),
            )
        } else {
            self.active_resting_derived_route(id, fp)
        };
        let reach = if let Some((derived, delta)) = corridor {
            for point in derived.points() {
                bounds = bounds.union(point_rect(point + delta)?)?;
            }
            0.0
        } else {
            let margin = route_bounding_margin(fp.route, !fp.waypoints.is_empty(), bounds, lane);
            // A changed endpoint normal can turn a fork into a direct curve.
            if fp.waypoints.is_empty() && matches!(fp.route, EdgeRoute::ForkSpine { .. }) {
                margin.max(route_bounding_margin(
                    EdgeRoute::mindmap_branch(),
                    false,
                    bounds,
                    lane,
                ))
            } else {
                margin
            }
        };
        let mut displacement = 0.0_f32;
        for &placement in std::iter::once(&fp.label_placement).chain(&fp.extra_placements) {
            if !placement.is_valid() {
                return None;
            }
            match placement {
                EdgeLabelPlacement::Auto => {}
                EdgeLabelPlacement::CanvasPoint(point) => {
                    bounds = bounds.union(point_rect(point + translation.unwrap_or_default())?)?;
                }
                EdgeLabelPlacement::AlongPath {
                    normal_offset,
                    tangent_offset,
                    ..
                } => {
                    displacement = displacement.max(normal_offset.abs() + tangent_offset.abs());
                }
            }
        }
        // Exact bounds include a one-unit box around each label. Leave room for
        // f32 rounding in control interpolation, lane shifts and rectangle sums.
        let margin = reach + displacement + 1.0 + edge_query_width(fp.interaction_width) * 0.5;
        let scale = bounds
            .left()
            .abs()
            .max(bounds.top().abs())
            .max(bounds.size.width)
            .max(bounds.size.height)
            .max(margin);
        bounds.expand(margin + scale * (64.0 * f32::EPSILON))
    }

    pub(crate) fn route_is_dirty(&self, id: EdgeId) -> bool {
        self.dirty_edges.bounds.contains_key(&id) || self.unbounded_dirty_edges.contains(&id)
    }

    pub(crate) fn is_edge_dirty(&self, id: EdgeId) -> bool {
        self.dirty_edges.pending.contains(&id) || self.route_is_dirty(id)
    }

    pub(crate) fn straight_preview(
        &self,
        source: &(impl GraphSource + ?Sized),
        edge: &EdgeFacts<'_>,
        rect: impl Fn(NodeId) -> Option<CanvasRect>,
        fan: Option<[f32; 2]>,
        old: Option<CachedEdgeRoute>,
    ) -> Option<CachedEdgeRoute> {
        self.resolve_edge_live(
            source,
            edge,
            Some(EdgeRoute::Straight),
            RouteMode::StraightPreview,
            rect,
            |_| None,
            fan.unwrap_or_else(|| self.fan_ratios(ViewEdgeId::Authored(edge.id))),
            old,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn frame_edge_query(
        &mut self,
        source: &(impl GraphSource + ?Sized),
        line: CanvasRect,
        labels: CanvasRect,
        include_empty: bool,
        dragged_label: Option<EdgeId>,
        live: &mut super::LiveEdgeRoutes,
        buffers: (Vec<EdgeId>, Vec<EdgeId>),
        budget: &mut FrameRouteBudget,
    ) -> (Vec<EdgeId>, Vec<EdgeId>) {
        self.index_dirty_edges();
        // Live edges claimed their share after culling. Warm their resting cache once.
        for id in budget.pending.drain(..) {
            self.dirty_edges.bounds.remove(&id);
            self.unbounded_dirty_edges.remove(&id);
            self.cache_exact_route(source, id);
        }
        let (mut visible, mut extra) = buffers;
        visible.clear();
        extra.clear();
        // Keep live animating/dragging routes resolved by refill_live untouched.
        visible.extend(
            live.ready
                .iter()
                .filter_map(|(&id, r)| r.is_some().then_some(id)),
        );
        // Unbounded routes have no index cells until their first exact solve.
        if budget.remaining.is_none() {
            self.resolve_dirty_edge_ids(source, std::iter::empty());
        } else {
            budget
                .pending
                .extend(self.unbounded_dirty_edges.iter().copied());
            while let Some(id) = budget.pending.pop() {
                if !live.contains_key(&id) {
                    self.resolve_frame_route(source, id, live, budget);
                    if let Some(Some(route)) = live.ready.get(&id) {
                        if route.bounds.intersects(line) {
                            visible.push(id);
                        } else if (self.has_label_slot(id, 0, include_empty)
                            || self.has_label_slot(id, 1, false))
                            && route.bounds.intersects(labels)
                        {
                            extra.push(id);
                        }
                    }
                }
            }
        }
        let mut scratch = std::mem::take(&mut self.edge_scratch);
        let ids = self
            .edge_index
            .query_rect_into_with_scratch(labels.union(line).unwrap_or(labels), &mut scratch);
        for &id in ids {
            if live.contains_key(&id) {
                continue;
            }
            let has_label =
                self.has_label_slot(id, 0, include_empty) || self.has_label_slot(id, 1, false);
            if self
                .dirty_edges
                .bounds
                .get(&id)
                .is_some_and(|b| b.intersects(line) || (has_label && b.intersects(labels)))
            {
                self.resolve_frame_route(source, id, live, budget);
            }
            if let Some(route) = live
                .ready
                .get(&id)
                .map_or_else(|| self.edge_route(id), Option::as_ref)
            {
                if route.bounds.intersects(line) {
                    visible.push(id);
                } else if has_label && route.bounds.intersects(labels) {
                    extra.push(id);
                }
            }
        }
        self.edge_scratch = scratch;
        // The dragged label can be visible even when its entire route misses both queries.
        // Reuse any live preview and charge only a still-unresolved route.
        if let Some(id) = dragged_label
            && !visible.contains(&id)
            && !extra.contains(&id)
            && source
                .edge(id)
                .is_some_and(|edge| self.scene_endpoints(&edge).is_some())
        {
            if !live.contains_key(&id) && self.route_is_dirty(id) {
                self.resolve_frame_route(source, id, live, budget);
            }
            extra.push(id);
        }
        if budget.remaining.is_none()
            && !self.selection.edges.is_empty()
            && !self.dirty_edges.bounds.is_empty()
            && self
                .selection
                .edges
                .iter()
                .any(|id| !live.contains_key(id) && self.dirty_edges.bounds.contains_key(id))
        {
            let selected: Vec<_> = self
                .selection
                .edges
                .iter()
                .copied()
                .filter(|id| !live.contains_key(id) && self.dirty_edges.bounds.contains_key(id))
                .collect();
            self.resolve_dirty_edge_ids(source, selected);
        }
        if budget.remaining.is_none() {
            self.resolve_dirty_edge_ids(
                source,
                live.ready
                    .iter()
                    .filter_map(|(&id, r)| r.is_some().then_some(id)),
            );
        }
        visible.sort_unstable();
        extra.sort_unstable();
        (visible, extra)
    }

    fn resolve_frame_route(
        &mut self,
        source: &(impl GraphSource + ?Sized),
        id: EdgeId,
        live: &mut super::LiveEdgeRoutes,
        budget: &mut FrameRouteBudget,
    ) {
        if budget.claim() {
            self.dirty_edges.bounds.remove(&id);
            self.unbounded_dirty_edges.remove(&id);
            self.cache_exact_route(source, id);
        } else {
            // Keep coarse bounds and the dirty bit. Paint and pick the same transient segment.
            let preview = source.edge(id).and_then(|edge| {
                self.straight_preview(
                    source,
                    &edge,
                    |node| self.node_rect(source, node),
                    None,
                    budget.spare.pop(),
                )
            });
            live.ready.insert(id, preview);
        }
    }

    pub(crate) fn max_interaction_width(&self) -> f32 {
        self.max_edge_interaction_width
    }

    pub(crate) fn index_dirty_edges(&mut self) {
        if self.dirty_edges.pending.is_empty()
            && self.fan_out.pending.is_empty()
            && self.fan_out.branches.is_empty()
        {
            return;
        }
        if self.prune_stale_derived_routes() {
            self.touch_scene();
        }
        // Projection and stamp validity are final. Solve both endpoint families before
        // publishing any exact branch or reindexing a lazy authored route.
        let storage = std::mem::take(&mut self.fan_scratch);
        storage.with(|scratch| {
            std::mem::swap(&mut scratch.nodes, &mut self.fan_out.pending);
            self.fan_deltas_into(
                scratch,
                self.dirty_edges.pending.iter().copied(),
                &self.fan_out.branches,
                |id| self.rect_at(id, None),
                None,
                None,
            );
            scratch.nodes.clear();
            std::mem::swap(&mut scratch.nodes, &mut self.fan_out.pending);
            for (id, ratios) in scratch.changes.drain() {
                if ratios == [0.5; 2] {
                    self.fan_out.ratios.remove(&id);
                } else {
                    self.fan_out.ratios.insert(id, ratios);
                }
                match id {
                    ViewEdgeId::Authored(edge) => self.dirty_edges.insert(edge),
                    ViewEdgeId::Structural(child) => {
                        self.fan_out.branches.insert(child);
                    }
                }
            }
        });
        self.fan_scratch = storage;
        let mut branches = std::mem::take(&mut self.fan_out.branches);
        for child in branches.drain() {
            self.refresh_structural(child);
            if self.structural_route(child).is_none() {
                self.fan_out.ratios.remove(&ViewEdgeId::Structural(child));
            }
        }
        self.fan_out.branches = branches;
        for id in std::mem::take(&mut self.dirty_edges.pending) {
            self.routes.remove(&id);
            self.unbounded_dirty_edges.remove(&id);
            let fingerprint = self.edge_fingerprints.get(&id);
            if let Some(bounds) = fingerprint.and_then(|fp| self.coarse_edge_bounds(id, fp)) {
                self.edge_index.upsert(id, bounds);
                self.dirty_edges.bounds.insert(id, bounds);
            } else {
                self.edge_index.remove(id);
                self.dirty_edges.bounds.remove(&id);
                if fingerprint.is_none_or(|fp| !fp.hidden) {
                    self.unbounded_dirty_edges.insert(id);
                }
            }
        }
    }

    pub(crate) fn resolve_dirty_edges_in_rect<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        query_rect: CanvasRect,
    ) {
        self.index_dirty_edges();
        if self.dirty_edges.bounds.is_empty() && self.unbounded_dirty_edges.is_empty() {
            return;
        }
        let mut scratch = std::mem::take(&mut self.edge_scratch);
        self.edge_index
            .query_rect_into_with_scratch(query_rect, &mut scratch);
        let ids = &mut scratch.keys;
        // The hierarchical index reports cells, not individual AABB intersections.
        ids.retain(|id| {
            self.dirty_edges
                .bounds
                .get(id)
                .is_some_and(|b| b.intersects(query_rect))
        });
        self.resolve_dirty_edge_ids(source, ids.iter().copied());
        self.edge_scratch = scratch;
    }

    pub(crate) fn resolve_dirty_edge_ids<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        ids: impl IntoIterator<Item = EdgeId>,
    ) {
        self.index_dirty_edges();
        // Invalidation already stamped the scene. Cache fills must preserve
        // both the Phase A candidate set and any outstanding hit plan.
        for id in std::mem::take(&mut self.unbounded_dirty_edges) {
            self.cache_exact_route(source, id);
        }
        for id in ids {
            if self.dirty_edges.bounds.remove(&id).is_some() {
                self.cache_exact_route(source, id);
            }
        }
    }

    fn cache_exact_route<S: GraphSource + ?Sized>(&mut self, source: &S, id: EdgeId) {
        self.dirty_resolutions = self.dirty_resolutions.wrapping_add(1);
        if let Some(edge) = source.edge(id)
            && let Some(route) = self.resolve_edge_with_route(source, &edge, edge.route)
        {
            let padded = route
                .bounds
                .expand(route.interaction_width * 0.5)
                .filter(|padded| padded.contains_rect(route.bounds))
                .unwrap_or(route.bounds);
            self.edge_index.upsert(id, padded);
            self.routes.insert(id, route.into());
        } else {
            self.edge_index.remove(id);
        }
    }

    pub(crate) fn scene_endpoints(&self, edge: &EdgeFacts<'_>) -> Option<(NodeId, NodeId)> {
        if edge.hidden || self.suppresses(edge.kind) {
            return None;
        }
        if let Some(fp) = self.edge_fingerprints.get(&edge.id)
            && fp.source == edge.source
            && fp.target == edge.target
        {
            return fp.effective_source.zip(fp.effective_target);
        }
        self.resolve_effective_edge_endpoints(edge)
    }

    pub(crate) fn resolve_effective_edge_endpoints(
        &self,
        edge: &EdgeFacts<'_>,
    ) -> Option<(NodeId, NodeId)> {
        if edge.hidden || self.suppresses(edge.kind) {
            return None;
        }
        self.project_endpoints(edge.source, edge.target)
    }

    fn project_endpoints(&self, source: NodeId, target: NodeId) -> Option<(NodeId, NodeId)> {
        let eff_src = self.visible_endpoint_or_proxy(source)?;
        let eff_dst = self.visible_endpoint_or_proxy(target)?;
        let proxied = eff_src != source || eff_dst != target;
        (!(proxied && eff_src == eff_dst)).then_some((eff_src, eff_dst))
    }

    pub(super) fn edge_fingerprint<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        edge: &EdgeFacts<'_>,
    ) -> EdgeRouteFingerprint {
        let endpoints = self.resolve_effective_edge_endpoints(edge);
        let port_side = |anchor: EdgeAnchor| {
            anchor
                .port_id()
                .and_then(|id| source.port(id))
                .map(|port| port.resolved_side())
        };
        EdgeRouteFingerprint {
            kind: edge.kind,
            source: edge.source,
            target: edge.target,
            effective_source: endpoints.map(|(src, _)| src),
            effective_target: endpoints.map(|(_, dst)| dst),
            source_anchor: edge.source_anchor,
            target_anchor: edge.target_anchor,
            route: edge.route,
            label_placement: edge.label_placement,
            primary_label: edge.label.as_deref().is_some_and(|label| !label.is_empty()),
            extra_placements: edge.extra_labels.iter().map(|l| l.placement).collect(),
            waypoints: edge.waypoints.to_vec(),
            interaction_width: edge.interaction_width,
            hidden: endpoints.is_none(),
            document_hidden: edge.hidden,
            src_port_side: port_side(edge.source_anchor),
            dst_port_side: port_side(edge.target_anchor),
        }
    }

    pub(super) fn update_edge_projection(
        &mut self,
        edge: &EdgeFacts<'_>,
        endpoints: Option<(NodeId, NodeId)>,
        changed: &mut FxHashSet<ParallelPair>,
    ) {
        let previous = self
            .edge_fingerprints
            .get(&edge.id)
            .map(|fp| (fp.source, fp.target));
        if previous != Some((edge.source, edge.target)) {
            self.remove_document_incidence(edge.id);
            self.node_document_edges
                .entry(edge.source)
                .or_default()
                .insert(edge.id);
            if edge.target != edge.source {
                self.node_document_edges
                    .entry(edge.target)
                    .or_default()
                    .insert(edge.id);
            }
        }
        let pair = endpoints.map(|(src, dst)| {
            parallel_pair(
                src,
                dst,
                edge.source,
                edge.target,
                edge.source_anchor,
                edge.target_anchor,
            )
        });
        let next_nodes = projection_nodes(
            endpoints,
            [edge.source, edge.target],
            has_bends_or_canvas_label(edge.route, &edge.waypoints, edge.label_placement)
                || edge.has_absolute_extra_label(),
        );
        if let (Some(pair), Some((src, _)), Some(previous)) =
            (pair, endpoints, self.edge_fingerprints.get(&edge.id))
        {
            let source = ParallelAnchor::effective(src, edge.source, edge.source_anchor);
            if previous.rank_key(pair)
                != ParallelRankKey::new(pair, source, edge.route, &edge.waypoints)
            {
                changed.insert(pair);
            }
        }
        self.update_edge_pair(edge.id, pair, changed);
        self.update_route_nodes(edge.id, next_nodes);
    }

    // Connector mode can change without a new source revision. Keep authored
    // mirrors in document incidence and reproject them from synchronized facts.
    pub(super) fn reproject_structural_edges(&mut self) {
        let mut changed = FxHashSet::default();
        let ids: Vec<_> = self
            .edge_fingerprints
            .iter()
            .filter_map(|(&id, fp)| {
                (fp.kind == crate::EdgeKind::Structural && !fp.document_hidden).then_some(id)
            })
            .collect();
        for id in ids {
            let fp = &self.edge_fingerprints[&id];
            let endpoints = if self.suppresses(fp.kind) {
                None
            } else {
                self.project_endpoints(fp.source, fp.target)
            };
            if endpoints == fp.effective_source.zip(fp.effective_target) {
                continue;
            }
            let nodes = fp.projection_nodes(endpoints);
            let pair = endpoints.map(|(src, dst)| {
                parallel_pair(
                    src,
                    dst,
                    fp.source,
                    fp.target,
                    fp.source_anchor,
                    fp.target_anchor,
                )
            });
            self.update_edge_pair(id, pair, &mut changed);
            self.update_route_nodes(id, nodes);
            let fp = self.edge_fingerprints.get_mut(&id).unwrap();
            fp.effective_source = endpoints.map(|p| p.0);
            fp.effective_target = endpoints.map(|p| p.1);
            fp.hidden = endpoints.is_none();
            self.dirty_edges.insert(id);
        }
        self.invalidate_parallel_routes(changed);
    }

    fn update_route_nodes(&mut self, edge: EdgeId, next_nodes: [Option<NodeId>; 4]) {
        let previous = self.edge_fingerprints.get(&edge).map_or([None; 4], |fp| {
            fp.projection_nodes(fp.effective_source.zip(fp.effective_target))
        });
        if previous == next_nodes {
            return;
        }
        if self.fan_out.policy != crate::SideAnchorFanOutPolicy::Off {
            self.fan_out.pending.extend(previous.into_iter().flatten());
            self.fan_out
                .pending
                .extend(next_nodes.into_iter().flatten());
            self.fan_out.ratios.remove(&ViewEdgeId::Authored(edge));
        }
        for node in previous.into_iter().flatten() {
            if !next_nodes.contains(&Some(node))
                && let Some(edges) = self.node_route_edges.get_mut(&node)
            {
                edges.remove(&edge);
                if edges.is_empty() {
                    self.node_route_edges.remove(&node);
                }
            }
        }
        for node in next_nodes.into_iter().flatten() {
            if !previous.contains(&Some(node)) {
                self.node_route_edges.entry(node).or_default().insert(edge);
            }
        }
    }

    fn update_edge_pair(
        &mut self,
        id: EdgeId,
        next: Option<ParallelPair>,
        changed: &mut FxHashSet<ParallelPair>,
    ) {
        let previous = self.edge_pair_of.get(&id).copied();
        if previous == next {
            return;
        }
        if let Some(pair) = previous {
            self.remove_edge_from_pair(id, pair);
            changed.insert(pair);
        }
        if let Some(pair) = next {
            self.insert_edge_into_pair(id, pair);
            changed.insert(pair);
        }
    }

    fn remove_document_incidence(&mut self, id: EdgeId) {
        let Some(old) = self.edge_fingerprints.get(&id) else {
            return;
        };
        for node in [old.source, old.target] {
            if let Some(edges) = self.node_document_edges.get_mut(&node) {
                edges.remove(&id);
                if edges.is_empty() {
                    self.node_document_edges.remove(&node);
                }
            }
        }
    }

    pub(super) fn remove_synced_edge(&mut self, id: EdgeId, changed: &mut FxHashSet<ParallelPair>) {
        self.remove_document_incidence(id);
        self.update_edge_pair(id, None, changed);
        self.update_route_nodes(id, [None; 4]);
        self.routes.remove(&id);
        self.edge_fingerprints.remove(&id);
        self.derived_routes.remove(&id);
        self.external_derived_routes.remove(&id);
        for scope in self.projected_scopes.values_mut() {
            scope.derived_routes.remove(&id);
        }
        self.projected_scopes
            .retain(|_, s| !s.container_rects.is_empty() || !s.derived_routes.is_empty());
        self.edge_index.remove(id);
        self.dirty_edges.bounds.remove(&id);
        self.dirty_edges.pending.remove(&id);
        self.unbounded_dirty_edges.remove(&id);
        self.selection.edges.remove(&id);
    }

    pub(super) fn invalidate_parallel_routes(&mut self, changed: FxHashSet<ParallelPair>) {
        let label_pairs: FxHashSet<_> = changed
            .iter()
            .map(|pair| (pair.0.node, pair.1.node))
            .collect();
        for pair in label_pairs {
            let Some(group) = self.label_pairs.get(&pair) else {
                continue;
            };
            self.dirty_edges.extend(group.iter().copied());
            if group.len() == 1 {
                self.auto_label_progress.remove(group.first().unwrap());
            } else {
                let center = (group.len() - 1) as f32 * 0.5;
                for (index, &edge) in group.iter().enumerate() {
                    let canonical_rank = index as f32 - center;
                    self.auto_label_progress
                        .insert(edge, (0.5 + canonical_rank * 0.16).clamp(0.28, 0.72));
                }
            }
        }
        for pair in changed {
            let Some(group) = self.edge_pairs.get(&pair) else {
                continue;
            };
            self.dirty_edges.extend(group.iter().copied());
            let mut arcs = Vec::new();
            let mut others = Vec::new();
            for &id in group {
                let key = self.edge_fingerprints[&id].rank_key(pair);
                if let Some(curvature) = key.curvature {
                    arcs.push((curvature, id, key.direction));
                } else {
                    others.push((0.0, id, key.direction));
                }
            }
            for peers in [&mut arcs, &mut others] {
                peers.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
                let center = (peers.len() as f64 - 1.0) * 0.5;
                for (index, &(_, id, sign)) in peers.iter().enumerate() {
                    let rank = sign * (index as f64 - center);
                    if rank == 0.0 {
                        self.parallel_ranks.remove(&id);
                    } else {
                        self.parallel_ranks.insert(id, rank);
                    }
                }
            }
        }
        self.index_dirty_edges();
    }

    pub(super) fn prune_edge_selection(&mut self) {
        self.prune_structural_selection();
        self.selection
            .edges
            .retain(|id| self.edge_fingerprints.get(id).is_some_and(|fp| !fp.hidden));
    }

    fn insert_edge_into_pair(&mut self, edge: EdgeId, pair: ParallelPair) {
        self.edge_pair_of.insert(edge, pair);
        self.edge_pairs.entry(pair).or_default().insert(edge);
        self.label_pairs
            .entry((pair.0.node, pair.1.node))
            .or_default()
            .insert(edge);
    }

    fn remove_edge_from_pair(&mut self, edge: EdgeId, pair: ParallelPair) {
        self.edge_pair_of.remove(&edge);
        self.parallel_ranks.remove(&edge);
        self.auto_label_progress.remove(&edge);
        let label_pair = (pair.0.node, pair.1.node);
        if let Some(group) = self.label_pairs.get_mut(&label_pair) {
            group.remove(&edge);
            if group.is_empty() {
                self.label_pairs.remove(&label_pair);
            }
        }
        if let Some(group) = self.edge_pairs.get_mut(&pair) {
            group.remove(&edge);
            if group.is_empty() {
                self.edge_pairs.remove(&pair);
            }
        }
    }
}

fn has_bends_or_canvas_label(
    route: EdgeRoute,
    waypoints: &[CanvasPoint],
    placement: EdgeLabelPlacement,
) -> bool {
    route.center().is_some()
        || !waypoints.is_empty()
        || matches!(placement, EdgeLabelPlacement::CanvasPoint(_))
}

fn projection_nodes(
    endpoints: Option<(NodeId, NodeId)>,
    [source, target]: [NodeId; 2],
    include_document_nodes: bool,
) -> [Option<NodeId>; 4] {
    match endpoints {
        Some((src, dst)) => [
            Some(src),
            Some(dst),
            include_document_nodes.then_some(source),
            include_document_nodes.then_some(target),
        ],
        None => [None; 4],
    }
}

pub(crate) fn shared_edge_translation(
    edge: &EdgeFacts<'_>,
    translation: impl Fn(NodeId) -> Option<CanvasPoint>,
) -> Option<CanvasPoint> {
    if !edge.has_absolute_extra_label()
        && !has_bends_or_canvas_label(edge.route, &edge.waypoints, edge.label_placement)
    {
        return None;
    }
    shared_translation(edge.source, edge.target, translation)
}

fn shared_translation(
    source: NodeId,
    target: NodeId,
    translation: impl Fn(NodeId) -> Option<CanvasPoint>,
) -> Option<CanvasPoint> {
    let delta = translation(source)?;
    (delta.is_finite() && delta != CanvasPoint::default() && translation(target) == Some(delta))
        .then_some(delta)
}

#[cfg(test)]
pub(super) fn translated_waypoints(
    waypoints: &[CanvasPoint],
    translation: Option<CanvasPoint>,
) -> Cow<'_, [CanvasPoint]> {
    match translation {
        Some(delta) if !waypoints.is_empty() => {
            Cow::Owned(waypoints.iter().map(|&point| point + delta).collect())
        }
        _ => Cow::Borrowed(waypoints),
    }
}

pub(super) fn edge_query_width(width: Option<f32>) -> f32 {
    width
        .filter(|width| width.is_finite())
        .unwrap_or_default()
        .max(DEFAULT_EDGE_INTERACTION_WIDTH)
}

#[cfg(test)]
thread_local! { static SINGLE_FAN_QUERIES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }

#[test]
fn deferred_hub_cut_uses_one_batch_of_live_fan_ratios() {
    use crate::{CanvasSize, Edge, Graph, InteractionPresentation, Node, SideAnchorFanOutPolicy};
    let mut g: Graph = Graph::new();
    let card = |x, y| {
        Node::new("card", CanvasPoint::new(x, y), ()).with_fixed_size(CanvasSize::new(80., 60.))
    };
    let hub = g.add_node(card(0., 200.));
    let mut live = InteractionPresentation::default();
    for i in 0..128 {
        let peer = g.add_node(card(600., i as f32 * 4.));
        g.add_edge(Edge::between_nodes(hub, peer).with_route(crate::EdgeRoute::Straight));
        live.node_visual_overrides
            .insert(peer, CanvasPoint::new(600., (127 - i) as f32 * 4.));
    }
    let mut view = CanvasView::new();
    view.set_side_anchor_fan_out(SideAnchorFanOutPolicy::balanced());
    view.sync_graph(&g);
    view.refresh_routes(&g);
    let geometry = view.gesture_geometry(&g, live);
    let deferred = geometry.edges.deferred.as_ref().unwrap();
    assert_eq!(deferred.candidates.len(), 128);
    assert!(
        deferred
            .candidates
            .values()
            .all(|item| item.fan.is_some() && item.route.get().is_none())
    );
    SINGLE_FAN_QUERIES.set(0);
    let cut = view.live_edges_crossing_segment(
        &g,
        CanvasPoint::new(300., 0.),
        CanvasPoint::new(300., 600.),
        Some(&geometry.edges),
    );
    assert_eq!(cut.len(), 128);
    assert_eq!(SINGLE_FAN_QUERIES.get(), 0);
}

#[test]
fn live_folded_hub_reuses_commands_queries_and_progress_labels() {
    use crate::*;
    let mut graph: Graph = Graph::new();
    let node = |x| {
        Node::new("card", CanvasPoint::new(x, 10.), ()).with_fixed_size(CanvasSize::new(80., 40.))
    };
    let parent = graph.add_node(
        node(0.)
            .with_is_container(true)
            .with_container_collapsed(true),
    );
    let hub = graph.add_node(node(500.));
    let mut ids = Vec::new();
    for i in 0..200 {
        let member = graph.add_node(node(0.).with_container(parent));
        let route = [
            EdgeRoute::polyline(),
            EdgeRoute::polyline_rounded(5.),
            EdgeRoute::orthogonal(),
            EdgeRoute::smooth_step(),
            EdgeRoute::fork_spine(),
            EdgeRoute::MindmapBranch {
                curvature: 0.5,
                underline: true,
            },
            EdgeRoute::Straight,
            EdgeRoute::bezier(),
            EdgeRoute::arc(0.4),
        ][i % 9];
        let mut edge = Edge::between_nodes(member, hub)
            .with_label("sample")
            .with_label_progress(0.4)
            .with_route(route);
        if i % 9 == 1 || i % 9 == 2 || i % 9 == 3 {
            edge = edge.with_waypoints(vec![
                CanvasPoint::new(300., 30.),
                CanvasPoint::new(300., 180.),
            ]);
        }
        ids.push((member, graph.add_edge(edge)));
    }
    let store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.set_parallel_edge_spacing(2.);
    view.sync_graph(&store);
    for (member, id) in ids {
        assert_eq!(view.visible_endpoint_or_proxy(member), Some(parent));
        let facts = store.edge(id).unwrap();
        let ends = view.scene_endpoints(&facts).unwrap();
        assert_eq!(ends, (parent, hub));
        let solve = |old, dx| {
            view.resolve_edge_at(
                &store,
                &facts,
                ends,
                None,
                RouteMode::AllowDerived,
                |id| {
                    let r = view.node_rect(&store, id)?;
                    if id == hub {
                        r.translated(CanvasPoint::new(dx, 60.))
                    } else {
                        Some(r)
                    }
                },
                |_| Some(CanvasPoint::new(dx, 0.)),
                [0.5, 0.5],
                old,
            )
            .unwrap()
        };
        let mut old = solve(None, 2.);
        for dx in [3., 2., 3., 2.] {
            old = solve(Some(old), dx);
        }
        let storage = |r: &CachedEdgeRoute| {
            (
                r.path.commands.as_ptr(),
                r.path.commands.capacity(),
                r.flattened.segments.as_ptr(),
                r.flattened.segments.capacity(),
                r.curves.storage(),
            )
        };
        let warm = storage(&old);
        let current = solve(Some(old), 3.);
        assert_eq!(storage(&current), warm);
        assert_eq!(current, solve(None, 3.));
        assert!(current.label_anchors[0].point.is_finite());
    }
}
