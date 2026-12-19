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
    let clip = clip.expand(ink.width.max(ink.end_width) + halo.map_or(AA, |h| h.width_px.max(AA)));

    let mut stroke = Mesh::default();
    let mut glow = Mesh::default();
    let mut run = Vec::<Stop>::new();
    let mut flush = |run: &mut Vec<Stop>| {
        if run.len() >= 2 {
            if let Some(halo) = halo {
                strip(&mut glow, run, StrokeCap::Round, Some(halo));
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
                if a.pos != b.pos {
                    if run
                        .last()
                        .is_some_and(|last| last.pos.distance_sq(a.pos) > 1e-6)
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

const AA: f32 = 0.65;

// A side of a cross-section, from the solid boundary to the transparent fringe.
#[derive(Clone, Copy)]
struct Edge {
    core: u32,
    fade: u32,
}

fn vertex(mesh: &mut Mesh, pos: Pos2, color: Color32) -> Option<u32> {
    if !pos.is_finite() {
        return None;
    }
    let index = mesh.vertices.len() as u32;
    mesh.colored_vertex(pos, color);
    Some(index)
}

impl Stop {
    fn edge(self, mesh: &mut Mesh, direction: Vec2, fringe: f32) -> Option<Edge> {
        let core = vertex(mesh, self.pos + direction * self.radius, self.color)?;
        let fade = vertex(
            mesh,
            self.pos + direction * (self.radius + fringe),
            Color32::TRANSPARENT,
        )?;
        Some(Edge { core, fade })
    }
}

fn feather(mesh: &mut Mesh, a: Edge, b: Edge) {
    mesh.add_triangle(a.core, a.fade, b.core);
    mesh.add_triangle(b.core, a.fade, b.fade);
}

fn segment(mesh: &mut Mesh, [a, b]: [Edge; 2], [c, d]: [Edge; 2]) {
    mesh.add_triangle(a.core, c.core, b.core);
    mesh.add_triangle(b.core, c.core, d.core);
    feather(mesh, a, c);
    feather(mesh, d, b);
}

// Include the exact boundary vertices so both the fill and AA share edges with the quads.
fn arc(
    mesh: &mut Mesh,
    stop: Stop,
    fringe: f32,
    anchor: u32,
    ends: [Edge; 2],
    angle: f32,
) -> Option<()> {
    let [start, end] = ends;
    let direction = (mesh.vertices[start.core as usize].pos - stop.pos).normalized();
    let steps = (angle.abs() * (stop.radius + fringe).sqrt() * 1.6)
        .ceil()
        .clamp(1., 32.) as usize;
    let mut prev = start;
    for i in 1..=steps {
        let next = if i == steps {
            end
        } else {
            let (sin, cos) = (angle * i as f32 / steps as f32).sin_cos();
            stop.edge(mesh, direction * cos - direction.rot90() * sin, fringe)?
        };
        let (a, b) = if angle > 0. {
            (prev, next)
        } else {
            (next, prev)
        };
        mesh.add_triangle(anchor, a.core, b.core);
        feather(mesh, a, b);
        prev = next;
    }
    Some(())
}

fn endpoint(
    mesh: &mut Mesh,
    mut stop: Stop,
    outward: Vec2,
    cap: StrokeCap,
    fringe: f32,
) -> Option<[Edge; 2]> {
    if cap == StrokeCap::Square {
        stop.pos += outward * stop.radius;
    }
    let sides = [
        stop.edge(mesh, outward.rot90(), fringe)?,
        stop.edge(mesh, -outward.rot90(), fringe)?,
    ];
    if cap == StrokeCap::Round {
        let center = vertex(mesh, stop.pos, stop.color)?;
        arc(mesh, stop, fringe, center, sides, std::f32::consts::PI)?;
    } else {
        let mut fringe_edge = |side: Edge| {
            let p = mesh.vertices[side.core as usize].pos + outward * fringe;
            Some(Edge {
                core: side.core,
                fade: vertex(mesh, p, Color32::TRANSPARENT)?,
            })
        };
        let a = fringe_edge(sides[0])?;
        let b = fringe_edge(sides[1])?;
        feather(mesh, a, b);
        mesh.add_triangle(a.core, sides[0].fade, a.fade);
        mesh.add_triangle(b.core, b.fade, sides[1].fade);
    }
    Some(sides)
}

// When adjacent inner offsets cross, remove the reversed interval from
// the inside contour. Keep every sample on the outside of the turn.
struct Join {
    first: usize,
    last: usize,
    sign: f32,
    core: Pos2,
    fade: Pos2,
}

fn cross(a: Vec2, b: Vec2) -> f32 {
    a.x * b.y - a.y * b.x
}

fn inner_joins(run: &[Stop], fringe: f32) -> Vec<Join> {
    let mut joins: Vec<Join> = Vec::with_capacity(run.len() - 2);
    for i in 1..run.len() - 1 {
        let next = (run[i + 1].pos - run[i].pos).normalized();
        let mut first = i;
        loop {
            let a = run[first];
            let b = run[i];
            let prev = (a.pos - run[first - 1].pos).normalized();
            let turn = cross(prev, next);
            let dot = prev.dot(next);
            let sign = if turn < 0. { -1. } else { 1. };
            let offset = |extra: f32| {
                if dot <= -0.2 {
                    return b.pos;
                }
                let p = a.pos - prev.rot90() * (sign * (a.radius + extra));
                if turn.abs() <= 1e-6 {
                    return p;
                }
                if first == i {
                    return p - prev * ((a.radius + extra) * turn.abs() / (1. + dot));
                }
                let q = b.pos - next.rot90() * (sign * (b.radius + extra));
                p + prev * (cross(q - p, next) / turn)
            };
            let mut join = Join {
                first,
                last: i,
                sign,
                core: offset(0.),
                fade: offset(fringe),
            };
            if let Some(last) = joins.last()
                && last.sign == sign
                && dot > -0.2
                && (join.fade - last.fade).dot(prev) < 0.02 * a.pos.distance(run[first - 1].pos)
            {
                let before = (run[last.first].pos - run[last.first - 1].pos).normalized();
                if before.dot(next) > -0.2 && cross(before, next) * sign > 1e-4 {
                    first = last.first;
                    joins.pop();
                    continue;
                }
            }
            // A dash may end just a fraction of a pixel from a bend.
            for (index, dir, outward) in [(first - 1, prev, -prev), (i + 1, next, next)] {
                let end = run[index];
                if (join.fade - end.pos).dot(outward)
                    > -0.02 * end.pos.distance(if index < i { a.pos } else { b.pos })
                {
                    join.core = end.pos - dir.rot90() * (sign * end.radius);
                    join.fade = end.pos - dir.rot90() * (sign * (end.radius + fringe));
                }
            }
            joins.push(join);
            break;
        }
    }
    joins
}

fn strip(mesh: &mut Mesh, run: &[Stop], cap: StrokeCap, halo: Option<crate::EdgeHalo>) {
    let vertices = mesh.vertices.len();
    let indices = mesh.indices.len();
    if try_strip(mesh, run, cap, halo).is_none() {
        mesh.vertices.truncate(vertices);
        mesh.indices.truncate(indices);
    }
}

fn try_strip(
    mesh: &mut Mesh,
    run: &[Stop],
    cap: StrokeCap,
    halo: Option<crate::EdgeHalo>,
) -> Option<()> {
    let fringe = halo.map_or(AA, |h| h.width_px);
    let layer = |mut stop: Stop| {
        if let Some(h) = halo {
            stop.color = h.color;
        }
        stop
    };
    let mut tangent = (run[1].pos - run[0].pos).normalized();
    let [b, a] = endpoint(mesh, layer(run[0]), -tangent, cap, fringe)?;
    let mut start = [a, b];
    for join in inner_joins(run, fringe) {
        let anchor = Edge {
            core: vertex(mesh, join.core, layer(run[join.first]).color)?,
            fade: vertex(mesh, join.fade, Color32::TRANSPARENT)?,
        };
        let outer = usize::from(join.sign < 0.);
        for i in join.first..=join.last {
            let stop = layer(run[i]);
            let next = (run[i + 1].pos - stop.pos).normalized();
            let turn = cross(tangent, next);
            let dot = tangent.dot(next);
            let from = tangent.rot90() * join.sign;
            let to = next.rot90() * join.sign;
            let mut end = [anchor; 2];
            end[outer] = stop.edge(mesh, from, fringe)?;
            segment(mesh, start, end);
            start = end;
            if turn != 0. || dot < 0. {
                start[outer] = stop.edge(mesh, to, fringe)?;
                arc(
                    mesh,
                    stop,
                    fringe,
                    anchor.core,
                    [end[outer], start[outer]],
                    turn.atan2(dot),
                )?;
            }
            tangent = next;
        }
    }
    let end = endpoint(mesh, layer(run[run.len() - 1]), tangent, cap, fringe)?;
    segment(mesh, start, end);
    Some(())
}

pub(super) fn trunk(a: Pos2, b: Pos2, stroke: Stroke) -> Shape {
    let stops = [a, b].map(|pos| Stop {
        pos,
        radius: stroke.width * 0.5,
        color: stroke.color,
    });
    let mut mesh = Mesh::default();
    strip(&mut mesh, &stops, StrokeCap::Round, None);
    Shape::mesh(mesh)
}
