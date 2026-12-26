use super::{ScreenPoint, Wire, canvas_to_window, view_to_window};
use crate::StrokeCap;
use crate::backend::{
    Background, Bounds, FillOptions, FillRule, Hsla, LineCap, LineJoin, LinearColorStop, Path,
    PathBuilder, PathStyle, Pixels, Rgba, StrokeOptions, Window, linear_color_stop,
    linear_gradient, point, px, size,
};
use jellyflow::{
    CanvasPoint, EdgeCrossingGap, EdgeMarkerKind, EdgePathView, EdgeStrokeInterval,
    MAX_STROKE_WIDTH_PX, MAX_VISIBLE_DASHES, PathCommand, RibbonScratch, RibbonSection,
    ScreenCubic, StrokeCapPolicy, StrokeSample, ViewPoint, ViewRect, ViewSize, ViewportTransform,
    clip_segment_to_rect_f64, flatten_edge_path_to_screen_into, halo_per_side_spread_px,
    halo_total_extra_width_px, prepare_edge_stroke_into, resolve_edge_marker_poses,
    resolve_edge_stroke_interval_with_cap, resolve_path_crossing_gaps_into,
    ribbon_outline_polygon_into, sanitize_dash_pattern_min, solve_ribbon_sections_with_stops,
    walk_visible_stroke_runs, walk_visible_stroke_runs_with_scratch,
};

pub(super) fn edge_intersects_bounds(
    bounds: Bounds<Pixels>,
    viewport: ViewportTransform,
    path: &[PathCommand],
    stroke_width: f32,
) -> bool {
    if let [PathCommand::MoveTo(a), PathCommand::LineTo(b)] = path {
        let Some((a, b)) = viewport
            .screen_point_for_canvas(*a)
            .zip(viewport.screen_point_for_canvas(*b))
        else {
            return false;
        };
        return clip_segment_to_rect_f64(a, b, stroke_clip(bounds, stroke_width)).is_some();
    }
    let Some(canvas_bounds) = jellyflow::commands_conservative_bounds(path) else {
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

pub(in crate::shared) fn paint_hull(
    bounds: Bounds<Pixels>,
    viewport: ViewportTransform,
    hull: &jellyflow::RoundedHull,
    style: jellyflow::ContainerHullStyle<Hsla>,
    window: &mut Window,
) {
    let mut paint = |mut builder: PathBuilder, color| {
        append_commands(&mut builder, hull.path(), |p| {
            canvas_to_window(bounds.origin, viewport, p)
        });
        builder.close();
        if let Ok(path) = builder.build() {
            window.paint_path(path, color);
        }
    };
    if let Some(fill) = style.fill {
        paint(PathBuilder::fill(), fill);
    }
    if let Some(stroke) = style.stroke
        && style.stroke_width.is_finite()
        && style.stroke_width > 0.
    {
        let mut builder = stroke_builder(
            style.stroke_width.clamp(0.25, MAX_STROKE_WIDTH_PX),
            StrokeCap::Round,
        );
        if let Some((on, off)) = style
            .dash
            .and_then(|[a, b]| sanitize_dash_pattern_min((a, b), 0.25))
        {
            builder = builder.dash_array(&[px(on), px(off)]);
        }
        paint(builder, stroke);
    }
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
                walk_command_dashes(
                    commands,
                    self.viewport,
                    stroke_clip(self.bounds, width),
                    pattern,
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

// MoveTo starts a new contour, but the work limit belongs to the entire draw call.
fn walk_command_dashes(
    commands: &[PathCommand],
    viewport: ViewportTransform,
    clip: ViewRect,
    pattern: (f32, f32),
    mut remaining: usize,
    mut emit: impl FnMut(&[StrokeSample]),
) {
    let mut scratch = jellyflow::StrokeWalkScratch::default();
    let mut rest = commands;
    while !rest.is_empty() && remaining > 0 {
        let end = rest[1..]
            .iter()
            .position(|cmd| matches!(cmd, PathCommand::MoveTo(_)))
            .map_or(rest.len(), |i| i + 1);
        let (contour, tail) = rest.split_at(end);
        rest = tail;
        if flatten_edge_path_to_screen_into(contour, viewport, 0.1, &mut scratch).is_none() {
            continue;
        }
        walk_visible_stroke_runs(
            &scratch.screen_segments,
            0.0..f64::INFINITY,
            clip,
            &[],
            Some(pattern),
            0.,
            remaining,
            |run| {
                remaining -= 1;
                emit(run);
            },
        );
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

#[cfg(test)]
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
    // Measuring chrome must not discard the last painted styles of exiting trunks.
    pub(super) corridor_groups: jellyflow::TrunkStyleAccumulator<Hsla>,
    pub(super) groups: jellyflow::TrunkStyleAccumulator<Hsla>,
    pub(super) crossings: jellyflow::EdgeCrossingPolicy,
    bridge: Vec<PathCommand>,
    fades: Vec<std::ops::Range<f64>>,
    fade_stops: Vec<f64>,
    pub(super) composite: Option<PathBuilder>,
    ramp: Vec<jellyflow::StrokeSample>,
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
    pub(super) fn stroke_interval(&self, total: f64, zoom: f32) -> Option<EdgeStrokeInterval> {
        let ink = &self.0;
        resolve_edge_stroke_interval_with_cap(
            total,
            f64::from(ink.source_backoff_px),
            f64::from(ink.target_backoff_px),
            zoom,
            ink.marker_scale,
            ink.source_marker,
            ink.target_marker,
            ink.width_px,
            ink.end_width_px,
            ink.cap,
            ink.target_marker_backoff_px,
        )
    }

    pub(super) fn radius_at(
        &self,
        distance: f64,
        interval: &EdgeStrokeInterval,
        extra_halo_diameter: f32,
    ) -> f32 {
        let ink = &self.0;
        let shaft_half = ink.width_at(interval.progress(distance) as f32) * 0.5;
        (shaft_half + halo_per_side_spread_px(extra_halo_diameter)).min(MAX_STROKE_WIDTH_PX * 0.5)
    }

    pub(super) fn native_eligible(
        &self,
        labels: &[ViewRect],
        _crossing_gaps: &[EdgeCrossingGap],
    ) -> bool {
        let ink = &self.0;
        let supported = |kind| matches!(kind, EdgeMarkerKind::None | EdgeMarkerKind::Arrow);
        supported(ink.source_marker)
            && supported(ink.target_marker)
            && (labels.is_empty() || ink.label_knockout.is_none())
            && ink.dash.is_none()
            && !ink.tapered
            && !ink.has_gradient
    }

    pub(super) fn marker_culling_extent(&self, zoom: f32) -> f32 {
        let ink = &self.0;
        let extent = |kind| {
            let metrics = jellyflow::marker_metrics(kind, zoom, ink.marker_scale);
            if metrics.is_visible() {
                metrics
                    .wing_px
                    .max(metrics.length_px)
                    .max(metrics.radius_px)
            } else {
                0.0
            }
        };
        extent(ink.source_marker).max(extent(ink.target_marker))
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
        self.paint_commands(
            bounds,
            viewport,
            path.commands,
            (labels, crossing_gaps),
            scratch,
            window,
        )
    }
    pub(super) fn paint_commands(
        &self,
        bounds: Bounds<Pixels>,
        viewport: ViewportTransform,
        path: &[PathCommand],
        (labels, crossing_gaps): (&[ViewRect], &[EdgeCrossingGap]),
        scratch: &mut StrokeBuffers,
        window: &mut Window,
    ) -> bool {
        use jellyflow::EdgeCrossingPolicy;
        if !crossing_gaps.is_empty()
            && matches!(scratch.crossings, EdgeCrossingPolicy::Bridge { .. })
        {
            let mut bridge = std::mem::take(&mut scratch.bridge);
            bridge_commands(
                path,
                viewport,
                crossing_gaps,
                &mut scratch.walk,
                &mut bridge,
            );
            // Re-measure the decorated path so markers, tapers and dashes follow its arc.
            let painted =
                self.paint_commands(bounds, viewport, &bridge, (labels, &[]), scratch, window);
            scratch.bridge = bridge;
            return painted;
        }
        let soft = !crossing_gaps.is_empty()
            && matches!(scratch.crossings, EdgeCrossingPolicy::Halo { .. });
        let ink = &self.0;
        if !ink.source_backoff_px.is_finite() || !ink.target_backoff_px.is_finite() {
            return false;
        }
        let cap = ink.cap;
        let cap_policy = StrokeCapPolicy {
            endpoint_cap: cap,
            crossing_cut_cap: StrokeCap::Butt,
        };
        let max_width = ink.max_width_px();
        let halo_width = ink.halo_extra_width_px();
        let StrokeBuffers {
            walk,
            ribbon: ribbon_scratch,
            gradient: bands,
            fades,
            fade_stops,
            outline,
            ramp,
            composite,
            ..
        } = scratch;
        let safe = stroke_clip(bounds, 4096.);
        let inside = |p| {
            viewport
                .screen_point_for_canvas(p)
                .is_some_and(|pt| safe.contains_point(pt))
        };
        let native = !soft
            && self.native_eligible(labels, crossing_gaps)
            && !path
                .iter()
                .skip(1)
                .any(|c| matches!(c, PathCommand::MoveTo(_)))
            && path.iter().all(|cmd| match *cmd {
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
            let untrimmed = ink.source_marker == EdgeMarkerKind::None
                && ink.target_marker == EdgeMarkerKind::None
                && ink.source_backoff_px <= 0.
                && ink.target_backoff_px <= 0.;
            let direct = untrimmed && crossing_gaps.is_empty();
            let curve = if direct {
                None
            } else {
                ScreenCubic::project(viewport, path).and_then(ScreenCubic::measure)
            };
            if direct || curve.is_some() {
                let mut trim = None;
                walk.gaps.clear();
                if let Some(curve) = curve {
                    let total = curve.length();
                    let Some(interval) = self.stroke_interval(total, viewport.zoom) else {
                        return false;
                    };
                    resolve_path_crossing_gaps_into(&[], total, crossing_gaps, &mut walk.gaps);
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
                        (ink.width_px + halo_total_extra_width_px(extra)).min(MAX_STROKE_WIDTH_PX);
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
                        append_commands(&mut builder, path, |p| {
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
                if let Some(halo) = ink.halo {
                    paint(halo.width_px, halo.color);
                }
                paint(0., ink.start_color);
                if let Some((curve, interval)) = trim {
                    let poses = resolve_edge_marker_poses(
                        path,
                        &[],
                        &interval,
                        Some(&curve),
                        viewport.zoom,
                        (
                            ink.source_backoff_px.max(0.0),
                            ink.effective_target_marker_backoff_px(),
                        ),
                    );
                    self.paint_marker_poses(bounds.origin, poses, window);
                }
                return true;
            }
        }

        // One untrimmed polyline supplies marker poses, crossing gaps, label knockouts, halo,
        // and shaft while keeping absolute arc length through backoffs, holes, and clipping.
        let Some(prepared) = prepare_edge_stroke_into(
            path,
            viewport,
            crossing_gaps,
            labels,
            ink.stroke_prepare_options(),
            walk,
        ) else {
            return false;
        };
        let interval = prepared.interval;
        prepare_halo_fades(soft, &mut walk.gaps, fades, fade_stops);
        let jellyflow::StrokeWalkScratch {
            screen_segments: segments,
            gaps,
            knockouts,
            intervals,
            run,
            ..
        } = walk;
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
                let gradient = if fades.is_empty() {
                    gradient
                } else {
                    Some(gradient.unwrap_or(color))
                };
                let ribbon = ink.tapered
                    || gradient.is_some()
                    || ink.dash.is_some()
                    || !knockouts.is_empty()
                    || !gaps.is_empty();
                let combine = composite.is_some() && extra == 0. && gradient.is_none();
                let mut builder = if combine {
                    composite.take().unwrap()
                } else if ribbon {
                    ribbon_builder()
                } else {
                    stroke_builder((ink.width_px + extra).min(MAX_STROKE_WIDTH_PX), cap)
                };
                let clip = stroke_clip(bounds, (max_width + extra).clamp(64., MAX_STROKE_WIDTH_PX));
                walk_visible_stroke_runs_with_scratch(
                    segments,
                    interval.shaft.clone(),
                    clip,
                    knockouts,
                    gaps,
                    ink.dash,
                    ink.phase_px,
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
                            let run = ink.ramp_samples(run, &interval, ramp);
                            solve_ribbon_sections_with_stops(
                                run,
                                caps,
                                fade_stops,
                                |d| self.radius_at(d, &interval, extra),
                                |sections| {
                                    if let Some(dst) = gradient {
                                        paint_gradient(
                                            bands,
                                            bounds.origin,
                                            sections,
                                            &interval,
                                            (color, dst),
                                            fades,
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
                if combine {
                    *composite = Some(builder);
                } else if gradient.is_none()
                    && let Ok(path) = builder.build()
                {
                    window.paint_path(path, color);
                }
            };
            if let Some(halo) = ink.halo {
                stroke(halo.width_px, halo.color, None);
            }
            stroke(
                0.,
                ink.start_color,
                ink.has_gradient.then_some(ink.end_color),
            );
        }
        self.paint_marker_poses(bounds.origin, prepared.marker_poses, window);
        visible
    }
}

// The core supplies sorted, merged arc cuts. Split only the affected runs so the
// feather never resets the gradient phase or fills a label or dash knockout.
fn crossing_alpha(fades: &[std::ops::Range<f64>], d: f64) -> f32 {
    let i = fades.partition_point(|span| span.end <= d);
    let Some(span) = fades.get(i).filter(|span| d > span.start) else {
        return 1.;
    };
    let distance = (d - span.start).min(span.end - d);
    (1. - distance / ((span.end - span.start) * 0.225)).clamp(0., 1.) as f32
}
// The cut removes the transparent center. Insert all four absolute opacity
// stops after ribbon simplification, including on perfectly straight shafts.
fn prepare_halo_fades(
    soft: bool,
    cuts: &mut [std::ops::Range<f64>],
    fades: &mut Vec<std::ops::Range<f64>>,
    stops: &mut Vec<f64>,
) {
    fades.clear();
    stops.clear();
    if soft {
        for cut in cuts {
            let fade = cut.clone();
            let feather = (fade.end - fade.start) * 0.225;
            cut.start += feather;
            cut.end -= feather;
            stops.extend([fade.start, cut.start, cut.end, fade.end]);
            fades.push(fade);
        }
    }
}

fn bridge_commands(
    path: &[PathCommand],
    viewport: ViewportTransform,
    gaps: &[EdgeCrossingGap],
    walk: &mut jellyflow::StrokeWalkScratch,
    out: &mut Vec<PathCommand>,
) {
    out.clear();
    let Some(total) = flatten_edge_path_to_screen_into(path, viewport, 0.1, walk) else {
        return;
    };
    resolve_path_crossing_gaps_into(&walk.subpath_starts, total, gaps, &mut walk.gaps);
    let mut cuts = walk
        .gaps
        .iter()
        .filter(|gap| gap.start > 0. && gap.end < total)
        .peekable();
    if cuts.peek().is_none() {
        out.extend_from_slice(path);
        return;
    }
    let mut base = 0.;
    let mut start: Option<CanvasPoint> = None;
    let mut moves = walk.subpath_starts.iter().peekable();
    for (index, &(a, b, len)) in walk.screen_segments.iter().enumerate() {
        let moved = moves.next_if(|m| m.0 == index).is_some();
        if index == 0 || moved {
            // A trunk can restart at a different arm. Never bridge a MoveTo.
            if start.take().is_some() {
                cuts.next();
            }
            let Some(p) = a.to_canvas_point(viewport) else {
                out.clear();
                return;
            };
            out.push(PathCommand::MoveTo(p));
        }
        let end = base + len;
        while let Some(gap) = cuts.peek() {
            let d = if start.is_some() { gap.end } else { gap.start };
            // A cut beginning exactly at a MoveTo belongs to the next arm.
            if d > end
                || (d == end && start.is_none() && moves.peek().is_some_and(|m| m.0 == index + 1))
            {
                break;
            }
            let t = ((d - base) / len).clamp(0., 1.) as f32;
            let Some(p) = ViewPoint::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t)
                .to_canvas_point(viewport)
            else {
                out.clear();
                return;
            };
            if let Some(first) = start.take() {
                let (dx, dy) = (p.x - first.x, p.y - first.y);
                let sign = if dx < 0. || (dx == 0. && dy < 0.) {
                    -1.
                } else {
                    1.
                };
                let raise = |q: CanvasPoint| {
                    CanvasPoint::new(q.x + sign * dy * 0.66, q.y - sign * dx * 0.66)
                };
                out.push(PathCommand::CubicTo {
                    control1: raise(first),
                    control2: raise(p),
                    to: p,
                });
                cuts.next();
            } else {
                out.push(PathCommand::LineTo(p));
                start = Some(p);
            }
        }
        if start.is_none()
            && let Some(p) = b.to_canvas_point(viewport)
        {
            out.push(PathCommand::LineTo(p));
        }
        base = end;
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
    colors: (Hsla, Hsla),
    fades: &[std::ops::Range<f64>],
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
    gradient_bands_with_fades(
        bands,
        scale,
        sections,
        interval,
        colors,
        fades,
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

#[cfg(test)]
pub(super) fn gradient_bands(
    builder: &mut jellyflow::paint::GradientBandBuilder,
    scale: f32,
    sections: &[RibbonSection],
    interval: &EdgeStrokeInterval,
    source: Hsla,
    target: Hsla,
    emit: impl FnMut(&[ViewPoint], f32, LinearColorStop, LinearColorStop, Option<[ViewPoint; 6]>),
) {
    gradient_bands_with_fades(
        builder,
        scale,
        sections,
        interval,
        (source, target),
        &[],
        emit,
    )
}
fn gradient_bands_with_fades(
    builder: &mut jellyflow::paint::GradientBandBuilder,
    scale: f32,
    sections: &[RibbonSection],
    interval: &EdgeStrokeInterval,
    (source, target): (Hsla, Hsla),
    fades: &[std::ops::Range<f64>],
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
            a: mix(a.a, b.a) * crossing_alpha(fades, d),
        }
    };
    builder.walk(
        sections,
        scale,
        |start, end| {
            if !fades.is_empty() {
                return false;
            }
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

#[test]
fn move_to_restarts_dashes_without_replenishing_the_budget() {
    let commands = [
        PathCommand::MoveTo(CanvasPoint::new(0., 0.)),
        PathCommand::LineTo(CanvasPoint::new(6., 0.)),
        PathCommand::MoveTo(CanvasPoint::new(0., 20.)),
        PathCommand::LineTo(CanvasPoint::new(30., 20.)),
    ];
    let clip = ViewRect::new(ViewPoint::new(-1., -1.), jellyflow::ViewSize::new(40., 40.));
    for budget in [2, 4] {
        let mut starts = Vec::new();
        walk_command_dashes(
            &commands,
            ViewportTransform::default(),
            clip,
            (6., 4.),
            budget,
            |run| starts.push((run[0].point.x, run[0].point.y)),
        );
        assert_eq!(
            starts,
            [(0., 0.), (0., 20.), (10., 20.), (20., 20.)][..budget]
        );
    }
}

#[test]
fn bridge_width_is_in_pixels_and_halo_feathers_only_inside_the_crossing() {
    let path = [
        PathCommand::MoveTo(CanvasPoint::new(0., 0.)),
        PathCommand::LineTo(CanvasPoint::new(100., 0.)),
    ];
    let gap = EdgeCrossingGap::new(CanvasPoint::new(50., 0.), 0.5, 20.);
    let viewport = ViewportTransform {
        zoom: 2.,
        ..Default::default()
    };
    let mut out = Vec::new();
    bridge_commands(&path, viewport, &[gap], &mut Default::default(), &mut out);
    let [
        _,
        PathCommand::LineTo(a),
        PathCommand::CubicTo {
            control1,
            control2,
            to: b,
        },
        PathCommand::LineTo(end),
    ] = out[..]
    else {
        panic!("{out:?}")
    };
    assert_eq!((a.x, b.x, end.x), (45., 55., 100.));
    assert!(control1.y < 0. && control2.y == control1.y);
    let span = 90.0..110.0;
    let fades = std::slice::from_ref(&span);
    assert_eq!(crossing_alpha(fades, 90.), 1.);
    assert_eq!(crossing_alpha(fades, 100.), 0.);
    assert_eq!(crossing_alpha(fades, 107.75), 0.5);
}

#[test]
fn bridge_preserves_disjoint_trunk_arms() {
    let path = [
        PathCommand::MoveTo(CanvasPoint::new(0., 0.)),
        PathCommand::LineTo(CanvasPoint::new(100., 0.)),
        PathCommand::MoveTo(CanvasPoint::new(50., 0.)),
        PathCommand::LineTo(CanvasPoint::new(50., 100.)),
    ];
    let gap = EdgeCrossingGap::new(CanvasPoint::new(50., 50.), 0.75, 12.);
    let mut out = Vec::new();
    bridge_commands(
        &path,
        ViewportTransform::default(),
        &[gap],
        &mut Default::default(),
        &mut out,
    );
    assert_eq!(out[..3], path[..3]);
    assert!(matches!(out[4], PathCommand::CubicTo { .. }));
}

#[test]
fn horizontal_halo_keeps_the_entire_opaque_approach_after_simplification() {
    let path = [
        PathCommand::MoveTo(CanvasPoint::default()),
        PathCommand::LineTo(CanvasPoint::new(100., 0.)),
    ];
    let gap = EdgeCrossingGap::new(CanvasPoint::new(50., 0.), 0.5, 10.);
    let mut walk = jellyflow::StrokeWalkScratch::default();
    let interval = prepare_edge_stroke_into(
        &path,
        ViewportTransform::default(),
        &[gap],
        &[],
        jellyflow::EdgeStrokePrepareOptions::new(4.).with_cap(StrokeCap::Butt),
        &mut walk,
    )
    .unwrap()
    .interval;
    let (mut fades, mut stops) = (Vec::new(), Vec::new());
    prepare_halo_fades(true, &mut walk.gaps, &mut fades, &mut stops);
    assert_eq!(stops, [45., 47.25, 52.75, 55.]);
    let ink = Hsla::from(crate::backend::rgb(0x3266cc));
    let mut bands = Vec::new();
    walk_visible_stroke_runs_with_scratch(
        &walk.screen_segments,
        interval.shaft.clone(),
        ViewRect::new(ViewPoint::new(-10., -10.), ViewSize::new(120., 20.)),
        &[],
        &walk.gaps,
        None,
        0.,
        MAX_VISIBLE_DASHES,
        &mut walk.intervals,
        &mut walk.run,
        |run| {
            solve_ribbon_sections_with_stops(
                run,
                [StrokeCap::Butt; 2],
                &stops,
                |_| 2.,
                |sections| {
                    gradient_bands_with_fades(
                        &mut Default::default(),
                        1.,
                        sections,
                        &interval,
                        (ink, ink),
                        &fades,
                        |outline, _, from, to, _| {
                            let x = outline.iter().map(|p| p.x);
                            bands.push((
                                x.clone().fold(f32::INFINITY, f32::min),
                                x.fold(f32::NEG_INFINITY, f32::max),
                                from.color.a,
                                to.color.a,
                            ));
                        },
                    );
                },
                &mut RibbonScratch::default(),
            );
        },
    );
    // Both endpoints of each linear band determine every cross-section in it.
    assert_eq!(
        bands,
        [
            (0., 45., 1., 1.),
            (45., 47.25, 1., 0.),
            (52.75, 55., 0., 1.),
            (55., 100., 1., 1.)
        ]
    );
}

#[test]
fn bridge_starts_on_the_correct_arm_even_when_move_to_reuses_the_endpoint() {
    let joint = CanvasPoint::new(50., 0.);
    let path = [
        PathCommand::MoveTo(CanvasPoint::default()),
        PathCommand::LineTo(joint),
        PathCommand::MoveTo(joint),
        PathCommand::LineTo(CanvasPoint::new(50., 50.)),
    ];
    let mut out = Vec::new();
    let gap = EdgeCrossingGap::new(CanvasPoint::new(50., 2.), 0.52, 10.);
    bridge_commands(
        &path,
        ViewportTransform::default(),
        &[gap],
        &mut Default::default(),
        &mut out,
    );
    assert_eq!(out[..3], path[..3]);
    assert!(
        matches!(out[4], PathCommand::CubicTo { to, .. } if to.x == 50. && (to.y - 7.).abs() < 0.001)
    );
}
