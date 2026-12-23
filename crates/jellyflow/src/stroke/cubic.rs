//! Native cubic shafts in pane-local logical pixels. Only the final output is rounded to f32.
use super::{EdgeStrokeInterval, for_each_shaft_segment};
use crate::{MarkerPose, PathCommand, ViewPoint, ViewportTransform};
use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScreenCubic(pub [ViewPoint; 4]);

/// Immutable controls and their matching arc length.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MeasuredScreenCubic {
    curve: ScreenCubic,
    // At most four interior extrema plus the endpoint. Keeping their distances
    // prevents arc inversion from approaching a stationary tip from the wrong side.
    stops: [(f64, f64); 5],
}

#[derive(Clone, Copy)]
struct Point(f64, f64);
impl Point {
    fn view(self) -> ViewPoint {
        ViewPoint::new(self.0 as f32, self.1 as f32)
    }
    fn delta(self, other: Self) -> Self {
        Self(self.0 - other.0, self.1 - other.1)
    }
    fn norm(self) -> f64 {
        self.0.hypot(self.1)
    }
    fn dot(self, other: Self) -> f64 {
        self.0 * other.0 + self.1 * other.1
    }
    fn mix(self, b: Self, t: f64) -> Self {
        Self((1. - t) * self.0 + t * b.0, (1. - t) * self.1 + t * b.1)
    }
}
#[derive(Clone, Copy)]
struct Curve([Point; 4]);
impl Curve {
    fn point(self, t: f64) -> Point {
        self.split(t).0.0[3]
    }
    fn split(self, t: f64) -> (Self, Self) {
        let [a, b, c, d] = self.0;
        let (ab, bc, cd) = (a.mix(b, t), b.mix(c, t), c.mix(d, t));
        let (abc, bcd) = (ab.mix(bc, t), bc.mix(cd, t));
        let p = abc.mix(bcd, t);
        (Self([a, ab, abc, p]), Self([p, bcd, cd, d]))
    }
    // One third of the derivative, sufficient for unit tangents.
    fn tangent(self, t: f64) -> Point {
        let [a, b, c, d] = self.0;
        let middle = c.delta(b);
        b.delta(a).mix(middle, t).mix(middle.mix(d.delta(c), t), t)
    }
    fn gl5(self) -> f64 {
        let speed = |x: f64| self.tangent((1. + x) * 0.5).norm();
        let pair = |x: f64| speed(x) + speed(-x);
        1.5 * (0.5688888888888889 * speed(0.)
            + 0.4786286704993665 * pair(0.5384693101056831)
            + 0.2369268850561891 * pair(0.906179845938664))
    }
    fn integrate(self, estimate: f64, tol: f64, depth: u8) -> f64 {
        let [a, b, c, d] = self.0;
        let chord = d.delta(a).norm();
        let polygon = (b.delta(a).norm() + c.delta(b).norm() + d.delta(c).norm()).max(chord);
        if polygon - chord <= tol {
            return estimate.clamp(chord, polygon);
        }
        let (l, r) = self.split(0.5);
        let (left, right) = (l.gl5(), r.gl5());
        let sum = left + right;
        if depth == 0 || (sum - estimate).abs() <= tol.max(polygon * 1e-13) {
            return sum.clamp(chord, polygon);
        }
        l.integrate(left, tol * 0.5, depth - 1) + r.integrate(right, tol * 0.5, depth - 1)
    }
    fn measure(self) -> [(f64, f64); 5] {
        // A narrow reversal may lie entirely between quadrature samples. Split at
        // every axis extremum first, using the cancellation-safe quadratic roots.
        let mut roots = [1.; 5];
        let mut n = 0;
        let mut push = |t: f64| {
            if t > 0. && t < 1. {
                roots[n] = t;
                n += 1;
            }
        };
        for [p, q, r, s] in [self.0.map(|p| p.0), self.0.map(|p| p.1)] {
            let (u, v, w) = (q - p, r - q, s - r);
            let (a, b, c) = (u - 2. * v + w, 2. * (v - u), u);
            if a == 0. {
                if b != 0. {
                    push(-c / b);
                }
                continue;
            }
            let disc = b.mul_add(b, -4. * a * c);
            if disc >= 0. {
                let q = -0.5 * (b + disc.sqrt().copysign(b));
                push(q / a);
                if q != 0. {
                    push(c / q);
                }
            }
        }
        roots[..n].sort_unstable_by(f64::total_cmp);
        let (mut rest, mut prev, mut len) = (self, 0., 0.);
        let mut stops = [(0., 0.); 5];
        for (stop, end) in stops.iter_mut().zip(roots) {
            if end <= prev {
                *stop = (prev, len);
                continue;
            }
            let (piece, tail) = rest.split((end - prev) / (1. - prev));
            len += piece.integrate(piece.gl5(), 1e-7, 14);
            rest = tail;
            prev = end;
            *stop = (end, len);
        }
        stops
    }
    fn subcurve(self, a: f64, b: f64) -> Self {
        let (prefix, _) = self.split(b);
        prefix.split(a / b).1
    }
}
impl ScreenCubic {
    pub fn project(viewport: ViewportTransform, commands: &[PathCommand]) -> Option<Self> {
        let &[
            PathCommand::MoveTo(a),
            PathCommand::CubicTo {
                control1,
                control2,
                to,
            },
        ] = commands
        else {
            return None;
        };
        let p = |v| viewport.screen_point_for_canvas(v);
        Some(Self([p(a)?, p(control1)?, p(control2)?, p(to)?]))
    }
    fn precise(self) -> Curve {
        Curve(self.0.map(|p| Point(p.x.into(), p.y.into())))
    }
    pub fn length(self) -> f64 {
        if self.0.iter().all(|p| p.is_finite()) {
            self.precise().measure()[4].1
        } else {
            f64::NAN
        }
    }
    pub fn measure(self) -> Option<MeasuredScreenCubic> {
        if self.0.iter().any(|p| !p.is_finite()) {
            return None;
        }
        let stops = self.precise().measure();
        (stops[4].1 > 0.).then_some(MeasuredScreenCubic { curve: self, stops })
    }
}
impl MeasuredScreenCubic {
    pub fn curve(self) -> ScreenCubic {
        self.curve
    }
    pub fn length(self) -> f64 {
        self.stops[4].1
    }
    // Invert from the nearer endpoint with bracketed Newton steps at stationary points.
    fn parameter(self, d: f64) -> f64 {
        if d <= 0. {
            return 0.;
        }
        if d >= self.length() {
            return 1.;
        }
        let i = self.stops.partition_point(|&(_, distance)| distance < d);
        let (a, base) = if i == 0 { (0., 0.) } else { self.stops[i - 1] };
        let (b, end) = self.stops[i];
        // Snap only within floating-point error of an extremum. For a reversal
        // the two one-sided tangents point in opposite directions.
        let epsilon = 8. * f64::EPSILON;
        if (end - d).abs() <= epsilon * end {
            return b;
        }
        if (d - base).abs() <= epsilon * base {
            return a;
        }
        let mut curve = self.curve.precise().subcurve(a, b);
        let reverse = end - d < d - base;
        let goal = if reverse {
            curve.0.reverse();
            end - d
        } else {
            d - base
        };
        let (mut lo, mut hi, mut t) = (0., 1., goal / (end - base));
        for _ in 0..48 {
            let (prefix, _) = curve.split(t);
            let err = prefix.integrate(prefix.gl5(), 1e-7, 14) - goal;
            if err.abs() <= 1e-9_f64.min(goal * 1e-9) {
                break;
            }
            if err < 0. {
                lo = t;
            } else {
                hi = t;
            }
            let next = t - err / (3. * curve.tangent(t).norm());
            t = if next > lo && next < hi {
                next
            } else {
                (lo + hi) * 0.5
            };
        }
        if reverse {
            b - (b - a) * t
        } else {
            a + (b - a) * t
        }
    }
    /// Exact de Casteljau subcurve between clamped arc distances.
    pub fn trim(self, range: Range<f64>) -> Option<ScreenCubic> {
        if range.is_empty() {
            return None;
        }
        let (a, b) = (self.parameter(range.start), self.parameter(range.end));
        if a >= b {
            return None;
        }
        Some(ScreenCubic(
            self.curve.precise().subcurve(a, b).0.map(Point::view),
        ))
    }
    pub fn split_outside_gaps(
        self,
        shaft: Range<f64>,
        gaps: &[Range<f64>],
        mut emit: impl FnMut(ScreenCubic),
    ) {
        for_each_shaft_segment(shaft, gaps, |span| {
            if let Some(curve) = self.trim(span) {
                emit(curve)
            }
        });
    }
    /// Splits the cubic along `shaft` around sorted, merged `gaps`, resolving endpoint vs.
    /// interior crossing-cut caps directly from each emitted arc-length span so tiny dropped
    /// subcurves never desync subsequent caps.
    pub fn split_outside_gaps_with_caps(
        &self,
        shaft: Range<f64>,
        gaps: &[Range<f64>],
        policy: super::StrokeCapPolicy,
        mut emit: impl FnMut(ScreenCubic, super::StrokeCap, super::StrokeCap),
    ) {
        let shaft_start = shaft.start;
        let shaft_end = shaft.end;
        for_each_shaft_segment(shaft, gaps, |span| {
            if let Some(curve) = self.trim(span.clone()) {
                let start_cap = if span.start == shaft_start {
                    policy.endpoint_cap
                } else {
                    policy.crossing_cut_cap
                };
                let end_cap = if span.end == shaft_end {
                    policy.endpoint_cap
                } else {
                    policy.crossing_cut_cap
                };
                emit(curve, start_cap, end_cap);
            }
        });
    }
    /// Unit source-to-target analytic tangent at clamped arc-length `distance` along the curve.
    pub(crate) fn unit_tangent_at_distance(
        self,
        distance: f64,
        from_start: bool,
    ) -> Option<ViewPoint> {
        if !distance.is_finite() {
            return None;
        }
        let len = self.length();
        let d = distance.clamp(0.0, len);
        let t = self.parameter(d);
        let curve = self.curve.precise();
        let mut v = curve.tangent(t);
        if v.norm() <= len * 1e-12 {
            let step = if from_start { 1e-6 } else { -1e-6 };
            let local = (t + step).clamp(0.0, 1.0);
            v = curve.tangent(if local == t {
                (t - step).clamp(0.0, 1.0)
            } else {
                local
            });
        }
        let norm = v.norm();
        if norm == 0.0 || !norm.is_finite() {
            return None;
        }
        let dir = ViewPoint::new((v.0 / norm) as f32, (v.1 / norm) as f32);
        dir.is_finite().then_some(dir)
    }
    /// Outward marker pose at the inset tip, using `metrics.chord_length_px` inward along the
    /// curve (with a sharp-turn guard) and falling back to the analytic tangent when zero or collapsed.
    pub fn marker_pose(self, interval: &EdgeStrokeInterval, source: bool) -> Option<MarkerPose> {
        let (distance, metrics) = if source {
            (interval.source_tip_px, interval.source_metrics)
        } else {
            (interval.target_tip_px, interval.target_metrics)
        };
        if !metrics.is_visible()
            || !distance.is_finite()
            || !interval.source_tip_px.is_finite()
            || !interval.target_tip_px.is_finite()
        {
            return None;
        }
        let span_start = interval.source_tip_px.clamp(0., self.length());
        let span_end = interval.target_tip_px.clamp(0., self.length());
        if span_start > span_end {
            return None;
        }
        let tip_dist = distance.clamp(span_start, span_end);
        let t = self.parameter(tip_dist);
        let curve = self.curve.precise();
        let tip = curve.point(t);
        let sign = if source { -1. } else { 1. };
        let mut v = curve.tangent(t);
        if v.norm() <= self.length() * 1e-12 {
            // Use the one-sided limit facing the interior of the shaft.
            let local = (t - sign * 1e-6).clamp(0., 1.);
            v = curve.tangent(if local == t {
                (t + sign * 1e-6).clamp(0., 1.)
            } else {
                local
            });
        }
        let norm = v.norm();
        if norm == 0. || !norm.is_finite() {
            return None;
        }
        let tip_dir = Point(sign * v.0 / norm, sign * v.1 / norm);
        let chord = f64::from(metrics.chord_length_px.max(0.0));
        let avail = if source {
            (span_end - tip_dist).max(0.0)
        } else {
            (tip_dist - span_start).max(0.0)
        };
        let effective_chord = chord.min(avail);
        let mut direction = tip_dir;
        if effective_chord > 1e-3 {
            let raw_back_dist = if source {
                tip_dist + effective_chord
            } else {
                tip_dist - effective_chord
            };
            let raw_back = curve.point(self.parameter(raw_back_dist));
            // When the clamped chord collapses (e.g. a short closed cubic), keep the analytic tangent.
            if tip.delta(raw_back).norm() > 1e-3 {
                const STEPS: usize = 16;
                let init_back = Point(-tip_dir.0, -tip_dir.1);
                let mut prev_back = init_back;
                let mut safe_pt = tip;
                let mut moved = 0.0_f64;
                for step in 1..=STEPS {
                    let sample_dist =
                        tip_dist + (raw_back_dist - tip_dist) * (step as f64 / STEPS as f64);
                    let sample_pt = curve.point(self.parameter(sample_dist));
                    let seg = sample_pt.delta(safe_pt);
                    let seg_len = seg.norm();
                    if seg_len <= 1e-6 || !seg_len.is_finite() {
                        continue;
                    }
                    let seg_dir = Point(seg.0 / seg_len, seg.1 / seg_len);
                    if prev_back.dot(seg_dir) < 0.75 || init_back.dot(seg_dir) < 0.707 {
                        break;
                    }
                    safe_pt = sample_pt;
                    moved += seg_len;
                    prev_back = seg_dir;
                }
                if moved > 1e-3 {
                    let chord_vec = tip.delta(safe_pt);
                    let chord_norm = chord_vec.norm();
                    if chord_norm > 1e-6 && chord_norm.is_finite() {
                        direction = Point(chord_vec.0 / chord_norm, chord_vec.1 / chord_norm);
                    }
                }
            }
        }
        Some(MarkerPose::new(tip.view(), direction.view(), metrics))
    }
}

#[test]
fn gl5_cannot_skip_the_first_reversal() {
    let curve = ScreenCubic([0., -40., 920., 2880.].map(|x| ViewPoint::new(x, 0.)));
    assert!((curve.length() - 2882.4).abs() < 1e-3);
    let measured = curve.measure().unwrap();
    let interval = crate::resolve_edge_stroke_interval(
        measured.length(),
        1.2,
        0.,
        1.,
        1.,
        crate::EdgeMarkerKind::Bar,
        crate::EdgeMarkerKind::None,
    )
    .unwrap();
    let pose = measured.marker_pose(&interval, true).unwrap();
    assert_eq!(pose.tip, ViewPoint::new(-1.2, 0.));
    assert_eq!(pose.direction, ViewPoint::new(-1., 0.));
}

#[test]
fn marker_pose_matches_polyline_chord_on_s_curve_and_preserves_closed_cubic_collapse() {
    use crate::{EdgeMarkerKind, sample_polyline_marker_pose_with_tangent};

    // Curved S-curve where the 14 px chord diverges visibly from the bare endpoint tangent.
    let curve = ScreenCubic([
        ViewPoint::new(0.0, 0.0),
        ViewPoint::new(0.0, 48.0),
        ViewPoint::new(60.0, -48.0),
        ViewPoint::new(60.0, 0.0),
    ]);
    let measured = curve.measure().unwrap();
    let interval = crate::resolve_edge_stroke_interval(
        measured.length(),
        0.0,
        0.0,
        2.0,
        1.0,
        EdgeMarkerKind::ArrowClosed,
        EdgeMarkerKind::ArrowClosed,
    )
    .unwrap();
    assert!(interval.target_metrics.chord_length_px > 5.0);

    // Build a dense polyline approximation of the same cubic to compare against polyline pose.
    let pts: Vec<ViewPoint> = (0..=256)
        .map(|i| {
            let d = measured.length() * (i as f64 / 256.0);
            let t = measured.parameter(d);
            let p = curve.precise().point(t);
            ViewPoint::new(p.0 as f32, p.1 as f32)
        })
        .collect();
    let segments: Vec<(ViewPoint, ViewPoint, f64)> = pts
        .windows(2)
        .map(|w| (w[0], w[1], f64::from(w[0].distance_to(w[1]))))
        .collect();
    for source in [true, false] {
        let cubic_pose = measured.marker_pose(&interval, source).unwrap();
        let distance = if source {
            interval.source_tip_px
        } else {
            interval.target_tip_px
        };
        let metrics = if source {
            interval.source_metrics
        } else {
            interval.target_metrics
        };
        let poly_pose = sample_polyline_marker_pose_with_tangent(
            &segments,
            interval.source_tip_px,
            interval.target_tip_px,
            distance,
            source,
            metrics,
            None,
        )
        .unwrap();
        let dot = cubic_pose.direction.x * poly_pose.direction.x
            + cubic_pose.direction.y * poly_pose.direction.y;
        assert!(
            dot > 0.999,
            "source={source} cubic={:?} vs poly={:?} dot={dot}",
            cubic_pose.direction,
            poly_pose.direction
        );
        // Bare analytic tangent at t=0 is (0, -1) / at t=1 is (0, 1); chord has strong x component.
        assert!(
            cubic_pose.direction.x.abs() > 0.1,
            "expected chord tilt rather than bare vertical endpoint tangent: {:?}",
            cubic_pose.direction
        );
    }

    // Closed cubic shorter than marker chord falls back to analytic endpoint directions.
    let origin = ViewPoint::new(20.0, 30.0);
    let x = ViewPoint::new(23.0, 30.0);
    let y = ViewPoint::new(20.0, 33.0);
    for (pts, src_dir, dst_dir) in [
        ([origin, x, y, origin], (-1.0, 0.0), (0.0, -1.0)),
        ([origin, origin, y, origin], (0.0, -1.0), (0.0, -1.0)),
        ([origin, x, origin, origin], (-1.0, 0.0), (-1.0, 0.0)),
    ] {
        let c = ScreenCubic(pts).measure().unwrap();
        let iv = crate::resolve_edge_stroke_interval(
            c.length(),
            0.0,
            0.0,
            2.0,
            1.0,
            EdgeMarkerKind::ArrowClosed,
            EdgeMarkerKind::ArrowClosed,
        )
        .unwrap();
        let sp = c.marker_pose(&iv, true).unwrap();
        let dp = c.marker_pose(&iv, false).unwrap();
        assert!(
            (sp.direction.x - src_dir.0).abs() < 1e-3 && (sp.direction.y - src_dir.1).abs() < 1e-3
        );
        assert!(
            (dp.direction.x - dst_dir.0).abs() < 1e-3 && (dp.direction.y - dst_dir.1).abs() < 1e-3
        );
    }
}

#[test]
fn step_one_sharp_turn_guard_prevents_near_tip_reversal_marker_inversion() {
    for scale in [1.0_f32, 0.1_f32] {
        let curve = ScreenCubic([0., -4., 92., 288.].map(|x| ViewPoint::new(x * scale, 0.)));
        let measured = curve.measure().unwrap();
        let interval = crate::resolve_edge_stroke_interval(
            measured.length(),
            0.0,
            0.0,
            1.5,
            1.0,
            crate::EdgeMarkerKind::ArrowClosed,
            crate::EdgeMarkerKind::None,
        )
        .unwrap();
        let pose = measured.marker_pose(&interval, true).unwrap();
        // Curve departs left (x'(0) = -12), so the outward source marker direction is (+1, 0).
        // Without the step == 1 guard, the near-tip reversal inverts the marker 180° to (-1, 0).
        assert!(
            pose.direction.x > 0.99 && pose.direction.y.abs() < 1e-3,
            "scale={scale} near-tip reversal inverted source marker: {:?}",
            pose.direction
        );
    }
}

#[test]
fn unit_tangent_at_midpoint_cusp_steps_into_the_active_shaft_side() {
    // Symmetric cusp at t = 0.5 (x'(0.5) = 0, y'(0.5) = 0): incoming shaft (t < 0.5) rises (+y),
    // outgoing shaft (t > 0.5) descends (-y).
    let curve = ScreenCubic([
        ViewPoint::new(0.0, 0.0),
        ViewPoint::new(10.0, 10.0),
        ViewPoint::new(0.0, 10.0),
        ViewPoint::new(10.0, 0.0),
    ]);
    let measured = curve.measure().unwrap();
    let mid = measured.length() * 0.5;
    let from_start = measured.unit_tangent_at_distance(mid, true).unwrap();
    let from_end = measured.unit_tangent_at_distance(mid, false).unwrap();
    assert!(
        from_start.y < -0.99 && from_start.x.abs() < 1e-2,
        "from_start cusp should step into t > 0.5 (-y), got {from_start:?}"
    );
    assert!(
        from_end.y > 0.99 && from_end.x.abs() < 1e-2,
        "from_end cusp should step into t < 0.5 (+y), got {from_end:?}"
    );
}
