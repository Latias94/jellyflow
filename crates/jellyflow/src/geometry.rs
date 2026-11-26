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
    pub fn distance_to(self, other: Self) -> f32 {
        (other.x - self.x).hypot(other.y - self.y)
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
        let min_x = a.x.min(b.x);
        let min_y = a.y.min(b.y);
        let max_x = a.x.max(b.x);
        let max_y = a.y.max(b.y);
        let rect = Self {
            origin: CanvasPoint::new(min_x, min_y),
            size: CanvasSize::new(max_x - min_x, max_y - min_y),
        };
        rect.is_finite().then_some(rect)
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
        self.checked_max().is_some()
    }

    #[must_use]
    pub fn is_positive_finite(self) -> bool {
        self.size.is_positive_finite() && self.checked_max().is_some()
    }

    #[must_use]
    pub fn center(self) -> Option<CanvasPoint> {
        let max = self.checked_max()?;
        let center = CanvasPoint::new(
            (f64::from(self.origin.x) + f64::from(max.x)) as f32 * 0.5,
            (f64::from(self.origin.y) + f64::from(max.y)) as f32 * 0.5,
        );
        center.is_finite().then_some(center)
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
        let rect = Self {
            origin: CanvasPoint::new(min_x, min_y),
            size: CanvasSize::new(max_x - min_x, max_y - min_y),
        };
        rect.is_finite().then_some(rect)
    }

    #[must_use]
    pub fn translated(self, delta: CanvasPoint) -> Option<Self> {
        let rect = Self {
            origin: self.origin.offset(delta),
            size: self.size,
        };
        rect.is_finite().then_some(rect)
    }
}

/// A point in framework view-space logical pixels.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct ViewPoint {
    pub x: f32,
    pub y: f32,
}

impl ViewPoint {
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
}

/// A size in framework view-space logical pixels.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct ViewSize {
    pub width: f32,
    pub height: f32,
}

impl ViewSize {
    #[must_use]
    pub const fn new(width: f32, height: f32) -> Self {
        Self { width, height }
    }

    #[must_use]
    pub fn is_positive_finite(self) -> bool {
        self.width.is_finite() && self.height.is_finite() && self.width > 0.0 && self.height > 0.0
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
    pub const fn new(origin: ViewPoint, size: ViewSize) -> Self {
        Self { origin, size }
    }

    #[must_use]
    pub fn is_positive_finite(self) -> bool {
        self.origin.is_finite() && self.size.is_positive_finite()
    }

    #[must_use]
    pub fn to_canvas_rect(self, transform: ViewportTransform) -> Option<CanvasRect> {
        if !self.is_positive_finite() || !transform.is_valid() {
            return None;
        }
        let rect = CanvasRect {
            origin: self.origin.to_canvas_point(transform)?,
            size: CanvasSize {
                width: self.size.width / transform.zoom,
                height: self.size.height / transform.zoom,
            },
        };
        rect.is_positive_finite().then_some(rect)
    }
}

/// Returns the midpoint of one side of a valid view-space rectangle.
#[must_use]
pub fn side_anchor(bounds: ViewRect, outward: HandlePosition) -> Option<ViewPoint> {
    if !bounds.is_positive_finite() {
        return None;
    }
    let point = match outward {
        HandlePosition::Top => {
            ViewPoint::new(bounds.origin.x + bounds.size.width * 0.5, bounds.origin.y)
        }
        HandlePosition::Right => ViewPoint::new(
            bounds.origin.x + bounds.size.width,
            bounds.origin.y + bounds.size.height * 0.5,
        ),
        HandlePosition::Bottom => ViewPoint::new(
            bounds.origin.x + bounds.size.width * 0.5,
            bounds.origin.y + bounds.size.height,
        ),
        HandlePosition::Left => {
            ViewPoint::new(bounds.origin.x, bounds.origin.y + bounds.size.height * 0.5)
        }
    };
    point.is_finite().then_some(point)
}

fn representable_f32(value: f64) -> Option<f32> {
    (value.is_finite() && value >= f64::from(f32::MIN) && value <= f64::from(f32::MAX))
        .then_some(value as f32)
}
