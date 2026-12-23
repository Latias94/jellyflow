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
    fn mix(self, b: Self, t: f64) -> Self {
        Self((1. - t) * self.0 + t * b.0, (1. - t) * self.1 + t * b.1)
    }
}
#[derive(Clone, Copy)]
struct Curve([Point; 4]);
impl Curve {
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
    /// Outward tangent at the actual inset tip, including zero-chord bars.
    pub fn marker_pose(self, interval: &EdgeStrokeInterval, source: bool) -> Option<MarkerPose> {
        let (distance, metrics) = if source {
            (interval.source_tip_px, interval.source_metrics)
        } else {
            (interval.target_tip_px, interval.target_metrics)
        };
        if !metrics.is_visible() || !distance.is_finite() {
            return None;
        }
        let t = self.parameter(distance);
        let curve = self.curve.precise();
        let (prefix, _) = curve.split(t);
        let tip = prefix.0[3];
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
        if norm == 0. {
            return None;
        }
        Some(MarkerPose::new(
            tip.view(),
            Point(sign * v.0 / norm, sign * v.1 / norm).view(),
            metrics,
        ))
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
