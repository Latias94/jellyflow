pub(crate) mod debug;
mod drop_preview;
mod edges;
mod grid;
mod interaction;
mod markers;
mod minimap;
mod ribbon;

pub(crate) use drop_preview::paint as drop_preview;
pub(crate) use edges::{EdgeBatch, EdgePainter};
pub(crate) use grid::background;
pub(crate) use interaction::{exiting, indicators, interaction};
pub(crate) use minimap::minimap;

use egui::{
    Align2, Color32, FontId, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2, pos2, vec2,
};
use jellyflow::{
    CanvasPoint, CanvasView, DropIntent, EdgeFlattenOptions, EdgeInkInput, EdgeInkPalette,
    EdgeKind, EdgeMarkerKind, EdgePaintPlan, ForkWingAccumulator, FramePlan, GraphSource,
    GridOctave, HandlePosition, HitTarget, InteractionPresentation, MAX_STROKE_WIDTH_PX,
    MAX_VISIBLE_DASHES, MiniMapScene, NodeEmphasis, PathCommand, ResolvedEdgeInk, ViewPoint,
    ViewRect, ViewSize, ViewportTransform, clip_segment_to_rect_f64, compute_grid_octaves,
    flatten_edge_path, resolve_edge_ink, sanitize_dash_pattern_min, walk_visible_stroke_runs,
};

use rustc_hash::FxHashMap;

use crate::theme::finite_opacity;
use crate::{
    BackgroundPattern, BackgroundVignette, CanvasAppearance, CanvasTheme, EdgeStyleTarget,
    FlowCanvasCallbacks,
};

#[derive(Clone, Copy)]
pub(crate) struct Projection {
    pub rect: Rect,
    pub viewport: ViewportTransform,
}

impl Projection {
    pub fn screen(self, point: ViewPoint) -> Pos2 {
        self.rect.min + vec2(point.x, point.y)
    }

    pub fn local(self, point: Pos2) -> ViewPoint {
        let delta = point - self.rect.min;
        ViewPoint::new(delta.x, delta.y)
    }

    pub fn screen_rect(self, rect: ViewRect) -> Rect {
        Rect::from_min_size(
            self.screen(rect.origin),
            vec2(rect.size.width, rect.size.height),
        )
    }

    pub fn local_rect(self, rect: Rect) -> ViewRect {
        ViewRect::new(
            self.local(rect.min),
            ViewSize::new(rect.width(), rect.height()),
        )
    }

    /// Constrain minimum-size expansion to the visible part of the canvas.
    pub fn hit_region(self, visual: ViewRect, clip: Rect, minimum: Vec2) -> (ViewRect, ViewRect) {
        jellyflow::clip_hit_rect(
            visual,
            self.local_rect(self.rect.intersect(clip)),
            ViewSize::new(minimum.x, minimum.y),
        )
    }

    pub fn canvas(self, point: CanvasPoint) -> Option<Pos2> {
        let position = self.screen(self.viewport.screen_point_for_canvas(point)?);
        position.is_finite().then_some(position)
    }

    pub fn size(self) -> ViewSize {
        ViewSize::new(self.rect.width(), self.rect.height())
    }
}

fn stroke_width(width: Option<f32>) -> Option<f32> {
    width
        .filter(|w| w.is_finite() && *w > 0.0)
        .map(|w| w.min(MAX_STROKE_WIDTH_PX))
}

fn view_point(p: Pos2) -> ViewPoint {
    ViewPoint::new(p.x, p.y)
}

fn screen_clip(rect: Rect) -> ViewRect {
    // egui also accepts an unbounded clip. Core requires finite bounds.
    let rect = rect.intersect(Rect::from_center_size(Pos2::ZERO, Vec2::splat(f32::MAX)));
    ViewRect::new(
        view_point(rect.min),
        ViewSize::new(rect.width(), rect.height()),
    )
}

// Keep the subtraction in f64 when a projected segment exceeds 2^24 points.
fn stroke_segment(a: Pos2, b: Pos2) -> (ViewPoint, ViewPoint, f64) {
    let dx = f64::from(b.x) - f64::from(a.x);
    let dy = f64::from(b.y) - f64::from(a.y);
    (view_point(a), view_point(b), dx.hypot(dy))
}

pub(crate) fn path_commands(
    painter: &Painter,
    projection: Projection,
    commands: &[PathCommand],
    fill: Option<Color32>,
    stroke: Option<Stroke>,
    dash: Option<(f32, f32)>,
) {
    let stroke = stroke.and_then(|s| Some(Stroke::new(stroke_width(Some(s.width))?, s.color)));
    let dash = dash.and_then(|pattern| sanitize_dash_pattern_min(pattern, 0.1));
    let mut remaining = MAX_VISIBLE_DASHES;
    let mut paint = |points: &mut Vec<Pos2>| {
        if let Some(color) = fill
            && points.len() >= 3
        {
            let mut contour = points.clone();
            if contour.first() == contour.last() {
                contour.pop();
            }
            painter.add(Shape::convex_polygon(contour, color, Stroke::NONE));
        }
        if let Some(stroke) = stroke
            && points.len() >= 2
        {
            let segments: Vec<_> = points
                .windows(2)
                .map(|p| stroke_segment(p[0], p[1]))
                .collect();
            walk_visible_stroke_runs(
                &segments,
                0.0..f64::INFINITY,
                screen_clip(painter.clip_rect().expand(stroke.width)),
                &[],
                dash,
                0.,
                remaining,
                |run| {
                    if dash.is_some() {
                        remaining -= 1;
                    }
                    let point = |s: &jellyflow::StrokeSample| pos2(s.point.x, s.point.y);
                    if let [a, b] = run {
                        painter.line_segment([point(a), point(b)], stroke);
                    } else {
                        painter.add(Shape::line(run.iter().map(point).collect(), stroke));
                    }
                },
            );
        }
        points.clear();
    };
    let mut points = Vec::new();
    let Some(options) = EdgeFlattenOptions::new(0.2).for_zoom(projection.viewport.zoom) else {
        return;
    };
    let mut segments = Vec::new();
    for contour in commands.chunk_by(|_, next| !matches!(next, PathCommand::MoveTo(_))) {
        if jellyflow::flatten_commands_into(contour, options, &mut segments).is_err() {
            continue;
        }
        if let Some(first) = segments.first() {
            points.extend(projection.canvas(first.from));
        }
        points.extend(segments.iter().filter_map(|s| projection.canvas(s.to)));
        paint(&mut points);
    }
}

pub(super) fn edge_ink_palette(theme: CanvasTheme) -> EdgeInkPalette<Color32> {
    EdgeInkPalette::new(theme.background, theme.flow)
        .with_structural(theme.structural)
        .with_flow(theme.flow)
        .with_reference(theme.reference)
        .with_proxied(theme.proxied)
        .with_selected(theme.accent)
        .with_hover(theme.accent)
        .with_cut(theme.cut)
        .with_splice(theme.valid)
        .with_attach(theme.accent)
        .with_valid(theme.valid)
        .with_invalid(theme.invalid)
}

pub(super) fn resolve_color32_ink(
    input: EdgeInkInput<Color32>,
    palette: &EdgeInkPalette<Color32>,
) -> Option<ResolvedEdgeInk<Color32>> {
    resolve_edge_ink(input, palette, |c, a| c.gamma_multiply(a), |c| c.a() > 0)
}

fn blend(a: Color32, b: Color32, t: f32) -> Color32 {
    if a == b {
        return a;
    }
    let a = egui::Rgba::from(a);
    let b = egui::Rgba::from(b);
    (a * (1.0 - t) + b * t).into()
}

// These batches contain only untextured primitives. Keep egui's rounding,
// feathering and stroke placement without allocating a paint item per mark.
fn tessellator(painter: &Painter) -> egui::epaint::Tessellator {
    let mut tess = egui::epaint::Tessellator::new(
        painter.pixels_per_point(),
        painter.ctx().tessellation_options(|o| *o),
        [1, 1],
        Vec::new(),
    );
    tess.set_clip_rect(painter.clip_rect());
    tess
}

#[cfg(test)]
mod tests;
