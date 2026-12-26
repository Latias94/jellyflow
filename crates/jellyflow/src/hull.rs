//! Convex container outlines in canvas coordinates.
use crate::{CanvasPoint, CanvasRect, PathCommand};

#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct HullOptions {
    pub padding: f32,
    pub corner_radius: f32,
}

impl HullOptions {
    #[must_use]
    pub const fn new(padding: f32, corner_radius: f32) -> Self {
        Self {
            padding,
            corner_radius,
        }
    }

    /// Limit rounding to the clearance around the original member rectangles.
    #[must_use]
    pub fn clamped(self) -> Option<Self> {
        if !self.padding.is_finite()
            || !self.corner_radius.is_finite()
            || self.padding < 0.0
            || self.corner_radius < 0.0
        {
            return None;
        }
        Some(Self::new(
            self.padding,
            self.corner_radius.min(self.padding),
        ))
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Point(f64, f64);

impl Point {
    fn canvas(self) -> Option<CanvasPoint> {
        let p = CanvasPoint::new(self.0 as f32, self.1 as f32);
        p.is_finite().then_some(p)
    }

    fn minus(self, other: Self) -> Self {
        Self(self.0 - other.0, self.1 - other.1)
    }
    fn offset(self, v: Self, d: f64) -> Self {
        Self(self.0 + v.0 * d, self.1 + v.1 * d)
    }
    fn dot(self, v: Self) -> f64 {
        self.0 * v.0 + self.1 * v.1
    }
    fn cross(self, v: Self) -> f64 {
        self.0 * v.1 - self.1 * v.0
    }
    fn unit(self) -> (Self, f64) {
        let len = self.0.hypot(self.1);
        (Self(self.0 / len, self.1 / len), len)
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Corner {
    vertex: Point,
    incoming: Point,
    outgoing: Point,
    center: Point,
    radius: f64,
}

/// A closed cubic contour with its unrounded convex vertices and circular fillets.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct RoundedHull {
    vertices: Vec<CanvasPoint>,
    path: Vec<PathCommand>,
    bounds: CanvasRect,
    corners: Vec<Corner>,
}

impl RoundedHull {
    #[must_use]
    pub fn vertices(&self) -> &[CanvasPoint] {
        &self.vertices
    }
    #[must_use]
    pub fn path(&self) -> &[PathCommand] {
        &self.path
    }
    #[must_use]
    pub const fn bounds(&self) -> CanvasRect {
        self.bounds
    }

    /// Test convex half-planes first, then the circular sector at each trimmed corner.
    /// As with any cubic approximation of a circular arc, the painted radius may
    /// differ by up to 0.028% on a quarter turn.
    #[must_use]
    pub fn contains_point(&self, point: CanvasPoint) -> bool {
        if !self.bounds.contains_point(point) {
            return false;
        }
        let p = Point(f64::from(point.x), f64::from(point.y));
        self.corners.iter().all(|c| {
            if c.outgoing.cross(p.minus(c.vertex)) < 0.0 {
                return false;
            }
            let radial = p.minus(c.center);
            c.radius == 0.0
                || radial.dot(c.incoming) <= 0.0
                || radial.dot(c.outgoing) >= 0.0
                || radial.dot(radial) <= c.radius * c.radius
        })
    }

    /// The clockwise end of the top horizontal edge, on the rounded contour.
    #[must_use]
    pub fn top_right_anchor(&self) -> CanvasPoint {
        self.top_anchor(true)
    }
    /// Leftmost end of the top horizontal edge on the rounded contour.
    pub fn top_left_anchor(&self) -> CanvasPoint {
        self.top_anchor(false)
    }
    fn top_anchor(&self, right: bool) -> CanvasPoint {
        self.path
            .iter()
            .map(|command| match *command {
                PathCommand::MoveTo(p)
                | PathCommand::LineTo(p)
                | PathCommand::CubicTo { to: p, .. } => p,
            })
            .min_by(|a, b| {
                a.y.total_cmp(&b.y).then_with(|| {
                    if right {
                        b.x.total_cmp(&a.x)
                    } else {
                        a.x.total_cmp(&b.x)
                    }
                })
            })
            .unwrap()
    }
}

/// Monotone-chain workspace, including the reusable result contour.
#[derive(Debug, Default, Clone)]
pub struct HullScratch {
    points: Vec<Point>,
    polygon: Vec<Point>,
    // Failed attempts retain the contour buffers without publishing partial geometry.
    working: Option<RoundedHull>,
    pub(crate) hull: Option<RoundedHull>,
}

fn chain(points: impl Iterator<Item = Point>, chain: &mut Vec<Point>) {
    let base = chain.len();
    for p in points {
        while chain.len() >= base + 2 {
            let a = chain[chain.len() - 2];
            let b = chain[chain.len() - 1];
            if b.minus(a).cross(p.minus(a)) > 0.0 {
                break;
            }
            chain.pop();
        }
        chain.push(p);
    }
    chain.pop();
}

/// Andrew monotone chain over padded member corners, followed by tangent fillets.
#[must_use]
pub fn compute_rounded_hull(
    rects: &[CanvasRect],
    padding: f32,
    corner_radius: f32,
) -> Option<RoundedHull> {
    let mut scratch = HullScratch::default();
    compute_rounded_hull_with_scratch(rects, padding, corner_radius, &mut scratch)?;
    scratch.hull
}

/// Borrow the completed hull until the next scratch use.
pub fn compute_rounded_hull_with_scratch<'a>(
    rects: &[CanvasRect],
    padding: f32,
    corner_radius: f32,
    scratch: &'a mut HullScratch,
) -> Option<&'a RoundedHull> {
    let HullScratch {
        points,
        polygon,
        working,
        hull,
    } = scratch;
    if hull.is_some() {
        *working = hull.take();
    }
    let options = HullOptions::new(padding, corner_radius).clamped()?;
    let pad = f64::from(padding);
    points.clear();
    for &rect in rects {
        if !rect.is_positive_finite() {
            return None;
        }
        for x in [f64::from(rect.left()) - pad, f64::from(rect.right()) + pad] {
            for y in [f64::from(rect.top()) - pad, f64::from(rect.bottom()) + pad] {
                let p = Point(x, y);
                p.canvas()?;
                points.push(p);
            }
        }
    }
    points.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    points.dedup();
    polygon.clear();
    chain(points.iter().copied(), polygon);
    chain(points.iter().rev().copied(), polygon);
    let n = polygon.len();
    if n < 3 {
        return None;
    }
    let result = working.get_or_insert_with(|| RoundedHull {
        vertices: Vec::new(),
        path: Vec::new(),
        bounds: CanvasRect::default(),
        corners: Vec::new(),
    });
    let RoundedHull {
        vertices,
        path,
        corners,
        ..
    } = result;
    vertices.clear();
    for &point in polygon.iter() {
        vertices.push(point.canvas()?);
    }
    let mut bounds = CanvasRect::from_points(vertices[0], vertices[0])?;
    for &point in vertices.iter() {
        bounds = bounds.union(CanvasRect::from_points(point, point)?)?;
    }
    if !bounds.is_positive_finite() {
        return None;
    }
    corners.clear();
    path.clear();
    for (i, &vertex) in polygon.iter().enumerate() {
        let (incoming, prev) = vertex.minus(polygon[(i + n - 1) % n]).unit();
        let (outgoing, next) = polygon[(i + 1) % n].minus(vertex).unit();
        let angle = incoming.cross(outgoing).atan2(incoming.dot(outgoing));
        let slope = (angle / 2.0).tan();
        let trim = (f64::from(options.corner_radius) * slope).min(0.45 * prev.min(next));
        let radius = if trim > 0.0 { trim / slope } else { 0.0 };
        let start = vertex.offset(incoming, -trim);
        let end = vertex.offset(outgoing, trim);
        let center = start.offset(Point(-incoming.1, incoming.0), radius);
        corners.push(Corner {
            vertex,
            incoming,
            outgoing,
            center,
            radius,
        });
        path.push(if i == 0 {
            PathCommand::MoveTo(start.canvas()?)
        } else {
            PathCommand::LineTo(start.canvas()?)
        });
        if radius > 0.0 {
            let handle = (4.0 / 3.0) * (angle / 4.0).tan() * radius;
            path.push(PathCommand::CubicTo {
                control1: start.offset(incoming, handle).canvas()?,
                control2: end.offset(outgoing, -handle).canvas()?,
                to: end.canvas()?,
            });
        }
    }
    if let PathCommand::MoveTo(start) = path[0] {
        path.push(PathCommand::LineTo(start));
    }
    result.bounds = bounds;
    *hull = working.take();
    hull.as_ref()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CanvasSize;

    #[test]
    fn overflowing_bounds_never_publish_a_partial_hull() {
        let mut scratch = HullScratch::default();
        let rect =
            |x, width| CanvasRect::new(CanvasPoint::new(x, 0.), CanvasSize::new(width, 100.));
        let valid = [rect(0., 100.)];
        let wide = [rect(-3e38, 1e38), rect(2e38, 1e38)];
        assert!(wide.iter().all(|r| r.is_positive_finite()));
        assert!(compute_rounded_hull_with_scratch(&valid, 0., 0., &mut scratch).is_some());
        assert!(compute_rounded_hull_with_scratch(&wide, 0., 0., &mut scratch).is_none());
        assert!(scratch.hull.is_none());
        assert!(compute_rounded_hull_with_scratch(&valid, 0., 0., &mut scratch).is_some());
    }
}
