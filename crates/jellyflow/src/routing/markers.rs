use crate::geometry::ViewPoint;
use crate::model::EdgeMarkerKind;

/// Shared screen-space dimensions and shaft-trim offsets for an [`EdgeMarkerKind`].
///
/// Keeping these metrics in the renderer-agnostic core guarantees that every adapter
/// (`jellyflow-gpui`, `jellyflow-gpui-kit`, `jellyflow-egui`, and custom renderers) paints
/// identical, zoom-aware, unclipped endpoint markers without drifting out of sync.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
#[non_exhaustive]
pub struct MarkerMetrics {
    /// Effective screen-space scale factor (`zoom.sqrt().clamp(0.75, 1.35) * marker_scale`).
    pub scale: f32,
    /// Axial distance from `tip` to the rear of a directional marker.
    /// For `CrowFoot`, the rear is the junction of the three tines.
    pub length_px: f32,
    /// Half-width / wing span perpendicular to the marker axis.
    pub wing_px: f32,
    /// Circle radius for `Circle` and `CircleOpen`.
    pub radius_px: f32,
    /// Arc-length distance back from `tip` used to align directional markers symmetrically
    /// around the incoming shaft (`direction = normalize(tip - point_at_chord)`).
    pub chord_length_px: f32,
    /// Distance to trim the painted shaft inward from `tip` so strokes meet markers
    /// cleanly without protruding through sharp tips or hollow interiors.
    pub shaft_trim_px: f32,
    /// Inward offset from `tip` to the center of border-tangent shapes (`Circle`, `CircleOpen`,
    /// `Bar`) so foreground cards never slice markers in half.
    /// For `CrowFoot`, the inset locates the outer end of the middle tine.
    pub center_inset_px: f32,
}

impl MarkerMetrics {
    /// Returns whether this marker produces visible geometry.
    #[must_use]
    pub const fn is_visible(self) -> bool {
        self.scale > 0.0
            && self.scale.is_finite()
            && self.length_px.is_finite()
            && self.wing_px.is_finite()
            && self.radius_px.is_finite()
            && self.chord_length_px.is_finite()
            && self.shaft_trim_px.is_finite()
            && self.center_inset_px.is_finite()
    }
}

/// Resolved endpoint marker pose in screen-space coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct MarkerPose {
    /// Exact border contact / apex point in screen coordinates.
    pub tip: ViewPoint,
    /// Unit outward direction pointing along the arc-length chord toward `tip`.
    pub direction: ViewPoint,
    /// Resolved marker metrics for painting and shaft trimming.
    pub metrics: MarkerMetrics,
}

impl MarkerPose {
    /// Constructs a resolved marker pose with a unit outward direction.
    #[must_use]
    pub const fn new(tip: ViewPoint, direction: ViewPoint, metrics: MarkerMetrics) -> Self {
        Self {
            tip,
            direction,
            metrics,
        }
    }

    /// Center point inset from `tip` along `-direction` by `metrics.center_inset_px`.
    #[must_use]
    pub fn inset_center(self) -> ViewPoint {
        ViewPoint::new(
            self.tip.x - self.direction.x * self.metrics.center_inset_px,
            self.tip.y - self.direction.y * self.metrics.center_inset_px,
        )
    }
}

/// Computes canonical screen-space metrics for `kind` at viewport `zoom` and `marker_scale`.
#[must_use]
pub fn marker_metrics(kind: EdgeMarkerKind, zoom: f32, marker_scale: f32) -> MarkerMetrics {
    if kind == EdgeMarkerKind::None
        || !zoom.is_finite()
        || zoom <= 0.0
        || !marker_scale.is_finite()
        || marker_scale <= 0.0
    {
        return MarkerMetrics::default();
    }
    let scale = zoom.sqrt().clamp(0.75, 1.35) * marker_scale;
    if !scale.is_finite() || scale <= 0.0 {
        return MarkerMetrics::default();
    }
    let metrics = match kind {
        EdgeMarkerKind::None => MarkerMetrics::default(),
        EdgeMarkerKind::Arrow => MarkerMetrics {
            scale,
            length_px: 9.5 * scale,
            wing_px: 4.5 * scale,
            radius_px: 0.0,
            chord_length_px: 9.5 * scale,
            shaft_trim_px: 1.5 * scale,
            center_inset_px: 0.0,
        },
        EdgeMarkerKind::ArrowClosed => MarkerMetrics {
            scale,
            length_px: 9.5 * scale,
            wing_px: 4.5 * scale,
            radius_px: 0.0,
            chord_length_px: 9.5 * scale,
            shaft_trim_px: 6.8 * scale,
            center_inset_px: 0.0,
        },
        EdgeMarkerKind::Circle => MarkerMetrics {
            scale,
            length_px: 0.0,
            wing_px: 0.0,
            radius_px: 3.8 * scale,
            chord_length_px: 3.8 * scale,
            shaft_trim_px: 3.8 * scale,
            center_inset_px: 3.8 * scale,
        },
        EdgeMarkerKind::CircleOpen => MarkerMetrics {
            scale,
            length_px: 0.0,
            wing_px: 0.0,
            radius_px: 3.8 * scale,
            chord_length_px: 7.6 * scale,
            shaft_trim_px: 7.2 * scale,
            center_inset_px: 3.8 * scale,
        },
        EdgeMarkerKind::Diamond => MarkerMetrics {
            scale,
            length_px: 11.5 * scale,
            wing_px: 4.0 * scale,
            radius_px: 0.0,
            chord_length_px: 11.5 * scale,
            shaft_trim_px: 6.0 * scale,
            center_inset_px: 0.0,
        },
        EdgeMarkerKind::DiamondOpen => MarkerMetrics {
            scale,
            length_px: 11.5 * scale,
            wing_px: 4.0 * scale,
            radius_px: 0.0,
            chord_length_px: 11.5 * scale,
            shaft_trim_px: 11.0 * scale,
            center_inset_px: 0.0,
        },
        EdgeMarkerKind::Bar => MarkerMetrics {
            scale,
            length_px: 0.0,
            wing_px: 5.2 * scale,
            radius_px: 0.0,
            chord_length_px: 0.0,
            shaft_trim_px: 1.5 * scale,
            center_inset_px: 1.5 * scale,
        },
        EdgeMarkerKind::CrowFoot => {
            let length_px = 10.0 * scale;
            MarkerMetrics {
                scale,
                length_px,
                wing_px: 4.0 * scale,
                radius_px: 0.0,
                chord_length_px: length_px,
                shaft_trim_px: length_px,
                center_inset_px: 2.0 * scale,
            }
        }
    };
    if metrics.is_visible() {
        metrics
    } else {
        MarkerMetrics::default()
    }
}

/// Paint operations for a canonical marker. A background mask is followed by a foreground outline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkerFillMode {
    Fill,
    Stroke,
    BackgroundMask,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MarkerShapeOptions {
    /// Fill open circles and diamonds with the canvas background before stroking.
    pub background_mask: bool,
    pub cap: crate::StrokeCap,
}
impl Default for MarkerShapeOptions {
    fn default() -> Self {
        Self {
            background_mask: true,
            cap: crate::StrokeCap::Round,
        }
    }
}

/// Ordered path vertices, independent tine segments, or a circle with an inset outline.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MarkerGeometry {
    Bar([ViewPoint; 2]),
    Arrow([ViewPoint; 3]),
    Triangle([ViewPoint; 3]),
    Diamond([ViewPoint; 4]),
    CrowFoot([[ViewPoint; 2]; 3]),
    /// The outer radius includes all of the outline. Centered-stroke backends use
    /// stroke_radius_px = outer_radius_px - stroke_width_px / 2.
    Circle {
        center: ViewPoint,
        outer_radius_px: f32,
        stroke_radius_px: f32,
    },
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MarkerShape {
    pub geometry: MarkerGeometry,
    pub fill_mode: MarkerFillMode,
    pub stroke_width_px: f32,
    pub cap: crate::StrokeCap,
    pub cull_bounds: crate::ViewRect,
}

/// Resolve one marker with round joins. Culling includes square cap extensions.
pub fn resolve_marker_shape(
    kind: EdgeMarkerKind,
    pose: MarkerPose,
    stroke_width_px: f32,
    options: MarkerShapeOptions,
) -> Option<MarkerShape> {
    use EdgeMarkerKind as K;
    use MarkerFillMode as F;
    use MarkerGeometry as G;
    let m = pose.metrics;
    if !m.is_visible() || !pose.tip.is_finite() {
        return None;
    }
    let u = normalize_view_dir(pose.direction.x.into(), pose.direction.y.into())?;
    let tip = pose.tip;
    let at = |d: f32, w: f32| ViewPoint::new(tip.x - u.x * d - u.y * w, tip.y - u.y * d + u.x * w);
    let w = m.wing_px;
    let d = m.length_px;
    let inset = m.center_inset_px;
    let center = at(inset, 0.);
    let back = at(d, 0.);
    let stroke = crate::resolve_marker_stroke_width(kind, m, stroke_width_px);
    let fill_mode = match kind {
        K::None => return None,
        K::ArrowClosed | K::Circle | K::Diamond => F::Fill,
        K::CircleOpen | K::DiamondOpen if options.background_mask => F::BackgroundMask,
        _ => F::Stroke,
    };
    let geometry = match kind {
        K::None => return None,
        K::Arrow => G::Arrow([at(d, w), tip, at(d, -w)]),
        K::ArrowClosed => G::Triangle([tip, at(d, w), at(d, -w)]),
        K::Circle | K::CircleOpen => {
            if m.radius_px <= stroke * 0.5 {
                return None;
            }
            G::Circle {
                center,
                outer_radius_px: m.radius_px,
                stroke_radius_px: m.radius_px - stroke * 0.5,
            }
        }
        K::Diamond | K::DiamondOpen => G::Diamond([tip, at(d * 0.5, w), back, at(d * 0.5, -w)]),
        K::Bar => G::Bar([at(inset, w), at(inset, -w)]),
        K::CrowFoot => G::CrowFoot([at(inset, w), center, at(inset, -w)].map(|end| [back, end])),
    };
    let (points, pad): (&[ViewPoint], f32) = match &geometry {
        G::Bar(p) => (p, stroke),
        G::Arrow(p) | G::Triangle(p) => (p, stroke),
        G::Diamond(p) => (p, stroke),
        G::CrowFoot(p) => (p.as_flattened(), stroke),
        G::Circle {
            center,
            outer_radius_px,
            ..
        } => (std::slice::from_ref(center), *outer_radius_px),
    };
    let mut min = points[0];
    let mut max = min;
    for p in points {
        if !p.is_finite() {
            return None;
        }
        min.x = min.x.min(p.x);
        min.y = min.y.min(p.y);
        max.x = max.x.max(p.x);
        max.y = max.y.max(p.y);
    }
    let origin = ViewPoint::new(min.x - pad, min.y - pad);
    let cull_bounds = crate::ViewRect::new(
        origin,
        crate::ViewSize::new(max.x + pad - origin.x, max.y + pad - origin.y),
    );
    cull_bounds.is_positive_finite().then_some(MarkerShape {
        geometry,
        fill_mode,
        stroke_width_px: stroke,
        cap: options.cap,
        cull_bounds,
    })
}

#[cfg(test)]
fn polyline_point_and_tangent_at(
    segments: &[(ViewPoint, ViewPoint, f64)],
    dist: f64,
) -> Option<(ViewPoint, ViewPoint)> {
    polyline_sample_with_index(segments, dist, false).map(|(pt, tan, _)| (pt, tan))
}

fn polyline_sample_with_index(
    segments: &[(ViewPoint, ViewPoint, f64)],
    dist: f64,
    from_start: bool,
) -> Option<(ViewPoint, ViewPoint, usize)> {
    let mut remaining = dist.max(0.0);
    for (idx, &(a, b, len)) in segments.iter().enumerate() {
        if len == 0.0 || a == b {
            continue;
        }
        let in_segment = if from_start {
            remaining < len
        } else {
            remaining <= len
        };
        if in_segment {
            let t = (remaining / len).clamp(0.0, 1.0);
            let x = (1.0 - t) * f64::from(a.x) + t * f64::from(b.x);
            let y = (1.0 - t) * f64::from(a.y) + t * f64::from(b.y);
            let pt = ViewPoint::new(x as f32, y as f32);
            let tan = ViewPoint::new(b.x - a.x, b.y - a.y);
            return (pt.is_finite() && tan.is_finite()).then_some((pt, tan, idx));
        }
        remaining -= len;
    }
    segments
        .iter()
        .enumerate()
        .rfind(|(_, (a, b, len))| a != b && *len > 0.0)
        .and_then(|(idx, &(a, b, _))| {
            let tan = ViewPoint::new(b.x - a.x, b.y - a.y);
            (b.is_finite() && tan.is_finite()).then_some((b, tan, idx))
        })
}

/// Walks back from `tip` along `segments` up to `chord` screen pixels, stopping before any sharp
/// corner (`> ~41°` adjacent turn or `> 45°` cumulative turn from `tip_dir`) so arrowheads on
/// short orthogonal / `SmoothStep` / Shoal stubs never tilt diagonally around 90° elbows.
fn walk_corner_safe_chord_back(
    segments: &[(ViewPoint, ViewPoint, f64)],
    tip_idx: usize,
    tip: ViewPoint,
    tip_dir: ViewPoint,
    chord: f64,
    from_start: bool,
) -> Option<ViewPoint> {
    if chord <= 1e-3 {
        return None;
    }
    // Direction pointing FROM tip BACK into the shaft (opposite of marker `tip_dir`).
    let init_back = ViewPoint::new(-tip_dir.x, -tip_dir.y);
    let mut prev_back = init_back;
    let mut remaining = chord;
    let mut current = tip;
    let mut moved = 0.0_f64;

    if from_start {
        for &(a, b, len) in &segments[tip_idx..] {
            if len <= 1e-6 || a == b {
                continue;
            }
            let seg_dir = normalize_view_dir(
                f64::from(b.x) - f64::from(a.x),
                f64::from(b.y) - f64::from(a.y),
            )?;
            if moved > 1e-3 {
                let adj_dot = f64::from(prev_back.x) * f64::from(seg_dir.x)
                    + f64::from(prev_back.y) * f64::from(seg_dir.y);
                let cum_dot = f64::from(init_back.x) * f64::from(seg_dir.x)
                    + f64::from(init_back.y) * f64::from(seg_dir.y);
                if adj_dot < 0.75 || cum_dot < 0.707 {
                    break;
                }
            }
            let avail = (f64::from(b.x) - f64::from(current.x))
                .hypot(f64::from(b.y) - f64::from(current.y));
            if avail <= 1e-6 {
                prev_back = seg_dir;
                continue;
            }
            if remaining <= avail {
                let t = (remaining / avail).clamp(0.0, 1.0);
                current = ViewPoint::new(
                    (f64::from(current.x) + t * (f64::from(b.x) - f64::from(current.x))) as f32,
                    (f64::from(current.y) + t * (f64::from(b.y) - f64::from(current.y))) as f32,
                );
                moved += remaining;
                break;
            }
            current = b;
            remaining -= avail;
            moved += avail;
            prev_back = seg_dir;
        }
    } else {
        for &(a, b, len) in segments[..=tip_idx].iter().rev() {
            if len <= 1e-6 || a == b {
                continue;
            }
            // Moving backward from `b` toward `a`.
            let seg_dir = normalize_view_dir(
                f64::from(a.x) - f64::from(b.x),
                f64::from(a.y) - f64::from(b.y),
            )?;
            if moved > 1e-3 {
                let adj_dot = f64::from(prev_back.x) * f64::from(seg_dir.x)
                    + f64::from(prev_back.y) * f64::from(seg_dir.y);
                let cum_dot = f64::from(init_back.x) * f64::from(seg_dir.x)
                    + f64::from(init_back.y) * f64::from(seg_dir.y);
                if adj_dot < 0.75 || cum_dot < 0.707 {
                    break;
                }
            }
            let avail = (f64::from(a.x) - f64::from(current.x))
                .hypot(f64::from(a.y) - f64::from(current.y));
            if avail <= 1e-6 {
                prev_back = seg_dir;
                continue;
            }
            if remaining <= avail {
                let t = (remaining / avail).clamp(0.0, 1.0);
                current = ViewPoint::new(
                    (f64::from(current.x) + t * (f64::from(a.x) - f64::from(current.x))) as f32,
                    (f64::from(current.y) + t * (f64::from(a.y) - f64::from(current.y))) as f32,
                );
                moved += remaining;
                break;
            }
            current = a;
            remaining -= avail;
            moved += avail;
            prev_back = seg_dir;
        }
    }
    (moved > 1e-3 && current.is_finite()).then_some(current)
}

fn normalize_view_dir(dx: f64, dy: f64) -> Option<ViewPoint> {
    let len = dx.hypot(dy);
    if !len.is_finite() || len <= 1e-6 {
        return None;
    }
    let dir = ViewPoint::new((dx / len) as f32, (dy / len) as f32);
    dir.is_finite().then_some(dir)
}

/// Samples a screen-space marker tip at `tip_dist` within `[span_start, span_end]` and aligns
/// its axis along the arc-length chord back into the curve (`metrics.chord_length_px`).
///
/// Using the chord from `tip` to `point_at_chord` keeps curved arrowheads symmetrically straddling
/// tight S-curves and arcs instead of letting one wing overlap the bent shaft, while halting before
/// sharp orthogonal corners (`> 45°`) so right-angle stubs stay strictly axial.
#[must_use]
pub fn sample_polyline_marker_pose(
    segments: &[(ViewPoint, ViewPoint, f64)],
    span_start: f64,
    span_end: f64,
    tip_dist: f64,
    from_start: bool,
    metrics: MarkerMetrics,
) -> Option<MarkerPose> {
    sample_polyline_marker_pose_with_tangent(
        segments, span_start, span_end, tip_dist, from_start, metrics, None,
    )
}

/// Like [`sample_polyline_marker_pose`], optionally supplying the path's exact analytic
/// source-to-target endpoint tangent so zero-chord border markers (such as [`EdgeMarkerKind::Bar`])
/// stay strictly aligned with card borders instead of tilting with coarse flattened polyline chords.
#[must_use]
pub fn sample_polyline_marker_pose_with_tangent(
    segments: &[(ViewPoint, ViewPoint, f64)],
    span_start: f64,
    span_end: f64,
    tip_dist: f64,
    from_start: bool,
    metrics: MarkerMetrics,
    endpoint_tangent: Option<ViewPoint>,
) -> Option<MarkerPose> {
    sample_polyline_marker_pose_inner(
        segments,
        span_start,
        span_end,
        tip_dist,
        from_start,
        metrics,
        endpoint_tangent,
        false,
    )
}

#[allow(clippy::too_many_arguments)]
fn sample_polyline_marker_pose_inner(
    segments: &[(ViewPoint, ViewPoint, f64)],
    span_start: f64,
    span_end: f64,
    tip_dist: f64,
    from_start: bool,
    metrics: MarkerMetrics,
    analytic_tangent: Option<ViewPoint>,
    exact_at_tip: bool,
) -> Option<MarkerPose> {
    if !metrics.is_visible()
        || !span_start.is_finite()
        || !span_end.is_finite()
        || !tip_dist.is_finite()
        || span_start >= span_end
        || segments
            .iter()
            .any(|(a, b, len)| !len.is_finite() || *len < 0. || !a.is_finite() || !b.is_finite())
    {
        return None;
    }
    let tip_dist = tip_dist.clamp(span_start, span_end);
    let (tip, seg_tan, tip_idx) = polyline_sample_with_index(segments, tip_dist, from_start)?;
    let seg_dir = if from_start {
        normalize_view_dir(-f64::from(seg_tan.x), -f64::from(seg_tan.y))
    } else {
        normalize_view_dir(f64::from(seg_tan.x), f64::from(seg_tan.y))
    };
    let analytic = analytic_tangent.filter(|t| t.is_finite()).and_then(|t| {
        if from_start {
            normalize_view_dir(-f64::from(t.x), -f64::from(t.y))
        } else {
            normalize_view_dir(f64::from(t.x), f64::from(t.y))
        }
    });
    let chord = f64::from(metrics.chord_length_px.max(0.0));
    let avail_span = if from_start {
        (span_end - tip_dist).max(0.0)
    } else {
        (tip_dist - span_start).max(0.0)
    };
    let effective_chord = chord.min(avail_span);
    let total_len: f64 = segments.iter().map(|(_, _, len)| *len).sum();
    let near_endpoint = if from_start {
        tip_dist <= f64::from(metrics.center_inset_px) + 2.5
    } else {
        tip_dist >= total_len - f64::from(metrics.center_inset_px) - 2.5
    };
    let direction = if effective_chord > 1e-3 {
        let tip_dir = if exact_at_tip {
            analytic.or(seg_dir)?
        } else {
            seg_dir?
        };
        walk_corner_safe_chord_back(segments, tip_idx, tip, tip_dir, effective_chord, from_start)
            .and_then(|back| {
                normalize_view_dir(
                    f64::from(tip.x) - f64::from(back.x),
                    f64::from(tip.y) - f64::from(back.y),
                )
            })
            .unwrap_or(tip_dir)
    } else if exact_at_tip || near_endpoint {
        analytic.or(seg_dir)?
    } else {
        seg_dir?
    };
    Some(MarkerPose {
        tip,
        direction,
        metrics,
    })
}

fn commands_tangent_at_screen_distance(
    commands: &[crate::PathCommand],
    zoom: f32,
    distance_px: f64,
    from_start: bool,
) -> Option<ViewPoint> {
    if !zoom.is_finite() || zoom <= 0.0 || !distance_px.is_finite() || distance_px < 0.0 {
        return None;
    }
    let mut remaining = distance_px;
    let mut fallback: Option<ViewPoint> = None;
    let mut eval_segment = |from: crate::CanvasPoint,
                            cmd: crate::PathCommand|
     -> Option<ViewPoint> {
        match cmd {
            crate::PathCommand::MoveTo(_) => None,
            crate::PathCommand::LineTo(to) => {
                let len = (f64::from(to.x) - f64::from(from.x))
                    .hypot(f64::from(to.y) - f64::from(from.y))
                    * f64::from(zoom);
                if !len.is_finite() || len <= 0.0 {
                    return None;
                }
                let tangent = super::unit_tangent(from, to).map(|t| ViewPoint::new(t.x, t.y));
                if remaining < len {
                    tangent
                } else {
                    if tangent.is_some() {
                        fallback = tangent;
                    }
                    remaining -= len;
                    None
                }
            }
            crate::PathCommand::CubicTo { .. } => {
                let viewport =
                    crate::ViewportTransform::new(crate::CanvasPoint::new(-from.x, -from.y), zoom)?;
                let measured =
                    crate::ScreenCubic::project(viewport, &[crate::PathCommand::MoveTo(from), cmd])
                        .and_then(crate::ScreenCubic::measure)?;
                let len = measured.length();
                if remaining < len {
                    let local_d = if from_start {
                        remaining
                    } else {
                        (len - remaining).max(0.0)
                    };
                    measured.unit_tangent_at_distance(local_d, from_start)
                } else {
                    let end_d = if from_start { len } else { 0.0 };
                    if let Some(tangent) = measured.unit_tangent_at_distance(end_d, from_start) {
                        fallback = Some(tangent);
                    }
                    remaining -= len;
                    None
                }
            }
        }
    };
    if from_start {
        for pair in commands.windows(2) {
            let from = super::command_endpoint(&pair[0]);
            if let Some(t) = eval_segment(from, pair[1]) {
                return Some(t);
            }
        }
    } else {
        for pair in commands.windows(2).rev() {
            let from = super::command_endpoint(&pair[0]);
            if let Some(t) = eval_segment(from, pair[1]) {
                return Some(t);
            }
        }
    }
    fallback
}

/// Resolves source and target screen-space (or world-space at `zoom = 1.0`) marker poses for
/// both native single-cubic and flattened polyline paths.
///
/// When `cubic` is supplied, uses exact de Casteljau arc-length inversion and chord alignment.
/// Otherwise samples `segments` while computing the exact analytic curve tangent at each
/// backed-off tip distance (`endpoint_backoffs_px = (source_backoff_px, target_backoff_px)`)
/// instead of blindly reusing raw `t = 0.0` / `t = 1.0` endpoint tangents.
#[must_use]
pub fn resolve_edge_marker_poses(
    commands: &[crate::PathCommand],
    segments: &[(ViewPoint, ViewPoint, f64)],
    interval: &crate::EdgeStrokeInterval,
    cubic: Option<&crate::MeasuredScreenCubic>,
    zoom: f32,
    endpoint_backoffs_px: (f32, f32),
) -> [Option<MarkerPose>; 2] {
    if let Some(curve) = cubic {
        return [
            curve.marker_pose(interval, true),
            curve.marker_pose(interval, false),
        ];
    }
    if !interval.source_metrics.is_visible() && !interval.target_metrics.is_visible() {
        return [None, None];
    }
    let poly_len: f64 = segments.iter().map(|(_, _, len)| *len).sum();
    if !poly_len.is_finite() || poly_len <= 0.0 {
        return [None, None];
    }
    let src_from_start = interval.source_tip_px.max(0.0);
    let dst_from_end = (interval.path.end - interval.target_tip_px).max(0.0);
    let span_start = src_from_start.clamp(0.0, poly_len);
    let span_end = (poly_len - dst_from_end).clamp(span_start, poly_len);
    if span_start >= span_end {
        return [None, None];
    }
    let (src_backoff_arg, dst_backoff_arg) = endpoint_backoffs_px;
    let resolve_end = |from_start: bool,
                       tip_dist: f64,
                       metrics: MarkerMetrics,
                       dist_from_end: f64,
                       backoff_arg: f32|
     -> Option<MarkerPose> {
        if !metrics.is_visible() {
            return None;
        }
        let explicit_backoff = if backoff_arg.is_finite() && backoff_arg > 0.0 {
            f64::from(backoff_arg)
        } else {
            0.0
        };
        let effective_backoff = dist_from_end.max(explicit_backoff);
        let tangent = if effective_backoff > 1e-6 {
            commands_tangent_at_screen_distance(commands, zoom, effective_backoff, from_start)
        } else if from_start {
            super::commands_source_tangent(commands).map(|t| ViewPoint::new(t.x, t.y))
        } else {
            super::commands_target_tangent(commands).map(|t| ViewPoint::new(t.x, t.y))
        };
        sample_polyline_marker_pose_inner(
            segments, span_start, span_end, tip_dist, from_start, metrics, tangent, true,
        )
    };
    [
        resolve_end(
            true,
            span_start,
            interval.source_metrics,
            src_from_start,
            src_backoff_arg,
        ),
        resolve_end(
            false,
            span_end,
            interval.target_metrics,
            dst_from_end,
            dst_backoff_arg,
        ),
    ]
}

#[cfg(test)]
mod marker_tests {
    use super::*;
    use crate::geometry::CanvasPoint;
    use crate::model::HandlePosition;
    use crate::routing::{
        EdgeEndpointPosition, EdgeFlattenOptions, bezier_edge_path, flatten_edge_path,
    };

    #[test]
    fn curved_bezier_arrowhead_wings_straddle_shaft_symmetrically() {
        // Tight vertical-entry S-curve matching hub -> satellite cards in knowledge graphs.
        let path = bezier_edge_path(
            EdgeEndpointPosition {
                point: CanvasPoint::new(210.0, 160.0),
                position: HandlePosition::Top,
            },
            EdgeEndpointPosition {
                point: CanvasPoint::new(117.0, 113.0),
                position: HandlePosition::Bottom,
            },
            0.25,
        )
        .unwrap();
        let flat = flatten_edge_path(&path, EdgeFlattenOptions::new(0.1)).unwrap();
        let mut segments = Vec::new();
        let mut total = 0.0;
        for seg in flat.segments {
            let a = ViewPoint::new(seg.from.x, seg.from.y);
            let b = ViewPoint::new(seg.to.x, seg.to.y);
            let len = (f64::from(b.x) - f64::from(a.x)).hypot(f64::from(b.y) - f64::from(a.y));
            if len > 1e-4 {
                segments.push((a, b, len));
                total += len;
            }
        }
        let metrics = marker_metrics(EdgeMarkerKind::ArrowClosed, 1.0, 1.0);
        let pose =
            sample_polyline_marker_pose(&segments, 0.0, total, total, false, metrics).unwrap();
        // The curve point `length_px` back in arc length must lie directly on the arrowhead
        // centerline (zero perpendicular offset) and within sub-pixel chord shortening.
        let (curve_base, _) =
            polyline_point_and_tangent_at(&segments, total - f64::from(metrics.length_px)).unwrap();
        let to_base_x = pose.tip.x - curve_base.x;
        let to_base_y = pose.tip.y - curve_base.y;
        let perp_err = (to_base_x * pose.direction.y - to_base_y * pose.direction.x).abs();
        assert!(
            perp_err < 1e-3,
            "arrowhead centerline drifted {perp_err}px perpendicularly from curved shaft"
        );
        let arrow_base = ViewPoint::new(
            pose.tip.x - pose.direction.x * metrics.length_px,
            pose.tip.y - pose.direction.y * metrics.length_px,
        );
        let chord_err = (arrow_base.x - curve_base.x).hypot(arrow_base.y - curve_base.y);
        assert!(chord_err < 0.5, "arrowhead base chord error {chord_err}px");
        // Chord must tilt noticeably toward the incoming curve rather than staying pure (0, -1).
        assert!(
            pose.direction.x.abs() > 0.1,
            "expected chord orientation to tilt with tight S-curve, got {:?}",
            pose.direction
        );
    }

    #[test]
    fn circle_and_bar_markers_inset_outside_card_border_and_scale_with_zoom() {
        for kind in [EdgeMarkerKind::Circle, EdgeMarkerKind::CircleOpen] {
            let m = marker_metrics(kind, 1.0, 1.0);
            assert!((m.center_inset_px - m.radius_px).abs() < 1e-4);
            assert!(m.shaft_trim_px >= m.radius_px);
        }
        let bar = marker_metrics(EdgeMarkerKind::Bar, 1.0, 1.0);
        assert!(bar.center_inset_px > 0.0);
        let zoomed_out = marker_metrics(EdgeMarkerKind::ArrowClosed, 0.25, 1.0);
        let zoomed_in = marker_metrics(EdgeMarkerKind::ArrowClosed, 2.0, 1.0);
        assert!(zoomed_out.scale < 1.0 && zoomed_out.scale >= 0.75);
        assert!(zoomed_in.scale > 1.0 && zoomed_in.scale <= 1.35);
    }

    #[test]
    fn bar_marker_uses_analytic_endpoint_tangent_for_parallel_border_alignment() {
        let path = bezier_edge_path(
            EdgeEndpointPosition {
                point: CanvasPoint::new(0.0, 0.0),
                position: HandlePosition::Right,
            },
            EdgeEndpointPosition {
                point: CanvasPoint::new(102.0, -42.4),
                position: HandlePosition::Left,
            },
            0.48,
        )
        .unwrap();
        let flat = flatten_edge_path(&path, EdgeFlattenOptions::new(0.25)).unwrap();
        let mut segments = Vec::new();
        let mut total = 0.0;
        for seg in flat.segments {
            let a = ViewPoint::new(seg.from.x, seg.from.y);
            let b = ViewPoint::new(seg.to.x, seg.to.y);
            let len = (f64::from(b.x) - f64::from(a.x)).hypot(f64::from(b.y) - f64::from(a.y));
            if len > 1e-4 {
                segments.push((a, b, len));
                total += len;
            }
        }
        let metrics = marker_metrics(EdgeMarkerKind::Bar, 1.0, 1.35);
        let target_tan = path.target_tangent().map(|t| ViewPoint::new(t.x, t.y));
        let pose = sample_polyline_marker_pose_with_tangent(
            &segments,
            0.0,
            total,
            total - f64::from(metrics.center_inset_px),
            false,
            metrics,
            target_tan,
        )
        .unwrap();
        assert!(
            pose.direction.x > 0.9999 && pose.direction.y.abs() < 1e-4,
            "expected strictly horizontal arrival direction for vertical Bar, got {:?}",
            pose.direction
        );
    }

    #[test]
    fn orthogonal_short_stub_markers_stay_axial_instead_of_tilting_around_corner() {
        // 90-degree corner with a short 5px final horizontal stub (shorter than 11.5px Diamond chord).
        let segments = vec![
            (ViewPoint::new(0.0, 0.0), ViewPoint::new(0.0, 40.0), 40.0),
            (ViewPoint::new(0.0, 40.0), ViewPoint::new(5.0, 40.0), 5.0),
        ];
        let metrics = marker_metrics(EdgeMarkerKind::Diamond, 1.0, 1.0);
        let pose = sample_polyline_marker_pose(&segments, 0.0, 45.0, 45.0, false, metrics).unwrap();
        assert!(
            (pose.direction.x - 1.0).abs() < 1e-4 && pose.direction.y.abs() < 1e-4,
            "short orthogonal stub marker tilted around 90° corner: {:?}",
            pose.direction
        );
    }

    #[test]
    fn backed_off_l_corner_markers_pick_the_live_shaft_segment_at_exact_vertex() {
        let commands = [
            crate::PathCommand::MoveTo(CanvasPoint::new(0.0, 0.0)),
            crate::PathCommand::LineTo(CanvasPoint::new(0.0, 40.0)),
            crate::PathCommand::LineTo(CanvasPoint::new(5.0, 40.0)),
        ];
        let segments = vec![
            (ViewPoint::new(0.0, 0.0), ViewPoint::new(0.0, 40.0), 40.0),
            (ViewPoint::new(0.0, 40.0), ViewPoint::new(5.0, 40.0), 5.0),
        ];
        // Target backoff 5.0 lands exactly on vertex (0, 40): incoming live shaft is (0,0)->(0,40) (+y).
        let target_tan = commands_tangent_at_screen_distance(&commands, 1.0, 5.0, false).unwrap();
        assert!(
            target_tan.x.abs() < 1e-4 && (target_tan.y - 1.0).abs() < 1e-4,
            "target backoff 5.0 picked backed-off stub instead of incoming shaft: {target_tan:?}"
        );
        let bar = marker_metrics(EdgeMarkerKind::Bar, 1.0, 1.0);
        let target_pose =
            sample_polyline_marker_pose(&segments, 0.0, 40.0, 40.0, false, bar).unwrap();
        assert!(
            target_pose.direction.x.abs() < 1e-4 && (target_pose.direction.y - 1.0).abs() < 1e-4,
            "target pose at exact elbow pointed wrong way: {:?}",
            target_pose.direction
        );

        // Source backoff 40.0 lands exactly on vertex (0, 40): outgoing live shaft is (0,40)->(5,40) (+x),
        // so outward source marker direction is (-1, 0).
        let source_tan = commands_tangent_at_screen_distance(&commands, 1.0, 40.0, true).unwrap();
        assert!(
            (source_tan.x - 1.0).abs() < 1e-4 && source_tan.y.abs() < 1e-4,
            "source backoff 40.0 picked backed-off leg instead of outgoing shaft: {source_tan:?}"
        );
        let source_pose =
            sample_polyline_marker_pose(&segments, 40.0, 45.0, 40.0, true, bar).unwrap();
        assert!(
            (source_pose.direction.x + 1.0).abs() < 1e-4 && source_pose.direction.y.abs() < 1e-4,
            "source pose at exact elbow pointed wrong way: {:?}",
            source_pose.direction
        );

        // Distance >= total length retains the last valid segment tangent as fallback.
        let fallback_start =
            commands_tangent_at_screen_distance(&commands, 1.0, 60.0, true).unwrap();
        assert!((fallback_start.x - 1.0).abs() < 1e-4 && fallback_start.y.abs() < 1e-4);
        let fallback_end =
            commands_tangent_at_screen_distance(&commands, 1.0, 60.0, false).unwrap();
        assert!(fallback_end.x.abs() < 1e-4 && (fallback_end.y - 1.0).abs() < 1e-4);
    }

    #[test]
    fn commands_tangent_uses_local_pan_for_far_cubics_and_shaft_side_at_cusps() {
        let origin_cmds = [
            crate::PathCommand::MoveTo(CanvasPoint::new(0.0, 0.0)),
            crate::PathCommand::CubicTo {
                control1: CanvasPoint::new(10.0, 10.0),
                control2: CanvasPoint::new(0.0, 10.0),
                to: CanvasPoint::new(10.0, 0.0),
            },
        ];
        let shift = CanvasPoint::new(1_000_000.0, -1_000_000.0);
        let far_cmds = [
            crate::PathCommand::MoveTo(shift),
            crate::PathCommand::CubicTo {
                control1: shift + CanvasPoint::new(10.0, 10.0),
                control2: shift + CanvasPoint::new(0.0, 10.0),
                to: shift + CanvasPoint::new(10.0, 0.0),
            },
        ];
        let local = commands_tangent_at_screen_distance(&origin_cmds, 1.0, 3.0, true).unwrap();
        let far = commands_tangent_at_screen_distance(&far_cmds, 1.0, 3.0, true).unwrap();
        assert!(
            (local.x - far.x).abs() < 1e-3 && (local.y - far.y).abs() < 1e-3,
            "far cubic tangent drifted: local={local:?} far={far:?}"
        );

        let measured = crate::ScreenCubic([
            ViewPoint::new(0.0, 0.0),
            ViewPoint::new(10.0, 10.0),
            ViewPoint::new(0.0, 10.0),
            ViewPoint::new(10.0, 0.0),
        ])
        .measure()
        .unwrap();
        let half = measured.length() * 0.5;
        let cusp_start =
            commands_tangent_at_screen_distance(&origin_cmds, 1.0, half, true).unwrap();
        let cusp_end = commands_tangent_at_screen_distance(&origin_cmds, 1.0, half, false).unwrap();
        assert!(
            cusp_start.y < -0.99,
            "expected -y for start cusp, got {cusp_start:?}"
        );
        assert!(
            cusp_end.y > 0.99,
            "expected +y for end cusp, got {cusp_end:?}"
        );
    }
}
