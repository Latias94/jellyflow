use rustc_hash::{FxHashMap, FxHashSet};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

use jellyflow::{
    BranchLayoutMode, BranchSide, CanvasPoint, CanvasRect, CanvasSize, EdgeFacts, EdgeId, EdgeKind,
    GraphSource, NodeExtent, NodeFacts, NodeId, model::normalized_origin,
};

#[cfg(any(feature = "shoal", feature = "force"))]
use crate::GroupPadding;
use crate::work::WorkBudget;
use crate::{
    LayoutAlgorithm, LayoutDirection, LayoutEdgeRoute, LayoutError, LayoutGeometry,
    LayoutNodePosition, LayoutRequest, LayoutResult, LayoutScope, LayoutSpacing, MatrixOptions,
    TreeSource,
};

#[derive(Debug, Clone, Copy)]
pub(crate) enum CoordinateFrame {
    NormalizeToMargin,
    PreserveCanvasCoordinates,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct PreparedNode {
    pub id: NodeId,
    pub size: CanvasSize,
    /// The authored anchor remains relative to this size when the header is collapsed.
    pub expanded_size: Option<CanvasSize>,
    pub origin: (f32, f32),
    pub pos: CanvasPoint,
    pub current_center: Point64,
    pub pinned: bool,
    pub projected_container: bool,
    #[cfg(feature = "force")]
    pub fixed_bounds: bool,
    #[cfg(any(feature = "force", feature = "shoal"))]
    pub extent: NodeExtent,
    pub branch_parent: Option<NodeId>,
    pub sibling_order: i64,
    pub branch_side: BranchSide,
    pub branch_side_locked: bool,
    pub branch_layout: Option<BranchLayoutMode>,
    pub branch_offset: CanvasPoint,
    #[cfg(any(feature = "shoal", feature = "force"))]
    pub container: Option<NodeId>,
    #[cfg(any(feature = "shoal", feature = "force"))]
    pub is_group: bool,
}

impl PreparedNode {
    pub(crate) fn position_offset(self, size: CanvasSize) -> Point64 {
        self.expanded_size.map_or_else(
            || origin_offset(size, self.origin),
            |expanded| {
                Point64::new(
                    f64::from(expanded.width) * f64::from(self.origin.0)
                        - f64::from(size.width) * 0.5,
                    f64::from(expanded.height) * f64::from(self.origin.1)
                        - f64::from(size.height) * 0.5,
                )
            },
        )
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct PreparedEdge {
    pub id: EdgeId,
    pub source: NodeId,
    pub target: NodeId,
    pub kind: EdgeKind,
    pub proxied: bool,
    #[cfg(feature = "shoal")]
    pub label_size: Option<CanvasSize>,
    #[cfg(feature = "shoal")]
    pub ports: (Option<PortConstraint>, Option<PortConstraint>),
}

#[cfg(feature = "shoal")]
#[derive(Debug, Clone, Copy)]
pub(crate) struct PortConstraint {
    pub side: jellyflow::HandlePosition,
    pub ratio: Option<f64>,
}

pub(crate) struct PreparedInput {
    pub direction: LayoutDirection,
    pub spacing: LayoutSpacing,
    pub margin: CanvasSize,
    #[cfg(any(feature = "shoal", feature = "force"))]
    pub group_padding: GroupPadding,
    pub nodes: Vec<PreparedNode>,
    pub summaries: FxHashMap<NodeId, jellyflow::BranchSummary>,
    pub edges: Vec<PreparedEdge>,
    pub compute_edge_routes: bool,
    pub anchor: Option<NodeId>,
    pub scoped: bool,
}

impl PreparedInput {
    pub fn route_edges(&self) -> &[PreparedEdge] {
        if self.compute_edge_routes {
            &self.edges
        } else {
            &[]
        }
    }

    pub fn pin_anchor(&self, node: PreparedNode) -> PreparedNode {
        PreparedNode {
            pinned: node.pinned || self.anchor == Some(node.id),
            ..node
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Point64 {
    pub x: f64,
    pub y: f64,
}

impl Point64 {
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }

    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }

    pub fn offset(self, delta: Self) -> Self {
        Self::new(self.x + delta.x, self.y + delta.y)
    }

    pub fn difference(self, other: Self) -> Self {
        Self::new(self.x - other.x, self.y - other.y)
    }
}

impl From<CanvasPoint> for Point64 {
    fn from(point: CanvasPoint) -> Self {
        Self::new(f64::from(point.x), f64::from(point.y))
    }
}

pub(crate) type Centers = FxHashMap<NodeId, Point64>;

pub(crate) struct Route64 {
    pub edge: EdgeId,
    pub points: Vec<Point64>,
    pub label_center: Option<Point64>,
}

pub(crate) struct Placements {
    pub timeline: Option<crate::timeline::TimelinePlan>,
    pub matrix: Option<crate::matrix::MatrixPlan>,
    pub nodes: Centers,
    pub sizes: FxHashMap<NodeId, CanvasSize>,
    pub edge_routes: Vec<Route64>,
    pub frame: CoordinateFrame,
    pub resolved_sides: BTreeMap<NodeId, BranchSide>,
}

impl Placements {
    pub fn new(nodes: Centers, frame: CoordinateFrame) -> Self {
        Self {
            timeline: None,
            matrix: None,
            nodes,
            sizes: FxHashMap::default(),
            edge_routes: Vec::new(),
            frame,
            resolved_sides: BTreeMap::new(),
        }
    }
}

pub(crate) struct PreparedRun {
    pub bound_lanes: FxHashSet<usize>,
    pub input: PreparedInput,
    tree_routes: bool,
}

impl PreparedRun {
    pub fn prepare<S: GraphSource + ?Sized>(
        source: &S,
        request: &LayoutRequest,
        work: &mut WorkBudget,
    ) -> Result<Self, LayoutError> {
        Self::prepare_with_options(
            source,
            request,
            ProjectionOptions::for_request(request),
            work,
        )
    }

    pub(crate) fn prepare_matrix<S: GraphSource + ?Sized>(
        source: &S,
        request: &LayoutRequest,
        options: &MatrixOptions,
        work: &mut WorkBudget,
    ) -> Result<Self, LayoutError> {
        let projection = ProjectionOptions::matrix(options, request.constraints.margin);
        Self::prepare_with_options(source, request, projection, work)
    }

    fn prepare_with_options<S: GraphSource + ?Sized>(
        source: &S,
        request: &LayoutRequest,
        projection: ProjectionOptions<'_>,
        work: &mut WorkBudget,
    ) -> Result<Self, LayoutError> {
        validate_options(request, &projection)?;
        let geometry = &request.geometry;
        let constraints = &request.constraints;
        let ProjectionOptions {
            direction,
            spacing,
            margin,
            include_containers,
            compound,
            supports_pins,
            swimlanes,
            include_branches,
            tree,
            hierarchical,
            read_edges,
            matrix,
        } = projection;
        let scope = expand_scope(source, &request.scope, hierarchical, work)?;
        let scoped = scope.is_some();
        let mut visibility = ContainerVisibility::default();
        let mut pins = BTreeMap::new();
        for &id in &constraints.pinned_nodes {
            work.charge(1)?;
            let owner = visibility.constraint_owner(source, id, geometry, work)?;
            pins.insert(owner, id);
        }
        let anchor_node = constraints
            .anchor_node
            .map(|id| {
                work.charge(1)?;
                visibility.constraint_owner(source, id, geometry, work)
            })
            .transpose()?;

        let mut occupied_containers = FxHashSet::default();
        if compound && !scoped && !include_containers {
            work.charge(swimlanes.len())?;
            occupied_containers.extend(swimlanes.iter().copied());
            let mut root_frames = FxHashSet::default();
            let mut visible = FxHashSet::default();
            visibility.visit_nodes(source, None, geometry, work, |node, work| {
                visible.insert(node.id);
                // Shoal adds branch edges after pruning. Keep both endpoints of
                // visible links just as we would for authored structural edges.
                if include_branches && let Some(parent) = node.branch_parent {
                    occupied_containers.insert(parent);
                    work.charge(usize::from(node.is_container))?;
                    if node.is_container
                        && source.node(parent).is_some_and(|p| geometry.is_visible(&p))
                    {
                        occupied_containers.insert(node.id);
                    }
                }
                if let Some(container) = node.container {
                    occupied_containers.insert(container);
                } else if node.is_container && !geometry.is_container_collapsed(&node) {
                    root_frames.insert(node.id);
                }
                Ok(())
            })?;
            root_frames.retain(|id| !occupied_containers.contains(id));
            if !root_frames.is_empty() {
                visit_edges(source, work, |edge, work| {
                    if let Some((from, to)) =
                        visibility.edge_endpoints(source, &edge, geometry, work)?
                    {
                        for (frame, other) in [(from, to), (to, from)] {
                            if root_frames.contains(&frame) && visible.contains(&other) {
                                occupied_containers.insert(frame);
                            }
                        }
                    }
                    Ok(())
                })?;
            }
        }
        let mut scoped_frames = Vec::new();
        let mut constrained_parents = Vec::new();
        let sizes = prepare_sizes(&geometry.node_sizes, scope.as_deref(), work)?;
        let mut visible = FxHashSet::default();
        let mut prepared = Vec::new();
        let mut summaries = FxHashMap::default();
        let mut timeline_containers = FxHashSet::default();
        let mut bound_lanes = FxHashSet::default();
        if matrix.is_none()
            && let LayoutAlgorithm::Timeline(options) = &request.algorithm
        {
            work.charge(options.lanes.len())?;
            for (index, lane) in options.lanes.iter().enumerate() {
                if let Some(id) = lane.container {
                    timeline_containers.insert(id);
                    if scope.as_ref().is_none_or(|members| members.contains(&id)) {
                        bound_lanes.insert(index);
                    }
                }
            }
            // Resolve membership before visibility filtering. Even a hidden item
            // can bring its own lane frame into an item-only scope.
            if let Some(members) = &scope
                && !timeline_containers.is_empty()
            {
                work.charge(options.items.len())?;
                let mut item_lanes = FxHashMap::default();
                item_lanes
                    .try_reserve(options.items.len())
                    .map_err(|_| LayoutError::InvalidOptions("too many timeline items"))?;
                for item in &options.items {
                    item_lanes.insert(item.node, item.lane);
                }
                work.charge(members.len())?;
                for &member in members.iter() {
                    let Some(node) = source.node(member) else {
                        continue;
                    };
                    let lane = match item_lanes.get(&member) {
                        Some(&index) => index,
                        None if node.is_container => continue,
                        None => 0,
                    };
                    if !bound_lanes.contains(&lane)
                        && let Some(id) = options.lanes.get(lane).and_then(|lane| lane.container)
                        && node.container == Some(id)
                    {
                        bound_lanes.insert(lane);
                    }
                }
            }
        }
        visit_document_nodes(source, scope.as_deref(), work, |node, work| {
            if timeline_containers.contains(&node.id) {
                return Ok(());
            }
            if hierarchical && let Some(summary) = node.branch_summary {
                work.charge(summary.targets.len())?;
                summaries.insert(node.id, summary.clone());
            }
            if !visibility.is_visible(source, &node, geometry, work)? {
                return Ok(());
            }
            let collapsed = geometry.is_container_collapsed(&node);
            if !node.is_container
                || collapsed
                || matrix.map_or_else(
                    || {
                        include_containers
                            || scoped
                            || occupied_containers.contains(&node.id)
                            || (compound && node.container.is_some())
                    },
                    |options| options.items.contains_key(&node.id),
                )
            {
                if !visible.insert(node.id) {
                    return Err(LayoutError::InvalidNodeGeometry(node.id));
                }
                let pinned = pins.contains_key(&node.id);
                if pinned && !supports_pins {
                    return Err(LayoutError::UnsupportedPin(pins[&node.id]));
                }
                if compound && scoped {
                    if node.is_container && !collapsed {
                        scoped_frames.push(node.id);
                    }
                    if node.extent == NodeExtent::Container {
                        constrained_parents.push(node.container);
                    }
                }
                let ResolvedNodeRect {
                    rect,
                    origin,
                    expanded_size,
                    projected_container,
                } = resolve_node_rect(&node, sizes.get(&node.id).copied(), geometry)?;
                let pos = geometry.position_of(&node);
                let current_center = if expanded_size.is_some() {
                    Point64::from(rect.origin).offset(origin_offset(rect.size, (1.0, 1.0)))
                } else {
                    Point64::from(pos).difference(origin_offset(rect.size, origin))
                };
                prepared.push(PreparedNode {
                    id: node.id,
                    size: rect.size,
                    expanded_size,
                    origin,
                    pos,
                    current_center,
                    pinned,
                    projected_container,
                    #[cfg(feature = "force")]
                    fixed_bounds: pinned && node.is_container && !collapsed,
                    #[cfg(any(feature = "force", feature = "shoal"))]
                    extent: node.extent,
                    branch_parent: if hierarchical {
                        node.hierarchy_parent()
                    } else {
                        node.branch_parent
                    },
                    sibling_order: node.sibling_order,
                    branch_side: node.branch_side,
                    branch_side_locked: node.branch_side_locked,
                    branch_layout: node.branch_layout,
                    branch_offset: node.branch_offset,
                    #[cfg(any(feature = "shoal", feature = "force"))]
                    container: node.container,
                    #[cfg(any(feature = "shoal", feature = "force"))]
                    is_group: node.is_container && !collapsed,
                });
            }
            Ok(())
        })?;

        // A scoped child may sit between two omitted summary targets. Query the
        // parent index once per affected sibling list, including omitted owners.
        if tree && matches!(request.scope, LayoutScope::Nodes(_)) {
            let mut parents = BTreeSet::new();
            for node in &prepared {
                if let Some(parent) = node.branch_parent.filter(|id| visible.contains(id)) {
                    work.charge(1)?;
                    parents.insert(parent);
                }
            }
            if source.index_capabilities().branch_summaries {
                for parent in parents {
                    let mut result = Ok(());
                    source.for_each_branch_summary_child(parent, &mut |owner| {
                        if result.is_err() {
                            return;
                        }
                        result = work.charge(1).and_then(|()| {
                            if let std::collections::hash_map::Entry::Vacant(entry) =
                                summaries.entry(owner)
                                && let Some(summary) =
                                    source.node(owner).and_then(|n| n.branch_summary)
                            {
                                work.charge(summary.targets.len())?;
                                entry.insert(summary.clone());
                            }
                            Ok(())
                        });
                    });
                    result?;
                }
            } else if !parents.is_empty() {
                visit_document_nodes(source, None, work, |node, work| {
                    if let Some(summary) = node.branch_summary
                        && parents.contains(&summary.parent)
                        && let std::collections::hash_map::Entry::Vacant(entry) =
                            summaries.entry(node.id)
                    {
                        work.charge(summary.targets.len())?;
                        entry.insert(summary.clone());
                    }
                    Ok(())
                })?;
            }
        }
        for parent in constrained_parents {
            work.charge(1)?;
            if !parent.is_some_and(|parent| {
                visible.contains(&parent)
                    && source.node(parent).is_some_and(|node| node.is_container)
            }) {
                return Err(LayoutError::InvalidOptions(
                    "compound scope must include the container of each constrained member",
                ));
            }
        }
        validate_scoped_members(source, scoped_frames, &visible, geometry, work)?;

        let mut edges = Vec::new();
        let mut add_edge = |edge: EdgeFacts<'_>, work: &mut WorkBudget| {
            if let Some((from, to)) = visibility.edge_endpoints(source, &edge, geometry, work)?
                && visible.contains(&from)
                && visible.contains(&to)
            {
                #[cfg(feature = "shoal")]
                if let Some(slots) = geometry.edge_label_slot_sizes.get(&edge.id) {
                    work.charge(slots.len())?;
                }
                edges.push(PreparedEdge {
                    id: edge.id,
                    source: from,
                    target: to,
                    kind: edge.kind,
                    proxied: from != edge.source || to != edge.target,
                    #[cfg(feature = "shoal")]
                    label_size: geometry
                        .resolved_edge_label_size(edge.id)
                        .filter(|size| size.is_positive_finite()),
                    #[cfg(feature = "shoal")]
                    ports: (
                        (from == edge.source)
                            .then(|| port_constraint(source, edge.source_anchor, geometry))
                            .flatten(),
                        (to == edge.target)
                            .then(|| port_constraint(source, edge.target_anchor, geometry))
                            .flatten(),
                    ),
                });
            }
            Ok(())
        };
        let need_edges = request.compute_edge_routes || read_edges;
        let document_folds = geometry.visible_nodes.is_none()
            && prepared.iter().any(|node| node.expanded_size.is_some());
        let indexes = source.index_capabilities();
        if need_edges
            && scoped
            && indexes.node_edges
            && (!document_folds || indexes.container_children)
        {
            let mut endpoints: BTreeSet<_> = prepared.iter().map(|node| node.id).collect();
            if document_folds {
                let mut pending: Vec<_> = prepared
                    .iter()
                    .filter_map(|node| node.expanded_size.is_some().then_some(node.id))
                    .collect();
                while let Some(parent) = pending.pop() {
                    let mut result = Ok(());
                    source.for_each_container_child(parent, &mut |child| {
                        if result.is_ok() {
                            result = work.charge(1);
                            if result.is_ok() && endpoints.insert(child) {
                                pending.push(child);
                            }
                        }
                    });
                    result?;
                }
            }
            let mut ids = BTreeSet::new();
            work.charge(geometry.endpoint_proxies.len())?;
            endpoints.extend(
                geometry
                    .endpoint_proxies
                    .iter()
                    .filter_map(|(&id, proxy)| visible.contains(proxy).then_some(id)),
            );
            for node in endpoints {
                let mut result = Ok(());
                source.for_each_node_edge(node, &mut |edge| {
                    if result.is_ok() {
                        result = work.charge(1);
                        if result.is_ok() {
                            ids.insert(edge);
                        }
                    }
                });
                result?;
            }
            for id in ids {
                if let Some(edge) = source.edge(id) {
                    add_edge(edge, work)?;
                }
            }
        } else if need_edges && !visible.is_empty() {
            visit_edges(source, work, add_edge)?;
        }

        Ok(Self {
            tree_routes: tree && request.compute_edge_routes && !edges.is_empty(),
            bound_lanes,
            input: PreparedInput {
                direction,
                spacing,
                margin,
                #[cfg(any(feature = "shoal", feature = "force"))]
                group_padding: constraints.group_padding,
                nodes: prepared,
                summaries,
                edges,
                compute_edge_routes: request.compute_edge_routes,
                anchor: anchor_node,
                scoped,
            },
        })
    }

    pub fn finish(
        self,
        mut placements: Placements,
        work: &mut WorkBudget,
    ) -> Result<LayoutResult, LayoutError> {
        work.charge(self.input.nodes.len())?;
        let mut origin = (f64::INFINITY, f64::INFINITY);
        let mut old_origin = origin;
        let mut anchor = None;
        let mut nodes = Vec::with_capacity(self.input.nodes.len());
        let mut pinned_nodes = BTreeSet::new();
        for node in self.input.nodes {
            if node.pinned {
                pinned_nodes.insert(node.id);
            }
            let center = placements
                .nodes
                .get(&node.id)
                .copied()
                .ok_or(LayoutError::MissingNodePosition(node.id))?;
            let size = placements.sizes.get(&node.id).copied().unwrap_or(node.size);
            if !center.is_finite() || !size.is_positive_finite() {
                return Err(LayoutError::InvalidNodeGeometry(node.id));
            }
            let left = center.x - f64::from(size.width) * 0.5;
            let top = center.y - f64::from(size.height) * 0.5;
            origin.0 = origin.0.min(left);
            origin.1 = origin.1.min(top);
            if self.input.scoped {
                let current = node.current_center;
                old_origin.0 = old_origin
                    .0
                    .min(current.x - f64::from(node.size.width) * 0.5);
                old_origin.1 = old_origin
                    .1
                    .min(current.y - f64::from(node.size.height) * 0.5);
            }
            if self.input.anchor == Some(node.id)
                && matches!(placements.frame, CoordinateFrame::NormalizeToMargin)
            {
                let pos = center.offset(node.position_offset(size));
                anchor = Some(Point64::from(node.pos).difference(pos));
            }
            nodes.push((node, center, size));
        }

        let has_bands = placements.timeline.is_some() || placements.matrix.is_some();
        let shift = anchor.unwrap_or_else(|| match placements.frame {
            // Banded layouts start at zero, including headers, padding, and empty tracks.
            CoordinateFrame::NormalizeToMargin
                if has_bands && (!self.input.scoped || nodes.is_empty()) =>
            {
                Point64::new(
                    f64::from(self.input.margin.width),
                    f64::from(self.input.margin.height),
                )
            }
            CoordinateFrame::NormalizeToMargin if !nodes.is_empty() => {
                let (x, y) = if self.input.scoped {
                    old_origin
                } else {
                    (
                        f64::from(self.input.margin.width),
                        f64::from(self.input.margin.height),
                    )
                };
                Point64::new(x - origin.0, y - origin.1)
            }
            _ => Point64::default(),
        });
        let mut bounds: Option<CanvasRect> = None;
        work.charge(nodes.len())?;
        let mut nodes_out = Vec::with_capacity(nodes.len());
        let mut collapsed_containers = BTreeMap::new();
        let mut projected_containers = BTreeMap::new();
        let mut resting_positions = FxHashMap::default();
        for (node, center, size) in nodes {
            let geometry_error = || LayoutError::InvalidNodeGeometry(node.id);
            // Preserve exact authored coordinates, including subpixel roots whose
            // position would lose precision on a round trip through the card center.
            let unchanged = matches!(placements.frame, CoordinateFrame::PreserveCanvasCoordinates)
                && size == node.size
                && center == node.current_center;
            let pos = if unchanged || node.pinned || self.input.anchor == Some(node.id) {
                node.pos
            } else {
                let pos = center.offset(shift).offset(node.position_offset(size));
                checked_point(pos.x, pos.y).ok_or_else(geometry_error)?
            };
            let rect = rect_at(pos, node.expanded_size.unwrap_or(size), node.origin)
                .map(|rect| CanvasRect::new(rect.origin, size))
                .filter(|rect| rect.is_positive_finite())
                .ok_or_else(|| {
                    if has_bands {
                        LayoutError::InvalidBounds
                    } else {
                        geometry_error()
                    }
                })?;
            if node.expanded_size.is_some() {
                collapsed_containers.insert(node.id, size);
                if node.projected_container {
                    resting_positions.insert(node.id, node.pos);
                }
            }
            if node.projected_container {
                projected_containers.insert(node.id, node.expanded_size);
            }
            if let Some(plan) = &mut placements.timeline {
                plan.record_rect(rect);
            }
            if let Some(plan) = &mut placements.matrix {
                plan.record_rect(rect);
            }
            bounds = Some(match bounds {
                Some(acc) => acc.union(rect).ok_or(LayoutError::InvalidBounds)?,
                None => rect,
            });
            let center = rect.center().ok_or_else(geometry_error)?;
            if self.tree_routes {
                // Reuse the solver's table for the exact rounded endpoints.
                placements.nodes.insert(node.id, center.into());
            }
            nodes_out.push(LayoutNodePosition::new(node.id, pos, center, size));
        }

        let mut edge_routes: Vec<_> = placements
            .edge_routes
            .into_iter()
            .map(|route| {
                work.charge(route.points.len().saturating_add(1))?;
                let to_canvas = |point: Point64| {
                    let point = point.offset(shift);
                    checked_point(point.x, point.y).ok_or(LayoutError::InvalidBounds)
                };
                let points = route
                    .points
                    .into_iter()
                    .map(to_canvas)
                    .collect::<Result<_, _>>()?;
                let label_center = route.label_center.map(to_canvas).transpose()?;
                Ok(LayoutEdgeRoute::new(route.edge, points).with_label_center(label_center))
            })
            .collect::<Result<_, LayoutError>>()?;
        if self.tree_routes {
            work.charge(self.input.edges.len())?;
            // A route may join independently translated trees. Use the final canvas
            // centers after origin conversion and rounding, exactly as returned.
            let endpoint = |id| {
                let center = placements.nodes[&id];
                CanvasPoint::new(center.x as f32, center.y as f32)
            };
            for edge in self.input.edges {
                if edge.kind != EdgeKind::Reference {
                    edge_routes.push(LayoutEdgeRoute::new(
                        edge.id,
                        vec![endpoint(edge.source), endpoint(edge.target)],
                    ));
                }
            }
        }
        Ok(LayoutResult {
            timeline: placements
                .timeline
                .map(|plan| plan.finish(shift, work))
                .transpose()?,
            matrix: placements
                .matrix
                .map(|plan| plan.finish(shift, work))
                .transpose()?,
            nodes: nodes_out,
            edge_routes,
            bounds,
            resolved_sides: placements.resolved_sides,
            solved_containers: placements.sizes.into_keys().collect(),
            collapsed_containers,
            projected_containers,
            resting_positions,
            pinned_nodes,
            anchor_node: self.input.anchor,
            ..LayoutResult::default()
        })
    }
}

#[derive(Default)]
struct ProjectionOptions<'a> {
    direction: LayoutDirection,
    spacing: LayoutSpacing,
    margin: CanvasSize,
    include_containers: bool,
    compound: bool,
    supports_pins: bool,
    swimlanes: &'a [NodeId],
    include_branches: bool,
    tree: bool,
    hierarchical: bool,
    read_edges: bool,
    matrix: Option<&'a MatrixOptions>,
}

impl<'a> ProjectionOptions<'a> {
    fn matrix(options: &'a MatrixOptions, margin: CanvasSize) -> Self {
        Self {
            margin,
            matrix: Some(options),
            ..Self::default()
        }
    }

    fn for_request(request: &'a LayoutRequest) -> Self {
        let gaps = |nodesep, ranksep, edgesep| LayoutSpacing {
            nodesep,
            ranksep,
            edgesep,
        };
        match &request.algorithm {
            LayoutAlgorithm::Tree(options) => Self {
                spacing: gaps(options.node_gap, options.rank_gap, options.component_gap),
                margin: options.margin,
                include_containers: options.include_containers,
                supports_pins: true,
                tree: true,
                hierarchical: true,
                read_edges: options.source != TreeSource::BranchHierarchy,
                ..Self::default()
            },
            LayoutAlgorithm::Radial(options) => Self {
                direction: options.direction,
                spacing: gaps(options.node_gap, options.rank_gap, options.component_gap),
                margin: options.margin,
                include_containers: options.include_containers,
                supports_pins: true,
                hierarchical: true,
                read_edges: options.source != TreeSource::BranchHierarchy,
                ..Self::default()
            },
            LayoutAlgorithm::Freeform(options) => Self {
                direction: options.direction,
                spacing: gaps(options.node_gap, 0.0, 0.0),
                include_containers: options.include_containers,
                supports_pins: true,
                read_edges: true,
                ..Self::default()
            },
            LayoutAlgorithm::Timeline(options) => Self {
                direction: match options.axis {
                    crate::TimelineAxis::Horizontal => LayoutDirection::LeftToRight,
                    crate::TimelineAxis::Vertical => LayoutDirection::TopToBottom,
                },
                spacing: gaps(options.item_gap, options.track_gap, options.lane_gap),
                margin: options.margin,
                ..Self::default()
            },
            LayoutAlgorithm::Matrix(options) => Self::matrix(options, request.constraints.margin),
            LayoutAlgorithm::Shoal(options) => Self {
                direction: options.direction,
                spacing: options.spacing,
                margin: options.margin,
                include_containers: options.include_containers,
                compound: true,
                swimlanes: &options.swimlane_order,
                include_branches: options.include_branch_hierarchy,
                read_edges: true,
                ..Self::default()
            },
            LayoutAlgorithm::Grid(options) => Self {
                direction: options.direction,
                spacing: options.spacing,
                margin: options.margin,
                include_containers: options.include_containers,
                compound: true,
                read_edges: true,
                ..Self::default()
            },
            LayoutAlgorithm::Dagre(options) => Self {
                direction: options.direction,
                spacing: options.spacing,
                margin: options.margin,
                include_containers: options.include_containers,
                read_edges: true,
                ..Self::default()
            },
            LayoutAlgorithm::Force(options) => Self {
                direction: options.direction,
                spacing: gaps(options.node_gap, options.ideal_edge_length, 0.0),
                margin: options.margin,
                include_containers: options.include_containers,
                compound: true,
                supports_pins: true,
                read_edges: true,
                ..Self::default()
            },
        }
    }
}

fn expand_scope<'a, S: GraphSource + ?Sized>(
    source: &S,
    scope: &'a LayoutScope,
    hierarchical: bool,
    work: &mut WorkBudget,
) -> Result<Option<Cow<'a, BTreeSet<NodeId>>>, LayoutError> {
    let roots = match scope {
        LayoutScope::All => return Ok(None),
        LayoutScope::Nodes(ids) => return Ok(Some(Cow::Borrowed(ids))),
        LayoutScope::Branches(roots) => roots,
    };
    work.charge(roots.len())?;
    if roots.is_empty() {
        return Ok(Some(Cow::Owned(BTreeSet::new())));
    }
    let caps = source.index_capabilities();
    let indexed = caps.branch_children && caps.branch_summaries;
    let mut summary_targets = FxHashSet::default();
    let mut children = FxHashMap::<_, Vec<_>>::default();
    if !indexed {
        visit_document_nodes(source, None, work, |node, work| {
            if let Some(parent) = node.hierarchy_parent() {
                if hierarchical && let Some(summary) = node.branch_summary {
                    work.charge(summary.targets.len())?;
                    summary_targets.extend(summary.targets.iter().copied());
                }
                children.entry(parent).or_default().push(node.id);
            }
            Ok(())
        })?;
    }
    let mut pending = VecDeque::new();
    let mut visited = FxHashSet::default();
    // Cache both the component root and whether this path crosses a summary
    // dependency. Siblings share the ancestor suffix, not their own membership.
    let mut paths = FxHashMap::default();
    let mut missing = FxHashSet::default();
    let mut chain = Vec::new();
    let mut walking = FxHashSet::default();
    for &id in roots {
        if visited.contains(&id) {
            continue;
        }
        if !hierarchical {
            work.charge(1)?;
            visited.insert(id);
            pending.push_back(id);
            continue;
        }
        let mut cursor = id;
        let (component, mut dependent) = loop {
            if let Some(&cached) = paths.get(&cursor) {
                break cached;
            }
            if missing.contains(&cursor) || !walking.insert(cursor) {
                break (cursor, false);
            }
            work.charge(1)?;
            let Some(node) = source.node(cursor) else {
                missing.insert(cursor);
                walking.remove(&cursor);
                break (cursor, false);
            };
            let Some(parent) = node.hierarchy_parent() else {
                chain.push((cursor, false));
                break (cursor, false);
            };
            let target = if indexed {
                let mut found = false;
                let mut result = Ok(());
                source.for_each_summary_for_target(cursor, &mut |_| {
                    if result.is_ok() {
                        result = work.charge(1);
                        found = true;
                    }
                });
                result?;
                found
            } else {
                summary_targets.contains(&cursor)
            };
            chain.push((cursor, target || node.branch_summary.is_some()));
            cursor = parent;
        };
        for (node, dependency) in chain.drain(..).rev() {
            walking.remove(&node);
            dependent |= dependency;
            paths.insert(node, (component, dependent));
        }
        let root = if dependent { component } else { id };
        if paths.contains_key(&id) && visited.insert(root) {
            pending.push_back(root);
        }
    }
    let mut nodes = BTreeSet::new();
    while let Some(node) = pending.pop_front() {
        nodes.insert(node);
        let mut result = Ok(());
        let mut enqueue = |child| {
            // GraphSource visitors cannot break iteration. Stop allocating as soon
            // as a unique child cannot be charged to this pass.
            if result.is_ok() && visited.insert(child) {
                result = work.charge(1);
                if result.is_ok() {
                    pending.push_back(child);
                }
            }
        };
        if indexed {
            source.for_each_branch_child(Some(node), &mut enqueue);
            source.for_each_branch_summary_child(node, &mut enqueue);
        } else if let Some(ids) = children.remove(&node) {
            ids.into_iter().for_each(enqueue);
        }
        result?;
    }
    Ok(Some(Cow::Owned(nodes)))
}

fn prepare_sizes(
    sizes: &BTreeMap<NodeId, CanvasSize>,
    scope: Option<&BTreeSet<NodeId>>,
    work: &mut WorkBudget,
) -> Result<FxHashMap<NodeId, CanvasSize>, LayoutError> {
    if let Some(scope) = scope.filter(|scope| scope.len() < sizes.len()) {
        work.charge(scope.len())?;
        return Ok(scope
            .iter()
            .filter_map(|id| sizes.get(id).map(|&size| (*id, size)))
            .collect());
    }
    work.charge(sizes.len())?;
    Ok(sizes.iter().map(|(&id, &size)| (id, size)).collect())
}

fn validate_scoped_members<S: GraphSource + ?Sized>(
    source: &S,
    frames: Vec<NodeId>,
    selected: &FxHashSet<NodeId>,
    geometry: &LayoutGeometry,
    work: &mut WorkBudget,
) -> Result<(), LayoutError> {
    if frames.is_empty() {
        return Ok(());
    }
    let indexed = source.index_capabilities().container_children;
    let mut members = FxHashMap::<NodeId, Vec<NodeId>>::default();
    if !indexed {
        // Include hidden containers too, since their visible descendants must be checked.
        visit_document_nodes(source, None, work, |node, _| {
            if let Some(parent) = node.container {
                members.entry(parent).or_default().push(node.id);
            }
            Ok(())
        })?;
    }
    let mut pending: Vec<_> = frames.into_iter().map(|frame| (frame, false)).collect();
    let mut hidden = FxHashSet::default();
    while let Some((frame, hidden_parent)) = pending.pop() {
        let mut result = Ok(());
        let mut visit = |child| {
            if result.is_ok() {
                result = work.charge(1).and_then(|()| {
                    if !hidden_parent && selected.contains(&child) {
                        return Ok(());
                    }
                    if let Some(node) = source.node(child) {
                        if geometry.is_visible(&node) {
                            return Err(LayoutError::InvalidOptions(
                                "compound scope must include all visible members and their container chains",
                            ));
                        }
                        if node.is_container && hidden.insert(child) {
                            pending.push((child, true));
                        }
                    }
                    Ok(())
                });
            }
        };
        if indexed {
            source.for_each_container_child(frame, &mut visit);
        } else if let Some(children) = members.get(&frame) {
            children.iter().copied().for_each(visit);
        }
        result?;
    }
    Ok(())
}

fn visit_edges<S: GraphSource + ?Sized>(
    source: &S,
    work: &mut WorkBudget,
    mut visit: impl FnMut(EdgeFacts<'_>, &mut WorkBudget) -> Result<(), LayoutError>,
) -> Result<(), LayoutError> {
    let mut result = Ok(());
    let _ = source.try_for_each_edge(&mut |edge| {
        result = work.charge(1).and_then(|()| visit(edge, work));
        if result.is_err() {
            std::ops::ControlFlow::Break(())
        } else {
            std::ops::ControlFlow::Continue(())
        }
    });
    result
}

/// Caches the outermost fold at or above each visited container.
#[derive(Default)]
pub(crate) struct ContainerVisibility {
    folded: FxHashMap<NodeId, Option<NodeId>>,
    path: Vec<(NodeId, bool)>,
    visiting: FxHashSet<NodeId>,
}

impl ContainerVisibility {
    fn constraint_owner<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        id: NodeId,
        geometry: &LayoutGeometry,
        work: &mut WorkBudget,
    ) -> Result<NodeId, LayoutError> {
        let Some(node) = source.node(id) else {
            return Ok(id);
        };
        if self.is_visible(source, &node, geometry, work)? {
            return Ok(id);
        }
        let Some(owner) = self.collapsed_ancestor(source, &node, geometry, work)? else {
            return Ok(id);
        };
        Ok(source
            .node(owner)
            .filter(|owner| geometry.is_visible(owner))
            .map_or(id, |owner| owner.id))
    }

    pub(crate) fn visit_nodes<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        scope: Option<&BTreeSet<NodeId>>,
        geometry: &LayoutGeometry,
        work: &mut WorkBudget,
        mut visit: impl FnMut(NodeFacts<'_>, &mut WorkBudget) -> Result<(), LayoutError>,
    ) -> Result<(), LayoutError> {
        visit_document_nodes(source, scope, work, |node, work| {
            if self.is_visible(source, &node, geometry, work)? {
                visit(node, work)
            } else {
                Ok(())
            }
        })
    }

    pub(crate) fn is_visible<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        node: &NodeFacts<'_>,
        geometry: &LayoutGeometry,
        work: &mut WorkBudget,
    ) -> Result<bool, LayoutError> {
        if geometry.visible_nodes.is_some() || !geometry.is_visible(node) {
            return Ok(geometry.is_visible(node));
        }
        Ok(self
            .collapsed_ancestor(source, node, geometry, work)?
            .is_none())
    }

    pub(crate) fn edge_endpoints<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        edge: &EdgeFacts<'_>,
        geometry: &LayoutGeometry,
        work: &mut WorkBudget,
    ) -> Result<Option<(NodeId, NodeId)>, LayoutError> {
        if edge.hidden {
            return Ok(None);
        }
        let Some(from) = self.project_endpoint(source, edge.source, geometry, work)? else {
            return Ok(None);
        };
        let to = if edge.source == edge.target {
            from
        } else if let Some(to) = self.project_endpoint(source, edge.target, geometry, work)? {
            to
        } else {
            return Ok(None);
        };
        let proxied = from != edge.source || to != edge.target;
        Ok((from != to || !proxied).then_some((from, to)))
    }

    fn project_endpoint<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        id: NodeId,
        geometry: &LayoutGeometry,
        work: &mut WorkBudget,
    ) -> Result<Option<NodeId>, LayoutError> {
        if let Some(&proxy) = geometry.endpoint_proxies.get(&id) {
            return Ok(Some(proxy));
        }
        if geometry.visible_nodes.is_some() {
            return Ok(Some(id));
        }
        work.charge(1)?;
        let Some(node) = source.node(id).filter(|node| !node.hidden) else {
            return Ok(None);
        };
        Ok(Some(
            self.collapsed_ancestor(source, &node, geometry, work)?
                .unwrap_or(id),
        ))
    }

    fn collapsed_ancestor<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        node: &NodeFacts<'_>,
        geometry: &LayoutGeometry,
        work: &mut WorkBudget,
    ) -> Result<Option<NodeId>, LayoutError> {
        let Some(mut parent) = node.container else {
            return Ok(None);
        };
        let mut folded = loop {
            if let Some(&folded) = self.folded.get(&parent) {
                break folded;
            }
            if !self.visiting.insert(parent) {
                break None;
            }
            work.charge(1)?;
            let Some(owner) = source.node(parent) else {
                self.folded.insert(parent, None);
                break None;
            };
            self.path
                .push((parent, geometry.is_container_collapsed(&owner)));
            let Some(next) = owner.container else {
                break None;
            };
            parent = next;
        };
        self.visiting.clear();
        for (id, collapsed) in self.path.drain(..).rev() {
            folded = folded.or_else(|| collapsed.then_some(id));
            self.folded.insert(id, folded);
        }
        Ok(folded)
    }
}

pub(crate) fn visit_document_nodes<S: GraphSource + ?Sized>(
    source: &S,
    scope: Option<&BTreeSet<NodeId>>,
    work: &mut WorkBudget,
    mut visit: impl FnMut(NodeFacts<'_>, &mut WorkBudget) -> Result<(), LayoutError>,
) -> Result<(), LayoutError> {
    if let Some(scope) = scope {
        work.charge(scope.len())?;
        for &id in scope {
            if let Some(node) = source.node(id) {
                visit(node, work)?;
            }
        }
        return Ok(());
    }
    let mut result = Ok(());
    if work.is_limited()
        && let Some(count) = source.exact_node_count()
    {
        work.check_capacity(count)?;
    }
    let _ = source.try_for_each_node(&mut |node| {
        result = work.charge(1).and_then(|()| visit(node, work));
        if result.is_err() {
            std::ops::ControlFlow::Break(())
        } else {
            std::ops::ControlFlow::Continue(())
        }
    });
    result
}

#[cfg(feature = "shoal")]
fn port_constraint<S: GraphSource + ?Sized>(
    source: &S,
    anchor: jellyflow::EdgeAnchor,
    geometry: &LayoutGeometry,
) -> Option<PortConstraint> {
    use jellyflow::EdgeAnchor;

    match anchor {
        EdgeAnchor::NodeSide { side, ratio } => Some(PortConstraint {
            side,
            ratio: Some(if ratio.is_finite() {
                f64::from(ratio.clamp(0.0, 1.0))
            } else {
                0.5
            }),
        }),
        EdgeAnchor::Port(id) => source.port(id).map(|port| PortConstraint {
            side: geometry
                .port_anchors
                .get(&id)
                .map_or_else(|| port.resolved_side(), |anchor| anchor.position),
            ratio: Some(f64::from(
                geometry
                    .port_ratios
                    .get(&id)
                    .copied()
                    .filter(|r| r.is_finite())
                    .map(|r| r.clamp(0.0, 1.0))
                    .or_else(|| port.fallback_ratio.filter(|r| (0.0..=1.0).contains(r)))
                    .unwrap_or(0.5),
            )),
        }),
        EdgeAnchor::Floating(_) => None,
    }
}

fn validate_options(
    request: &LayoutRequest,
    projection: &ProjectionOptions<'_>,
) -> Result<(), LayoutError> {
    let ProjectionOptions {
        spacing, margin, ..
    } = projection;
    if let LayoutAlgorithm::Tree(options) = &request.algorithm {
        if !non_negative(options.summary_gap) {
            return Err(LayoutError::InvalidOptions(
                "summary_gap must be non-negative finite",
            ));
        }
        if options.root_rank_gap.is_some_and(|gap| !non_negative(gap)) {
            return Err(LayoutError::InvalidOptions(
                "root_rank_gap must be non-negative finite",
            ));
        }
    }
    if !request.geometry.default_node_size.is_positive_finite() {
        return Err(LayoutError::InvalidOptions(
            "default_node_size must be positive finite",
        ));
    }
    if ![margin.width, margin.height].into_iter().all(non_negative) {
        return Err(LayoutError::InvalidOptions(
            "margin must be non-negative finite",
        ));
    }
    if ![spacing.nodesep, spacing.ranksep, spacing.edgesep]
        .into_iter()
        .all(non_negative)
    {
        return Err(LayoutError::InvalidOptions(
            "spacing must be non-negative finite",
        ));
    }
    if !request.constraints.group_padding.is_valid() {
        return Err(LayoutError::InvalidOptions(
            "group_padding must be non-negative finite",
        ));
    }
    if request
        .constraints
        .container_fit
        .as_ref()
        .is_some_and(|fit| !fit.padding.is_valid())
    {
        return Err(LayoutError::InvalidOptions(
            "container fit padding must be non-negative finite",
        ));
    }
    Ok(())
}

fn non_negative(value: f32) -> bool {
    value.is_finite() && value >= 0.0
}

pub(crate) fn resolved_rect(
    node: &NodeFacts<'_>,
    node_sizes: &BTreeMap<NodeId, CanvasSize>,
    fallback: CanvasSize,
) -> Result<(CanvasRect, (f32, f32)), LayoutError> {
    let measured = node_sizes
        .get(&node.id)
        .copied()
        .filter(|size| size.is_positive_finite());
    expanded_rect(node, node.pos, node.sizing.resolve(measured, fallback))
}

pub(crate) struct ResolvedNodeRect {
    pub rect: CanvasRect,
    origin: (f32, f32),
    expanded_size: Option<CanvasSize>,
    projected_container: bool,
}

pub(crate) fn resolve_node_rect(
    node: &NodeFacts<'_>,
    measured: Option<CanvasSize>,
    geometry: &LayoutGeometry,
) -> Result<ResolvedNodeRect, LayoutError> {
    let collapsed = geometry.is_container_collapsed(node);
    let (expanded, origin, projected_container) =
        if let Some(&rect) = geometry.view_container_rects.get(&node.id) {
            if !node.is_container || !rect.is_positive_finite() {
                return Err(LayoutError::InvalidNodeGeometry(node.id));
            }
            (rect, normalized_origin(node.origin), true)
        } else {
            let (rect, origin) = expanded_rect(
                node,
                geometry.position_of(node),
                geometry.resolved_node_size(node, measured),
            )?;
            (rect, origin, false)
        };
    if !collapsed {
        return Ok(ResolvedNodeRect {
            rect: expanded,
            origin,
            expanded_size: None,
            projected_container,
        });
    }
    let size = geometry
        .collapsed_container_size(node, expanded.size)
        .unwrap_or(expanded.size);
    let rect = CanvasRect::new(expanded.origin, size);
    if !rect.is_positive_finite() {
        return Err(LayoutError::InvalidNodeGeometry(node.id));
    }
    Ok(ResolvedNodeRect {
        rect,
        origin,
        expanded_size: Some(expanded.size),
        projected_container,
    })
}

fn expanded_rect(
    node: &NodeFacts<'_>,
    pos: CanvasPoint,
    size: CanvasSize,
) -> Result<(CanvasRect, (f32, f32)), LayoutError> {
    let origin = normalized_origin(node.origin);
    let rect = rect_at(pos, size, origin).ok_or(LayoutError::InvalidNodeGeometry(node.id))?;
    Ok((rect, origin))
}

fn origin_offset(size: CanvasSize, origin: (f32, f32)) -> Point64 {
    Point64::new(
        f64::from(size.width) * (f64::from(origin.0) - 0.5),
        f64::from(size.height) * (f64::from(origin.1) - 0.5),
    )
}

#[cfg(feature = "force")]
pub(crate) fn rect_at_center(center: Point64, size: CanvasSize) -> Option<CanvasRect> {
    let top_left = center.offset(origin_offset(size, (0.0, 0.0)));
    let rect = CanvasRect::new(checked_point(top_left.x, top_left.y)?, size);
    rect.is_positive_finite().then_some(rect)
}

pub(crate) fn rect_at(
    pos: CanvasPoint,
    size: CanvasSize,
    origin: (f32, f32),
) -> Option<CanvasRect> {
    let top_left = checked_point(
        f64::from(pos.x) - f64::from(size.width) * f64::from(origin.0),
        f64::from(pos.y) - f64::from(size.height) * f64::from(origin.1),
    )?;
    let rect = CanvasRect::new(top_left, size);
    rect.is_positive_finite().then_some(rect)
}

pub(crate) fn placements_from_centers<'a>(
    centers: Centers,
    edges: impl IntoIterator<Item = &'a PreparedEdge>,
    frame: CoordinateFrame,
) -> Result<Placements, LayoutError> {
    let mut placements = Placements::new(centers, frame);
    for edge in edges {
        let source = *placements
            .nodes
            .get(&edge.source)
            .ok_or(LayoutError::MissingNodePosition(edge.source))?;
        let target = *placements
            .nodes
            .get(&edge.target)
            .ok_or(LayoutError::MissingNodePosition(edge.target))?;
        placements.edge_routes.push(Route64 {
            edge: edge.id,
            points: vec![source, target],
            label_center: None,
        });
    }
    Ok(placements)
}

pub(crate) fn checked_f32(value: f64) -> Option<f32> {
    (value.is_finite() && value >= f64::from(f32::MIN) && value <= f64::from(f32::MAX))
        .then_some(value as f32)
}

pub(crate) fn checked_point(x: f64, y: f64) -> Option<CanvasPoint> {
    Some(CanvasPoint::new(checked_f32(x)?, checked_f32(y)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{TimelineOptions, matrix, timeline};
    use jellyflow::{Graph, Node};

    #[cfg(feature = "shoal")]
    #[test]
    fn shoal_projects_distinct_port_estimates_and_stacked_labels() {
        use jellyflow::{Edge, HandlePosition, Port, PortDirection};

        let mut graph: Graph = Graph::new();
        let a = graph.add_node(Node::new("a", CanvasPoint::default(), ()));
        let b = graph.add_node(Node::new("b", CanvasPoint::default(), ()));
        let input = graph.add_port(Port::new(b, "in", PortDirection::In));
        let [(upper, first), (_, second)] =
            [("upper", 0.25), ("lower", 0.75)].map(|(name, ratio)| {
                let port = graph.add_port(
                    Port::new(a, name, PortDirection::Out)
                        .with_side(HandlePosition::Right)
                        .with_fallback_ratio(ratio),
                );
                (port, graph.add_edge(Edge::between_ports(a, port, b, input)))
            });
        let geometry = LayoutGeometry::default()
            .with_edge_label_sizes([(first, CanvasSize::new(1., 1.))])
            .with_edge_label_slot_size(first, 0, CanvasSize::new(30., 10.))
            .with_edge_label_slot_size(first, 2, CanvasSize::new(20., 15.));
        for (geometry, expected) in [
            (geometry.clone(), 0.25),
            (geometry.with_port_ratios([(upper, 0.125)]), 0.125),
        ] {
            let request = LayoutRequest::shoal().with_geometry(geometry);
            let run = PreparedRun::prepare(&graph, &request, &mut WorkBudget::new(None)).unwrap();
            let edge = |id| run.input.edges.iter().find(|edge| edge.id == id).unwrap();
            assert_eq!(edge(first).label_size, Some(CanvasSize::new(30., 25.)));
            for (id, ratio) in [(first, expected), (second, 0.75)] {
                let port = edge(id).ports.0.unwrap();
                assert_eq!(port.side, HandlePosition::Right);
                assert_eq!(port.ratio, Some(ratio));
                assert_eq!(edge(id).ports.1.unwrap().ratio, Some(0.5));
            }
        }
    }

    #[test]
    fn full_scans_break_on_the_first_unaffordable_visit() {
        use std::ops::ControlFlow;
        struct Stream(Graph);
        jellyflow::delegate_graph_source!(impl for Stream => |this| &this.0;
            overrides {
                fn for_each_node(&self, _: &mut dyn FnMut(NodeFacts<'_>)) { panic!("unbounded node scan") }
                fn for_each_edge(&self, _: &mut dyn FnMut(EdgeFacts<'_>)) { panic!("unbounded edge scan") }
                fn try_for_each_node(&self, visit: &mut dyn FnMut(NodeFacts<'_>) -> ControlFlow<()>) -> ControlFlow<()> {
                    visit(self.0.node(NodeId::from_u64(1)).unwrap())?;
                    panic!("node traversal continued after exhaustion")
                }
                fn try_for_each_edge(&self, visit: &mut dyn FnMut(EdgeFacts<'_>) -> ControlFlow<()>) -> ControlFlow<()> {
                    visit(self.0.edge(EdgeId::from_u64(1)).unwrap())?;
                    panic!("edge traversal continued after exhaustion")
                }
            }
        );
        let mut graph: Graph = Graph::new();
        let id = graph
            .add_node(Node::new("card", CanvasPoint::default(), ()).with_id(NodeId::from_u64(1)));
        graph.add_edge(jellyflow::Edge::between_nodes(id, id).with_id(EdgeId::from_u64(1)));
        let source = Stream(graph);
        let mut work = WorkBudget::new(Some(1));
        assert_eq!(
            visit_document_nodes(&source, None, &mut work, |_, work| work.charge(1)),
            Err(LayoutError::WorkBudgetExceeded)
        );
        assert_eq!(
            visit_edges(&source, &mut work, |_, _| panic!("over budget")),
            Err(LayoutError::WorkBudgetExceeded)
        );
    }

    #[test]
    fn finish_charges_node_projection_and_banded_geometry_from_the_remaining_budget() {
        let mut graph: Graph = Graph::new();
        for id in 1..=2 {
            graph.add_node(
                Node::new("card", CanvasPoint::default(), ())
                    .with_id(NodeId::from_u64(id))
                    .with_fixed_size(CanvasSize::new(40., 30.)),
            );
        }
        for request in [
            LayoutRequest::timeline(TimelineOptions::default()).with_edge_routes(false),
            LayoutRequest::matrix(MatrixOptions::default()).with_edge_routes(false),
        ] {
            for steps in [0, 4] {
                let mut work = WorkBudget::new(None);
                let prepared = PreparedRun::prepare(&graph, &request, &mut work).unwrap();
                let placements = match &request.algorithm {
                    LayoutAlgorithm::Timeline(options) => {
                        timeline::run(&prepared.input, options, &mut work)
                    }
                    LayoutAlgorithm::Matrix(options) => {
                        matrix::run(&prepared.input, options, &mut work)
                    }
                    _ => unreachable!(),
                }
                .unwrap();
                assert_eq!(
                    prepared.finish(placements, &mut WorkBudget::new(Some(steps))),
                    Err(LayoutError::BudgetExceeded)
                );
            }
        }
    }

    #[test]
    fn finish_charges_route_points_before_converting_them() {
        let graph: Graph = Graph::new();
        let mut work = WorkBudget::new(None);
        let prepared = PreparedRun::prepare(&graph, &LayoutRequest::default(), &mut work).unwrap();
        let mut placements = Placements::new(
            Centers::default(),
            CoordinateFrame::PreserveCanvasCoordinates,
        );
        placements.edge_routes.push(Route64 {
            edge: EdgeId::from_u64(1),
            points: vec![Point64::default(); 4096],
            label_center: None,
        });
        assert_eq!(
            prepared.finish(placements, &mut WorkBudget::new(Some(4096))),
            Err(LayoutError::BudgetExceeded)
        );
    }
}
