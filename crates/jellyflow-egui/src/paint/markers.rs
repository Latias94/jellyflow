use super::*;

pub(super) fn marker(
    clip: Rect,
    kind: EdgeMarkerKind,
    pose: jellyflow::MarkerPose,
    color: Color32,
    bg_fill: Color32,
) -> Option<Shape> {
    let m = pose.metrics;
    let tip = pos2(pose.tip.x, pose.tip.y);
    if kind == EdgeMarkerKind::None || !m.is_visible() || !clip.expand(17.0 * m.scale).contains(tip)
    {
        return None;
    }
    let dir = vec2(pose.direction.x, pose.direction.y);
    let perp = vec2(-dir.y, dir.x);
    let back = tip - dir * m.length_px;
    let wing = perp * m.wing_px;
    let inset_center = pose.inset_center();
    let center = pos2(inset_center.x, inset_center.y);
    let shape = match kind {
        EdgeMarkerKind::Arrow => Shape::line(
            vec![back + wing, tip, back - wing],
            Stroke::new(1.6 * m.scale, color),
        ),
        EdgeMarkerKind::ArrowClosed => {
            Shape::convex_polygon(vec![tip, back + wing, back - wing], color, Stroke::NONE)
        }
        EdgeMarkerKind::Circle => Shape::circle_filled(center, m.radius_px, color),
        EdgeMarkerKind::CircleOpen => Shape::Circle(egui::epaint::CircleShape {
            center,
            radius: m.radius_px,
            fill: bg_fill,
            stroke: Stroke::new(1.6 * m.scale, color),
        }),
        EdgeMarkerKind::Diamond | EdgeMarkerKind::DiamondOpen => {
            let mid = tip - dir * (m.length_px * 0.5);
            let (fill, stroke) = if kind == EdgeMarkerKind::DiamondOpen {
                (bg_fill, Stroke::new(1.5 * m.scale, color))
            } else {
                (color, Stroke::NONE)
            };
            Shape::convex_polygon(vec![tip, mid + wing, back, mid - wing], fill, stroke)
        }
        EdgeMarkerKind::Bar => Shape::line_segment(
            [center + wing, center - wing],
            Stroke::new(1.8 * m.scale, color),
        ),
        _ => return None,
    };
    Some(shape)
}
