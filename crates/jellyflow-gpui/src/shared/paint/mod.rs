//! Vector painting primitives for background grids, Phase B edges, semantic overlays, and
//! interactive minimaps.

use crate::CanvasTheme;
use crate::backend::{Bounds, Hsla, Pixels, Point, point, px, size};
use jellyflow::{
    CanvasPoint, EdgeInkInput, EdgeInkPalette, ResolvedEdgeInk, ViewPoint, ViewRect,
    ViewportTransform, resolve_edge_ink,
};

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

pub(super) fn edge_ink_palette(theme: &CanvasTheme) -> EdgeInkPalette<Hsla> {
    EdgeInkPalette::new(theme.background, theme.edge_flow)
        .with_structural(theme.edge_structural)
        .with_flow(theme.edge_flow)
        .with_reference(theme.edge_reference)
        .with_proxied(theme.edge_proxied)
        .with_selected(theme.edge_selected)
        .with_hover(theme.edge_hover)
        .with_cut(theme.cut_edge)
        .with_splice(theme.drop_splice)
        .with_attach(theme.drop_attach)
        .with_valid(theme.connection_valid)
        .with_invalid(theme.connection_invalid)
}

pub(super) struct Wire(pub(super) ResolvedEdgeInk<Hsla>);

impl Wire {
    pub(super) fn resolve(
        input: EdgeInkInput<Hsla>,
        palette: &EdgeInkPalette<Hsla>,
    ) -> Option<Self> {
        resolve_edge_ink(
            input,
            palette,
            |mut c, a| {
                c.a = opacity(c.a) * opacity(a);
                c
            },
            |c| c.a > 0.0,
        )
        .map(Self)
    }
}

type ScreenPoint = Point<Pixels>;
#[cfg(test)]
type ScreenSegment = (ViewPoint, ViewPoint, f64);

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
