//! Indexed ribbon tessellation. The renderer interpolates progress and multiplies alpha by coverage.
use crate::stroke::ribbon::Vector;
use crate::{RibbonScratch, StrokeCap, StrokeSample, ViewPoint, solve_ribbon_joins_with_scratch};
use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RibbonVertex {
    pub pos: ViewPoint,
    pub progress: f32,
    pub coverage: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct RibbonMeshOptions<'a> {
    pub pixels_per_point: f32,
    /// Logical fringe width, zero for backends supplying their own AA.
    pub fringe_px: f32,
    /// Optional longitudinal fringe override for `StrokeCap::Butt` caps (e.g. `Some(0.0)` for
    /// crossing cuts). `Square` and `Round` caps always use `fringe_px`. When `None`, `Butt`
    /// caps clamp longitudinal extrusion so wide halos never protrude into crossing gaps.
    pub cap_fringe_px: Option<f32>,
    pub caps: [StrokeCap; 2],
    /// Start and end radii over the original path, overridden by per-sample radii.
    pub half_widths: [f32; 2],
    pub per_point_half_width: Option<&'a [f32]>,
}
impl Default for RibbonMeshOptions<'_> {
    fn default() -> Self {
        Self {
            pixels_per_point: 1.,
            fringe_px: 0.65,
            cap_fringe_px: None,
            caps: [StrokeCap::Round; 2],
            half_widths: [1.; 2],
            per_point_half_width: None,
        }
    }
}
impl RibbonMeshOptions<'_> {
    fn valid(self) -> bool {
        self.pixels_per_point.is_finite()
            && self.pixels_per_point > 0.
            && self.fringe_px.is_finite()
            && self.fringe_px >= 0.
            && self.cap_fringe_px.is_none_or(|f| f.is_finite() && f >= 0.)
    }
}

#[derive(Debug, Default)]
pub struct RibbonMeshBuilder {
    solver: RibbonScratch,
    run: Vec<Stop>,
    points: Vec<ViewPoint>,
    radii: Vec<f32>,
}

impl RibbonMeshBuilder {
    /// Append one continuous strip. Invalid geometry and index overflow leave both buffers unchanged.
    pub fn append(
        &mut self,
        samples: &[StrokeSample],
        path: Range<f64>,
        options: RibbonMeshOptions<'_>,
        vertices: &mut Vec<RibbonVertex>,
        indices: &mut Vec<u32>,
    ) -> bool {
        let len = path.end - path.start;
        if !options.valid()
            || !len.is_finite()
            || len <= 0.
            || options
                .per_point_half_width
                .is_some_and(|w| w.len() != samples.len())
        {
            return false;
        }
        self.run.clear();
        self.points.clear();
        self.radii.clear();
        for (i, s) in samples.iter().enumerate() {
            let progress = ((s.distance_px - path.start) / len).clamp(0., 1.) as f32;
            let [a, b] = options.half_widths;
            let radius = options
                .per_point_half_width
                .map_or_else(|| a * (1. - progress) + b * progress, |w| w[i]);
            if !s.point.is_finite()
                || !s.distance_px.is_finite()
                || radius < 0.
                || !(radius + options.fringe_px).is_finite()
            {
                return false;
            }
            if let Some(last) = self.run.last() {
                let d = last.pos.distance_to(s.point);
                if !d.is_finite() || samples[i - 1].distance_px > s.distance_px {
                    return false;
                }
                if d <= 0.001 {
                    continue;
                }
            }
            self.run.push(Stop {
                pos: s.point,
                radius,
                progress,
                pixels_per_point: options.pixels_per_point,
            });
            self.points.push(s.point);
            self.radii.push(radius);
        }
        if self.run.len() < 2 || !self.radii.iter().any(|&r| r > 0.) {
            return false;
        }
        let joins = solve_ribbon_joins_with_scratch(
            &self.points,
            &self.radii,
            options.fringe_px,
            &mut self.solver,
        );
        if self.run.len() > 2 && joins.is_empty() {
            return false;
        }
        append_mesh(vertices, indices, |mesh| {
            try_strip(
                mesh,
                &self.run,
                options.caps,
                options.fringe_px,
                options.cap_fringe_px,
                joins,
            )
        })
    }
    /// Tile a perpendicular T junction once, avoiding dark overlap on translucent forks.
    /// Uses a uniform first half-width and round caps at the three outer ends.
    pub fn append_fork(
        &mut self,
        joint: ViewPoint,
        stem: ViewPoint,
        arms: [ViewPoint; 2],
        options: RibbonMeshOptions<'_>,
        vertices: &mut Vec<RibbonVertex>,
        indices: &mut Vec<u32>,
    ) -> bool {
        let radius = options.half_widths[0];
        if !options.valid() || radius <= 0. || !(radius + options.fringe_px).is_finite() {
            return false;
        }
        let stop = Stop {
            pos: joint,
            radius,
            progress: 0.,
            pixels_per_point: options.pixels_per_point,
        };
        append_mesh(vertices, indices, |mesh| {
            tee(mesh, stop, stem, arms[0], arms[1], options.fringe_px)
        })
    }
}

#[derive(Debug, Clone, Copy)]
struct Stop {
    pos: ViewPoint,
    radius: f32,
    progress: f32,
    pixels_per_point: f32,
}
struct Mesh<'a> {
    vertices: &'a mut Vec<RibbonVertex>,
    indices: &'a mut Vec<u32>,
}
impl Mesh<'_> {
    fn add_triangle(&mut self, a: u32, b: u32, c: u32) {
        self.indices.extend([a, b, c]);
    }
}
fn append_mesh(
    vertices: &mut Vec<RibbonVertex>,
    indices: &mut Vec<u32>,
    build: impl FnOnce(&mut Mesh<'_>) -> Option<()>,
) -> bool {
    let (v, i) = (vertices.len(), indices.len());
    if build(&mut Mesh { vertices, indices }).is_none() {
        vertices.truncate(v);
        indices.truncate(i);
        return false;
    }
    true
}
fn vertex(mesh: &mut Mesh<'_>, pos: ViewPoint, progress: f32, coverage: f32) -> Option<u32> {
    if !pos.is_finite() {
        return None;
    }
    let index = u32::try_from(mesh.vertices.len()).ok()?;
    mesh.vertices.push(RibbonVertex {
        pos,
        progress,
        coverage,
    });
    Some(index)
}
fn unit(a: ViewPoint, b: ViewPoint) -> Option<Vector> {
    let len = a.distance_to(b);
    if len <= 0. || !len.is_finite() {
        return None;
    }
    Some(Vector::between(a, b).scaled(1. / len))
}
#[derive(Clone, Copy)]
struct Edge {
    core: u32,
    fade: u32,
}
impl Stop {
    fn edge(self, mesh: &mut Mesh<'_>, dir: Vector, fringe: f32) -> Option<Edge> {
        let core = vertex(mesh, dir.along(self.pos, self.radius), self.progress, 1.)?;
        let fade = if fringe == 0. {
            core
        } else {
            vertex(
                mesh,
                dir.along(self.pos, self.radius + fringe),
                self.progress,
                0.,
            )?
        };
        Some(Edge { core, fade })
    }
}
fn feather(mesh: &mut Mesh<'_>, a: Edge, b: Edge) {
    if a.core != a.fade {
        mesh.add_triangle(a.core, a.fade, b.core);
    }
    if b.core != b.fade {
        mesh.add_triangle(b.core, a.fade, b.fade);
    }
}

fn segment(mesh: &mut Mesh<'_>, [a, b]: [Edge; 2], [c, d]: [Edge; 2]) {
    mesh.add_triangle(a.core, c.core, b.core);
    mesh.add_triangle(b.core, c.core, d.core);
    feather(mesh, a, c);
    feather(mesh, d, b);
}

fn arc_steps(angle: f32, outer_radius: f32, fringe: f32, pixels_per_point: f32) -> usize {
    // Chord sagitta r * (1 - cos(theta / 2)) <= 0.09 physical pixels
    // and at most a quarter of the fringe. Use asin for small angles.
    let error = if fringe > 0. {
        (0.09 / pixels_per_point).min(fringe * 0.25)
    } else {
        0.09 / pixels_per_point
    };
    if outer_radius == 0. {
        return 1;
    }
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
    mesh: &mut Mesh<'_>,
    stop: Stop,
    fringe: f32,
    anchor: u32,
    direction: Vector,
    ends: [Edge; 2],
    angle: f32,
) -> Option<()> {
    let [start, end] = ends;
    if stop.radius == 0. && fringe == 0. {
        return Some(());
    }
    let steps = arc_steps(angle, stop.radius + fringe, fringe, stop.pixels_per_point);
    let mut prev = start;
    for i in 1..=steps {
        let next = if i == steps {
            end
        } else {
            stop.edge(
                mesh,
                direction.rotated(angle * i as f32 / steps as f32),
                fringe,
            )?
        };
        let (a, b) = if angle > 0. {
            (prev, next)
        } else {
            (next, prev)
        };
        if stop.radius > 0. {
            mesh.add_triangle(anchor, a.core, b.core);
            feather(mesh, a, b);
        } else {
            mesh.add_triangle(b.core, a.fade, b.fade);
        }
        prev = next;
    }
    Some(())
}

fn endpoint(
    mesh: &mut Mesh<'_>,
    mut stop: Stop,
    outward: Vector,
    cap: StrokeCap,
    fringe: f32,
    cap_fringe_px: Option<f32>,
) -> Option<[Edge; 2]> {
    if cap == StrokeCap::Square {
        stop.pos = outward.along(stop.pos, stop.radius);
    }
    let start_dir = outward.clockwise();
    let sides = [
        stop.edge(mesh, start_dir, fringe)?,
        stop.edge(mesh, -start_dir, fringe)?,
    ];
    if cap == StrokeCap::Round {
        let center = vertex(mesh, stop.pos, stop.progress, 1.)?;
        arc(
            mesh,
            stop,
            fringe,
            center,
            start_dir,
            sides,
            std::f32::consts::PI,
        )?;
    } else {
        let end_fringe = match (cap, cap_fringe_px) {
            (StrokeCap::Butt, Some(cf)) => cf,
            (StrokeCap::Butt, None) => fringe.min(0.65_f32.max(1.0 / stop.pixels_per_point)),
            (StrokeCap::Square | StrokeCap::Round, _) => fringe,
        };
        if end_fringe > 0. {
            let mut fringe_edge = |side: Edge| {
                let p = outward.along(mesh.vertices[side.core as usize].pos, end_fringe);
                Some(Edge {
                    core: side.core,
                    fade: vertex(mesh, p, stop.progress, 0.)?,
                })
            };
            let a = fringe_edge(sides[0])?;
            let b = fringe_edge(sides[1])?;
            feather(mesh, a, b);
            mesh.add_triangle(a.core, sides[0].fade, a.fade);
            mesh.add_triangle(b.core, b.fade, sides[1].fade);
        }
    }
    Some(sides)
}

// Keep a collapsed inner corner local to the bend, even on a long straight.
fn support_section(
    mesh: &mut Mesh<'_>,
    joint: Stop,
    neighbor: Stop,
    normal: Vector,
    fringe: f32,
    t: f32,
) -> Option<[Edge; 2]> {
    let stop = Stop {
        pixels_per_point: joint.pixels_per_point,
        pos: Vector::between(joint.pos, neighbor.pos).along(joint.pos, t),
        radius: joint.radius + (neighbor.radius - joint.radius) * t,
        progress: joint.progress + (neighbor.progress - joint.progress) * t,
    };
    Some([
        stop.edge(mesh, normal, fringe)?,
        stop.edge(mesh, -normal, fringe)?,
    ])
}

fn try_strip(
    mesh: &mut Mesh<'_>,
    run: &[Stop],
    caps: [StrokeCap; 2],
    fringe: f32,
    cap_fringe_px: Option<f32>,
    groups: &[crate::RibbonJoinGroup],
) -> Option<()> {
    let mut tangent = unit(run[0].pos, run[1].pos)?;
    let [b, a] = endpoint(mesh, run[0], -tangent, caps[0], fringe, cap_fringe_px)?;
    let mut start = [a, b];
    let mut joins = groups.iter();
    while let Some(join) = joins.next() {
        if join.bridge_to_next {
            let other = joins.next()?;
            let i = join.last;
            let j = other.last;
            let outgoing = unit(run[j].pos, run[j + 1].pos)?;
            let before = support_section(
                mesh,
                run[i],
                run[i - 1],
                tangent.clockwise(),
                fringe,
                join.support_before?,
            )?;
            let after = support_section(
                mesh,
                run[j],
                run[j + 1],
                outgoing.clockwise(),
                fringe,
                other.support_after?,
            )?;
            segment(mesh, start, before);
            segment(mesh, before, after);
            start = after;
            tangent = outgoing;
            continue;
        }
        let progress = run[join.first].progress;
        let core = vertex(mesh, join.core, progress, 1.)?;
        // A folded inner corner shares its solid vertex with the adjacent feather strip so
        // coverage stays continuous (1.0) along the shared edge instead of dropping 1 -> 0.
        let anchor = Edge {
            core,
            fade: if fringe == 0. || join.fade == join.core {
                core
            } else {
                vertex(mesh, join.fade, progress, 0.)?
            },
        };
        let outer = usize::from(join.sign < 0.);
        for i in join.first..=join.last {
            let stop = run[i];
            let next = unit(stop.pos, run[i + 1].pos)?;
            let turn = tangent.cross(next);
            let dot = tangent.dot(next);
            if i == join.first
                && let Some(t) = join.support_before
            {
                let section =
                    support_section(mesh, stop, run[i - 1], tangent.clockwise(), fringe, t)?;
                segment(mesh, start, section);
                start = section;
            }
            let from = tangent.clockwise().scaled(join.sign);
            let to = next.clockwise().scaled(join.sign);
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
                    from,
                    [end[outer], start[outer]],
                    (turn + 0.0).atan2(dot),
                )?;
            }
            if i == join.last
                && let Some(t) = join.support_after
            {
                let section = support_section(mesh, stop, run[i + 1], next.clockwise(), fringe, t)?;
                segment(mesh, start, section);
                start = section;
            }
            tangent = next;
        }
    }
    let end = endpoint(
        mesh,
        run[run.len() - 1],
        tangent,
        caps[1],
        fringe,
        cap_fringe_px,
    )?;
    segment(mesh, start, end);
    Some(())
}

// Tile the T with three arms and a central triangle. Shared inner corners
// keep both the solid fill and the AA fringe single-covered at the junction.
fn tee(
    mesh: &mut Mesh<'_>,
    joint: Stop,
    stem: ViewPoint,
    mut a: ViewPoint,
    mut b: ViewPoint,
    fringe: f32,
) -> Option<()> {
    let axis = unit(joint.pos, stem)?;
    let normal = axis.clockwise();
    if unit(joint.pos, a)?.dot(normal) < 0. {
        std::mem::swap(&mut a, &mut b);
    }
    if unit(joint.pos, a)?.dot(normal) < 0.9999 || unit(joint.pos, b)?.dot(normal) > -0.9999 {
        return None;
    }
    let corner = |mesh: &mut Mesh<'_>, arm: ViewPoint, side: Vector| {
        let at = |r: f32| {
            side.along(
                axis.along(joint.pos, r.min(stem.distance_to(joint.pos))),
                r.min(arm.distance_to(joint.pos)),
            )
        };
        let core = vertex(mesh, at(joint.radius), joint.progress, 1.)?;
        Some(Edge {
            core,
            fade: if fringe == 0. {
                core
            } else {
                vertex(mesh, at(joint.radius + fringe), joint.progress, 0.)?
            },
        })
    };
    let left = corner(mesh, a, normal)?;
    let right = corner(mesh, b, -normal)?;
    let back = joint.edge(mesh, -axis, fringe)?;
    mesh.add_triangle(back.core, left.core, right.core);
    for (pos, dir, start) in [
        (stem, axis, [left, right]),
        (a, normal, [back, left]),
        (b, -normal, [right, back]),
    ] {
        let end = endpoint(
            mesh,
            Stop { pos, ..joint },
            dir,
            StrokeCap::Round,
            fringe,
            None,
        )?;
        segment(mesh, start, end);
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::StrokeCap;

    fn samples_for(pts: &[ViewPoint]) -> (Vec<StrokeSample>, f64) {
        let mut out = Vec::with_capacity(pts.len());
        let mut dist = 0.0_f64;
        for (i, &point) in pts.iter().enumerate() {
            if i > 0 {
                dist += f64::from(pts[i - 1].distance_to(point));
            }
            out.push(StrokeSample {
                point,
                distance_px: dist,
            });
        }
        (out, dist)
    }

    #[test]
    fn butt_cap_clamps_longitudinal_halo_and_honors_cap_fringe_override() {
        let (samples, len) = samples_for(&[ViewPoint::new(0.0, 0.0), ViewPoint::new(100.0, 0.0)]);
        let mut builder = RibbonMeshBuilder::default();

        // Wide halo (12 px transverse) must not protrude 12 px longitudinally past Butt cuts.
        let mut opts = RibbonMeshOptions {
            half_widths: [2.0, 2.0],
            fringe_px: 12.0,
            pixels_per_point: 1.0,
            caps: [StrokeCap::Butt, StrokeCap::Butt],
            ..Default::default()
        };
        let (mut verts, mut idx) = (Vec::new(), Vec::new());
        assert!(builder.append(&samples, 0.0..len, opts, &mut verts, &mut idx));
        let min_x = verts.iter().map(|v| v.pos.x).fold(f32::INFINITY, f32::min);
        let max_x = verts
            .iter()
            .map(|v| v.pos.x)
            .fold(f32::NEG_INFINITY, f32::max);
        let max_y = verts.iter().map(|v| v.pos.y.abs()).fold(0.0_f32, f32::max);
        assert!(
            min_x >= -1.01 && max_x <= 101.01,
            "butt cap protruded: [{min_x}, {max_x}]"
        );
        assert!(
            max_y >= 13.5,
            "transverse halo should remain full width, got {max_y}"
        );

        // Explicit cap_fringe_px = Some(0.0) gives zero longitudinal extrusion.
        opts.cap_fringe_px = Some(0.0);
        verts.clear();
        idx.clear();
        assert!(builder.append(&samples, 0.0..len, opts, &mut verts, &mut idx));
        assert!(
            verts
                .iter()
                .all(|v| v.pos.x >= -1e-4 && v.pos.x <= 100.0001)
        );
    }

    #[test]
    fn tapered_zero_radius_tip_keeps_round_cap_aa_fringe() {
        let (samples, len) = samples_for(&[ViewPoint::new(0.0, 0.0), ViewPoint::new(80.0, 0.0)]);
        let mut builder = RibbonMeshBuilder::default();
        let (mut verts, mut idx) = (Vec::new(), Vec::new());
        assert!(builder.append(
            &samples,
            0.0..len,
            RibbonMeshOptions {
                half_widths: [4.0, 0.0],
                fringe_px: 1.5,
                caps: [StrokeCap::Round, StrokeCap::Round],
                ..Default::default()
            },
            &mut verts,
            &mut idx,
        ));
        assert!(!idx.is_empty());
        let tip_fringe = verts
            .iter()
            .filter(|v| v.pos.x > 80.5 && v.coverage == 0.0)
            .count();
        assert!(
            tip_fringe >= 2,
            "zero-radius tapered round tip should emit AA fringe vertices past x=80"
        );
    }

    #[test]
    fn acute_bend_keeps_straight_legs_unpinched_and_inner_feather_seamless() {
        let (samples, len) = samples_for(&[
            ViewPoint::new(0.0, 0.0),
            ViewPoint::new(100.0, 0.0),
            ViewPoint::new(10.0, 20.0),
        ]);
        let mut builder = RibbonMeshBuilder::default();
        let (mut verts, mut idx) = (Vec::new(), Vec::new());
        assert!(builder.append(
            &samples,
            0.0..len,
            RibbonMeshOptions {
                half_widths: [6.0, 6.0],
                fringe_px: 1.5,
                caps: [StrokeCap::Butt, StrokeCap::Butt],
                ..Default::default()
            },
            &mut verts,
            &mut idx,
        ));
        assert!(!idx.is_empty());
        // Mid-leg support section on the first straight leg keeps full core width.
        let mid_core_max_y = verts
            .iter()
            .filter(|v| v.coverage == 1.0 && v.pos.x > 20.0 && v.pos.x < 95.0)
            .map(|v| v.pos.y.abs())
            .fold(0.0_f32, f32::max);
        assert!(
            mid_core_max_y >= 5.9,
            "straight leg core was pinched at mid-leg: max |y| = {mid_core_max_y}"
        );
        for tri in idx.as_chunks::<3>().0 {
            let [a, b, c] = [
                verts[tri[0] as usize],
                verts[tri[1] as usize],
                verts[tri[2] as usize],
            ];
            assert!(
                a.pos.x.is_finite()
                    && a.pos.y.is_finite()
                    && b.pos.x.is_finite()
                    && b.pos.y.is_finite()
                    && c.pos.x.is_finite()
                    && c.pos.y.is_finite()
            );
        }
    }

    #[test]
    fn cap_fringe_override_applies_only_to_butt_caps_preserving_square_halo_spread() {
        let (samples, len) = samples_for(&[ViewPoint::new(10.0, 0.0), ViewPoint::new(50.0, 0.0)]);
        let mut builder = RibbonMeshBuilder::default();
        let (mut verts, mut idx) = (Vec::new(), Vec::new());
        assert!(builder.append(
            &samples,
            0.0..len,
            RibbonMeshOptions {
                half_widths: [2.0, 2.0],
                fringe_px: 4.0,
                cap_fringe_px: Some(0.0),
                caps: [StrokeCap::Square, StrokeCap::Butt],
                ..Default::default()
            },
            &mut verts,
            &mut idx,
        ));
        let min_x = verts.iter().map(|v| v.pos.x).fold(f32::INFINITY, f32::min);
        let max_x = verts
            .iter()
            .map(|v| v.pos.x)
            .fold(f32::NEG_INFINITY, f32::max);
        // Square start keeps full radius (2.0) + longitudinal fringe (4.0) -> 10.0 - 6.0 = 4.0.
        assert!(
            (min_x - 4.0).abs() < 1e-3,
            "Square outer cap lost longitudinal fringe: min_x={min_x}"
        );
        // Butt crossing-cut end honors cap_fringe_px = Some(0.0) -> stops cleanly at 50.0.
        assert!(
            (max_x - 50.0).abs() < 1e-3,
            "Butt crossing cut bled past 50.0: max_x={max_x}"
        );
    }

    #[test]
    fn merged_folded_join_group_emits_support_before_on_first_vertex() {
        let points = [
            ViewPoint::new(0.0, 0.0),
            ViewPoint::new(100.0, 0.0),
            ViewPoint::new(101.0, 0.5),
            ViewPoint::new(101.0, 5.0),
            ViewPoint::new(105.0, 5.0),
        ];
        let (samples, len) = samples_for(&points);
        let mut builder = RibbonMeshBuilder::default();
        let (mut verts, mut idx) = (Vec::new(), Vec::new());
        assert!(builder.append(
            &samples,
            0.0..len,
            RibbonMeshOptions {
                half_widths: [6.0, 6.0],
                fringe_px: 0.65,
                caps: [StrokeCap::Butt, StrokeCap::Butt],
                ..Default::default()
            },
            &mut verts,
            &mut idx,
        ));
        assert!(!idx.is_empty());
        // Support section on legs[0] (around x = 100 - 6.65 = 93.35) must preserve full core width
        // on BOTH sides of y = 0 near x = 93.35 instead of collapsing from x = 0 straight to (101, 0.5).
        let has_support_core_pos = verts.iter().any(|v| {
            v.coverage == 1.0 && (v.pos.x - 93.35).abs() < 0.2 && (v.pos.y - 6.0).abs() < 0.1
        });
        let has_support_core_neg = verts.iter().any(|v| {
            v.coverage == 1.0 && (v.pos.x - 93.35).abs() < 0.2 && (v.pos.y + 6.0).abs() < 0.1
        });
        assert!(
            has_support_core_pos && has_support_core_neg,
            "missing support_before section at x≈93.35 on merged folded join group"
        );
    }
}
