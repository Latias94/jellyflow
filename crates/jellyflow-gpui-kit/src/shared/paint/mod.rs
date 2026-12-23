//! Vector painting primitives for background grids, Phase B edges, semantic overlays, and
//! interactive minimaps.

use crate::backend::{Bounds, Hsla, Pixels, Point, point, px, size};
use crate::{EdgeHalo, EdgeStyle};
use jellyflow::{CanvasPoint, EdgeMarkerKind, ViewPoint, ViewRect, ViewportTransform};

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(in crate::shared) use drop_preview::shape_badge_caption;
#[cfg(test)]
pub(super) use interaction::shell_rect;

/// Converts a canvas-space point into window-space pixels using `viewport` and `origin`.
#[inline]
pub(crate) fn canvas_to_window(
    origin: Point<Pixels>,
    viewport: ViewportTransform,
    pt: CanvasPoint,
) -> Option<Point<Pixels>> {
    let view = viewport.screen_point_for_canvas(pt)?;
    Some(view_to_window(origin, view))
}

/// Converts a view-local point (relative to the canvas element top-left) into window-space pixels.
#[inline]
pub(crate) fn view_to_window(origin: Point<Pixels>, pt: ViewPoint) -> Point<Pixels> {
    point(origin.x + px(pt.x), origin.y + px(pt.y))
}

pub(crate) fn window_to_view(origin: Point<Pixels>, pt: Point<Pixels>) -> ViewPoint {
    let offset = pt - origin;
    ViewPoint::new(offset.x.as_f32(), offset.y.as_f32())
}

pub(crate) fn view_rect_to_window(origin: Point<Pixels>, rect: ViewRect) -> Bounds<Pixels> {
    Bounds::new(
        view_to_window(origin, rect.origin),
        size(px(rect.size.width), px(rect.size.height)),
    )
}

pub(super) fn opacity(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        1.0
    }
}

struct Wire {
    style: EdgeStyle,
    bg_fill: Hsla,
    color: Hsla,
    target: Option<Hsla>,
    width: f32,
    end_width: Option<f32>,
    halo: Option<EdgeHalo>,
    dash: Option<(f32, f32)>,
    phase: f64,
    source_marker: EdgeMarkerKind,
    target_marker: EdgeMarkerKind,
    target_marker_backoff: f32,
    hide_markers: bool,
    simplified: bool,
}

type ScreenPoint = Point<Pixels>;
type ScreenSegment = (ViewPoint, ViewPoint, f64);

fn positive(value: Option<f32>) -> Option<f32> {
    value.filter(|v| v.is_finite() && *v > 0.0)
}

mod debug;
mod drop_preview;
mod edges;
mod grid;
mod interaction;
mod markers;
mod minimap;
mod stroke;
pub(super) use interaction::IndicatorBuffers;
pub(super) use stroke::StrokeBuffers;

pub(super) use debug::{DebugPaint, paint_debug};
pub(super) use drop_preview::measure_detach_pill;
pub(super) use edges::{EdgePaintContext, ResolvedEdgeStyles, paint_edges};
pub(super) use grid::paint_background_and_grid;
pub(super) use interaction::{
    OverlayPaintContext, paint_backdrop_dim, paint_exiting_nodes, paint_indicators, paint_overlays,
};
pub(super) use minimap::paint_minimap;
