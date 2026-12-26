use crate::geometry::{CanvasPoint, CanvasRect};
use crate::model::{EdgeRoute, HandlePosition};

use super::flatten::distance_to_segment;
use super::{
    EdgeEndpointPosition, EdgeFlattenOptions, EdgePathFlattenError, EdgePathSegment,
    FlattenedEdgePath, flatten_edge_path,
};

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

pub(crate) fn summary_brace(
    bounds: CanvasRect,
    side: HandlePosition,
    apex: CanvasPoint,
    shape: crate::SummaryBracketShape,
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
    let along = |t: f64| (f64::from(outer) + (f64::from(tip) - f64::from(outer)) * t) as f32;
    let rim = along(0.2);
    let spine = along(0.6);
    let radius = ((end - start) * 0.2).min(14.0);
    let mid = mid.max(start + radius).min(end - radius);
    let radius = radius.min(0.5 * (mid - start).min(end - mid)).max(0.0);
    use crate::SummaryBracketShape::*;
    let center = start * 0.5 + end * 0.5;
    let commands = match shape {
        StraightBar | SquareBracket => {
            let mut path = Vec::with_capacity(7);
            if shape == SquareBracket {
                path.push(PathCommand::MoveTo(point(rim, start)));
                path.push(PathCommand::LineTo(point(spine, start)));
            } else {
                path.push(PathCommand::MoveTo(point(spine, start)));
            }
            path.push(PathCommand::LineTo(point(spine, end)));
            if shape == SquareBracket {
                path.push(PathCommand::LineTo(point(rim, end)));
            }
            path.push(PathCommand::MoveTo(point(spine, center)));
            path.push(PathCommand::LineTo(point(tip, center)));
            if point(tip, center) != apex {
                path.push(PathCommand::LineTo(apex));
            }
            path
        }
        CurlyBrace => vec![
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
        ],
    };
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
        commands_conservative_bounds(&self.commands)
    }

    /// Analytic unit source-to-target tangent at the path's start endpoint.
    #[must_use]
    pub fn source_tangent(&self) -> Option<CanvasPoint> {
        commands_source_tangent(&self.commands)
    }

    /// Analytic unit source-to-target tangent at the path's end endpoint.
    #[must_use]
    pub fn target_tangent(&self) -> Option<CanvasPoint> {
        commands_target_tangent(&self.commands)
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

        if matches!(
            self.commands.as_slice(),
            [PathCommand::MoveTo(_), PathCommand::LineTo(_)]
        ) {
            return Ok(EdgePathSample {
                point: interpolate_f64(first_point, last_point, f64::from(progress)),
                tangent: unit_tangent(first_point, last_point).unwrap_or(DEFAULT_TANGENT),
            });
        }
        let flattened = flatten_edge_path(self, options)?;
        PathLengths::new(self, &flattened).sample(progress)
    }
}

/// Borrowed length sampler. A single label needs no allocated prefix table.
pub(crate) struct PathLengths<'a> {
    segments: &'a [EdgePathSegment],
    prefix: &'a [f64],
    total: f64,
    endpoints: Option<[EdgePathSample; 2]>,
}

impl<'a> PathLengths<'a> {
    pub(crate) fn new(route: &EdgePath, path: &'a FlattenedEdgePath) -> Self {
        Self::build(route, path, None)
    }

    pub(crate) fn build(
        route: &EdgePath,
        path: &'a FlattenedEdgePath,
        scratch: Option<&'a mut Vec<f64>>,
    ) -> Self {
        let mut prefix: &[f64] = &[];
        let total = match (path.segments.as_slice(), scratch) {
            ([_], _) => 1.0,
            (segments, Some(buffer)) => {
                buffer.clear();
                buffer.push(0.);
                let mut sum = 0.;
                for &segment in segments {
                    sum += segment_length(segment);
                    buffer.push(sum);
                }
                prefix = buffer;
                sum
            }
            (segments, None) => segments.iter().copied().map(segment_length).sum(),
        };
        Self {
            segments: &path.segments,
            prefix,
            total,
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
        if let [segment] = self.segments {
            return Ok(EdgePathSample {
                point: interpolate_f64(segment.from, segment.to, f64::from(progress)),
                tangent: unit_tangent(segment.from, segment.to).unwrap_or(start.tangent),
            });
        }
        if self.total <= f64::EPSILON {
            return Ok(start);
        }
        let distance = f64::from(progress) * self.total;
        // At a vertex, skip repeated points and use the outgoing tangent just as the scan does.
        let index = self
            .prefix
            .partition_point(|&d| d <= distance)
            .saturating_sub(1);
        let mut acc = self.prefix.get(index).copied().unwrap_or(0.);
        for &segment in &self.segments[index..] {
            let length = segment_length(segment);
            if acc + length > distance {
                let amount = ((distance - acc) / length).clamp(0., 1.);
                return Ok(EdgePathSample {
                    point: interpolate_f64(segment.from, segment.to, amount),
                    tangent: unit_tangent(segment.from, segment.to).unwrap_or(DEFAULT_TANGENT),
                });
            }
            acc += length;
        }
        Ok(end)
    }
}

/// Piecewise polyline connecting `source`, optional `waypoints`, and `target`.
#[must_use]
pub fn polyline_edge_path(
    source: EdgeEndpointPosition,
    target: EdgeEndpointPosition,
    waypoints: &[CanvasPoint],
) -> Option<EdgePath> {
    rounded_polyline_edge_path(source, target, waypoints, 0.0)
}

/// Builds a polyline whose interior corners are rounded in canvas units.
#[must_use]
pub fn rounded_polyline_edge_path(
    source: EdgeEndpointPosition,
    target: EdgeEndpointPosition,
    waypoints: &[CanvasPoint],
    border_radius: f32,
) -> Option<EdgePath> {
    if !EdgeRoute::polyline_rounded(border_radius).is_valid() {
        return None;
    }
    let points = polyline_points(source.point, target.point, waypoints)?;
    rounded_polyline_path(&points, border_radius)
}

pub(super) fn rounded_polyline_path(
    points: &[CanvasPoint],
    border_radius: f32,
) -> Option<EdgePath> {
    if border_radius == 0.0 {
        return polyline_path(points);
    }
    let mut path = rounded_path(points, polyline_midpoint_label(points)?, border_radius)?;
    if has_rounding(&path) {
        let flattened = flatten_edge_path(&path, Default::default()).ok()?;
        set_polyline_center(&mut path, &flattened, *points.first()?)?;
    }
    Some(path)
}

pub(super) fn has_rounding(path: &EdgePath) -> bool {
    path.commands
        .iter()
        .any(|cmd| matches!(cmd, PathCommand::CubicTo { .. }))
}

fn set_polyline_center(
    path: &mut EdgePath,
    flattened: &FlattenedEdgePath,
    first: CanvasPoint,
) -> Option<()> {
    let point = PathLengths::new(path, flattened).sample(0.5).ok()?.point;
    path.label = EdgePathLabel {
        point,
        offset_x: (point.x - first.x).abs().min(f32::MAX),
        offset_y: (point.y - first.y).abs().min(f32::MAX),
    };
    Some(())
}

impl EdgePath {
    pub(crate) fn recenter_rounded(
        &mut self,
        flat: &FlattenedEdgePath,
        first: CanvasPoint,
    ) -> Option<()> {
        if has_rounding(self) {
            set_polyline_center(self, flat, first)?;
        }
        self.is_finite().then_some(())
    }
    pub(crate) fn empty() -> Self {
        Self {
            commands: Vec::new(),
            label: EdgePathLabel {
                point: CanvasPoint::default(),
                offset_x: 0.,
                offset_y: 0.,
            },
        }
    }
}

pub(super) fn polyline_points(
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

pub(super) fn polyline_path(points: &[CanvasPoint]) -> Option<EdgePath> {
    let label = polyline_midpoint_label(points)?;
    let mut commands = Vec::with_capacity(points.len());
    commands.push(PathCommand::MoveTo(*points.first()?));
    for &p in &points[1..] {
        commands.push(PathCommand::LineTo(p));
    }
    Some(EdgePath { commands, label })
}

pub(super) fn rounded_path_into(
    points: &[CanvasPoint],
    radius: f32,
    commands: &mut Vec<PathCommand>,
) -> Option<()> {
    let radius = if radius.is_finite() && radius >= 0.0 {
        radius
    } else {
        EdgeRoute::DEFAULT_SMOOTH_STEP_RADIUS
    };
    let first = *points.first()?;
    commands.clear();
    commands.push(PathCommand::MoveTo(first));
    let mut current = first;
    for win in points.windows(3) {
        let [before, corner, after] = [win[0], win[1], win[2]];
        let Some((bend_start, bend_end)) = rounded_corner(before, corner, after, radius) else {
            push_line(commands, &mut current, corner);
            continue;
        };
        push_line(commands, &mut current, bend_start);
        commands.push(PathCommand::CubicTo {
            control1: interpolate_f64(bend_start, corner, 2.0 / 3.0),
            control2: interpolate_f64(bend_end, corner, 2.0 / 3.0),
            to: bend_end,
        });
        current = bend_end;
    }
    push_line(commands, &mut current, *points.last()?);
    Some(())
}

pub(super) fn rounded_path(
    points: &[CanvasPoint],
    label: EdgePathLabel,
    radius: f32,
) -> Option<EdgePath> {
    let mut commands = Vec::with_capacity(points.len() * 2);
    rounded_path_into(points, radius, &mut commands)?;
    Some(EdgePath { commands, label })
}

pub(super) fn polyline_midpoint_label(points: &[CanvasPoint]) -> Option<EdgePathLabel> {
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
                offset_x: (point.x - first.x).abs().min(f32::MAX),
                offset_y: (point.y - first.y).abs().min(f32::MAX),
            });
        }
        acc += len;
    }
    edge_center_label(first, last)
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

pub(super) fn edge_center_label(source: CanvasPoint, target: CanvasPoint) -> Option<EdgePathLabel> {
    if !source.is_finite() || !target.is_finite() {
        return None;
    }
    let point = interpolate_f64(source, target, 0.5);
    let offset_x = ((f64::from(target.x) - f64::from(source.x)).abs() * 0.5) as f32;
    let offset_y = ((f64::from(target.y) - f64::from(source.y)).abs() * 0.5) as f32;
    point.is_finite().then_some(EdgePathLabel {
        point,
        offset_x,
        offset_y,
    })
}

pub(super) fn translate_checked(
    p: CanvasPoint,
    dir: CanvasPoint,
    dist: f32,
) -> Option<CanvasPoint> {
    let out = CanvasPoint::new(p.x + dir.x * dist, p.y + dir.y * dist);
    out.is_finite().then_some(out)
}

pub(super) fn add_checked(a: CanvasPoint, b: CanvasPoint) -> Option<CanvasPoint> {
    let out = CanvasPoint::new(a.x + b.x, a.y + b.y);
    out.is_finite().then_some(out)
}

pub(super) fn push_distinct(points: &mut Vec<CanvasPoint>, p: CanvasPoint) {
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
    let incoming = segment_length(EdgePathSegment {
        from: before,
        to: corner,
    });
    let outgoing = segment_length(EdgePathSegment {
        from: corner,
        to: after,
    });
    let bend = f64::from(radius).min(incoming * 0.5).min(outgoing * 0.5);
    if bend <= f64::from(f32::EPSILON) {
        return None;
    }
    let start = interpolate_f64(corner, before, bend / incoming);
    let end = interpolate_f64(corner, after, bend / outgoing);
    // A sub-ULP corner at extreme world coordinates has no representable arc.
    (start != end).then_some((start, end))
}

pub(super) fn interpolate_f64(from: CanvasPoint, to: CanvasPoint, amount: f64) -> CanvasPoint {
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

#[derive(Debug, Default)]
pub(super) struct PathBounds {
    min_x: f32,
    min_y: f32,
    max_x: f32,
    max_y: f32,
    initialized: bool,
}

impl PathBounds {
    pub(super) fn include(&mut self, point: CanvasPoint) -> Result<(), EdgePathFlattenError> {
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

    pub(super) fn finish(self) -> Result<Option<CanvasRect>, EdgePathFlattenError> {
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

pub(crate) fn command_endpoint(command: &PathCommand) -> CanvasPoint {
    match *command {
        PathCommand::MoveTo(p) | PathCommand::LineTo(p) => p,
        PathCommand::CubicTo { to, .. } => to,
    }
}

pub fn commands_conservative_bounds(commands: &[PathCommand]) -> Option<CanvasRect> {
    let mut bounds = PathBounds::default();
    for command in commands {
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

pub(crate) fn commands_source_tangent(commands: &[PathCommand]) -> Option<CanvasPoint> {
    let mut current = None;
    for command in commands {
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

pub(crate) fn commands_target_tangent(commands: &[PathCommand]) -> Option<CanvasPoint> {
    let mut current = None;
    let mut tangent = None;
    for command in commands {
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

fn source_tangent(path: &EdgePath) -> Option<CanvasPoint> {
    commands_source_tangent(&path.commands)
}

fn target_tangent(path: &EdgePath) -> Option<CanvasPoint> {
    commands_target_tangent(&path.commands)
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
