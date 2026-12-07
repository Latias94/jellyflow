use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use jellyflow::{
    CanvasPoint, CanvasRect, CanvasSize, EdgeAnchor, EdgeEndpointPosition, EdgeId, EdgeRoute,
    GraphChange, GraphSource, HandlePosition, NodeId, PortId, resolve_anchor_position,
};
use kernel::ortho::{OrthogonalSpan, SpanRouteRequest, route_spans};
use merman_layout_shoal as kernel;

use crate::flextree::dense_len;
use crate::projection::{
    Centers, CoordinateFrame, Placements, Point64, PortConstraint, PreparedEdge, PreparedInput,
    Route64, checked_f32, checked_point, resolved_rect, validate_options, visit_nodes,
};
use crate::work::WorkBudget;
use crate::{
    GroupPadding, LayoutDirection, LayoutEdgeRoute, LayoutError, LayoutOptions, LayoutResult,
};

/// Reusable Shoal DAG solver storage for repeated layout passes.
#[derive(Default)]
pub struct ShoalScratch {
    solver: kernel::LayoutScratch,
}

impl ShoalScratch {
    /// Solves a compound DAG using the supplied node measurements and optional work budget.
    pub fn layout_dag<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        options: &LayoutOptions,
    ) -> Result<LayoutResult, LayoutError> {
        crate::solve_layout(source, options, true, |input, work| {
            solve(
                input,
                &options.swimlane_order,
                work,
                |graph, options, work| {
                    if graph.nodes.is_empty() && graph.groups.is_empty() {
                        return Ok(kernel::LayoutGeometry::default());
                    }
                    kernel::layout_geometry_with_control(graph, options, &mut self.solver, work)
                        .map_err(map_error)
                },
            )
        })
    }
}

pub(crate) fn card_grid(
    input: &PreparedInput,
    work: &mut WorkBudget,
) -> Result<Placements, LayoutError> {
    use kernel::card_grid::{CardGridLayout, CardGridOptions};

    solve(input, &[], work, |graph, options, work| {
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
    work: &mut WorkBudget,
    run: impl FnOnce(
        &kernel::Graph,
        &kernel::Options,
        &mut WorkBudget,
    ) -> Result<kernel::LayoutGeometry, LayoutError>,
) -> Result<Placements, LayoutError> {
    let mut projected = CompoundGraph::prepare(input, swimlanes, work)?;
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
    groups: Vec<NodeId>,
    edges: &'a [PreparedEdge],
}

impl<'a> CompoundGraph<'a> {
    fn prepare(
        input: &'a PreparedInput,
        swimlanes: &[NodeId],
        work: &mut WorkBudget,
    ) -> Result<Self, LayoutError> {
        work.charge(input.nodes.len())?;
        work.charge(input.edges.len())?;
        work.charge(swimlanes.len())?;
        let mut graph = kernel::Graph::default();
        let (mut nodes, mut groups) = (Vec::new(), Vec::new());
        let mut endpoints = HashMap::with_capacity(input.nodes.len());
        let mut lane_candidates = HashSet::new();
        let limit = dense_len(input.nodes.len())?;
        for node in &input.nodes {
            let endpoint = if node.is_container {
                let id = kernel::GroupId(groups.len() as u32);
                groups.push(node.id);
                if !swimlanes.is_empty() && node.container.is_none() {
                    lane_candidates.insert(node.id);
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
        let padding = GroupPadding::default();
        for (seq, node) in (0..limit).zip(&input.nodes) {
            let parent = match node.container.and_then(|id| endpoints.get(&id)) {
                Some(kernel::Endpoint::Group(group)) => Some(*group),
                _ => None,
            };
            let size = kernel::Size {
                width: f64::from(node.size.width),
                height: f64::from(node.size.height),
            };
            if node.is_container {
                let group_idx = match endpoints[&node.id] {
                    kernel::Endpoint::Group(g) => g.0 as usize,
                    kernel::Endpoint::Node(_) => 0,
                };
                let mut spec = kernel::GroupSpec::new(seq);
                spec.parent = parent;
                // Containers with members should shrink/hug their laid-out members cleanly rather
                // than locking onto stale pre-layout dimensions; empty frames preserve their size.
                spec.min_size = if group_has_members[group_idx] {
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
                spec.parent = parent;
                graph.nodes.push(spec);
            }
        }
        for lane in swimlanes {
            match endpoints.get(lane) {
                Some(&kernel::Endpoint::Group(group)) if lane_candidates.remove(lane) => {
                    graph.lane_order.push(group)
                }
                _ => {
                    return Err(LayoutError::InvalidOptions(
                        "swimlane_order must name distinct visible root containers in the layout",
                    ));
                }
            }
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
            graph.edges.push(spec);
        }
        Ok(Self {
            graph,
            nodes,
            groups,
            edges: &input.edges,
        })
    }

    fn into_placements(
        self,
        solved: kernel::LayoutGeometry,
        separation: f64,
        work: &mut WorkBudget,
    ) -> Result<Placements, LayoutError> {
        if let Some(cut) = solved.truncated_routes.first() {
            let edge = self
                .edges
                .get(cut.edge.0 as usize)
                .ok_or_else(|| {
                    LayoutError::AlgorithmFailed("Shoal returned an unknown truncated edge".into())
                })?
                .id;
            return Err(LayoutError::AlgorithmFailed(format!(
                "Shoal truncated the route for edge {edge} at a container boundary"
            )));
        }
        if self.nodes.len() != solved.nodes.len()
            || self.groups.len() != solved.groups.len()
            || self.edges.len() != solved.edges.len()
        {
            return Err(LayoutError::AlgorithmFailed(
                "Shoal returned incomplete geometry".into(),
            ));
        }
        let mut placements = Placements::new(
            Centers::with_capacity(self.nodes.len() + self.groups.len()),
            CoordinateFrame::NormalizeToMargin,
        );
        for (&node, rect) in self.nodes.iter().zip(&solved.nodes) {
            let center = rect.center();
            placements
                .nodes
                .insert(node, Point64::new(center.x, center.y));
        }
        for (&node, group) in self.groups.iter().zip(&solved.groups) {
            let center = group.rect.center();
            placements
                .nodes
                .insert(node, Point64::new(center.x, center.y));
            let size = checked_size(group.rect.width, group.rect.height)
                .ok_or(LayoutError::InvalidNodeGeometry(node))?;
            placements.sizes.insert(node, size);
        }
        for (index, edge) in self.edges.iter().enumerate() {
            let route = self.route(index, &solved, separation, work)?;
            placements.edge_routes.push(Route64 {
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
        work.charge(solved.nodes.len())?;
        let obstacles: Vec<_> = solved
            .nodes
            .iter()
            .copied()
            .enumerate()
            .filter_map(|(index, rect)| {
                let id = kernel::Endpoint::Node(kernel::NodeId(index as u32));
                (id != spec.source && id != spec.target).then_some(rect)
            })
            .collect();
        let start = Terminal {
            inward: self.encloses(spec.source, spec.target, work)?,
            ..start
        };
        let end = Terminal {
            inward: self.encloses(spec.target, spec.source, work)?,
            ..end
        };
        route_placed(
            edge.id,
            [start, end],
            &obstacles,
            &[],
            separation,
            edge.source == edge.target,
            work,
        )
        .map(Cow::Owned)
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

/// View geometry for routing on an already placed canvas.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct ObstacleRoutingOptions {
    /// Exact drawn port contacts in canvas space and their outward sides. Use
    /// [`jellyflow::CanvasView::port_anchor`] to match the view's rendered endpoints.
    pub port_anchors: BTreeMap<PortId, (CanvasPoint, HandlePosition)>,
    /// Effective visible nodes, for example after folding branches in a `CanvasView`.
    /// By default all nodes whose document `hidden` flag is false participate.
    pub visible_nodes: Option<BTreeSet<NodeId>>,
}

impl ObstacleRoutingOptions {
    #[must_use]
    pub fn with_port_anchors(
        mut self,
        anchors: BTreeMap<PortId, (CanvasPoint, HandlePosition)>,
    ) -> Self {
        self.port_anchors = anchors;
        self
    }

    #[must_use]
    pub fn with_visible_nodes(mut self, nodes: impl IntoIterator<Item = NodeId>) -> Self {
        self.visible_nodes = Some(nodes.into_iter().collect());
        self
    }
}

/// Routes selected edges using current node geometry and document visibility.
/// See [`route_obstacles_with_options`] for measured ports and view-local visibility.
pub fn route_obstacles<S: GraphSource + ?Sized>(
    source: &S,
    edges: &[EdgeId],
    options: &LayoutOptions,
) -> Result<Vec<LayoutEdgeRoute>, LayoutError> {
    route_obstacles_with_options(source, edges, options, &ObstacleRoutingOptions::default())
}

/// Routes selected edges using exact measured port contacts and the effective visible node set.
/// Edge separation sets the parallel spacing and twice the minimum card clearance. Visible cards
/// outside the layout scope also block routes. Container frames act as terminal boxes for edges
/// on their exterior. Missing or hidden edges and edges with hidden endpoints are skipped.
/// An unroutable visible edge fails the batch. Returned polylines include both contacts.
pub fn route_obstacles_with_options<S: GraphSource + ?Sized>(
    source: &S,
    edges: &[EdgeId],
    options: &LayoutOptions,
    routing: &ObstacleRoutingOptions,
) -> Result<Vec<LayoutEdgeRoute>, LayoutError> {
    validate_options(options)?;
    if edges.is_empty() {
        return Ok(Vec::new());
    }
    let mut work = WorkBudget::new(options.max_work_steps);
    let mut cards = BTreeMap::new();
    visit_nodes(source, routing.visible_nodes.as_ref(), &mut work, |node| {
        if !node.is_container {
            let (rect, _) = resolved_rect(&node, &options.node_sizes, options.default_node_size)?;
            cards.insert(node.id, rect);
        }
        Ok(())
    })?;
    let separation = f64::from(options.spacing.edgesep);
    let mut routes = Vec::new();
    let mut trails = Vec::new();
    let mut seen = HashSet::new();
    for &id in edges {
        work.charge(1)?;
        let Some(edge) = source
            .edge(id)
            .filter(|edge| !edge.hidden && seen.insert(id))
        else {
            continue;
        };
        let Some((source_rect, source_frame)) =
            endpoint_rect(source, &cards, edge.source, options, routing)?
        else {
            continue;
        };
        let Some((target_rect, target_frame)) =
            endpoint_rect(source, &cards, edge.target, options, routing)?
        else {
            continue;
        };
        let resolve = |rect, anchor: EdgeAnchor, other, default_side, inward| {
            let port = anchor.port_id();
            let fallback = port
                .and_then(|port| source.port(port))
                .map_or(default_side, |port| port.resolved_side());
            let measured = port
                .and_then(|port| routing.port_anchors.get(&port))
                .map(|&(point, position)| EdgeEndpointPosition { point, position });
            let attachment = resolve_anchor_position(rect, anchor, other, measured, fallback)
                .filter(|anchor| anchor.point.is_finite())
                .ok_or_else(|| {
                    LayoutError::AlgorithmFailed(format!("invalid endpoint for edge {id}"))
                })?;
            let side = shoal_side(attachment.position);
            Ok(Terminal {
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
        let self_loop = edge.source == edge.target;
        let start = resolve(
            source_rect,
            edge.source_anchor,
            target_rect,
            HandlePosition::Right,
            source_frame
                && !self_loop
                && is_container_ancestor(source, edge.source, edge.target, &mut work)?,
        )?;
        let end = resolve(
            target_rect,
            edge.target_anchor,
            source_rect,
            HandlePosition::Left,
            target_frame
                && !self_loop
                && is_container_ancestor(source, edge.target, edge.source, &mut work)?,
        )?;
        work.charge(cards.len())?;
        let obstacles: Vec<_> = cards
            .iter()
            .filter(|&(node, _)| *node != edge.source && *node != edge.target)
            .map(|(_, &rect)| shoal_rect(rect))
            .collect();
        let points = route_placed(
            id,
            [start, end],
            &obstacles,
            &trails,
            separation,
            self_loop,
            &mut work,
        )?;
        let mut canvas = points
            .iter()
            .map(|point| checked_point(point.x, point.y).ok_or(LayoutError::InvalidBounds))
            .collect::<Result<Vec<_>, _>>()?;
        canvas.dedup();
        if canvas.len() < 2 {
            return Err(unroutable(id));
        }
        routes.push(LayoutEdgeRoute {
            edge: id,
            points: canvas,
        });
        trails.push(points);
    }
    Ok(routes)
}

/// Converts obstacle routes into polyline edits with intermediate canvas waypoints.
pub fn route_obstacles_into_changes<S: GraphSource + ?Sized>(
    source: &S,
    edges: &[EdgeId],
    options: &LayoutOptions,
) -> Result<Vec<GraphChange>, LayoutError> {
    route_obstacles_into_changes_with_options(
        source,
        edges,
        options,
        &ObstacleRoutingOptions::default(),
    )
}

/// Converts routes that use view geometry into edits for the graph store. Supply the same
/// measured port contacts when drawing the resulting polylines.
pub fn route_obstacles_into_changes_with_options<S: GraphSource + ?Sized>(
    source: &S,
    edges: &[EdgeId],
    options: &LayoutOptions,
    routing: &ObstacleRoutingOptions,
) -> Result<Vec<GraphChange>, LayoutError> {
    Ok(
        route_obstacles_with_options(source, edges, options, routing)?
            .into_iter()
            .map(|route| {
                let interior = route.points.len() - 2;
                GraphChange::SetEdgeRoute {
                    edge: route.edge,
                    route: EdgeRoute::Polyline,
                    waypoints: Some(route.points.into_iter().skip(1).take(interior).collect()),
                }
            })
            .collect(),
    )
}

fn endpoint_rect<S: GraphSource + ?Sized>(
    source: &S,
    cards: &BTreeMap<NodeId, CanvasRect>,
    node: NodeId,
    options: &LayoutOptions,
    routing: &ObstacleRoutingOptions,
) -> Result<Option<(CanvasRect, bool)>, LayoutError> {
    if let Some(&rect) = cards.get(&node) {
        return Ok(Some((rect, false)));
    }
    if routing
        .visible_nodes
        .as_ref()
        .is_some_and(|nodes| !nodes.contains(&node))
    {
        return Ok(None);
    }
    source
        .node(node)
        .filter(|node| !node.hidden)
        .map(|node| {
            resolved_rect(&node, &options.node_sizes, options.default_node_size)
                .map(|(rect, _)| (rect, node.is_container))
        })
        .transpose()
}

fn is_container_ancestor<S: GraphSource + ?Sized>(
    source: &S,
    frame: NodeId,
    node: NodeId,
    work: &mut WorkBudget,
) -> Result<bool, LayoutError> {
    let mut seen = HashSet::new();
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

fn route_placed(
    edge: EdgeId,
    [start, end]: [Terminal; 2],
    obstacles: &[kernel::Rect],
    trails: &[Vec<kernel::RoutePoint>],
    separation: f64,
    self_loop: bool,
    work: &mut WorkBudget,
) -> Result<Vec<kernel::RoutePoint>, LayoutError> {
    let clearance = separation * 0.5;
    let lead_length = if self_loop {
        clearance.max(1.0)
    } else {
        clearance
    };
    let span = OrthogonalSpan {
        start: start.lead(lead_length),
        end: end.lead(lead_length),
    };
    let mut blockers = Vec::new();
    if !start.inward {
        blockers.push(start.rect);
    }
    if !end.inward && !self_loop {
        blockers.push(end.rect);
    }
    work.charge(obstacles.len())?;
    if obstacles.iter().any(|&rect| {
        crosses_interior(start.point, span.start.0, rect, clearance)
            || crosses_interior(span.end.0, end.point, rect, clearance)
    }) || (!self_loop
        && ((!end.inward && crosses_interior(start.point, span.start.0, end.rect, 0.0))
            || (!start.inward && crosses_interior(span.end.0, end.point, start.rect, 0.0))))
    {
        return Err(unroutable(edge));
    }
    let inner = if self_loop && near_knot(span.start.0, span.end.0) {
        rectangular_loop(span.start, separation.max(1.0), obstacles, clearance, work)?
            .ok_or_else(|| unroutable(edge))?
    } else {
        work.charge(trails.len())?;
        let trail_refs: Vec<_> = trails.iter().map(Vec::as_slice).collect();
        let mut request = SpanRouteRequest::new(obstacles, std::slice::from_ref(&span), separation);
        request.blockers = &blockers;
        request.parallel_spacing = separation;
        request.trails = &trail_refs;
        route_spans(&request, work)
            .map_err(map_error)?
            .pop()
            .flatten()
            .ok_or_else(|| unroutable(edge))?
    };
    work.charge(inner.len())?;
    let mut points = Vec::with_capacity(inner.len() + 2);
    points.push(start.point);
    points.extend(inner);
    points.push(end.point);
    points.dedup_by(|a, b| a.x == b.x && a.y == b.y);
    Ok(points)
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
