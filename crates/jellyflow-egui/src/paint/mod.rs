mod drop_preview;
mod edges;
mod grid;
mod interaction;
mod markers;
mod minimap;
mod ribbon;

pub(crate) use drop_preview::paint as drop_preview;
pub(crate) use edges::{EdgePainter, LabelBounds};
pub(crate) use grid::background;
pub(crate) use interaction::interaction;
pub(crate) use minimap::minimap;

use egui::{
    Align2, Color32, FontId, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2, pos2, vec2,
};
use jellyflow::{
    AlignmentAxis, CanvasPoint, CanvasView, ConnectionPolicy, DEFAULT_ANIMATED_DASH_PATTERN,
    DEFAULT_AS_CHILD_STUB_PX, DropIntent, EdgeAnchor, EdgeFlattenOptions, EdgeKind, EdgeMarkerKind,
    EdgePaintPlan, EdgePath, ForkWingAccumulator, FramePlan, GraphSource, HandlePosition,
    HitTarget, InteractionPresentation, MAX_STROKE_WIDTH_PX, MAX_VISIBLE_DASHES, MiniMapProjection,
    MiniMapScene, NodeEmphasis, PathCommand, ViewPoint, ViewRect, ViewSize, ViewportTransform,
    clip_segment_to_rect_f64, compute_grid_octaves, flatten_edge_path, grid_axis_ticks,
    sanitize_dash_pattern, sanitize_dash_pattern_min, walk_visible_stroke_runs,
};

use rustc_hash::FxHashMap;

use crate::theme::finite_opacity;
use crate::{
    BackgroundPattern, BackgroundVignette, CanvasAppearance, CanvasTheme, EdgeHalo, EdgeStyle,
    EdgeStyleTarget, FlowCanvasCallbacks, GridStyle,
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

    /// Clip after minimum-size expansion. At the clip boundary, pass the already
    /// clipped rectangle to FrameHits so it cannot grow back outside the parent UI.
    pub fn hit_region(self, visual: Rect, clip: Rect, minimum: Vec2) -> (ViewRect, ViewSize) {
        let clip = self.rect.intersect(clip);
        if !visual.is_finite() || !visual.intersect(clip).is_positive() {
            return (ViewRect::default(), ViewSize::default());
        }
        let bounds = self.local_rect(visual);
        let min = ViewSize::new(minimum.x, minimum.y);
        let expanded = self.screen_rect(bounds.expand_to_min_size(min));
        if clip.contains_rect(expanded) {
            (bounds, min)
        } else {
            (
                self.local_rect(expanded.intersect(clip)),
                ViewSize::default(),
            )
        }
    }

    pub fn canvas(self, point: CanvasPoint) -> Option<Pos2> {
        Some(self.screen(self.viewport.screen_point_for_canvas(point)?))
    }

    pub fn clamp_to_canvas(self, desired: Rect, margin: f32) -> Rect {
        let size = desired.size().min(self.rect.size());
        let margin = margin.min((self.rect.size() - size).min_elem() * 0.5);
        let panel = self.local_rect(Rect::from_min_size(desired.min, size));
        self.screen_rect(self.local_rect(self.rect).clamp_child(panel, margin))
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
    for &command in commands {
        match command {
            PathCommand::MoveTo(start) => {
                paint(&mut points);
                points.extend(projection.canvas(start));
            }
            PathCommand::LineTo(end) => {
                if !points.is_empty() {
                    points.extend(projection.canvas(end));
                }
            }
            PathCommand::CubicTo {
                control1,
                control2,
                to,
            } => {
                let (Some(&start), Some(a), Some(b), Some(end)) = (
                    points.last(),
                    projection.canvas(control1),
                    projection.canvas(control2),
                    projection.canvas(to),
                ) else {
                    continue;
                };
                let curve = egui::epaint::CubicBezierShape::from_points_stroke(
                    [start, a, b, end],
                    false,
                    Color32::TRANSPARENT,
                    Stroke::NONE,
                );
                points.extend(curve.flatten(Some(0.2)).into_iter().skip(1));
            }
        }
    }
    paint(&mut points);
}

struct Ink {
    style: EdgeStyle,
    halo: Option<EdgeHalo>,
    marker_color: Option<Color32>,
    end_width: f32,
    width: f32,
    start: Color32,
    end: Color32,
    dash: Option<(f32, f32)>,
    markers: [EdgeMarkerKind; 2],
    target_backoff: f32,
}

fn blend(a: Color32, b: Color32, t: f32) -> Color32 {
    if a == b {
        return a;
    }
    let a = egui::Rgba::from(a);
    let b = egui::Rgba::from(b);
    (a * (1.0 - t) + b * t).into()
}

pub(crate) fn project_rect(projection: Projection, world: jellyflow::CanvasRect) -> Option<Rect> {
    Some(Rect::from_min_max(
        projection.canvas(world.origin)?,
        projection.canvas(world.checked_max()?)?,
    ))
}

#[cfg(test)]
mod tests;
