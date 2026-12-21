//! Screen-space stroke tessellation. Measure before clipping so panning does
//! not change dash phase, taper, or gradient stops.
use super::{Ink, blend, screen_clip, view_point};
use egui::{Color32, Mesh, Pos2, Rect, Shape, Stroke, Vec2, pos2};
use jellyflow::{
    MAX_HALO_WIDTH_PX, MAX_VISIBLE_DASHES, StrokeCap, ViewPoint, ViewRect, expand_knockout_rects,
    knockout_margin_px, ribbon_outer_arc_steps, segments_intersect_rect,
    solve_ribbon_joins_with_fringe, walk_visible_stroke_runs,
};

#[derive(Clone, Copy)]
struct Stop {
    pos: Pos2,
    radius: f32,
    color: Color32,
}

pub(super) struct RibbonPaintStyle<'a> {
    pub ink: &'a Ink,
    pub phase: f64,
    pub labels: &'a [ViewRect],
    pub origin: Pos2,
    pub simplified: bool,
}

pub(super) fn paint(
    shapes: &mut Vec<Shape>,
    clip: Rect,
    segments: &[(ViewPoint, ViewPoint, f64)],
    interval: &jellyflow::EdgeStrokeInterval,
    style: RibbonPaintStyle<'_>,
) -> bool {
    let RibbonPaintStyle {
        ink,
        phase,
        labels,
        origin,
        simplified,
    } = style;
    let cap = ink.style.line_cap.unwrap_or_default();
    let halo = ink
        .halo
        .filter(|h| h.width_px.is_finite() && h.width_px > 0.0)
        .map(|h| h.with_width(h.width_px.min(MAX_HALO_WIDTH_PX)));
    let clip = clip.expand(ink.width.max(ink.end_width) + halo.map_or(AA, |h| h.width_px.max(AA)));

    let mut holes = Vec::new();
    if let Some(pad) = ink
        .style
        .label_knockout_padding_px
        .filter(|p| p.is_finite() && *p >= 0.)
    {
        let margin = knockout_margin_px(
            pad,
            ink.width.max(ink.end_width) * 0.5,
            halo.map_or(0., |h| h.width_px),
            cap,
        );
        holes = expand_knockout_rects(labels, margin);
        for rect in &mut holes {
            rect.origin.x += origin.x;
            rect.origin.y += origin.y;
        }
    }
    let clip = screen_clip(clip);
    if simplified {
        return walk_visible_stroke_runs(
            segments,
            interval.shaft.clone(),
            clip,
            &holes,
            None,
            0.0,
            MAX_VISIBLE_DASHES,
            |samples| {
                let points: Vec<_> = samples.iter().map(|s| pos2(s.point.x, s.point.y)).collect();
                let width = (ink.width + ink.end_width) * 0.5;
                if let Some(halo) = halo {
                    shapes.push(Shape::line(
                        points.clone(),
                        Stroke::new(width + 2.0 * halo.width_px, halo.color),
                    ));
                }
                shapes.push(Shape::line(
                    points,
                    Stroke::new(width, blend(ink.start, ink.end, 0.5)),
                ));
            },
        );
    }
    let mut stroke = Mesh::default();
    let mut glow = Mesh::default();
    let mut run = Vec::<Stop>::new();
    let emitted = walk_visible_stroke_runs(
        segments,
        interval.shaft.clone(),
        clip,
        &holes,
        ink.dash,
        phase,
        MAX_VISIBLE_DASHES,
        |samples| {
            run.clear();
            for sample in samples {
                let pos = pos2(sample.point.x, sample.point.y);
                if run
                    .last()
                    .is_some_and(|prev| prev.pos.distance_sq(pos) <= 1e-6)
                {
                    continue;
                }
                let t = interval.progress(sample.distance_px) as f32;
                run.push(Stop {
                    pos,
                    radius: 0.5 * (ink.width + (ink.end_width - ink.width) * t),
                    color: blend(ink.start, ink.end, t),
                });
            }
            if run.len() >= 2 {
                if let Some(halo) = halo {
                    strip(&mut glow, &run, StrokeCap::Round, Some(halo));
                }
                strip(&mut stroke, &run, cap, None);
            }
        },
    );
    for mesh in [glow, stroke] {
        if !mesh.is_empty() {
            shapes.push(Shape::mesh(mesh));
        }
    }
    // A short visible shaft may be entirely in a gap on this animation frame.
    emitted
        || (ink.style.animated
            && ink.dash.is_some()
            && segments_intersect_rect(segments, interval.shaft.clone(), clip, &holes))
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
    let steps = ribbon_outer_arc_steps(angle, stop.radius + fringe);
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
    t: f32,
) -> Option<[Edge; 2]> {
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
    let groups = if run.len() > 2 {
        let (points, radii): (Vec<_>, Vec<_>) =
            run.iter().map(|s| (view_point(s.pos), s.radius)).unzip();
        solve_ribbon_joins_with_fringe(&points, &radii, fringe)
    } else {
        Vec::new()
    };
    let mut joins = groups.into_iter();
    while let Some(join) = joins.next() {
        if join.bridge_to_next {
            let other = joins.next()?;
            let i = join.last;
            let j = other.last;
            let outgoing = (run[j + 1].pos - run[j].pos).normalized();
            let before = support_section(
                mesh,
                layer(run[i]),
                layer(run[i - 1]),
                tangent.rot90(),
                fringe,
                join.support_before?,
            )?;
            let after = support_section(
                mesh,
                layer(run[j]),
                layer(run[j + 1]),
                outgoing.rot90(),
                fringe,
                other.support_after?,
            )?;
            segment(mesh, start, before);
            segment(mesh, before, after);
            start = after;
            tangent = outgoing;
            continue;
        }
        let anchor = Edge {
            core: vertex(
                mesh,
                pos2(join.core.x, join.core.y),
                layer(run[join.first]).color,
            )?,
            fade: vertex(mesh, pos2(join.fade.x, join.fade.y), Color32::TRANSPARENT)?,
        };
        let outer = usize::from(join.sign < 0.);
        for i in join.first..=join.last {
            let stop = layer(run[i]);
            let next = (run[i + 1].pos - stop.pos).normalized();
            let turn = tangent.x * next.y - tangent.y * next.x;
            let dot = tangent.dot(next);
            if i == join.last
                && let Some(t) = join.support_before
            {
                let section =
                    support_section(mesh, stop, layer(run[i - 1]), tangent.rot90(), fringe, t)?;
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
            if i == join.last
                && let Some(t) = join.support_after
            {
                let section =
                    support_section(mesh, stop, layer(run[i + 1]), next.rot90(), fringe, t)?;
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
            marker_fill: Color32::TRANSPARENT,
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
            .map(|p| super::super::stroke_segment(p[0], p[1]))
            .collect();
        let mut shapes = vec![];
        let total = segments.iter().map(|s| s.2).sum();
        paint(
            &mut shapes,
            clip,
            &segments,
            &super::super::tests::untrimmed(total),
            RibbonPaintStyle {
                ink,
                phase: 0.,
                labels: &[],
                origin: Pos2::ZERO,
                simplified: false,
            },
        );
        shapes
    }

    #[test]
    fn forward_dash_phase_starts_at_the_path_origin_and_keeps_gaps_animated() {
        let mut ink = ink();
        ink.dash = Some(jellyflow::DEFAULT_ANIMATED_DASH_PATTERN);
        ink.style = ink.style.with_animated(1.);
        let segments = [super::super::stroke_segment(Pos2::ZERO, pos2(40., 0.))];
        let render = |start, end| {
            let mut shapes = Vec::new();
            assert!(paint(
                &mut shapes,
                Rect::EVERYTHING,
                &segments,
                &jellyflow::resolve_edge_stroke_interval(
                    40.,
                    start,
                    40. - end,
                    1.,
                    1.,
                    EdgeMarkerKind::None,
                    EdgeMarkerKind::None
                )
                .unwrap(),
                RibbonPaintStyle {
                    ink: &ink,
                    phase: 3.,
                    labels: &[],
                    origin: Pos2::ZERO,
                    simplified: false
                }
            ));
            shapes
        };
        assert!(render(12., 16.).is_empty());
        let shapes = render(5., 21.);
        let [Shape::Mesh(mesh)] = shapes.as_slice() else {
            panic!()
        };
        let xs: Vec<_> = mesh
            .vertices
            .iter()
            .filter(|v| v.color == ink.start)
            .map(|v| v.pos.x)
            .collect();
        assert_eq!(xs, [5., 5., 11., 11., 17., 17., 21., 21.]);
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
        let points = [pos2(-1., 0.), Pos2::ZERO, pos2(0., 1.)].map(view_point);
        let join = solve_ribbon_joins_with_fringe(&points, &[6.; 3], AA)[0];
        assert_eq!((join.core, join.fade), (points[1], points[1]));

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
