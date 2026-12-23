use super::*;
use jellyflow::{MarkerShapeOptions, StrokeCap};

#[allow(clippy::too_many_arguments)]
pub(super) fn marker(
    clip: Rect,
    kind: EdgeMarkerKind,
    pose: jellyflow::MarkerPose,
    color: Color32,
    bg_fill: Color32,
    stroke_width: f32,
    cap: StrokeCap,
    pixels_per_point: f32,
    scratch: &mut ribbon::Scratch,
) -> Option<Shape> {
    use jellyflow::{MarkerFillMode as F, MarkerGeometry as G};
    let shape = jellyflow::resolve_marker_shape(
        kind,
        pose,
        stroke_width,
        MarkerShapeOptions {
            background_mask: true,
            cap,
        },
    )?;
    if !shape.cull_bounds.intersects(screen_clip(clip)) {
        return None;
    }
    let screen = |p: ViewPoint| pos2(p.x, p.y);
    let half = shape.stroke_width_px * 0.5;
    let stroke = Stroke::new(shape.stroke_width_px, color);
    let (fill, stroke) = match shape.fill_mode {
        F::Fill => (color, Stroke::NONE),
        F::Stroke => (Color32::TRANSPARENT, stroke),
        F::BackgroundMask => (bg_fill, stroke),
    };
    match shape.geometry {
        G::Bar(p) => ribbon::marker_mesh(
            &[&p],
            half,
            [shape.cap; 2],
            color,
            pixels_per_point,
            scratch,
        ),
        G::Arrow(p) => ribbon::marker_mesh(
            &[&p],
            half,
            [shape.cap; 2],
            color,
            pixels_per_point,
            scratch,
        ),
        G::Triangle(p) => Some(Shape::convex_polygon(p.map(screen).to_vec(), fill, stroke)),
        G::Diamond(p) => Some(Shape::convex_polygon(p.map(screen).to_vec(), fill, stroke)),
        G::CrowFoot(lines) => ribbon::marker_mesh(
            &[&lines[0], &lines[1], &lines[2]],
            half,
            [StrokeCap::Round, shape.cap],
            color,
            pixels_per_point,
            scratch,
        ),
        G::Circle {
            center,
            outer_radius_px,
            stroke_radius_px,
        } => Some(Shape::Circle(egui::epaint::CircleShape {
            center: screen(center),
            radius: if shape.fill_mode == F::Fill {
                outer_radius_px
            } else {
                stroke_radius_px
            },
            fill,
            stroke,
        })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thick_bar_stays_outside_the_card_border() {
        let card = Rect::from_min_size(pos2(100.0, 20.0), vec2(80.0, 60.0));
        let kind = EdgeMarkerKind::Bar;
        let pose = jellyflow::MarkerPose::new(
            ViewPoint::new(card.left(), card.center().y),
            ViewPoint::new(1.0, 0.0),
            jellyflow::marker_metrics(kind, 1.0, 1.0),
        );
        let mut scratch = ribbon::Scratch::default();
        for cap in [StrokeCap::Round, StrokeCap::Butt, StrokeCap::Square] {
            let bar = marker(
                Rect::EVERYTHING,
                kind,
                pose,
                Color32::WHITE,
                Color32::BLACK,
                8.0,
                cap,
                1.0,
                &mut scratch,
            )
            .unwrap();
            assert!(
                bar.visual_bounding_rect().right() < card.left(),
                "{cap:?}: right={}",
                bar.visual_bounding_rect().right()
            );
        }
    }

    #[test]
    fn arrow_marker_uses_round_join_without_miter_overshoot_and_honors_cap() {
        let tip = ViewPoint::new(100.0, 50.0);
        let kind = EdgeMarkerKind::Arrow;
        let metrics = jellyflow::marker_metrics(kind, 1.0, 1.0);
        let pose = jellyflow::MarkerPose::new(tip, ViewPoint::new(1.0, 0.0), metrics);
        let mut scratch = ribbon::Scratch::default();
        let Shape::Mesh(arrow) = marker(
            Rect::EVERYTHING,
            kind,
            pose,
            Color32::WHITE,
            Color32::BLACK,
            2.4,
            StrokeCap::Round,
            1.0,
            &mut scratch,
        )
        .unwrap() else {
            panic!("expected ribbon mesh for open arrow")
        };
        let stroke_w = jellyflow::resolve_marker_stroke_width(kind, metrics, 2.4);
        let core_right = arrow
            .vertices
            .iter()
            .filter(|v| v.color == Color32::WHITE)
            .map(|v| v.pos.x)
            .fold(f32::NEG_INFINITY, f32::max);
        // Round join reaches exactly tip.x + half_width (~101.2), never sharp 25° miter (~102.8+).
        assert!(
            core_right <= tip.x + stroke_w * 0.5 + 0.01,
            "arrow apex overshot round join: {core_right} > {}",
            tip.x + stroke_w * 0.5
        );

        let bar_pose = jellyflow::MarkerPose::new(
            tip,
            ViewPoint::new(1.0, 0.0),
            jellyflow::marker_metrics(EdgeMarkerKind::Bar, 1.0, 1.0),
        );
        let mut bar_height = |cap| {
            let Shape::Mesh(mesh) = marker(
                Rect::EVERYTHING,
                EdgeMarkerKind::Bar,
                bar_pose,
                Color32::WHITE,
                Color32::BLACK,
                2.0,
                cap,
                1.0,
                &mut scratch,
            )
            .unwrap() else {
                panic!("expected ribbon mesh for bar")
            };
            let ys = mesh
                .vertices
                .iter()
                .filter(|v| v.color == Color32::WHITE)
                .map(|v| v.pos.y);
            let min_y = ys.clone().fold(f32::INFINITY, f32::min);
            let max_y = ys.fold(f32::NEG_INFINITY, f32::max);
            max_y - min_y
        };
        assert!(bar_height(StrokeCap::Square) > bar_height(StrokeCap::Butt) + 1.5);
    }
}
