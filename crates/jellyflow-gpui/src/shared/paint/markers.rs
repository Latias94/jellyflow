use super::{ScreenPoint, ScreenSegment, Wire, view_to_window};
use crate::StrokeCap;
use crate::backend::{Bounds, Hsla, PathBuilder, Window, fill, point, px, size};
use jellyflow::{
    EdgeMarkerKind, EdgePath, EdgeStrokeInterval, ViewPoint, resolve_marker_stroke_width,
    sample_polyline_marker_pose_with_tangent,
};

use super::stroke::stroke_builder;

impl Wire {
    pub(super) fn paint_markers(
        &self,
        origin: ScreenPoint,
        path: &EdgePath,
        segments: &[ScreenSegment],
        interval: &EdgeStrokeInterval,
        window: &mut Window,
    ) {
        let start = interval.source_tip_px;
        let end = interval.target_tip_px;
        self.paint_marker_poses(
            origin,
            |source| {
                let (distance, metrics, tangent) = if source {
                    (start, interval.source_metrics, path.source_tangent())
                } else {
                    (end, interval.target_metrics, path.target_tangent())
                };
                sample_polyline_marker_pose_with_tangent(
                    segments,
                    start,
                    end,
                    distance,
                    source,
                    metrics,
                    tangent.map(|t| ViewPoint::new(t.x, t.y)),
                )
            },
            window,
        );
    }

    pub(super) fn paint_marker_poses(
        &self,
        origin: ScreenPoint,
        pose: impl Fn(bool) -> Option<jellyflow::MarkerPose>,
        window: &mut Window,
    ) {
        let cap = self.style.cap;
        if let Some(pose) = pose(true) {
            paint_marker(
                origin,
                pose,
                MarkerPaint {
                    kind: self.source_marker,
                    color: self
                        .style
                        .source_marker_color
                        .or(self.style.marker_color)
                        .unwrap_or(self.color),
                    bg_fill: self.bg_fill,
                    stroke_width: self.width,
                    cap,
                },
                window,
            );
        }
        if let Some(pose) = pose(false) {
            paint_marker(
                origin,
                pose,
                MarkerPaint {
                    kind: self.target_marker,
                    color: self
                        .style
                        .target_marker_color
                        .or(self.style.marker_color)
                        .or(self.target)
                        .unwrap_or(self.color),
                    bg_fill: self.bg_fill,
                    stroke_width: self.end_width.unwrap_or(self.width),
                    cap,
                },
                window,
            );
        }
    }
}

struct MarkerPaint {
    kind: EdgeMarkerKind,
    color: Hsla,
    bg_fill: Hsla,
    stroke_width: f32,
    cap: StrokeCap,
}

impl MarkerPaint {
    fn outline_width(&self, metrics: jellyflow::MarkerMetrics) -> f32 {
        resolve_marker_stroke_width(self.kind, metrics, self.stroke_width)
    }
}

fn paint_marker(
    origin: ScreenPoint,
    pose: jellyflow::MarkerPose,
    paint: MarkerPaint,
    window: &mut Window,
) {
    let stroke_width = paint.outline_width(pose.metrics);
    let MarkerPaint {
        kind,
        color,
        bg_fill,
        stroke_width: _,
        cap,
    } = paint;
    let m = pose.metrics;
    if !m.is_visible() {
        return;
    }
    let tip = view_to_window(origin, pose.tip);
    let ux = pose.direction.x;
    let uy = pose.direction.y;
    let nx = -uy;
    let ny = ux;
    let inset = pose.inset_center();
    let center = view_to_window(origin, inset);

    match kind {
        EdgeMarkerKind::Circle | EdgeMarkerKind::CircleOpen => {
            let radius = m.radius_px;
            let bounds = Bounds::new(
                point(center.x - px(radius), center.y - px(radius)),
                size(px(radius * 2.0), px(radius * 2.0)),
            );
            let circle = if kind == EdgeMarkerKind::CircleOpen {
                fill(bounds, bg_fill)
                    .border_widths(px(stroke_width))
                    .border_color(color)
            } else {
                fill(bounds, color)
            };
            window.paint_quad(circle.corner_radii(px(radius)));
        }
        EdgeMarkerKind::Diamond | EdgeMarkerKind::DiamondOpen => {
            let half_l = m.length_px * 0.5;
            let half_w = m.wing_px;
            let back = point(tip.x - px(ux * m.length_px), tip.y - px(uy * m.length_px));
            let mid_x = tip.x - px(ux * half_l);
            let mid_y = tip.y - px(uy * half_l);
            let left = point(mid_x - px(nx * half_w), mid_y - px(ny * half_w));
            let right = point(mid_x + px(nx * half_w), mid_y + px(ny * half_w));
            let mut diamond = |mut builder: PathBuilder, fill: Hsla| {
                builder.move_to(tip);
                builder.line_to(left);
                builder.line_to(back);
                builder.line_to(right);
                builder.close();
                if let Ok(path) = builder.build() {
                    window.paint_path(path, fill);
                }
            };
            if kind == EdgeMarkerKind::DiamondOpen {
                diamond(PathBuilder::fill(), bg_fill);
                diamond(stroke_builder(stroke_width, cap), color);
            } else {
                diamond(PathBuilder::fill(), color);
            }
        }
        EdgeMarkerKind::Bar => {
            let half = m.wing_px;
            let mut builder = stroke_builder(stroke_width, cap);
            builder.move_to(point(center.x - px(nx * half), center.y - px(ny * half)));
            builder.line_to(point(center.x + px(nx * half), center.y + px(ny * half)));
            if let Ok(path) = builder.build() {
                window.paint_path(path, color);
            }
        }
        EdgeMarkerKind::CrowFoot => {
            let back = point(tip.x - px(ux * m.length_px), tip.y - px(uy * m.length_px));
            let left = point(center.x + px(nx * m.wing_px), center.y + px(ny * m.wing_px));
            let right = point(center.x - px(nx * m.wing_px), center.y - px(ny * m.wing_px));
            for end in [left, center, right] {
                let mut builder = stroke_builder(stroke_width, cap);
                builder.move_to(back);
                builder.line_to(end);
                if let Ok(path) = builder.build() {
                    window.paint_path(path, color);
                }
            }
        }
        EdgeMarkerKind::Arrow => {
            let left = point(
                tip.x - px(ux * m.length_px - nx * m.wing_px),
                tip.y - px(uy * m.length_px - ny * m.wing_px),
            );
            let right = point(
                tip.x - px(ux * m.length_px + nx * m.wing_px),
                tip.y - px(uy * m.length_px + ny * m.wing_px),
            );
            let mut builder = stroke_builder(stroke_width, cap);
            builder.move_to(left);
            builder.line_to(tip);
            builder.line_to(right);
            if let Ok(path) = builder.build() {
                window.paint_path(path, color);
            }
        }
        EdgeMarkerKind::ArrowClosed => {
            let left = point(
                tip.x - px(ux * m.length_px - nx * m.wing_px),
                tip.y - px(uy * m.length_px - ny * m.wing_px),
            );
            let right = point(
                tip.x - px(ux * m.length_px + nx * m.wing_px),
                tip.y - px(uy * m.length_px + ny * m.wing_px),
            );
            let mut builder = PathBuilder::fill();
            builder.move_to(tip);
            builder.line_to(left);
            builder.line_to(right);
            builder.close();
            if let Ok(path) = builder.build() {
                window.paint_path(path, color);
            }
        }
        _ => {}
    }
}

#[test]
fn marker_outlines_stay_within_the_border_cap_even_for_extreme_shafts() {
    for zoom in [0.04, 0.25, 1., 8.] {
        for scale in [0.1, 1., 4.] {
            for width in [0., 2., 24., f32::MAX, f32::INFINITY, f32::NAN] {
                for kind in [
                    EdgeMarkerKind::Bar,
                    EdgeMarkerKind::CrowFoot,
                    EdgeMarkerKind::Arrow,
                    EdgeMarkerKind::CircleOpen,
                    EdgeMarkerKind::DiamondOpen,
                ] {
                    let metrics = jellyflow::marker_metrics(kind, zoom, scale);
                    let paint = MarkerPaint {
                        kind,
                        color: Hsla::transparent_black(),
                        bg_fill: Hsla::transparent_black(),
                        stroke_width: width,
                        cap: StrokeCap::Round,
                    };
                    let resolved = paint.outline_width(metrics);
                    assert!(resolved.is_finite());
                    assert!(resolved <= jellyflow::marker_stroke_width_cap(kind, metrics));
                    if kind == EdgeMarkerKind::Bar && metrics.is_visible() {
                        assert!(resolved >= 1.8 * metrics.scale);
                        assert!(
                            resolved
                                <= (2. * metrics.center_inset_px - metrics.scale)
                                    .max(1.8 * metrics.scale)
                        );
                    }
                }
            }
        }
    }
}
