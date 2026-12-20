use serde::{Deserialize, Serialize};

use crate::geometry::{CanvasPoint, CanvasRect, ViewPoint};
use crate::model::{EdgeAnchor, EdgeMarkerKind, EdgeRoute, FloatingStrategy, HandlePosition};

pub const DEFAULT_EDGE_INTERACTION_WIDTH: f32 = 18.0;
pub const DEFAULT_EDGE_FLATTEN_ERROR: f32 = 0.75;
pub const DEFAULT_EDGE_FLATTEN_MAX_DEPTH: u8 = 12;
pub const DEFAULT_EDGE_FLATTEN_MAX_SEGMENTS: usize = 256;
pub const DEFAULT_PARALLEL_EDGE_SPACING: f32 = 22.0;

/// Handle bounds relative to the owning node's top-left corner.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct HandleBounds {
    pub rect: CanvasRect,
    pub position: HandlePosition,
}

/// Resolved endpoint anchor in canvas space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgeEndpointPosition {
    pub point: CanvasPoint,
    pub position: HandlePosition,
}

/// Resolved source and target endpoint anchors for an edge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgePosition {
    pub source: EdgeEndpointPosition,
    pub target: EdgeEndpointPosition,
}

/// Computes the canvas-space attachment point for a handle (or node fallback side).
#[must_use]
pub fn handle_anchor_position(
    node_rect: CanvasRect,
    handle: Option<HandleBounds>,
    fallback_position: HandlePosition,
) -> Option<EdgeEndpointPosition> {
    if !node_rect.is_positive_finite() {
        return None;
    }
    let (rect, position) = match handle {
        Some(handle) if handle.rect.is_positive_finite() => {
            let abs = CanvasRect::new(
                CanvasPoint::new(
                    node_rect.origin.x + handle.rect.origin.x,
                    node_rect.origin.y + handle.rect.origin.y,
                ),
                handle.rect.size,
            );
            if !abs.is_positive_finite() {
                return None;
            }
            (abs, handle.position)
        }
        Some(_) => return None,
        None => (node_rect, fallback_position),
    };
    let point = rect.side_anchor(position, 0.5)?;
    point
        .is_finite()
        .then_some(EdgeEndpointPosition { point, position })
}

/// Resolves one [`EdgeAnchor`] on `node_rect` relative to an opposing `other_rect` and optional
/// measured port anchor.
#[must_use]
pub fn resolve_anchor_position(
    node_rect: CanvasRect,
    anchor: EdgeAnchor,
    other_rect: CanvasRect,
    port_anchor: Option<EdgeEndpointPosition>,
    fallback_side: HandlePosition,
) -> Option<EdgeEndpointPosition> {
    if !node_rect.is_positive_finite() {
        return None;
    }
    match anchor {
        EdgeAnchor::Port(_) => {
            port_anchor.or_else(|| handle_anchor_position(node_rect, None, fallback_side))
        }
        EdgeAnchor::NodeSide { side, ratio } => {
            let point = node_rect.side_anchor(side, ratio)?;
            Some(EdgeEndpointPosition {
                point,
                position: side,
            })
        }
        EdgeAnchor::Floating(strategy) => {
            resolve_floating_anchor(node_rect, other_rect, strategy, fallback_side)
        }
    }
}

/// Resolves a dynamic perimeter attachment point on `node_rect` facing `other_rect`.
#[must_use]
pub fn resolve_floating_anchor(
    node_rect: CanvasRect,
    other_rect: CanvasRect,
    strategy: FloatingStrategy,
    fallback_side: HandlePosition,
) -> Option<EdgeEndpointPosition> {
    if !node_rect.is_positive_finite() {
        return None;
    }
    let Some(my_center) = node_rect.center() else {
        return handle_anchor_position(node_rect, None, fallback_side);
    };
    let Some(other_center) = other_rect.center() else {
        return handle_anchor_position(node_rect, None, fallback_side);
    };
    match strategy {
        FloatingStrategy::RectIntersection => {
            if let Some((point, position)) = node_rect.ray_intersection(other_center) {
                Some(EdgeEndpointPosition { point, position })
            } else {
                handle_anchor_position(node_rect, None, fallback_side)
            }
        }
        FloatingStrategy::NearestSide => {
            let side = node_rect.facing_side(other_center).unwrap_or(fallback_side);
            let point = node_rect.side_anchor(side, 0.5)?;
            Some(EdgeEndpointPosition {
                point,
                position: side,
            })
        }
        FloatingStrategy::HorizontalAuto => {
            let side = if other_center.x >= my_center.x {
                HandlePosition::Right
            } else {
                HandlePosition::Left
            };
            let point = node_rect.side_anchor(side, 0.5)?;
            Some(EdgeEndpointPosition {
                point,
                position: side,
            })
        }
        FloatingStrategy::VerticalAuto => {
            let side = if other_center.y >= my_center.y {
                HandlePosition::Bottom
            } else {
                HandlePosition::Top
            };
            let point = node_rect.side_anchor(side, 0.5)?;
            Some(EdgeEndpointPosition {
                point,
                position: side,
            })
        }
    }
}

/// Renderer-neutral path command in canvas space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PathCommand {
    MoveTo(CanvasPoint),
    LineTo(CanvasPoint),
    CubicTo {
        control1: CanvasPoint,
        control2: CanvasPoint,
        to: CanvasPoint,
    },
}

/// Label anchor derived from an edge path.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgePathLabel {
    pub point: CanvasPoint,
    pub offset_x: f32,
    pub offset_y: f32,
}

/// Resolved renderer-neutral edge path.
#[derive(Debug, Clone, PartialEq)]
pub struct EdgePath {
    pub commands: Vec<PathCommand>,
    pub label: EdgePathLabel,
}

pub(crate) fn branch_endpoint(
    rect: CanvasRect,
    other: CanvasRect,
    side: HandlePosition,
    attachment: crate::BranchAttachment,
    depth: u16,
) -> Option<EdgeEndpointPosition> {
    let mut endpoint = handle_anchor_position(rect, None, side)?;
    match attachment {
        crate::BranchAttachment::Floating(strategy) => {
            return resolve_floating_anchor(rect, other, strategy, side);
        }
        crate::BranchAttachment::BottomUnderline { inset_px, .. }
            if attachment.applies_underline_at(
                depth as usize,
                matches!(side, HandlePosition::Left | HandlePosition::Right),
            ) =>
        {
            endpoint.point.y = rect.bottom() - inset_px.clamp(0.0, rect.size.height);
        }
        _ => {}
    }
    Some(endpoint)
}

pub(crate) fn summary_brace(
    bounds: CanvasRect,
    side: HandlePosition,
    apex: CanvasPoint,
) -> EdgePath {
    let horizontal = matches!(side, HandlePosition::Right | HandlePosition::Left);
    let (start, end, mid, tip) = if horizontal {
        (bounds.top(), bounds.bottom(), apex.y, apex.x)
    } else {
        (bounds.left(), bounds.right(), apex.x, apex.y)
    };
    let outer = match side {
        HandlePosition::Right => bounds.right(),
        HandlePosition::Left => bounds.left(),
        HandlePosition::Top => bounds.top(),
        HandlePosition::Bottom => bounds.bottom(),
    };
    let point = |growth, sibling| {
        if horizontal {
            CanvasPoint::new(growth, sibling)
        } else {
            CanvasPoint::new(sibling, growth)
        }
    };
    let rim = outer + (tip - outer) * 0.2;
    let spine = outer + (tip - outer) * 0.6;
    let radius = ((end - start) * 0.2).min(14.0);
    let mid = mid.max(start + radius).min(end - radius);
    let radius = radius.min(0.5 * (mid - start).min(end - mid)).max(0.0);
    let commands = vec![
        PathCommand::MoveTo(point(rim, start)),
        PathCommand::CubicTo {
            control1: point(spine, start),
            control2: point(spine, start),
            to: point(spine, start + radius),
        },
        PathCommand::CubicTo {
            control1: point(spine, mid - radius),
            control2: point(spine, mid),
            to: apex,
        },
        PathCommand::CubicTo {
            control1: point(spine, mid),
            control2: point(spine, mid + radius),
            to: point(spine, end - radius),
        },
        PathCommand::CubicTo {
            control1: point(spine, end),
            control2: point(spine, end),
            to: point(rim, end),
        },
    ];
    EdgePath {
        commands,
        label: EdgePathLabel {
            point: apex,
            offset_x: 0.0,
            offset_y: 0.0,
        },
    }
}

impl EdgePath {
    #[must_use]
    pub fn is_finite(&self) -> bool {
        self.commands.iter().all(|command| match *command {
            PathCommand::MoveTo(p) | PathCommand::LineTo(p) => p.is_finite(),
            PathCommand::CubicTo {
                control1,
                control2,
                to,
            } => control1.is_finite() && control2.is_finite() && to.is_finite(),
        }) && self.label.point.is_finite()
            && self.label.offset_x.is_finite()
            && self.label.offset_y.is_finite()
    }

    #[must_use]
    pub fn conservative_bounds(&self) -> Option<CanvasRect> {
        let mut bounds = PathBounds::default();
        for command in &self.commands {
            match *command {
                PathCommand::MoveTo(p) | PathCommand::LineTo(p) => bounds.include(p).ok()?,
                PathCommand::CubicTo {
                    control1,
                    control2,
                    to,
                } => {
                    bounds.include(control1).ok()?;
                    bounds.include(control2).ok()?;
                    bounds.include(to).ok()?;
                }
            }
        }
        bounds.finish().ok().flatten()
    }

    /// Samples a point and unit source-to-target tangent at a semantic arc-length anchor.
    pub fn sample(&self, anchor: EdgePathAnchor) -> Result<EdgePathSample, EdgePathSampleError> {
        self.sample_with_options(anchor, EdgeFlattenOptions::default())
    }

    pub fn sample_with_options(
        &self,
        anchor: EdgePathAnchor,
        options: EdgeFlattenOptions,
    ) -> Result<EdgePathSample, EdgePathSampleError> {
        let progress = anchor.progress()?;
        let Some(first_cmd) = self.commands.first() else {
            return Err(EdgePathSampleError::EmptyPath);
        };
        if !matches!(first_cmd, PathCommand::MoveTo(_)) || !self.is_finite() {
            return Err(EdgePathSampleError::Flatten(
                EdgePathFlattenError::InvalidGeometry,
            ));
        }
        let first_point = command_endpoint(first_cmd);
        let last_point = self
            .commands
            .last()
            .map(command_endpoint)
            .ok_or(EdgePathSampleError::EmptyPath)?;

        if progress <= 0.0 {
            return Ok(EdgePathSample {
                point: first_point,
                tangent: source_tangent(self).unwrap_or(DEFAULT_TANGENT),
            });
        }
        if progress >= 1.0 {
            return Ok(EdgePathSample {
                point: last_point,
                tangent: target_tangent(self).unwrap_or(DEFAULT_TANGENT),
            });
        }

        let flattened = flatten_edge_path(self, options)?;
        PathLengths::new(self, &flattened).sample(progress)
    }
}

/// Prefix distances shared by all samples of a resolved route.
pub(crate) struct PathLengths<'a> {
    segments: &'a [EdgePathSegment],
    ends: Vec<f64>,
    endpoints: Option<[EdgePathSample; 2]>,
}

impl<'a> PathLengths<'a> {
    pub(crate) fn new(route: &EdgePath, path: &'a FlattenedEdgePath) -> Self {
        let mut length = 0.0;
        let ends = path
            .segments
            .iter()
            .map(|segment| {
                length += segment_length(*segment);
                length
            })
            .collect();
        Self {
            segments: &path.segments,
            ends,
            endpoints: route
                .commands
                .first()
                .zip(route.commands.last())
                .map(|(first, last)| {
                    let start = source_tangent(route);
                    let end = target_tangent(route);
                    [
                        EdgePathSample {
                            point: command_endpoint(first),
                            tangent: start.or(end).unwrap_or(DEFAULT_TANGENT),
                        },
                        EdgePathSample {
                            point: command_endpoint(last),
                            tangent: end.or(start).unwrap_or(DEFAULT_TANGENT),
                        },
                    ]
                }),
        }
    }

    pub(crate) fn sample(&self, progress: f32) -> Result<EdgePathSample, EdgePathSampleError> {
        let [start, end] = self.endpoints.ok_or(EdgePathSampleError::EmptyPath)?;
        if progress <= 0.0 {
            return Ok(start);
        }
        if progress >= 1.0 {
            return Ok(end);
        }
        let total = self.ends.last().copied().unwrap_or_default();
        if total <= f64::EPSILON {
            return Ok(start);
        }
        let distance = f64::from(progress) * total;
        let index = self.ends.partition_point(|&end| end <= distance);
        let segment = self.segments[index];
        let start = if index == 0 {
            0.0
        } else {
            self.ends[index - 1]
        };
        let amount = ((distance - start) / (self.ends[index] - start)).clamp(0.0, 1.0);
        Ok(EdgePathSample {
            point: interpolate_f64(segment.from, segment.to, amount),
            tangent: unit_tangent(segment.from, segment.to).unwrap_or(DEFAULT_TANGENT),
        })
    }
}

/// Resolves an [`EdgeRoute`] into a concrete [`EdgePath`].
#[must_use]
pub fn resolve_edge_path(route: EdgeRoute, endpoints: EdgePosition) -> Option<EdgePath> {
    resolve_edge_path_ex(route, endpoints, &[], 0.0)
}

/// Resolves an [`EdgeRoute`] with optional `waypoints` and perpendicular `parallel_offset` (in
/// canvas units) used to visually separate parallel edges connecting the same pair of nodes.
#[must_use]
pub fn resolve_edge_path_ex(
    route: EdgeRoute,
    endpoints: EdgePosition,
    waypoints: &[CanvasPoint],
    parallel_offset: f32,
) -> Option<EdgePath> {
    let offset = if parallel_offset.is_finite() && parallel_offset.abs() > 1e-3 {
        parallel_offset
    } else {
        0.0
    };
    if matches!(route, EdgeRoute::ForkSpine { .. }) && !route.is_valid() {
        return None;
    }
    let path = if waypoints.iter().any(|point| point.is_finite()) {
        let mut points =
            polyline_points(endpoints.source.point, endpoints.target.point, waypoints)?;
        if offset != 0.0 {
            points = offset_polyline(points, offset, route.supports_bend_handle(), None)?;
        }
        if let EdgeRoute::SmoothStep { border_radius, .. }
        | EdgeRoute::ForkSpine { border_radius, .. } = route
        {
            rounded_path(&points, polyline_midpoint_label(&points)?, border_radius)?
        } else {
            polyline_path(&points)?
        }
    } else {
        match route {
            EdgeRoute::Arc { curvature } => arc_path(endpoints, curvature, f64::from(offset))?,
            EdgeRoute::Straight => {
                if offset != 0.0 {
                    offset_curve_edge_path(endpoints.source, endpoints.target, offset)?
                } else {
                    straight_edge_path(endpoints.source, endpoints.target)?
                }
            }
            EdgeRoute::Bezier { curvature } => {
                bezier_edge_path_with_offset(endpoints.source, endpoints.target, curvature, offset)?
            }
            EdgeRoute::Orthogonal {
                offset: step_offset,
                step_position,
                center,
            } => orthogonal_route_path(plan_orthogonal_route(
                endpoints.source,
                endpoints.target,
                step_offset,
                step_position,
                center,
                offset,
            )?)?,
            EdgeRoute::SmoothStep {
                offset: step_offset,
                step_position,
                border_radius,
                center,
            } => rounded_route_path(
                plan_orthogonal_route(
                    endpoints.source,
                    endpoints.target,
                    step_offset,
                    step_position,
                    center,
                    offset,
                )?,
                border_radius,
            )?,
            EdgeRoute::ForkSpine {
                spine_offset,
                border_radius,
            } => fork_spine_edge_path(
                endpoints.source,
                endpoints.target,
                spine_offset,
                border_radius,
            )?,
            EdgeRoute::MindmapBranch {
                curvature,
                underline,
            } => mindmap_branch_edge_path_with_offset(
                endpoints.source,
                endpoints.target,
                curvature,
                underline,
                offset,
            )?,
            EdgeRoute::Polyline => {
                if offset != 0.0 {
                    let from = endpoints.source.point;
                    let to = endpoints.target.point;
                    let middle =
                        add_checked(from.lerp(to, 0.5), chord_normal(from, to).scale(offset))?;
                    polyline_edge_path(endpoints.source, endpoints.target, &[middle])?
                } else {
                    polyline_edge_path(endpoints.source, endpoints.target, &[])?
                }
            }
        }
    };
    path.is_finite().then_some(path)
}

/// Offsets each leg along its own normal. Right-angle joins keep orthogonal routes on-axis
/// while tapering back to the shared anchors.
fn offset_polyline(
    mut points: Vec<CanvasPoint>,
    offset: f32,
    preserve_right_angles: bool,
    mut bend_point: Option<&mut CanvasPoint>,
) -> Option<Vec<CanvasPoint>> {
    let orthogonal = preserve_right_angles
        && points
            .windows(2)
            .all(|leg| leg[0].x == leg[1].x || leg[0].y == leg[1].y);
    if orthogonal {
        simplify_orthogonal_legs(&mut points);
    }
    let Some(&[start, first]) = points.first_chunk() else {
        return Some(points);
    };
    if start == first {
        return Some(points);
    }
    let &[last, end] = points.last_chunk()?;
    let last_leg = points.len() - 2;
    let leads = orthogonal.then(|| [orthogonal_lead(start, first), orthogonal_lead(end, last)]);
    let lane_normal = |index| {
        let normal = chord_normal(points[index], points[index + 1]);
        let mut amount = offset;
        if let Some([head, tail]) = leads {
            if index == 1 {
                amount = clamp_lead_miter(amount, start, first, head, normal);
            }
            if index + 1 == last_leg {
                amount = clamp_lead_miter(amount, end, last, tail, normal);
            }
        }
        normal.scale(amount)
    };

    let bend_corner = bend_point.as_ref().and_then(|bend| {
        points[1..points.len() - 1]
            .iter()
            .position(|point| *point == **bend)
    });
    if let Some(bend) = bend_point.as_deref_mut()
        && bend_corner.is_none()
        && let Some((leg, _)) = points
            .windows(2)
            .enumerate()
            .filter_map(|(index, leg)| {
                distance_to_segment(*bend, leg[0], leg[1])
                    .ok()
                    .map(|distance| (index, distance))
            })
            .min_by(|(_, left), (_, right)| left.total_cmp(right))
    {
        *bend = add_checked(*bend, lane_normal(leg))?;
    }

    let mut shifted = Vec::with_capacity(points.len() + 4);
    shifted.push(start);
    if let Some([head, _]) = leads {
        push_distinct(&mut shifted, head);
        push_distinct(&mut shifted, add_checked(head, lane_normal(0))?);
    } else if points.len() == 2 {
        let middle = add_checked(
            interpolate_f64(start, end, 0.5),
            chord_normal(start, end).scale(offset),
        )?;
        push_distinct(&mut shifted, middle);
    }
    for (index, corner) in points.windows(3).enumerate() {
        let [before, at, after] = [corner[0], corner[1], corner[2]];
        let incoming = chord_normal(before, at);
        let outgoing = chord_normal(at, after);
        let bisector = (incoming + outgoing).scale(0.5);
        let length_squared = bisector.x * bisector.x + bisector.y * bisector.y;
        let incoming_lane = lane_normal(index);
        let outgoing_lane = lane_normal(index + 1);
        let bend = bend_point
            .as_deref_mut()
            .filter(|_| bend_corner == Some(index));
        if length_squared < 0.0625 {
            let shifted_in = add_checked(at, incoming_lane)?;
            push_distinct(&mut shifted, shifted_in);
            push_distinct(&mut shifted, add_checked(at, outgoing_lane)?);
            if let Some(bend) = bend {
                *bend = shifted_in;
            }
        } else {
            let miter = (incoming_lane + outgoing_lane).scale(0.5 / length_squared);
            let shifted_corner = add_checked(at, miter)?;
            push_distinct(&mut shifted, shifted_corner);
            if let Some(bend) = bend {
                *bend = shifted_corner;
            }
        }
    }
    if let Some([_, tail]) = leads {
        push_distinct(&mut shifted, add_checked(tail, lane_normal(last_leg))?);
        push_distinct(&mut shifted, tail);
    }
    push_distinct(&mut shifted, end);
    Some(shifted)
}

fn simplify_orthogonal_legs(points: &mut Vec<CanvasPoint>) {
    let mut kept = 0;
    for index in 0..points.len() {
        let next = points[index];
        if kept >= 2 {
            let before = points[kept - 2];
            let prev = points[kept - 1];
            let same_vertical_run = before.x == prev.x
                && prev.x == next.x
                && prev.y >= before.y.min(next.y)
                && prev.y <= before.y.max(next.y);
            let same_horizontal_run = before.y == prev.y
                && prev.y == next.y
                && prev.x >= before.x.min(next.x)
                && prev.x <= before.x.max(next.x);
            if same_vertical_run || same_horizontal_run {
                kept -= 1;
            }
        }
        points[kept] = next;
        kept += 1;
    }
    points.truncate(kept);
}

fn orthogonal_lead(anchor: CanvasPoint, next: CanvasPoint) -> CanvasPoint {
    let span = (f64::from(next.x) - f64::from(anchor.x))
        .abs()
        .max((f64::from(next.y) - f64::from(anchor.y)).abs());
    let fraction = (f64::from(EdgeRoute::DEFAULT_ORTHOGONAL_OFFSET) / span).min(0.25);
    interpolate_f64(anchor, next, fraction)
}

fn clamp_lead_miter(
    offset: f32,
    anchor: CanvasPoint,
    corner: CanvasPoint,
    transition: CanvasPoint,
    adjacent_normal: CanvasPoint,
) -> f32 {
    let normal = chord_normal(anchor, corner);
    let outward = normal.y * adjacent_normal.x - normal.x * adjacent_normal.y;
    let available = transition.distance_to(corner);
    if outward > 0.0 {
        offset.max(-available)
    } else if outward < 0.0 {
        offset.min(available)
    } else {
        offset
    }
}

fn chord_normal(from: CanvasPoint, to: CanvasPoint) -> CanvasPoint {
    let dx = f64::from(to.x) - f64::from(from.x);
    let dy = f64::from(to.y) - f64::from(from.y);
    let len = dx.hypot(dy);
    if !len.is_finite() || len <= f64::EPSILON {
        return CanvasPoint::new(0.0, -1.0);
    }
    CanvasPoint::new((-dy / len) as f32, (dx / len) as f32)
}

#[must_use]
pub fn straight_edge_path(
    source: EdgeEndpointPosition,
    target: EdgeEndpointPosition,
) -> Option<EdgePath> {
    let label = edge_center_label(source.point, target.point)?;
    Some(EdgePath {
        commands: vec![
            PathCommand::MoveTo(source.point),
            PathCommand::LineTo(target.point),
        ],
        label,
    })
}

pub(crate) fn arc_path(endpoints: EdgePosition, curvature: f32, offset: f64) -> Option<EdgePath> {
    if !EdgeRoute::arc(curvature).is_valid() {
        return None;
    }
    let from = endpoints.source.point;
    let to = endpoints.target.point;
    let dx = f64::from(to.x) - f64::from(from.x);
    let dy = f64::from(to.y) - f64::from(from.y);
    let length = dx.hypot(dy);
    if length <= 1e-4 {
        return straight_edge_path(endpoints.source, endpoints.target);
    }
    let bulge = f64::from(curvature) * length + 2.0 * offset;
    // Degree elevation of a quadratic with control at mid + normal * bulge.
    let coordinate = |a: f32, b: f32, normal: f64| {
        let (a, b) = (f64::from(a), f64::from(b));
        let mid = (a + b) * 0.5;
        let q = mid + normal * bulge;
        (
            (a + (2.0 / 3.0) * (q - a)) as f32,
            (b + (2.0 / 3.0) * (q - b)) as f32,
            (mid + 0.5 * normal * bulge) as f32,
        )
    };
    let (x1, x2, x) = coordinate(from.x, to.x, -dy / length);
    let (y1, y2, y) = coordinate(from.y, to.y, dx / length);
    let path = EdgePath {
        commands: vec![
            PathCommand::MoveTo(from),
            PathCommand::CubicTo {
                control1: CanvasPoint::new(x1, y1),
                control2: CanvasPoint::new(x2, y2),
                to,
            },
        ],
        label: EdgePathLabel {
            point: CanvasPoint::new(x, y),
            offset_x: (x - from.x).abs(),
            offset_y: (y - from.y).abs(),
        },
    };
    path.is_finite().then_some(path)
}

fn offset_curve_edge_path(
    source: EdgeEndpointPosition,
    target: EdgeEndpointPosition,
    parallel_offset: f32,
) -> Option<EdgePath> {
    if !source.point.is_finite() || !target.point.is_finite() {
        return None;
    }
    let normal = chord_normal(source.point, target.point);
    let c1 = source
        .point
        .lerp(target.point, 1.0 / 3.0)
        .offset(normal.scale(parallel_offset));
    let c2 = source
        .point
        .lerp(target.point, 2.0 / 3.0)
        .offset(normal.scale(parallel_offset));
    let label = bezier_label(source.point, c1, c2, target.point)?;
    Some(EdgePath {
        commands: vec![
            PathCommand::MoveTo(source.point),
            PathCommand::CubicTo {
                control1: c1,
                control2: c2,
                to: target.point,
            },
        ],
        label,
    })
}

#[must_use]
pub fn bezier_edge_path(
    source: EdgeEndpointPosition,
    target: EdgeEndpointPosition,
    curvature: f32,
) -> Option<EdgePath> {
    bezier_edge_path_with_offset(source, target, curvature, 0.0)
}

fn bezier_edge_path_with_offset(
    source: EdgeEndpointPosition,
    target: EdgeEndpointPosition,
    curvature: f32,
    parallel_offset: f32,
) -> Option<EdgePath> {
    if !source.point.is_finite() || !target.point.is_finite() {
        return None;
    }
    let curvature = if curvature.is_finite() && curvature >= 0.0 {
        curvature
    } else {
        EdgeRoute::DEFAULT_BEZIER_CURVATURE
    };
    let mut control1 =
        control_with_curvature(source.position, source.point, target.point, curvature);
    let mut control2 =
        control_with_curvature(target.position, target.point, source.point, curvature);
    if parallel_offset.abs() > 1e-3 {
        let normal = chord_normal(source.point, target.point).scale(parallel_offset * 1.35);
        control1 = control1.offset(normal);
        control2 = control2.offset(normal);
    }
    let label = bezier_label(source.point, control1, control2, target.point)?;
    Some(EdgePath {
        commands: vec![
            PathCommand::MoveTo(source.point),
            PathCommand::CubicTo {
                control1,
                control2,
                to: target.point,
            },
        ],
        label,
    })
}

/// Organic mindmap S-curve branch connector between parent and child cards.
#[must_use]
pub fn mindmap_branch_edge_path(
    source: EdgeEndpointPosition,
    target: EdgeEndpointPosition,
    curvature: f32,
    underline: bool,
) -> Option<EdgePath> {
    mindmap_branch_edge_path_with_offset(source, target, curvature, underline, 0.0)
}

fn mindmap_branch_edge_path_with_offset(
    source: EdgeEndpointPosition,
    target: EdgeEndpointPosition,
    curvature: f32,
    underline: bool,
    offset: f32,
) -> Option<EdgePath> {
    if !source.point.is_finite() || !target.point.is_finite() {
        return None;
    }
    let c = if curvature.is_finite() {
        curvature.clamp(0.05, 0.95)
    } else {
        EdgeRoute::DEFAULT_MINDMAP_CURVATURE
    };
    let control = |endpoint: EdgeEndpointPosition, other: CanvasPoint, factor: f32| {
        let axis = Axis::for_handle(endpoint.position);
        let span = (coord(other, axis) - coord(endpoint.point, axis))
            .abs()
            .max(24.0);
        translate_checked(endpoint.point, handle_dir(endpoint.position), span * factor)
    };
    let control1 = control(source, target.point, c)?;
    let control2 = control(target, source.point, 1.0 - c * 0.5)?;
    let mut commands = Vec::with_capacity(2 + usize::from(underline) + usize::from(offset != 0.0));
    commands.push(PathCommand::MoveTo(source.point));
    let label = if offset == 0.0 {
        commands.push(PathCommand::CubicTo {
            control1,
            control2,
            to: target.point,
        });
        bezier_label(source.point, control1, control2, target.point)?
    } else {
        let lerp = |from, to| interpolate_f64(from, to, 0.5);
        let source_control = lerp(source.point, control1);
        let target_control = lerp(control2, target.point);
        let between_controls = lerp(control1, control2);
        let left = lerp(source_control, between_controls);
        let right = lerp(between_controls, target_control);
        let lane = chord_normal(source.point, target.point).scale(offset);
        let point = add_checked(lerp(left, right), lane)?;
        commands.push(PathCommand::CubicTo {
            control1: source_control,
            control2: add_checked(left, lane)?,
            to: point,
        });
        commands.push(PathCommand::CubicTo {
            control1: add_checked(right, lane)?,
            control2: target_control,
            to: target.point,
        });
        EdgePathLabel {
            point,
            offset_x: (point.x - source.point.x).abs(),
            offset_y: (point.y - source.point.y).abs(),
        }
    };
    if underline
        && Axis::for_handle(target.position) == Axis::X
        && let Some(stub) = translate_checked(target.point, handle_dir(target.position), -16.0)
    {
        commands.push(PathCommand::LineTo(stub));
    }
    Some(EdgePath { commands, label })
}

/// Piecewise polyline connecting `source`, optional `waypoints`, and `target`.
#[must_use]
pub fn polyline_edge_path(
    source: EdgeEndpointPosition,
    target: EdgeEndpointPosition,
    waypoints: &[CanvasPoint],
) -> Option<EdgePath> {
    polyline_path(&polyline_points(source.point, target.point, waypoints)?)
}

fn polyline_points(
    source: CanvasPoint,
    target: CanvasPoint,
    waypoints: &[CanvasPoint],
) -> Option<Vec<CanvasPoint>> {
    if !source.is_finite() || !target.is_finite() {
        return None;
    }
    let mut points = Vec::with_capacity(waypoints.len() + 2);
    points.push(source);
    for &wp in waypoints {
        if wp.is_finite() {
            push_distinct(&mut points, wp);
        }
    }
    push_distinct(&mut points, target);
    if points.len() < 2 {
        points.push(target);
    }
    Some(points)
}

/// The shared parent stem and the independently interactive child path.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct ForkSpineSegments {
    pub trunk_segment: Option<(CanvasPoint, CanvasPoint)>,
    pub branch_path: EdgePath,
}

/// Splits at a target-independent junction so every child on a wing shares the same stem.
#[must_use]
pub fn fork_spine_segments(
    source: EdgeEndpointPosition,
    target: EdgeEndpointPosition,
    spine_offset: f32,
    border_radius: f32,
) -> Option<ForkSpineSegments> {
    if !source.point.is_finite()
        || !target.point.is_finite()
        || !(EdgeRoute::ForkSpine {
            spine_offset,
            border_radius,
        })
        .is_valid()
    {
        return None;
    }
    let junction = translate_checked(source.point, handle_dir(source.position), spine_offset)?;
    let elbow = match source.position {
        HandlePosition::Left | HandlePosition::Right => {
            CanvasPoint::new(junction.x, target.point.y)
        }
        HandlePosition::Top | HandlePosition::Bottom => {
            CanvasPoint::new(target.point.x, junction.y)
        }
    };
    let points = [junction, elbow, target.point];
    let branch_path = rounded_path(&points, polyline_midpoint_label(&points)?, border_radius)?;
    branch_path.is_finite().then_some(ForkSpineSegments {
        trunk_segment: (source.point != junction).then_some((source.point, junction)),
        branch_path,
    })
}

/// The public split retains the complete path from the junction for standalone
/// callers. In the canvas the straight run along the spine is paint-only too.
/// Keep the rounded elbow and outgoing leg as the child-specific hit path.
pub(crate) fn interactive_fork(
    source: EdgeEndpointPosition,
    target: EdgeEndpointPosition,
    offset: f32,
    radius: f32,
) -> Option<ForkSpineSegments> {
    let mut split = fork_spine_segments(source, target, offset, radius)?;
    let junction = split.trunk_segment.map_or(source.point, |(_, end)| end);
    let path = &mut split.branch_path;
    if let Some(&PathCommand::LineTo(end)) = path.commands.get(1) {
        let along_spine = match source.position {
            HandlePosition::Left | HandlePosition::Right => end.x == junction.x,
            HandlePosition::Top | HandlePosition::Bottom => end.y == junction.y,
        };
        // If the target lies on the spine there is no exclusive leg. A
        // MoveTo alone contributes paint bounds but no hit or cut segments.
        if along_spine {
            path.commands.remove(0);
            path.commands[0] = PathCommand::MoveTo(end);
            path.label = edge_center_label(end, target.point)?;
            // A zero offset still needs a junction for the paint-only spine.
            split.trunk_segment = Some((source.point, junction));
        }
    }
    Some(split)
}

/// Returns the complete path for a standalone fork connector.
#[must_use]
pub fn fork_spine_edge_path(
    source: EdgeEndpointPosition,
    target: EdgeEndpointPosition,
    spine_offset: f32,
    border_radius: f32,
) -> Option<EdgePath> {
    let ForkSpineSegments {
        trunk_segment,
        mut branch_path,
    } = fork_spine_segments(source, target, spine_offset, border_radius)?;
    if let Some((start, junction)) = trunk_segment {
        branch_path.commands[0] = PathCommand::LineTo(junction);
        branch_path.commands.insert(0, PathCommand::MoveTo(start));
    }
    Some(branch_path)
}

fn polyline_path(points: &[CanvasPoint]) -> Option<EdgePath> {
    let label = polyline_midpoint_label(points)?;
    let mut commands = Vec::with_capacity(points.len());
    commands.push(PathCommand::MoveTo(*points.first()?));
    for &p in &points[1..] {
        commands.push(PathCommand::LineTo(p));
    }
    Some(EdgePath { commands, label })
}

fn rounded_path(points: &[CanvasPoint], label: EdgePathLabel, radius: f32) -> Option<EdgePath> {
    let radius = if radius.is_finite() && radius >= 0.0 {
        radius
    } else {
        EdgeRoute::DEFAULT_SMOOTH_STEP_RADIUS
    };
    let first = *points.first()?;
    let mut commands = Vec::with_capacity(points.len() * 2);
    commands.push(PathCommand::MoveTo(first));
    let mut current = first;
    for win in points.windows(3) {
        let [before, corner, after] = [win[0], win[1], win[2]];
        let Some((bend_start, bend_end)) = rounded_corner(before, corner, after, radius) else {
            push_line(&mut commands, &mut current, corner);
            continue;
        };
        push_line(&mut commands, &mut current, bend_start);
        commands.push(PathCommand::CubicTo {
            control1: interpolate_f32(bend_start, corner, 2.0 / 3.0),
            control2: interpolate_f32(bend_end, corner, 2.0 / 3.0),
            to: bend_end,
        });
        current = bend_end;
    }
    push_line(&mut commands, &mut current, *points.last()?);
    Some(EdgePath { commands, label })
}

fn polyline_midpoint_label(points: &[CanvasPoint]) -> Option<EdgePathLabel> {
    let first = *points.first()?;
    let last = *points.last()?;
    let mut total = 0.0_f64;
    for pair in points.windows(2) {
        total += segment_length(EdgePathSegment {
            from: pair[0],
            to: pair[1],
        });
    }
    if total <= f64::EPSILON {
        return edge_center_label(first, last);
    }
    let half = total * 0.5;
    let mut acc = 0.0_f64;
    for pair in points.windows(2) {
        let len = segment_length(EdgePathSegment {
            from: pair[0],
            to: pair[1],
        });
        if acc + len >= half && len > f64::EPSILON {
            let t = ((half - acc) / len).clamp(0.0, 1.0);
            let point = interpolate_f64(pair[0], pair[1], t);
            return point.is_finite().then_some(EdgePathLabel {
                point,
                offset_x: (point.x - first.x).abs(),
                offset_y: (point.y - first.y).abs(),
            });
        }
        acc += len;
    }
    edge_center_label(first, last)
}

#[must_use]
pub fn orthogonal_edge_path(
    source: EdgeEndpointPosition,
    target: EdgeEndpointPosition,
    offset: f32,
    step_position: f32,
    center: Option<CanvasPoint>,
) -> Option<EdgePath> {
    orthogonal_route_path(plan_orthogonal_route(
        source,
        target,
        offset,
        step_position,
        center,
        0.0,
    )?)
}

fn orthogonal_route_path(route: OrthogonalRoute) -> Option<EdgePath> {
    let mut commands = Vec::with_capacity(route.points.len());
    commands.push(PathCommand::MoveTo(*route.points.first()?));
    commands.extend(
        route
            .points
            .iter()
            .skip(1)
            .copied()
            .map(PathCommand::LineTo),
    );
    Some(EdgePath {
        commands,
        label: route.label,
    })
}

#[must_use]
pub fn smoothstep_edge_path(
    source: EdgeEndpointPosition,
    target: EdgeEndpointPosition,
    offset: f32,
    step_position: f32,
    border_radius: f32,
    center: Option<CanvasPoint>,
) -> Option<EdgePath> {
    rounded_route_path(
        plan_orthogonal_route(source, target, offset, step_position, center, 0.0)?,
        border_radius,
    )
}

fn rounded_route_path(route: OrthogonalRoute, border_radius: f32) -> Option<EdgePath> {
    rounded_path(&route.points, route.label, border_radius)
}

// ---------------------------------------------------------------------------
// Flattening & Hit Testing
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgeFlattenOptions {
    pub max_error: f32,
    pub max_depth: u8,
    /// Subdivision budget for curves. Explicit lines are always retained.
    pub max_segments: usize,
}

impl Default for EdgeFlattenOptions {
    fn default() -> Self {
        Self {
            max_error: DEFAULT_EDGE_FLATTEN_ERROR,
            max_depth: DEFAULT_EDGE_FLATTEN_MAX_DEPTH,
            max_segments: DEFAULT_EDGE_FLATTEN_MAX_SEGMENTS,
        }
    }
}

impl EdgeFlattenOptions {
    #[must_use]
    pub fn new(max_error: f32) -> Self {
        Self {
            max_error: if max_error.is_finite() && max_error > 0.0 {
                max_error
            } else {
                DEFAULT_EDGE_FLATTEN_ERROR
            },
            ..Self::default()
        }
    }

    #[must_use]
    pub fn with_limits(mut self, max_depth: u8, max_segments: usize) -> Self {
        self.max_depth = max_depth;
        self.max_segments = max_segments.max(1);
        self
    }

    #[must_use]
    pub fn for_zoom(mut self, zoom: f32) -> Option<Self> {
        if !zoom.is_finite() || zoom <= 0.0 {
            return None;
        }
        self.max_error /= zoom;
        (self.max_error.is_finite() && self.max_error > 0.0).then_some(self)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgeHitTestOptions {
    pub interaction_width: f32,
    pub flatten: EdgeFlattenOptions,
}

impl Default for EdgeHitTestOptions {
    fn default() -> Self {
        Self {
            interaction_width: DEFAULT_EDGE_INTERACTION_WIDTH,
            flatten: EdgeFlattenOptions::default(),
        }
    }
}

impl EdgeHitTestOptions {
    #[must_use]
    pub fn new(interaction_width: f32, max_error: f32) -> Self {
        Self {
            interaction_width: if interaction_width.is_finite() && interaction_width > 0.0 {
                interaction_width
            } else {
                DEFAULT_EDGE_INTERACTION_WIDTH
            },
            flatten: EdgeFlattenOptions::new(max_error),
        }
    }

    #[must_use]
    pub fn for_zoom(mut self, zoom: f32) -> Option<Self> {
        if !zoom.is_finite() || zoom <= 0.0 {
            return None;
        }
        self.interaction_width /= zoom;
        if !self.interaction_width.is_finite() || self.interaction_width <= 0.0 {
            return None;
        }
        self.flatten = self.flatten.for_zoom(zoom)?;
        Some(self)
    }

    #[must_use]
    pub fn radius(self) -> f32 {
        self.interaction_width * 0.5
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgePathSegment {
    pub from: CanvasPoint,
    pub to: CanvasPoint,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct FlattenedEdgePath {
    pub segments: Vec<EdgePathSegment>,
    pub conservative_bounds: Option<CanvasRect>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum EdgePathFlattenError {
    #[error("edge path contains invalid geometry")]
    InvalidGeometry,
    #[error("edge path flattening exceeded depth limit {max_depth}")]
    DepthLimitExceeded { max_depth: u8 },
    #[error("edge path flattening exceeded segment limit {max_segments}")]
    SegmentLimitExceeded { max_segments: usize },
}

pub fn edge_path_contains_point(
    path: &EdgePath,
    point: CanvasPoint,
    options: EdgeHitTestOptions,
) -> Result<bool, EdgePathFlattenError> {
    Ok(edge_path_distance(path, point, options)?.is_some_and(|d| d <= options.radius()))
}

pub fn edge_path_distance(
    path: &EdgePath,
    point: CanvasPoint,
    options: EdgeHitTestOptions,
) -> Result<Option<f32>, EdgePathFlattenError> {
    if !point.is_finite() {
        return Ok(None);
    }
    let (flat, curves) = flatten_for_queries(&path.commands, options.flatten)?;
    curves.distance(&flat, point, f32::INFINITY)
}

/// Zero-allocation distance query against a pre-flattened [`FlattenedEdgePath`].
pub fn flattened_edge_distance(
    flattened: &FlattenedEdgePath,
    point: CanvasPoint,
) -> Result<Option<f32>, EdgePathFlattenError> {
    if !point.is_finite() {
        return Ok(None);
    }
    let mut min_distance = f32::INFINITY;
    for segment in &flattened.segments {
        min_distance = min_distance.min(distance_to_segment(point, segment.from, segment.to)?);
    }
    Ok(min_distance.is_finite().then_some(min_distance))
}

pub fn flatten_edge_path(
    path: &EdgePath,
    options: EdgeFlattenOptions,
) -> Result<FlattenedEdgePath, EdgePathFlattenError> {
    flatten_commands(&path.commands, options)
}

pub(crate) fn flatten_commands(
    commands: &[PathCommand],
    options: EdgeFlattenOptions,
) -> Result<FlattenedEdgePath, EdgePathFlattenError> {
    Ok(flatten_for_queries(commands, options)?.0)
}

pub(crate) fn flatten_for_queries(
    commands: &[PathCommand],
    options: EdgeFlattenOptions,
) -> Result<(FlattenedEdgePath, QueryCurves), EdgePathFlattenError> {
    let mut curves = QueryCurves::default();
    let mut current = None;
    let mut segments = Vec::new();
    let mut bounds = PathBounds::default();

    let mut options = options;
    let mut remaining_curves = commands
        .iter()
        .filter(|c| matches!(c, PathCommand::CubicTo { .. }))
        .count();
    // Explicit commands always have a slot, even when subdivision exhausts its budget.
    options.max_segments = options.max_segments.max(remaining_curves);
    for command in commands {
        match *command {
            PathCommand::MoveTo(to) => {
                bounds.include(to)?;
                current = Some(to);
            }
            PathCommand::LineTo(to) => {
                let from = current.ok_or(EdgePathFlattenError::InvalidGeometry)?;
                bounds.include(to)?;
                // Extend the limit by exactly one for each explicit line. Future
                // lines cannot lend their slots to a recursive subdivision.
                options.max_segments = options.max_segments.saturating_add(1);
                segments.push(EdgePathSegment { from, to });
                current = Some(to);
            }
            PathCommand::CubicTo {
                control1,
                control2,
                to,
            } => {
                let from = current.ok_or(EdgePathFlattenError::InvalidGeometry)?;
                bounds.include(control1)?;
                bounds.include(control2)?;
                bounds.include(to)?;
                remaining_curves -= 1;
                let budget = options
                    .max_segments
                    .saturating_sub(segments.len())
                    .saturating_sub(remaining_curves)
                    .max(1);
                flatten_cubic(
                    &mut segments,
                    &mut curves,
                    Cubic {
                        start: from,
                        control1,
                        control2,
                        end: to,
                    },
                    0,
                    budget,
                    options,
                )?;
                current = Some(to);
            }
        }
    }

    Ok((
        FlattenedEdgePath {
            segments,
            conservative_bounds: bounds.finish()?,
        },
        curves,
    ))
}

/// Semantic arc-length anchor on an [`EdgePath`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EdgePathAnchor {
    Source,
    Center,
    Target,
    Progress(f32),
}

impl EdgePathAnchor {
    fn progress(self) -> Result<f32, EdgePathSampleError> {
        match self {
            Self::Source => Ok(0.0),
            Self::Center => Ok(0.5),
            Self::Target => Ok(1.0),
            Self::Progress(p) if p.is_finite() => Ok(p.clamp(0.0, 1.0)),
            Self::Progress(_) => Err(EdgePathSampleError::InvalidProgress),
        }
    }
}

/// Point and source-to-target unit tangent sampled along an edge path.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgePathSample {
    pub point: CanvasPoint,
    pub tangent: CanvasPoint,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum EdgePathSampleError {
    #[error("edge path sample progress must be finite")]
    InvalidProgress,
    #[error("edge path has no point to sample")]
    EmptyPath,
    #[error(transparent)]
    Flatten(#[from] EdgePathFlattenError),
}

// ---------------------------------------------------------------------------
// Internal geometry math helpers
// ---------------------------------------------------------------------------

/// Direction at the label's actual location, which can differ from the arc-length midpoint.
pub(crate) fn label_tangent(path: &FlattenedEdgePath, point: CanvasPoint) -> CanvasPoint {
    path.segments
        .iter()
        .filter_map(|segment| {
            let distance = distance_to_segment(point, segment.from, segment.to).ok()?;
            Some((distance, segment))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .and_then(|(_, segment)| unit_tangent(segment.from, segment.to))
        .unwrap_or(DEFAULT_TANGENT)
}

const DEFAULT_TANGENT: CanvasPoint = CanvasPoint { x: 1.0, y: 0.0 };

fn edge_center_label(source: CanvasPoint, target: CanvasPoint) -> Option<EdgePathLabel> {
    if !source.is_finite() || !target.is_finite() {
        return None;
    }
    let offset_x = (target.x - source.x).abs() * 0.5;
    let offset_y = (target.y - source.y).abs() * 0.5;
    let point = CanvasPoint {
        x: if target.x < source.x {
            target.x + offset_x
        } else {
            target.x - offset_x
        },
        y: if target.y < source.y {
            target.y + offset_y
        } else {
            target.y - offset_y
        },
    };
    point.is_finite().then_some(EdgePathLabel {
        point,
        offset_x,
        offset_y,
    })
}

fn bezier_label(
    source: CanvasPoint,
    control1: CanvasPoint,
    control2: CanvasPoint,
    target: CanvasPoint,
) -> Option<EdgePathLabel> {
    let point = CanvasPoint {
        x: source.x * 0.125 + control1.x * 0.375 + control2.x * 0.375 + target.x * 0.125,
        y: source.y * 0.125 + control1.y * 0.375 + control2.y * 0.375 + target.y * 0.125,
    };
    point.is_finite().then_some(EdgePathLabel {
        point,
        offset_x: (point.x - source.x).abs(),
        offset_y: (point.y - source.y).abs(),
    })
}

fn control_with_curvature(
    position: HandlePosition,
    from: CanvasPoint,
    to: CanvasPoint,
    curvature: f32,
) -> CanvasPoint {
    let dx = to.x - from.x;
    let dy = to.y - from.y;
    match position {
        HandlePosition::Left => {
            CanvasPoint::new(from.x - control_offset_2d(-dx, dy.abs(), curvature), from.y)
        }
        HandlePosition::Right => {
            CanvasPoint::new(from.x + control_offset_2d(dx, dy.abs(), curvature), from.y)
        }
        HandlePosition::Top => {
            CanvasPoint::new(from.x, from.y - control_offset_2d(-dy, dx.abs(), curvature))
        }
        HandlePosition::Bottom => {
            CanvasPoint::new(from.x, from.y + control_offset_2d(dy, dx.abs(), curvature))
        }
    }
}

/// Computes a C¹-smooth tangent magnitude along the handle's outward axis.
///
/// Unlike legacy fixed `0.5 * dx` curves, `curvature` continuously controls forward tension
/// (`0.0` = crisp straight line, `0.18` = taut Blender wire, `0.50` = fluid Shader/Blueprint
/// noodle, `0.85` = wide organic arc), blends gentle lateral lead-out on steep vertical drops
/// without overshooting short aligned spans, and gracefully sweeps outward on backward U-turns.
fn control_offset_2d(along: f32, across: f32, curvature: f32) -> f32 {
    let c = curvature.clamp(0.0, 2.0);
    if c <= 1e-4 {
        return 0.0;
    }
    if along >= 0.0 {
        let steepness = across / (along + across + 1.0);
        let base = along * (0.15 + 0.70 * c);
        let lead = (across * 0.35 * c).min(96.0 * c) * steepness;
        (base + lead).min((along + across) * 0.75)
    } else {
        (28.0 * c * (-along).sqrt() + 0.22 * across * c).max(28.0 * c)
    }
}

struct OrthogonalRoute {
    points: Vec<CanvasPoint>,
    label: EdgePathLabel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Axis {
    X,
    Y,
}

impl Axis {
    fn for_handle(position: HandlePosition) -> Self {
        match position {
            HandlePosition::Left | HandlePosition::Right => Self::X,
            HandlePosition::Top | HandlePosition::Bottom => Self::Y,
        }
    }

    fn opposite(self) -> Self {
        match self {
            Self::X => Self::Y,
            Self::Y => Self::X,
        }
    }
}

fn plan_orthogonal_route(
    source: EdgeEndpointPosition,
    target: EdgeEndpointPosition,
    offset: f32,
    step_position: f32,
    center: Option<CanvasPoint>,
    parallel_offset: f32,
) -> Option<OrthogonalRoute> {
    if !source.point.is_finite() || !target.point.is_finite() {
        return None;
    }
    let offset = if offset.is_finite() && offset >= 0.0 {
        offset
    } else {
        EdgeRoute::DEFAULT_ORTHOGONAL_OFFSET
    };
    let step_position = if step_position.is_finite() {
        step_position.clamp(0.0, 1.0)
    } else {
        EdgeRoute::DEFAULT_STEP_POSITION
    };
    let center = center.filter(|p| p.is_finite());

    let source_dir = handle_dir(source.position);
    let target_dir = handle_dir(target.position);
    let source_gap = translate_checked(source.point, source_dir, offset)?;
    let target_gap = translate_checked(target.point, target_dir, offset)?;
    let axis = Axis::for_handle(source.position);
    let route_dir = if coord(source_gap, axis) < coord(target_gap, axis) {
        1.0
    } else {
        -1.0
    };

    let mut source_gap_offset = CanvasPoint::default();
    let mut target_gap_offset = CanvasPoint::default();
    let mut intermediate = Vec::with_capacity(2);
    let mut label_point;

    if coord(source_dir, axis) * coord(target_dir, axis) == -1.0 {
        let center_axis = center.map_or_else(
            || {
                coord(source_gap, axis)
                    + (coord(target_gap, axis) - coord(source_gap, axis)) * step_position
            },
            |c| coord(c, axis),
        );
        let center_cross = center.map_or_else(
            || 0.5 * (coord(source_gap, axis.opposite()) + coord(target_gap, axis.opposite())),
            |c| coord(c, axis.opposite()),
        );
        label_point = point_from_axes(axis, center_axis, center_cross);
        let split_along = [
            point_from_axes(axis, center_axis, coord(source_gap, axis.opposite())),
            point_from_axes(axis, center_axis, coord(target_gap, axis.opposite())),
        ];
        let split_across = [
            point_from_axes(axis, coord(source_gap, axis), center_cross),
            point_from_axes(axis, coord(target_gap, axis), center_cross),
        ];
        intermediate.extend(if coord(source_dir, axis) == route_dir {
            split_along
        } else {
            split_across
        });
    } else {
        let src_axis_tgt_cross = point_from_axes(
            axis,
            coord(source_gap, axis),
            coord(target_gap, axis.opposite()),
        );
        let tgt_axis_src_cross = point_from_axes(
            axis,
            coord(target_gap, axis),
            coord(source_gap, axis.opposite()),
        );
        let mut bend = if coord(source_dir, axis) == route_dir {
            tgt_axis_src_cross
        } else {
            src_axis_tgt_cross
        };

        if source.position == target.position {
            let distance = (coord(source.point, axis) - coord(target.point, axis)).abs();
            if distance <= offset {
                let gap = (offset - 1.0).min(offset - distance).max(0.0);
                if coord(source_dir, axis) == route_dir {
                    set_coord(
                        &mut source_gap_offset,
                        axis,
                        if coord(source_gap, axis) > coord(source.point, axis) {
                            -gap
                        } else {
                            gap
                        },
                    );
                } else {
                    set_coord(
                        &mut target_gap_offset,
                        axis,
                        if coord(target_gap, axis) > coord(target.point, axis) {
                            -gap
                        } else {
                            gap
                        },
                    );
                }
            }
        } else if Axis::for_handle(target.position) != axis {
            let cross = axis.opposite();
            let same_dir = coord(source_dir, axis) == coord(target_dir, cross);
            let sc = coord(source_gap, cross);
            let tc = coord(target_gap, cross);
            let flip = (coord(source_dir, axis) == 1.0
                && ((!same_dir && sc > tc) || (same_dir && sc < tc)))
                || (coord(source_dir, axis) != 1.0
                    && ((!same_dir && sc < tc) || (same_dir && sc > tc)));
            if flip {
                bend = src_axis_tgt_cross;
            }
        }

        let adj_src = add_checked(source_gap, source_gap_offset)?;
        let adj_tgt = add_checked(target_gap, target_gap_offset)?;
        if let Some(custom) = center {
            if source.position == target.position {
                let along = coord(custom, axis);
                intermediate.push(point_from_axes(
                    axis,
                    along,
                    coord(adj_src, axis.opposite()),
                ));
                intermediate.push(point_from_axes(
                    axis,
                    along,
                    coord(adj_tgt, axis.opposite()),
                ));
                label_point = point_from_axes(
                    axis,
                    along,
                    0.5 * (coord(adj_src, axis.opposite()) + coord(adj_tgt, axis.opposite())),
                );
            } else {
                intermediate.push(point_from_axes(
                    axis,
                    coord(custom, axis),
                    coord(adj_src, axis.opposite()),
                ));
                intermediate.push(custom);
                intermediate.push(point_from_axes(
                    axis,
                    coord(adj_tgt, axis),
                    coord(custom, axis.opposite()),
                ));
                label_point = custom;
            }
        } else {
            bend = if bend == src_axis_tgt_cross {
                point_from_axes(axis, coord(adj_src, axis), coord(adj_tgt, axis.opposite()))
            } else {
                point_from_axes(axis, coord(adj_tgt, axis), coord(adj_src, axis.opposite()))
            };
            intermediate.push(bend);

            let axis_dist = (coord(adj_src, axis) - coord(bend, axis))
                .abs()
                .max((coord(adj_tgt, axis) - coord(bend, axis)).abs());
            let cross_dist = (coord(adj_src, axis.opposite()) - coord(bend, axis.opposite()))
                .abs()
                .max((coord(adj_tgt, axis.opposite()) - coord(bend, axis.opposite())).abs());
            label_point = if axis_dist >= cross_dist {
                point_from_axes(
                    axis,
                    0.5 * (coord(adj_src, axis) + coord(adj_tgt, axis)),
                    coord(bend, axis.opposite()),
                )
            } else {
                point_from_axes(
                    axis,
                    coord(bend, axis),
                    0.5 * (coord(adj_src, axis.opposite()) + coord(adj_tgt, axis.opposite())),
                )
            };
        }
    }

    let adj_src = add_checked(source_gap, source_gap_offset)?;
    let adj_tgt = add_checked(target_gap, target_gap_offset)?;
    let mut points = Vec::with_capacity(intermediate.len() + 4);
    push_distinct(&mut points, source.point);
    if intermediate.first().is_some_and(|first| *first != adj_src) {
        push_distinct(&mut points, adj_src);
    }
    for point in intermediate {
        push_distinct(&mut points, point);
    }
    if points.last().is_some_and(|last| *last != adj_tgt) {
        push_distinct(&mut points, adj_tgt);
    }
    push_distinct(&mut points, target.point);

    if parallel_offset != 0.0 {
        points = offset_polyline(points, parallel_offset, true, Some(&mut label_point))?;
    }

    Some(OrthogonalRoute {
        points,
        label: EdgePathLabel {
            point: label_point,
            offset_x: (label_point.x - source.point.x).abs(),
            offset_y: (label_point.y - source.point.y).abs(),
        },
    })
}

fn handle_dir(position: HandlePosition) -> CanvasPoint {
    match position {
        HandlePosition::Top => CanvasPoint::new(0.0, -1.0),
        HandlePosition::Right => CanvasPoint::new(1.0, 0.0),
        HandlePosition::Bottom => CanvasPoint::new(0.0, 1.0),
        HandlePosition::Left => CanvasPoint::new(-1.0, 0.0),
    }
}

fn coord(p: CanvasPoint, axis: Axis) -> f32 {
    match axis {
        Axis::X => p.x,
        Axis::Y => p.y,
    }
}

fn set_coord(p: &mut CanvasPoint, axis: Axis, val: f32) {
    match axis {
        Axis::X => p.x = val,
        Axis::Y => p.y = val,
    }
}

fn point_from_axes(axis: Axis, along: f32, across: f32) -> CanvasPoint {
    match axis {
        Axis::X => CanvasPoint::new(along, across),
        Axis::Y => CanvasPoint::new(across, along),
    }
}

fn translate_checked(p: CanvasPoint, dir: CanvasPoint, dist: f32) -> Option<CanvasPoint> {
    let out = CanvasPoint::new(p.x + dir.x * dist, p.y + dir.y * dist);
    out.is_finite().then_some(out)
}

fn add_checked(a: CanvasPoint, b: CanvasPoint) -> Option<CanvasPoint> {
    let out = CanvasPoint::new(a.x + b.x, a.y + b.y);
    out.is_finite().then_some(out)
}

fn push_distinct(points: &mut Vec<CanvasPoint>, p: CanvasPoint) {
    if points.last().is_none_or(|last| *last != p) {
        points.push(p);
    }
}

fn rounded_corner(
    before: CanvasPoint,
    corner: CanvasPoint,
    after: CanvasPoint,
    radius: f32,
) -> Option<(CanvasPoint, CanvasPoint)> {
    if (before.x == corner.x && corner.x == after.x)
        || (before.y == corner.y && corner.y == after.y)
    {
        return None;
    }
    let incoming = before.distance_to(corner);
    let outgoing = corner.distance_to(after);
    let bend = radius.min(incoming * 0.5).min(outgoing * 0.5);
    (bend > f32::EPSILON).then(|| {
        (
            interpolate_f32(corner, before, bend / incoming),
            interpolate_f32(corner, after, bend / outgoing),
        )
    })
}

fn interpolate_f32(from: CanvasPoint, to: CanvasPoint, amount: f32) -> CanvasPoint {
    CanvasPoint::new(
        from.x + (to.x - from.x) * amount,
        from.y + (to.y - from.y) * amount,
    )
}

fn interpolate_f64(from: CanvasPoint, to: CanvasPoint, amount: f64) -> CanvasPoint {
    CanvasPoint::new(
        (f64::from(from.x) + (f64::from(to.x) - f64::from(from.x)) * amount) as f32,
        (f64::from(from.y) + (f64::from(to.y) - f64::from(from.y)) * amount) as f32,
    )
}

fn push_line(commands: &mut Vec<PathCommand>, current: &mut CanvasPoint, point: CanvasPoint) {
    if *current != point {
        commands.push(PathCommand::LineTo(point));
        *current = point;
    }
}

fn push_segment(
    segments: &mut Vec<EdgePathSegment>,
    from: CanvasPoint,
    to: CanvasPoint,
    max_segments: usize,
) -> Result<(), EdgePathFlattenError> {
    if segments.len() >= max_segments {
        return Err(EdgePathFlattenError::SegmentLimitExceeded { max_segments });
    }
    segments.push(EdgePathSegment { from, to });
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Cubic {
    start: CanvasPoint,
    control1: CanvasPoint,
    control2: CanvasPoint,
    end: CanvasPoint,
}

fn flatten_cubic(
    segments: &mut Vec<EdgePathSegment>,
    curves: &mut QueryCurves,
    curve: Cubic,
    depth: u8,
    budget: usize,
    options: EdgeFlattenOptions,
) -> Result<(), EdgePathFlattenError> {
    let flatness = distance_to_segment(curve.control1, curve.start, curve.end)?
        .max(distance_to_segment(curve.control2, curve.start, curve.end)?);
    if flatness <= options.max_error || depth >= options.max_depth || budget <= 1 {
        if flatness > options.max_error {
            curves.0.push((segments.len(), curve, flatness.next_up()));
        }
        return push_segment(segments, curve.start, curve.end, options.max_segments);
    }
    let [left, right] = curve.split()?;
    let left_budget = (budget / 2).max(1);
    let before = segments.len();
    flatten_cubic(segments, curves, left, depth + 1, left_budget, options)?;
    let used = segments.len() - before;
    flatten_cubic(
        segments,
        curves,
        right,
        depth + 1,
        budget.saturating_sub(used).max(1),
        options,
    )
}

impl Cubic {
    fn split(self) -> Result<[Self; 2], EdgePathFlattenError> {
        let a = midpoint(self.start, self.control1)?;
        let b = midpoint(self.control1, self.control2)?;
        let c = midpoint(self.control2, self.end)?;
        let d = midpoint(a, b)?;
        let e = midpoint(b, c)?;
        let mid = midpoint(d, e)?;
        Ok([
            Self {
                start: self.start,
                control1: a,
                control2: d,
                end: mid,
            },
            Self {
                start: mid,
                control1: e,
                control2: c,
                end: self.end,
            },
        ])
    }
}

/// Sparse side table for chords accepted only because depth or work ran out.
/// The convex hull bounds deviation by the larger control-to-chord distance.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct QueryCurves(Vec<(usize, Cubic, f32)>);

impl QueryCurves {
    fn visit(
        &self,
        path: &FlattenedEdgePath,
        mut test: impl FnMut(EdgePathSegment, f32) -> bool,
    ) -> bool {
        // With nonzero error the predicate requests subdivision. With zero
        // error it tests the final chord. Bound extra work across the path.
        fn refine(
            curve: Cubic,
            error: f32,
            depth: u8,
            work: &mut usize,
            test: &mut impl FnMut(EdgePathSegment, f32) -> bool,
        ) -> bool {
            let chord = EdgePathSegment {
                from: curve.start,
                to: curve.end,
            };
            if error <= 0.0625 || depth == 0 || *work == 0 {
                return test(chord, 0.0);
            }
            if !test(chord, error) {
                return false;
            }
            let Ok(halves) = curve.split() else {
                return test(chord, 0.0);
            };
            *work -= 1;
            halves.into_iter().any(|c| {
                let bound = |p| distance_to_segment(p, c.start, c.end).unwrap_or(f32::INFINITY);
                refine(
                    c,
                    bound(c.control1).max(bound(c.control2)).next_up(),
                    depth - 1,
                    work,
                    test,
                )
            })
        }
        let mut pending = self.0.iter().peekable();
        let mut work = 4096;
        path.segments.iter().enumerate().any(|(i, &s)| {
            if let Some(&&(_, c, error)) = pending.peek().filter(|e| e.0 == i) {
                pending.next();
                refine(c, error, 16, &mut work, &mut test)
            } else {
                test(s, 0.0)
            }
        })
    }

    pub(crate) fn distance(
        &self,
        path: &FlattenedEdgePath,
        point: CanvasPoint,
        radius: f32,
    ) -> Result<Option<f32>, EdgePathFlattenError> {
        if self.0.is_empty() {
            return flattened_edge_distance(path, point);
        }
        // A chord endpoint lies on the curve. Seed an upper bound so faraway
        // intervals cannot use up the refinement budget before the nearest one.
        let mut best = self.0.iter().fold(f32::INFINITY, |best, (_, c, _)| {
            best.min(point.distance_to(c.start))
                .min(point.distance_to(c.end))
        });
        self.visit(path, |s, error| {
            let distance = distance_to_segment(point, s.from, s.to).unwrap_or(f32::INFINITY);
            if error > 0.0 {
                return distance - error <= best.min(radius);
            }
            best = best.min(distance);
            best == 0.0
        });
        Ok(best.is_finite().then_some(best))
    }

    pub(crate) fn intersects(
        &self,
        path: &FlattenedEdgePath,
        rect: CanvasRect,
        test: impl Fn(EdgePathSegment) -> bool,
    ) -> bool {
        self.visit(path, |s, error| {
            if error == 0.0 {
                return test(s);
            }
            CanvasRect::from_points(s.from, s.to)
                .and_then(|b| b.expand(error))
                .is_none_or(|b| b.intersects(rect))
        })
    }
}

fn midpoint(a: CanvasPoint, b: CanvasPoint) -> Result<CanvasPoint, EdgePathFlattenError> {
    let m = CanvasPoint::new(a.x * 0.5 + b.x * 0.5, a.y * 0.5 + b.y * 0.5);
    m.is_finite()
        .then_some(m)
        .ok_or(EdgePathFlattenError::InvalidGeometry)
}

fn distance_to_segment(
    point: CanvasPoint,
    a: CanvasPoint,
    b: CanvasPoint,
) -> Result<f32, EdgePathFlattenError> {
    let dx = f64::from(b.x) - f64::from(a.x);
    let dy = f64::from(b.y) - f64::from(a.y);
    let px = f64::from(point.x) - f64::from(a.x);
    let py = f64::from(point.y) - f64::from(a.y);
    let len_sq = dx * dx + dy * dy;
    let t = if len_sq == 0.0 {
        0.0
    } else {
        ((px * dx + py * dy) / len_sq).clamp(0.0, 1.0)
    };
    let d = (px - t * dx).hypot(py - t * dy) as f32;
    d.is_finite()
        .then_some(d)
        .ok_or(EdgePathFlattenError::InvalidGeometry)
}

#[derive(Debug, Default)]
struct PathBounds {
    min_x: f32,
    min_y: f32,
    max_x: f32,
    max_y: f32,
    initialized: bool,
}

impl PathBounds {
    fn include(&mut self, point: CanvasPoint) -> Result<(), EdgePathFlattenError> {
        if !point.is_finite() {
            return Err(EdgePathFlattenError::InvalidGeometry);
        }
        if !self.initialized {
            self.min_x = point.x;
            self.min_y = point.y;
            self.max_x = point.x;
            self.max_y = point.y;
            self.initialized = true;
        } else {
            self.min_x = self.min_x.min(point.x);
            self.min_y = self.min_y.min(point.y);
            self.max_x = self.max_x.max(point.x);
            self.max_y = self.max_y.max(point.y);
        }
        Ok(())
    }

    fn finish(self) -> Result<Option<CanvasRect>, EdgePathFlattenError> {
        if !self.initialized {
            return Ok(None);
        }
        CanvasRect::from_points(
            CanvasPoint::new(self.min_x, self.min_y),
            CanvasPoint::new(self.max_x, self.max_y),
        )
        .map(Some)
        .ok_or(EdgePathFlattenError::InvalidGeometry)
    }
}

fn command_endpoint(command: &PathCommand) -> CanvasPoint {
    match *command {
        PathCommand::MoveTo(p) | PathCommand::LineTo(p) => p,
        PathCommand::CubicTo { to, .. } => to,
    }
}

fn source_tangent(path: &EdgePath) -> Option<CanvasPoint> {
    let mut current = None;
    for command in &path.commands {
        match *command {
            PathCommand::MoveTo(p) => current = Some(p),
            PathCommand::LineTo(to) => {
                let from = current?;
                if let Some(t) = unit_tangent(from, to) {
                    return Some(t);
                }
                current = Some(to);
            }
            PathCommand::CubicTo {
                control1,
                control2,
                to,
            } => {
                let from = current?;
                if let Some(t) = unit_tangent(from, control1)
                    .or_else(|| unit_tangent(from, control2))
                    .or_else(|| unit_tangent(from, to))
                {
                    return Some(t);
                }
                current = Some(to);
            }
        }
    }
    None
}

fn target_tangent(path: &EdgePath) -> Option<CanvasPoint> {
    let mut current = None;
    let mut tangent = None;
    for command in &path.commands {
        match *command {
            PathCommand::MoveTo(p) => current = Some(p),
            PathCommand::LineTo(to) => {
                let from = current?;
                tangent = unit_tangent(from, to).or(tangent);
                current = Some(to);
            }
            PathCommand::CubicTo {
                control1,
                control2,
                to,
            } => {
                let from = current?;
                tangent = unit_tangent(control2, to)
                    .or_else(|| unit_tangent(control1, to))
                    .or_else(|| unit_tangent(from, to))
                    .or(tangent);
                current = Some(to);
            }
        }
    }
    tangent
}

fn segment_length(seg: EdgePathSegment) -> f64 {
    (f64::from(seg.to.x) - f64::from(seg.from.x)).hypot(f64::from(seg.to.y) - f64::from(seg.from.y))
}

pub(crate) fn unit_tangent(from: CanvasPoint, to: CanvasPoint) -> Option<CanvasPoint> {
    let dx = f64::from(to.x) - f64::from(from.x);
    let dy = f64::from(to.y) - f64::from(from.y);
    let len = dx.hypot(dy);
    if !len.is_finite() || len <= f64::EPSILON {
        return None;
    }
    let out = CanvasPoint::new((dx / len) as f32, (dy / len) as f32);
    out.is_finite().then_some(out)
}

/// Shared screen-space dimensions and shaft-trim offsets for an [`EdgeMarkerKind`].
///
/// Keeping these metrics in the renderer-agnostic core guarantees that every adapter
/// (`jellyflow-gpui`, `jellyflow-gpui-kit`, `jellyflow-egui`, and custom renderers) paints
/// identical, zoom-aware, unclipped endpoint markers without drifting out of sync.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
#[non_exhaustive]
pub struct MarkerMetrics {
    /// Effective screen-space scale factor (`zoom.sqrt().clamp(0.75, 1.35) * marker_scale`).
    pub scale: f32,
    /// Tip-to-base length for directional polygons (`Arrow`, `ArrowClosed`, `Diamond`, `DiamondOpen`).
    pub length_px: f32,
    /// Half-width / wing span perpendicular to the marker axis.
    pub wing_px: f32,
    /// Circle radius for `Circle` and `CircleOpen`.
    pub radius_px: f32,
    /// Arc-length distance back from `tip` used to align curved arrowheads symmetrically
    /// around the incoming shaft (`direction = normalize(tip - point_at_chord)`).
    pub chord_length_px: f32,
    /// Distance to trim the painted shaft inward from `tip` so strokes meet solid markers
    /// cleanly without protruding through sharp tips or hollow interiors.
    pub shaft_trim_px: f32,
    /// Inward offset from `tip` to the center of border-tangent shapes (`Circle`, `CircleOpen`,
    /// `Bar`) so foreground cards never slice markers in half.
    pub center_inset_px: f32,
}

impl MarkerMetrics {
    /// Returns whether this marker produces visible geometry.
    #[must_use]
    pub const fn is_visible(self) -> bool {
        self.scale > 0.0
            && self.scale.is_finite()
            && self.length_px.is_finite()
            && self.wing_px.is_finite()
            && self.radius_px.is_finite()
            && self.chord_length_px.is_finite()
            && self.shaft_trim_px.is_finite()
            && self.center_inset_px.is_finite()
    }
}

/// Resolved endpoint marker pose in screen-space coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct MarkerPose {
    /// Exact border contact / apex point in screen coordinates.
    pub tip: ViewPoint,
    /// Unit outward direction pointing along the arc-length chord toward `tip`.
    pub direction: ViewPoint,
    /// Resolved marker metrics for painting and shaft trimming.
    pub metrics: MarkerMetrics,
}

impl MarkerPose {
    /// Constructs a resolved marker pose with a unit outward direction.
    #[must_use]
    pub const fn new(tip: ViewPoint, direction: ViewPoint, metrics: MarkerMetrics) -> Self {
        Self {
            tip,
            direction,
            metrics,
        }
    }

    /// Center point inset from `tip` along `-direction` by `metrics.center_inset_px`.
    #[must_use]
    pub fn inset_center(self) -> ViewPoint {
        ViewPoint::new(
            self.tip.x - self.direction.x * self.metrics.center_inset_px,
            self.tip.y - self.direction.y * self.metrics.center_inset_px,
        )
    }
}

/// Computes canonical screen-space metrics for `kind` at viewport `zoom` and `marker_scale`.
#[must_use]
pub fn marker_metrics(kind: EdgeMarkerKind, zoom: f32, marker_scale: f32) -> MarkerMetrics {
    if kind == EdgeMarkerKind::None
        || !zoom.is_finite()
        || zoom <= 0.0
        || !marker_scale.is_finite()
        || marker_scale <= 0.0
    {
        return MarkerMetrics::default();
    }
    let scale = zoom.sqrt().clamp(0.75, 1.35) * marker_scale;
    if !scale.is_finite() || scale <= 0.0 {
        return MarkerMetrics::default();
    }
    let metrics = match kind {
        EdgeMarkerKind::None => MarkerMetrics::default(),
        EdgeMarkerKind::Arrow => MarkerMetrics {
            scale,
            length_px: 9.5 * scale,
            wing_px: 4.5 * scale,
            radius_px: 0.0,
            chord_length_px: 9.5 * scale,
            shaft_trim_px: 1.5 * scale,
            center_inset_px: 0.0,
        },
        EdgeMarkerKind::ArrowClosed => MarkerMetrics {
            scale,
            length_px: 9.5 * scale,
            wing_px: 4.5 * scale,
            radius_px: 0.0,
            chord_length_px: 9.5 * scale,
            shaft_trim_px: 6.8 * scale,
            center_inset_px: 0.0,
        },
        EdgeMarkerKind::Circle => MarkerMetrics {
            scale,
            length_px: 0.0,
            wing_px: 0.0,
            radius_px: 3.8 * scale,
            chord_length_px: 3.8 * scale,
            shaft_trim_px: 3.8 * scale,
            center_inset_px: 3.8 * scale,
        },
        EdgeMarkerKind::CircleOpen => MarkerMetrics {
            scale,
            length_px: 0.0,
            wing_px: 0.0,
            radius_px: 3.8 * scale,
            chord_length_px: 7.6 * scale,
            shaft_trim_px: 7.2 * scale,
            center_inset_px: 3.8 * scale,
        },
        EdgeMarkerKind::Diamond => MarkerMetrics {
            scale,
            length_px: 11.5 * scale,
            wing_px: 4.0 * scale,
            radius_px: 0.0,
            chord_length_px: 11.5 * scale,
            shaft_trim_px: 6.0 * scale,
            center_inset_px: 0.0,
        },
        EdgeMarkerKind::DiamondOpen => MarkerMetrics {
            scale,
            length_px: 11.5 * scale,
            wing_px: 4.0 * scale,
            radius_px: 0.0,
            chord_length_px: 11.5 * scale,
            shaft_trim_px: 11.0 * scale,
            center_inset_px: 0.0,
        },
        EdgeMarkerKind::Bar => MarkerMetrics {
            scale,
            length_px: 0.0,
            wing_px: 5.2 * scale,
            radius_px: 0.0,
            chord_length_px: 0.0,
            shaft_trim_px: 1.5 * scale,
            center_inset_px: 1.5 * scale,
        },
    };
    if metrics.is_visible() {
        metrics
    } else {
        MarkerMetrics::default()
    }
}

fn polyline_point_and_tangent_at(
    segments: &[(ViewPoint, ViewPoint, f64)],
    dist: f64,
) -> Option<(ViewPoint, ViewPoint)> {
    let mut remaining = dist.max(0.0);
    for &(a, b, len) in segments {
        if len == 0.0 || a == b {
            continue;
        }
        if remaining <= len {
            let t = (remaining / len).clamp(0.0, 1.0);
            let x = (1.0 - t) * f64::from(a.x) + t * f64::from(b.x);
            let y = (1.0 - t) * f64::from(a.y) + t * f64::from(b.y);
            let pt = ViewPoint::new(x as f32, y as f32);
            let tan = ViewPoint::new(b.x - a.x, b.y - a.y);
            return (pt.is_finite() && tan.is_finite()).then_some((pt, tan));
        }
        remaining -= len;
    }
    segments
        .iter()
        .rfind(|(a, b, len)| a != b && *len > 0.0)
        .and_then(|&(a, b, _)| {
            let tan = ViewPoint::new(b.x - a.x, b.y - a.y);
            (b.is_finite() && tan.is_finite()).then_some((b, tan))
        })
}

fn normalize_view_dir(dx: f64, dy: f64) -> Option<ViewPoint> {
    let len = dx.hypot(dy);
    if !len.is_finite() || len <= 1e-6 {
        return None;
    }
    let dir = ViewPoint::new((dx / len) as f32, (dy / len) as f32);
    dir.is_finite().then_some(dir)
}

/// Samples a screen-space marker tip at `tip_dist` within `[span_start, span_end]` and aligns
/// its axis along the arc-length chord back into the curve (`metrics.chord_length_px`).
///
/// Using the chord from `tip` to `point_at_chord` keeps curved arrowheads symmetrically straddling
/// tight S-curves and arcs instead of letting one wing overlap the bent shaft.
#[must_use]
pub fn sample_polyline_marker_pose(
    segments: &[(ViewPoint, ViewPoint, f64)],
    span_start: f64,
    span_end: f64,
    tip_dist: f64,
    from_start: bool,
    metrics: MarkerMetrics,
) -> Option<MarkerPose> {
    if !metrics.is_visible()
        || !span_start.is_finite()
        || !span_end.is_finite()
        || !tip_dist.is_finite()
        || span_start >= span_end
        || segments
            .iter()
            .any(|(a, b, len)| !len.is_finite() || *len < 0. || !a.is_finite() || !b.is_finite())
    {
        return None;
    }
    let tip_dist = tip_dist.clamp(span_start, span_end);
    let (tip, seg_tan) = polyline_point_and_tangent_at(segments, tip_dist)?;
    let fallback = if from_start {
        normalize_view_dir(-f64::from(seg_tan.x), -f64::from(seg_tan.y))
    } else {
        normalize_view_dir(f64::from(seg_tan.x), f64::from(seg_tan.y))
    };
    let chord = f64::from(metrics.chord_length_px.max(0.0));
    let chord_dist = if from_start {
        (tip_dist + chord).min(span_end)
    } else {
        (tip_dist - chord).max(span_start)
    };
    let has_chord = if from_start {
        chord_dist > tip_dist + 1e-3
    } else {
        tip_dist > chord_dist + 1e-3
    };
    let direction = if has_chord {
        polyline_point_and_tangent_at(segments, chord_dist)
            .and_then(|(back, _)| {
                normalize_view_dir(
                    f64::from(tip.x) - f64::from(back.x),
                    f64::from(tip.y) - f64::from(back.y),
                )
            })
            .or(fallback)?
    } else {
        fallback?
    };
    Some(MarkerPose {
        tip,
        direction,
        metrics,
    })
}

#[cfg(test)]
mod marker_tests {
    use super::*;

    #[test]
    fn curved_bezier_arrowhead_wings_straddle_shaft_symmetrically() {
        // Tight vertical-entry S-curve matching hub -> satellite cards in knowledge graphs.
        let path = bezier_edge_path(
            EdgeEndpointPosition {
                point: CanvasPoint::new(210.0, 160.0),
                position: HandlePosition::Top,
            },
            EdgeEndpointPosition {
                point: CanvasPoint::new(117.0, 113.0),
                position: HandlePosition::Bottom,
            },
            0.25,
        )
        .unwrap();
        let flat = flatten_edge_path(&path, EdgeFlattenOptions::new(0.1)).unwrap();
        let mut segments = Vec::new();
        let mut total = 0.0;
        for seg in flat.segments {
            let a = ViewPoint::new(seg.from.x, seg.from.y);
            let b = ViewPoint::new(seg.to.x, seg.to.y);
            let len = (f64::from(b.x) - f64::from(a.x)).hypot(f64::from(b.y) - f64::from(a.y));
            if len > 1e-4 {
                segments.push((a, b, len));
                total += len;
            }
        }
        let metrics = marker_metrics(EdgeMarkerKind::ArrowClosed, 1.0, 1.0);
        let pose =
            sample_polyline_marker_pose(&segments, 0.0, total, total, false, metrics).unwrap();
        // The curve point `length_px` back in arc length must lie directly on the arrowhead
        // centerline (zero perpendicular offset) and within sub-pixel chord shortening.
        let (curve_base, _) =
            polyline_point_and_tangent_at(&segments, total - f64::from(metrics.length_px)).unwrap();
        let to_base_x = pose.tip.x - curve_base.x;
        let to_base_y = pose.tip.y - curve_base.y;
        let perp_err = (to_base_x * pose.direction.y - to_base_y * pose.direction.x).abs();
        assert!(
            perp_err < 1e-3,
            "arrowhead centerline drifted {perp_err}px perpendicularly from curved shaft"
        );
        let arrow_base = ViewPoint::new(
            pose.tip.x - pose.direction.x * metrics.length_px,
            pose.tip.y - pose.direction.y * metrics.length_px,
        );
        let chord_err = (arrow_base.x - curve_base.x).hypot(arrow_base.y - curve_base.y);
        assert!(chord_err < 0.5, "arrowhead base chord error {chord_err}px");
        // Chord must tilt noticeably toward the incoming curve rather than staying pure (0, -1).
        assert!(
            pose.direction.x.abs() > 0.1,
            "expected chord orientation to tilt with tight S-curve, got {:?}",
            pose.direction
        );
    }

    #[test]
    fn circle_and_bar_markers_inset_outside_card_border_and_scale_with_zoom() {
        for kind in [EdgeMarkerKind::Circle, EdgeMarkerKind::CircleOpen] {
            let m = marker_metrics(kind, 1.0, 1.0);
            assert!((m.center_inset_px - m.radius_px).abs() < 1e-4);
            assert!(m.shaft_trim_px >= m.radius_px);
        }
        let bar = marker_metrics(EdgeMarkerKind::Bar, 1.0, 1.0);
        assert!(bar.center_inset_px > 0.0);
        let zoomed_out = marker_metrics(EdgeMarkerKind::ArrowClosed, 0.25, 1.0);
        let zoomed_in = marker_metrics(EdgeMarkerKind::ArrowClosed, 2.0, 1.0);
        assert!(zoomed_out.scale < 1.0 && zoomed_out.scale >= 0.75);
        assert!(zoomed_in.scale > 1.0 && zoomed_in.scale <= 1.35);
    }
}
