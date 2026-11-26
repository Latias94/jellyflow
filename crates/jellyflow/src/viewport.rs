use serde::{Deserialize, Serialize};

use crate::geometry::{CanvasPoint, CanvasRect, ViewDelta, ViewPoint, ViewSize};

/// Current viewport transform.
///
/// `pan` is stored in canvas space and `zoom` is a positive scale factor.
/// Screen projection follows `(canvas + pan) * zoom`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ViewportTransform {
    pub pan: CanvasPoint,
    pub zoom: f32,
}

impl Default for ViewportTransform {
    fn default() -> Self {
        Self {
            pan: CanvasPoint::default(),
            zoom: 1.0,
        }
    }
}

impl ViewportTransform {
    #[must_use]
    pub fn new(pan: CanvasPoint, zoom: f32) -> Option<Self> {
        let transform = Self { pan, zoom };
        transform.is_valid().then_some(transform)
    }

    #[must_use]
    pub fn is_valid(self) -> bool {
        self.pan.is_finite() && valid_zoom(self.zoom)
    }

    /// Projects a canvas point into logical screen pixels.
    #[must_use]
    pub fn screen_point_for_canvas(self, canvas: CanvasPoint) -> Option<ViewPoint> {
        if !self.is_valid() || !canvas.is_finite() {
            return None;
        }
        let screen = ViewPoint {
            x: (canvas.x + self.pan.x) * self.zoom,
            y: (canvas.y + self.pan.y) * self.zoom,
        };
        screen.is_finite().then_some(screen)
    }

    /// Converts a logical screen-pixel point into canvas space.
    #[must_use]
    pub fn canvas_point_at_screen(self, screen: ViewPoint) -> Option<CanvasPoint> {
        if !self.is_valid() || !screen.is_finite() {
            return None;
        }
        let canvas = CanvasPoint {
            x: screen.x / self.zoom - self.pan.x,
            y: screen.y / self.zoom - self.pan.y,
        };
        canvas.is_finite().then_some(canvas)
    }
}

/// Complete translate-extent constraint pairing a viewport size with canvas bounds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TranslateExtent {
    pub viewport_size: ViewSize,
    pub extent: CanvasRect,
}

/// Optional pan constraints for a viewport transform.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct ViewportConstraints {
    pub translate_extent: Option<TranslateExtent>,
}

impl ViewportConstraints {
    #[must_use]
    pub const fn unconstrained() -> Self {
        Self {
            translate_extent: None,
        }
    }

    #[must_use]
    pub const fn with_translate_extent(viewport_size: ViewSize, extent: CanvasRect) -> Self {
        Self {
            translate_extent: Some(TranslateExtent {
                viewport_size,
                extent,
            }),
        }
    }
}

/// Applies a screen-pixel pan delta to the current viewport.
#[must_use]
pub fn pan_viewport(
    current: ViewportTransform,
    screen_delta: ViewDelta,
    constraints: ViewportConstraints,
) -> Option<ViewportTransform> {
    if !current.is_valid() || !screen_delta.is_finite() {
        return None;
    }
    let next = ViewportTransform::new(
        CanvasPoint {
            x: current.pan.x + screen_delta.x / current.zoom,
            y: current.pan.y + screen_delta.y / current.zoom,
        },
        current.zoom,
    )?;
    constrain_viewport(next, constraints)
}

/// Applies an anchored zoom keeping `anchor_screen` pinned to the same canvas point.
#[must_use]
pub fn zoom_viewport(
    current: ViewportTransform,
    anchor_screen: ViewPoint,
    target_zoom: f32,
    min_zoom: f32,
    max_zoom: f32,
    constraints: ViewportConstraints,
) -> Option<ViewportTransform> {
    if !current.is_valid()
        || !anchor_screen.is_finite()
        || !valid_zoom(target_zoom)
        || !valid_zoom(min_zoom)
        || !valid_zoom(max_zoom)
    {
        return None;
    }
    let (lo, hi) = if min_zoom <= max_zoom {
        (min_zoom, max_zoom)
    } else {
        (max_zoom, min_zoom)
    };
    let clamped = target_zoom.clamp(lo, hi);
    let next = ViewportTransform::new(
        CanvasPoint {
            x: current.pan.x + anchor_screen.x / clamped - anchor_screen.x / current.zoom,
            y: current.pan.y + anchor_screen.y / clamped - anchor_screen.y / current.zoom,
        },
        clamped,
    )?;
    constrain_viewport(next, constraints)
}

/// Constrains a viewport transform against optional translate extent bounds.
#[must_use]
pub fn constrain_viewport(
    transform: ViewportTransform,
    constraints: ViewportConstraints,
) -> Option<ViewportTransform> {
    if !transform.is_valid() {
        return None;
    }
    let Some(TranslateExtent {
        viewport_size,
        extent,
    }) = constraints.translate_extent
    else {
        return Some(transform);
    };
    if !viewport_size.is_positive_finite() || !extent.is_positive_finite() {
        return None;
    }
    let visible_width = viewport_size.width / transform.zoom;
    let visible_height = viewport_size.height / transform.zoom;
    let max = extent.checked_max()?;
    ViewportTransform::new(
        CanvasPoint {
            x: constrain_axis(transform.pan.x, visible_width, extent.origin.x, max.x),
            y: constrain_axis(transform.pan.y, visible_height, extent.origin.y, max.y),
        },
        transform.zoom,
    )
}

/// Fits a canvas rectangle into a viewport with symmetric screen-pixel padding.
#[must_use]
pub fn fit_viewport(
    bounds: CanvasRect,
    viewport: ViewSize,
    padding_in_view: f32,
    min_zoom: f32,
    max_zoom: f32,
) -> Option<ViewportTransform> {
    if !bounds.is_positive_finite()
        || !viewport.is_positive_finite()
        || !padding_in_view.is_finite()
        || padding_in_view < 0.0
        || !valid_zoom(min_zoom)
        || !valid_zoom(max_zoom)
    {
        return None;
    }
    let available_width = viewport.width - padding_in_view * 2.0;
    let available_height = viewport.height - padding_in_view * 2.0;
    if available_width <= 0.0 || available_height <= 0.0 {
        return None;
    }
    let (lo, hi) = if min_zoom <= max_zoom {
        (min_zoom, max_zoom)
    } else {
        (max_zoom, min_zoom)
    };
    let zoom = (available_width / bounds.size.width)
        .min(available_height / bounds.size.height)
        .clamp(lo, hi);
    let center = bounds.center()?;
    ViewportTransform::new(
        CanvasPoint {
            x: viewport.width * 0.5 / zoom - center.x,
            y: viewport.height * 0.5 / zoom - center.y,
        },
        zoom,
    )
}

fn constrain_axis(pan: f32, visible: f32, extent_min: f32, extent_max: f32) -> f32 {
    let lower = visible - extent_max;
    let upper = -extent_min;
    if lower <= upper {
        pan.clamp(lower, upper)
    } else {
        (lower + upper) * 0.5
    }
}

const fn valid_zoom(zoom: f32) -> bool {
    zoom.is_finite() && zoom > 0.0
}
