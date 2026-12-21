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
        let cap = self.style.line_cap.unwrap_or_default();
        if let Some(pose) = sample_polyline_marker_pose_with_tangent(
            segments,
            start,
            end,
            start,
            true,
            interval.source_metrics,
            path.source_tangent().map(|t| ViewPoint::new(t.x, t.y)),
        ) {
            paint_marker(
                origin,
                pose,
                self.source_marker,
                self.style
                    .source_marker_color
                    .or(self.style.marker_color)
                    .unwrap_or(self.color),
                self.bg_fill,
                self.width,
                cap,
                window,
            );
        }
        if let Some(pose) = sample_polyline_marker_pose_with_tangent(
            segments,
            start,
            end,
            end,
            false,
            interval.target_metrics,
            path.target_tangent().map(|t| ViewPoint::new(t.x, t.y)),
        ) {
            paint_marker(
                origin,
                pose,
                self.target_marker,
                self.style
                    .target_marker_color
                    .or(self.style.marker_color)
                    .or(self.target)
                    .unwrap_or(self.color),
                self.bg_fill,
                self.end_width.unwrap_or(self.width),
                cap,
                window,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_marker(
    origin: ScreenPoint,
    pose: jellyflow::MarkerPose,
    kind: EdgeMarkerKind,
    color: Hsla,
    bg_fill: Hsla,
    stroke_width: f32,
    cap: StrokeCap,
    window: &mut Window,
) {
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
                let stroke_w = stroke_width.clamp(1.4 * m.scale, radius * 0.6);
                fill(bounds, bg_fill)
                    .border_widths(px(stroke_w))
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
                diamond(stroke_builder(stroke_width.max(1.4 * m.scale), cap), color);
            } else {
                diamond(PathBuilder::fill(), color);
            }
        }
        EdgeMarkerKind::Bar => {
            let half = m.wing_px;
            let mut builder = stroke_builder(stroke_width.max(1.6 * m.scale), cap);
            builder.move_to(point(center.x - px(nx * half), center.y - px(ny * half)));
            builder.line_to(point(center.x + px(nx * half), center.y + px(ny * half)));
            if let Ok(path) = builder.build() {
                window.paint_path(path, color);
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
