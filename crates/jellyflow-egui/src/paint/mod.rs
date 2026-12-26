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
pub(crate) use interaction::{IndicatorBuffers, exiting, indicators, interaction};
pub(crate) use minimap::minimap;

use egui::{
    Align2, Color32, FontId, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2, pos2, vec2,
};
use jellyflow::{
    CanvasPoint, CanvasView, DropIntent, EdgeFlattenOptions, EdgeInkInput, EdgeInkPalette,
    EdgeMarkerKind, EdgePaintPlan, FramePlan, GraphSource, GridOctave, HitTarget,
    InteractionPresentation, MAX_STROKE_WIDTH_PX, MAX_VISIBLE_DASHES, MiniMapScene, NodeEmphasis,
    PathCommand, ResolvedEdgeInk, TrunkStyleAccumulator, ViewPoint, ViewRect, ViewSize,
    ViewportTransform, resolve_edge_ink, sanitize_dash_pattern_min,
    walk_visible_stroke_runs_with_scratch,
};

use crate::theme::finite_opacity;
use crate::{
    BackgroundPattern, BackgroundVignette, CanvasAppearance, CanvasTheme, EdgeStyleTarget,
    FlowCanvasCallbacks,
};
#[cfg(test)]
use jellyflow::EdgeKind;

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

#[derive(Debug, Default)]
pub(crate) struct HullScratch {
    points: Vec<Pos2>,
    fill_path: egui::epaint::tessellator::Path,
    walk: jellyflow::StrokeWalkScratch,
}

impl HullScratch {
    pub(crate) fn paint(
        &mut self,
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
        let Self {
            points,
            walk,
            fill_path,
        } = self;
        let Some(options) = EdgeFlattenOptions::new(0.2).for_zoom(projection.viewport.zoom) else {
            return;
        };
        for contour in commands.chunk_by(|_, next| !matches!(next, PathCommand::MoveTo(_))) {
            if jellyflow::flatten_commands_into(contour, options, &mut walk.flatten_segments)
                .is_err()
            {
                continue;
            }
            points.clear();
            if let Some(first) = walk.flatten_segments.first() {
                points.extend(projection.canvas(first.from));
            }
            points.extend(
                walk.flatten_segments
                    .iter()
                    .filter_map(|s| projection.canvas(s.to)),
            );
            if let Some(color) = fill
                && points.len() >= 3
            {
                let count = points.len() - usize::from(points.first() == points.last());
                fill_path.clear();
                fill_path.add_line_loop(&points[..count]);
                let feathering = painter.ctx().tessellation_options(|o| {
                    if o.feathering {
                        o.feathering_size_in_pixels
                    } else {
                        0.
                    }
                }) / painter.pixels_per_point();
                let mut mesh = egui::Mesh::default();
                fill_path.fill(feathering, color, &mut mesh);
                painter.add(Shape::mesh(mesh));
            }
            if let Some(stroke) = stroke
                && points.len() >= 2
            {
                walk.screen_segments.clear();
                walk.screen_segments
                    .extend(points.windows(2).map(|p| stroke_segment(p[0], p[1])));
                walk_visible_stroke_runs_with_scratch(
                    &walk.screen_segments,
                    0.0..f64::INFINITY,
                    screen_clip(painter.clip_rect().expand(stroke.width)),
                    &[],
                    &[],
                    dash,
                    0.,
                    remaining,
                    &mut walk.intervals,
                    &mut walk.run,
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
        }
    }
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
