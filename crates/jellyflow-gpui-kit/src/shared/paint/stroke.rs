use super::{ScreenPoint, Wire, canvas_to_window, opacity, view_to_window};
use crate::backend::{
    Background, Bounds, FillOptions, FillRule, Hsla, LineCap, LineJoin, LinearColorStop, Path,
    PathBuilder, PathStyle, Pixels, Rgba, StrokeOptions, Window, linear_color_stop,
    linear_gradient, point, px, size,
};
use crate::{EdgeHalo, StrokeCap};
use jellyflow::{
    CanvasPoint, EdgeCrossingGap, EdgeMarkerKind, EdgePathView, EdgeStrokeInterval,
    MAX_STROKE_WIDTH_PX, MAX_VISIBLE_DASHES, PathCommand, RibbonScratch, RibbonSection,
    ScreenCubic, StrokeCapPolicy, StrokeSample, ViewPoint, ViewRect, ViewSize, ViewportTransform,
    clip_segment_to_rect_f64, expand_knockout_rects_into, flatten_edge_path_to_screen_into,
    halo_per_side_spread_px, halo_total_extra_width_px, knockout_margin_px,
    resolve_crossing_arc_gaps_into, resolve_edge_stroke_interval_with_cap,
    ribbon_outline_polygon_into, sanitize_dash_pattern_min, solve_ribbon_sections_with_caps,
    walk_visible_stroke_runs, walk_visible_stroke_runs_with_scratch,
};

pub(super) fn edge_intersects_bounds(
    bounds: Bounds<Pixels>,
    viewport: ViewportTransform,
    path: EdgePathView<'_>,
    stroke_width: f32,
) -> bool {
    if let [PathCommand::MoveTo(a), PathCommand::LineTo(b)] = path.commands {
        let Some((a, b)) = viewport
            .screen_point_for_canvas(*a)
            .zip(viewport.screen_point_for_canvas(*b))
        else {
            return false;
        };
        return clip_segment_to_rect_f64(a, b, stroke_clip(bounds, stroke_width)).is_some();
    }
    let Some(canvas_bounds) = path.conservative_bounds() else {
        return false;
    };
    let Some(tl) = canvas_to_window(bounds.origin, viewport, canvas_bounds.origin) else {
        return false;
    };
    let pad = px(stroke_width.max(2.0));
    let w = (canvas_bounds.size.width * viewport.zoom).max(0.0);
    let h = (canvas_bounds.size.height * viewport.zoom).max(0.0);
    let screen_bounds = Bounds::new(
        point(tl.x - pad, tl.y - pad),
        size(px(w) + pad * 2.0, px(h) + pad * 2.0),
    );
    screen_bounds.intersects(&bounds)
}

impl crate::CanvasPaintContext {
    /// Paint world-space commands with stroke width and dash lengths in logical pixels.
    pub fn paint_path_commands(
        &self,
        window: &mut Window,
        commands: &[PathCommand],
        fill: Option<Hsla>,
        stroke: Option<(Hsla, f32)>,
        dash: Option<(f32, f32)>,
    ) {
        self.for_each_command_path(commands, fill, stroke, dash, |path, color| {
            window.paint_path(path, color);
        });
    }

    pub(super) fn for_each_command_path(
        &self,
        commands: &[PathCommand],
        fill: Option<Hsla>,
        stroke: Option<(Hsla, f32)>,
        dash: Option<(f32, f32)>,
        mut paint: impl FnMut(Path, Hsla),
    ) {
        let build = |mut builder: PathBuilder| {
            append_commands(&mut builder, commands, |p| self.canvas_to_window(p));
            builder.build()
        };
        if let Some(color) = fill
            && let Ok(path) = build(PathBuilder::fill())
        {
            paint(path, color);
        }
        if let Some((color, width)) = stroke
            && width.is_finite()
            && width > 0.
        {
            let width = width.clamp(0.25, MAX_STROKE_WIDTH_PX);
            let mut builder = stroke_builder(width, StrokeCap::Round);
            let path = if let Some(pattern) = dash.and_then(|d| sanitize_dash_pattern_min(d, 0.25))
            {
                // Expand only visible dashes, with the phase measured from the original path.
                let mut scratch = jellyflow::StrokeWalkScratch::default();
                if flatten_edge_path_to_screen_into(commands, self.viewport, 0.1, &mut scratch)
                    .is_none()
                {
                    return;
                }
                walk_visible_stroke_runs(
                    &scratch.screen_segments,
                    0.0..f64::INFINITY,
                    stroke_clip(self.bounds, width),
                    &[],
                    Some(pattern),
                    0.,
                    MAX_VISIBLE_DASHES,
                    |run| append_run(&mut builder, self.bounds.origin, run),
                );
                builder.build()
            } else {
                build(builder)
            };
            if let Ok(path) = path {
                paint(path, color);
            }
        }
    }
}

fn append_commands(
    builder: &mut PathBuilder,
    commands: &[PathCommand],
    project: impl Fn(CanvasPoint) -> Option<ScreenPoint>,
) {
    for cmd in commands {
        match *cmd {
            PathCommand::MoveTo(p) => {
                if let Some(p) = project(p) {
                    builder.move_to(p)
                }
            }
            PathCommand::LineTo(p) => {
                if let Some(p) = project(p) {
                    builder.line_to(p)
                }
            }
            PathCommand::CubicTo {
                control1,
                control2,
                to,
            } => {
                if let (Some(a), Some(b), Some(c)) =
                    (project(control1), project(control2), project(to))
                {
                    builder.cubic_bezier_to(c, a, b)
                }
            }
        }
    }
}

pub(super) fn stroke_builder(width: f32, cap: StrokeCap) -> PathBuilder {
    PathBuilder::default().with_style(PathStyle::Stroke(StrokeOptions {
        line_width: width,
        line_cap: match cap {
            StrokeCap::Butt => LineCap::Butt,
            StrokeCap::Square => LineCap::Square,
            _ => LineCap::Round,
        },
        line_join: LineJoin::Round,
        ..Default::default()
    }))
}

pub(super) fn screen_length(a: ViewPoint, b: ViewPoint) -> f64 {
    (f64::from(b.x) - f64::from(a.x)).hypot(f64::from(b.y) - f64::from(a.y))
}

// Keep geometry in canvas-local logical pixels until submitting it to GPUI.
pub(super) fn stroke_clip(bounds: Bounds<Pixels>, pad: f32) -> ViewRect {
    ViewRect::new(
        ViewPoint::new(-pad, -pad),
        ViewSize::new(
            bounds.size.width.as_f32() + 2. * pad,
            bounds.size.height.as_f32() + 2. * pad,
        ),
    )
}

#[cfg(test)]
pub(super) fn screen_segments(
    viewport: ViewportTransform,
    path: EdgePathView<'_>,
) -> Option<Vec<super::ScreenSegment>> {
    screen_segments_with_error(viewport, path, 0.1)
}

#[cfg(test)]
pub(super) fn screen_segments_with_error(
    viewport: ViewportTransform,
    path: EdgePathView<'_>,
    error_px: f32,
) -> Option<Vec<super::ScreenSegment>> {
    let mut scratch = jellyflow::StrokeWalkScratch::default();
    flatten_edge_path_to_screen_into(path.commands, viewport, error_px, &mut scratch)?;
    Some(scratch.screen_segments)
}

fn append_run(builder: &mut PathBuilder, origin: ScreenPoint, run: &[StrokeSample]) {
    builder.move_to(view_to_window(origin, run[0].point));
    for sample in &run[1..] {
        builder.line_to(view_to_window(origin, sample.point));
    }
}

pub(super) fn add_outline(builder: &mut PathBuilder, origin: ScreenPoint, points: &[ViewPoint]) {
    if let Some((first, rest)) = points.split_first() {
        builder.move_to(view_to_window(origin, *first));
        for &p in rest {
            builder.line_to(view_to_window(origin, p));
        }
        builder.close();
    }
}

#[derive(Default)]
pub(in crate::shared) struct StrokeBuffers {
    pub(super) ribbon: RibbonScratch,
    walk: jellyflow::StrokeWalkScratch,
    pub(super) outline: Vec<ViewPoint>,
    gradient: jellyflow::paint::GradientBandBuilder,
}

fn append_caps(
    builder: &mut PathBuilder,
    origin: ScreenPoint,
    curve: ScreenCubic,
    width: f32,
    start: StrokeCap,
    end: StrokeCap,
) {
    let [a, b, c, d] = curve.0;
    let p = |v| view_to_window(origin, v);
    for (tip, controls, cap) in [(a, [b, c, d], start), (d, [c, b, a], end)] {
        if cap == StrokeCap::Butt {
            continue;
        }
        let Some(q) = controls.into_iter().find(|&v| v != tip) else {
            continue;
        };
        let k = width * 0.5 / tip.distance_to(q);
        let (dx, dy) = ((tip.x - q.x) * k, (tip.y - q.y) * k);
        let at = |x: f32, y: f32| {
            p(ViewPoint::new(
                tip.x + x * dx - y * dy,
                tip.y + x * dy + y * dx,
            ))
        };
        builder.move_to(at(0., 1.));
        if cap == StrokeCap::Round {
            const K: f32 = 0.5522848;
            builder.cubic_bezier_to(at(1., 0.), at(K, 1.), at(1., K));
            builder.cubic_bezier_to(at(0., -1.), at(1., -K), at(K, -1.));
        } else {
            builder.line_to(at(1., 1.));
            builder.line_to(at(1., -1.));
            builder.line_to(at(0., -1.));
        }
        builder.close();
    }
}

impl Wire {
    #[inline]
    pub(super) fn cap(&self) -> StrokeCap {
        self.style.cap.unwrap_or(StrokeCap::Round)
    }

    // Apply opacity, marker overrides and invisible-ink gating using the already resolved spec.
    pub(super) fn finalize_ink(mut self, moving: bool, phase_px: f64) -> (Self, bool) {
        self.source_marker = self.style.source_marker.unwrap_or(self.source_marker);
        self.target_marker = self.style.target_marker.unwrap_or(self.target_marker);
        if self.hide_markers {
            self.source_marker = EdgeMarkerKind::None;
            self.target_marker = EdgeMarkerKind::None;
        }
        let alpha = opacity(self.style.opacity.unwrap_or(1.0));
        let fade = |color: &mut Hsla| color.a = opacity(color.a) * alpha;
        fade(&mut self.color);
        fade(&mut self.bg_fill);
        for color in [
            &mut self.target,
            &mut self.style.marker_color,
            &mut self.style.source_marker_color,
            &mut self.style.target_marker_color,
        ]
        .into_iter()
        .flatten()
        {
            fade(color);
        }
        match &mut self.style.halo {
            Some(Some(halo)) => {
                halo.color.a = opacity(halo.color.a) * opacity(halo.opacity) * alpha;
                halo.opacity = 1.0;
            }
            Some(None) => {
                self.halo = None;
            }
            None => {
                if let Some(halo) = &mut self.halo {
                    halo.color.a = opacity(halo.color.a) * opacity(halo.opacity) * alpha;
                    halo.opacity = 1.0;
                }
            }
        }
        let visible_ink = self.color.a > 0.
            || self.target.is_some_and(|c| c.a > 0.)
            || self.halo().is_some_and(|halo| halo.color.a > 0.);
        let animated = moving && visible_ink;
        self.phase = if animated { phase_px } else { 0.0 };
        (self, animated)
    }

    pub(super) fn stroke_interval(&self, total: f64, zoom: f32) -> Option<EdgeStrokeInterval> {
        resolve_edge_stroke_interval_with_cap(
            total,
            f64::from(self.style.source_backoff_px),
            f64::from(self.style.target_backoff_px),
            zoom,
            self.style.marker_scale.unwrap_or(1.),
            self.source_marker,
            self.target_marker,
            self.width,
            self.end_width.unwrap_or(self.width),
            self.cap(),
            self.target_marker_backoff,
        )
    }

    pub(super) fn radius_at(
        &self,
        distance: f64,
        interval: &EdgeStrokeInterval,
        extra_halo_diameter: f32,
    ) -> f32 {
        let end = self.end_width.unwrap_or(self.width);
        let shaft_half =
            (self.width + (end - self.width) * interval.progress(distance) as f32) * 0.5;
        (shaft_half + halo_per_side_spread_px(extra_halo_diameter)).min(MAX_STROKE_WIDTH_PX * 0.5)
    }

    pub(super) fn halo(&self) -> Option<EdgeHalo> {
        let mut halo = match self.style.halo {
            Some(custom) => custom?,
            None => self.halo?,
        };
        let width_px = halo_total_extra_width_px(halo.width_px);
        if width_px <= 0.0 {
            return None;
        }
        halo.width_px = width_px;
        halo.color.a = opacity(halo.color.a) * opacity(halo.opacity);
        halo.opacity = 1.0;
        Some(halo)
    }

    pub(super) fn native_eligible(
        &self,
        labels: &[ViewRect],
        _crossing_gaps: &[EdgeCrossingGap],
    ) -> bool {
        let supported = |kind| matches!(kind, EdgeMarkerKind::None | EdgeMarkerKind::Arrow);
        supported(self.source_marker)
            && supported(self.target_marker)
            && labels.is_empty()
            && self.dash.is_none()
            && self.end_width.is_none()
            && self.target.is_none()
    }

    pub(super) fn marker_culling_extent(&self, zoom: f32) -> f32 {
        let marker_scale = self.style.marker_scale.unwrap_or(1.0);
        let extent = |kind| {
            let metrics = jellyflow::marker_metrics(kind, zoom, marker_scale);
            if metrics.is_visible() {
                metrics
                    .wing_px
                    .max(metrics.length_px)
                    .max(metrics.radius_px)
            } else {
                0.0
            }
        };
        extent(self.source_marker).max(extent(self.target_marker))
    }

    pub(super) fn paint(
        &self,
        bounds: Bounds<Pixels>,
        viewport: ViewportTransform,
        path: EdgePathView<'_>,
        (labels, crossing_gaps): (&[ViewRect], &[EdgeCrossingGap]),
        scratch: &mut StrokeBuffers,
        window: &mut Window,
    ) -> bool {
        if !self.style.source_backoff_px.is_finite() || !self.style.target_backoff_px.is_finite() {
            return false;
        }
        let cap = self.cap();
        let cap_policy = StrokeCapPolicy {
            endpoint_cap: cap,
            crossing_cut_cap: StrokeCap::Butt,
        };
        let max_width = self.width.max(self.end_width.unwrap_or_default());
        let halo_width = self.halo().map_or(0., |halo| halo.width_px);
        let StrokeBuffers {
            walk,
            ribbon: ribbon_scratch,
            gradient: bands,
            outline,
        } = scratch;
        walk.knockouts.clear();
        if let Some(pad) = self
            .style
            .label_knockout
            .filter(|pad| !labels.is_empty() && pad.is_finite() && *pad >= 0.)
        {
            expand_knockout_rects_into(
                labels,
                knockout_margin_px(pad, max_width * 0.5, halo_width, cap),
                &mut walk.knockouts,
            );
        }
        let safe = stroke_clip(bounds, 4096.);
        let inside = |p| {
            viewport
                .screen_point_for_canvas(p)
                .is_some_and(|pt| safe.contains_point(pt))
        };
        let native = self.native_eligible(labels, crossing_gaps)
            && path.commands.iter().all(|cmd| match *cmd {
                PathCommand::MoveTo(p) | PathCommand::LineTo(p) => inside(p),
                PathCommand::CubicTo {
                    control1,
                    control2,
                    to,
                } => inside(control1) && inside(control2) && inside(to),
            });
        if native {
            if !edge_intersects_bounds(
                bounds,
                viewport,
                path,
                max_width
                    + halo_total_extra_width_px(halo_width)
                    + self.marker_culling_extent(viewport.zoom),
            ) {
                return false;
            }
            let untrimmed = self.source_marker == EdgeMarkerKind::None
                && self.target_marker == EdgeMarkerKind::None
                && self.style.source_backoff_px <= 0.
                && self.style.target_backoff_px <= 0.;
            let direct = untrimmed && crossing_gaps.is_empty();
            let curve = if direct {
                None
            } else {
                ScreenCubic::project(viewport, path.commands).and_then(ScreenCubic::measure)
            };
            if direct || curve.is_some() {
                let mut trim = None;
                walk.gaps.clear();
                if let Some(curve) = curve {
                    let total = curve.length();
                    let Some(interval) = self.stroke_interval(total, viewport.zoom) else {
                        return false;
                    };
                    resolve_crossing_arc_gaps_into(total, crossing_gaps, &mut walk.gaps);
                    trim = Some((curve, interval));
                }
                // Only switch to Butt + explicit cap polygons when a crossing gap actually splits
                // the active shaft; otherwise let GPUI stroke Round/Square caps natively.
                let cuts = trim.as_ref().is_some_and(|(_, interval)| {
                    walk.gaps
                        .iter()
                        .any(|gap| gap.end > interval.shaft.start && gap.start < interval.shaft.end)
                });
                let mut paint = |extra: f32, color: Hsla| {
                    let width =
                        (self.width + halo_total_extra_width_px(extra)).min(MAX_STROKE_WIDTH_PX);
                    let mut builder =
                        stroke_builder(width, if cuts { StrokeCap::Butt } else { cap });
                    let mut caps = PathBuilder::fill();
                    if let Some((curve, interval)) = &trim {
                        curve.split_outside_gaps_with_caps(
                            interval.shaft.clone(),
                            &walk.gaps,
                            cap_policy,
                            |piece, left, right| {
                                let [a, b, c, d] =
                                    piece.0.map(|v| view_to_window(bounds.origin, v));
                                builder.move_to(a);
                                builder.cubic_bezier_to(d, b, c);
                                if cuts {
                                    append_caps(
                                        &mut caps,
                                        bounds.origin,
                                        piece,
                                        width,
                                        left,
                                        right,
                                    );
                                }
                            },
                        );
                    } else {
                        append_commands(&mut builder, path.commands, |p| {
                            canvas_to_window(bounds.origin, viewport, p)
                        });
                    }
                    if let Ok(path) = builder.build() {
                        window.paint_path(path, color);
                    }
                    if cuts
                        && cap != StrokeCap::Butt
                        && let Ok(path) = caps.build()
                    {
                        window.paint_path(path, color);
                    }
                };
                if let Some(halo) = self.halo() {
                    paint(halo.width_px, halo.color);
                }
                paint(0., self.color);
                if let Some((curve, interval)) = trim {
                    self.paint_markers(
                        bounds.origin,
                        path.commands,
                        &[],
                        &interval,
                        Some(&curve),
                        viewport.zoom,
                        window,
                    );
                }
                return true;
            }
        }

        // One untrimmed polyline supplies both marker chords, halo and shaft. Every
        // run keeps absolute arc length through backoffs, label holes and clipping.
        // Simplified edge LOD relaxes flatten tolerance (2px, matching egui) while preserving
        // exact route geometry so painted strokes always match core hit testing.
        let error_px = if self.simplified { 2.0 } else { 0.1 };
        let Some(total) = flatten_edge_path_to_screen_into(path.commands, viewport, error_px, walk)
        else {
            return false;
        };
        let Some(interval) = self.stroke_interval(total, viewport.zoom) else {
            return false;
        };
        let jellyflow::StrokeWalkScratch {
            screen_segments: segments,
            gaps,
            knockouts,
            intervals,
            run,
            ..
        } = walk;
        resolve_crossing_arc_gaps_into(total, crossing_gaps, gaps);
        let clip = stroke_clip(
            bounds,
            max_width * 0.5 + halo_per_side_spread_px(halo_width),
        );
        let visible = walk_visible_stroke_runs_with_scratch(
            segments,
            interval.shaft.clone(),
            clip,
            knockouts,
            gaps,
            None,
            0.,
            MAX_VISIBLE_DASHES,
            intervals,
            run,
            |_| {},
        );
        if visible {
            let mut stroke = |extra: f32, color: Hsla, gradient: Option<Hsla>| {
                let extra = halo_total_extra_width_px(extra);
                let ribbon = self.end_width.is_some()
                    || gradient.is_some()
                    || self.dash.is_some()
                    || !knockouts.is_empty()
                    || !gaps.is_empty();
                let mut builder = if ribbon {
                    ribbon_builder()
                } else {
                    stroke_builder((self.width + extra).min(MAX_STROKE_WIDTH_PX), cap)
                };
                let clip = stroke_clip(bounds, (max_width + extra).clamp(64., MAX_STROKE_WIDTH_PX));
                walk_visible_stroke_runs_with_scratch(
                    segments,
                    interval.shaft.clone(),
                    clip,
                    knockouts,
                    gaps,
                    self.dash,
                    self.phase,
                    MAX_VISIBLE_DASHES,
                    intervals,
                    run,
                    |run| {
                        if ribbon {
                            let caps = cap_policy.caps(
                                run[0].distance_px..run[run.len() - 1].distance_px,
                                interval.shaft.clone(),
                                gaps,
                            );
                            solve_ribbon_sections_with_caps(
                                run,
                                caps,
                                |d| self.radius_at(d, &interval, extra),
                                |sections| {
                                    if let Some(dst) = gradient {
                                        paint_gradient(
                                            bands,
                                            bounds.origin,
                                            sections,
                                            &interval,
                                            color,
                                            dst,
                                            window,
                                        );
                                    } else {
                                        ribbon_outline_polygon_into(sections, outline);
                                        add_outline(&mut builder, bounds.origin, outline);
                                    }
                                },
                                ribbon_scratch,
                            );
                        } else {
                            append_run(&mut builder, bounds.origin, run);
                        }
                    },
                );
                if gradient.is_none()
                    && let Ok(path) = builder.build()
                {
                    window.paint_path(path, color);
                }
            };
            if let Some(halo) = self.halo() {
                stroke(halo.width_px, halo.color, None);
            }
            stroke(0., self.color, self.target);
        }
        self.paint_markers(
            bounds.origin,
            path.commands,
            segments,
            &interval,
            None,
            viewport.zoom,
            window,
        );
        visible
    }
}

// All contours follow the same winding. EvenOdd would subtract overlapping round caps.
pub(super) fn ribbon_builder() -> PathBuilder {
    PathBuilder::default().with_style(PathStyle::Fill(FillOptions {
        fill_rule: FillRule::NonZero,
    }))
}

fn paint_gradient(
    bands: &mut jellyflow::paint::GradientBandBuilder,
    origin: ScreenPoint,
    sections: &[RibbonSection],
    interval: &EdgeStrokeInterval,
    source: Hsla,
    target: Hsla,
    window: &mut Window,
) {
    let scale = window.scale_factor();
    let mut paint = |outline: &[ViewPoint], background: Background| {
        let mut path = ribbon_builder();
        add_outline(&mut path, origin, outline);
        if let Ok(path) = path.build() {
            window.paint_path(path, background);
        }
    };
    gradient_bands(
        bands,
        scale,
        sections,
        interval,
        source,
        target,
        |outline, angle, from, to, join| {
            if let Some(join) = join {
                // Two independently antialiased halves cover only 75% of a shared pixel.
                // Back just the joint, compensating for source-over at half coverage.
                let mut color = to.color;
                color.a = (color.a / (2.0 - color.a)).powi(2);
                paint(&join, color.into());
            }
            paint(outline, linear_gradient(angle, from, to));
        },
    );
}

pub(super) fn gradient_bands(
    builder: &mut jellyflow::paint::GradientBandBuilder,
    scale: f32,
    sections: &[RibbonSection],
    interval: &EdgeStrokeInterval,
    source: Hsla,
    target: Hsla,
    mut emit: impl FnMut(&[ViewPoint], f32, LinearColorStop, LinearColorStop, Option<[ViewPoint; 6]>),
) {
    let a = Rgba::from(source);
    let b = Rgba::from(target);
    let color_at = |d: f64| {
        let t = interval.progress(d) as f32;
        let mix = |x: f32, y: f32| x + (y - x) * t;
        Rgba {
            r: mix(a.r, b.r),
            g: mix(a.g, b.g),
            b: mix(a.b, b.b),
            a: mix(a.a, b.a),
        }
    };
    builder.walk(
        sections,
        scale,
        |start, end| {
            let (a, b) = (color_at(start), color_at(end));
            [a.r - b.r, a.g - b.g, a.b - b.b, a.a - b.a]
                .iter()
                .all(|delta| delta.abs() <= 1. / 255.)
        },
        |band| {
            let (angle, from, to) = if band.fan {
                (0., 0., 1.)
            } else {
                band_gradient(&band.first, &band.last, band.outline)
            };
            emit(
                band.outline,
                angle,
                linear_color_stop(color_at(band.first.distance_px), from),
                linear_color_stop(color_at(band.last.distance_px), to),
                band.joint_backing,
            );
        },
    );
}

// GPUI scales the gradient direction by the path bounds' aspect ratio and uses
// the dominant axis extent for stop positions. Undo that scaling to follow the tangent.
fn band_gradient(a: &RibbonSection, b: &RibbonSection, outline: &[ViewPoint]) -> (f32, f32, f32) {
    let mut lo = a.center;
    let mut hi = a.center;
    for p in outline {
        lo.x = lo.x.min(p.x);
        lo.y = lo.y.min(p.y);
        hi.x = hi.x.max(p.x);
        hi.y = hi.y.max(p.y);
    }
    let w = hi.x - lo.x;
    let h = hi.y - lo.y;
    let dx = b.center.x - a.center.x;
    let dy = b.center.y - a.center.y;
    let angle = (dx * h).atan2(-dy * w).to_degrees().rem_euclid(360.0);
    let extent = if dx.abs() > dy.abs() { w } else { h };
    let mid = ViewPoint::new(lo.x + w * 0.5, lo.y + h * 0.5);
    let scale = dx.hypot(dy) * extent;
    let project = |p: ViewPoint| 0.5 + ((p.x - mid.x) * dx + (p.y - mid.y) * dy) / scale;
    // Clamp each miter to its joint color, including the part extending past the
    // centerline. On very short segments the two miters can span the whole band.
    let from = project(a.left).max(project(a.right)).max(0.0);
    let to = project(b.left).min(project(b.right)).min(1.0);
    if from < to {
        (angle, from, to)
    } else {
        (angle, 0.0, 1.0)
    }
}

#[test]
fn short_closed_cubic_uses_endpoint_directions_when_marker_chords_collapse() {
    let origin = ViewPoint::default();
    let x = ViewPoint::new(1., 0.);
    let y = ViewPoint::new(0., 1.);
    for (controls, expected) in [
        ([x, y], [ViewPoint::new(-1., 0.), ViewPoint::new(0., -1.)]),
        ([origin, y], [ViewPoint::new(0., -1.); 2]),
        ([x, origin], [ViewPoint::new(-1., 0.); 2]),
    ] {
        let curve = ScreenCubic([origin, controls[0], controls[1], origin]);
        let total = curve.length();
        let arrow = EdgeMarkerKind::Arrow;
        let interval =
            jellyflow::resolve_edge_stroke_interval(total, 0., 0., 1., 1., arrow, arrow).unwrap();
        assert!(total < f64::from(interval.source_metrics.chord_length_px));
        for (source, direction) in [(true, expected[0]), (false, expected[1])] {
            let pose = curve
                .measure()
                .unwrap()
                .marker_pose(&interval, source)
                .unwrap();
            assert_eq!(pose.tip, origin);
            assert!(pose.direction.distance_to(direction) < 0.001);
        }
    }
}
