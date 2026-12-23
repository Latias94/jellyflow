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
        BackgroundPattern::Cross {
            arm_length, width, ..
        } => {
            if !is_positive_finite(arm_length) {
                return;
            }
            (width, width)
        }
        _ => return,
    };
    if !is_positive_finite(minor) && (major_every.is_none() || !is_positive_finite(major)) {
        return;
    }
    let ink = |is_major| {
        let (size, color) = if is_major {
            (major, theme.grid_major)
        } else {
            (minor, theme.grid)
        };
        is_positive_finite(size).then(|| Stroke::new(size, color.gamma_multiply(alpha)))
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
            if let Some(stroke) = ink(x.is_major) {
                painter.vline(x.pos_px, rect.y_range(), stroke);
            }
        }
        for y in ys {
            if let Some(stroke) = ink(y.is_major) {
                painter.hline(rect.x_range(), y.pos_px, stroke);
            }
        }
        return;
    }
    let (tess, mesh) = batch;
    for x in xs {
        for y in ys.clone() {
            let Some(stroke) = ink(x.is_major && y.is_major) else {
                continue;
            };
            let point = pos2(x.pos_px, y.pos_px);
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

fn is_positive_finite(value: f32) -> bool {
    value.is_finite() && value > 0.0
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CanvasBackground;

    fn render_background(pattern: BackgroundPattern) -> egui::FullOutput {
        let ctx = egui::Context::default();
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(320.0, 240.0));
        let raw = egui::RawInput {
            screen_rect: Some(rect),
            ..Default::default()
        };
        let mut appearance = CanvasAppearance::default();
        appearance.theme.grid = Color32::RED;
        appearance.theme.grid_major = Color32::BLUE;
        appearance.background = Some(CanvasBackground::new(pattern));
        let projection = Projection {
            rect,
            viewport: ViewportTransform::default(),
        };
        let mut out = ctx.run_ui(raw, |ui| {
            let painter = ui.painter_at(rect);
            background(&painter, projection, appearance);
        });
        out.textures_delta.clear();
        out
    }

    #[test]
    fn grid_ignores_non_finite_and_non_positive_dimensions() {
        let invalid_values = [0.0, -1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY];

        for invalid in invalid_values {
            for pattern in [
                BackgroundPattern::Lines {
                    spacing: 20.0,
                    width: invalid,
                    major_every: 5,
                    major_width: invalid,
                },
                BackgroundPattern::Dots {
                    spacing: 20.0,
                    radius: invalid,
                    major_every: 5,
                    major_radius: invalid,
                },
                BackgroundPattern::Cross {
                    spacing: 20.0,
                    arm_length: invalid,
                    width: 1.0,
                    major_every: 5,
                },
                BackgroundPattern::Cross {
                    spacing: 20.0,
                    arm_length: 2.0,
                    width: invalid,
                    major_every: 5,
                },
            ] {
                let out = render_background(pattern);
                assert_eq!(
                    out.shapes.len(),
                    1,
                    "expected only background fill for {pattern:?}"
                );
                assert!(matches!(out.shapes[0].shape, Shape::Rect(_)));
            }

            // Valid minor tier with invalid major tier paints only minor lines/dots.
            let minor_lines = render_background(BackgroundPattern::Lines {
                spacing: 20.0,
                width: 1.0,
                major_every: 5,
                major_width: invalid,
            });
            let lines: Vec<_> = minor_lines
                .shapes
                .iter()
                .filter_map(|entry| match entry.shape {
                    Shape::LineSegment { points, stroke } => Some((points, stroke)),
                    _ => None,
                })
                .collect();
            assert!(!lines.is_empty());
            assert!(lines.iter().all(|(points, stroke)| {
                points.iter().all(|p| p.is_finite())
                    && stroke.width == 1.0
                    && stroke.color.r() > 0
                    && stroke.color.b() == 0
            }));

            // Invalid minor tier with valid major tier paints only major lines/dots.
            let major_lines = render_background(BackgroundPattern::Lines {
                spacing: 20.0,
                width: invalid,
                major_every: 5,
                major_width: 2.0,
            });
            let lines: Vec<_> = major_lines
                .shapes
                .iter()
                .filter_map(|entry| match entry.shape {
                    Shape::LineSegment { points, stroke } => Some((points, stroke)),
                    _ => None,
                })
                .collect();
            assert!(!lines.is_empty());
            assert!(lines.iter().all(|(points, stroke)| {
                points.iter().all(|p| p.is_finite())
                    && stroke.width == 2.0
                    && stroke.color.b() > 0
                    && stroke.color.r() == 0
            }));

            let minor_dots = render_background(BackgroundPattern::Dots {
                spacing: 20.0,
                radius: 1.0,
                major_every: 5,
                major_radius: invalid,
            });
            let mesh = minor_dots
                .shapes
                .iter()
                .find_map(|entry| match &entry.shape {
                    Shape::Mesh(mesh) => Some(mesh),
                    _ => None,
                })
                .expect("minor dots mesh");
            assert!(mesh.is_valid() && !mesh.vertices.is_empty());
            assert!(mesh.vertices.iter().all(|v| {
                v.pos.is_finite() && (v.color.a() == 0 || (v.color.r() > 0 && v.color.b() == 0))
            }));

            let major_dots = render_background(BackgroundPattern::Dots {
                spacing: 20.0,
                radius: invalid,
                major_every: 5,
                major_radius: 2.0,
            });
            let mesh = major_dots
                .shapes
                .iter()
                .find_map(|entry| match &entry.shape {
                    Shape::Mesh(mesh) => Some(mesh),
                    _ => None,
                })
                .expect("major dots mesh");
            assert!(mesh.is_valid() && !mesh.vertices.is_empty());
            assert!(mesh.vertices.iter().all(|v| {
                v.pos.is_finite() && (v.color.a() == 0 || (v.color.b() > 0 && v.color.r() == 0))
            }));
        }
    }
}
