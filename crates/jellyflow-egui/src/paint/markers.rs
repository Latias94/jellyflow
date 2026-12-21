use super::*;

pub(super) fn marker(
    clip: Rect,
    kind: EdgeMarkerKind,
    pose: jellyflow::MarkerPose,
    color: Color32,
    bg_fill: Color32,
    stroke_width: f32,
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
    let stroke_w = jellyflow::resolve_marker_stroke_width(kind, m, stroke_width);
    let stroke = Stroke::new(stroke_w, color);
    let shape = match kind {
        EdgeMarkerKind::Arrow => Shape::line(vec![back + wing, tip, back - wing], stroke),
        EdgeMarkerKind::ArrowClosed => {
            Shape::convex_polygon(vec![tip, back + wing, back - wing], color, Stroke::NONE)
        }
        EdgeMarkerKind::Circle => Shape::circle_filled(center, m.radius_px, color),
        EdgeMarkerKind::CircleOpen => Shape::Circle(egui::epaint::CircleShape {
            center,
            radius: (m.radius_px - stroke_w * 0.5).max(0.5),
            fill: bg_fill,
            stroke,
        }),
        EdgeMarkerKind::Diamond | EdgeMarkerKind::DiamondOpen => {
            let mid = tip - dir * (m.length_px * 0.5);
            let (fill, stroke) = if kind == EdgeMarkerKind::DiamondOpen {
                (bg_fill, stroke)
            } else {
                (color, Stroke::NONE)
            };
            Shape::convex_polygon(vec![tip, mid + wing, back, mid - wing], fill, stroke)
        }
        EdgeMarkerKind::Bar => Shape::line_segment([center + wing, center - wing], stroke),
        EdgeMarkerKind::CrowFoot => Shape::Vec(
            [center + wing, center, center - wing]
                .into_iter()
                .map(|end| Shape::line_segment([back, end], stroke))
                .collect(),
        ),
        _ => return None,
    };
    Some(shape)
}

#[test]
fn thick_bar_stays_outside_the_card_border() {
    let card = Rect::from_min_size(pos2(100.0, 20.0), vec2(80.0, 60.0));
    let kind = EdgeMarkerKind::Bar;
    let pose = jellyflow::MarkerPose::new(
        ViewPoint::new(card.left(), card.center().y),
        ViewPoint::new(1.0, 0.0),
        jellyflow::marker_metrics(kind, 1.0, 1.0),
    );
    let bar = marker(
        Rect::EVERYTHING,
        kind,
        pose,
        Color32::WHITE,
        Color32::BLACK,
        8.0,
    )
    .unwrap();
    assert!(bar.visual_bounding_rect().right() < card.left());
}
