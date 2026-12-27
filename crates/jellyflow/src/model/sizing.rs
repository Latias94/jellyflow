use serde::{Deserialize, Serialize};

use crate::geometry::{CanvasPoint, CanvasRect, CanvasSize};

/// Sizing mode along one axis (width or height) for a node.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum AxisSize {
    /// Content-measured dimension owned by the UI layout pass.
    #[default]
    Auto,
    /// Explicit authored dimension in canvas units.
    Fixed { value: f32 },
    /// Content-measured dimension clamped within optional `[min, max]` bounds.
    Range {
        #[serde(default)]
        min: Option<f32>,
        #[serde(default)]
        max: Option<f32>,
    },
}

impl AxisSize {
    #[must_use]
    pub const fn fixed(value: f32) -> Self {
        Self::Fixed { value }
    }

    #[must_use]
    pub const fn range(min: Option<f32>, max: Option<f32>) -> Self {
        Self::Range { min, max }
    }

    #[must_use]
    pub const fn fixed_value(self) -> Option<f32> {
        match self {
            Self::Fixed { value } => Some(value),
            Self::Auto | Self::Range { .. } => None,
        }
    }

    #[must_use]
    pub fn is_valid(self) -> bool {
        match self {
            Self::Auto => true,
            Self::Fixed { value } => value.is_finite() && value > 0.0,
            Self::Range { min, max } => {
                let min_ok = min.is_none_or(|v| v.is_finite() && v > 0.0);
                let max_ok = max.is_none_or(|v| v.is_finite() && v > 0.0);
                let order_ok = match (min, max) {
                    (Some(lo), Some(hi)) => lo <= hi,
                    _ => true,
                };
                min_ok && max_ok && order_ok
            }
        }
    }

    /// Resolves this axis given an optional measured extent and fallback default.
    #[must_use]
    pub fn resolve(self, measured: Option<f32>, fallback: f32) -> f32 {
        match self {
            Self::Fixed { value } => value,
            Self::Range { min, max } => {
                let mut value = measured
                    .filter(|v| v.is_finite() && *v > 0.0)
                    .unwrap_or(fallback);
                if let Some(lo) = min.filter(|v| v.is_finite() && *v > 0.0) {
                    value = value.max(lo);
                }
                if let Some(hi) = max.filter(|v| v.is_finite() && *v > 0.0) {
                    value = value.min(hi);
                }
                value
            }
            Self::Auto => measured
                .filter(|v| v.is_finite() && *v > 0.0)
                .unwrap_or(fallback),
        }
    }
}

/// Per-axis authored sizing constraints for a node.
///
/// Enables both fully auto-sized cards, fully fixed frames, and fixed-width / auto-height
/// rich-text excerpt cards (`NodeSizing::fixed_width(320.0)`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct NodeSizing {
    #[serde(default)]
    pub width: AxisSize,
    #[serde(default)]
    pub height: AxisSize,
    /// Estimate for axes awaiting a canonical measurement.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback: Option<CanvasSize>,
}

impl NodeSizing {
    pub(crate) fn fits_at(self, pos: CanvasPoint, origin: (f32, f32)) -> bool {
        let size = self.resolve(None, CanvasSize::new(1.0, 1.0));
        node_bounds(pos, origin, size).is_positive_finite()
    }

    #[must_use]
    pub const fn auto() -> Self {
        Self {
            width: AxisSize::Auto,
            height: AxisSize::Auto,
            fallback: None,
        }
    }

    #[must_use]
    pub const fn fixed(width: f32, height: f32) -> Self {
        Self {
            width: AxisSize::Fixed { value: width },
            height: AxisSize::Fixed { value: height },
            fallback: None,
        }
    }

    #[must_use]
    pub const fn fixed_size(size: CanvasSize) -> Self {
        Self::fixed(size.width, size.height)
    }

    /// Fixed width with content-driven auto height (ideal for note and excerpt cards).
    #[must_use]
    pub const fn fixed_width(width: f32) -> Self {
        Self {
            width: AxisSize::Fixed { value: width },
            height: AxisSize::Auto,
            fallback: None,
        }
    }

    #[must_use]
    pub const fn fixed_height(height: f32) -> Self {
        Self {
            width: AxisSize::Auto,
            height: AxisSize::Fixed { value: height },
            fallback: None,
        }
    }

    #[must_use]
    pub const fn explicit_width(self) -> Option<f32> {
        self.width.fixed_value()
    }

    #[must_use]
    pub const fn explicit_height(self) -> Option<f32> {
        self.height.fixed_value()
    }

    /// Returns `Some(size)` only when both axes are explicitly `Fixed`.
    #[must_use]
    pub const fn explicit_size(self) -> Option<CanvasSize> {
        match (self.width.fixed_value(), self.height.fixed_value()) {
            (Some(width), Some(height)) => Some(CanvasSize::new(width, height)),
            _ => None,
        }
    }

    #[must_use]
    pub const fn with_fallback(mut self, size: CanvasSize) -> Self {
        self.fallback = Some(size);
        self
    }

    #[must_use]
    pub fn is_valid(self) -> bool {
        self.width.is_valid()
            && self.height.is_valid()
            && self.fallback.is_none_or(|s| s.is_positive_finite())
    }

    #[must_use]
    pub fn resolve(self, measured: Option<CanvasSize>, default_fallback: CanvasSize) -> CanvasSize {
        self.resolve_axes(
            [measured.map(|s| s.width), measured.map(|s| s.height)],
            default_fallback,
        )
    }

    /// Resolve each axis independently, including after a fixed dimension is released.
    #[must_use]
    pub fn resolve_axes(
        self,
        measured: [Option<f32>; 2],
        default_fallback: CanvasSize,
    ) -> CanvasSize {
        let fb = self
            .fallback
            .filter(|s| s.is_positive_finite())
            .unwrap_or(default_fallback);
        CanvasSize::new(
            self.width.resolve(measured[0], fb.width),
            self.height.resolve(measured[1], fb.height),
        )
    }
}

/// Movement boundary constraint for a node on the canvas.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum NodeExtent {
    #[default]
    Unbounded,
    /// Clamps node movement inside its assigned `container` node rectangle.
    Container,
    /// Clamps node movement inside an explicit canvas-space rectangle.
    Rect(CanvasRect),
}

impl NodeExtent {
    #[must_use]
    pub fn is_valid(self) -> bool {
        match self {
            Self::Unbounded | Self::Container => true,
            Self::Rect(rect) => rect.is_positive_finite(),
        }
    }
}

/// Resolve a positive node rectangle with a normalized fractional origin.
#[must_use]
pub fn node_bounds_checked(
    pos: CanvasPoint,
    size: CanvasSize,
    origin: (f32, f32),
) -> Option<CanvasRect> {
    if !origin.0.is_finite() || !origin.1.is_finite() {
        return None;
    }
    let rect = node_bounds(pos, normalized_origin(origin), size);
    rect.is_positive_finite().then_some(rect)
}

pub(crate) fn node_bounds(pos: CanvasPoint, origin: (f32, f32), size: CanvasSize) -> CanvasRect {
    CanvasRect::new(
        CanvasPoint::new(
            (f64::from(pos.x) - f64::from(size.width) * f64::from(origin.0)) as f32,
            (f64::from(pos.y) - f64::from(size.height) * f64::from(origin.1)) as f32,
        ),
        size,
    )
}

#[must_use]
pub fn valid_origin(origin: (f32, f32)) -> bool {
    origin.0.is_finite()
        && origin.1.is_finite()
        && (0.0..=1.0).contains(&origin.0)
        && (0.0..=1.0).contains(&origin.1)
}

#[must_use]
pub fn normalized_origin(origin: (f32, f32)) -> (f32, f32) {
    (
        if origin.0.is_finite() {
            origin.0.clamp(0.0, 1.0)
        } else {
            0.0
        },
        if origin.1.is_finite() {
            origin.1.clamp(0.0, 1.0)
        } else {
            0.0
        },
    )
}
