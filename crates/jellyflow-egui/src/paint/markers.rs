use super::*;

pub(super) fn marker(
    clip: Rect,
    kind: EdgeMarkerKind,
    pose: jellyflow::MarkerPose,
    color: Color32,
    bg_fill: Color32,
    stroke_width: f32,
) -> Option<Shape> {
    use jellyflow::{MarkerFillMode as F, MarkerGeometry as G};
    let shape = jellyflow::resolve_marker_shape(kind, pose, stroke_width, Default::default())?;
    if !shape.cull_bounds.intersects(screen_clip(clip)) {
        return None;
    }
    let screen = |p: ViewPoint| pos2(p.x, p.y);
    let stroke = Stroke::new(shape.stroke_width_px, color);
    let (fill, stroke) = match shape.fill_mode {
        F::Fill => (color, Stroke::NONE),
        F::Stroke => (Color32::TRANSPARENT, stroke),
        F::BackgroundMask => (bg_fill, stroke),
    };
    Some(match shape.geometry {
        G::Bar(p) => Shape::line_segment(p.map(screen), stroke),
        G::Arrow(p) => Shape::line(p.map(screen).to_vec(), stroke),
        G::Triangle(p) => Shape::convex_polygon(p.map(screen).to_vec(), fill, stroke),
        G::Diamond(p) => Shape::convex_polygon(p.map(screen).to_vec(), fill, stroke),
        G::CrowFoot(lines) => Shape::Vec(
            lines
                .into_iter()
                .map(|p| Shape::line_segment(p.map(screen), stroke))
                .collect(),
        ),
        G::Circle {
            center,
            outer_radius_px,
            stroke_radius_px,
        } => Shape::Circle(egui::epaint::CircleShape {
            center: screen(center),
            radius: if shape.fill_mode == F::Fill {
                outer_radius_px
            } else {
                stroke_radius_px
            },
            fill,
            stroke,
        }),
    })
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
