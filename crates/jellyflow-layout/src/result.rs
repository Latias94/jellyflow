use std::collections::{BTreeMap, BTreeSet, HashSet};

use jellyflow::{
    BranchSide, CanvasPoint, CanvasRect, CanvasSize, DerivedEdgeRoute, EdgeId, EdgeLabelPlacement,
    EdgeRoute, GraphChange, GraphSource, NodeFacts, NodeId, NodeSizing,
};

use crate::containers::{ProposedNode, ProposedNodes, carry_collapsed_members, fit_frames};
use crate::{ContainerFitOptions, LayoutGeometry};

/// Placed position of one node returned by layout.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct LayoutNodePosition {
    pub node: NodeId,
    /// Document anchor, relative to the expanded size of a collapsed container.
    pub pos: CanvasPoint,
    /// Center and size of the placed rectangle, including collapsed container headers.
    pub center: CanvasPoint,
    pub size: CanvasSize,
}

impl LayoutNodePosition {
    #[must_use]
    pub const fn new(
        node: NodeId,
        pos: CanvasPoint,
        center: CanvasPoint,
        size: CanvasSize,
    ) -> Self {
        Self {
            node,
            pos,
            center,
            size,
        }
    }
}

/// Polyline edge hint in canvas coordinates, including both endpoints.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct LayoutEdgeRoute {
    pub edge: EdgeId,
    pub points: Vec<CanvasPoint>,
    /// Solved label center in the same canvas coordinates as the route.
    pub label_center: Option<CanvasPoint>,
}

impl LayoutEdgeRoute {
    #[must_use]
    pub fn new(edge: EdgeId, points: Vec<CanvasPoint>) -> Self {
        Self {
            edge,
            points,
            label_center: None,
        }
    }

    #[must_use]
    pub const fn with_label_center(mut self, center: Option<CanvasPoint>) -> Self {
        self.label_center = center;
        self
    }
}

/// Selects which output geometry to persist. The default applies moves and solved frame sizes.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct LayoutApplyOptions<'a> {
    pub include_moves: bool,
    pub include_container_sizes: bool,
    /// Persist route hints as polylines with interior waypoints. Use with matching node placement.
    pub include_edge_routes: bool,
    /// Corner radius in canvas units for persisted polylines.
    pub edge_route_border_radius: f32,
    /// Ignore position changes within this Euclidean distance when positive and finite.
    pub position_epsilon: f32,
    /// Persist concrete bilateral wings without changing branch parents or sibling order.
    pub persist_resolved_sides: bool,
    /// Overrides the request's fitting policy when `include_container_sizes` is enabled.
    pub fit_containers: Option<(&'a LayoutGeometry, ContainerFitOptions)>,
}

impl Default for LayoutApplyOptions<'_> {
    fn default() -> Self {
        Self::geometry()
    }
}

impl<'a> LayoutApplyOptions<'a> {
    #[must_use]
    pub const fn moves_only() -> Self {
        Self::geometry().with_container_sizes(false)
    }

    /// Applies positions and container sizes, including any fitting configured by the request.
    #[must_use]
    pub const fn geometry() -> Self {
        Self {
            include_moves: true,
            include_container_sizes: true,
            include_edge_routes: false,
            edge_route_border_radius: 0.0,
            position_epsilon: 0.0,
            persist_resolved_sides: false,
            fit_containers: None,
        }
    }

    /// Fits affected frames around their members using explicit measurements and policy.
    #[must_use]
    pub fn fitted(geometry: &'a LayoutGeometry, options: ContainerFitOptions) -> Self {
        Self {
            fit_containers: Some((geometry, options)),
            ..Self::geometry()
        }
    }

    #[must_use]
    pub const fn with_moves(mut self, include: bool) -> Self {
        self.include_moves = include;
        self
    }

    #[must_use]
    pub const fn with_container_sizes(mut self, include: bool) -> Self {
        self.include_container_sizes = include;
        self
    }

    #[must_use]
    pub const fn with_persist_resolved_sides(mut self, persist: bool) -> Self {
        self.persist_resolved_sides = persist;
        self
    }

    #[must_use]
    pub const fn with_edge_routes(mut self, include: bool) -> Self {
        self.include_edge_routes = include;
        self
    }

    #[must_use]
    pub const fn with_edge_route_border_radius(mut self, radius: f32) -> Self {
        self.edge_route_border_radius = radius;
        self
    }

    #[must_use]
    pub const fn with_position_epsilon(mut self, epsilon: f32) -> Self {
        self.position_epsilon = epsilon;
        self
    }
}

/// Output of one layout pass.
#[derive(Debug, Default, Clone, PartialEq)]
#[non_exhaustive]
pub struct LayoutResult {
    pub nodes: Vec<LayoutNodePosition>,
    pub edge_routes: Vec<LayoutEdgeRoute>,
    pub bounds: Option<CanvasRect>,
    /// Solved bands and ticks for a timeline, in the same canvas frame as the nodes.
    pub timeline: Option<crate::TimelineGeometry>,
    /// Solved cells and headers for a matrix, in the same canvas frame as the nodes.
    pub matrix: Option<crate::MatrixGeometry>,
    /// Concrete wing assignments for direct children of each bilateral root.
    pub resolved_sides: BTreeMap<NodeId, BranchSide>,
    /// Containers whose dimensions were computed by the backend.
    pub solved_containers: BTreeSet<NodeId>,
    /// Collapsed container header sizes captured for placement and fitting.
    pub collapsed_containers: BTreeMap<NodeId, CanvasSize>,
    pub(crate) visible_nodes: Option<BTreeSet<NodeId>>,
    pub(crate) pinned_nodes: BTreeSet<NodeId>,
    pub(crate) anchor_node: Option<NodeId>,
    pub(crate) container_fit: Option<(LayoutGeometry, ContainerFitOptions)>,
}

impl LayoutResult {
    /// Borrow the solved timeline bands in lane order, or an empty slice for other layouts.
    #[must_use]
    pub fn timeline_bands(&self) -> &[crate::TimelineLaneBand] {
        self.timeline
            .as_ref()
            .map_or(&[], |geometry| &geometry.lanes)
    }

    /// Sets node placements, for example when fitting frames around externally laid-out cards.
    #[must_use]
    pub fn with_nodes(mut self, nodes: impl IntoIterator<Item = LayoutNodePosition>) -> Self {
        self.nodes = nodes.into_iter().collect();
        self
    }

    #[must_use]
    pub fn with_edge_routes(mut self, routes: impl IntoIterator<Item = LayoutEdgeRoute>) -> Self {
        self.edge_routes = routes.into_iter().collect();
        self
    }

    #[must_use]
    pub const fn with_bounds(mut self, bounds: Option<CanvasRect>) -> Self {
        self.bounds = bounds;
        self
    }

    /// Marks frames whose solved dimensions can be applied by [`Self::into_changes`].
    #[must_use]
    pub fn with_solved_containers(mut self, nodes: impl IntoIterator<Item = NodeId>) -> Self {
        self.solved_containers = nodes.into_iter().collect();
        self
    }

    /// Converts solved routes to view-owned waypoints and label centers for matching placements.
    #[must_use]
    pub fn to_derived_edge_routes(&self, border_radius: f32) -> Vec<DerivedEdgeRoute> {
        derived_edge_routes(&self.edge_routes, border_radius)
    }

    /// Extracts placed node positions for view-local layout overrides without mutating the document.
    ///
    /// Preserves pinned and anchor nodes at their current positions, including when hidden in a
    /// collapsed container. Other moved headers carry their hidden members into the view layout.
    #[must_use]
    pub fn to_view_positions<S: GraphSource + ?Sized>(
        &self,
        source: &S,
    ) -> BTreeMap<NodeId, CanvasPoint> {
        let mut proposed = self.proposed_nodes(source);
        let geometry = self.container_fit.as_ref().map(|(geometry, _)| geometry);
        self.keep_constrained_headers(source, &mut proposed, geometry);
        let mut moves = Vec::new();
        for (&id, placed) in &proposed {
            let Some(node) = source.node(id) else {
                continue;
            };
            if self.pinned_nodes.contains(&id)
                || self.anchor_node == Some(id)
                || !placed.pos.is_finite()
            {
                continue;
            }
            if placed.pos != node.pos {
                moves.push((id, placed.pos));
            }
        }
        if self.carry_members(source, &mut moves, geometry).is_none() {
            return BTreeMap::new();
        }
        let mut positions: BTreeMap<NodeId, CanvasPoint> = proposed
            .into_iter()
            .filter_map(|(id, placed)| {
                let node = source.node(id)?;
                if self.pinned_nodes.contains(&id) || self.anchor_node == Some(id) {
                    Some((id, node.pos))
                } else {
                    placed.pos.is_finite().then_some((id, placed.pos))
                }
            })
            .collect();
        for (id, pos) in moves {
            positions.insert(id, pos);
        }
        positions
    }

    /// Creates one batch of edits, omitting geometry and route values already present in `source`.
    /// The last placement or route for each ID wins. A fit takes precedence over its frame's
    /// placement, and pins inherited from the request take precedence over fitting.
    #[must_use]
    pub fn into_changes<S: GraphSource + ?Sized>(
        self,
        source: &S,
        options: &LayoutApplyOptions<'_>,
    ) -> Vec<GraphChange> {
        let epsilon = options.position_epsilon;
        let within_epsilon = |pos: CanvasPoint, current: CanvasPoint| {
            epsilon.is_finite() && epsilon > 0.0 && (pos - current).length() <= epsilon
        };
        let mut proposed = self.proposed_nodes(source);
        if epsilon.is_finite() && epsilon > 0.0 {
            for (&id, placed) in &mut proposed {
                if let Some(node) = source.node(id)
                    && within_epsilon(placed.pos, node.pos)
                {
                    placed.pos = node.pos;
                }
            }
        }
        let fit = if options.include_container_sizes {
            options
                .fit_containers
                .as_ref()
                .map(|(geometry, fit)| (*geometry, fit))
                .or(self
                    .container_fit
                    .as_ref()
                    .map(|(geometry, fit)| (geometry, fit)))
        } else {
            None
        };
        let fit_geometry = fit.map(|(geometry, _)| geometry);
        self.keep_constrained_headers(source, &mut proposed, fit_geometry);
        let fitted = fit.map_or_else(BTreeMap::new, |(geometry, fit)| {
            let merged;
            let geometry = if self
                .collapsed_containers
                .iter()
                .any(|(id, size)| geometry.collapsed_containers.get(id) != Some(size))
            {
                merged = geometry.nodes_only().with_collapsed_containers(
                    geometry
                        .collapsed_containers
                        .iter()
                        .chain(&self.collapsed_containers)
                        .map(|(&id, &size)| (id, size)),
                );
                &merged
            } else {
                geometry
            };
            fit_frames(
                source,
                geometry,
                Some(&proposed),
                fit,
                &self.pinned_nodes,
                self.anchor_node,
                options.include_moves,
            )
        });

        let placements = proposed.into_iter().filter_map(|(id, placed)| {
            let node = source.node(id)?;
            if fitted.contains_key(&id) || self.pinned_nodes.contains(&id) {
                return None;
            }
            let frame_fit = fit.filter(|_| node.is_container).map(|(_, fit)| fit);
            if frame_fit.is_some_and(|fit| fit.pinned_containers.contains(&id)) {
                return None;
            }
            let anchored = self.anchor_node == Some(id)
                || frame_fit.is_some_and(|fit| fit.anchor_node == Some(id));
            let pos = (!anchored).then_some(placed.pos);
            let sizing = placed
                .size
                .filter(|_| {
                    options.include_container_sizes
                        && node.is_container
                        && self.solved_containers.contains(&id)
                        && !self.collapsed_containers.contains_key(&id)
                        && !fit.is_some_and(|(geometry, _)| geometry.is_container_collapsed(&node))
                })
                .map(NodeSizing::fixed_size);
            Some((node, pos, sizing))
        });
        let fitted_frames = fitted.iter().filter_map(|(&id, fit)| {
            let fit = fit.as_ref()?;
            Some((source.node(id)?, Some(fit.pos), Some(fit.sizing)))
        });
        let mut moves = Vec::new();
        let mut changes = Vec::new();
        for (node, pos, sizing) in placements.chain(fitted_frames) {
            if options.include_moves
                && let Some(pos) = pos.filter(|pos| {
                    pos.is_finite() && *pos != node.pos && !within_epsilon(*pos, node.pos)
                })
            {
                moves.push((node.id, pos));
            }
            if let Some(sizing) =
                sizing.filter(|sizing| sizing.is_valid() && *sizing != node.sizing)
            {
                changes.push(GraphChange::ResizeNode {
                    node: node.id,
                    sizing,
                });
            }
        }
        if !moves.is_empty() {
            if self
                .carry_members(source, &mut moves, fit_geometry)
                .is_none()
            {
                return Vec::new();
            }
            changes.insert(0, GraphChange::MoveNodes(moves));
        }
        if options.persist_resolved_sides {
            for (id, side) in self.resolved_sides {
                let Some(node) = source.node(id) else {
                    continue;
                };
                if side != BranchSide::Auto && node.branch_side != side {
                    changes.push(GraphChange::ReparentBranch {
                        node: id,
                        parent: node.branch_parent,
                        sibling_order: node.sibling_order,
                        side: Some(side),
                    });
                }
            }
        }
        if options.include_edge_routes {
            let polyline = polyline_route(options.edge_route_border_radius);
            for route in unique_routes(self.edge_routes) {
                let Some(edge) = source.edge(route.edge) else {
                    continue;
                };
                if let Some(waypoints) = route.waypoints()
                    && (edge.route != polyline || edge.waypoints.as_ref() != waypoints)
                {
                    changes
                        .push(route.polyline_change(waypoints, options.edge_route_border_radius));
                }
                if let Some(center) = route.label_center.filter(|point| point.is_finite()) {
                    let placement = EdgeLabelPlacement::CanvasPoint(center);
                    if edge.label_placement != placement {
                        changes.push(GraphChange::SetEdgeLabelPlacement {
                            edge: route.edge,
                            placement,
                        });
                    }
                }
            }
        }
        changes
    }

    fn keep_constrained_headers<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        proposed: &mut ProposedNodes,
        geometry: Option<&LayoutGeometry>,
    ) {
        let mut visited = HashSet::new();
        for id in self.pinned_nodes.iter().copied().chain(self.anchor_node) {
            let mut parent = source
                .node(id)
                .filter(|node| self.is_hidden_member(node, geometry))
                .and_then(|node| node.container);
            while let Some(id) = parent.filter(|&id| visited.insert(id)) {
                let Some(owner) = source.node(id) else { break };
                if let Some(placed) = proposed.get_mut(&id)
                    && (self.collapsed_containers.contains_key(&id)
                        || geometry.is_some_and(|geometry| geometry.is_container_collapsed(&owner)))
                {
                    placed.pos = owner.pos;
                }
                parent = owner.container;
            }
        }
    }

    fn carry_members<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        moves: &mut Vec<(NodeId, CanvasPoint)>,
        geometry: Option<&LayoutGeometry>,
    ) -> Option<()> {
        carry_collapsed_members(
            source,
            moves,
            |id| {
                self.collapsed_containers.contains_key(&id)
                    || geometry.is_some_and(|geometry| {
                        source
                            .node(id)
                            .is_some_and(|node| geometry.is_container_collapsed(&node))
                    })
            },
            |node| self.is_hidden_member(node, geometry),
        )
    }

    fn is_hidden_member(&self, node: &NodeFacts<'_>, geometry: Option<&LayoutGeometry>) -> bool {
        node.hidden
            || self
                .visible_nodes
                .as_ref()
                .or_else(|| geometry.and_then(|geometry| geometry.visible_nodes.as_ref()))
                .is_none_or(|nodes| !nodes.contains(&node.id))
    }

    pub(crate) fn proposed_nodes<S: GraphSource + ?Sized>(&self, source: &S) -> ProposedNodes {
        self.nodes
            .iter()
            .map(|placed| {
                let size = (self.solved_containers.contains(&placed.node)
                    || source
                        .node(placed.node)
                        .is_some_and(|node| !node.is_container))
                .then_some(placed.size)
                .filter(|_| !self.collapsed_containers.contains_key(&placed.node));
                (
                    placed.node,
                    ProposedNode {
                        pos: placed.pos,
                        size,
                    },
                )
            })
            .collect()
    }
}

fn border_radius(radius: f32) -> f32 {
    if radius.is_finite() && radius > 0.0 {
        radius
    } else {
        0.0
    }
}

fn polyline_route(radius: f32) -> EdgeRoute {
    let radius = border_radius(radius);
    if radius > 0.0 {
        EdgeRoute::polyline_rounded(radius)
    } else {
        EdgeRoute::polyline()
    }
}

pub(crate) fn derived_edge_routes(
    routes: &[LayoutEdgeRoute],
    radius: f32,
) -> Vec<DerivedEdgeRoute> {
    let radius = border_radius(radius);
    routes
        .iter()
        .filter_map(|route| {
            let waypoints = route.waypoints()?;
            Some(
                DerivedEdgeRoute::new(route.edge, waypoints.to_vec())
                    .with_border_radius(radius)
                    .with_label_center(route.label_center.filter(|point| point.is_finite())),
            )
        })
        .collect()
}

pub(crate) fn unique_routes(routes: Vec<LayoutEdgeRoute>) -> impl Iterator<Item = LayoutEdgeRoute> {
    routes
        .into_iter()
        .map(|route| (route.edge, route))
        .collect::<BTreeMap<_, _>>()
        .into_values()
}

impl LayoutEdgeRoute {
    pub(crate) fn waypoints(&self) -> Option<&[CanvasPoint]> {
        let [_, waypoints @ .., _] = self.points.as_slice() else {
            return None;
        };
        self.points
            .iter()
            .all(|point| point.is_finite())
            .then_some(waypoints)
    }

    pub(crate) fn polyline_change(&self, waypoints: &[CanvasPoint], radius: f32) -> GraphChange {
        GraphChange::SetEdgeRoute {
            edge: self.edge,
            route: polyline_route(radius),
            waypoints: Some(waypoints.to_vec()),
        }
    }
}
