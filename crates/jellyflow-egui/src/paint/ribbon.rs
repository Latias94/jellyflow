//! Screen-space stroke tessellation. Measure before clipping so panning does
//! not change dash phase, taper, or gradient stops.
use super::{Ink, blend, screen_clip, view_point};
use egui::{Color32, Mesh, Pos2, Rect, Shape, Stroke, Vec2, pos2};
use jellyflow::{
    MAX_HALO_WIDTH_PX, MAX_VISIBLE_DASHES, RibbonScratch, StrokeCap, ViewPoint, ViewRect,
    expand_knockout_rects, knockout_margin_px, segments_intersect_rect,
    solve_ribbon_joins_with_fringe, walk_visible_stroke_runs_with_gaps,
};

#[derive(Clone, Copy)]
struct Stop {
    pos: Pos2,
    radius: f32,
    color: Color32,
    pixels_per_point: f32,
}

#[derive(Default)]
pub(super) struct Scratch {
    solver: RibbonScratch,
    run: Vec<Stop>,
    glow: Mesh,
    stroke: Mesh,
    points: Vec<ViewPoint>,
    radii: Vec<f32>,
}

// Each shape list belongs to one clipped painter. Only its tail may be
// extended, so a marker or simplified path automatically ends the batch.
fn append_mesh(shapes: &mut Vec<Shape>, mesh: &mut Mesh) {
    if mesh.is_empty() {
        return;
    }
    if let Some(Shape::Mesh(tail)) = shapes.last_mut()
        && tail.texture_id == mesh.texture_id
        && let Some(batch) = std::sync::Arc::get_mut(tail)
    {
        batch.append_ref(mesh);
    } else {
        shapes.push(Shape::mesh(std::mem::take(mesh)));
    }
}

pub(super) struct RibbonPaintStyle<'a> {
    pub debug_knockouts: Option<&'a mut Vec<ViewRect>>,
    pub gaps: &'a [std::ops::Range<f64>],
    pub pixels_per_point: f32,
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
    scratch: &mut Scratch,
    style: RibbonPaintStyle<'_>,
) -> bool {
    let RibbonPaintStyle {
        debug_knockouts,
        ink,
        phase,
        labels,
        origin,
        simplified,
        gaps,
        pixels_per_point,
    } = style;
    let cap = ink.style.cap.unwrap_or_default();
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
        if let Some(debug) = debug_knockouts {
            debug.extend_from_slice(&holes);
        }
        for rect in &mut holes {
            rect.origin.x += origin.x;
            rect.origin.y += origin.y;
        }
    }
    let clip = screen_clip(clip);
    if simplified {
        return walk_visible_stroke_runs_with_gaps(
            segments,
            interval.shaft.clone(),
            clip,
            &holes,
            gaps,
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
    let Scratch {
        solver,
        run,
        glow,
        stroke,
        points,
        radii,
    } = scratch;
    stroke.clear();
    glow.clear();
    let radius_at = |d| 0.5 * egui::lerp(ink.width..=ink.end_width, interval.progress(d) as f32);
    let emitted = walk_visible_stroke_runs_with_gaps(
        segments,
        interval.shaft.clone(),
        clip,
        &holes,
        gaps,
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
                    radius: radius_at(sample.distance_px),
                    pixels_per_point,
                    color: blend(ink.start, ink.end, t),
                });
            }
            if run.len() < 2 {
                return;
            }
            let mut draw = |sections: &[jellyflow::RibbonSection]| {
                if let Some(halo) = halo {
                    strip(
                        glow,
                        run,
                        StrokeCap::Round,
                        Some(halo),
                        sections,
                        points,
                        radii,
                    );
                }
                strip(stroke, run, cap, None, sections, points, radii);
            };
            // Long legs cannot fold or share a miter (the core limits miter
            // reach to sqrt(1.2/0.8) radii per end). Solve both layers once.
            // Tight corners need core's fringe-aware clearance and supports.
            let clearance = 2.6
                * (ink.width.max(ink.end_width) * 0.5 + halo.map_or(AA, |h| h.width_px.max(AA)));
            if run.len() > 2
                && run.len() == samples.len()
                && run
                    .windows(2)
                    .all(|w| w[0].pos.distance(w[1].pos) > clearance)
            {
                jellyflow::stroke::ribbon::solve_strip_with_scratch(
                    samples, cap, &radius_at, &mut draw, solver,
                );
            } else {
                draw(&[]);
            }
        },
    );
    append_mesh(shapes, glow);
    append_mesh(shapes, stroke);
    // A short visible shaft may be entirely in a gap on this animation frame.
    emitted
        || (ink.style.animated
            && ink.dash.is_some()
            && if gaps.is_empty() {
                segments_intersect_rect(segments, interval.shaft.clone(), clip, &holes)
            } else {
                walk_visible_stroke_runs_with_gaps(
                    segments,
                    interval.shaft.clone(),
                    clip,
                    &holes,
                    gaps,
                    None,
                    0.,
                    MAX_VISIBLE_DASHES,
                    |_| {},
                )
            })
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

fn arc_steps(angle: f32, outer_radius: f32, fringe: f32, pixels_per_point: f32) -> usize {
    // Chord sagitta r * (1 - cos(theta / 2)) <= 0.09 physical pixels
    // and at most a quarter of the fringe. Use asin for small angles.
    let error = (0.09 / pixels_per_point).min(fringe * 0.25);
    let step = 4.0 * (error / (2.0 * outer_radius)).clamp(0.0, 0.5).sqrt().asin();
    let n = (angle.abs() / step).ceil().clamp(1.0, 256.0) as usize;
    if angle.abs() == std::f32::consts::PI {
        n.next_multiple_of(2)
    } else {
        n
    }
}

// Share boundary vertices between the arc, quads and AA fringe.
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
    let steps = arc_steps(angle, stop.radius + fringe, fringe, stop.pixels_per_point);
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

fn strip(
    mesh: &mut Mesh,
    run: &[Stop],
    cap: StrokeCap,
    halo: Option<crate::EdgeHalo>,
    sections: &[jellyflow::RibbonSection],
    points: &mut Vec<ViewPoint>,
    radii: &mut Vec<f32>,
) {
    let vertices = mesh.vertices.len();
    let indices = mesh.indices.len();
    if try_strip(mesh, run, cap, halo, sections, points, radii).is_none() {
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
        pixels_per_point: joint.pixels_per_point,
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
    sections: &[jellyflow::RibbonSection],
    points: &mut Vec<ViewPoint>,
    radii: &mut Vec<f32>,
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
    let groups = if run.len() > 2 && sections.is_empty() {
        points.clear();
        radii.clear();
        points.extend(run.iter().map(|s| view_point(s.pos)));
        radii.extend(run.iter().map(|s| s.radius));
        solve_ribbon_joins_with_fringe(points, radii, fringe)
    } else {
        Vec::new()
    };
    let mut joins = groups.into_iter();
    // A fan has one inner anchor and multiple outer points at the same
    // distance. Rebuild only its outer arc at the current display density.
    let fans = sections
        .chunk_by(|a, b| a.distance_px == b.distance_px)
        .skip(1)
        .take(run.len() - 2);
    for (i, fan) in (1..).zip(fans) {
        let stop = layer(run[i]);
        let next = (run[i + 1].pos - stop.pos).normalized();
        let turn = tangent.x * next.y - tangent.y * next.x;
        let outer = usize::from(turn < 0.0);
        let sign = if outer == 0 { 1.0 } else { -1.0 };
        let inner = [fan[0].left, fan[0].right][outer];
        let pos = pos2(inner.x, inner.y);
        let anchor = Edge {
            core: vertex(mesh, pos, stop.color)?,
            fade: vertex(
                mesh,
                pos + (pos - stop.pos) * (fringe / stop.radius),
                Color32::TRANSPARENT,
            )?,
        };
        let mut end = [anchor; 2];
        end[outer] = stop.edge(mesh, tangent.rot90() * sign, fringe)?;
        segment(mesh, start, end);
        start = end;
        if fan.len() > 1 {
            start[outer] = stop.edge(mesh, next.rot90() * sign, fringe)?;
            arc(
                mesh,
                stop,
                fringe,
                anchor.core,
                [end[outer], start[outer]],
                (turn + 0.).atan2(tangent.dot(next)),
            )?;
        }
        tangent = next;
    }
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

pub(super) fn trunk(a: Pos2, b: Pos2, stroke: Stroke, pixels_per_point: f32) -> Shape {
    let stops = [a, b].map(|pos| Stop {
        pos,
        pixels_per_point,
        radius: stroke.width * 0.5,
        color: stroke.color,
    });
    let mut mesh = Mesh::default();
    strip(
        &mut mesh,
        &stops,
        StrokeCap::Round,
        None,
        &[],
        &mut Vec::new(),
        &mut Vec::new(),
    );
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

    pub fn shape(self, pixels_per_point: f32) -> Shape {
        let stop = |pos| Stop {
            pos,
            pixels_per_point,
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
                &[],
                &mut Vec::new(),
                &mut Vec::new(),
            ),
            (None, &[a, b]) => return trunk(a, b, self.stroke, pixels_per_point),
            (Some(end), []) | (None, &[end]) => {
                return trunk(self.joint, end, self.stroke, pixels_per_point);
            }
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

    #[test]
    fn different_textures_and_intervening_paths_end_batches() {
        let mut shapes = Vec::new();
        let mut square = Mesh::default();
        square.add_colored_rect(
            Rect::from_min_size(Pos2::ZERO, Vec2::splat(4.)),
            Color32::BLUE,
        );
        for id in [1, 1, 2, 1] {
            let mut mesh = square.clone();
            mesh.texture_id = egui::TextureId::User(id);
            append_mesh(&mut shapes, &mut mesh);
        }
        shapes.push(Shape::line_segment(
            [Pos2::ZERO, pos2(2., 2.)],
            Stroke::new(1., Color32::RED),
        ));
        square.texture_id = egui::TextureId::User(1);
        append_mesh(&mut shapes, &mut square);
        let [
            Shape::Mesh(a),
            Shape::Mesh(b),
            Shape::Mesh(c),
            Shape::LineSegment { .. },
            Shape::Mesh(d),
        ] = shapes.as_slice()
        else {
            panic!("invalid batch boundaries")
        };
        assert_eq!([a, b, c, d].map(|m| m.indices.len()), [12, 6, 6, 6]);
        assert!([a, b, c, d].iter().all(|m| m.is_valid()));
    }

    #[test]
    fn fan_density_tracks_physical_chord_error_and_fringe() {
        let pi = std::f32::consts::PI;
        assert!(arc_steps(pi, 1.5, AA, 1.) < 15);
        assert!(arc_steps(pi, 120., AA, 3.) > arc_steps(pi, 120., AA, 1.));
        for radius in [1., 6., 64., 192.] {
            for ppp in [1., 1.25, 2., 4.] {
                for fringe in [0.1, AA, 4.] {
                    let steps = arc_steps(pi, radius, fringe, ppp) as f32;
                    let error = radius * (1. - (pi / (2. * steps)).cos());
                    assert!(error * ppp <= 0.0901 && error <= fringe * 0.25 + 0.0001);
                }
            }
        }
    }

    fn ink() -> Ink {
        Ink {
            style: EdgeStyle::default().with_cap(StrokeCap::Butt),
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
            &mut Scratch::default(),
            RibbonPaintStyle {
                debug_knockouts: None,
                gaps: &[],
                pixels_per_point: 1.,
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
                &mut Scratch::default(),
                RibbonPaintStyle {
                    debug_knockouts: None,
                    gaps: &[],
                    pixels_per_point: 1.,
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
            let [Shape::Mesh(stroke)] = shapes.as_slice() else {
                panic!()
            };
            assert!(stroke.is_valid());
            let split = stroke
                .vertices
                .iter()
                .position(|v| v.color == Color32::BLUE)
                .unwrap();
            let (glow, shaft) = stroke.vertices.split_at(split);
            assert!(glow.iter().any(|v| v.color == Color32::GOLD));
            assert!(!shaft.iter().any(|v| v.color == Color32::GOLD));
            for part in [glow, shaft] {
                assert!(part.len() < 30_000);
                assert!(
                    part.iter()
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
