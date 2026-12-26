//! Screen-space stroke tessellation. Measure before clipping so panning does
//! not change dash phase, taper, or gradient stops.
use super::{blend, screen_clip, view_point};
use crate::theme::finite_opacity;
use egui::{Color32, Mesh, Pos2, Rect, Shape, Stroke};
use jellyflow::{
    MAX_VISIBLE_DASHES, ResolvedEdgeInk, StrokeCap, StrokeCapPolicy, StrokeSample, ViewPoint,
    ViewRect, halo_per_side_spread_px, halo_total_extra_width_px,
    paint::{RibbonMeshBuilder, RibbonMeshOptions, RibbonVertex},
    stroke::{segments_intersect_rect_with_gaps_scratch, walk_visible_stroke_runs_with_scratch},
};

#[derive(Default)]
pub(super) struct Scratch {
    builder: RibbonMeshBuilder,
    vertices: Vec<RibbonVertex>,
    indices: Vec<u32>,
    glow: Mesh,
    stroke: Mesh,
    intervals: Vec<(f64, f64)>,
    run: Vec<StrokeSample>,
    ramp: Vec<StrokeSample>,
    widths: Vec<f32>,
    fades: Vec<std::ops::Range<f64>>,
    softened: Vec<StrokeSample>,
}

const HALO_SHOULDER: f64 = (1. - 0.55) * 0.5;

impl Scratch {
    /// Keep the central 55% of a crossing clear and fade each shoulder to full ink.
    pub(super) fn prepare_halo(
        &mut self,
        halo: bool,
        gaps: &mut [std::ops::Range<f64>],
        total: f64,
    ) {
        self.fades.clear();
        if !halo {
            return;
        }
        for gap in gaps {
            let shoulder = (gap.end - gap.start) * HALO_SHOULDER;
            self.fades.push(gap.start / total..gap.end / total);
            gap.start += shoulder;
            gap.end -= shoulder;
        }
    }
}

// Add full-opacity stops even on a long straight two-point segment.
fn insert_stops(
    samples: &[StrokeSample],
    total: f64,
    fades: &[std::ops::Range<f64>],
    out: &mut Vec<StrokeSample>,
) {
    out.clear();
    let mut stops = fades
        .iter()
        .flat_map(|r| [r.start * total, r.end * total])
        .peekable();
    out.push(samples[0]);
    for pair in samples.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        while let Some(d) = stops.next_if(|&d| d < b.distance_px) {
            if d <= a.distance_px {
                continue;
            }
            let t = ((d - a.distance_px) / (b.distance_px - a.distance_px)) as f32;
            let point = ViewPoint::new(
                a.point.x + (b.point.x - a.point.x) * t,
                a.point.y + (b.point.y - a.point.y) * t,
            );
            out.push(StrokeSample {
                point,
                distance_px: d,
            });
        }
        out.push(b);
    }
}

// Theme, LOD and host opacity are already folded into these premultiplied stops.
fn submit(
    mesh: &mut Mesh,
    vertices: &[RibbonVertex],
    indices: &[u32],
    origin: Pos2,
    colors: [Color32; 2],
) {
    let Ok(base) = u32::try_from(mesh.vertices.len()) else {
        return;
    };
    if vertices.len() > (u32::MAX - base) as usize {
        return;
    }
    for vertex in vertices {
        let color = blend(colors[0], colors[1], vertex.progress).gamma_multiply(vertex.coverage);
        mesh.colored_vertex(origin + egui::vec2(vertex.pos.x, vertex.pos.y), color);
    }
    mesh.indices
        .extend(indices.iter().map(|index| base + index));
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
    pub knockouts: &'a [ViewRect],
    pub pixels_per_point: f32,
    pub ink: &'a ResolvedEdgeInk<Color32>,
    pub origin: Pos2,
}

fn junction_caps(
    ink: &ResolvedEdgeInk<Color32>,
    start: f64,
    mut caps: [StrokeCap; 2],
) -> [StrokeCap; 2] {
    if start == 0.
        && ink.matching_junction
        && ink.start_color.a() < 255
        && ink.halo.is_none()
        && ink.role_multiplier == 1.
    {
        caps[0] = StrokeCap::Butt;
    }
    caps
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
        gaps,
        knockouts,
        pixels_per_point,
        ink,
        origin,
    } = style;
    let cap = ink.cap;
    let halo = ink.halo.and_then(|h| {
        let extra_width = halo_total_extra_width_px(h.width_px);
        let spread = halo_per_side_spread_px(h.width_px);
        let color = h.color.gamma_multiply(finite_opacity(h.opacity, 1.0));
        (extra_width > 0.0 && color.a() > 0).then_some((color, extra_width, spread))
    });
    let clip = clip.expand(ink.max_width_px() + halo.map_or(AA, |(_, _, s)| s.max(AA)));

    let Scratch {
        builder,
        vertices,
        indices,
        glow,
        stroke,
        intervals,
        run,
        ramp,
        widths,
        fades,
        softened,
    } = scratch;
    if let Some(debug) = debug_knockouts {
        debug.extend_from_slice(knockouts);
    }
    let clip = screen_clip(clip.translate(-origin.to_vec2()));
    stroke.clear();
    glow.clear();
    let emitted = walk_visible_stroke_runs_with_scratch(
        segments,
        interval.shaft.clone(),
        clip,
        knockouts,
        gaps,
        ink.dash,
        ink.phase_px,
        MAX_VISIBLE_DASHES,
        intervals,
        run,
        |samples| {
            let (Some(first), Some(last)) = (samples.first(), samples.last()) else {
                return;
            };
            if ink.simplified_lod && !ink.shared_leg && gaps.is_empty() {
                let points: Vec<_> = samples
                    .iter()
                    .map(|s| origin + egui::vec2(s.point.x, s.point.y))
                    .collect();
                let width = (ink.width_px + ink.end_width_px) * 0.5;
                if let Some((halo_color, halo_extra_width, _)) = halo {
                    shapes.push(Shape::line(
                        points.clone(),
                        Stroke::new(width + halo_extra_width, halo_color),
                    ));
                }
                shapes.push(Shape::line(
                    points,
                    Stroke::new(width, blend(ink.start_color, ink.end_color, 0.5)),
                ));
                return;
            }
            let samples = ink.ramp_samples(samples, interval, ramp);
            let samples = if fades.is_empty() {
                samples
            } else {
                insert_stops(samples, interval.path.end, fades, softened);
                softened.as_slice()
            };
            widths.clear();
            if ink.shared_leg {
                widths.extend(
                    samples
                        .iter()
                        .map(|s| 0.5 * ink.width_at(interval.progress(s.distance_px) as f32)),
                );
            }
            let mut draw = |mesh: &mut Mesh, colors, fringe_px: f32, is_glow: bool| {
                let policy = StrokeCapPolicy {
                    endpoint_cap: cap,
                    ..Default::default()
                };
                let caps = policy.caps(
                    first.distance_px..last.distance_px,
                    interval.shaft.clone(),
                    gaps,
                );
                let caps = junction_caps(ink, first.distance_px, caps);
                let options = RibbonMeshOptions {
                    pixels_per_point,
                    caps,
                    per_point_half_width: ink.shared_leg.then_some(widths.as_slice()),
                    half_widths: [ink.width_px, ink.end_width_px].map(|w| w * 0.5),
                    fringe_px,
                    cap_fringe_px: (is_glow && caps.contains(&StrokeCap::Butt)).then_some(0.0),
                };
                vertices.clear();
                indices.clear();
                if builder.append(samples, interval.path.clone(), options, vertices, indices) {
                    if !fades.is_empty() {
                        for v in vertices.iter_mut() {
                            let d = f64::from(v.progress);
                            let i = fades.partition_point(|r| r.end < d);
                            if let Some(r) = fades.get(i).filter(|r| r.contains(&d)) {
                                v.coverage *=
                                    (1. - (d - r.start).min(r.end - d)
                                        / ((r.end - r.start) * HALO_SHOULDER))
                                        .clamp(0., 1.) as f32;
                            }
                        }
                    }
                    submit(mesh, vertices, indices, origin, colors);
                }
            };
            if let Some((halo_color, _, spread)) = halo {
                draw(glow, [halo_color; 2], spread, true);
            }
            draw(stroke, [ink.start_color, ink.end_color], AA, false);
        },
    );
    append_mesh(shapes, glow);
    append_mesh(shapes, stroke);
    emitted
        || (ink.moving
            && ink.dash.is_some()
            && segments_intersect_rect_with_gaps_scratch(
                segments,
                interval.shaft.clone(),
                clip,
                knockouts,
                gaps,
                intervals,
            ))
}

const AA: f32 = 0.65;

/// Tessellates one or more open marker polylines into a single indexed mesh with round joins
/// and explicit endpoint caps, keeping `Bar` AA clearance inside card borders.
pub(super) fn marker_mesh(
    polylines: &[&[ViewPoint]],
    half_width: f32,
    caps: [StrokeCap; 2],
    color: Color32,
    pixels_per_point: f32,
    scratch: &mut Scratch,
) -> Option<Shape> {
    if !half_width.is_finite() || half_width <= 0.0 || !pixels_per_point.is_finite() {
        return None;
    }
    let Scratch {
        builder,
        vertices,
        indices,
        run,
        ..
    } = scratch;
    let mut mesh = Mesh::default();
    let fringe_px = (0.45 / pixels_per_point.max(1.0)).min(0.45);
    let cap_fringe_px = caps.contains(&StrokeCap::Butt).then_some(0.0);
    for &points in polylines {
        if points.len() < 2 {
            continue;
        }
        run.clear();
        let mut dist = 0.0_f64;
        for (i, &point) in points.iter().enumerate() {
            if i > 0 {
                let prev = points[i - 1];
                dist += (f64::from(point.x) - f64::from(prev.x))
                    .hypot(f64::from(point.y) - f64::from(prev.y));
            }
            run.push(StrokeSample {
                point,
                distance_px: dist,
            });
        }
        if dist <= 0.0 {
            continue;
        }
        vertices.clear();
        indices.clear();
        let options = RibbonMeshOptions {
            pixels_per_point,
            fringe_px,
            cap_fringe_px,
            caps,
            half_widths: [half_width; 2],
            per_point_half_width: None,
        };
        if builder.append(run, 0.0..dist, options, vertices, indices) {
            submit(&mut mesh, vertices, indices, Pos2::ZERO, [color; 2]);
        }
    }
    (!mesh.is_empty()).then(|| Shape::mesh(mesh))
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

    pub fn shape(&self, pixels_per_point: f32, scratch: &mut Scratch) -> Shape {
        let Scratch {
            builder,
            vertices,
            indices,
            ..
        } = scratch;
        vertices.clear();
        indices.clear();
        let options = RibbonMeshOptions {
            pixels_per_point,
            half_widths: [self.stroke.width * 0.5; 2],
            ..Default::default()
        };
        let mut strip = |points: &[Pos2]| {
            let mut samples = [StrokeSample {
                point: ViewPoint::default(),
                distance_px: 0.,
            }; 3];
            for (index, &pos) in points.iter().enumerate() {
                samples[index] = StrokeSample {
                    point: view_point(pos),
                    distance_px: index as f64,
                };
            }
            builder.append(
                &samples[..points.len()],
                0.0..(points.len() - 1) as f64,
                options,
                vertices,
                indices,
            )
        };
        let ok = match (self.stem, self.arms.as_slice()) {
            (Some(stem), &[a, b]) => builder.append_fork(
                view_point(self.joint),
                view_point(stem),
                [a, b].map(view_point),
                options,
                vertices,
                indices,
            ),
            (Some(stem), &[arm]) => strip(&[stem, self.joint, arm]),
            (None, &[a, b]) => strip(&[a, self.joint, b]),
            (Some(end), []) | (None, &[end]) => strip(&[self.joint, end]),
            _ => false,
        };
        if !ok {
            return Shape::Vec(
                self.stem
                    .iter()
                    .chain(&self.arms)
                    .map(|&p| Shape::line_segment([self.joint, p], self.stroke))
                    .collect(),
            );
        }
        let mut mesh = Mesh::default();
        submit(
            &mut mesh,
            vertices,
            indices,
            Pos2::ZERO,
            [self.stroke.color; 2],
        );
        Shape::mesh(mesh)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EdgeHalo, EdgeStyle};
    use egui::{Vec2, pos2, vec2};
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
    fn non_orthogonal_and_multi_arm_forks_never_drop_valid_segments() {
        for count in [2, 3] {
            let mut fork = Fork::new(Pos2::ZERO, Stroke::new(3., Color32::WHITE));
            fork.stem = Some(pos2(-30., 0.));
            fork.arms
                .extend_from_slice(&[pos2(30., -40.), pos2(25., 50.), pos2(40., 0.)][..count]);
            let shape = fork.shape(1., &mut Scratch::default());
            assert!(matches!(shape,Shape::Vec(parts) if parts.len()==count+1));
        }
    }
    #[test]
    fn fan_density_tracks_physical_chord_error_and_fringe() {
        let density = |ppp| {
            let mut fork = Fork::new(Pos2::ZERO, Stroke::new(240., Color32::WHITE));
            fork.stem = Some(pos2(600., 0.));
            let Shape::Mesh(mesh) = fork.shape(ppp, &mut Scratch::default()) else {
                panic!()
            };
            mesh.vertices.len()
        };
        assert!(density(3.) > density(1.));
    }

    #[test]
    fn coverage_multiplies_resolved_gradient_alpha_once() {
        let mut ink = ink();
        ink.start_color = Color32::from_white_alpha(128);
        ink.end_color = Color32::from_white_alpha(64);
        let shapes = draw(&[pos2(1., 2.), pos2(20., 2.)], Rect::EVERYTHING, &ink);
        let [Shape::Mesh(mesh)] = shapes.as_slice() else {
            panic!()
        };
        let alphas: Vec<_> = mesh.vertices.iter().map(|v| v.color.a()).collect();
        for expected in [0, 64, 128] {
            assert!(alphas.contains(&expected));
        }
        assert!(alphas.iter().all(|a| *a <= 128));
    }

    fn ink() -> ResolvedEdgeInk<Color32> {
        let palette = jellyflow::EdgeInkPalette::new(Color32::TRANSPARENT, Color32::BLUE);
        super::super::resolve_color32_ink(
            jellyflow::EdgeInkInput::new(
                jellyflow::EdgeKind::Flow,
                EdgeStyle::default()
                    .with_color(Color32::BLUE)
                    .with_width(12.)
                    .with_cap(StrokeCap::Butt),
                1.0,
                12.0,
            ),
            &palette,
        )
        .unwrap()
    }

    #[test]
    fn tee_requires_plain_ink_and_no_endpoint_clearance() {
        let mut base = ink();
        base.cap = StrokeCap::Round;
        base.start_color = Color32::from_rgba_unmultiplied(10, 20, 30, 128);
        let fast = super::super::edges::can_paint_tee;
        assert!(fast(&base));
        for i in 0..6 {
            let mut custom = base;
            match i {
                0 => custom.halo = Some(EdgeHalo::new(Color32::WHITE)),
                1 => custom.source_backoff_px = 1.,
                2 => custom.target_backoff_px = 1.,
                3 => custom.source_marker = EdgeMarkerKind::Circle,
                4 => custom.target_marker = EdgeMarkerKind::Arrow,
                _ => custom.target_marker_backoff_px = 1.,
            }
            assert!(!fast(&custom));
        }
    }
    #[test]
    fn junction_cap_only_flattens_the_translucent_matching_start() {
        let mut leg = ink();
        leg.start_color = Color32::from_rgba_unmultiplied(10, 20, 30, 128);
        leg.shared_leg = true;
        let round = [StrokeCap::Round; 2];
        assert_eq!(junction_caps(&leg, 0., round), round);
        leg.matching_junction = true;
        assert_eq!(
            junction_caps(&leg, 0., round),
            [StrokeCap::Butt, StrokeCap::Round]
        );
        assert_eq!(junction_caps(&leg, 5., round), round);
        leg.role_multiplier = 1.2;
        assert_eq!(junction_caps(&leg, 0., round), round);
        leg.role_multiplier = 1.;
        leg.halo = Some(EdgeHalo::new(Color32::WHITE));
        assert_eq!(junction_caps(&leg, 0., round), round);
    }

    fn draw(points: &[Pos2], clip: Rect, ink: &ResolvedEdgeInk<Color32>) -> Vec<Shape> {
        draw_with(points, clip, ink, &[], false)
    }

    fn draw_with(
        points: &[Pos2],
        clip: Rect,
        ink: &ResolvedEdgeInk<Color32>,
        gaps: &[std::ops::Range<f64>],
        simplified: bool,
    ) -> Vec<Shape> {
        let mut ink = *ink;
        ink.simplified_lod = simplified;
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
                gaps,
                knockouts: &[],
                pixels_per_point: 1.,
                ink: &ink,
                origin: Pos2::ZERO,
            },
        );
        shapes
    }

    #[test]
    fn halo_matches_core_total_diameter_honors_cap_and_never_protrudes_into_crossing_gaps() {
        // 1. Transverse width = stroke width + halo_total_extra_width_px(halo.width_px)
        //    in BOTH ribbon mesh and simplified line paths, and Butt cap never protrudes longitudinally.
        let mut butt_ink = ink();
        butt_ink.width_px = 4.0;
        butt_ink.end_width_px = 4.0;
        butt_ink.halo = Some(EdgeHalo::new(Color32::GOLD).with_width(10.0));
        let pts = [pos2(0.0, 50.0), pos2(100.0, 50.0)];

        let ribbon_shapes = draw(&pts, Rect::EVERYTHING, &butt_ink);
        let [Shape::Mesh(batch)] = ribbon_shapes.as_slice() else {
            panic!("expected batched halo + shaft mesh")
        };
        let split = batch
            .vertices
            .iter()
            .position(|v| v.color == Color32::BLUE)
            .unwrap();
        let glow = &batch.vertices[..split];
        let min_x = glow.iter().map(|v| v.pos.x).fold(f32::INFINITY, f32::min);
        let max_x = glow
            .iter()
            .map(|v| v.pos.x)
            .fold(f32::NEG_INFINITY, f32::max);
        let max_dy = glow
            .iter()
            .map(|v| (v.pos.y - 50.0).abs())
            .fold(0.0_f32, f32::max);
        assert!(
            min_x >= -1e-4 && max_x <= 100.0001,
            "butt halo protruded longitudinally: [{min_x}, {max_x}]"
        );
        assert!(
            (max_dy - (2.0 + halo_per_side_spread_px(10.0))).abs() < 1e-3,
            "expected half-width 2 + 5 = 7, got {max_dy}"
        );

        let simplified_shapes = draw_with(&pts, Rect::EVERYTHING, &butt_ink, &[], true);
        let [Shape::Path(halo_line), Shape::Path(shaft_line)] = simplified_shapes.as_slice() else {
            panic!("expected simplified halo + shaft paths")
        };
        assert_eq!(
            halo_line.stroke.width,
            4.0 + halo_total_extra_width_px(10.0)
        );
        assert_eq!(shaft_line.stroke.width, 4.0);

        // 2. Round cap with a wide halo (24px extra diameter => 12px/side) must NEVER protrude
        //    longitudinally into an interior Butt crossing gap (45..55).
        let mut round_ink = butt_ink;
        round_ink.cap = StrokeCap::Round;
        round_ink.halo = Some(EdgeHalo::new(Color32::GOLD).with_width(24.0));
        let cut_shapes = draw_with(&pts, Rect::EVERYTHING, &round_ink, &[45.0..55.0], false);
        let [Shape::Mesh(cut_batch)] = cut_shapes.as_slice() else {
            panic!("expected cut batch")
        };
        let cut_split = cut_batch
            .vertices
            .iter()
            .position(|v| v.color == Color32::BLUE)
            .unwrap();
        let cut_glow = &cut_batch.vertices[..cut_split];
        assert!(
            cut_glow
                .iter()
                .all(|v| v.pos.x <= 45.0001 || v.pos.x >= 54.9999),
            "wide halo protruded longitudinally into crossing gap (45..55)"
        );
        // Real outer round endpoints still extend radially past 0 and 100.
        assert!(cut_glow.iter().any(|v| v.pos.x < -10.0));
        assert!(cut_glow.iter().any(|v| v.pos.x > 110.0));
    }

    #[test]
    fn forward_dash_phase_starts_at_the_path_origin_and_keeps_gaps_animated() {
        let mut ink = ink();
        ink.dash = Some(jellyflow::DEFAULT_ANIMATED_DASH_PATTERN);
        ink.moving = true;
        ink.phase_px = 3.0;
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
                    knockouts: &[],
                    pixels_per_point: 1.,
                    ink: &ink,
                    origin: Pos2::ZERO,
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
            .filter(|v| v.color == ink.start_color)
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
        let join = jellyflow::solve_ribbon_joins_with_fringe(&points, &[6.; 3], AA)[0];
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
            ink.halo = Some(EdgeHalo::new(Color32::GOLD).with_width(width));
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
