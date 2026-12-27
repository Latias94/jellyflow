//! Variable-width ribbons with shared inner anchors and round outer fans.

use super::{
    MAX_STROKE_WIDTH_PX, STROKE_TOLERANCE_PX, StrokeCap, StrokeSample, StrokeWalkScratch,
    flatten_edge_path_to_screen_into,
};
use crate::{PathCommand, ViewPoint, ViewportTransform};

#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct RibbonSection {
    pub center: ViewPoint,
    pub distance_px: f64,
    pub left: ViewPoint,
    pub right: ViewPoint,
    pub round_cap: bool,
}

/// Inner contour at one vertex on the requested side.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum RibbonJoin {
    /// Intersection of the inner offsets, possibly clamped to a cap.
    Miter(ViewPoint),
    /// Incoming and outgoing offsets which fold back onto the center.
    Folded { prev: ViewPoint, next: ViewPoint },
    /// No inner corner on this side.
    Straight,
}

/// One inner anchor shared by the inclusive vertex range `first..=last`.
/// Mesh renderers use the same topology for solid ink and its transparent fringe.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct RibbonJoinGroup {
    pub first: usize,
    pub last: usize,
    /// Positive for the left normal (-dy, dx), negative for the right.
    pub sign: f32,
    pub core: ViewPoint,
    pub fade: ViewPoint,
    /// Fractions from the last corner toward its preceding and following
    /// neighbors for full-width sections bounding a local fold.
    pub support_before: Option<f32>,
    pub support_after: Option<f32>,
    /// Connect this group's incoming support directly to the next group's
    /// outgoing support, skipping both fans on a short staircase.
    pub bridge_to_next: bool,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Vector {
    x: f32,
    y: f32,
}

impl std::ops::Neg for Vector {
    type Output = Self;
    fn neg(self) -> Self {
        self.scaled(-1.)
    }
}
impl Vector {
    pub(crate) fn scaled(self, f: f32) -> Self {
        Self {
            x: self.x * f,
            y: self.y * f,
        }
    }
    pub(crate) fn clockwise(self) -> Self {
        -self.normal()
    }

    pub(crate) fn between(a: ViewPoint, b: ViewPoint) -> Self {
        Self {
            x: b.x - a.x,
            y: b.y - a.y,
        }
    }

    pub(crate) fn dot(self, other: Self) -> f32 {
        self.x * other.x + self.y * other.y
    }

    pub(crate) fn cross(self, other: Self) -> f32 {
        self.x * other.y - self.y * other.x
    }

    pub(crate) fn along(self, point: ViewPoint, amount: f32) -> ViewPoint {
        ViewPoint::new(point.x + self.x * amount, point.y + self.y * amount)
    }

    pub(crate) fn normal(self) -> Self {
        Self {
            x: -self.y,
            y: self.x,
        }
    }

    pub(crate) fn rotated(self, angle: f32) -> Self {
        let (sin, cos) = angle.sin_cos();
        Self {
            x: self.x * cos - self.y * sin,
            y: self.y * cos + self.x * sin,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Leg {
    dir: Vector,
    len: f32,
}

impl Leg {
    fn new(a: ViewPoint, b: ViewPoint) -> Option<Self> {
        let delta = Vector::between(a, b);
        let len = delta.x.hypot(delta.y);
        (len > 0.0 && len.is_finite()).then_some(Self {
            dir: Vector {
                x: delta.x / len,
                y: delta.y / len,
            },
            len,
        })
    }
}

fn inner_joins(
    points: &[ViewPoint],
    radii: &[f32],
    legs: &[Leg],
    fringe: f32,
    joins: &mut Vec<RibbonJoinGroup>,
) {
    joins.clear();
    for i in 1..legs.len() {
        let next = legs[i].dir;
        let mut first = i;
        loop {
            let prev = legs[first - 1].dir;
            let turn = prev.cross(next);
            let dot = prev.dot(next);
            let sign = if turn < 0.0 { -1.0 } else { 1.0 };
            let offset = |extra: f32| {
                if dot <= -0.2 {
                    return points[i];
                }
                let radius = radii[first] + extra;
                let p = prev.normal().along(points[first], sign * radius);
                if turn.abs() <= 1e-6 {
                    return p;
                }
                if first == i {
                    return prev.along(p, -radius * turn.abs() / (1.0 + dot));
                }
                let q = next.normal().along(points[i], sign * (radii[i] + extra));
                prev.along(p, Vector::between(p, q).cross(next) / turn)
            };
            let mut join = RibbonJoinGroup {
                first,
                last: i,
                sign,
                core: offset(0.0),
                fade: offset(fringe),
                support_before: None,
                support_after: None,
                bridge_to_next: false,
            };
            if !join.core.is_finite() || !join.fade.is_finite() {
                join.core = points[i];
                join.fade = points[i];
            }
            let too_short =
                |distance: f32, minimum: f32| !distance.is_finite() || distance < minimum;
            // A new intersection can reverse several preceding inner edges.
            // Pop each crossing and intersect the surviving outermost legs again.
            let clearance = 0.02 * legs[first - 1].len;
            if let Some(last) = joins.last()
                && last.sign == sign
                && dot > -0.2
                && too_short(Vector::between(last.fade, join.fade).dot(prev), clearance)
            {
                let before = legs[last.first - 1].dir;
                if before.dot(next) > -0.2 && before.cross(next) * sign > 1e-4 {
                    first = last.first;
                    joins.pop();
                    continue;
                }
            }

            // Reserve 2% at either end (98% maximum miter reach). Only an
            // actual endpoint can supply a cap anchor for a short leg.
            let short_in = too_short(
                Vector::between(points[first - 1], join.fade).dot(prev),
                clearance,
            );
            let short_out = too_short(
                Vector::between(join.fade, points[i + 1]).dot(next),
                0.02 * legs[i].len,
            );
            let cap = match (short_in, short_out) {
                (true, false) if first == 1 => Some((0, prev)),
                (false, true) if i + 2 == points.len() => Some((i + 1, next)),
                _ => None,
            };
            if let Some((end, dir)) = cap {
                join.core = dir.normal().along(points[end], sign * radii[end]);
                join.fade = dir
                    .normal()
                    .along(points[end], sign * (radii[end] + fringe));
            } else if short_in || short_out {
                join.core = points[i];
                join.fade = points[i];
            }
            if !join.core.is_finite() || !join.fade.is_finite() {
                join.core = points[i];
                join.fade = points[i];
            }
            joins.push(join);
            break;
        }
    }
    // Decide supports after folding, since a later turn may consume an
    // earlier anchor. Use the fringe for both clearance and bridge length.
    for join in joins.iter_mut() {
        let first = join.first;
        let last = join.last;
        if join.core == points[last] {
            let support = |radius: f32, len: f32| {
                (radius > 0.0 && len > 2.0 * radius).then_some(radius / len)
            };
            join.support_before = support(radii[first] + fringe, legs[first - 1].len);
            join.support_after = support(radii[last] + fringe, legs[last].len);
        }
    }
    for index in 1..joins.len() {
        let second = joins[index];
        let first = &mut joins[index - 1];
        let i = first.last;
        first.bridge_to_next = first.first == i
            && second.last == i + 1
            && first.support_before.is_some()
            && second.support_after.is_some()
            && first.sign != second.sign
            && legs[i - 1].dir.dot(legs[i + 1].dir) > 0.999
            && legs[i].len <= radii[i].min(radii[i + 1]) + fringe;
    }
}

/// Resolve all corners together using the outermost (fringe) clearance.
/// Invalid geometry, negative radii and duplicate vertices yield no groups.
#[must_use]
pub fn solve_ribbon_joins_with_fringe(
    points: &[ViewPoint],
    radii: &[f32],
    fringe_px: f32,
) -> Vec<RibbonJoinGroup> {
    let mut scratch = RibbonScratch::default();
    solve_ribbon_joins_with_scratch(points, radii, fringe_px, &mut scratch);
    scratch.joins
}

/// Borrow the groups until the scratch is reused.
pub fn solve_ribbon_joins_with_scratch<'a>(
    points: &[ViewPoint],
    radii: &[f32],
    fringe_px: f32,
    scratch: &'a mut RibbonScratch,
) -> &'a [RibbonJoinGroup] {
    let RibbonScratch { legs, joins, .. } = scratch;
    legs.clear();
    joins.clear();
    if points.len() < 3
        || points.len() != radii.len()
        || !fringe_px.is_finite()
        || fringe_px < 0.0
        || radii
            .iter()
            .any(|&r| r < 0.0 || !(r + fringe_px).is_finite())
    {
        return &[];
    }
    for pair in points.windows(2) {
        let Some(leg) = Leg::new(pair[0], pair[1]) else {
            return &[];
        };
        legs.push(leg);
    }
    inner_joins(points, radii, legs, fringe_px, joins);
    joins
}

/// Classify each interior vertex in order. Use +1 for the left side and -1
/// for the right. Consecutive bends can share the same miter position.
#[must_use]
pub fn solve_ribbon_inner_joins(points: &[ViewPoint], radii: &[f32], side: f32) -> Vec<RibbonJoin> {
    let mut scratch = RibbonScratch::default();
    solve_ribbon_inner_joins_with_scratch(points, radii, side, &mut scratch);
    scratch.inner
}

pub fn solve_ribbon_inner_joins_with_scratch<'a>(
    points: &[ViewPoint],
    radii: &[f32],
    side: f32,
    scratch: &'a mut RibbonScratch,
) -> &'a [RibbonJoin] {
    scratch.inner.clear();
    if !side.is_finite()
        || side == 0.
        || solve_ribbon_joins_with_scratch(points, radii, 0., scratch).is_empty()
    {
        return &[];
    }
    let result = &mut scratch.inner;
    result.resize(points.len() - 2, RibbonJoin::Straight);
    for group in &scratch.joins {
        if group.sign != side.signum() {
            continue;
        }
        for i in group.first..=group.last {
            let prev = Vector::between(points[i - 1], points[i]);
            let next = Vector::between(points[i], points[i + 1]);
            if prev.cross(next) == 0.0 && prev.dot(next) > 0.0 {
                continue;
            }
            result[i - 1] = if group.core == points[i] {
                let offset = |v: Vector| {
                    v.normal()
                        .along(points[i], group.sign * radii[i] / v.x.hypot(v.y))
                };
                RibbonJoin::Folded {
                    prev: offset(prev),
                    next: offset(next),
                }
            } else {
                RibbonJoin::Miter(group.core)
            };
        }
    }
    result
}

/// Number of segments in a round outer fan. Include any fringe in the radius.
#[must_use]
pub fn ribbon_outer_arc_steps(angle_rad: f32, radius_px: f32) -> usize {
    (angle_rad.abs() * radius_px.sqrt() * 1.6)
        .max(1.0)
        .ceil()
        .min(32.0) as usize
}

fn section(
    sample: StrokeSample,
    dir: Vector,
    radius: f32,
    extension: f32,
    round_cap: bool,
) -> RibbonSection {
    let p = dir.along(sample.point, extension);
    RibbonSection {
        center: sample.point,
        distance_px: sample.distance_px,
        left: dir.normal().along(p, radius),
        right: dir.normal().along(p, -radius),
        round_cap,
    }
}

fn endpoint(
    sample: StrokeSample,
    dir: Vector,
    radius: f32,
    cap: StrokeCap,
    sign: f32,
) -> RibbonSection {
    let extension = if cap == StrokeCap::Square {
        sign * radius
    } else {
        0.0
    };
    section(sample, dir, radius, extension, cap == StrokeCap::Round)
}

fn support_section(
    joint: StrokeSample,
    neighbor: StrokeSample,
    dir: Vector,
    t: f32,
    radius_at: &impl Fn(f64) -> f32,
) -> Option<RibbonSection> {
    let sample = StrokeSample {
        point: Vector::between(joint.point, neighbor.point).along(joint.point, t),
        distance_px: joint.distance_px + (neighbor.distance_px - joint.distance_px) * f64::from(t),
    };
    let radius = radius_at(sample.distance_px);
    (radius.is_finite() && radius >= 0.0).then(|| section(sample, dir, radius, 0.0, false))
}

fn add_fan(
    sections: &mut Vec<RibbonSection>,
    sample: StrokeSample,
    radius: f32,
    prev: Vector,
    next: Vector,
    join: RibbonJoinGroup,
) {
    // Canonicalize negative zero so exact reversals always sweep outward.
    let angle = (prev.cross(next) + 0.0).atan2(prev.dot(next));
    let steps = if angle == 0.0 {
        0
    } else {
        ribbon_outer_arc_steps(angle, radius)
    };
    for j in 0..=steps {
        let dir = if j == 0 {
            prev
        } else if j == steps {
            next
        } else {
            prev.rotated(angle * j as f32 / steps as f32)
        };
        let outer = dir.normal().along(sample.point, -join.sign * radius);
        let (left, right) = if join.sign < 0.0 {
            (outer, join.core)
        } else {
            (join.core, outer)
        };
        sections.push(RibbonSection {
            center: sample.point,
            distance_px: sample.distance_px,
            left,
            right,
            round_cap: false,
        });
    }
}

fn valid_radii(radii: &[f32]) -> bool {
    radii.iter().all(|&r| r.is_finite() && r >= 0.0) && radii.iter().any(|&r| r > 0.0)
}

fn finite_sections(sections: &[RibbonSection]) -> bool {
    sections
        .iter()
        .all(|s| s.left.is_finite() && s.right.is_finite())
}

/// Reusable work storage for ribbon tessellation. One scratch can serve successive edges.
#[derive(Debug, Default)]
pub struct RibbonScratch {
    points: Vec<ViewPoint>,
    radii: Vec<f32>,
    legs: Vec<Leg>,
    joins: Vec<RibbonJoinGroup>,
    inner: Vec<RibbonJoin>,
    sections: Vec<RibbonSection>,
    strip: Vec<StrokeSample>,
    stopped: Vec<RibbonSection>,
}

/// Solve one continuous strip of samples with strictly increasing distances.
pub fn solve_strip_with_scratch(
    run: &[StrokeSample],
    cap: StrokeCap,
    radius_at: &impl Fn(f64) -> f32,
    emit: &mut impl FnMut(&[RibbonSection]),
    scratch: &mut RibbonScratch,
) {
    solve_strip_with_caps(run, [cap; 2], radius_at, emit, scratch);
}

/// Supply independent start and end caps, e.g. from [crate::StrokeCapPolicy::caps].
pub fn solve_strip_with_caps(
    run: &[StrokeSample],
    caps: [StrokeCap; 2],
    radius_at: &impl Fn(f64) -> f32,
    emit: &mut impl FnMut(&[RibbonSection]),
    scratch: &mut RibbonScratch,
) {
    if run.len() < 2 {
        return;
    }
    let RibbonScratch {
        points,
        radii,
        legs,
        joins,
        sections,
        ..
    } = scratch;
    points.clear();
    radii.clear();
    legs.clear();
    sections.clear();
    points.extend(run.iter().map(|s| s.point));
    radii.extend(run.iter().map(|s| radius_at(s.distance_px)));
    if !valid_radii(radii) {
        return;
    }
    for pair in points.windows(2) {
        let Some(leg) = Leg::new(pair[0], pair[1]) else {
            return;
        };
        legs.push(leg);
    }
    let last = run.len() - 1;
    sections.push(endpoint(run[0], legs[0].dir, radii[0], caps[0], -1.0));
    let mut bridge_end = false;
    inner_joins(points, radii, legs, 0.0, joins);
    for &join in joins.iter() {
        for i in join.first..=join.last {
            let prev = legs[i - 1].dir;
            let next = legs[i].dir;
            if i == join.first
                && let Some(t) = join.support_before
            {
                sections.extend(support_section(run[i], run[i - 1], prev, t, radius_at));
            }
            if !bridge_end && !join.bridge_to_next {
                add_fan(sections, run[i], radii[i], prev, next, join);
            }
            if i == join.last
                && let Some(t) = join.support_after
            {
                sections.extend(support_section(run[i], run[i + 1], next, t, radius_at));
            }
        }
        bridge_end = join.bridge_to_next;
    }
    sections.push(endpoint(
        run[last],
        legs[last - 1].dir,
        radii[last],
        caps[1],
        1.0,
    ));
    if finite_sections(sections) {
        emit(sections);
    }
}

/// Emit ordered sections, preserving every outer turn even when its inner
/// anchor is shared. Duplicate stops are skipped. Invalid samples and breaks
/// in arc length separate strips. Zero radius is allowed for tapered tips.
pub fn solve_ribbon_sections(
    run: &[StrokeSample],
    cap: StrokeCap,
    radius_at: impl Fn(f64) -> f32,
    emit: impl FnMut(&[RibbonSection]),
) {
    solve_ribbon_sections_with_scratch(run, cap, radius_at, emit, &mut RibbonScratch::default());
}

/// Like [solve_ribbon_sections], retaining temporary buffers between calls.
pub fn solve_ribbon_sections_with_scratch(
    run: &[StrokeSample],
    cap: StrokeCap,
    radius_at: impl Fn(f64) -> f32,
    emit: impl FnMut(&[RibbonSection]),
    scratch: &mut RibbonScratch,
) {
    solve_ribbon_sections_with_caps(run, [cap; 2], radius_at, emit, scratch);
}

/// Supply independent start and end caps, e.g. from [crate::StrokeCapPolicy::caps].
pub fn solve_ribbon_sections_with_caps(
    run: &[StrokeSample],
    caps: [StrokeCap; 2],
    radius_at: impl Fn(f64) -> f32,
    mut emit: impl FnMut(&[RibbonSection]),
    scratch: &mut RibbonScratch,
) {
    // Most dashes lie entirely on a single leg. Keep them on the stack.
    if let &[a, b] = run {
        if let Some(leg) = Leg::new(a.point, b.point)
            && leg.len > 0.001
            && a.distance_px.is_finite()
            && b.distance_px.is_finite()
            && a.distance_px < b.distance_px
        {
            let radii = [radius_at(a.distance_px), radius_at(b.distance_px)];
            if valid_radii(&radii) {
                let pair = [
                    endpoint(a, leg.dir, radii[0], caps[0], -1.0),
                    endpoint(b, leg.dir, radii[1], caps[1], 1.0),
                ];
                if finite_sections(&pair) {
                    emit(&pair);
                }
            }
        }
        return;
    }
    let mut strip = std::mem::take(&mut scratch.strip);
    strip.clear();
    for &sample in run {
        if !sample.point.is_finite() || !sample.distance_px.is_finite() {
            solve_strip_with_caps(&strip, caps, &radius_at, &mut emit, scratch);
            strip.clear();
            continue;
        }
        if let Some(last) = strip.last() {
            let length = last.point.distance_to(sample.point);
            if length <= 0.001 && (sample.distance_px - last.distance_px).abs() <= 0.001 {
                continue;
            }
            if length <= 0.001 || !length.is_finite() || sample.distance_px <= last.distance_px {
                solve_strip_with_caps(&strip, caps, &radius_at, &mut emit, scratch);
                strip.clear();
            }
        }
        // A redundant short leg must not limit the miter of an adjacent turn.
        if let [.., a, b] = strip.as_slice() {
            let before = Vector::between(a.point, b.point);
            let after = Vector::between(b.point, sample.point);
            if before.cross(after) == 0.0
                && before.dot(after) > 0.0
                && a.point
                    .distance_to(b.point)
                    .min(b.point.distance_to(sample.point))
                    <= 2.0 * radius_at(b.distance_px)
                && radius_at(a.distance_px) == radius_at(b.distance_px)
                && radius_at(b.distance_px) == radius_at(sample.distance_px)
            {
                strip.pop();
            }
        }
        strip.push(sample);
    }
    solve_strip_with_caps(&strip, caps, &radius_at, &mut emit, scratch);
    scratch.strip = strip;
}

/// Insert sorted absolute paint stops after geometric simplification. Split the
/// solved cross sections so a very short fade cannot shorten a neighboring miter.
pub fn solve_ribbon_sections_with_stops(
    run: &[StrokeSample],
    caps: [StrokeCap; 2],
    stops: &[f64],
    radius_at: impl Fn(f64) -> f32,
    mut emit: impl FnMut(&[RibbonSection]),
    scratch: &mut RibbonScratch,
) {
    let mut out = std::mem::take(&mut scratch.stopped);
    solve_ribbon_sections_with_caps(
        run,
        caps,
        radius_at,
        |sections| {
            let mut i = stops.partition_point(|d| *d <= sections[0].distance_px);
            if i == stops.len() || stops[i] >= sections.last().unwrap().distance_px {
                emit(sections);
                return;
            }
            out.clear();
            out.push(sections[0]);
            for pair in sections.windows(2) {
                let (a, b) = (pair[0], pair[1]);
                while let Some(&d) = stops.get(i)
                    && d < b.distance_px
                {
                    i += 1;
                    if d <= out.last().unwrap().distance_px {
                        continue;
                    }
                    let t = ((d - a.distance_px) / (b.distance_px - a.distance_px)) as f32;
                    let mix = |p, q| Vector::between(p, q).along(p, t);
                    out.push(RibbonSection {
                        distance_px: d,
                        center: mix(a.center, b.center),
                        left: mix(a.left, b.left),
                        right: mix(a.right, b.right),
                        round_cap: false,
                    });
                }
                out.push(b);
            }
            emit(&out);
        },
        scratch,
    );
    scratch.stopped = out;
}

/// Closed, consistently wound outline, including the final edge back to the first vertex.
#[must_use]
pub fn ribbon_outline_polygon(sections: &[RibbonSection]) -> Vec<ViewPoint> {
    let mut outline = Vec::new();
    ribbon_outline_polygon_into(sections, &mut outline);
    outline
}

pub fn ribbon_outline_polygon_into(sections: &[RibbonSection], outline: &mut Vec<ViewPoint>) {
    outline.clear();
    if sections.len() < 2 {
        return;
    }
    let first = &sections[0];
    let last = &sections[sections.len() - 1];
    outline.reserve(sections.len() * 2 + 15);
    let tip = |section: &RibbonSection, start: ViewPoint, outline: &mut Vec<ViewPoint>| {
        if section.round_cap {
            let offset = Vector::between(section.center, start);
            for j in 1..8 {
                let angle = -std::f32::consts::PI * j as f32 / 8.0;
                outline.push(offset.rotated(angle).along(section.center, 1.0));
            }
        }
    };
    outline.extend(sections.iter().map(|s| s.left));
    tip(last, last.left, outline);
    outline.extend(sections.iter().rev().map(|s| s.right));
    tip(first, first.right, outline);
    outline.push(first.left);
    outline.dedup();
}

/// Emit closed screen-space outlines with widths in logical pixels. The taper
/// follows cumulative arc length across all arms, with independent caps at each
/// move. Returns whether any outline was emitted. Reuse all three buffers across calls.
#[allow(clippy::too_many_arguments)]
pub fn walk_tapered_stroke_outlines_into(
    commands: &[PathCommand],
    viewport: ViewportTransform,
    start_width: f32,
    end_width: f32,
    cap: StrokeCap,
    walk: &mut StrokeWalkScratch,
    ribbon: &mut RibbonScratch,
    outline: &mut Vec<ViewPoint>,
    mut emit: impl FnMut(&[ViewPoint]),
) -> bool {
    outline.clear();
    if !viewport.is_valid()
        || [start_width, end_width]
            .iter()
            .any(|&w| !w.is_finite() || w <= 0.0)
    {
        return false;
    }
    let Some(total) =
        flatten_edge_path_to_screen_into(commands, viewport, STROKE_TOLERANCE_PX, walk)
    else {
        return false;
    };
    if total <= 0.0 {
        return false;
    }
    let start_w = start_width.min(MAX_STROKE_WIDTH_PX);
    let end_w = end_width.min(MAX_STROKE_WIDTH_PX);
    let mut emitted = false;
    let mut first = 0;
    let mut distance_px = 0.0;
    for last in walk
        .subpath_starts
        .iter()
        .map(|m| m.0)
        .chain([walk.screen_segments.len()])
    {
        let segments = &walk.screen_segments[first..last];
        first = last;
        if segments.is_empty() {
            continue;
        }
        walk.run.clear();
        walk.run.push(StrokeSample {
            point: segments[0].0,
            distance_px,
        });
        for &(_, point, length) in segments {
            distance_px += length;
            walk.run.push(StrokeSample { point, distance_px });
        }
        solve_ribbon_sections_with_caps(
            &walk.run,
            [cap; 2],
            |d| 0.5 * (start_w + (end_w - start_w) * (d / total) as f32),
            |sections| {
                ribbon_outline_polygon_into(sections, outline);
                if !outline.is_empty() {
                    emitted = true;
                    emit(outline);
                }
            },
            ribbon,
        );
    }
    emitted
}

/// Collect round-capped tapered outlines at unit zoom and zero pan.
#[must_use]
pub fn tapered_stroke_outlines(
    commands: &[PathCommand],
    start_width: f32,
    end_width: f32,
) -> Vec<Vec<ViewPoint>> {
    let mut outlines = Vec::new();
    walk_tapered_stroke_outlines_into(
        commands,
        ViewportTransform::default(),
        start_width,
        end_width,
        StrokeCap::Round,
        &mut StrokeWalkScratch::default(),
        &mut RibbonScratch::default(),
        &mut Vec::new(),
        |outline| outlines.push(outline.to_vec()),
    );
    outlines
}

#[cfg(test)]
mod tests {
    use super::*;
    use ViewPoint as P;

    fn run(points: &[P]) -> Vec<StrokeSample> {
        let mut distance_px = 0.;
        points
            .iter()
            .enumerate()
            .map(|(i, &point)| {
                if i > 0 {
                    distance_px += f64::from(points[i - 1].distance_to(point));
                }
                StrokeSample { point, distance_px }
            })
            .collect()
    }

    fn sections(
        points: &[P],
        cap: StrokeCap,
        radius_at: impl Fn(f64) -> f32,
    ) -> Vec<RibbonSection> {
        let mut result = Vec::new();
        solve_ribbon_sections(&run(points), cap, radius_at, |strip| {
            assert!(result.is_empty());
            result.extend_from_slice(strip);
        });
        result
    }

    #[test]
    fn consecutive_inner_crossings_share_one_anchor_and_keep_all_outer_samples() {
        for sign in [-1., 1.] {
            let points = [
                P::new(0., 0.),
                P::new(100., 0.),
                P::new(101., sign * 0.5),
                P::new(101.5, sign * 1.5),
                P::new(101.5, sign * 100.),
            ];
            let groups = solve_ribbon_joins_with_fringe(&points, &[6.; 5], 0.65);
            assert_eq!(groups.len(), 1);
            let group = groups[0];
            assert_eq!((group.first, group.last, group.sign), (1, 3, sign));
            assert_eq!(group.core, P::new(95.5, sign * 6.));
            assert!(group.fade.distance_to(P::new(94.85, sign * 6.65)) < 0.001);
            assert_eq!(
                solve_ribbon_inner_joins(&points, &[6.; 5], sign),
                [RibbonJoin::Miter(group.core); 3]
            );
            assert_eq!(
                solve_ribbon_inner_joins(&points, &[6.; 5], -sign),
                [RibbonJoin::Straight; 3]
            );
            let strip = sections(&points, StrokeCap::Butt, |_| 6.);
            for sample in &run(&points)[1..4] {
                let mut count = 0;
                for s in strip.iter().filter(|s| s.center == sample.point) {
                    let (inner, outer) = if sign > 0. {
                        (s.left, s.right)
                    } else {
                        (s.right, s.left)
                    };
                    assert_eq!(s.distance_px, sample.distance_px);
                    assert_eq!(inner, group.core);
                    assert!((outer.distance_to(s.center) - 6.).abs() < 0.001);
                    count += 1;
                }
                assert!(count > 1);
            }
        }
    }

    #[test]
    fn one_pixel_z_and_short_staircase_bridge_preserve_full_width() {
        for step in [1., -1., 4., -4.] {
            let points = [
                P::new(0., 0.),
                P::new(100., 0.),
                P::new(100., step),
                P::new(200., step),
            ];
            let groups = solve_ribbon_joins_with_fringe(&points, &[6., 6., 4., 4.], 0.65);
            assert!(groups[0].bridge_to_next);
            assert_eq!(groups[0].support_before, Some(6.65 / 100.));
            assert_eq!(groups[1].support_after, Some(4.65 / 100.));
            let strip = sections(
                &points,
                StrokeCap::Butt,
                |d| if d <= 100. { 6. } else { 4. },
            );
            assert_eq!(strip.len(), 4);
            assert_eq!(strip[1].left, P::new(94., 6.));
            assert_eq!(strip[1].right, P::new(94., -6.));
            assert_eq!(strip[2].left, P::new(104., step + 4.));
            assert_eq!(strip[2].right, P::new(104., step - 4.));
            assert!((strip[1].distance_px - 94.).abs() < 0.001);
            assert!((strip[2].distance_px - 104. - f64::from(step.abs())).abs() < 0.001);
        }
    }

    #[test]
    fn short_legs_fold_locally_and_cap_clamping_accounts_for_fringe() {
        let short = [P::new(-1., 0.), P::default(), P::new(0., 1.)];
        assert!(matches!(
            solve_ribbon_inner_joins(&short, &[6.; 3], 1.)[..],
            [RibbonJoin::Folded { .. }]
        ));
        let points = [P::new(-6.5, 0.), P::default(), P::new(0., 50.)];
        let core = solve_ribbon_joins_with_fringe(&points, &[6.; 3], 0.)[0];
        assert_eq!(core.core, P::new(-6., 6.));
        let wide = solve_ribbon_joins_with_fringe(&points, &[6.; 3], 0.65)[0];
        assert_eq!(wide.core, P::new(-6.5, 6.));
        assert_eq!(wide.fade, P::new(-6.5, 6.65));
        let steps = [
            P::new(0., 0.),
            P::new(100., 0.),
            P::new(100., 1.),
            P::new(130., 31.),
        ];
        let strip = sections(&steps, StrokeCap::Butt, |_| 6.);
        assert_eq!(strip[1].center, P::new(94., 0.));
        assert!(strip.iter().any(|s| s.left == steps[1]));
    }

    #[test]
    fn reversals_sweep_outward_and_sharp_bends_fold() {
        for (x, y) in [(1., 0.), (-1., 0.), (0., 1.), (0., -1.)] {
            let a = P::new(-50. * x, -50. * y);
            let strip = sections(&[a, P::default(), a], StrokeCap::Butt, |_| 6.);
            let reach = strip
                .iter()
                .flat_map(|s| [s.left, s.right])
                .map(|p| p.x * x + p.y * y)
                .fold(0.0_f32, f32::max);
            assert!((5.9..=6.01).contains(&reach));
        }
        let points = [P::new(-80., 0.), P::default(), P::new(-40., 20.)];
        let strip = sections(&points, StrokeCap::Round, |_| 6.);
        // Support sections keep both straight legs at full width up to one radius before the bend.
        assert_eq!(strip[1].center, P::new(-6., 0.));
        assert_eq!(strip[1].left, P::new(-6., 6.));
        assert_eq!(strip[1].right, P::new(-6., -6.));
        assert!(
            (strip[strip.len() - 2]
                .left
                .distance_to(strip[strip.len() - 2].right)
                - 12.)
                .abs()
                < 1e-3
        );
        let fan: Vec<_> = strip.iter().filter(|s| s.center == points[1]).collect();
        assert!(!fan.is_empty());
        assert!(
            fan.iter()
                .all(|s| s.left == points[1] && !s.round_cap && s.distance_px == 80.)
        );
        assert_eq!(ribbon_outer_arc_steps(0., 0.), 1);
        assert_eq!(ribbon_outer_arc_steps(-1., 4.), 4);
        assert_eq!(ribbon_outer_arc_steps(3., 1000.), 32);
    }

    #[test]
    fn tapered_caps_extend_only_at_real_endpoints_and_contours_close() {
        for cap in [StrokeCap::Round, StrokeCap::Square, StrokeCap::Butt] {
            let strip = sections(&[P::new(0., 0.), P::new(20., 0.)], cap, |d| {
                6. - d as f32 / 5.
            });
            let polygon = ribbon_outline_polygon(&strip);
            assert_eq!(polygon.first(), polygon.last());
            assert_eq!(polygon.len(), if cap == StrokeCap::Round { 19 } else { 5 });
            let (min, max) = if cap == StrokeCap::Butt {
                (0., 20.)
            } else {
                (-6., 22.)
            };
            assert_eq!(polygon.iter().map(|p| p.x).reduce(f32::min), Some(min));
            assert_eq!(polygon.iter().map(|p| p.x).reduce(f32::max), Some(max));
            let area: f32 = polygon
                .windows(2)
                .map(|w| w[0].x * w[1].y - w[0].y * w[1].x)
                .sum();
            assert!(area < 0.);
        }
    }

    #[test]
    fn straight_halo_preserves_full_coverage_up_to_the_fade() {
        let mut emitted = false;
        let samples = [0., 45., 47.25].map(|d| StrokeSample {
            point: P::new(d as f32, 0.),
            distance_px: d,
        });
        solve_ribbon_sections_with_stops(
            &samples,
            [StrokeCap::Butt; 2],
            &[45., 47.25],
            |_| 10.,
            |sections| {
                emitted = true;
                let coverage = |d| crate::stroke::crossing_coverage(&[45.0..55.0], d);
                let stops: Vec<_> = sections
                    .iter()
                    .map(|s| (s.distance_px, coverage(s.distance_px)))
                    .collect();
                assert_eq!(stops, [(0., 1.), (45., 1.), (47.25, 0.)]);
                for d in 0..=45 {
                    let t = d as f32 / 45.;
                    assert_eq!(stops[0].1 + t * (stops[1].1 - stops[0].1), 1.);
                }
            },
            &mut RibbonScratch::default(),
        );
        assert!(emitted);
    }
    #[test]
    fn short_collinear_leg_preserves_the_right_angle_outline() {
        let outline =
            |points: &[P]| ribbon_outline_polygon(&sections(points, StrokeCap::Butt, |_| 6.));
        let a = P::default();
        let b = P::new(100., 0.);
        let c = P::new(100., 100.);
        let expected = outline(&[a, b, c]);
        assert_eq!(outline(&[a, b, P::new(100., 1.), c]), expected);
        assert_eq!(outline(&[a, P::new(99., 0.), b, c]), expected);
    }

    #[test]
    fn invalid_stops_split_strips_and_degenerate_radii_emit_nothing() {
        let points = [
            P::default(),
            P::new(10., 0.),
            P::new(10., 0.),
            P::new(20., 0.),
        ];
        for r in [f32::NAN, f32::INFINITY, -1., 0.] {
            assert!(sections(&points, StrokeCap::Round, |_| r).is_empty());
        }
        assert!(solve_ribbon_joins_with_fringe(&points, &[1.; 3], 0.).is_empty());
        assert!(solve_ribbon_joins_with_fringe(&points, &[1.; 4], 0.).is_empty());
        assert!(
            sections(
                &[P::default(), P::new(0.0005, 0.)],
                StrokeCap::Round,
                |_| 2.
            )
            .is_empty()
        );
        assert!(ribbon_outline_polygon(&[]).is_empty());
        assert_eq!(sections(&points, StrokeCap::Butt, |_| 1.).len(), 3);
        let mut samples = run(&points);
        samples.insert(
            2,
            StrokeSample {
                point: P::new(f32::NAN, 0.),
                distance_px: 10.,
            },
        );
        let mut ranges = Vec::new();
        solve_ribbon_sections(
            &samples,
            StrokeCap::Round,
            |d| d as f32,
            |s| ranges.push(s[0].distance_px..s[1].distance_px),
        );
        assert_eq!(ranges, [0.0..10., 10.0..20.]);
    }

    #[test]
    fn merged_folded_join_group_computes_and_emits_support_before_on_first_vertex() {
        let points = [
            P::new(0., 0.),
            P::new(100., 0.),
            P::new(101., 0.5),
            P::new(101., 5.),
            P::new(105., 5.),
        ];
        let radii = [6.; 5];
        let joins = solve_ribbon_joins_with_fringe(&points, &radii, 0.65);
        let merged = joins
            .iter()
            .find(|g| g.first < g.last)
            .expect("expected merged join group with first < last");
        assert_eq!((merged.first, merged.last), (1, 2));
        let t = merged
            .support_before
            .expect("merged folded join group must compute support_before from legs[first - 1]");
        assert!(
            (t - 6.65 / 100.0).abs() < 1e-4,
            "unexpected support_before ratio {t}"
        );

        let secs = sections(&points, StrokeCap::Butt, |_| 6.0);
        // With fringe=0 in solve_strip_with_caps, support_before sits at x = 100 - 6 = 94.0 on leg 0.
        assert!(
            secs.iter().any(|s| {
                (s.center.x - 94.0).abs() < 0.2
                    && s.center.y.abs() < 0.1
                    && (s.left.y.abs() - 6.0).abs() < 0.1
                    && (s.right.y.abs() - 6.0).abs() < 0.1
            }),
            "expected support_before section at x≈94.0 on long incoming leg"
        );
    }
}
