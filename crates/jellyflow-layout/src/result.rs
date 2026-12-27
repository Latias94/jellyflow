use std::collections::{BTreeMap, BTreeSet};

use jellyflow::{
    BranchSide, CanvasPoint, CanvasRect, CanvasSize, DerivedEdgeRoute, EdgeId, EdgeLabelPlacement,
    EdgeRoute, GraphChange, GraphSource, NodeFacts, NodeId, NodeSizing,
};

use crate::containers::{ProposedNode, ProposedNodes, carry_collapsed_members, fit_frames};
use crate::{ContainerFitOptions, LayoutError, LayoutGeometry};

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
    /// Ignore fixed-size changes within this distance on both axes, preserving fallback edits.
    /// Disabled by default and for negative or non-finite values.
    pub size_epsilon: Option<f32>,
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
            size_epsilon: None,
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

    #[must_use]
    pub const fn with_size_epsilon(mut self, epsilon: f32) -> Self {
        self.size_epsilon = Some(epsilon);
        self
    }

    fn sizes_match(&self, current: NodeSizing, proposed: NodeSizing) -> bool {
        if current == proposed {
            return true;
        }
        let Some(epsilon) = self.size_epsilon.filter(|e| e.is_finite() && *e >= 0.0) else {
            return false;
        };
        let (Some(a), Some(b)) = (current.explicit_size(), proposed.explicit_size()) else {
            return false;
        };
        current.fallback == proposed.fallback
            && (a.width - b.width).abs() <= epsilon
            && (a.height - b.height).abs() <= epsilon
    }
}

/// A pane-local placement with exact frame rectangles for host drawing.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct ViewLayoutPatch {
    pub positions: jellyflow::FxHashMap<NodeId, CanvasPoint>,
    pub container_rects: jellyflow::FxHashMap<NodeId, CanvasRect>,
    pub derived_routes: Vec<DerivedEdgeRoute>,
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
    pub(crate) projected_containers: BTreeMap<NodeId, Option<CanvasSize>>,
    pub(crate) resting_positions: jellyflow::FxHashMap<NodeId, CanvasPoint>,
    pub(crate) visible_nodes: Option<BTreeSet<NodeId>>,
    pub(crate) pinned_nodes: BTreeSet<NodeId>,
    pub(crate) anchor_node: Option<NodeId>,
    pub(crate) container_fit: Option<(LayoutGeometry, ContainerFitOptions)>,
}

impl LayoutResult {
    /// Borrow solved bands in lane order. Since 0.17, use unwrap_or_default for an empty fallback.
    #[must_use]
    pub fn timeline_bands(&self) -> Option<&[crate::TimelineBand]> {
        self.timeline
            .as_ref()
            .map(|geometry| geometry.lanes.as_slice())
    }

    /// Borrow the existing solve. Use compute_matrix_geometry for a new solve.
    #[must_use]
    pub fn matrix_geometry(&self) -> Option<&crate::MatrixGeometry> {
        self.matrix.as_ref()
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

    pub(crate) fn validate_placements<S: GraphSource + ?Sized>(
        &self,
        source: &S,
    ) -> Result<(), LayoutError> {
        if self.container_fit.as_ref().is_some_and(|(geometry, fit)| {
            !fit.padding.is_valid() || !geometry.default_node_size.is_positive_finite()
        }) {
            return Err(LayoutError::InvalidGeometry);
        }
        let mut pending = self.solved_containers.clone();
        for placed in &self.nodes {
            pending.remove(&placed.node);
            if !placed.center.is_finite()
                || !placed.size.is_positive_finite()
                || !placed.pos.is_finite()
                || source.node(placed.node).is_none()
            {
                return Err(LayoutError::InvalidNodeGeometry(placed.node));
            }
        }
        if let Some(&missing) = pending.first() {
            return Err(LayoutError::MissingNodePosition(missing));
        }
        for &id in &self.solved_containers {
            if !source.node(id).is_some_and(|node| node.is_container) {
                return Err(LayoutError::InvalidNodeGeometry(id));
            }
        }
        for (&id, size) in &self.collapsed_containers {
            if !size.is_positive_finite() || !source.node(id).is_some_and(|node| node.is_container)
            {
                return Err(LayoutError::InvalidNodeGeometry(id));
            }
        }
        for (&id, expanded) in &self.projected_containers {
            if expanded.is_some_and(|size| !size.is_positive_finite())
                || !source.node(id).is_some_and(|node| node.is_container)
            {
                return Err(LayoutError::InvalidNodeGeometry(id));
            }
        }
        Ok(())
    }

    /// Extract solved and fitted geometry without editing document sizes or measurements.
    pub fn to_view_layout_patch<S: GraphSource + ?Sized>(
        &self,
        source: &S,
    ) -> Result<ViewLayoutPatch, LayoutError> {
        self.validate_placements(source)?;
        let mut patch = ViewLayoutPatch {
            positions: self.try_to_view_positions(source)?.into_iter().collect(),
            derived_routes: strict_routes(source, &self.edge_routes, 0.0)?,
            ..Default::default()
        };
        for node in &self.nodes {
            let Some(frame) = source.node(node.node).filter(|n| n.is_container) else {
                continue;
            };
            let rect_size = if let Some(&expanded) = self.projected_containers.get(&node.node) {
                if self.collapsed_containers.contains_key(&node.node) {
                    expanded
                } else {
                    Some(node.size)
                }
            } else if self.solved_containers.contains(&node.node)
                && !self.collapsed_containers.contains_key(&node.node)
            {
                Some(node.size)
            } else {
                None
            };
            if let Some(size) = rect_size {
                let rect = jellyflow::node_bounds_checked(node.pos, size, frame.origin)
                    .ok_or(LayoutError::InvalidGeometry)?;
                patch.container_rects.insert(node.node, rect);
            }
        }
        if let Some((geometry, options)) = &self.container_fit {
            let proposed = self.proposed_nodes(source);
            for (id, fitted) in fit_frames(
                source,
                geometry,
                Some(&proposed),
                options,
                &self.pinned_nodes,
                self.anchor_node,
                true,
            ) {
                let frame = fitted.ok_or(LayoutError::InvalidGeometry)?;
                patch.positions.insert(id, frame.pos);
                patch.container_rects.insert(id, frame.rect);
            }
            if !geometry.view_container_rects.is_empty() {
                for &id in proposed.keys() {
                    let mut cursor = source.node(id).and_then(|node| node.container);
                    let mut visited = jellyflow::FxHashSet::default();
                    while let Some(frame_id) = cursor.filter(|cid| visited.insert(*cid)) {
                        let Some(frame) = source.node(frame_id) else {
                            break;
                        };
                        if frame.is_container
                            && geometry.is_visible(&frame)
                            && !geometry.is_container_collapsed(&frame)
                            && !self.collapsed_containers.contains_key(&frame_id)
                            && (self.pinned_nodes.contains(&frame_id)
                                || options.pinned_containers.contains(&frame_id))
                            && let Some(&rect) = geometry.view_container_rects.get(&frame_id)
                        {
                            if !rect.is_positive_finite() {
                                return Err(LayoutError::InvalidGeometry);
                            }
                            patch.container_rects.entry(frame_id).or_insert(rect);
                        }
                        cursor = frame.container;
                    }
                }
            }
        }
        Ok(patch)
    }

    /// Extracts placed node positions for view-local layout overrides without mutating the document.
    ///
    /// Moved headers carry their hidden members into the view layout. Pins and anchors are
    /// resolved before solving, so these positions match the returned placement snapshot.
    ///
    /// # Panics
    /// Panics on invalid geometry. Use [`Self::try_to_view_positions`] to handle conversion errors.
    #[must_use]
    pub fn to_view_positions<S: GraphSource + ?Sized>(
        &self,
        source: &S,
    ) -> BTreeMap<NodeId, CanvasPoint> {
        self.try_to_view_positions(source)
            .expect("invalid layout geometry; use try_to_view_positions to handle errors")
    }

    /// Extracts solved positions, rejecting non-finite placements or collapsed-member overflow.
    pub fn try_to_view_positions<S: GraphSource + ?Sized>(
        &self,
        source: &S,
    ) -> Result<BTreeMap<NodeId, CanvasPoint>, LayoutError> {
        let proposed = self.proposed_nodes(source);
        let geometry = self.container_fit.as_ref().map(|(geometry, _)| geometry);
        validate_proposed(source, &proposed, geometry)?;
        let mut moves = Vec::new();
        for (&id, placed) in &proposed {
            let Some(node) = source.node(id) else {
                continue;
            };
            if placed.pos != node.pos || self.collapsed_containers.contains_key(&id) {
                moves.push((id, placed.pos));
            }
        }
        self.carry_members(
            source,
            &mut moves,
            geometry,
            |node| {
                self.resting_positions
                    .get(&node.id)
                    .copied()
                    .unwrap_or(node.pos)
            },
            |node, pos, previous| pos != previous || pos != node.pos,
        )?;
        validate_moves(source, &moves, &proposed, geometry)?;
        let mut positions: BTreeMap<NodeId, CanvasPoint> = proposed
            .into_iter()
            .filter_map(|(id, placed)| {
                source.node(id)?;
                Some((id, placed.pos))
            })
            .collect();
        for (id, pos) in moves {
            positions.insert(id, pos);
        }
        Ok(positions)
    }

    /// Creates one batch of edits, omitting geometry and route values already present in `source`.
    /// The last placement or route for each ID wins. A fit takes precedence over its frame's
    /// placement, and pins inherited from the request take precedence over fitting.
    ///
    /// # Panics
    /// Panics on invalid geometry. Use [`Self::try_into_changes`] to handle conversion errors
    /// without losing an entire atomic batch, including its container resizes.
    #[must_use]
    pub fn into_changes<S: GraphSource + ?Sized>(
        self,
        source: &S,
        options: &LayoutApplyOptions<'_>,
    ) -> Vec<GraphChange> {
        self.try_into_changes(source, options)
            .expect("invalid layout geometry; use try_into_changes to handle errors")
    }

    /// Creates an atomic batch, rejecting non-finite placements or collapsed-member overflow.
    /// The result is borrowed so a failed conversion can be retried with different apply options.
    pub fn try_into_changes<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        options: &LayoutApplyOptions<'_>,
    ) -> Result<Vec<GraphChange>, LayoutError> {
        self.convert_changes(source, options, false)
    }

    pub(crate) fn try_into_changes_strict<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        options: &LayoutApplyOptions<'_>,
    ) -> Result<Vec<GraphChange>, LayoutError> {
        self.convert_changes(source, options, true)
    }

    fn convert_changes<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        options: &LayoutApplyOptions<'_>,
        strict: bool,
    ) -> Result<Vec<GraphChange>, LayoutError> {
        let epsilon = options.position_epsilon;
        let within_epsilon = |pos: CanvasPoint, current: CanvasPoint| {
            epsilon.is_finite() && epsilon > 0.0 && (pos - current).length() <= epsilon
        };
        let mut proposed = self.proposed_nodes(source);
        let base_geometry = options
            .fit_containers
            .as_ref()
            .map(|(geometry, _)| *geometry)
            .or_else(|| self.container_fit.as_ref().map(|(geometry, _)| geometry));
        validate_proposed(source, &proposed, base_geometry)?;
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

        if strict && fitted.values().any(Option::is_none) {
            return Err(LayoutError::InvalidGeometry);
        }
        let placements = proposed.iter().filter_map(|(&id, placed)| {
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
            if let Some(sizing) = sizing
                && sizing.is_valid()
                && !options.sizes_match(node.sizing, sizing)
            {
                changes.push(GraphChange::ResizeNode {
                    node: node.id,
                    sizing,
                });
            }
        }
        if !moves.is_empty() {
            self.carry_members(
                source,
                &mut moves,
                fit_geometry,
                |node| node.pos,
                |_, pos, previous| pos != previous,
            )?;
            validate_moves(source, &moves, &proposed, fit_geometry)?;
            changes.insert(0, GraphChange::MoveNodes(moves));
        }
        if options.persist_resolved_sides {
            for (&id, &side) in &self.resolved_sides {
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
            changes.extend(
                route_changes(source, &self.edge_routes, options.edge_route_border_radius).changes,
            );
        }
        Ok(changes)
    }

    fn carry_members<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        moves: &mut Vec<(NodeId, CanvasPoint)>,
        geometry: Option<&LayoutGeometry>,
        position: impl Fn(&NodeFacts<'_>) -> CanvasPoint,
        retain: impl Fn(&NodeFacts<'_>, CanvasPoint, CanvasPoint) -> bool,
    ) -> Result<(), LayoutError> {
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
            position,
            |node| self.is_hidden_member(node, geometry),
            retain,
        )
        .ok_or(LayoutError::InvalidGeometry)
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
                        preserve_frame: self.timeline.is_some()
                            && self.solved_containers.contains(&placed.node),
                    },
                )
            })
            .collect()
    }
}

fn validate_node_placement<S: GraphSource + ?Sized>(
    source: &S,
    id: NodeId,
    pos: CanvasPoint,
    size_override: Option<CanvasSize>,
    geometry: Option<&LayoutGeometry>,
) -> Result<(), LayoutError> {
    if !pos.is_finite() || size_override.is_some_and(|size| !size.is_positive_finite()) {
        return Err(LayoutError::InvalidGeometry);
    }
    let Some(node) = source.node(id) else {
        return Ok(());
    };
    let sizing = size_override.map_or(node.sizing, NodeSizing::fixed_size);
    let authored = sizing.resolve(None, CanvasSize::new(1.0, 1.0));
    if jellyflow::node_bounds_checked(pos, authored, node.origin).is_none() {
        return Err(LayoutError::InvalidGeometry);
    }
    let resolved = size_override.unwrap_or_else(|| {
        if node.is_container
            && let Some(&rect) = geometry.and_then(|g| g.view_container_rects.get(&id))
        {
            return rect.size;
        }
        geometry.map_or(authored, |g| {
            g.resolved_node_size(&node, g.node_sizes.get(&id).copied())
        })
    });
    if jellyflow::node_bounds_checked(pos, resolved, node.origin).is_none() {
        return Err(LayoutError::InvalidGeometry);
    }
    Ok(())
}

fn validate_proposed<S: GraphSource + ?Sized>(
    source: &S,
    proposed: &ProposedNodes,
    geometry: Option<&LayoutGeometry>,
) -> Result<(), LayoutError> {
    for (&id, placed) in proposed {
        validate_node_placement(source, id, placed.pos, placed.size, geometry)?;
    }
    Ok(())
}

fn validate_moves<S: GraphSource + ?Sized>(
    source: &S,
    moves: &[(NodeId, CanvasPoint)],
    proposed: &ProposedNodes,
    geometry: Option<&LayoutGeometry>,
) -> Result<(), LayoutError> {
    for &(id, pos) in moves {
        let size_override = proposed.get(&id).and_then(|placed| placed.size);
        validate_node_placement(source, id, pos, size_override, geometry)?;
    }
    Ok(())
}

/// A route rejected during conversion. No label edit is emitted for that edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum RouteChangeError {
    #[error("edge {0} does not exist")]
    MissingEdge(EdgeId),
    #[error("edge {0} needs at least two finite points")]
    InvalidPolyline(EdgeId),
    #[error("edge {0} has a non-finite label center")]
    InvalidLabelCenter(EdgeId),
}

#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct RouteConversionReport {
    pub changes: Vec<GraphChange>,
    pub errors: Vec<RouteChangeError>,
}

pub(crate) fn route_changes<S: GraphSource + ?Sized>(
    source: &S,
    routes: &[LayoutEdgeRoute],
    radius: f32,
) -> RouteConversionReport {
    let mut report = RouteConversionReport::default();
    let polyline = polyline_route(radius);
    let unique: BTreeMap<_, _> = routes.iter().map(|route| (route.edge, route)).collect();
    for (id, route) in unique {
        let Some(edge) = source.edge(id) else {
            report.errors.push(RouteChangeError::MissingEdge(id));
            continue;
        };
        let Some(waypoints) = route.waypoints() else {
            report.errors.push(RouteChangeError::InvalidPolyline(id));
            continue;
        };
        if edge.route != polyline || edge.waypoints.as_ref() != waypoints {
            report
                .changes
                .push(route.polyline_change(waypoints, radius));
        }
        if let Some(center) = route.label_center {
            if !center.is_finite() {
                report.errors.push(RouteChangeError::InvalidLabelCenter(id));
                continue;
            }
            let placement = EdgeLabelPlacement::CanvasPoint(center);
            if edge.label_placement != placement {
                report.changes.push(GraphChange::SetEdgeLabelPlacement {
                    edge: id,
                    placement,
                });
            }
        }
    }
    report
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

pub(crate) fn strict_routes<S: GraphSource + ?Sized>(
    source: &S,
    routes: &[LayoutEdgeRoute],
    radius: f32,
) -> Result<Vec<DerivedEdgeRoute>, LayoutError> {
    if !radius.is_finite() || radius < 0.0 {
        return Err(LayoutError::InvalidOptions("invalid route border radius"));
    }
    let mut unique = BTreeMap::new();
    for route in routes {
        let edge = route.edge;
        source
            .edge(edge)
            .ok_or(RouteChangeError::MissingEdge(edge))?;
        let points = route
            .waypoints()
            .ok_or(RouteChangeError::InvalidPolyline(edge))?;
        if route.label_center.is_some_and(|center| !center.is_finite()) {
            return Err(RouteChangeError::InvalidLabelCenter(edge).into());
        }
        unique.insert(
            edge,
            DerivedEdgeRoute::new(edge, points.to_vec())
                .with_border_radius(radius)
                .with_label_center(route.label_center),
        );
    }
    Ok(unique.into_values().collect())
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

#[cfg(test)]
mod tests {
    use super::*;
    use jellyflow::{CanvasSize, Graph, Node};

    #[test]
    fn try_conversions_reject_proposed_and_carried_bounds_overflow() {
        let mut graph: Graph = Graph::new();
        let container = graph.add_node(
            Node::container_frame(
                "frame",
                CanvasRect::new(CanvasPoint::new(0.0, 0.0), CanvasSize::new(1.0e38, 120.0)),
                (),
            )
            .with_container_collapsed(true),
        );
        let child = graph.add_node(
            Node::new("child", CanvasPoint::new(100.0, 20.0), ())
                .with_fixed_size(CanvasSize::new(120.0, 60.0))
                .with_container(container),
        );
        let overflow_pos = CanvasPoint::new(f32::MAX, 0.0);
        let result = LayoutResult {
            nodes: vec![LayoutNodePosition::new(
                container,
                overflow_pos,
                overflow_pos,
                CanvasSize::new(1.0e38, 120.0),
            )],
            collapsed_containers: [(container, CanvasSize::new(140.0, 40.0))].into(),
            ..LayoutResult::default()
        };
        assert!(matches!(
            result.try_to_view_positions(&graph),
            Err(LayoutError::InvalidGeometry)
        ));
        assert!(matches!(
            result.try_into_changes(&graph, &LayoutApplyOptions::default()),
            Err(LayoutError::InvalidGeometry)
        ));

        let mut carried_graph: Graph = Graph::new();
        let carried_container = carried_graph.add_node(
            Node::container_frame(
                "frame",
                CanvasRect::new(CanvasPoint::new(0.0, 0.0), CanvasSize::new(10.0, 10.0)),
                (),
            )
            .with_container_collapsed(true),
        );
        let carried_child = carried_graph.add_node(
            Node::new("child", CanvasPoint::new(1.0e38, 0.0), ())
                .with_fixed_size(CanvasSize::new(1.0e38, 10.0))
                .with_container(carried_container),
        );
        let near_max = CanvasPoint::new(2.0e38, 0.0);
        let carried_result = LayoutResult {
            nodes: vec![LayoutNodePosition::new(
                carried_container,
                near_max,
                near_max,
                CanvasSize::new(10.0, 10.0),
            )],
            collapsed_containers: [(carried_container, CanvasSize::new(10.0, 10.0))].into(),
            ..LayoutResult::default()
        };
        let _ = (child, carried_child);
        assert!(matches!(
            carried_result.try_to_view_positions(&carried_graph),
            Err(LayoutError::InvalidGeometry)
        ));
        assert!(matches!(
            carried_result.try_into_changes(&carried_graph, &LayoutApplyOptions::default()),
            Err(LayoutError::InvalidGeometry)
        ));
    }
}
