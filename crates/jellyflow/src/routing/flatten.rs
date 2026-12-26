use crate::geometry::{CanvasPoint, CanvasRect};

use super::path::PathBounds;
use super::{
    DEFAULT_EDGE_FLATTEN_ERROR, DEFAULT_EDGE_FLATTEN_MAX_DEPTH, DEFAULT_EDGE_FLATTEN_MAX_SEGMENTS,
    DEFAULT_EDGE_INTERACTION_WIDTH, EdgePath, PathCommand,
};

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

/// The closest point on a routed path and its source-to-target arc-length position.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct EdgePathProjection {
    pub point: CanvasPoint,
    pub progress: f32,
    pub tangent: CanvasPoint,
    pub distance: f32,
}

impl EdgePathProjection {
    #[must_use]
    pub const fn new(
        point: CanvasPoint,
        progress: f32,
        tangent: CanvasPoint,
        distance: f32,
    ) -> Self {
        Self {
            point,
            progress,
            tangent,
            distance,
        }
    }
}

impl FlattenedEdgePath {
    #[must_use]
    pub fn project_point(&self, point: CanvasPoint) -> Option<EdgePathProjection> {
        if !point.is_finite() {
            return None;
        }
        let (px, py) = (f64::from(point.x), f64::from(point.y));
        let mut total = 0.0;
        let mut best = None;
        let mut min_distance = f64::INFINITY;
        for segment in &self.segments {
            let (x, y) = (f64::from(segment.from.x), f64::from(segment.from.y));
            let (dx, dy) = (f64::from(segment.to.x) - x, f64::from(segment.to.y) - y);
            let length = dx.hypot(dy);
            if length == 0.0 {
                continue;
            }
            let (tx, ty) = (dx / length, dy / length);
            let along = ((px - x) * tx + (py - y) * ty).clamp(0.0, length);
            let (cx, cy) = (x + tx * along, y + ty * along);
            let distance = (px - cx).hypot(py - cy);
            if distance < min_distance {
                min_distance = distance;
                best = Some((
                    CanvasPoint::new(cx as f32, cy as f32),
                    total + along,
                    CanvasPoint::new(tx as f32, ty as f32),
                ));
            }
            total += length;
        }
        let (point, along, tangent) = best?;
        let distance = min_distance as f32;
        distance
            .is_finite()
            .then(|| EdgePathProjection::new(point, (along / total) as f32, tangent, distance))
    }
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

pub fn flatten_commands(
    commands: &[PathCommand],
    options: EdgeFlattenOptions,
) -> Result<FlattenedEdgePath, EdgePathFlattenError> {
    let mut segments = Vec::new();
    let conservative_bounds = flatten_commands_into(commands, options, &mut segments)?;
    Ok(FlattenedEdgePath {
        segments,
        conservative_bounds,
    })
}

/// Replace the segments and return conservative canvas bounds. Errors leave the buffer empty.
pub fn flatten_commands_into(
    commands: &[PathCommand],
    options: EdgeFlattenOptions,
    out: &mut Vec<EdgePathSegment>,
) -> Result<Option<CanvasRect>, EdgePathFlattenError> {
    out.clear();
    flatten_into(commands, options, out, None, None).inspect_err(|_| out.clear())
}

pub(crate) fn flatten_for_queries(
    commands: &[PathCommand],
    options: EdgeFlattenOptions,
) -> Result<(FlattenedEdgePath, QueryCurves), EdgePathFlattenError> {
    refill_flattened_into(commands, options, Default::default(), Default::default())
}

pub(crate) fn refill_flattened_into(
    commands: &[PathCommand],
    options: EdgeFlattenOptions,
    mut flat: FlattenedEdgePath,
    mut curves: QueryCurves,
) -> Result<(FlattenedEdgePath, QueryCurves), EdgePathFlattenError> {
    flat.segments.clear();
    curves.0.clear();
    flat.conservative_bounds = flatten_into(
        commands,
        options,
        &mut flat.segments,
        Some(&mut curves),
        None,
    )?;
    Ok((flat, curves))
}

pub(crate) fn flatten_into(
    commands: &[PathCommand],
    options: EdgeFlattenOptions,
    segments: &mut Vec<EdgePathSegment>,
    mut curves: Option<&mut QueryCurves>,
    mut moves: Option<&mut Vec<(usize, f64)>>,
) -> Result<Option<CanvasRect>, EdgePathFlattenError> {
    let mut current = None;
    let mut bounds = PathBounds::default();

    let mut options = options;
    let mut remaining_curves = commands
        .iter()
        .filter(|c| matches!(c, PathCommand::CubicTo { .. }))
        .count();
    // Explicit commands always have a slot, even when subdivision exhausts its budget.
    // Reserve a fair share per corner on long rounded paths. Honor smaller explicit limits.
    if options.max_segments == DEFAULT_EDGE_FLATTEN_MAX_SEGMENTS {
        options.max_segments = options
            .max_segments
            .max(remaining_curves.saturating_mul(8).min(8192));
    }
    options.max_segments = options.max_segments.max(remaining_curves);
    for command in commands {
        match *command {
            PathCommand::MoveTo(to) => {
                if !segments.is_empty()
                    && let Some(moves) = moves.as_deref_mut()
                {
                    moves.push((segments.len(), 0.));
                }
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
                let available = options.max_segments.saturating_sub(segments.len());
                let budget = if remaining_curves >= 32 {
                    available / (remaining_curves + 1)
                } else {
                    available.saturating_sub(remaining_curves)
                }
                .max(1);
                flatten_cubic(
                    segments,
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

    bounds.finish()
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
    curves: &mut Option<&mut QueryCurves>,
    curve: Cubic,
    depth: u8,
    budget: usize,
    options: EdgeFlattenOptions,
) -> Result<(), EdgePathFlattenError> {
    let flatness = distance_to_segment(curve.control1, curve.start, curve.end)?
        .max(distance_to_segment(curve.control2, curve.start, curve.end)?);
    if flatness <= options.max_error || depth >= options.max_depth || budget <= 1 {
        if flatness > options.max_error
            && let Some(curves) = curves
        {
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
    pub(crate) fn reuse_from(&mut self, source: &Self) {
        self.0.clone_from(&source.0);
    }

    #[cfg(test)]
    pub(crate) fn storage(&self) -> (*const (), usize) {
        (self.0.as_ptr().cast(), self.0.capacity())
    }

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

pub(super) fn distance_to_segment(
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
