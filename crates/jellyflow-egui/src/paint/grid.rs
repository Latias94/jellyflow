use super::*;

pub(crate) fn background(painter: &Painter, projection: Projection, appearance: CanvasAppearance) {
    let rect = painter.clip_rect();
    painter.rect_filled(rect, 0, appearance.theme.background);
    let pattern = appearance.background.map_or_else(
        || {
            BackgroundPattern::from_legacy(
                appearance.grid,
                appearance.grid_spacing,
                projection.viewport.zoom,
            )
        },
        |bg| bg.pattern,
    );
    let legacy = appearance.background.is_none();
    let fade = appearance.background.is_some_and(|bg| bg.fade_at_low_zoom);
    if projection.viewport.is_valid()
        && let Some((spacing, major_every)) = pattern.spacing_and_major()
        && let Some(octaves) = compute_grid_octaves(spacing, projection.viewport.zoom, legacy, fade)
    {
        let mut batch = (tessellator(painter), egui::Mesh::default());
        for octave in octaves {
            grid_layer(
                painter,
                projection,
                pattern,
                major_every,
                appearance.theme,
                octave,
                &mut batch,
            );
        }
        if !batch.1.is_empty() {
            painter.add(Shape::mesh(batch.1));
        }
    }
    if let Some(vignette) = appearance.background.and_then(|bg| bg.vignette) {
        paint_vignette(painter, projection.rect, vignette);
    }
}

fn grid_layer(
    painter: &Painter,
    projection: Projection,
    pattern: BackgroundPattern,
    major_every: Option<u32>,
    theme: CanvasTheme,
    octave: GridOctave,
    batch: &mut (egui::epaint::Tessellator, egui::Mesh),
) {
    let alpha = finite_opacity(octave.alpha, 0.0);
    if alpha == 0.0 {
        return;
    }
    let rect = painter.clip_rect();
    let (minor, major) = match pattern {
        BackgroundPattern::None => return,
        BackgroundPattern::Lines {
            width, major_width, ..
        } => (width, major_width),
        BackgroundPattern::Dots {
            radius,
            major_radius,
            ..
        } => (radius, major_radius),
        BackgroundPattern::Cross { width, .. } => (width, width),
        _ => return,
    };
    let ink = |is_major| {
        let (size, color) = if is_major {
            (major, theme.grid_major)
        } else {
            (minor, theme.grid)
        };
        Stroke::new(size, color.gamma_multiply(alpha))
    };
    // Anchor ticks at the canvas origin even when a parent clips part of the grid.
    let viewport = projection.viewport;
    let ticks = |pan, origin: f32, min, max: f32| {
        octave
            .axis_ticks(pan, origin, max - origin, major_every)
            .skip_while(move |tick| tick.pos_px < min)
    };
    let xs = ticks(
        viewport.pan.x,
        projection.rect.left(),
        rect.left(),
        rect.right(),
    );
    let ys = ticks(
        viewport.pan.y,
        projection.rect.top(),
        rect.top(),
        rect.bottom(),
    );
    if matches!(pattern, BackgroundPattern::Lines { .. }) {
        for x in xs {
            painter.vline(x.pos_px, rect.y_range(), ink(x.is_major));
        }
        for y in ys {
            painter.hline(rect.x_range(), y.pos_px, ink(y.is_major));
        }
        return;
    }
    let (tess, mesh) = batch;
    for x in xs {
        for y in ys.clone() {
            let point = pos2(x.pos_px, y.pos_px);
            let stroke = ink(x.is_major && y.is_major);
            if let BackgroundPattern::Cross { arm_length, .. } = pattern {
                for axis in [Vec2::X, Vec2::Y] {
                    tess.tessellate_line_segment(
                        [point - axis * arm_length, point + axis * arm_length],
                        stroke,
                        mesh,
                    );
                }
            } else {
                tess.tessellate_circle(
                    egui::epaint::CircleShape::filled(point, stroke.width, stroke.color),
                    mesh,
                );
            }
        }
    }
}

fn paint_vignette(painter: &Painter, rect: Rect, vignette: BackgroundVignette) {
    let extent = vignette.extent_ratio.clamp(0.0, 0.5);
    let strength = finite_opacity(vignette.strength, 0.0);
    if !extent.is_finite() || extent == 0.0 || strength == 0.0 {
        return;
    }
    let Some(traps) = jellyflow::paint::build_vignette_trapezoids(screen_clip(rect), extent) else {
        return;
    };
    let mut mesh = egui::Mesh::default();
    for (index, color) in [
        (0, vignette.color.gamma_multiply(strength)),
        (3, Color32::TRANSPARENT),
    ] {
        for trap in traps {
            let p = trap.vertices[index];
            mesh.colored_vertex(pos2(p.x, p.y), color);
        }
    }
    for i in 0..4 {
        let next = (i + 1) % 4;
        mesh.add_triangle(i, next, i + 4);
        mesh.add_triangle(i + 4, next, next + 4);
    }
    painter.add(Shape::mesh(mesh));
}
