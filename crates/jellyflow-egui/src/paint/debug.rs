//! Optional inspection pass. Use only Painter so no widget can own a hit.
use super::*;
use jellyflow::{CanvasEngine, DebugOverlayLayers};

pub(crate) fn paint<S: GraphSource + ?Sized>(
    painter: &Painter,
    projection: Projection,
    engine: &CanvasEngine,
    source: &S,
    frame: &FramePlan,
    labels: impl Iterator<Item = ViewRect>,
    layers: DebugOverlayLayers,
) {
    let scene = engine.build_debug_overlay_scene(source, frame, layers, labels);
    let spatial = Stroke::new(1., Color32::from_rgba_unmultiplied(0, 191, 255, 190));
    for bounds in scene.spatial_bounds {
        painter.rect_stroke(
            projection.screen_rect(bounds).expand(2.),
            0,
            spatial,
            StrokeKind::Inside,
        );
    }
    let obstacle = Color32::from_rgb(255, 150, 47);
    for bounds in scene.label_obstacles {
        painter.rect(
            projection.screen_rect(bounds),
            1,
            obstacle.gamma_multiply(0.10),
            Stroke::new(1., obstacle),
            StrokeKind::Inside,
        );
    }
    for point in scene.port_anchors {
        let p = projection.screen(point);
        painter.circle_filled(p, 3., Color32::BLACK);
        for axis in [Vec2::X, Vec2::Y] {
            painter.line_segment(
                [p - axis * 5., p + axis * 5.],
                Stroke::new(1.5, Color32::YELLOW),
            );
        }
    }
    for lod in scene.lod_badges {
        badge(
            painter,
            projection.screen(lod.position) + vec2(3., 3.),
            lod.label.to_owned(),
            10.,
        );
    }
    let hit = Stroke::new(1.5, Color32::from_rgb(255, 73, 164));
    for bounds in scene.hit_rects {
        let rect = projection.screen_rect(bounds);
        interaction::dashed_line(
            painter,
            &[
                rect.left_top(),
                rect.right_top(),
                rect.right_bottom(),
                rect.left_bottom(),
                rect.left_top(),
            ],
            hit,
            (4., 3.),
        );
    }
    for circle in scene.hit_circles {
        painter.circle_stroke(projection.screen(circle.center), circle.radius_px, hit);
    }
    if !scene.stats_lines.is_empty() {
        badge(
            painter,
            painter.clip_rect().min + vec2(10., 10.),
            scene.stats_lines.join("\n"),
            12.,
        );
    }
}

fn badge(painter: &Painter, pos: Pos2, text: String, size: f32) {
    let galley = painter.layout_no_wrap(text, FontId::monospace(size), Color32::WHITE);
    let padding = if size > 10. {
        vec2(10., 7.)
    } else {
        vec2(5., 2.)
    };
    painter.rect(
        Rect::from_min_size(pos, galley.size() + 2. * padding),
        5,
        Color32::from_black_alpha(218),
        Stroke::new(1., Color32::from_white_alpha(78)),
        StrokeKind::Inside,
    );
    painter.galley(pos + padding, galley, Color32::WHITE);
}
