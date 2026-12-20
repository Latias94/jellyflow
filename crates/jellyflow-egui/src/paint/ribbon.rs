//! Screen-space stroke tessellation. Measure before clipping so panning does
//! not change dash phase, taper, or gradient stops.
use super::{Ink, blend, clip_segment, segment_point};
use crate::StrokeCap;
use egui::{Color32, Mesh, Pos2, Rect, Shape, Stroke, Vec2};

#[derive(Clone, Copy)]
struct Stop {
    pos: Pos2,
    radius: f32,
    color: Color32,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paint(
    shapes: &mut Vec<Shape>,
    clip: Rect,
    segments: &[(Pos2, Pos2, f64)],
    ink: &Ink,
    extent: std::ops::Range<f64>,
    phase: f64,
    labels: &[jellyflow::ViewRect],
    origin: Pos2,
) -> bool {
    let std::ops::Range { start, end } = extent;
    if end <= start {
        return false;
    }
    let dash = ink.dash.map(|(on, off)| (f64::from(on), f64::from(off)));
    let phase = dash.map_or(0.0, |(on, off)| {
        if phase.is_finite() {
            phase.rem_euclid(on + off)
        } else {
            0.0
        }
    });
    let cap = ink.style.line_cap.unwrap_or_default();
    let halo = ink
        .halo
        .filter(|h| h.width_px.is_finite() && h.width_px > 0.0)
        .map(|h| h.with_width_px(h.width_px.min(MAX_HALO_WIDTH_PX)));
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
    let mut remaining_dashes = MAX_VISIBLE_DASHES;
    let mut has_visible_geometry = false;
    // Keep the original f64 distance origin for every segment. Splitting in
    // segment-local coordinates also avoids loss of dash phase on long edges.
    let knockout = ink
        .style
        .label_knockout_padding_px
        .filter(|p| p.is_finite() && *p >= 0. && !labels.is_empty());
    let holes: Vec<_> = if let Some(pad) = knockout {
        let radius = ink.width.max(ink.end_width) * 0.5;
        let cap_extent = if cap == StrokeCap::Butt { 0. } else { radius };
        let margin = pad + radius + halo.map_or(0., |h| h.width_px) + cap_extent + 1.;
        labels
            .iter()
            .map(|rect| {
                jellyflow::ViewRect::new(
                    jellyflow::ViewPoint::new(
                        origin.x + rect.origin.x - margin,
                        origin.y + rect.origin.y - margin,
                    ),
                    jellyflow::ViewSize::new(
                        rect.size.width + 2. * margin,
                        rect.size.height + 2. * margin,
                    ),
                )
            })
            .collect()
    } else {
        Vec::new()
    };
    let mut distance = 0.0;
    for &(from, to, length) in segments {
        let base = distance;
        distance += length;
        let Some((lo, hi)) = clip_segment(from, to, clip) else {
            continue;
        };
        let begin = (lo * length).max(start - base);
        let limit = (hi * length).min(end - base);
        if begin >= limit {
            continue;
        }
        let stop = |offset: f64| {
            let t = ((base - start + offset) / (end - start)).clamp(0.0, 1.0) as f32;
            Stop {
                pos: segment_point(from, to, offset / length),
                radius: 0.5 * egui::lerp(ink.width.max(0.0)..=ink.end_width.max(0.0), t),
                color: blend(ink.start, ink.end, t),
            }
        };
        let mut paint_span = |mut cursor: f64, limit: f64| {
            has_visible_geometry |= cursor < limit;
            while cursor < limit && remaining_dashes > 0 {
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
                    if a.pos.distance_sq(b.pos) > 1e-6 {
                        if run
                            .last()
                            .is_some_and(|last| last.pos.distance_sq(a.pos) > 1e-6)
                        {
                            flush(&mut run);
                        }
                        if run.is_empty() {
                            if dash.is_some() {
                                remaining_dashes -= 1;
                            }
                            run.push(a);
                        }
                        if run
                            .last()
                            .is_none_or(|last| last.pos.distance_sq(b.pos) > 1e-6)
                        {
                            run.push(b);
                        }
                    }
                } else {
                    flush(&mut run);
                }
                cursor = next;
            }
        };
        if holes.is_empty() {
            paint_span(begin, limit);
        } else {
            let points = [begin, limit].map(|offset| {
                let p = segment_point(from, to, offset / length);
                jellyflow::ViewPoint::new(p.x, p.y)
            });
            let span = limit - begin;
            for (_, distances) in
                jellyflow::knockout_polyline_spans(&points, &[0., span as f32], &holes)
            {
                let [a, b] = [distances[0], distances[1]].map(|d| {
                    if d == span as f32 {
                        limit
                    } else {
                        begin + f64::from(d)
                    }
                });
                paint_span(a, b);
            }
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
const MAX_HALO_WIDTH_PX: f32 = 64.;
const MAX_VISIBLE_DASHES: usize = 8192;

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
            // Clamp only against an actual cap. An interior neighbor may itself
            // turn in the opposite direction, and two short sides have no miter.
            let before = run[first - 1];
            let after = run[i + 1];
            let short_in = (join.fade - before.pos).dot(prev) < 0.02 * a.pos.distance(before.pos);
            let short_out = (after.pos - join.fade).dot(next) < 0.02 * b.pos.distance(after.pos);
            let cap = match (short_in, short_out) {
                (true, false) if first == 1 => Some((before, prev)),
                (false, true) if i + 2 == run.len() => Some((after, next)),
                _ => None,
            };
            if let Some((end, dir)) = cap {
                join.core = end.pos - dir.rot90() * (sign * end.radius);
                join.fade = end.pos - dir.rot90() * (sign * (end.radius + fringe));
            } else if short_in || short_out {
                join.core = b.pos;
                join.fade = b.pos;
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

// Keep a collapsed inner corner local to the bend, even on a long straight.
fn support_section(
    mesh: &mut Mesh,
    joint: Stop,
    neighbor: Stop,
    normal: Vec2,
    fringe: f32,
) -> Option<[Edge; 2]> {
    let t = (joint.radius + fringe) / joint.pos.distance(neighbor.pos);
    let stop = Stop {
        pos: joint.pos.lerp(neighbor.pos, t),
        radius: egui::lerp(joint.radius..=neighbor.radius, t),
        color: blend(joint.color, neighbor.color, t),
    };
    Some([
        stop.edge(mesh, normal, fringe)?,
        stop.edge(mesh, -normal, fringe)?,
    ])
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
    let mut joins = inner_joins(run, fringe).into_iter().peekable();
    while let Some(join) = joins.next() {
        let i = join.first;
        // Two opposing round fans would cut notches into each other's
        // contours. Bridge the full-width sections on the parallel legs.
        if join.last == i
            && join.core == run[i].pos
            && let Some(other) = joins.peek()
            && other.first == i + 1
            && other.last == i + 1
            && other.core == run[i + 1].pos
            && other.sign != join.sign
        {
            let outgoing = (run[i + 2].pos - run[i + 1].pos).normalized();
            if tangent.dot(outgoing) > 0.999
                && run[i].pos.distance(run[i + 1].pos)
                    <= run[i].radius.min(run[i + 1].radius) + fringe
                && run[i].pos.distance(run[i - 1].pos) > 2. * (run[i].radius + fringe)
                && run[i + 1].pos.distance(run[i + 2].pos) > 2. * (run[i + 1].radius + fringe)
            {
                let before = support_section(
                    mesh,
                    layer(run[i]),
                    layer(run[i - 1]),
                    tangent.rot90(),
                    fringe,
                )?;
                let after = support_section(
                    mesh,
                    layer(run[i + 1]),
                    layer(run[i + 2]),
                    outgoing.rot90(),
                    fringe,
                )?;
                segment(mesh, start, before);
                segment(mesh, before, after);
                start = after;
                tangent = outgoing;
                joins.next();
                continue;
            }
        }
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
            let collapsed = join.core == stop.pos && dot > -0.2;
            let span = 2. * (stop.radius + fringe);
            if collapsed && stop.pos.distance(run[i - 1].pos) > span {
                let section =
                    support_section(mesh, stop, layer(run[i - 1]), tangent.rot90(), fringe)?;
                segment(mesh, start, section);
                start = section;
            }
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
                    (turn + 0.0).atan2(dot),
                )?;
            }
            if collapsed && stop.pos.distance(run[i + 1].pos) > span {
                let section = support_section(mesh, stop, layer(run[i + 1]), next.rot90(), fringe)?;
                segment(mesh, start, section);
                start = section;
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

pub(super) struct Fork {
    joint: Pos2,
    stroke: Stroke,
    pub stem: Option<Pos2>,
    pub arms: Vec<Pos2>,
}

impl Fork {
    pub fn new(joint: Pos2, stroke: Stroke) -> Self {
        Self {
            joint,
            stroke,
            stem: None,
            arms: Vec::new(),
        }
    }

    pub fn shape(self) -> Shape {
        let stop = |pos| Stop {
            pos,
            radius: self.stroke.width * 0.5,
            color: self.stroke.color,
        };
        let mut mesh = Mesh::default();
        match (self.stem, self.arms.as_slice()) {
            (Some(stem), &[a, b]) => {
                if tee(&mut mesh, stop(self.joint), stem, a, b).is_none() {
                    return Shape::Noop;
                }
            }
            (Some(stem), &[arm]) => strip(
                &mut mesh,
                &[stem, self.joint, arm].map(stop),
                StrokeCap::Round,
                None,
            ),
            (None, &[a, b]) => return trunk(a, b, self.stroke),
            (Some(end), []) | (None, &[end]) => return trunk(self.joint, end, self.stroke),
            _ => return Shape::Noop,
        }
        Shape::mesh(mesh)
    }
}

// Tile the T with three arms and a central triangle. Shared inner corners
// keep both the solid fill and the AA fringe single-covered at the junction.
fn tee(mesh: &mut Mesh, joint: Stop, stem: Pos2, mut a: Pos2, mut b: Pos2) -> Option<()> {
    let axis = (stem - joint.pos).normalized();
    let normal = axis.rot90();
    if (a - joint.pos).dot(normal) < 0. {
        std::mem::swap(&mut a, &mut b);
    }
    let corner = |mesh: &mut Mesh, arm: Pos2, side: Vec2| {
        let at = |r: f32| {
            joint.pos
                + axis * r.min(stem.distance(joint.pos))
                + side * r.min(arm.distance(joint.pos))
        };
        Some(Edge {
            core: vertex(mesh, at(joint.radius), joint.color)?,
            fade: vertex(mesh, at(joint.radius + AA), Color32::TRANSPARENT)?,
        })
    };
    let left = corner(mesh, a, normal)?;
    let right = corner(mesh, b, -normal)?;
    let back = joint.edge(mesh, -axis, AA)?;
    mesh.add_triangle(back.core, left.core, right.core);
    for (pos, dir, start) in [
        (stem, axis, [left, right]),
        (a, normal, [back, left]),
        (b, -normal, [right, back]),
    ] {
        let end = endpoint(mesh, Stop { pos, ..joint }, dir, StrokeCap::Round, AA)?;
        segment(mesh, start, end);
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::EdgeStyle;
    use egui::{pos2, vec2};
    use jellyflow::EdgeMarkerKind;

    fn ink() -> Ink {
        Ink {
            style: EdgeStyle::default().with_line_cap(StrokeCap::Butt),
            halo: None,
            marker_color: None,
            width: 12.,
            end_width: 12.,
            start: Color32::BLUE,
            end: Color32::BLUE,
            dash: None,
            markers: [EdgeMarkerKind::None; 2],
            target_backoff: 0.,
        }
    }

    fn draw(points: &[Pos2], clip: Rect, ink: &Ink) -> Vec<Shape> {
        let segments: Vec<_> = points
            .windows(2)
            .map(|p| (p[0], p[1], super::super::segment_length(p[0], p[1])))
            .collect();
        let mut shapes = vec![];
        let total = segments.iter().map(|s| s.2).sum();
        paint(
            &mut shapes,
            clip,
            &segments,
            ink,
            0.0..total,
            0.,
            &[],
            Pos2::ZERO,
        );
        shapes
    }

    #[test]
    fn cardinal_reversals_sweep_outward() {
        let joint = pos2(100., 100.);
        for dir in [Vec2::X, -Vec2::X, -Vec2::Y, Vec2::Y] {
            let a = joint - dir * 50.;
            let shapes = draw(&[a, joint, a], Rect::EVERYTHING, &ink());
            let [Shape::Mesh(mesh)] = shapes.as_slice() else {
                panic!()
            };
            let reach = mesh
                .vertices
                .iter()
                .filter(|v| v.color.a() != 0)
                .map(|v| (v.pos - joint).dot(dir))
                .fold(0.0_f32, f32::max);
            assert!((5.9..=6.01).contains(&reach), "{dir:?}: {reach}");
        }
    }

    #[test]
    fn short_corners_collapse_locally_and_leave_straights_full_width() {
        let run = [pos2(-1., 0.), Pos2::ZERO, pos2(0., 1.)].map(|pos| Stop {
            pos,
            radius: 6.,
            color: Color32::BLUE,
        });
        let join = &inner_joins(&run, AA)[0];
        assert_eq!((join.core, join.fade), (Pos2::ZERO, Pos2::ZERO));

        let points = [pos2(0., 0.), pos2(100., 0.), pos2(100., 1.), pos2(200., 1.)];
        let shapes = draw(&points, Rect::EVERYTHING, &ink());
        let [Shape::Mesh(mesh)] = shapes.as_slice() else {
            panic!()
        };
        // No inward-facing arc may notch the short transition.
        assert!(
            mesh.vertices
                .iter()
                .filter(|v| v.color.a() > 0)
                .all(|v| v.pos.y <= -5. || v.pos.y >= 6.)
        );
        for (x, y) in [(100. - 6. - AA, 0.), (100. + 6. + AA, 1.)] {
            for side in [-6., 6.] {
                assert!(
                    mesh.vertices
                        .iter()
                        .any(|v| v.pos.distance(pos2(x, y + side)) < 0.001)
                );
            }
        }
    }

    #[test]
    fn huge_halos_clip_before_stepping_and_keep_pixel_dash_phase() {
        let clip = Rect::from_min_size(Pos2::ZERO, vec2(200., 100.));
        let points = [pos2(-268_435_456., 50.), pos2(1_000_003., 50.)];
        for width in [1_000_000., f32::MAX] {
            let mut ink = ink();
            ink.dash = Some((1., 1.));
            ink.halo = Some(crate::EdgeHalo::new(Color32::GOLD, width));
            let shapes = draw(&points, clip, &ink);
            let [Shape::Mesh(glow), Shape::Mesh(stroke)] = shapes.as_slice() else {
                panic!()
            };
            for mesh in [glow, stroke] {
                assert!(mesh.is_valid() && mesh.vertices.len() < 30_000);
                assert!(
                    mesh.vertices
                        .iter()
                        .all(|v| v.pos.is_finite() && clip.expand(150.).contains(v.pos))
                );
            }
            for x in 0..200 {
                assert!(
                    stroke
                        .vertices
                        .iter()
                        .any(|v| v.color == Color32::BLUE && (v.pos.x - x as f32).abs() < 0.001)
                );
            }
        }
    }

    #[test]
    fn near_duplicate_stops_and_subpixel_trunks_do_not_emit_zero_length_segments() {
        let start = pos2(0., 0.);
        let joint = pos2(10., 0.);
        let end = pos2(20., 0.);
        let expected = draw(&[start, joint, end], Rect::EVERYTHING, &ink());
        assert_eq!(
            draw(
                &[start, joint, pos2(10.0001, 0.), joint, end],
                Rect::EVERYTHING,
                &ink()
            ),
            expected
        );
        assert!(draw(&[start, pos2(0.0005, 0.)], Rect::EVERYTHING, &ink()).is_empty());
    }
}
