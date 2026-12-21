use rustc_hash::{FxHashMap, FxHashSet};

use crate::{CanvasPoint, CanvasRect, EdgeAnchor, EdgeId, EdgeRoute, GraphId, GraphSource, NodeId};

use super::{CanvasView, EdgeRouteFingerprint};

#[cfg(test)]
mod tests {
    use crate::*;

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
        assert_eq!(plan.resting_edges[0].path.path(&view), Some(&baseline));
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
            || self.src_rect.size != old.src_rect.size
            || self.dst_rect.size != old.dst_rect.size
        {
            return None;
        }
        let delta = self.src_rect.origin - old.src_rect.origin;
        (delta.is_finite() && self.dst_rect.origin - old.dst_rect.origin == delta).then_some(delta)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct StampedDerivedRoute {
    source_id: GraphId,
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

    fn update_derived_edge_routes<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        routes: impl IntoIterator<Item = DerivedEdgeRoute>,
        replace: bool,
    ) -> bool {
        self.sync_graph(source);
        let next: FxHashMap<_, _> = routes
            .into_iter()
            .filter_map(|route| {
                let edge = self.edge_fingerprints.get(&route.edge)?;
                let endpoints = self.resting_route_endpoints(edge, edge.source, edge.target)?;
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
                        endpoints,
                        waypoints: route.points,
                        border_radius: route.border_radius,
                        label_center: route.label_center,
                    },
                ))
            })
            .collect();
        let mut changed = FxHashSet::default();
        if replace {
            self.derived_routes.retain(|edge, _| {
                let keep = next.contains_key(edge);
                if !keep {
                    changed.insert(*edge);
                }
                keep
            });
        }
        for (edge, route) in next {
            if self.derived_routes.get(&edge) != Some(&route) {
                self.derived_routes.insert(edge, route);
                changed.insert(edge);
            }
        }
        if changed.is_empty() {
            return false;
        }
        self.dirty_edges.extend(changed);
        self.index_dirty_edges();
        self.touch_scene();
        true
    }

    pub fn clear_derived_edge_routes(&mut self) -> bool {
        if self.derived_routes.is_empty() {
            return false;
        }
        self.dirty_edges
            .extend(self.derived_routes.drain().map(|(id, _)| id));
        self.index_dirty_edges();
        self.touch_scene();
        true
    }

    /// Reports whether the layout route matches the edge's current resting geometry.
    #[must_use]
    pub fn has_active_derived_route(&self, edge: EdgeId) -> bool {
        self.edge_fingerprints.get(&edge).is_some_and(|fp| {
            !self.projection_dirty && self.active_resting_derived_route(edge, fp).is_some()
        })
    }

    fn resting_route_endpoints(
        &self,
        fp: &EdgeRouteFingerprint,
        src_node: NodeId,
        dst_node: NodeId,
    ) -> Option<RouteEndpoints> {
        Some(RouteEndpoints {
            src_node,
            dst_node,
            src_rect: self.nodes.get(&src_node)?.rect,
            dst_rect: self.nodes.get(&dst_node)?.rect,
            src_anchor: fp.source_anchor,
            dst_anchor: fp.target_anchor,
        })
    }

    pub(super) fn active_resting_derived_route(
        &self,
        edge: EdgeId,
        fp: &EdgeRouteFingerprint,
    ) -> Option<(&StampedDerivedRoute, CanvasPoint)> {
        let endpoints =
            self.resting_route_endpoints(fp, fp.effective_source?, fp.effective_target?)?;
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
        if self.derived_routes.is_empty() {
            return false;
        }
        let stale: Vec<_> = self
            .dirty_edges
            .pending
            .iter()
            .copied()
            .filter(|id| {
                let Some(stamp) = self.derived_routes.get(id) else {
                    return false;
                };
                self.edge_fingerprints
                    .get(id)
                    .and_then(|fp| {
                        self.resting_route_endpoints(fp, fp.source, fp.target)?
                            .translation_since(stamp.endpoints)
                    })
                    .is_none()
            })
            .collect();
        for id in &stale {
            self.derived_routes.remove(id);
        }
        !stale.is_empty()
    }
}
