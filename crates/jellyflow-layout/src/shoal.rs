use rustc_hash::{FxHashMap, FxHashSet};
use std::borrow::Cow;

use jellyflow::{
    CanvasRect, CanvasSize, EdgeAnchor, EdgeId, FloatingStrategy, GraphSource, HandlePosition,
    NodeId, resolve_anchor_position,
};
use kernel::ortho::{OrthogonalSpan, SpanRouteRequest, route_spans};
use merman_layout_shoal as kernel;

use crate::flextree::dense_len;
use crate::projection::{
    Centers, ContainerVisibility, CoordinateFrame, Placements, Point64, PortConstraint,
    PreparedEdge, PreparedInput, Route64, checked_f32, checked_point, resolve_node_rect,
};
use crate::work::WorkBudget;
use crate::{
    EdgeRouteRequest, EdgeRouteResult, LayoutDirection, LayoutEdgeRoute, LayoutError,
    LayoutGeometry, ShoalOptions,
};

/// Reusable Shoal DAG solver storage for repeated layout passes.
#[derive(Default)]
pub(crate) struct ShoalScratch {
    solver: kernel::LayoutScratch,
}

impl ShoalScratch {
    pub(crate) fn solve(
        &mut self,
        input: &PreparedInput,
        options: &ShoalOptions,
        work: &mut WorkBudget,
    ) -> Result<Placements, LayoutError> {
        solve(
            input,
            &options.swimlane_order,
            options.include_branch_hierarchy,
            work,
            |graph, options, work| {
                kernel::layout_geometry_with_control(graph, options, &mut self.solver, work)
                    .map_err(map_error)
            },
        )
    }
}

pub(crate) fn card_grid(
    input: &PreparedInput,
    work: &mut WorkBudget,
) -> Result<Placements, LayoutError> {
    use kernel::card_grid::{CardGridLayout, CardGridOptions};

    solve(input, &[], false, work, |graph, options, work| {
        let result = kernel::card_grid::layout(graph, options, CardGridOptions::default(), work)
            .map_err(map_error)?;
        match result {
            CardGridLayout::Placed(candidate) => Ok(candidate.geometry),
            CardGridLayout::NeedsPortSpan {
                wider: Some(candidate),
                ..
            } => Ok(candidate.geometry),
            CardGridLayout::NeedsPortSpan { .. } => Err(LayoutError::AlgorithmFailed(
                "Shoal CardGrid requires larger port spans".into(),
            )),
        }
    })
}

fn solve(
    input: &PreparedInput,
    swimlanes: &[NodeId],
    include_branches: bool,
    work: &mut WorkBudget,
    run: impl FnOnce(
        &kernel::Graph,
        &kernel::Options,
        &mut WorkBudget,
    ) -> Result<kernel::LayoutGeometry, LayoutError>,
) -> Result<Placements, LayoutError> {
    let mut projected = CompoundGraph::prepare(input, swimlanes, include_branches, work)?;
    if projected.graph.nodes.is_empty() && projected.graph.groups.is_empty() {
        return Ok(Placements::new(
            Centers::default(),
            CoordinateFrame::NormalizeToMargin,
        ));
    }
    projected.graph.direction = match input.direction {
        LayoutDirection::TopToBottom => kernel::Direction::Down,
        LayoutDirection::BottomToTop => kernel::Direction::Up,
        LayoutDirection::LeftToRight => kernel::Direction::Right,
        LayoutDirection::RightToLeft => kernel::Direction::Left,
    };
    let mut options = kernel::Options::default();
    options.spacing.node = f64::from(input.spacing.nodesep);
    options.spacing.rank = f64::from(input.spacing.ranksep);
    options.spacing.edge = f64::from(input.spacing.edgesep);
    options.spacing.component = options.spacing.node.max(options.spacing.edge);
    options.routing = kernel::RoutingStyle::Orthogonal;

    let solved = run(&projected.graph, &options, work)?;
    projected.into_placements(solved, options.spacing.edge, work)
}

struct CompoundGraph<'a> {
    graph: kernel::Graph,
    nodes: Vec<NodeId>,
    groups: Vec<Option<NodeId>>,
    edges: &'a [PreparedEdge],
}

impl<'a> CompoundGraph<'a> {
    fn prepare(
        input: &'a PreparedInput,
        swimlanes: &[NodeId],
        include_branches: bool,
        work: &mut WorkBudget,
    ) -> Result<Self, LayoutError> {
        work.charge(input.nodes.len())?;
        work.charge(input.edges.len())?;
        work.charge(swimlanes.len())?;
        let mut graph = kernel::Graph::default();
        let (mut nodes, mut groups) = (Vec::new(), Vec::new());
        let mut endpoints =
            FxHashMap::with_capacity_and_hasher(input.nodes.len(), Default::default());
        let mut lane_candidates = FxHashMap::default();
        let listed_lanes: FxHashSet<_> = swimlanes.iter().copied().collect();
        let limit = dense_len(input.nodes.len())?;
        for node in &input.nodes {
            let endpoint = if node.is_group {
                let id = kernel::GroupId(groups.len() as u32);
                groups.push(Some(node.id));
                if !swimlanes.is_empty() && node.container.is_none() {
                    lane_candidates.insert(node.id, id);
                }
                kernel::Endpoint::Group(id)
            } else {
                let id = kernel::NodeId(nodes.len() as u32);
                nodes.push(node.id);
                kernel::Endpoint::Node(id)
            };
            endpoints.insert(node.id, endpoint);
        }
        let mut group_has_members = vec![false; groups.len()];
        for node in &input.nodes {
            if let Some(kernel::Endpoint::Group(group)) =
                node.container.and_then(|id| endpoints.get(&id))
            {
                group_has_members[group.0 as usize] = true;
            }
        }
        let padding = input.group_padding;
        let mut header_groups = Vec::new();
        for (seq, node) in (0..limit).zip(&input.nodes) {
            let parent = match node.container.and_then(|id| endpoints.get(&id)) {
                Some(kernel::Endpoint::Group(group)) => Some(*group),
                _ => None,
            };
            let size = kernel::Size {
                width: f64::from(node.size.width),
                height: f64::from(node.size.height),
            };
            if let kernel::Endpoint::Group(group) = endpoints[&node.id] {
                let mut spec = kernel::GroupSpec::new(seq);
                spec.parent = parent;
                // Containers with members should shrink/hug their laid-out members cleanly rather
                // than locking onto stale pre-layout dimensions; empty frames preserve their size.
                spec.min_size = if group_has_members[group.0 as usize] {
                    kernel::Size {
                        width: 0.0,
                        height: 0.0,
                    }
                } else {
                    size
                };
                spec.padding = kernel::Insets {
                    top: f64::from(padding.top),
                    right: f64::from(padding.right),
                    bottom: f64::from(padding.bottom),
                    left: f64::from(padding.left),
                };
                graph.groups.push(spec);
            } else {
                let mut spec = kernel::NodeSpec::new(size, seq);
                spec.parent = if let Some(expanded) = node.expanded_size
                    && node.extent == jellyflow::NodeExtent::Container
                    && parent.is_some()
                {
                    // Reserve the hidden body on the trailing sides. Edges still target the header.
                    let group = kernel::GroupId(groups.len() as u32);
                    groups.push(None);
                    let mut wrapper = kernel::GroupSpec::new(seq);
                    wrapper.parent = parent;
                    wrapper.padding = kernel::Insets {
                        top: 0.0,
                        left: 0.0,
                        right: (f64::from(expanded.width) - size.width).max(0.0),
                        bottom: (f64::from(expanded.height) - size.height).max(0.0),
                    };
                    header_groups.push(wrapper);
                    Some(group)
                } else if node.expanded_size.is_some()
                    && node.container.is_none()
                    && listed_lanes.contains(&node.id)
                {
                    // Lanes require group IDs. Wrap the header for placement while keeping
                    // its edge endpoint and size on the leaf node.
                    let group = kernel::GroupId(groups.len() as u32);
                    groups.push(None);
                    header_groups.push(kernel::GroupSpec::new(seq));
                    lane_candidates.insert(node.id, group);
                    Some(group)
                } else {
                    parent
                };
                graph.nodes.push(spec);
            }
        }
        graph.groups.extend(header_groups);
        for lane in swimlanes {
            let Some(group) = lane_candidates.remove(lane) else {
                return Err(LayoutError::InvalidOptions(
                    "swimlane_order must name distinct visible root containers in the layout",
                ));
            };
            graph.lane_order.push(group);
        }
        if !swimlanes.is_empty()
            && (graph
                .groups
                .iter()
                .filter(|group| group.parent.is_none())
                .count()
                != swimlanes.len()
                || graph.nodes.iter().any(|node| node.parent.is_none()))
        {
            return Err(LayoutError::InvalidOptions(
                "swimlane_order must cover every root container and every card must belong to a lane",
            ));
        }
        let size_of = |endpoint| match endpoint {
            kernel::Endpoint::Node(id) => graph.nodes[id.0 as usize].size,
            kernel::Endpoint::Group(id) => graph.groups[id.0 as usize].min_size,
        };
        for edge in &input.edges {
            let mut spec = kernel::EdgeSpec::new(endpoints[&edge.source], endpoints[&edge.target]);
            spec.source_port = port_hint(edge.ports.0, size_of(spec.source));
            spec.target_port = port_hint(edge.ports.1, size_of(spec.target));
            spec.label = edge.label_size.map(|size| kernel::Size {
                width: f64::from(size.width),
                height: f64::from(size.height),
            });
            graph.edges.push(spec);
        }
        // Keep authored edges as a prefix. Virtual links have no document ID or route.
        if include_branches {
            work.charge(input.nodes.len())?;
            let authored: FxHashSet<_> = input
                .edges
                .iter()
                .filter(|edge| edge.kind != jellyflow::EdgeKind::Reference)
                .map(|edge| (edge.source, edge.target))
                .collect();
            for node in &input.nodes {
                if let Some(parent) = node.branch_parent
                    && let Some(&source) = endpoints.get(&parent)
                    && !authored.contains(&(parent, node.id))
                {
                    graph
                        .edges
                        .push(kernel::EdgeSpec::new(source, endpoints[&node.id]));
                }
            }
        }
        Ok(Self {
            graph,
            nodes,
            groups,
            edges: input.route_edges(),
        })
    }

    fn into_placements(
        self,
        solved: kernel::LayoutGeometry,
        separation: f64,
        work: &mut WorkBudget,
    ) -> Result<Placements, LayoutError> {
        if let Some(edge) = solved
            .truncated_routes
            .iter()
            .find_map(|cut| self.edges.get(cut.edge.0 as usize).map(|edge| edge.id))
        {
            return Err(LayoutError::AlgorithmFailed(format!(
                "Shoal truncated the route for edge {edge} at a container boundary"
            )));
        }
        if self.nodes.len() != solved.nodes.len()
            || self.groups.len() != solved.groups.len()
            || self.graph.edges.len() != solved.edges.len()
        {
            return Err(LayoutError::AlgorithmFailed(
                "Shoal returned incomplete geometry".into(),
            ));
        }
        let mut placements = Placements::new(
            Centers::with_capacity_and_hasher(
                self.nodes.len() + self.groups.len(),
                Default::default(),
            ),
            CoordinateFrame::NormalizeToMargin,
        );
        for (&node, rect) in self.nodes.iter().zip(&solved.nodes) {
            let center = rect.center();
            placements
                .nodes
                .insert(node, Point64::new(center.x, center.y));
        }
        for (&node, group) in self.groups.iter().zip(&solved.groups) {
            let Some(node) = node else { continue };
            let center = group.rect.center();
            placements
                .nodes
                .insert(node, Point64::new(center.x, center.y));
            let size = checked_size(group.rect.width, group.rect.height)
                .ok_or(LayoutError::InvalidNodeGeometry(node))?;
            placements.sizes.insert(node, size);
        }
        let mut obstacles = None;
        for (index, edge) in self.edges.iter().enumerate() {
            let route = self.route(index, &solved, &mut obstacles, separation, work)?;
            // A replacement polyline no longer has Shoal's label clearance guarantees.
            let label_center = match &route {
                Cow::Borrowed(_) => solved.edges[index]
                    .label_center
                    .map(|p| Point64::new(p.x, p.y)),
                Cow::Owned(_) => None,
            };
            placements.edge_routes.push(Route64 {
                label_center,
                edge: edge.id,
                points: route
                    .iter()
                    .map(|point| Point64::new(point.x, point.y))
                    .collect(),
            });
        }
        Ok(placements)
    }

    fn route<'geometry>(
        &self,
        index: usize,
        solved: &'geometry kernel::LayoutGeometry,
        obstacles: &mut Option<Vec<kernel::Rect>>,
        separation: f64,
        work: &mut WorkBudget,
    ) -> Result<Cow<'geometry, [kernel::RoutePoint]>, LayoutError> {
        let spec = self.graph.edges[index];
        let edge = self.edges[index];
        let route = &solved.edges[index];
        let [first, .., last] = route.points.as_slice() else {
            return Err(LayoutError::AlgorithmFailed(format!(
                "Shoal returned an incomplete route for edge {}",
                edge.id
            )));
        };
        work.charge(route.points.len())?;
        if edge.ports.0.and_then(|port| port.ratio).is_none()
            && edge.ports.1.and_then(|port| port.ratio).is_none()
        {
            return Ok(Cow::Borrowed(&route.points));
        }
        let bounds = |endpoint| match endpoint {
            kernel::Endpoint::Node(id) => solved.nodes[id.0 as usize],
            kernel::Endpoint::Group(id) => solved.groups[id.0 as usize].rect,
        };
        let start = Terminal::solved(bounds(spec.source), *first, route.ports.0, edge.ports.0);
        let end = Terminal::solved(bounds(spec.target), *last, route.ports.1, edge.ports.1);
        if near_knot(start.point, *first) && near_knot(end.point, *last) {
            return Ok(Cow::Borrowed(&route.points));
        }
        if obstacles.is_none() {
            work.charge(solved.nodes.len())?;
        }
        let obstacles = obstacles.get_or_insert_with(|| solved.nodes.clone());
        let start = Terminal {
            inward: self.encloses(spec.source, spec.target, work)?,
            ..start
        };
        let end = Terminal {
            inward: self.encloses(spec.target, spec.source, work)?,
            ..end
        };
        let endpoints = [spec.source, spec.target].map(|endpoint| match endpoint {
            kernel::Endpoint::Node(id) => Some(id.0 as usize),
            kernel::Endpoint::Group(_) => None,
        });
        let mut job = PlacedEdge::new(
            edge.id,
            [start, end],
            endpoints,
            edge.source == edge.target,
            separation,
        );
        with_other_cards(obstacles, endpoints, |obstacles| {
            route_batch(
                std::slice::from_mut(&mut job),
                obstacles,
                &[],
                &mut Vec::new(),
                separation,
                work,
            )
        })?;
        Ok(Cow::Owned(job.points))
    }

    fn encloses(
        &self,
        outer: kernel::Endpoint,
        inner: kernel::Endpoint,
        work: &mut WorkBudget,
    ) -> Result<bool, LayoutError> {
        let kernel::Endpoint::Group(outer) = outer else {
            return Ok(false);
        };
        let mut current = match inner {
            kernel::Endpoint::Node(id) => self.graph.nodes[id.0 as usize].parent,
            kernel::Endpoint::Group(id) => self.graph.groups[id.0 as usize].parent,
        };
        for _ in 0..self.groups.len() {
            let Some(parent) = current else { break };
            work.charge(1)?;
            if parent == outer {
                return Ok(true);
            }
            current = self.graph.groups[parent.0 as usize].parent;
        }
        Ok(false)
    }
}

fn checked_size(width: f64, height: f64) -> Option<CanvasSize> {
    let size = CanvasSize::new(checked_f32(width)?, checked_f32(height)?);
    size.is_positive_finite().then_some(size)
}

fn map_error(error: kernel::LayoutError) -> LayoutError {
    match error {
        kernel::LayoutError::Work(kernel::WorkError::Interrupted) => {
            LayoutError::WorkBudgetExceeded
        }
        _ => LayoutError::AlgorithmFailed(format!("Shoal: {error}")),
    }
}

fn port_hint(port: Option<PortConstraint>, size: kernel::Size) -> kernel::PortSideHint {
    let Some(port) = port else {
        return kernel::PortSideHint::Auto;
    };
    let side = shoal_side(port.side);
    let Some(ratio) = port.ratio else {
        return kernel::PortSideHint::Side(side);
    };
    let length = match side.axis() {
        kernel::Axis::Horizontal => size.height,
        kernel::Axis::Vertical => size.width,
    };
    kernel::PortSideHint::FixedOffset {
        side,
        offset: length * (ratio - 0.5),
    }
}

fn shoal_side(side: HandlePosition) -> kernel::Side {
    match side {
        HandlePosition::Top => kernel::Side::Top,
        HandlePosition::Right => kernel::Side::Right,
        HandlePosition::Bottom => kernel::Side::Bottom,
        HandlePosition::Left => kernel::Side::Left,
    }
}

pub(crate) fn route_edges<S: GraphSource + ?Sized>(
    source: &S,
    request: &EdgeRouteRequest,
) -> Result<EdgeRouteResult, LayoutError> {
    let geometry = &request.geometry;
    if !geometry.default_node_size.is_positive_finite() {
        return Err(LayoutError::InvalidOptions(
            "default_node_size must be positive finite",
        ));
    }
    if !request.separation.is_finite() || request.separation < 0.0 {
        return Err(LayoutError::InvalidOptions(
            "edge separation must be non-negative finite",
        ));
    }
    if request.edges.is_empty() {
        return Ok(EdgeRouteResult::default());
    }
    let mut work = WorkBudget::new(request.budget.max_work_steps);
    let mut cards = FxHashMap::default();
    let mut obstacles = Vec::new();
    let mut visibility = ContainerVisibility::default();
    visibility.visit_nodes(
        source,
        geometry.visible_nodes.as_ref(),
        geometry,
        &mut work,
        |node, _| {
            if !node.is_container || geometry.is_container_collapsed(&node) {
                let rect =
                    resolve_node_rect(&node, geometry.node_sizes.get(&node.id).copied(), geometry)?
                        .rect;
                cards.insert(
                    node.id,
                    EndpointRect {
                        rect,
                        card_index: Some(obstacles.len()),
                    },
                );
                obstacles.push(shoal_rect(rect));
            }
            Ok(())
        },
    )?;
    work.charge(obstacles.len())?;
    let separation = f64::from(request.separation);
    let mut jobs = Vec::new();
    let mut seen = FxHashSet::default();
    for &id in &request.edges {
        work.charge(1)?;
        let Some(edge) = source
            .edge(id)
            .filter(|edge| !edge.hidden && seen.insert(id))
        else {
            continue;
        };
        let Some((from, to)) = visibility.edge_endpoints(source, &edge, geometry, &mut work)?
        else {
            continue;
        };
        let Some(start_box) =
            endpoint_rect(source, &cards, from, geometry, &mut visibility, &mut work)?
        else {
            continue;
        };
        let Some(end_box) =
            endpoint_rect(source, &cards, to, geometry, &mut visibility, &mut work)?
        else {
            continue;
        };
        let resolve = |rect, anchor: EdgeAnchor, other, default_side, inward| {
            let port = anchor.port_id();
            let fallback = port
                .and_then(|port| source.port(port))
                .map_or(default_side, |port| port.resolved_side());
            let measured = port
                .and_then(|port| geometry.port_anchors.get(&port))
                .copied();
            let attachment = resolve_anchor_position(rect, anchor, other, measured, fallback)
                .filter(|anchor| anchor.point.is_finite())
                .ok_or_else(|| {
                    LayoutError::AlgorithmFailed(format!("invalid endpoint for edge {id}"))
                })?;
            let side = shoal_side(attachment.position);
            Ok::<_, LayoutError>(Terminal {
                rect: shoal_rect(rect),
                point: kernel::RoutePoint::new(
                    f64::from(attachment.point.x),
                    f64::from(attachment.point.y),
                    side.axis(),
                ),
                side,
                inward,
            })
        };
        let self_loop = from == to;
        let proxy_anchor = EdgeAnchor::Floating(FloatingStrategy::NearestSide);
        let start = resolve(
            start_box.rect,
            if from == edge.source {
                edge.source_anchor
            } else {
                proxy_anchor
            },
            end_box.rect,
            HandlePosition::Right,
            start_box.card_index.is_none()
                && !self_loop
                && is_container_ancestor(source, from, to, &mut work)?,
        )?;
        let end = resolve(
            end_box.rect,
            if to == edge.target {
                edge.target_anchor
            } else {
                proxy_anchor
            },
            start_box.rect,
            HandlePosition::Left,
            end_box.card_index.is_none()
                && !self_loop
                && is_container_ancestor(source, to, from, &mut work)?,
        )?;
        jobs.push(PlacedEdge::new(
            id,
            [start, end],
            [start_box.card_index, end_box.card_index],
            self_loop,
            separation,
        ));
    }

    // Each completed job owns its trail. Disjoint mutable chunks let later batches
    // borrow every earlier path without rebuilding a list of slices per edge.
    let mut trails = Vec::new();
    let mut spans = Vec::new();
    let mut routes = Vec::new();
    for batch in jobs.chunk_by_mut(PlacedEdge::compatible) {
        with_other_cards(&mut obstacles, batch[0].excluded, |obstacles| {
            route_batch(batch, obstacles, &trails, &mut spans, separation, &mut work)
        })?;
        for job in batch {
            let mut canvas = job
                .points
                .iter()
                .map(|point| checked_point(point.x, point.y).ok_or(LayoutError::InvalidBounds))
                .collect::<Result<Vec<_>, _>>()?;
            canvas.dedup();
            if canvas.len() < 2
                || (job.self_loop
                    && (!canvas.iter().any(|p| p.x != canvas[0].x)
                        || !canvas.iter().any(|p| p.y != canvas[0].y)))
            {
                return Err(unroutable(job.id));
            }
            routes.push(LayoutEdgeRoute::new(job.id, canvas));
            trails.push(job.points.as_slice());
        }
    }
    Ok(EdgeRouteResult { routes })
}

#[derive(Clone, Copy)]
struct EndpointRect {
    rect: CanvasRect,
    card_index: Option<usize>,
}

fn endpoint_rect<S: GraphSource + ?Sized>(
    source: &S,
    cards: &FxHashMap<NodeId, EndpointRect>,
    node: NodeId,
    geometry: &LayoutGeometry,
    visibility: &mut ContainerVisibility,
    work: &mut WorkBudget,
) -> Result<Option<EndpointRect>, LayoutError> {
    if let Some(&endpoint) = cards.get(&node) {
        return Ok(Some(endpoint));
    }
    let Some(node) = source.node(node).filter(|node| node.is_container) else {
        return Ok(None);
    };
    if !visibility.is_visible(source, &node, geometry, work)? {
        return Ok(None);
    }
    let rect = resolve_node_rect(&node, geometry.node_sizes.get(&node.id).copied(), geometry)?.rect;
    Ok(Some(EndpointRect {
        rect,
        card_index: None,
    }))
}

// Remove terminal cards from the shared guide list for this span. Terminals get their own
// clearance as blockers. Restore the removals in reverse order to keep both the indices and
// the original obstacle order stable across spans, including when a span fails.
fn with_other_cards<R>(
    obstacles: &mut Vec<kernel::Rect>,
    mut endpoints: [Option<usize>; 2],
    route: impl FnOnce(&[kernel::Rect]) -> R,
) -> R {
    endpoints.sort_unstable_by(|a, b| b.cmp(a));
    let [first, second] = endpoints;
    let second = second.filter(|index| Some(*index) != first);
    let removed =
        [first, second].map(|index| index.map(|index| (index, obstacles.swap_remove(index))));
    let result = route(obstacles);
    for (index, rect) in removed.into_iter().rev().flatten() {
        let last = obstacles.len();
        obstacles.push(rect);
        obstacles.swap(index, last);
    }
    result
}

fn is_container_ancestor<S: GraphSource + ?Sized>(
    source: &S,
    frame: NodeId,
    node: NodeId,
    work: &mut WorkBudget,
) -> Result<bool, LayoutError> {
    let mut seen = FxHashSet::default();
    let mut current = node;
    while seen.insert(current) {
        work.charge(1)?;
        let Some(parent) = source.node(current).and_then(|node| node.container) else {
            break;
        };
        if parent == frame {
            return Ok(true);
        }
        current = parent;
    }
    Ok(false)
}

fn shoal_rect(rect: CanvasRect) -> kernel::Rect {
    let x = f64::from(rect.left());
    let y = f64::from(rect.top());
    kernel::Rect {
        x,
        y,
        width: f64::from(rect.right()) - x,
        height: f64::from(rect.bottom()) - y,
    }
}

#[derive(Clone, Copy)]
struct Terminal {
    rect: kernel::Rect,
    point: kernel::RoutePoint,
    side: kernel::Side,
    inward: bool,
}

impl Terminal {
    fn solved(
        rect: kernel::Rect,
        point: kernel::RoutePoint,
        side: kernel::Side,
        port: Option<PortConstraint>,
    ) -> Self {
        let (point, side) = port
            .and_then(|port| Some((shoal_side(port.side), port.ratio?)))
            .map_or((point, side), |(side, ratio)| {
                let x = rect.x + rect.width * ratio;
                let y = rect.y + rect.height * ratio;
                let (x, y) = match side {
                    kernel::Side::Top => (x, rect.y),
                    kernel::Side::Right => (rect.x + rect.width, y),
                    kernel::Side::Bottom => (x, rect.y + rect.height),
                    kernel::Side::Left => (rect.x, y),
                };
                (kernel::RoutePoint::new(x, y, side.axis()), side)
            });
        Self {
            rect,
            point,
            side,
            inward: false,
        }
    }

    fn lead(self, clearance: f64) -> (kernel::RoutePoint, kernel::Side) {
        let mut knot = self.point;
        let r = self.rect;
        let (coord, boundary, side) = match (self.side, self.inward) {
            (kernel::Side::Top, false) => (&mut knot.y, r.y, kernel::Side::Top),
            (kernel::Side::Top, true) => (&mut knot.y, r.y, kernel::Side::Bottom),
            (kernel::Side::Right, false) => (&mut knot.x, r.x + r.width, kernel::Side::Right),
            (kernel::Side::Right, true) => (&mut knot.x, r.x + r.width, kernel::Side::Left),
            (kernel::Side::Bottom, false) => (&mut knot.y, r.y + r.height, kernel::Side::Bottom),
            (kernel::Side::Bottom, true) => (&mut knot.y, r.y + r.height, kernel::Side::Top),
            (kernel::Side::Left, false) => (&mut knot.x, r.x, kernel::Side::Left),
            (kernel::Side::Left, true) => (&mut knot.x, r.x, kernel::Side::Right),
        };
        *coord = match side {
            kernel::Side::Top | kernel::Side::Left => coord.min(boundary - clearance),
            kernel::Side::Right | kernel::Side::Bottom => coord.max(boundary + clearance),
        };
        (knot, side)
    }
}

struct PlacedEdge {
    id: EdgeId,
    terminals: [Terminal; 2],
    excluded: [Option<usize>; 2],
    blockers: [Option<kernel::Rect>; 2],
    self_loop: bool,
    span: OrthogonalSpan,
    loop_step: Option<f64>,
    points: Vec<kernel::RoutePoint>,
}

impl PlacedEdge {
    fn new(
        id: EdgeId,
        [start, end]: [Terminal; 2],
        mut excluded: [Option<usize>; 2],
        self_loop: bool,
        separation: f64,
    ) -> Self {
        excluded.sort_unstable();
        let clearance = separation * 0.5;
        let minimum = if self_loop {
            // Use the wider adjacent f32 interval at a power-of-two boundary.
            [start.point.x, start.point.y, end.point.x, end.point.y]
                .into_iter()
                .map(|v| {
                    let v = v.abs() as f32;
                    f64::from(v.next_up()) - f64::from(v)
                })
                .fold(1.0, f64::max)
        } else {
            0.0
        };
        let span = OrthogonalSpan {
            start: start.lead(clearance.max(minimum)),
            end: end.lead(clearance.max(minimum)),
        };
        let loop_step =
            (self_loop && near_knot(span.start.0, span.end.0)).then_some(separation.max(minimum));
        Self {
            id,
            terminals: [start, end],
            excluded,
            blockers: [
                (!start.inward).then_some(start.rect),
                (!end.inward && !self_loop).then_some(end.rect),
            ],
            self_loop,
            span,
            loop_step,
            points: Vec::new(),
        }
    }

    fn compatible(&self, next: &Self) -> bool {
        self.loop_step.is_none()
            && next.loop_step.is_none()
            && self.excluded == next.excluded
            && (self.blockers == next.blockers
                || self.blockers == [next.blockers[1], next.blockers[0]])
    }

    fn check_leads(
        &self,
        obstacles: &[kernel::Rect],
        clearance: f64,
        work: &mut WorkBudget,
    ) -> Result<(), LayoutError> {
        let [start, end] = self.terminals;
        let span = self.span;
        work.charge(obstacles.len())?;
        if obstacles.iter().any(|&rect| {
            crosses_interior(start.point, span.start.0, rect, clearance)
                || crosses_interior(span.end.0, end.point, rect, clearance)
        }) || (!self.self_loop
            && ((!end.inward && crosses_interior(start.point, span.start.0, end.rect, 0.0))
                || (!start.inward && crosses_interior(span.end.0, end.point, start.rect, 0.0))))
        {
            return Err(unroutable(self.id));
        }
        Ok(())
    }

    fn finish(
        &mut self,
        inner: Option<Vec<kernel::RoutePoint>>,
        work: &mut WorkBudget,
    ) -> Result<(), LayoutError> {
        let inner = inner.ok_or_else(|| unroutable(self.id))?;
        work.charge(inner.len())?;
        self.points.reserve(inner.len() + 2);
        self.points.push(self.terminals[0].point);
        self.points.extend(inner);
        self.points.push(self.terminals[1].point);
        self.points.dedup_by(|a, b| a.x == b.x && a.y == b.y);
        Ok(())
    }
}

fn route_batch(
    batch: &mut [PlacedEdge],
    obstacles: &[kernel::Rect],
    trails: &[&[kernel::RoutePoint]],
    spans: &mut Vec<OrthogonalSpan>,
    separation: f64,
    work: &mut WorkBudget,
) -> Result<(), LayoutError> {
    let clearance = separation * 0.5;
    spans.clear();
    for job in batch.iter() {
        job.check_leads(obstacles, clearance, work)?;
        spans.push(job.span);
    }
    let first = &mut batch[0];
    if let Some(step) = first.loop_step {
        let inner = rectangular_loop(first.span.start, step, obstacles, clearance, work)?;
        return first.finish(inner, work);
    }
    let blockers: Vec<_> = first.blockers.into_iter().flatten().collect();
    let mut request = SpanRouteRequest::new(obstacles, spans, separation);
    request.blockers = &blockers;
    request.parallel_spacing = separation;
    request.trails = trails;
    let paths = route_spans(&request, work).map_err(map_error)?;
    for (job, path) in batch.iter_mut().zip(paths) {
        job.finish(path, work)?;
    }
    Ok(())
}

fn rectangular_loop(
    (start, side): (kernel::RoutePoint, kernel::Side),
    step: f64,
    obstacles: &[kernel::Rect],
    clearance: f64,
    work: &mut WorkBudget,
) -> Result<Option<Vec<kernel::RoutePoint>>, LayoutError> {
    let shift = match side {
        kernel::Side::Top | kernel::Side::Left => -step,
        _ => step,
    };
    for transverse in [step, -step] {
        work.charge(obstacles.len())?;
        let (mut outer, mut corner, mut inner) = (start, start, start);
        match side.axis() {
            kernel::Axis::Horizontal => {
                outer.x += shift;
                corner.x += shift;
                corner.y += transverse;
                inner.y += transverse;
            }
            kernel::Axis::Vertical => {
                outer.y += shift;
                corner.y += shift;
                corner.x += transverse;
                inner.x += transverse;
            }
        }
        let path = [start, outer, corner, inner, start];
        if obstacles.iter().all(|&rect| {
            path.windows(2)
                .all(|pair| !crosses_interior(pair[0], pair[1], rect, clearance))
        }) {
            return Ok(Some(path.to_vec()));
        }
    }
    Ok(None)
}

fn near_knot(a: kernel::RoutePoint, b: kernel::RoutePoint) -> bool {
    (a.x - b.x).abs() <= 1e-8 && (a.y - b.y).abs() <= 1e-8
}

fn crosses_interior(
    a: kernel::RoutePoint,
    b: kernel::RoutePoint,
    rect: kernel::Rect,
    clearance: f64,
) -> bool {
    a.x.min(b.x) < rect.x + rect.width + clearance
        && a.x.max(b.x) > rect.x - clearance
        && a.y.min(b.y) < rect.y + rect.height + clearance
        && a.y.max(b.y) > rect.y - clearance
}

fn unroutable(id: EdgeId) -> LayoutError {
    LayoutError::AlgorithmFailed(format!("Shoal could not route edge {id} around obstacles"))
}
