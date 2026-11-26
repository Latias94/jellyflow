use serde::{Deserialize, Serialize};

use crate::geometry::{CanvasPoint, CanvasRect, CanvasSize};
use crate::model::{EdgeRoute, HandlePosition};

pub const DEFAULT_EDGE_INTERACTION_WIDTH: f32 = 18.0;
pub const DEFAULT_EDGE_FLATTEN_ERROR: f32 = 0.75;
pub const DEFAULT_EDGE_FLATTEN_MAX_DEPTH: u8 = 12;
pub const DEFAULT_EDGE_FLATTEN_MAX_SEGMENTS: usize = 256;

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
    let point = match position {
        HandlePosition::Top => {
            CanvasPoint::new(rect.origin.x + rect.size.width * 0.5, rect.origin.y)
        }
        HandlePosition::Right => CanvasPoint::new(
            rect.origin.x + rect.size.width,
            rect.origin.y + rect.size.height * 0.5,
        ),
        HandlePosition::Bottom => CanvasPoint::new(
            rect.origin.x + rect.size.width * 0.5,
            rect.origin.y + rect.size.height,
        ),
        HandlePosition::Left => {
            CanvasPoint::new(rect.origin.x, rect.origin.y + rect.size.height * 0.5)
        }
    };
    point
        .is_finite()
        .then_some(EdgeEndpointPosition { point, position })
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

        // Short-circuit exact endpoints without flattening or allocating segments.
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

        let total_length: f64 = flattened
            .segments
            .iter()
            .map(|seg| segment_length(*seg))
            .sum();
        if total_length <= f64::EPSILON {
            return Ok(EdgePathSample {
                point: first_point,
                tangent: endpoint_tangent(self, progress).unwrap_or(DEFAULT_TANGENT),
            });
        }

        let target_length = f64::from(progress) * total_length;
        let mut traversed = 0.0;
        let mut last_non_degenerate = None;
        for &segment in &flattened.segments {
            let length = segment_length(segment);
            if length <= f64::EPSILON {
                continue;
            }
            last_non_degenerate = Some(segment);
            let segment_end = traversed + length;
            if target_length < segment_end || progress <= 0.0 {
                let amount = ((target_length - traversed) / length).clamp(0.0, 1.0);
                let point = interpolate_f64(segment.from, segment.to, amount);
                let tangent = if progress <= 0.0 {
                    source_tangent(self)
                } else {
                    unit_tangent(segment.from, segment.to)
                }
                .unwrap_or(DEFAULT_TANGENT);
                return Ok(EdgePathSample { point, tangent });
            }
            traversed = segment_end;
        }

        let last = last_non_degenerate.ok_or(EdgePathSampleError::EmptyPath)?;
        Ok(EdgePathSample {
            point: last.to,
            tangent: target_tangent(self)
                .or_else(|| unit_tangent(last.from, last.to))
                .unwrap_or(DEFAULT_TANGENT),
        })
    }
}

/// Resolves an [`EdgeRoute`] into a concrete [`EdgePath`].
#[must_use]
pub fn resolve_edge_path(route: EdgeRoute, endpoints: EdgePosition) -> Option<EdgePath> {
    let path = match route {
        EdgeRoute::Straight => straight_edge_path(endpoints.source, endpoints.target),
        EdgeRoute::Bezier { curvature } => {
            bezier_edge_path(endpoints.source, endpoints.target, curvature)
        }
        EdgeRoute::Orthogonal {
            offset,
            step_position,
            center,
        } => orthogonal_edge_path(
            endpoints.source,
            endpoints.target,
            offset,
            step_position,
            center,
        ),
        EdgeRoute::SmoothStep {
            offset,
            step_position,
            border_radius,
            center,
        } => smoothstep_edge_path(
            endpoints.source,
            endpoints.target,
            offset,
            step_position,
            border_radius,
            center,
        ),
    }?;
    path.is_finite().then_some(path)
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

#[must_use]
pub fn bezier_edge_path(
    source: EdgeEndpointPosition,
    target: EdgeEndpointPosition,
    curvature: f32,
) -> Option<EdgePath> {
    if !source.point.is_finite() || !target.point.is_finite() {
        return None;
    }
    let curvature = if curvature.is_finite() && curvature >= 0.0 {
        curvature
    } else {
        EdgeRoute::DEFAULT_BEZIER_CURVATURE
    };
    let control1 = control_with_curvature(source.position, source.point, target.point, curvature);
    let control2 = control_with_curvature(target.position, target.point, source.point, curvature);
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

#[must_use]
pub fn orthogonal_edge_path(
    source: EdgeEndpointPosition,
    target: EdgeEndpointPosition,
    offset: f32,
    step_position: f32,
    center: Option<CanvasPoint>,
) -> Option<EdgePath> {
    let route = plan_orthogonal_route(source, target, offset, step_position, center)?;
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
    let radius = if border_radius.is_finite() && border_radius >= 0.0 {
        border_radius
    } else {
        EdgeRoute::DEFAULT_SMOOTH_STEP_RADIUS
    };
    let route = plan_orthogonal_route(source, target, offset, step_position, center)?;
    let first = *route.points.first()?;
    let mut commands = Vec::with_capacity(route.points.len() * 2);
    commands.push(PathCommand::MoveTo(first));
    let mut current = first;
    for points in route.points.windows(3) {
        let [before, corner, after] = [points[0], points[1], points[2]];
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
    push_line(&mut commands, &mut current, *route.points.last()?);
    Some(EdgePath {
        commands,
        label: route.label,
    })
}

// ---------------------------------------------------------------------------
// Flattening & Hit Testing
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgeFlattenOptions {
    pub max_error: f32,
    pub max_depth: u8,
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

#[derive(Debug, Clone, PartialEq)]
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
    let flattened = flatten_edge_path(path, options.flatten)?;
    let mut min_distance = f32::INFINITY;
    for segment in flattened.segments {
        min_distance = min_distance.min(distance_to_segment(point, segment.from, segment.to)?);
    }
    Ok(min_distance.is_finite().then_some(min_distance))
}

pub fn flatten_edge_path(
    path: &EdgePath,
    options: EdgeFlattenOptions,
) -> Result<FlattenedEdgePath, EdgePathFlattenError> {
    let mut current = None;
    let mut segments = Vec::new();
    let mut bounds = PathBounds::default();

    let total_draw_cmds = path
        .commands
        .iter()
        .filter(|c| !matches!(c, PathCommand::MoveTo(_)))
        .count();
    let mut drawn_so_far = 0_usize;

    for command in &path.commands {
        match *command {
            PathCommand::MoveTo(to) => {
                bounds.include(to)?;
                current = Some(to);
            }
            PathCommand::LineTo(to) => {
                let from = current.ok_or(EdgePathFlattenError::InvalidGeometry)?;
                bounds.include(to)?;
                drawn_so_far += 1;
                push_segment(&mut segments, from, to, options.max_segments)?;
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
                drawn_so_far += 1;
                let reserved_after = total_draw_cmds.saturating_sub(drawn_so_far);
                let budget = options
                    .max_segments
                    .saturating_sub(segments.len())
                    .saturating_sub(reserved_after)
                    .max(1);
                flatten_cubic(
                    &mut segments,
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

    Ok(FlattenedEdgePath {
        segments,
        conservative_bounds: bounds.finish()?,
    })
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
    match position {
        HandlePosition::Left => {
            CanvasPoint::new(from.x - control_offset(from.x - to.x, curvature), from.y)
        }
        HandlePosition::Right => {
            CanvasPoint::new(from.x + control_offset(to.x - from.x, curvature), from.y)
        }
        HandlePosition::Top => {
            CanvasPoint::new(from.x, from.y - control_offset(from.y - to.y, curvature))
        }
        HandlePosition::Bottom => {
            CanvasPoint::new(from.x, from.y + control_offset(to.y - from.y, curvature))
        }
    }
}

fn control_offset(distance: f32, curvature: f32) -> f32 {
    if distance >= 0.0 {
        0.5 * distance
    } else {
        curvature * 25.0 * (-distance).sqrt()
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
    let label_point;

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

#[derive(Debug, Clone, Copy)]
struct Cubic {
    start: CanvasPoint,
    control1: CanvasPoint,
    control2: CanvasPoint,
    end: CanvasPoint,
}

fn flatten_cubic(
    segments: &mut Vec<EdgePathSegment>,
    curve: Cubic,
    depth: u8,
    budget: usize,
    options: EdgeFlattenOptions,
) -> Result<(), EdgePathFlattenError> {
    let flatness = distance_to_segment(curve.control1, curve.start, curve.end)?
        .max(distance_to_segment(curve.control2, curve.start, curve.end)?);
    // Gracefully emit the chord when flat enough, at max depth, or when segment budget is 1 so
    // left recursion can never starve right siblings and break hit-testing.
    if flatness <= options.max_error || depth >= options.max_depth || budget <= 1 {
        return push_segment(segments, curve.start, curve.end, options.max_segments);
    }
    let a = midpoint(curve.start, curve.control1)?;
    let b = midpoint(curve.control1, curve.control2)?;
    let c = midpoint(curve.control2, curve.end)?;
    let d = midpoint(a, b)?;
    let e = midpoint(b, c)?;
    let mid = midpoint(d, e)?;
    let left_budget = (budget / 2).max(1);
    let before = segments.len();
    flatten_cubic(
        segments,
        Cubic {
            start: curve.start,
            control1: a,
            control2: d,
            end: mid,
        },
        depth + 1,
        left_budget,
        options,
    )?;
    let used = segments.len().saturating_sub(before);
    let right_budget = budget.saturating_sub(used).max(1);
    flatten_cubic(
        segments,
        Cubic {
            start: mid,
            control1: e,
            control2: c,
            end: curve.end,
        },
        depth + 1,
        right_budget,
        options,
    )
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
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let len_sq = dx * dx + dy * dy;
    if !len_sq.is_finite() {
        return Err(EdgePathFlattenError::InvalidGeometry);
    }
    if len_sq <= f32::EPSILON {
        return checked_distance(point, a);
    }
    let t = (((point.x - a.x) * dx + (point.y - a.y) * dy) / len_sq).clamp(0.0, 1.0);
    checked_distance(point, CanvasPoint::new(a.x + t * dx, a.y + t * dy))
}

fn checked_distance(a: CanvasPoint, b: CanvasPoint) -> Result<f32, EdgePathFlattenError> {
    let d = (b.x - a.x).hypot(b.y - a.y);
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
        let rect = CanvasRect::new(
            CanvasPoint::new(self.min_x, self.min_y),
            CanvasSize::new(self.max_x - self.min_x, self.max_y - self.min_y),
        );
        rect.is_finite()
            .then_some(Some(rect))
            .ok_or(EdgePathFlattenError::InvalidGeometry)
    }
}

fn command_endpoint(command: &PathCommand) -> CanvasPoint {
    match *command {
        PathCommand::MoveTo(p) | PathCommand::LineTo(p) => p,
        PathCommand::CubicTo { to, .. } => to,
    }
}

fn endpoint_tangent(path: &EdgePath, progress: f32) -> Option<CanvasPoint> {
    if progress <= 0.5 {
        source_tangent(path).or_else(|| target_tangent(path))
    } else {
        target_tangent(path).or_else(|| source_tangent(path))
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

fn unit_tangent(from: CanvasPoint, to: CanvasPoint) -> Option<CanvasPoint> {
    let dx = f64::from(to.x) - f64::from(from.x);
    let dy = f64::from(to.y) - f64::from(from.y);
    let len = dx.hypot(dy);
    if !len.is_finite() || len <= f64::EPSILON {
        return None;
    }
    let out = CanvasPoint::new((dx / len) as f32, (dy / len) as f32);
    out.is_finite().then_some(out)
}
