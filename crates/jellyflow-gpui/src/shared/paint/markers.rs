use super::{ScreenPoint, ScreenSegment, Wire, view_to_window};
use crate::StrokeCap;
use crate::backend::{Bounds, Hsla, PathBuilder, Window, fill, point, px, size};
use jellyflow::{
    EdgeMarkerKind, EdgePath, EdgeStrokeInterval, ViewPoint,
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

#[cfg(test)]
impl MarkerPaint {
    fn outline_width(&self, metrics: jellyflow::MarkerMetrics) -> f32 {
        jellyflow::resolve_marker_stroke_width(self.kind, metrics, self.stroke_width)
    }
}

fn paint_marker(
    origin: ScreenPoint,
    pose: jellyflow::MarkerPose,
    paint: MarkerPaint,
    window: &mut Window,
) {
    use jellyflow::{MarkerFillMode as F, MarkerGeometry as G, MarkerShapeOptions};
    let options = MarkerShapeOptions {
        cap: paint.cap,
        background_mask: true,
    };
    let Some(shape) =
        jellyflow::resolve_marker_shape(paint.kind, pose, paint.stroke_width, options)
    else {
        return;
    };
    let width = shape.stroke_width_px;
    let mut path = |vertices: &[ViewPoint], closed: bool| {
        let mut draw = |mut builder: PathBuilder, color: Hsla| {
            builder.move_to(view_to_window(origin, vertices[0]));
            for &p in &vertices[1..] {
                builder.line_to(view_to_window(origin, p));
            }
            if closed {
                builder.close();
            }
            if let Ok(path) = builder.build() {
                window.paint_path(path, color);
            }
        };
        if shape.fill_mode == F::BackgroundMask {
            draw(PathBuilder::fill(), paint.bg_fill);
        }
        if shape.fill_mode == F::Fill {
            draw(PathBuilder::fill(), paint.color);
        } else {
            draw(stroke_builder(width, shape.cap), paint.color);
        }
    };
    match shape.geometry {
        G::Bar(v) => path(&v, false),
        G::Arrow(v) => path(&v, false),
        G::Triangle(v) => path(&v, true),
        G::Diamond(v) => path(&v, true),
        G::CrowFoot(lines) => {
            for v in lines {
                path(&v, false);
            }
        }
        G::Circle {
            center,
            outer_radius_px: r,
            ..
        } => {
            let center = view_to_window(origin, center);
            let bounds = Bounds::new(
                point(center.x - px(r), center.y - px(r)),
                size(px(2. * r), px(2. * r)),
            );
            let circle = if shape.fill_mode == F::Fill {
                fill(bounds, paint.color)
            } else {
                fill(bounds, paint.bg_fill)
                    .border_widths(px(width))
                    .border_color(paint.color)
            };
            window.paint_quad(circle.corner_radii(px(r)));
        }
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
