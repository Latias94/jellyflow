use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

use crate::geometry::{CanvasPoint, CanvasRect, ViewDelta, ViewPoint, ViewSize};
use crate::ids::NodeId;

const VIEWPORT_HISTORY_CAPACITY: usize = 32;
const VIEWPORT_HISTORY_EPSILON: f32 = 1e-4;

/// Finite, positive zoom limits shared by interactive and programmatic camera operations.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ZoomRange {
    min: f32,
    max: f32,
}

impl ZoomRange {
    const DEFAULT: Self = Self { min: 0.1, max: 4.0 };

    /// Sorts valid endpoints. Any non-finite or non-positive endpoint uses the default range.
    #[must_use]
    pub const fn new(min: f32, max: f32) -> Self {
        if !valid_zoom(min) || !valid_zoom(max) {
            return Self::DEFAULT;
        }
        if min <= max {
            Self { min, max }
        } else {
            Self { min: max, max: min }
        }
    }

    #[must_use]
    pub const fn min(self) -> f32 {
        self.min
    }

    #[must_use]
    pub const fn max(self) -> f32 {
        self.max
    }

    /// Clamps to the range, using neutral zoom (`1.0`) for a NaN input.
    #[must_use]
    pub fn clamp(self, zoom: f32) -> f32 {
        let zoom = if zoom.is_nan() { 1.0 } else { zoom };
        zoom.clamp(self.min, self.max)
    }
}

impl Default for ZoomRange {
    fn default() -> Self {
        Self::DEFAULT
    }
}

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

    pub(crate) fn nearly_equals(self, other: Self) -> bool {
        let epsilon = VIEWPORT_HISTORY_EPSILON;
        (self.pan.x - other.pan.x).abs() <= epsilon
            && (self.pan.y - other.pan.y).abs() <= epsilon
            && (self.zoom - other.zoom).abs() <= epsilon * self.zoom.max(other.zoom)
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

/// Named viewport and view-local focus to restore together.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ViewportBookmark {
    pub name: String,
    pub viewport: ViewportTransform,
    pub focus_root: Option<NodeId>,
}

impl ViewportBookmark {
    #[must_use]
    pub fn new(name: impl Into<String>, viewport: ViewportTransform) -> Self {
        Self {
            name: name.into(),
            viewport,
            focus_root: None,
        }
    }

    #[must_use]
    pub const fn with_focus_root(mut self, focus_root: Option<NodeId>) -> Self {
        self.focus_root = focus_root;
        self
    }
}

/// Back and forward camera stops, bounded to 32 entries per direction.
#[derive(Debug, Default, Clone)]
pub struct ViewportHistory {
    back: VecDeque<ViewportTransform>,
    forward: VecDeque<ViewportTransform>,
}

impl ViewportHistory {
    /// Records a valid, distinct stop and clears any forward stops.
    pub fn push(&mut self, viewport: ViewportTransform) {
        if Self::push_distinct(&mut self.back, viewport) {
            self.forward.clear();
        }
    }

    pub fn go_back(&mut self, current: ViewportTransform) -> Option<ViewportTransform> {
        let target = Self::pop_distinct(&mut self.back, current)?;
        Self::push_distinct(&mut self.forward, current);
        Some(target)
    }

    pub fn go_forward(&mut self, current: ViewportTransform) -> Option<ViewportTransform> {
        let target = Self::pop_distinct(&mut self.forward, current)?;
        Self::push_distinct(&mut self.back, current);
        Some(target)
    }

    #[must_use]
    pub fn can_go_back(&self) -> bool {
        !self.back.is_empty()
    }

    #[must_use]
    pub fn can_go_forward(&self) -> bool {
        !self.forward.is_empty()
    }

    pub fn clear(&mut self) {
        self.back.clear();
        self.forward.clear();
    }

    fn push_distinct(stack: &mut VecDeque<ViewportTransform>, viewport: ViewportTransform) -> bool {
        if !viewport.is_valid()
            || stack
                .back()
                .is_some_and(|last| last.nearly_equals(viewport))
        {
            return false;
        }
        if stack.len() == VIEWPORT_HISTORY_CAPACITY {
            stack.pop_front();
        }
        stack.push_back(viewport);
        true
    }

    fn pop_distinct(
        stack: &mut VecDeque<ViewportTransform>,
        current: ViewportTransform,
    ) -> Option<ViewportTransform> {
        while let Some(target) = stack.pop_back() {
            if !target.nearly_equals(current) {
                return Some(target);
            }
        }
        None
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

/// Duration for an opt-in camera transition.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewportTransition {
    pub duration_secs: f32,
}

impl ViewportTransition {
    pub const INSTANT: Self = Self::millis(0);
    pub const FAST: Self = Self {
        duration_secs: 0.18,
    };
    pub const SMOOTH: Self = Self {
        duration_secs: 0.28,
    };

    #[must_use]
    pub const fn millis(ms: u32) -> Self {
        Self {
            duration_secs: ms as f32 * 0.001,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct ViewportMotion {
    from: ViewportTransform,
    target: ViewportTransform,
    elapsed_secs: f64,
    duration_secs: f64,
}

/// Synchronous camera animation driven by the host's frame clock. An idle animator has no work.
#[derive(Debug, Default, Clone)]
pub struct ViewportAnimator {
    motion: Option<ViewportMotion>,
}

impl ViewportAnimator {
    #[must_use]
    pub fn is_active(&self) -> bool {
        self.motion.is_some()
    }

    /// Returns the constrained destination of the current transition, if any.
    #[must_use]
    pub fn target(&self) -> Option<ViewportTransform> {
        self.motion.map(|motion| motion.target)
    }

    /// Returns the initial viewport, or the exact constrained target on an instant transition.
    pub fn start(
        &mut self,
        from: ViewportTransform,
        target: ViewportTransform,
        transition: ViewportTransition,
        constraints: ViewportConstraints,
    ) -> Option<ViewportTransform> {
        let target = constrain_viewport(target, constraints)?;
        self.motion = None;
        if let Some(from) = constrain_viewport(from, constraints)
            && from != target
            && transition.duration_secs.is_finite()
            && transition.duration_secs > 0.0
        {
            self.motion = Some(ViewportMotion {
                from,
                target,
                elapsed_secs: 0.0,
                duration_secs: f64::from(transition.duration_secs),
            });
            return Some(from);
        }
        Some(target)
    }

    /// Advances the motion using the current viewport dimensions and translate constraints.
    pub fn advance(
        &mut self,
        dt_secs: f32,
        viewport_size: ViewSize,
        constraints: ViewportConstraints,
    ) -> Option<ViewportTransform> {
        if !dt_secs.is_finite() || dt_secs <= 0.0 {
            return None;
        }
        let motion = self.motion.as_mut()?;
        motion.elapsed_secs += f64::from(dt_secs);
        let target = motion.target;
        if motion.elapsed_secs < motion.duration_secs && viewport_size.is_positive_finite() {
            let t = motion.elapsed_secs / motion.duration_secs;
            let eased = 1.0 - (1.0 - t).powi(3);
            let from_zoom = f64::from(motion.from.zoom);
            let to_zoom = f64::from(target.zoom);
            let zoom = from_zoom * (to_zoom / from_zoom).powf(eased);
            let pan = |extent: f32, from_pan: f32, to_pan: f32| {
                let half = f64::from(extent) * 0.5;
                let from_center = half / from_zoom - f64::from(from_pan);
                let to_center = half / to_zoom - f64::from(to_pan);
                let center = from_center + (to_center - from_center) * eased;
                (half / zoom - center) as f32
            };
            let candidate = ViewportTransform {
                pan: CanvasPoint::new(
                    pan(viewport_size.width, motion.from.pan.x, target.pan.x),
                    pan(viewport_size.height, motion.from.pan.y, target.pan.y),
                ),
                zoom: zoom as f32,
            };
            if let Some(next) = constrain_viewport(candidate, constraints) {
                return Some(next);
            }
        }
        self.motion = None;
        constrain_viewport(target, constraints)
    }

    pub fn cancel(&mut self) -> bool {
        self.motion.take().is_some()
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
    if !current.is_valid() || !anchor_screen.is_finite() || !valid_zoom(target_zoom) {
        return None;
    }
    let clamped = ZoomRange::new(min_zoom, max_zoom).clamp(target_zoom);
    if clamped == current.zoom {
        return constrain_viewport(current, constraints);
    }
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
    {
        return None;
    }
    let available_width = viewport.width - padding_in_view * 2.0;
    let available_height = viewport.height - padding_in_view * 2.0;
    if available_width <= 0.0 || available_height <= 0.0 {
        return None;
    }
    let zoom = ZoomRange::new(min_zoom, max_zoom)
        .clamp((available_width / bounds.size.width).min(available_height / bounds.size.height));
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
