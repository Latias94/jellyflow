use rustc_hash::{FxHashMap, FxHashSet};

use crate::{
    CanvasPoint, CanvasRect, EdgeAnchor, EdgeId, EdgeRoute, GraphId, GraphSource, NodeId,
    PortGeometry,
};

use super::geometry::{MEASURE_GEOMETRY_EPSILON, sizes_close};
use super::routes::effective_route_anchor;
use super::{CanvasView, EdgeRouteFingerprint};

#[cfg(test)]
mod tests {
    use crate::*;

    #[test]
    fn derived_route_size_stamps_use_the_canonical_measurement_tolerance() {
        let original = super::RouteEndpoints {
            src_node: NodeId::from_u64(1),
            dst_node: NodeId::from_u64(2),
            src_rect: CanvasRect::new(CanvasPoint::default(), CanvasSize::new(100.0, 60.0)),
            dst_rect: CanvasRect::new(CanvasPoint::new(400.0, 0.0), CanvasSize::new(100.0, 60.0)),
            src_anchor: EdgeAnchor::side(HandlePosition::Right),
            dst_anchor: EdgeAnchor::side(HandlePosition::Left),
            src_port_offset: None,
            dst_port_offset: None,
            route: EdgeRoute::smooth_step(),
        };
        let mut noisy = original;
        noisy.src_rect.size.width += super::MEASURE_GEOMETRY_EPSILON * 0.5;
        noisy.dst_rect.size.height -= super::MEASURE_GEOMETRY_EPSILON * 0.5;
        assert_eq!(
            noisy.translation_since(original),
            Some(CanvasPoint::default())
        );
        noisy.src_rect.size.width += super::MEASURE_GEOMETRY_EPSILON;
        assert!(noisy.translation_since(original).is_none());
        noisy.src_rect.size = original.src_rect.size;
        noisy.dst_rect.size.height -= super::MEASURE_GEOMETRY_EPSILON;
        assert!(noisy.translation_since(original).is_none());
    }

    #[test]
    fn bending_preview_bypasses_derived_route_without_discarding_the_resting_stamp() {
        let mut graph: Graph = Graph::new();
        let source = graph.add_node(
            Node::new("card", CanvasPoint::new(0.0, 0.0), ())
                .with_fixed_size(CanvasSize::new(100.0, 60.0)),
        );
        let target = graph.add_node(
            Node::new("card", CanvasPoint::new(400.0, 0.0), ())
                .with_fixed_size(CanvasSize::new(100.0, 60.0)),
        );
        let edge =
            graph.add_edge(Edge::between_nodes(source, target).with_route(EdgeRoute::orthogonal()));
        let store = GraphStore::new(graph);
        let mut view = CanvasView::new();
        view.sync_graph(&store);
        let baseline = view.resolve_edge_route(&store, edge).unwrap().path.clone();
        view.set_derived_edge_routes(
            &store,
            [
                DerivedEdgeRoute::new(edge, vec![CanvasPoint::new(250.0, 300.0)])
                    .with_label_center(Some(CanvasPoint::new(250.0, 300.0))),
            ],
        );
        let presentation = InteractionPresentation {
            bending_edge: Some(EdgeBendPreview {
                edge,
                route: EdgeRoute::orthogonal(),
                handle_pos: baseline.label.point,
            }),
            ..InteractionPresentation::default()
        };
        let plan = view.build_edge_paint_plan_for_edges(&store, &presentation, &[edge]);
        assert_eq!(
            plan.path(&plan.resting_edges[0], &view),
            Some((&baseline).into())
        );
        assert!(view.has_active_derived_route(edge));
        let resting = view.resolve_edge_route(&store, edge).unwrap();
        assert_eq!(resting.path.label.point, CanvasPoint::new(250.0, 300.0));
    }
}

/// A layout-supplied route in canvas coordinates. Points are interior waypoints.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct DerivedEdgeRoute {
    pub edge: EdgeId,
    pub points: Vec<CanvasPoint>,
    pub border_radius: f32,
    pub label_center: Option<CanvasPoint>,
}

impl DerivedEdgeRoute {
    #[must_use]
    pub const fn new(edge: EdgeId, points: Vec<CanvasPoint>) -> Self {
        Self {
            edge,
            points,
            border_radius: 0.0,
            label_center: None,
        }
    }

    #[must_use]
    pub const fn with_border_radius(mut self, border_radius: f32) -> Self {
        self.border_radius = border_radius;
        self
    }

    #[must_use]
    pub const fn with_label_center(mut self, label_center: Option<CanvasPoint>) -> Self {
        self.label_center = label_center;
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct RouteEndpoints {
    pub(super) src_node: NodeId,
    pub(super) dst_node: NodeId,
    pub(super) src_rect: CanvasRect,
    pub(super) dst_rect: CanvasRect,
    pub(super) src_anchor: EdgeAnchor,
    pub(super) dst_anchor: EdgeAnchor,
    pub(super) src_port_offset: Option<CanvasPoint>,
    pub(super) dst_port_offset: Option<CanvasPoint>,
    pub(super) route: EdgeRoute,
}

impl RouteEndpoints {
    fn translation_since(self, old: Self) -> Option<CanvasPoint> {
        if self == old {
            return Some(CanvasPoint::default());
        }
        if self.src_node != old.src_node
            || self.dst_node != old.dst_node
            || self.src_anchor != old.src_anchor
            || self.dst_anchor != old.dst_anchor
            || self.src_port_offset != old.src_port_offset
            || self.dst_port_offset != old.dst_port_offset
            || self.route != old.route
            || !sizes_close(
                self.src_rect.size,
                old.src_rect.size,
                MEASURE_GEOMETRY_EPSILON,
            )
            || !sizes_close(
                self.dst_rect.size,
                old.dst_rect.size,
                MEASURE_GEOMETRY_EPSILON,
            )
        {
            return None;
        }
        let delta = self.src_rect.origin - old.src_rect.origin;
        let dst_delta = self.dst_rect.origin - old.dst_rect.origin;
        let max_coord = [self.src_rect, self.dst_rect, old.src_rect, old.dst_rect]
            .into_iter()
            .map(|rect| rect.origin.x.abs().max(rect.origin.y.abs()))
            .fold(0.0_f32, f32::max);
        let tol = (1e-3_f32).max(8.0 * f32::EPSILON * max_coord);
        (delta.is_finite()
            && (dst_delta.x - delta.x).abs() <= tol
            && (dst_delta.y - delta.y).abs() <= tol)
            .then_some(delta)
    }
}

pub(super) fn relative_port_offset(
    anchor: EdgeAnchor,
    rect: CanvasRect,
    measured: Option<PortGeometry>,
    fallback: super::PortFallback,
) -> Option<CanvasPoint> {
    anchor.port_id()?;
    measured.map_or_else(
        || {
            fallback
                .anchor(CanvasRect::new(CanvasPoint::default(), rect.size))
                .map(|p| p.point)
        },
        |port| {
            crate::handle_anchor_position(port.rect_in_node, None, port.anchor.position)
                .map(|p| p.point)
        },
    )
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct StampedDerivedRoute {
    source_id: GraphId,
    authored: (NodeId, EdgeAnchor, NodeId, EdgeAnchor),
    pub(super) owner: Option<NodeId>,
    endpoints: RouteEndpoints,
    pub(super) waypoints: Vec<CanvasPoint>,
    pub(super) border_radius: f32,
    pub(super) label_center: Option<CanvasPoint>,
}

impl StampedDerivedRoute {
    pub(super) fn points(&self) -> impl Iterator<Item = CanvasPoint> + '_ {
        self.waypoints.iter().copied().chain(self.label_center)
    }
}

impl CanvasView {
    /// Updates the supplied route entries and retains entries for other edges.
    pub fn set_derived_edge_routes<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        routes: impl IntoIterator<Item = DerivedEdgeRoute>,
    ) -> bool {
        self.update_derived_edge_routes(source, routes, false)
    }

    /// Replaces the complete set of layout-supplied routes.
    pub fn replace_derived_edge_routes<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        routes: impl IntoIterator<Item = DerivedEdgeRoute>,
    ) -> bool {
        self.update_derived_edge_routes(source, routes, true)
    }

    pub(super) fn stamp_derived_route<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        route: DerivedEdgeRoute,
        owner: Option<NodeId>,
    ) -> Option<(EdgeId, StampedDerivedRoute)> {
        let edge = self.edge_fingerprints.get(&route.edge)?;
        let endpoints = if owner.is_some() {
            self.resting_route_endpoints_with(edge, |id| self.projected_scope_node_rect(id))?
        } else {
            self.resting_route_endpoints(edge)?
        };
        if !EdgeRoute::polyline_rounded(route.border_radius).is_valid()
            || route.points.iter().any(|pt| !pt.is_finite())
            || route.label_center.is_some_and(|pt| !pt.is_finite())
        {
            return None;
        }
        Some((
            route.edge,
            StampedDerivedRoute {
                source_id: source.source_id(),
                authored: (
                    edge.source,
                    edge.source_anchor,
                    edge.target,
                    edge.target_anchor,
                ),
                owner,
                endpoints,
                waypoints: route.points,
                border_radius: route.border_radius,
                label_center: route.label_center,
            },
        ))
    }

    pub(super) fn has_any_derived_routes(&self) -> bool {
        !self.derived_routes.is_empty()
            || !self.external_derived_routes.is_empty()
            || self
                .projected_scopes
                .values()
                .any(|scope| !scope.derived_routes.is_empty())
    }

    fn derived_stamp_is_valid(&self, edge: EdgeId, stamp: &StampedDerivedRoute) -> bool {
        if self
            .last_sync
            .is_none_or(|(key, _)| key.source_id() != stamp.source_id)
        {
            return false;
        }
        let Some(fp) = self.edge_fingerprints.get(&edge) else {
            return false;
        };
        if stamp.authored != (fp.source, fp.source_anchor, fp.target, fp.target_anchor) {
            return false;
        }
        // Focus can hide a wire or expose its authored endpoint behind a folded proxy.
        // Active routing still requires matching effective endpoints.
        if self.is_projected_view()
            && self.focus_root().is_some()
            && (fp.hidden
                || (stamp.owner.is_some()
                    && fp.effective_source.zip(fp.effective_target)
                        != Some((stamp.endpoints.src_node, stamp.endpoints.dst_node))))
        {
            return true;
        }
        let Some(mut endpoints) = self.resting_route_endpoints(fp) else {
            return false;
        };
        if !fp.waypoints.is_empty() || fp.route.center().is_some() {
            endpoints.route = stamp.endpoints.route;
        }
        endpoints
            .translation_since(stamp.endpoints)
            .is_some_and(|delta| stamp.points().all(|point| (point + delta).is_finite()))
    }

    fn update_derived_edge_routes<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        routes: impl IntoIterator<Item = DerivedEdgeRoute>,
        replace: bool,
    ) -> bool {
        self.sync_graph(source);
        let next: FxHashMap<_, _> = routes
            .into_iter()
            .filter_map(|route| self.stamp_derived_route(source, route, None))
            .collect();
        if replace {
            self.external_derived_routes = next;
            for scope in self.projected_scopes.values_mut() {
                scope.derived_routes.clear();
            }
        } else {
            for (edge, route) in next {
                self.external_derived_routes.insert(edge, route);
                for scope in self.projected_scopes.values_mut() {
                    scope.derived_routes.remove(&edge);
                }
            }
        }
        self.projected_scopes
            .retain(|_, s| !s.container_rects.is_empty() || !s.derived_routes.is_empty());
        self.recompute_effective_derived_routes()
    }

    /// Removes derived routes for the specified edges only, leaving all other derived routes intact.
    pub fn remove_derived_edge_routes(&mut self, edges: impl IntoIterator<Item = EdgeId>) -> bool {
        let mut touched = false;
        for edge in edges {
            touched |= self.external_derived_routes.remove(&edge).is_some();
            for scope in self.projected_scopes.values_mut() {
                touched |= scope.derived_routes.remove(&edge).is_some();
            }
        }
        self.projected_scopes
            .retain(|_, s| !s.container_rects.is_empty() || !s.derived_routes.is_empty());
        if !touched && self.derived_routes.is_empty() {
            return false;
        }
        self.recompute_effective_derived_routes()
    }

    pub fn clear_derived_edge_routes(&mut self) -> bool {
        let mut had_any =
            !self.external_derived_routes.is_empty() || !self.derived_routes.is_empty();
        self.external_derived_routes.clear();
        for scope in self.projected_scopes.values_mut() {
            if !scope.derived_routes.is_empty() {
                scope.derived_routes.clear();
                had_any = true;
            }
        }
        self.projected_scopes
            .retain(|_, s| !s.container_rects.is_empty() || !s.derived_routes.is_empty());
        if !had_any {
            return false;
        }
        self.recompute_effective_derived_routes()
    }

    pub(super) fn rematerialize_effective_derived_routes_deferred(&mut self) -> bool {
        let mut next = self.external_derived_routes.clone();
        let mut owners: FxHashMap<EdgeId, Vec<NodeId>> = FxHashMap::default();
        if self.is_projected_view() {
            for (&root, scope) in &self.projected_scopes {
                for (&edge, route) in &scope.derived_routes {
                    owners.entry(edge).or_default().push(root);
                    next.insert(edge, route.clone());
                }
            }
        }
        // A shadowed owner can change even if the winning route stays the same.
        self.dirty_edges.scope_owners = Some(owners);
        let mut changed = FxHashSet::default();
        for (&edge, old) in &self.derived_routes {
            if next.get(&edge) != Some(old) {
                changed.insert(edge);
            }
        }
        for (&edge, route) in &next {
            if self.derived_routes.get(&edge) != Some(route) {
                changed.insert(edge);
            }
        }
        self.derived_routes = next;
        if changed.is_empty() {
            return false;
        }
        self.dirty_edges.extend(changed);
        self.touch_scene();
        true
    }

    pub(super) fn recompute_effective_derived_routes(&mut self) -> bool {
        if self.synced_indexes {
            let stale_ext: Vec<_> = self
                .external_derived_routes
                .iter()
                .filter(|&(&edge, stamp)| !self.derived_stamp_is_valid(edge, stamp))
                .map(|(&edge, _)| edge)
                .collect();
            for edge in stale_ext {
                self.external_derived_routes.remove(&edge);
            }
            if self.is_projected_view() {
                let mut stale_scoped = Vec::new();
                for (&root, scope) in &self.projected_scopes {
                    for (&edge, stamp) in &scope.derived_routes {
                        if !self.derived_stamp_is_valid(edge, stamp) {
                            stale_scoped.push((root, edge));
                        }
                    }
                }
                for (root, edge) in stale_scoped {
                    if let Some(scope) = self.projected_scopes.get_mut(&root) {
                        scope.derived_routes.remove(&edge);
                    }
                }
                self.projected_scopes
                    .retain(|_, s| !s.container_rects.is_empty() || !s.derived_routes.is_empty());
            }
        }
        if !self.rematerialize_effective_derived_routes_deferred() {
            return false;
        }
        self.index_dirty_edges();
        true
    }

    /// Reports whether the layout route matches the edge's current resting geometry.
    #[must_use]
    pub fn has_active_derived_route(&self, edge: EdgeId) -> bool {
        self.edge_fingerprints
            .get(&edge)
            .is_some_and(|fp| self.active_resting_derived_route(edge, fp).is_some())
    }

    pub(super) fn resting_route_endpoints(
        &self,
        fp: &EdgeRouteFingerprint,
    ) -> Option<RouteEndpoints> {
        self.resting_route_endpoints_with(fp, |id| self.nodes.get(&id).map(|node| node.rect))
    }

    pub(super) fn resting_route_endpoints_with(
        &self,
        fp: &EdgeRouteFingerprint,
        rect_for: impl Fn(NodeId) -> Option<CanvasRect>,
    ) -> Option<RouteEndpoints> {
        let (src_node, dst_node) = fp.effective_source.zip(fp.effective_target)?;
        let src_rect = rect_for(src_node)?;
        let dst_rect = rect_for(dst_node)?;
        let src_anchor = effective_route_anchor(src_node, fp.source, fp.source_anchor);
        let dst_anchor = effective_route_anchor(dst_node, fp.target, fp.target_anchor);
        let measured = |anchor: EdgeAnchor, node: NodeId, rect: CanvasRect| {
            let live_rect = self.nodes.get(&node)?.rect;
            if !sizes_close(live_rect.size, rect.size, MEASURE_GEOMETRY_EPSILON) {
                return None;
            }
            self.port_geometry(anchor.port_id()?)
                .filter(|port| port.node == node)
        };
        Some(RouteEndpoints {
            src_node,
            dst_node,
            src_rect,
            dst_rect,
            src_anchor,
            dst_anchor,
            src_port_offset: relative_port_offset(
                src_anchor,
                src_rect,
                measured(src_anchor, src_node, src_rect),
                fp.src_port,
            ),
            dst_port_offset: relative_port_offset(
                dst_anchor,
                dst_rect,
                measured(dst_anchor, dst_node, dst_rect),
                fp.dst_port,
            ),
            route: fp.route,
        })
    }

    pub(super) fn active_resting_derived_route(
        &self,
        edge: EdgeId,
        fp: &EdgeRouteFingerprint,
    ) -> Option<(&StampedDerivedRoute, CanvasPoint)> {
        let endpoints = self.resting_route_endpoints(fp)?;
        self.active_derived_route(
            edge,
            endpoints,
            !fp.waypoints.is_empty() || fp.route.center().is_some(),
        )
    }

    pub(super) fn active_derived_route(
        &self,
        edge: EdgeId,
        endpoints: RouteEndpoints,
        has_authored_bend: bool,
    ) -> Option<(&StampedDerivedRoute, CanvasPoint)> {
        let stamp = self.derived_routes.get(&edge)?;
        if has_authored_bend || self.last_sync?.0.source_id() != stamp.source_id {
            return None;
        }
        let delta = endpoints.translation_since(stamp.endpoints)?;
        stamp
            .points()
            .all(|point| (point + delta).is_finite())
            .then_some((stamp, delta))
    }

    /// Validate stamps after all endpoint changes in a graph sync have landed together.
    pub(super) fn prune_stale_derived_routes(&mut self) -> bool {
        if self.dirty_edges.pending.is_empty() {
            return false;
        }
        let projected = self.is_projected_view();
        if projected && self.dirty_edges.scope_owners.is_none() {
            let mut owners: FxHashMap<EdgeId, Vec<NodeId>> = FxHashMap::default();
            for (&root, scope) in &self.projected_scopes {
                for &edge in scope.derived_routes.keys() {
                    owners.entry(edge).or_default().push(root);
                }
            }
            self.dirty_edges.scope_owners = Some(owners);
        }
        let mut pruned = false;
        for &id in &self.dirty_edges.pending {
            let mut stale = self
                .derived_routes
                .get(&id)
                .is_some_and(|s| !self.derived_stamp_is_valid(id, s));
            if self
                .external_derived_routes
                .get(&id)
                .is_some_and(|s| !self.derived_stamp_is_valid(id, s))
            {
                self.external_derived_routes.remove(&id);
                stale = true;
            }
            // Validate only the owning scopes, including shadowed routes.
            if projected
                && let Some(roots) = self
                    .dirty_edges
                    .scope_owners
                    .as_ref()
                    .and_then(|map| map.get(&id))
            {
                for &root in roots {
                    if let Some(stamp) = self
                        .projected_scopes
                        .get(&root)
                        .and_then(|s| s.derived_routes.get(&id))
                        && !self.derived_stamp_is_valid(id, stamp)
                        && let Some(scope) = self.projected_scopes.get_mut(&root)
                    {
                        scope.derived_routes.remove(&id);
                        if scope.derived_routes.is_empty() && scope.container_rects.is_empty() {
                            self.projected_scopes.remove(&root);
                        }
                        stale = true;
                    }
                }
            }
            if !stale {
                continue;
            }
            pruned = true;
            let mut replacement = None;
            if projected
                && let Some(owners) = &mut self.dirty_edges.scope_owners
                && let Some(roots) = owners.get_mut(&id)
            {
                roots.retain(|root| {
                    self.projected_scopes
                        .get(root)
                        .is_some_and(|scope| scope.derived_routes.contains_key(&id))
                });
                if let Some(root) = roots.last() {
                    replacement = self.projected_scopes[root].derived_routes.get(&id);
                } else {
                    owners.remove(&id);
                }
            }
            if let Some(route) = replacement.or_else(|| self.external_derived_routes.get(&id)) {
                self.derived_routes.insert(id, route.clone());
            } else {
                self.derived_routes.remove(&id);
            }
        }
        pruned
    }
}

#[test]
fn pruning_restores_highest_surviving_scope() {
    use crate::*;
    let mut graph: Graph = Graph::new();
    let mut add = |x| {
        graph.add_node(
            Node::new("card", CanvasPoint::new(x, 0.), ())
                .with_fixed_size(CanvasSize::new(40., 30.)),
        )
    };
    let a = add(0.);
    let b = add(400.);
    let id = graph.add_edge(Edge::between_nodes(a, b).with_route(EdgeRoute::orthogonal()));
    let store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.layout_coordinate_policy = LayoutCoordinatePolicy::ProjectedView;
    view.sync_graph(&store);
    let mut roots = [a, b];
    roots.sort_unstable();
    for (i, root) in roots.into_iter().enumerate() {
        view.apply_projected_scope_extras(
            &store,
            root,
            [],
            [DerivedEdgeRoute::new(
                id,
                vec![CanvasPoint::new(200., 100. + i as f32)],
            )],
            true,
        );
    }
    assert_eq!(view.dirty_edges.scope_owners.as_ref().unwrap()[&id], roots);
    let high = roots[1];
    let stamp = view
        .projected_scopes
        .get_mut(&high)
        .unwrap()
        .derived_routes
        .get_mut(&id)
        .unwrap();
    stamp.endpoints.src_rect.size.width += 40.;
    view.dirty_edges.insert(id);
    assert!(view.prune_stale_derived_routes());
    assert_eq!(view.derived_routes[&id].owner, Some(roots[0]));
    assert!(!view.projected_scopes.contains_key(&high));
    assert_eq!(
        view.dirty_edges.scope_owners.as_ref().unwrap()[&id],
        [roots[0]]
    );
}
