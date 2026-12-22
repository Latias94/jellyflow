use super::{
    ScreenPoint, ScreenSegment, Wire, canvas_to_window, opacity, positive, view_to_window,
};
use crate::backend::{
    Background, Bounds, FillOptions, FillRule, Hsla, LineCap, LineJoin, LinearColorStop, Path,
    PathBuilder, PathStyle, Pixels, Rgba, StrokeOptions, Window, linear_color_stop,
    linear_gradient, point, px, size,
};
use crate::{EdgeHalo, StrokeCap};
use jellyflow::{
    CanvasPoint, EdgeCrossingGap, EdgeFlattenOptions, EdgeMarkerKind, EdgePath, EdgeStrokeInterval,
    EdgeVisualOptions, EdgeVisualRole, MAX_HALO_WIDTH_PX, MAX_STROKE_WIDTH_PX, MAX_VISIBLE_DASHES,
    PathCommand, RibbonScratch, RibbonSection, StrokeSample, ViewPoint, ViewRect, ViewSize,
    ViewportTransform, clip_segment_to_rect_f64, expand_knockout_rects, flatten_edge_path,
    knockout_margin_px, resolve_crossing_arc_gaps, resolve_edge_stroke_interval_with_cap,
    resolve_edge_visual_spec, ribbon_outline_polygon, sanitize_dash_pattern_min,
    segments_intersect_rect, stroke::ribbon::solve_ribbon_sections_with_scratch,
    walk_visible_stroke_runs, walk_visible_stroke_runs_with_gaps,
};

fn edge_intersects_bounds(
    bounds: Bounds<Pixels>,
    viewport: ViewportTransform,
    path: &EdgePath,
    stroke_width: f32,
) -> bool {
    if let [PathCommand::MoveTo(a), PathCommand::LineTo(b)] = path.commands.as_slice() {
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
                let path = EdgePath {
                    commands: commands.to_vec(),
                    label: jellyflow::EdgePathLabel {
                        point: CanvasPoint::default(),
                        offset_x: 0.,
                        offset_y: 0.,
                    },
                };
                let Some(segments) = screen_segments(self.viewport, &path) else {
                    return;
                };
                walk_visible_stroke_runs(
                    &segments,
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

pub(super) fn screen_segments(
    viewport: ViewportTransform,
    path: &EdgePath,
) -> Option<Vec<ScreenSegment>> {
    screen_segments_with_error(viewport, path, 0.1)
}

pub(super) fn screen_segments_with_error(
    viewport: ViewportTransform,
    path: &EdgePath,
    error_px: f32,
) -> Option<Vec<ScreenSegment>> {
    let flat = flatten_edge_path(
        path,
        EdgeFlattenOptions::new(error_px).for_zoom(viewport.zoom)?,
    )
    .ok()?;
    let mut segments = Vec::with_capacity(flat.segments.len());
    for segment in flat.segments {
        let a = viewport.screen_point_for_canvas(segment.from)?;
        let b = viewport.screen_point_for_canvas(segment.to)?;
        let len = screen_length(a, b);
        if len > 0. {
            segments.push((a, b, len));
        }
    }
    Some(segments)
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

// Work in screen pixels so the inversion tolerance is independent of zoom.
#[derive(Clone, Copy)]
pub(super) struct Cubic(pub [ViewPoint; 4]);

impl Cubic {
    fn project(viewport: ViewportTransform, path: &EdgePath) -> Option<Self> {
        let &[
            PathCommand::MoveTo(a),
            PathCommand::CubicTo {
                control1,
                control2,
                to,
            },
        ] = path.commands.as_slice()
        else {
            return None;
        };
        let p = |v| viewport.screen_point_for_canvas(v);
        Some(Self([p(a)?, p(control1)?, p(control2)?, p(to)?]))
    }

    fn cubic_split_at(self, t: f64) -> (Self, Self) {
        let lerp = |a: ViewPoint, b: ViewPoint| {
            let mix = |a: f32, b: f32| (f64::from(a) * (1. - t) + f64::from(b) * t) as f32;
            ViewPoint::new(mix(a.x, b.x), mix(a.y, b.y))
        };
        let [a, b, c, d] = self.0;
        let (ab, bc, cd) = (lerp(a, b), lerp(b, c), lerp(c, d));
        let (abc, bcd) = (lerp(ab, bc), lerp(bc, cd));
        let p = lerp(abc, bcd);
        (Self([a, ab, abc, p]), Self([p, bcd, cd, d]))
    }

    fn speed(self, t: f64) -> f64 {
        let [a, b, c, d] = self.0;
        let u = 1. - t;
        let derivative = |a: f32, b: f32, c: f32, d: f32| {
            let [a, b, c, d] = [a, b, c, d].map(f64::from);
            3. * (u * u * (b - a) + 2. * u * t * (c - b) + t * t * (d - c))
        };
        let dx = derivative(a.x, b.x, c.x, d.x);
        let dy = derivative(a.y, b.y, c.y, d.y);
        (dx * dx + dy * dy).sqrt()
    }

    // Adaptive five-point Gauss-Legendre quadrature. Subdivide near cusps,
    // where fitting one polynomial to the speed is inaccurate.
    fn integral(self, a: f64, b: f64) -> f64 {
        let mid = (a + b) * 0.5;
        let h = (b - a) * 0.5;
        let pair = |x: f64| self.speed(mid - h * x) + self.speed(mid + h * x);
        h * (0.5688888888888889 * self.speed(mid)
            + 0.4786286704993665 * pair(0.5384693101056831)
            + 0.2369268850561891 * pair(0.906179845938664))
    }

    fn arc(self, a: f64, b: f64, estimate: f64, depth: u8) -> f64 {
        let m = (a + b) * 0.5;
        let (left, right) = (self.integral(a, m), self.integral(m, b));
        if depth == 0 || (left + right - estimate).abs() < 0.0001 {
            left + right
        } else {
            self.arc(a, m, left, depth - 1) + self.arc(m, b, right, depth - 1)
        }
    }

    pub(super) fn length(self) -> f64 {
        self.arc(0., 1., self.integral(0., 1.), 12)
    }

    // Invert from the nearer endpoint. A bracket keeps Newton steps safe
    // at coincident controls and stationary points.
    fn parameter(self, total: f64, distance: f64) -> f64 {
        if distance <= 0. {
            return 0.;
        }
        if distance >= total {
            return 1.;
        }
        let reverse = distance > total * 0.5;
        let goal = if reverse { total - distance } else { distance };
        let mut curve = self;
        if reverse {
            curve.0.reverse();
        }
        let (mut lo, mut hi) = (0., 1.);
        let mut t = goal / total;
        for _ in 0..26 {
            let error = curve.arc(0., t, curve.integral(0., t), 12) - goal;
            if error.abs() < 0.0005 {
                break;
            }
            if error < 0. {
                lo = t;
            } else {
                hi = t;
            }
            let next = t - error / curve.speed(t);
            t = if next > lo && next < hi {
                next
            } else {
                (lo + hi) * 0.5
            };
        }
        if reverse { 1. - t } else { t }
    }

    pub(super) fn trim(self, total: f64, range: std::ops::Range<f64>) -> Option<Self> {
        if range.is_empty() {
            return None;
        }
        let t0 = self.parameter(total, range.start);
        let t1 = self.parameter(total, range.end);
        if t0 >= t1 {
            return None;
        }
        let prefix = if t1 == 1. {
            self
        } else {
            self.cubic_split_at(t1).0
        };
        Some(if t0 == 0. {
            prefix
        } else {
            prefix.cubic_split_at(t0 / t1).1
        })
    }

    fn arrow_pose(
        self,
        total: f64,
        interval: &EdgeStrokeInterval,
        source: bool,
    ) -> Option<jellyflow::MarkerPose> {
        let (distance, metrics, sign) = if source {
            (interval.source_tip_px, interval.source_metrics, 1.)
        } else {
            (interval.target_tip_px, interval.target_metrics, -1.)
        };
        if !metrics.is_visible() {
            return None;
        }
        let sample = |distance| {
            let (prefix, _) = self.cubic_split_at(self.parameter(total, distance));
            prefix.0[3]
        };
        let tip = sample(distance);
        let back = sample(
            (distance + sign * f64::from(metrics.chord_length_px))
                .clamp(interval.source_tip_px, interval.target_tip_px),
        );
        let length = tip.distance_to(back);
        let direction = if length > 1e-6 {
            ViewPoint::new((tip.x - back.x) / length, (tip.y - back.y) / length)
        } else {
            // The chord can span an entire closed loop. Skip coincident controls
            // to recover the first nonzero outward derivative at this endpoint.
            let [a, b, c, d] = self.0;
            let (end, controls) = if source {
                (a, [b, c, d])
            } else {
                (d, [c, b, a])
            };
            controls.into_iter().find_map(|control| {
                let x = end.x - control.x;
                let y = end.y - control.y;
                let norm = x.hypot(y);
                (norm > 0.).then(|| ViewPoint::new(x / norm, y / norm))
            })?
        };
        Some(jellyflow::MarkerPose::new(tip, direction, metrics))
    }
}

impl Wire {
    // Resolve explicit solids, invalid patterns and invisible ink before requesting ticks.
    pub(super) fn resolve(
        mut self,
        allow_animation: bool,
        reduce_motion: bool,
        elapsed: f32,
    ) -> (Self, bool) {
        self.source_marker = self.style.source_marker.unwrap_or(self.source_marker);
        self.target_marker = self.style.target_marker.unwrap_or(self.target_marker);
        if self.hide_markers {
            self.source_marker = EdgeMarkerKind::None;
            self.target_marker = EdgeMarkerKind::None;
        }
        let alpha = opacity(self.style.opacity);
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
        if let Some(halo) = self.style.halo.as_mut().or(self.halo.as_mut()) {
            fade(&mut halo.color);
        }
        let mut options = EdgeVisualOptions::default();
        options.role = if allow_animation {
            EdgeVisualRole::Default
        } else {
            EdgeVisualRole::Dimmed
        };
        options.animated = self.style.animated && !self.simplified;
        options.speed_px_per_sec = self.style.speed;
        options.elapsed_secs = f64::from(elapsed);
        options.reduce_motion = reduce_motion;
        options.dash = if self.simplified {
            Some(None)
        } else {
            self.style.dash_pattern.or(self.dash).map(Some)
        };
        let spec = resolve_edge_visual_spec(options).expect("valid unit zoom");
        self.dash = spec.dash;
        let visible_ink = self.color.a > 0.
            || self.target.is_some_and(|c| c.a > 0.)
            || self.halo().is_some_and(|halo| halo.color.a > 0.);
        let animated = spec.moving && visible_ink;
        self.phase = if animated { spec.phase_px } else { 0.0 };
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
            self.style.cap,
            self.target_marker_backoff,
        )
    }

    pub(super) fn radius_at(
        &self,
        distance: f64,
        interval: &EdgeStrokeInterval,
        extra: f32,
    ) -> f32 {
        let end = self.end_width.unwrap_or(self.width);
        (self.width + (end - self.width) * interval.progress(distance) as f32 + extra)
            .min(MAX_STROKE_WIDTH_PX)
            * 0.5
    }

    pub(super) fn halo(&self) -> Option<EdgeHalo> {
        let mut halo = self.style.halo.or(self.halo)?;
        halo.width_px = positive(Some(halo.width_px))?.min(MAX_HALO_WIDTH_PX);
        Some(halo)
    }

    pub(super) fn native_eligible(
        &self,
        labels: &[ViewRect],
        crossing_gaps: &[EdgeCrossingGap],
    ) -> bool {
        let supported = |kind| matches!(kind, EdgeMarkerKind::None | EdgeMarkerKind::Arrow);
        supported(self.source_marker)
            && supported(self.target_marker)
            && crossing_gaps.is_empty()
            && labels.is_empty()
            && self.dash.is_none()
            && self.end_width.is_none()
            && self.target.is_none()
    }

    pub(super) fn paint(
        &self,
        bounds: Bounds<Pixels>,
        viewport: ViewportTransform,
        path: &EdgePath,
        (labels, crossing_gaps): (&[ViewRect], &[EdgeCrossingGap]),
        scratch: &mut RibbonScratch,
        window: &mut Window,
    ) -> bool {
        let cap = self.style.cap;
        let max_width = self.width.max(self.end_width.unwrap_or_default());
        let halo_width = self.halo().map_or(0., |halo| halo.width_px);
        let knockouts = self
            .style
            .label_knockout_padding_px
            .filter(|pad| !labels.is_empty() && pad.is_finite() && *pad >= 0.)
            .map(|pad| {
                expand_knockout_rects(
                    labels,
                    knockout_margin_px(pad, max_width * 0.5, halo_width, cap),
                )
            })
            .unwrap_or_default();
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
            if !edge_intersects_bounds(bounds, viewport, path, max_width + halo_width) {
                return false;
            }
            let untrimmed = self.source_marker == EdgeMarkerKind::None
                && self.target_marker == EdgeMarkerKind::None
                && self.style.source_backoff_px <= 0.
                && self.style.target_backoff_px <= 0.;
            if untrimmed
                || matches!(
                    path.commands.as_slice(),
                    [PathCommand::MoveTo(_), PathCommand::CubicTo { .. }]
                )
            {
                let trim = if untrimmed {
                    None
                } else {
                    let Some(cubic) = Cubic::project(viewport, path) else {
                        return false;
                    };
                    let total = cubic.length();
                    let Some(interval) = self.stroke_interval(total, viewport.zoom) else {
                        return false;
                    };
                    Some((cubic, total, interval))
                };
                let shaft = trim
                    .as_ref()
                    .and_then(|(curve, len, interval)| curve.trim(*len, interval.shaft.clone()));
                if untrimmed || shaft.is_some() {
                    let mut paint = |extra: f32, color: Hsla| {
                        let mut builder =
                            stroke_builder((self.width + extra).min(MAX_STROKE_WIDTH_PX), cap);
                        if let Some(Cubic([a, b, c, d])) = shaft {
                            let p = |v| view_to_window(bounds.origin, v);
                            builder.move_to(p(a));
                            builder.cubic_bezier_to(p(d), p(b), p(c));
                        } else {
                            append_commands(&mut builder, &path.commands, |p| {
                                canvas_to_window(bounds.origin, viewport, p)
                            });
                        }
                        if let Ok(path) = builder.build() {
                            window.paint_path(path, color);
                        }
                    };
                    if let Some(halo) = self.halo() {
                        paint(halo.width_px, halo.color);
                    }
                    paint(0., self.color);
                }
                if let Some((curve, total, interval)) = trim {
                    self.paint_marker_poses(
                        bounds.origin,
                        |start| curve.arrow_pose(total, &interval, start),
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
        let Some(segments) = screen_segments_with_error(viewport, path, error_px) else {
            return false;
        };
        let total: f64 = segments.iter().map(|s| s.2).sum();
        let Some(interval) = self.stroke_interval(total, viewport.zoom) else {
            return false;
        };
        let gaps = resolve_crossing_arc_gaps(total, crossing_gaps);
        // A dash may be between two visible samples. Keep its phase moving
        // unless the whole visible shaft is clipped or interrupted.
        let clip = stroke_clip(bounds, (max_width + halo_width) * 0.5);
        let visible = if gaps.is_empty() {
            segments_intersect_rect(&segments, interval.shaft.clone(), clip, &knockouts)
        } else {
            walk_visible_stroke_runs_with_gaps(
                &segments,
                interval.shaft.clone(),
                clip,
                &knockouts,
                &gaps,
                None,
                0.,
                MAX_VISIBLE_DASHES,
                |_| {},
            )
        };
        if visible {
            let mut stroke = |extra: f32, color: Hsla, gradient: Option<Hsla>| {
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
                walk_visible_stroke_runs_with_gaps(
                    &segments,
                    interval.shaft.clone(),
                    clip,
                    &knockouts,
                    &gaps,
                    self.dash,
                    self.phase,
                    MAX_VISIBLE_DASHES,
                    |run| {
                        if ribbon {
                            solve_ribbon_sections_with_scratch(
                                run,
                                cap,
                                |d| self.radius_at(d, &interval, extra),
                                |sections| {
                                    if let Some(dst) = gradient {
                                        paint_gradient(
                                            bounds.origin,
                                            sections,
                                            &interval,
                                            color,
                                            dst,
                                            window,
                                        );
                                    } else {
                                        add_outline(
                                            &mut builder,
                                            bounds.origin,
                                            &ribbon_outline_polygon(sections),
                                        );
                                    }
                                },
                                scratch,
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
        self.paint_markers(bounds.origin, path, &segments, &interval, window);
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
    origin: ScreenPoint,
    sections: &[RibbonSection],
    interval: &EdgeStrokeInterval,
    source: Hsla,
    target: Hsla,
    window: &mut Window,
) {
    let pixel = 1.0 / window.scale_factor();
    let mut paint = |outline: &[ViewPoint], background: Background| {
        let mut path = ribbon_builder();
        add_outline(&mut path, origin, outline);
        if let Ok(path) = path.build() {
            window.paint_path(path, background);
        }
    };
    gradient_bands(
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
                paint(&joint_backing(join, pixel), color.into());
            }
            paint(outline, linear_gradient(angle, from, to));
        },
    );
}

// Follow both sides of the seam, including a fan's stationary inner vertex.
pub(super) fn joint_backing(
    [prev, joint, next]: &[RibbonSection; 3],
    pixel: f32,
) -> [ViewPoint; 6] {
    let toward = |p: ViewPoint, q: ViewPoint| {
        let t = (pixel / p.distance_to(q)).min(0.5);
        ViewPoint::new(p.x + (q.x - p.x) * t, p.y + (q.y - p.y) * t)
    };
    [
        toward(joint.left, prev.left),
        joint.left,
        toward(joint.left, next.left),
        toward(joint.right, next.right),
        joint.right,
        toward(joint.right, prev.right),
    ]
}

pub(super) fn gradient_bands(
    sections: &[RibbonSection],
    interval: &EdgeStrokeInterval,
    source: Hsla,
    target: Hsla,
    mut emit: impl FnMut(
        &[ViewPoint],
        f32,
        LinearColorStop,
        LinearColorStop,
        Option<&[RibbonSection; 3]>,
    ),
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
    // The same section terminates one band and starts the next. Only true run ends
    // carry caps, and clipping/dashing never reset the distance along the original path.
    let mut i = 0;
    while i + 1 < sections.len() {
        let mut end = i + 1;
        let fan = sections[i].distance_px == sections[end].distance_px;
        if fan {
            // Paint the entire arc in one polygon. A zero-length centerline
            // has no gradient direction and per-triangle AA would show seams.
            while end + 1 < sections.len()
                && sections[end + 1].distance_px == sections[i].distance_px
            {
                end += 1;
            }
        }
        // Compare each candidate to the first stop. Interpolation anywhere
        // in this span then differs by at most one 8-bit code per channel.
        // Cross a round join only when its entire fan and the next leg fit.
        if !fan {
            let start = color_at(sections[i].distance_px);
            let mut candidate = end + 1;
            while let Some(next) = sections.get(candidate) {
                if next.distance_px == sections[end].distance_px {
                    candidate += 1;
                    continue;
                }
                let c = color_at(next.distance_px);
                if [start.r - c.r, start.g - c.g, start.b - c.b, start.a - c.a]
                    .iter()
                    .any(|delta| delta.abs() > 1. / 255.)
                    || screen_length(next.center, sections[i].center) < 0.001
                {
                    break;
                }
                end = candidate;
                candidate += 1;
            }
        }
        let outline = ribbon_outline_polygon(&sections[i..=end]);
        let (angle, from, to) = if fan {
            (0., 0., 1.)
        } else {
            band_gradient(&sections[i], &sections[end], &outline)
        };
        emit(
            &outline,
            angle,
            linear_color_stop(color_at(sections[i].distance_px), from),
            linear_color_stop(color_at(sections[end].distance_px), to),
            sections[end - 1..].first_chunk::<3>(),
        );
        i = end;
    }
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
        let curve = Cubic([origin, controls[0], controls[1], origin]);
        let total = curve.length();
        let arrow = EdgeMarkerKind::Arrow;
        let interval =
            jellyflow::resolve_edge_stroke_interval(total, 0., 0., 1., 1., arrow, arrow).unwrap();
        assert!(total < f64::from(interval.source_metrics.chord_length_px));
        for (source, direction) in [(true, expected[0]), (false, expected[1])] {
            let pose = curve.arrow_pose(total, &interval, source).unwrap();
            assert_eq!(pose.tip, origin);
            assert_eq!(pose.direction, direction);
        }
    }
}
