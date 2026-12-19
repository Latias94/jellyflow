use std::collections::{BTreeMap, BTreeSet};

use jellyflow::{
    BranchSide, CanvasPoint, CanvasRect, CanvasSize, EdgeId, EdgeRoute, GraphChange, GraphSource,
    NodeId, NodeSizing,
};

use crate::containers::{ProposedNode, ProposedNodes, fit_frames};
use crate::{ContainerFitOptions, LayoutGeometry};

/// Placed position of one node returned by layout.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct LayoutNodePosition {
    pub node: NodeId,
    pub pos: CanvasPoint,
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
}

impl LayoutEdgeRoute {
    #[must_use]
    pub fn new(edge: EdgeId, points: Vec<CanvasPoint>) -> Self {
        Self { edge, points }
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
}

/// Output of one layout pass.
#[derive(Debug, Default, Clone, PartialEq)]
#[non_exhaustive]
pub struct LayoutResult {
    pub nodes: Vec<LayoutNodePosition>,
    pub edge_routes: Vec<LayoutEdgeRoute>,
    pub bounds: Option<CanvasRect>,
    /// Concrete wing assignments for direct children of each bilateral root.
    pub resolved_sides: BTreeMap<NodeId, BranchSide>,
    /// Containers whose dimensions were computed by the backend.
    pub solved_containers: BTreeSet<NodeId>,
    pub(crate) pinned_nodes: BTreeSet<NodeId>,
    pub(crate) anchor_node: Option<NodeId>,
    pub(crate) container_fit: Option<(LayoutGeometry, ContainerFitOptions)>,
}

impl LayoutResult {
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

    /// Creates one batch of edits, omitting geometry and route values already present in `source`.
    /// The last placement or route for each ID wins. A fit takes precedence over its frame's
    /// placement, and pins inherited from the request take precedence over fitting.
    #[must_use]
    pub fn into_changes<S: GraphSource + ?Sized>(
        self,
        source: &S,
        options: &LayoutApplyOptions<'_>,
    ) -> Vec<GraphChange> {
        let proposed = self.proposed_nodes(source);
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
        let fitted = fit.map_or_else(BTreeMap::new, |(geometry, fit)| {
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
                && let Some(pos) = pos.filter(|pos| pos.is_finite() && *pos != node.pos)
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
            changes.insert(0, GraphChange::MoveNodes(moves));
        }
        if options.persist_resolved_sides {
            let mut updates = Vec::new();
            let mut targets = BTreeSet::new();
            for (id, side) in self.resolved_sides {
                let Some(node) = source.node(id) else {
                    continue;
                };
                if side != BranchSide::Auto && node.branch_side != side {
                    targets.insert(id);
                    updates.push(GraphChange::ReparentBranch {
                        node: id,
                        parent: node.branch_parent,
                        sibling_order: node.sibling_order,
                        side: Some(side),
                    });
                }
            }
            // No intermediate wing assignment may prune a range that moves as a unit.
            let mut owners = BTreeSet::new();
            if source.index_capabilities().branch_summaries {
                for target in targets {
                    source.for_each_summary_for_target(target, &mut |owner| {
                        owners.insert(owner);
                    });
                }
            } else if !targets.is_empty() {
                source.for_each_node(&mut |node| {
                    if node
                        .branch_summary
                        .is_some_and(|s| s.targets.iter().any(|id| targets.contains(id)))
                    {
                        owners.insert(node.id);
                    }
                });
            }
            changes.extend(owners.iter().map(|&node| GraphChange::SetBranchSummary {
                node,
                summary: None,
            }));
            changes.extend(updates);
            changes.extend(owners.into_iter().filter_map(|node| {
                let summary = source.node(node)?.branch_summary?.clone();
                Some(GraphChange::SetBranchSummary {
                    node,
                    summary: Some(summary),
                })
            }));
        }
        if options.include_edge_routes {
            changes.extend(route_changes(self.edge_routes, |id, waypoints| {
                source.edge(id).is_some_and(|edge| {
                    edge.route != EdgeRoute::Polyline || edge.waypoints.as_ref() != waypoints
                })
            }));
        }
        changes
    }

    pub(crate) fn proposed_nodes<S: GraphSource + ?Sized>(&self, source: &S) -> ProposedNodes {
        self.nodes
            .iter()
            .map(|placed| {
                let size = (self.solved_containers.contains(&placed.node)
                    || source
                        .node(placed.node)
                        .is_some_and(|node| !node.is_container))
                .then_some(placed.size);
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

pub(crate) fn route_changes(
    routes: Vec<LayoutEdgeRoute>,
    mut changed: impl FnMut(EdgeId, &[CanvasPoint]) -> bool,
) -> impl Iterator<Item = GraphChange> {
    let routes: BTreeMap<_, _> = routes
        .into_iter()
        .map(|route| (route.edge, route.points))
        .collect();
    routes.into_iter().filter_map(move |(edge, points)| {
        let [_, waypoints @ .., _] = points.as_slice() else {
            return None;
        };
        (points.iter().all(|point| point.is_finite()) && changed(edge, waypoints)).then(|| {
            GraphChange::SetEdgeRoute {
                edge,
                route: EdgeRoute::Polyline,
                waypoints: Some(waypoints.to_vec()),
            }
        })
    })
}
