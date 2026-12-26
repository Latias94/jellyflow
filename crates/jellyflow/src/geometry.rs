use serde::{Deserialize, Serialize};

use crate::model::HandlePosition;
use crate::viewport::ViewportTransform;

/// A 2D point in canvas space.
#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CanvasPoint {
    pub x: f32,
    pub y: f32,
}

impl CanvasPoint {
    #[must_use]
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    #[must_use]
    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }

    #[must_use]
    pub fn offset(self, delta: Self) -> Self {
        Self {
            x: self.x + delta.x,
            y: self.y + delta.y,
        }
    }

    #[must_use]
    pub fn scale(self, factor: f32) -> Self {
        Self {
            x: self.x * factor,
            y: self.y * factor,
        }
    }

    #[must_use]
    pub fn lerp(self, other: Self, t: f32) -> Self {
        Self {
            x: self.x + (other.x - self.x) * t,
            y: self.y + (other.y - self.y) * t,
        }
    }

    #[must_use]
    pub fn length(self) -> f32 {
        self.x.hypot(self.y)
    }

    #[must_use]
    pub fn distance_to(self, other: Self) -> f32 {
        (other.x - self.x).hypot(other.y - self.y)
    }

    #[must_use]
    pub fn to_view_point(self, transform: ViewportTransform) -> Option<ViewPoint> {
        transform.screen_point_for_canvas(self)
    }
}

impl std::ops::Add for CanvasPoint {
    type Output = Self;

    fn add(self, rhs: Self) -> Self::Output {
        Self {
            x: self.x + rhs.x,
            y: self.y + rhs.y,
        }
    }
}

impl std::ops::Sub for CanvasPoint {
    type Output = Self;

    fn sub(self, rhs: Self) -> Self::Output {
        Self {
            x: self.x - rhs.x,
            y: self.y - rhs.y,
        }
    }
}

/// A 2D size in canvas space.
#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CanvasSize {
    pub width: f32,
    pub height: f32,
}

impl CanvasSize {
    #[must_use]
    pub const fn new(width: f32, height: f32) -> Self {
        Self { width, height }
    }

    #[must_use]
    pub fn is_finite(self) -> bool {
        self.width.is_finite() && self.height.is_finite()
    }

    #[must_use]
    pub fn is_positive_finite(self) -> bool {
        self.is_finite() && self.width > 0.0 && self.height > 0.0
    }

    #[must_use]
    pub fn to_view_size(self, zoom: f32) -> Option<ViewSize> {
        if !self.is_positive_finite() || !zoom.is_finite() || zoom <= 0.0 {
            return None;
        }
        let size = ViewSize::new(self.width * zoom, self.height * zoom);
        size.is_positive_finite().then_some(size)
    }
}

/// A rectangle in canvas space.
#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CanvasRect {
    pub origin: CanvasPoint,
    pub size: CanvasSize,
}

impl CanvasRect {
    #[must_use]
    pub const fn new(origin: CanvasPoint, size: CanvasSize) -> Self {
        Self { origin, size }
    }

    /// Creates a normalized positive rectangle spanning two arbitrary corner points.
    #[must_use]
    pub fn from_points(a: CanvasPoint, b: CanvasPoint) -> Option<Self> {
        if !a.is_finite() || !b.is_finite() {
            return None;
        }
        fn extent(min: f32, max: f32) -> f32 {
            let exact = f64::from(max) - f64::from(min);
            let width = exact as f32;
            if f64::from(width) < exact || min + width < max {
                width.next_up()
            } else {
                width
            }
        }
        let min_x = a.x.min(b.x);
        let min_y = a.y.min(b.y);
        let max_x = a.x.max(b.x);
        let max_y = a.y.max(b.y);
        let rect = Self {
            origin: CanvasPoint::new(min_x, min_y),
            size: CanvasSize::new(extent(min_x, max_x), extent(min_y, max_y)),
        };
        rect.is_finite().then_some(rect)
    }

    #[must_use]
    pub const fn left(self) -> f32 {
        self.origin.x
    }

    #[must_use]
    pub const fn top(self) -> f32 {
        self.origin.y
    }

    #[must_use]
    pub fn right(self) -> f32 {
        self.origin.x + self.size.width
    }

    #[must_use]
    pub fn bottom(self) -> f32 {
        self.origin.y + self.size.height
    }

    /// Returns the representable bottom-right endpoint of this rectangle.
    #[must_use]
    pub fn checked_max(self) -> Option<CanvasPoint> {
        if !self.origin.is_finite() || !self.size.is_finite() {
            return None;
        }
        Some(CanvasPoint {
            x: representable_f32(f64::from(self.origin.x) + f64::from(self.size.width))?,
            y: representable_f32(f64::from(self.origin.y) + f64::from(self.size.height))?,
        })
    }

    #[must_use]
    pub fn is_finite(self) -> bool {
        self.size.width >= 0.0 && self.size.height >= 0.0 && self.checked_max().is_some()
    }

    #[must_use]
    pub fn is_positive_finite(self) -> bool {
        self.size.is_positive_finite() && self.checked_max().is_some()
    }

    #[must_use]
    pub fn center(self) -> Option<CanvasPoint> {
        let max = self.checked_max()?;
        Some(CanvasPoint::new(
            representable_f32((f64::from(self.origin.x) + f64::from(max.x)) * 0.5)?,
            representable_f32((f64::from(self.origin.y) + f64::from(max.y)) * 0.5)?,
        ))
    }

    #[must_use]
    pub fn contains_point(self, point: CanvasPoint) -> bool {
        let Some(max) = self.checked_max() else {
            return false;
        };
        point.is_finite()
            && point.x >= self.origin.x
            && point.x <= max.x
            && point.y >= self.origin.y
            && point.y <= max.y
    }

    #[must_use]
    pub fn intersects(self, other: Self) -> bool {
        let (Some(a_max), Some(b_max)) = (self.checked_max(), other.checked_max()) else {
            return false;
        };
        self.origin.x <= b_max.x
            && a_max.x >= other.origin.x
            && self.origin.y <= b_max.y
            && a_max.y >= other.origin.y
    }

    /// Returns the shared area when it has positive extent on both axes.
    #[must_use]
    pub fn intersection(self, other: Self) -> Option<Self> {
        if !self.is_positive_finite() || !other.is_positive_finite() {
            return None;
        }
        let origin = CanvasPoint::new(self.left().max(other.left()), self.top().max(other.top()));
        let size = CanvasSize::new(
            self.right().min(other.right()) - origin.x,
            self.bottom().min(other.bottom()) - origin.y,
        );
        let rect = Self::new(origin, size);
        rect.is_positive_finite().then_some(rect)
    }

    /// Insets every edge by the same nonnegative distance.
    #[must_use]
    pub fn inset(self, padding: f32) -> Option<Self> {
        if !padding.is_finite() || padding < 0.0 || !self.is_positive_finite() {
            return None;
        }
        let rect = Self::new(
            self.origin + CanvasPoint::new(padding, padding),
            CanvasSize::new(
                self.size.width - 2.0 * padding,
                self.size.height - 2.0 * padding,
            ),
        );
        rect.is_positive_finite().then_some(rect)
    }

    #[must_use]
    pub fn clamp_point(self, point: CanvasPoint) -> Option<CanvasPoint> {
        if !self.is_finite() || !point.is_finite() {
            return None;
        }
        Some(CanvasPoint::new(
            point.x.clamp(self.left(), self.right()),
            point.y.clamp(self.top(), self.bottom()),
        ))
    }

    #[must_use]
    pub fn to_view_rect(self, transform: ViewportTransform) -> Option<ViewRect> {
        if !self.is_positive_finite() {
            return None;
        }
        let rect = ViewRect::new(
            self.origin.to_view_point(transform)?,
            self.size.to_view_size(transform.zoom)?,
        );
        rect.is_positive_finite().then_some(rect)
    }

    /// Returns `true` when `other` lies completely within this rectangle (inclusive of edges).
    #[must_use]
    pub fn contains_rect(self, other: Self) -> bool {
        let (Some(a_max), Some(b_max)) = (self.checked_max(), other.checked_max()) else {
            return false;
        };
        self.origin.x <= other.origin.x
            && self.origin.y <= other.origin.y
            && a_max.x >= b_max.x
            && a_max.y >= b_max.y
    }

    #[must_use]
    pub fn expand(self, padding: f32) -> Option<Self> {
        if !padding.is_finite() || padding < 0.0 || !self.is_finite() {
            return None;
        }
        let rect = Self {
            origin: CanvasPoint::new(self.origin.x - padding, self.origin.y - padding),
            size: CanvasSize::new(
                self.size.width + padding * 2.0,
                self.size.height + padding * 2.0,
            ),
        };
        rect.is_finite().then_some(rect)
    }

    #[must_use]
    pub fn union(self, other: Self) -> Option<Self> {
        let (Some(a_max), Some(b_max)) = (self.checked_max(), other.checked_max()) else {
            return None;
        };
        let min_x = self.origin.x.min(other.origin.x);
        let min_y = self.origin.y.min(other.origin.y);
        let max_x = a_max.x.max(b_max.x);
        let max_y = a_max.y.max(b_max.y);
        Self::from_points(
            CanvasPoint::new(min_x, min_y),
            CanvasPoint::new(max_x, max_y),
        )
    }

    #[must_use]
    pub fn translated(self, delta: CanvasPoint) -> Option<Self> {
        let rect = Self {
            origin: self.origin.offset(delta),
            size: self.size,
        };
        rect.is_finite().then_some(rect)
    }

    /// Computes a point along `side` of this rectangle at normalized ratio `ratio` in `[0.0, 1.0]`.
    #[must_use]
    pub fn side_anchor(self, side: HandlePosition, ratio: f32) -> Option<CanvasPoint> {
        if !self.is_positive_finite() {
            return None;
        }
        let r = if ratio.is_finite() {
            ratio.clamp(0.0, 1.0)
        } else {
            0.5
        };
        let pt = match side {
            HandlePosition::Top => {
                CanvasPoint::new(self.origin.x + self.size.width * r, self.origin.y)
            }
            HandlePosition::Right => CanvasPoint::new(
                self.origin.x + self.size.width,
                self.origin.y + self.size.height * r,
            ),
            HandlePosition::Bottom => CanvasPoint::new(
                self.origin.x + self.size.width * r,
                self.origin.y + self.size.height,
            ),
            HandlePosition::Left => {
                CanvasPoint::new(self.origin.x, self.origin.y + self.size.height * r)
            }
        };
        pt.is_finite().then_some(pt)
    }

    /// Intersects the ray from this rectangle's center toward `target` with its perimeter,
    /// returning the hit point and the exited side.
    #[must_use]
    pub fn ray_intersection(self, target: CanvasPoint) -> Option<(CanvasPoint, HandlePosition)> {
        let center = self.center()?;
        if !self.is_positive_finite() || !target.is_finite() {
            return None;
        }
        let dx = f64::from(target.x) - f64::from(center.x);
        let dy = f64::from(target.y) - f64::from(center.y);
        let hw = f64::from(self.size.width) * 0.5;
        let hh = f64::from(self.size.height) * 0.5;
        if dx.abs() <= f64::EPSILON && dy.abs() <= f64::EPSILON {
            let pt = self.side_anchor(HandlePosition::Right, 0.5)?;
            return Some((pt, HandlePosition::Right));
        }
        let tx = if dx.abs() > f64::EPSILON {
            hw / dx.abs()
        } else {
            f64::INFINITY
        };
        let ty = if dy.abs() > f64::EPSILON {
            hh / dy.abs()
        } else {
            f64::INFINITY
        };
        let (t, side) = if tx <= ty {
            (
                tx,
                if dx >= 0.0 {
                    HandlePosition::Right
                } else {
                    HandlePosition::Left
                },
            )
        } else {
            (
                ty,
                if dy >= 0.0 {
                    HandlePosition::Bottom
                } else {
                    HandlePosition::Top
                },
            )
        };
        let hit = CanvasPoint::new(
            representable_f32(f64::from(center.x) + dx * t)?,
            representable_f32(f64::from(center.y) + dy * t)?,
        );
        hit.is_finite().then_some((hit, side))
    }

    /// Picks the side facing `target`, weighted by aspect ratio so elongated cards prefer their
    /// natural approaching face.
    #[must_use]
    pub fn facing_side(self, target: CanvasPoint) -> Option<HandlePosition> {
        self.ray_intersection(target).map(|(_, side)| side)
    }
}

pub(crate) fn include_canvas_rect(bounds: &mut Option<CanvasRect>, rect: CanvasRect) {
    if rect.is_finite() {
        *bounds = Some(bounds.map_or(rect, |union| union.union(rect).unwrap_or(union)));
    }
}

/// A point in framework view-space logical pixels.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct ViewPoint {
    pub x: f32,
    pub y: f32,
}

impl ViewPoint {
    /// Convert physical coordinates, including positions outside the pane.
    pub fn from_physical(x: f32, y: f32, scale_factor: f32) -> Option<Self> {
        if !scale_factor.is_finite() || scale_factor <= 0. {
            return None;
        }
        let point = Self::new(x / scale_factor, y / scale_factor);
        point.is_finite().then_some(point)
    }

    #[must_use]
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    #[must_use]
    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }

    #[must_use]
    pub fn distance_to(self, other: Self) -> f32 {
        (other.x - self.x).hypot(other.y - self.y)
    }

    #[must_use]
    pub fn to_canvas_point(self, transform: ViewportTransform) -> Option<CanvasPoint> {
        transform.canvas_point_at_screen(self)
    }
}

/// A displacement in framework view-space logical pixels.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct ViewDelta {
    pub x: f32,
    pub y: f32,
}

impl ViewDelta {
    #[must_use]
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    #[must_use]
    pub fn between(start: ViewPoint, current: ViewPoint) -> Self {
        Self {
            x: current.x - start.x,
            y: current.y - start.y,
        }
    }

    #[must_use]
    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }

    #[must_use]
    pub fn is_zero(self) -> bool {
        self.x == 0.0 && self.y == 0.0
    }

    #[must_use]
    pub fn to_canvas_delta(self, zoom: f32) -> Option<CanvasPoint> {
        if !zoom.is_finite() || zoom <= 0.0 {
            return None;
        }
        let delta = CanvasPoint::new(self.x / zoom, self.y / zoom);
        delta.is_finite().then_some(delta)
    }
}

/// A size in framework view-space logical pixels.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct ViewSize {
    pub width: f32,
    pub height: f32,
}

impl ViewSize {
    pub const ZERO: Self = Self::new(0., 0.);
    pub fn from_physical(w: f32, h: f32, scale_factor: f32) -> Option<Self> {
        let point = ViewPoint::from_physical(w, h, scale_factor)?;
        let size = Self::new(point.x, point.y);
        size.is_positive_finite().then_some(size)
    }

    #[must_use]
    pub const fn new(width: f32, height: f32) -> Self {
        Self { width, height }
    }

    #[must_use]
    pub fn is_positive_finite(self) -> bool {
        self.width.is_finite() && self.height.is_finite() && self.width > 0.0 && self.height > 0.0
    }

    #[must_use]
    pub fn to_canvas_size(self, zoom: f32) -> Option<CanvasSize> {
        if !self.is_positive_finite() || !zoom.is_finite() || zoom <= 0.0 {
            return None;
        }
        let size = CanvasSize::new(self.width / zoom, self.height / zoom);
        size.is_positive_finite().then_some(size)
    }
}

/// Space reserved along each viewport edge, in logical pixels.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ViewInsets {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

impl ViewInsets {
    pub const ZERO: Self = Self::all(0.0);

    #[must_use]
    pub const fn new(top: f32, right: f32, bottom: f32, left: f32) -> Self {
        Self {
            top,
            right,
            bottom,
            left,
        }
    }

    #[must_use]
    pub const fn all(value: f32) -> Self {
        Self::symmetric(value, value)
    }

    #[must_use]
    pub const fn symmetric(horizontal: f32, vertical: f32) -> Self {
        Self::new(vertical, horizontal, vertical, horizontal)
    }

    #[must_use]
    pub fn is_finite(self) -> bool {
        self.top.is_finite()
            && self.right.is_finite()
            && self.bottom.is_finite()
            && self.left.is_finite()
    }

    fn clean(v: f32) -> f32 {
        if v.is_finite() { v.max(0.0) } else { 0.0 }
    }

    #[must_use]
    pub fn sanitized(self) -> Self {
        Self::new(
            Self::clean(self.top),
            Self::clean(self.right),
            Self::clean(self.bottom),
            Self::clean(self.left),
        )
    }

    #[must_use]
    pub fn horizontal(self) -> f32 {
        self.left + self.right
    }

    #[must_use]
    pub fn vertical(self) -> f32 {
        self.top + self.bottom
    }

    #[must_use]
    pub fn expanded(self, padding_px: f32) -> Self {
        let p = Self::clean(padding_px);
        let s = self.sanitized();
        Self::new(s.top + p, s.right + p, s.bottom + p, s.left + p)
    }

    /// Invalid sides reserve no space. An exhausted viewport has no safe area.
    #[must_use]
    pub fn inset_rect(self, viewport: ViewSize) -> Option<ViewRect> {
        let s = self.sanitized();
        let rect = ViewRect::new(
            ViewPoint::new(s.left, s.top),
            ViewSize::new(
                viewport.width - s.horizontal(),
                viewport.height - s.vertical(),
            ),
        );
        rect.is_positive_finite().then_some(rect)
    }
}

/// A rectangle in framework view-space logical pixels.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct ViewRect {
    pub origin: ViewPoint,
    pub size: ViewSize,
}

impl ViewRect {
    #[must_use]
    pub const fn left(self) -> f32 {
        self.origin.x
    }

    #[must_use]
    pub const fn top(self) -> f32 {
        self.origin.y
    }

    #[must_use]
    pub fn right(self) -> f32 {
        self.left() + self.size.width
    }

    #[must_use]
    pub fn bottom(self) -> f32 {
        self.top() + self.size.height
    }

    /// Returns the shared area when it has positive extent on both axes.
    #[must_use]
    pub fn intersect(self, other: Self) -> Option<Self> {
        if !self.is_positive_finite() || !other.is_positive_finite() {
            return None;
        }
        let origin = ViewPoint::new(self.left().max(other.left()), self.top().max(other.top()));
        let size = ViewSize::new(
            self.right().min(other.right()) - origin.x,
            self.bottom().min(other.bottom()) - origin.y,
        );
        let rect = Self::new(origin, size);
        rect.is_positive_finite().then_some(rect)
    }

    /// Insets every edge by the same nonnegative distance in logical pixels.
    #[must_use]
    pub fn shrink(self, padding: f32) -> Option<Self> {
        if !padding.is_finite() || padding < 0.0 || !self.is_positive_finite() {
            return None;
        }
        if padding == 0. {
            return Some(self);
        }
        let padding = f64::from(padding);
        let rect = inside_edges(
            round_up(f64::from(self.left()) + padding),
            round_up(f64::from(self.top()) + padding),
            round_down(f64::from(self.right()) - padding),
            round_down(f64::from(self.bottom()) - padding),
        );
        rect.is_positive_finite().then_some(rect)
    }

    /// Expand each axis around its center to at least the requested size. Ignore invalid
    /// minima and overflowing expansions per axis. Invalid input rectangles stay invalid.
    #[must_use]
    pub fn expand_to_min_size(self, min_size: ViewSize) -> Self {
        if !self.is_positive_finite() {
            return self;
        }
        let expand = |start: f32, size: f32, min: f32| {
            if min.is_finite() && min > size {
                let origin = start - (min - size) * 0.5;
                if (origin + min).is_finite() {
                    return (origin, min);
                }
            }
            (start, size)
        };
        let (x, width) = expand(self.origin.x, self.size.width, min_size.width);
        let (y, height) = expand(self.origin.y, self.size.height, min_size.height);
        Self::new(ViewPoint::new(x, y), ViewSize::new(width, height))
    }

    /// Clamp the child origin independently on each axis, preserving its size.
    /// An oversized child aligns to the near inset on the affected axis.
    #[must_use]
    pub fn clamp_child(self, desired: ViewRect, margin_px: f32) -> ViewRect {
        let margin = margin_px.max(0.0);
        let clamp = |pos: f32, start: f32, extent: f32, child: f32| {
            let near = f64::from(start) + f64::from(margin);
            let far = f64::from(start + extent) - f64::from(margin);
            let min = round_up(near);
            let max = round_down(far - f64::from(child));
            let clamped = pos.max(min).min(max.max(min));
            if child <= extent {
                // If both insets cannot fit, containment still takes precedence.
                let end = round_down(f64::from(start + extent) - f64::from(child));
                clamped.min(end).max(start)
            } else {
                clamped
            }
        };
        ViewRect::new(
            ViewPoint::new(
                clamp(
                    desired.origin.x,
                    self.origin.x,
                    self.size.width,
                    desired.size.width,
                ),
                clamp(
                    desired.origin.y,
                    self.origin.y,
                    self.size.height,
                    desired.size.height,
                ),
            ),
            desired.size,
        )
    }

    #[must_use]
    pub const fn new(origin: ViewPoint, size: ViewSize) -> Self {
        Self { origin, size }
    }

    #[must_use]
    pub fn is_positive_finite(self) -> bool {
        self.origin.is_finite()
            && self.size.is_positive_finite()
            && (self.origin.x + self.size.width).is_finite()
            && (self.origin.y + self.size.height).is_finite()
    }

    #[must_use]
    pub fn contains_point(self, point: ViewPoint) -> bool {
        self.is_positive_finite()
            && point.is_finite()
            && self.origin.x <= point.x
            && point.x <= self.origin.x + self.size.width
            && self.origin.y <= point.y
            && point.y <= self.origin.y + self.size.height
    }

    #[must_use]
    pub fn center(self) -> Option<ViewPoint> {
        self.is_positive_finite().then(|| {
            ViewPoint::new(
                self.origin.x + self.size.width * 0.5,
                self.origin.y + self.size.height * 0.5,
            )
        })
    }

    #[must_use]
    pub fn intersects(self, other: Self) -> bool {
        self.is_positive_finite()
            && other.is_positive_finite()
            && self.origin.x < other.origin.x + other.size.width
            && other.origin.x < self.origin.x + self.size.width
            && self.origin.y < other.origin.y + other.size.height
            && other.origin.y < self.origin.y + self.size.height
    }

    pub(crate) fn union(self, other: Self) -> Option<Self> {
        let x = self.origin.x.min(other.origin.x);
        let y = self.origin.y.min(other.origin.y);
        let right = (self.origin.x + self.size.width).max(other.origin.x + other.size.width);
        let bottom = (self.origin.y + self.size.height).max(other.origin.y + other.size.height);
        let rect = Self::new(ViewPoint::new(x, y), ViewSize::new(right - x, bottom - y));
        rect.is_positive_finite().then_some(rect)
    }

    #[must_use]
    pub fn to_canvas_rect(self, transform: ViewportTransform) -> Option<CanvasRect> {
        if !self.is_positive_finite() || !transform.is_valid() {
            return None;
        }
        let rect = CanvasRect {
            origin: self.origin.to_canvas_point(transform)?,
            size: self.size.to_canvas_size(transform.zoom)?,
        };
        rect.is_positive_finite().then_some(rect)
    }
}

/// Preferred side of a screen-space popover relative to its anchor.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PopoverPlacement {
    Top,
    Bottom,
    Left,
    Right,
    #[default]
    AutoAroundPoint,
}

/// Place a popover inside a safe rectangle, centered on the anchor across the chosen side.
/// An explicit side flips if it overflows and its opposite has more room.
/// Automatic placement tries bottom, top, right, and left, prioritizing fit.
///
/// The returned size is limited to the safe area, and both axes are clamped. Zero-size anchors
/// are allowed for pointer locations. Negative gaps and margins are treated as zero.
/// Invalid geometry or an exhausted inset returns an empty rectangle.
#[must_use]
pub fn place_popover_in_safe_area(
    anchor: ViewRect,
    size: ViewSize,
    safe: ViewRect,
    placement: PopoverPlacement,
    gap_px: f32,
    margin_px: f32,
) -> ViewRect {
    if !safe.is_positive_finite()
        || !size.is_positive_finite()
        || !anchor.origin.is_finite()
        || anchor.size.width < 0.0
        || anchor.size.height < 0.0
        || !anchor.right().is_finite()
        || !anchor.bottom().is_finite()
        || !gap_px.is_finite()
        || !margin_px.is_finite()
    {
        return ViewRect::default();
    }

    let Some(area) = safe.shrink(margin_px.max(0.0)) else {
        return ViewRect::default();
    };
    let size = ViewSize::new(
        size.width.min(area.size.width),
        size.height.min(area.size.height),
    );
    let (width, height) = (f64::from(size.width), f64::from(size.height));
    let (safe_width, safe_height) = (f64::from(area.size.width), f64::from(area.size.height));
    // Work relative to the safe area's origin to retain subpixel local extents.
    let x = f64::from(anchor.left()) - f64::from(area.left());
    let y = f64::from(anchor.top()) - f64::from(area.top());
    let anchor_width = f64::from(anchor.size.width);
    let anchor_height = f64::from(anchor.size.height);
    let gap = f64::from(gap_px.max(0.0));
    let centered_x = x + (anchor_width - width) * 0.5;
    let centered_y = y + (anchor_height - height) * 0.5;
    let above_end = y - gap;
    let below_start = y + anchor_height + gap;
    let left_end = x - gap;
    let right_start = x + anchor_width + gap;
    let fit = |available: f64, extent: f64| (available / extent).min(1.0);
    let above = (centered_x, above_end - height, fit(above_end, height));
    let below = (
        centered_x,
        below_start,
        fit(safe_height - below_start, height),
    );
    let left = (left_end - width, centered_y, fit(left_end, width));
    let right = (
        right_start,
        centered_y,
        fit(safe_width - right_start, width),
    );
    let candidates: &[_] = match placement {
        PopoverPlacement::Top => &[above, below],
        PopoverPlacement::Bottom => &[below, above],
        PopoverPlacement::Left => &[left, right],
        PopoverPlacement::Right => &[right, left],
        PopoverPlacement::AutoAroundPoint => &[below, above, right, left],
    };
    let mut best = candidates[0];
    for &candidate in &candidates[1..] {
        if candidate.2 > best.2 {
            best = candidate;
        }
    }

    let clamp = |desired: f64, origin: f32, travel: f64| {
        let min = f64::from(origin);
        let position = (min + desired.clamp(0.0, travel)) as f32;
        if f64::from(position) > min + travel {
            // Rounding up at the far edge would push the child outside.
            position.next_down()
        } else {
            position
        }
    };
    ViewRect::new(
        ViewPoint::new(
            clamp(best.0, area.left(), safe_width - width),
            clamp(best.1, area.top(), safe_height - height),
        ),
        size,
    )
}

fn representable_f32(value: f64) -> Option<f32> {
    (value.is_finite() && value >= f64::from(f32::MIN) && value <= f64::from(f32::MAX))
        .then_some(value as f32)
}

fn round_down(value: f64) -> f32 {
    let v = value as f32;
    if f64::from(v) > value {
        v.next_down()
    } else {
        v
    }
}
fn round_up(value: f64) -> f32 {
    let v = value as f32;
    if f64::from(v) < value { v.next_up() } else { v }
}

// Round both boundaries inward. Computing the extent in f32 can round the
// reconstructed far endpoint into the adjacent blocked interval.
fn inside_edges(x: f32, y: f32, right: f32, bottom: f32) -> ViewRect {
    let extent = |lo: f32, hi: f32| round_down(f64::from(hi) - f64::from(lo));
    ViewRect::new(
        ViewPoint::new(x, y),
        ViewSize::new(extent(x, right), extent(y, bottom)),
    )
}

/// Disjoint partition of the uncovered hit band.
fn disjoint_strips(area: ViewRect, panel: ViewRect) -> [ViewRect; 4] {
    let (l, t, r, b) = (area.left(), area.top(), area.right(), area.bottom());
    let x = panel.left().max(l);
    let end = panel.right().min(r);
    [
        inside_edges(l, t, x, b),
        inside_edges(end, t, r, b),
        inside_edges(x, t, end, panel.top().max(t)),
        inside_edges(x, panel.bottom().min(b), end, b),
    ]
}

/// Partition hit bands without introducing overlapping input targets.
pub fn subtract_disjoint_rects_into(
    area: ViewRect,
    blockers: &[ViewRect],
    scratch_next: &mut Vec<ViewRect>,
    out: &mut Vec<ViewRect>,
) {
    out.clear();
    if area.is_positive_finite() {
        out.push(area);
    }
    for &panel in blockers {
        scratch_next.clear();
        for &r in out.iter() {
            if panel.intersects(r) {
                scratch_next.extend(
                    disjoint_strips(r, panel)
                        .into_iter()
                        .filter(|r| r.is_positive_finite()),
                );
            } else {
                scratch_next.push(r);
            }
        }
        std::mem::swap(scratch_next, out);
    }
}

/// Scale logical pixels and constrain the result to a finite nonnegative range.
pub fn semantic_zoom_size(base_px: f32, zoom: f32, min_px: f32, max_px: f32) -> f32 {
    let min = if min_px.is_finite() {
        min_px.max(0.)
    } else {
        0.
    };
    let max = if max_px.is_finite() {
        max_px.max(min)
    } else {
        f32::MAX
    };
    if !base_px.is_finite() || !zoom.is_finite() || zoom <= 0. {
        return min;
    }
    (base_px * zoom).max(min).min(max)
}

// Clip before conversion so even a maximal finite margin cannot overflow.
#[derive(Clone, Copy)]
struct Panel {
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
}
impl Panel {
    fn clipped(area: ViewRect, p: ViewRect, margin: f32) -> Option<Self> {
        if !p.is_positive_finite() {
            return None;
        }
        let m = f64::from(margin);
        let near = |a: f32, b: f32| round_down(f64::from(a).max(f64::from(b) - m));
        let far = |a: f32, b: f32| round_up(f64::from(a).min(f64::from(b) + m));
        let panel = Self {
            left: near(area.left(), p.left()),
            top: near(area.top(), p.top()),
            right: far(area.right(), p.right()),
            bottom: far(area.bottom(), p.bottom()),
        };
        (panel.left < panel.right && panel.top < panel.bottom).then_some(panel)
    }
    fn intersects(self, r: ViewRect) -> bool {
        self.left < r.right()
            && r.left() < self.right
            && self.top < r.bottom()
            && r.top() < self.bottom
    }
}
fn panel_strips(area: ViewRect, p: Panel) -> [ViewRect; 4] {
    let (l, t, r, b) = (area.left(), area.top(), area.right(), area.bottom());
    [
        inside_edges(l, t, p.left, b),
        inside_edges(p.right, t, r, b),
        inside_edges(l, t, r, p.top),
        inside_edges(l, p.bottom, r, b),
    ]
}

pub(crate) fn contains_rect(outer: ViewRect, inner: ViewRect) -> bool {
    outer.contains_point(inner.origin)
        && outer.contains_point(ViewPoint::new(
            inner.origin.x + inner.size.width,
            inner.origin.y + inner.size.height,
        ))
}

/// Split around each panel, discarding duplicates and contained strips after every split.
/// Unlike input bands, these rectangles can overlap. Margin expands each panel.
/// Retain at most 128 large areas per step. Very fragmented layouts may lose
/// smaller options, but all retained rectangles clear every blocker.
pub fn maximal_free_rects_into(
    area: ViewRect,
    blockers: &[ViewRect],
    margin: f32,
    next: &mut Vec<ViewRect>,
    out: &mut Vec<ViewRect>,
) {
    out.clear();
    if !area.is_positive_finite() || !margin.is_finite() || margin < 0. {
        return;
    }
    out.push(area);
    const MAX_FREE_RECTS: usize = 128;
    for &b in blockers {
        let Some(panel) = Panel::clipped(area, b, margin) else {
            continue;
        };
        next.clear();
        for &r in out.iter() {
            if !panel.intersects(r) {
                next.push(r);
                continue;
            }
            next.extend(
                panel_strips(r, panel)
                    .into_iter()
                    .filter(|s| s.is_positive_finite()),
            );
        }
        // Larger rectangles precede anything they could dominate. The temporary
        // fanout is bounded by four strips per retained rectangle.
        let area_px = |r: &ViewRect| f64::from(r.size.width) * f64::from(r.size.height);
        next.sort_unstable_by(|a, b| area_px(b).total_cmp(&area_px(a)));
        out.clear();
        for &r in next.iter() {
            if !out.iter().any(|&other| contains_rect(other, r)) {
                out.push(r);
                if out.len() == MAX_FREE_RECTS {
                    break;
                }
            }
        }
        if out.is_empty() {
            break;
        }
    }
}

/// Maximize fit, then minimize displacement among the four strips around a panel.
/// Margin reserves extra clearance around the panel. Fall back to the preferred placement.
pub fn place_overlay_avoiding_panel(
    safe: ViewRect,
    size: ViewSize,
    panel: Option<ViewRect>,
    margin: f32,
    place: impl Fn(ViewRect) -> Option<ViewRect>,
) -> Option<ViewRect> {
    if !safe.is_positive_finite()
        || !size.is_positive_finite()
        || !margin.is_finite()
        || margin < 0.
    {
        return None;
    }
    best_free_placement(
        safe,
        size,
        panel.as_slice(),
        margin,
        &mut Vec::new(),
        &mut Vec::new(),
        place,
    )
}

pub(crate) fn best_free_placement(
    safe: ViewRect,
    size: ViewSize,
    blockers: &[ViewRect],
    margin: f32,
    next: &mut Vec<ViewRect>,
    areas: &mut Vec<ViewRect>,
    place: impl Fn(ViewRect) -> Option<ViewRect>,
) -> Option<ViewRect> {
    let preferred = place(safe).filter(|r| r.is_positive_finite())?;
    if contains_rect(safe, preferred)
        && !blockers
            .iter()
            .any(|&p| Panel::clipped(safe, p, margin).is_some_and(|b| b.intersects(preferred)))
    {
        return Some(preferred);
    }
    maximal_free_rects_into(safe, blockers, margin, next, areas);
    areas
        .iter()
        .filter_map(|&area| {
            place(area).filter(|r| r.is_positive_finite() && contains_rect(area, *r))
        })
        .max_by(|left, right| {
            let fit = |rect: &ViewRect| {
                (rect.size.width / size.width).min(rect.size.height / size.height)
            };
            fit(left).total_cmp(&fit(right)).then_with(|| {
                let distance = |rect: &ViewRect| rect.origin.distance_to(preferred.origin);
                distance(right).total_cmp(&distance(left))
            })
        })
        .or(Some(preferred))
}
