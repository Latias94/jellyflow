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
    /// Tip-to-base length for directional polygons (`Arrow`, `ArrowClosed`, `Diamond`, `DiamondOpen`).
    pub length_px: f32,
    /// Half-width / wing span perpendicular to the marker axis.
    pub wing_px: f32,
    /// Circle radius for `Circle` and `CircleOpen`.
    pub radius_px: f32,
    /// Arc-length distance back from `tip` used to align curved arrowheads symmetrically
    /// around the incoming shaft (`direction = normalize(tip - point_at_chord)`).
    pub chord_length_px: f32,
    /// Distance to trim the painted shaft inward from `tip` so strokes meet solid markers
    /// cleanly without protruding through sharp tips or hollow interiors.
    pub shaft_trim_px: f32,
    /// Inward offset from `tip` to the center of border-tangent shapes (`Circle`, `CircleOpen`,
    /// `Bar`) so foreground cards never slice markers in half.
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
    };
    if metrics.is_visible() {
        metrics
    } else {
        MarkerMetrics::default()
    }
}

fn polyline_point_and_tangent_at(
    segments: &[(ViewPoint, ViewPoint, f64)],
    dist: f64,
) -> Option<(ViewPoint, ViewPoint)> {
    let mut remaining = dist.max(0.0);
    for &(a, b, len) in segments {
        if len == 0.0 || a == b {
            continue;
        }
        if remaining <= len {
            let t = (remaining / len).clamp(0.0, 1.0);
            let x = (1.0 - t) * f64::from(a.x) + t * f64::from(b.x);
            let y = (1.0 - t) * f64::from(a.y) + t * f64::from(b.y);
            let pt = ViewPoint::new(x as f32, y as f32);
            let tan = ViewPoint::new(b.x - a.x, b.y - a.y);
            return (pt.is_finite() && tan.is_finite()).then_some((pt, tan));
        }
        remaining -= len;
    }
    segments
        .iter()
        .rfind(|(a, b, len)| a != b && *len > 0.0)
        .and_then(|&(a, b, _)| {
            let tan = ViewPoint::new(b.x - a.x, b.y - a.y);
            (b.is_finite() && tan.is_finite()).then_some((b, tan))
        })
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
/// tight S-curves and arcs instead of letting one wing overlap the bent shaft.
#[must_use]
pub fn sample_polyline_marker_pose(
    segments: &[(ViewPoint, ViewPoint, f64)],
    span_start: f64,
    span_end: f64,
    tip_dist: f64,
    from_start: bool,
    metrics: MarkerMetrics,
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
    let (tip, seg_tan) = polyline_point_and_tangent_at(segments, tip_dist)?;
    let fallback = if from_start {
        normalize_view_dir(-f64::from(seg_tan.x), -f64::from(seg_tan.y))
    } else {
        normalize_view_dir(f64::from(seg_tan.x), f64::from(seg_tan.y))
    };
    let chord = f64::from(metrics.chord_length_px.max(0.0));
    let chord_dist = if from_start {
        (tip_dist + chord).min(span_end)
    } else {
        (tip_dist - chord).max(span_start)
    };
    let has_chord = if from_start {
        chord_dist > tip_dist + 1e-3
    } else {
        tip_dist > chord_dist + 1e-3
    };
    let direction = if has_chord {
        polyline_point_and_tangent_at(segments, chord_dist)
            .and_then(|(back, _)| {
                normalize_view_dir(
                    f64::from(tip.x) - f64::from(back.x),
                    f64::from(tip.y) - f64::from(back.y),
                )
            })
            .or(fallback)?
    } else {
        fallback?
    };
    Some(MarkerPose {
        tip,
        direction,
        metrics,
    })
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
}
