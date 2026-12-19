//! Screen-space stroke tessellation. Measure before clipping so panning does
//! not change dash phase, taper, or gradient stops.
use super::{Ink, blend, clip_segment};
use crate::StrokeCap;
use egui::{Color32, Mesh, Pos2, Rect, Shape, Stroke, Vec2};

#[derive(Clone, Copy)]
struct Stop {
    pos: Pos2,
    radius: f32,
    color: Color32,
}

pub(super) fn paint(
    shapes: &mut Vec<Shape>,
    clip: Rect,
    segments: &[(Pos2, Pos2, f32)],
    ink: &Ink,
    start: f32,
    end: f32,
    phase: f64,
) -> bool {
    if end <= start {
        return false;
    }
    let dash = ink.dash;
    let phase = dash.map_or(0.0, |(on, off)| {
        if phase.is_finite() {
            phase.rem_euclid(f64::from(on + off)) as f32
        } else {
            0.0
        }
    });
    let cap = ink.style.line_cap.unwrap_or_default();
    let halo = ink
        .halo
        .filter(|h| h.width_px.is_finite() && h.width_px > 0.0);
    let clip = clip.expand(ink.width.max(ink.end_width) + halo.map_or(0.0, |h| h.width_px));
    let simple = ink.width == ink.end_width && ink.start == ink.end && ink.style.line_cap.is_none();
    let mut stroke = Mesh::default();
    let mut glow = Mesh::default();
    let mut run = Vec::<Stop>::new();
    let mut flush = |run: &mut Vec<Stop>| {
        if run.len() >= 2 {
            if let Some(halo) = halo {
                strip(&mut glow, run, cap, Some(halo));
            }
            strip(&mut stroke, run, cap, None);
        }
        run.clear();
    };
    let mut distance = 0.0;
    let mut has_visible_geometry = false;
    for &(from, to, length) in segments {
        let base = distance;
        distance += length;
        let Some((lo, hi)) = clip_segment(from, to, clip) else {
            continue;
        };
        let mut cursor = (lo * length).max(start - base);
        let limit = (hi * length).min(end - base);
        has_visible_geometry |= cursor < limit;
        let stop = |offset: f32| {
            let t = ((base - start + offset) / (end - start)).clamp(0.0, 1.0);
            Stop {
                pos: from.lerp(to, offset / length),
                radius: 0.5 * egui::lerp(ink.width.max(0.0)..=ink.end_width.max(0.0), t),
                color: blend(ink.start, ink.end, t),
            }
        };
        while cursor < limit {
            let (draw, span) = if let Some((on, off)) = dash {
                let progress = (base - start + cursor - phase).rem_euclid(on + off);
                if progress < on {
                    (true, on - progress)
                } else {
                    (false, on + off - progress)
                }
            } else {
                (true, limit - cursor)
            };
            let next = (cursor + span.max(0.001)).min(limit);
            if next <= cursor {
                break;
            }
            if draw {
                let a = stop(cursor);
                let b = stop(next);
                if simple && halo.is_none() {
                    shapes.push(Shape::line_segment(
                        [a.pos, b.pos],
                        Stroke::new(ink.width, ink.start),
                    ));
                } else if a.pos != b.pos {
                    // End both strips at a foldback, retaining the shared arc-length stop.
                    if let [.., prev, last] = run.as_slice()
                        && (last.pos.distance_sq(a.pos) > 1e-6
                            || (last.pos - prev.pos)
                                .normalized()
                                .dot((b.pos - a.pos).normalized())
                                < -0.95)
                    {
                        flush(&mut run);
                    }
                    if run.is_empty() {
                        run.push(a);
                    }
                    run.push(b);
                }
            } else {
                flush(&mut run);
            }
            cursor = next;
        }
    }
    flush(&mut run);
    for mesh in [glow, stroke] {
        if !mesh.is_empty() {
            shapes.push(Shape::mesh(mesh));
        }
    }
    has_visible_geometry
}

// Share cross-sections at flattened joins. Limit the miter at sharp corners.
fn strip(mesh: &mut Mesh, run: &[Stop], cap: StrokeCap, halo: Option<crate::EdgeHalo>) {
    let mut tangent = (run[1].pos - run[0].pos).normalized();
    let fringe = halo.map_or(0.65, |h| h.width_px);
    for (i, stop) in run.iter().enumerate() {
        let next = run
            .get(i + 1)
            .map_or(tangent, |p| (p.pos - stop.pos).normalized());
        let bisector = (tangent + next).normalized();
        let normal = if bisector == Vec2::ZERO {
            tangent.rot90()
        } else {
            bisector.rot90() / bisector.dot(tangent).max(0.5)
        };
        tangent = next;
        let color = halo.map_or(stop.color, |h| h.color);
        let outward = if i == 0 {
            -tangent
        } else if i + 1 == run.len() {
            tangent
        } else {
            Vec2::ZERO
        };
        let pos = if cap == StrokeCap::Square {
            stop.pos + outward * stop.radius
        } else {
            stop.pos
        };
        let base = mesh.vertices.len() as u32;
        for (radius, ink) in [
            (-stop.radius - fringe, Color32::TRANSPARENT),
            (-stop.radius, color),
            (stop.radius, color),
            (stop.radius + fringe, Color32::TRANSPARENT),
        ] {
            mesh.colored_vertex(pos + normal * radius, ink);
        }
        if i > 0 {
            for j in base..base + 3 {
                mesh.add_triangle(j - 4, j - 3, j);
                mesh.add_triangle(j, j - 3, j + 1);
            }
        }
    }
    if cap == StrokeCap::Round {
        for (end, adjacent) in [(run[0], run[1]), (run[run.len() - 1], run[run.len() - 2])] {
            let outward = (end.pos - adjacent.pos).normalized();
            let color = halo.map_or(end.color, |h| h.color);
            let center = mesh.vertices.len() as u32;
            mesh.colored_vertex(end.pos, color);
            for i in 0..=12 {
                let angle = std::f32::consts::PI * (i as f32 / 12.0 - 0.5);
                let dir = outward * angle.cos() + outward.rot90() * angle.sin();
                let j = mesh.vertices.len() as u32;
                mesh.colored_vertex(end.pos + dir * end.radius, color);
                mesh.colored_vertex(end.pos + dir * (end.radius + fringe), Color32::TRANSPARENT);
                if i > 0 {
                    mesh.add_triangle(center, j - 2, j);
                    mesh.add_triangle(j - 2, j - 1, j);
                    mesh.add_triangle(j, j - 1, j + 1);
                }
            }
        }
    }
}
