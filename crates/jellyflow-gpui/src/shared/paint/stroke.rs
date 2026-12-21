use super::{
    ScreenPoint, ScreenSegment, Wire, canvas_to_window, opacity, positive, view_to_window,
};
use crate::backend::{
    Background, Bounds, FillOptions, FillRule, Hsla, LineCap, LineJoin, LinearColorStop,
    PathBuilder, PathStyle, Pixels, Rgba, StrokeOptions, Window, linear_color_stop,
    linear_gradient, point, px, size,
};
use crate::{EdgeHalo, StrokeCap};
use jellyflow::{
    CanvasPoint, DEFAULT_ANIMATED_DASH_PATTERN, EdgeFlattenOptions, EdgeMarkerKind, EdgePath,
    EdgeStrokeInterval, MAX_HALO_WIDTH_PX, MAX_STROKE_WIDTH_PX, MAX_VISIBLE_DASHES, PathCommand,
    RibbonSection, StrokeSample, ViewPoint, ViewRect, ViewSize, ViewportTransform,
    clip_segment_to_rect_f64, expand_knockout_rects, flatten_edge_path, knockout_margin_px,
    resolve_edge_stroke_interval, ribbon_outline_polygon, sanitize_dash_pattern,
    sanitize_dash_pattern_min, segments_intersect_rect, solve_ribbon_sections,
    walk_visible_stroke_runs,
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
        commands: &[PathCommand],
        fill: Option<Hsla>,
        stroke: Option<(Hsla, f32)>,
        dash: Option<(f32, f32)>,
        window: &mut Window,
    ) {
        let paint = |mut builder: PathBuilder, color, window: &mut Window| {
            append_commands(&mut builder, commands, |p| self.canvas_to_window(p));
            if let Ok(path) = builder.build() {
                window.paint_path(path, color);
            }
        };
        if let Some(color) = fill {
            paint(PathBuilder::fill(), color, window);
        }
        if let Some((color, width)) = stroke
            && width.is_finite()
            && width > 0.
        {
            let width = width.clamp(0.25, MAX_STROKE_WIDTH_PX);
            let mut builder = stroke_builder(width, StrokeCap::Round);
            if let Some(pattern) = dash.and_then(|d| sanitize_dash_pattern_min(d, 0.25)) {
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
                if let Ok(path) = builder.build() {
                    window.paint_path(path, color);
                }
            } else {
                paint(builder, color, window);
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
    let flat = flatten_edge_path(path, EdgeFlattenOptions::new(0.15 / viewport.zoom)).ok()?;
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

impl Wire {
    // Resolve explicit solids, invalid patterns and invisible ink before requesting ticks.
    pub(super) fn resolve(mut self, allow_animation: bool, elapsed: f32) -> (Self, bool) {
        self.source_marker = self.style.source_marker.unwrap_or(self.source_marker);
        self.target_marker = self.style.target_marker.unwrap_or(self.target_marker);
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
        if let Some(halo) = self.style.halo.as_mut().unwrap_or(&mut self.halo) {
            fade(&mut halo.color);
        }
        let speed = self.style.animation_speed_px_per_sec;
        let moving =
            allow_animation && self.style.animated && speed.is_finite() && speed.abs() > 1e-3;
        self.dash = self
            .style
            .dash
            .unwrap_or_else(|| {
                self.dash
                    .or(moving.then_some(DEFAULT_ANIMATED_DASH_PATTERN))
            })
            .and_then(sanitize_dash_pattern);
        let visible_ink = self.color.a > 0.
            || self.target.is_some_and(|c| c.a > 0.)
            || self.halo().is_some_and(|halo| halo.color.a > 0.);
        let animated = moving && self.dash.is_some() && visible_ink;
        if animated {
            self.phase = f64::from(elapsed) * f64::from(speed);
        }
        (self, animated)
    }

    fn backoffs(&self) -> (f64, f64) {
        let mut end = f64::from(self.style.target_backoff_px.max(0.));
        if self.target_marker != EdgeMarkerKind::None {
            end += f64::from(self.target_marker_backoff.max(0.));
        }
        (f64::from(self.style.source_backoff_px.max(0.)), end)
    }

    pub(super) fn stroke_interval(&self, total: f64, zoom: f32) -> Option<EdgeStrokeInterval> {
        let (start, end) = self.backoffs();
        let mut interval = resolve_edge_stroke_interval(
            total,
            start,
            end,
            zoom,
            self.style.marker_scale.unwrap_or(1.),
            self.source_marker,
            self.target_marker,
        )?;
        if self.style.line_cap.unwrap_or_default() != StrokeCap::Butt {
            let end_width = self.end_width.unwrap_or(self.width);
            let slope = f64::from(end_width - self.width) * 0.5 / total;
            // Solve for the cap radius at the trimmed point, including any taper.
            let cap_trim = |distance: f64, inward_slope: f64| {
                let radius = f64::from(self.radius_at(distance, &interval, 0.0));
                radius / (1.0_f64 - inward_slope).max(f64::EPSILON)
            };
            let mut shaft = interval.shaft.clone();
            if matches!(
                self.source_marker,
                EdgeMarkerKind::Bar | EdgeMarkerKind::Arrow
            ) && interval.source_metrics.is_visible()
            {
                shaft.start = (shaft.start + cap_trim(shaft.start, slope)).min(shaft.end);
            }
            if matches!(
                self.target_marker,
                EdgeMarkerKind::Bar | EdgeMarkerKind::Arrow
            ) && interval.target_metrics.is_visible()
            {
                shaft.end = (shaft.end - cap_trim(shaft.end, -slope)).max(shaft.start);
            }
            interval.shaft = shaft;
        }
        Some(interval)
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
        let mut halo = self.style.halo.unwrap_or(self.halo)?;
        halo.width_px = positive(Some(halo.width_px))?.min(MAX_HALO_WIDTH_PX);
        Some(halo)
    }

    pub(super) fn paint(
        &self,
        bounds: Bounds<Pixels>,
        viewport: ViewportTransform,
        path: &EdgePath,
        labels: &[ViewRect],
        window: &mut Window,
    ) -> bool {
        let cap = self.style.line_cap.unwrap_or_default();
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
        let (start, backoff) = self.backoffs();
        let safe = stroke_clip(bounds, 4096.);
        let inside = |p| {
            viewport
                .screen_point_for_canvas(p)
                .is_some_and(|pt| safe.contains_point(pt))
        };
        let native = self.end_width.is_none()
            && self.target.is_none()
            && knockouts.is_empty()
            && start == 0.
            && backoff == 0.
            && self.source_marker == EdgeMarkerKind::None
            && self.target_marker == EdgeMarkerKind::None
            && self.phase == 0.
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
            let mut paint = |extra: f32, color: Hsla| {
                let mut builder =
                    stroke_builder((self.width + extra).min(MAX_STROKE_WIDTH_PX), cap);
                if let Some((on, off)) = self.dash {
                    builder = builder.dash_array(&[px(on), px(off)]);
                }
                append_commands(&mut builder, &path.commands, |p| {
                    canvas_to_window(bounds.origin, viewport, p)
                });
                if let Ok(path) = builder.build() {
                    window.paint_path(path, color);
                }
            };
            if let Some(halo) = self.halo() {
                paint(halo.width_px, halo.color);
            }
            paint(0., self.color);
            return true;
        }

        // One untrimmed polyline supplies both marker chords, halo and shaft. Every
        // run keeps absolute arc length through backoffs, label holes and clipping.
        let Some(segments) = screen_segments(viewport, path) else {
            return false;
        };
        let total: f64 = segments.iter().map(|s| s.2).sum();
        let Some(interval) = self.stroke_interval(total, viewport.zoom) else {
            return false;
        };
        let visible = segments_intersect_rect(
            &segments,
            interval.shaft.clone(),
            stroke_clip(bounds, (max_width + halo_width) * 0.5),
            &knockouts,
        );
        if visible {
            let mut stroke = |extra: f32, color: Hsla, gradient: Option<Hsla>| {
                let ribbon = self.end_width.is_some() || gradient.is_some();
                let mut builder = if ribbon {
                    ribbon_builder()
                } else {
                    stroke_builder((self.width + extra).min(MAX_STROKE_WIDTH_PX), cap)
                };
                let clip = stroke_clip(bounds, (max_width + extra).clamp(64., MAX_STROKE_WIDTH_PX));
                walk_visible_stroke_runs(
                    &segments,
                    interval.shaft.clone(),
                    clip,
                    &knockouts,
                    self.dash,
                    self.phase,
                    MAX_VISIBLE_DASHES,
                    |run| {
                        if ribbon {
                            solve_ribbon_sections(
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
