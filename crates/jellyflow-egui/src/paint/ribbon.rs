//! Screen-space stroke tessellation. Measure before clipping so panning does
//! not change dash phase, taper, or gradient stops.
use super::{Ink, blend, screen_clip, view_point};
use egui::{Color32, Mesh, Pos2, Rect, Shape, Stroke};
use jellyflow::{
    MAX_HALO_WIDTH_PX, MAX_VISIBLE_DASHES, StrokeCap, StrokeCapPolicy, StrokeSample, ViewPoint,
    ViewRect, expand_knockout_rects_into, knockout_margin_px,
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
    holes: Vec<ViewRect>,
    intervals: Vec<(f64, f64)>,
    run: Vec<StrokeSample>,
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

    let Scratch {
        builder,
        vertices,
        indices,
        glow,
        stroke,
        holes,
        intervals,
        run,
    } = scratch;
    holes.clear();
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
        expand_knockout_rects_into(labels, margin, holes);
        if let Some(debug) = debug_knockouts {
            debug.extend_from_slice(holes);
        }
    }
    let clip = screen_clip(clip.translate(-origin.to_vec2()));
    stroke.clear();
    glow.clear();
    let emitted = walk_visible_stroke_runs_with_scratch(
        segments,
        interval.shaft.clone(),
        clip,
        holes,
        gaps,
        ink.dash,
        phase,
        MAX_VISIBLE_DASHES,
        intervals,
        run,
        |samples| {
            let (Some(first), Some(last)) = (samples.first(), samples.last()) else {
                return;
            };
            if simplified && gaps.is_empty() {
                let points: Vec<_> = samples
                    .iter()
                    .map(|s| origin + egui::vec2(s.point.x, s.point.y))
                    .collect();
                let width = (ink.width + ink.end_width) * 0.5;
                if let Some(halo) = halo {
                    shapes.push(Shape::line(
                        points.clone(),
                        Stroke::new(width + 2. * halo.width_px, halo.color),
                    ));
                }
                shapes.push(Shape::line(
                    points,
                    Stroke::new(width, blend(ink.start, ink.end, 0.5)),
                ));
                return;
            }
            let mut draw = |mesh: &mut Mesh, colors, fringe_px: f32, endpoint_cap| {
                let policy = StrokeCapPolicy {
                    endpoint_cap,
                    ..Default::default()
                };
                let options = RibbonMeshOptions {
                    pixels_per_point,
                    caps: policy.caps(
                        first.distance_px..last.distance_px,
                        interval.shaft.clone(),
                        gaps,
                    ),
                    half_widths: [ink.width, ink.end_width].map(|w| w * 0.5),
                    fringe_px,
                    ..Default::default()
                };
                vertices.clear();
                indices.clear();
                if builder.append(samples, interval.path.clone(), options, vertices, indices) {
                    submit(mesh, vertices, indices, origin, colors);
                }
            };
            if let Some(halo) = halo {
                draw(glow, [halo.color; 2], halo.width_px, StrokeCap::Round);
            }
            draw(stroke, [ink.start, ink.end], AA, cap);
        },
    );
    append_mesh(shapes, glow);
    append_mesh(shapes, stroke);
    emitted
        || (ink.style.animated
            && ink.dash.is_some()
            && segments_intersect_rect_with_gaps_scratch(
                segments,
                interval.shaft.clone(),
                clip,
                holes,
                gaps,
                intervals,
            ))
}

const AA: f32 = 0.65;

pub(super) fn trunk(
    a: Pos2,
    b: Pos2,
    stroke: Stroke,
    pixels_per_point: f32,
    scratch: &mut Scratch,
) -> Shape {
    let mut fork = Fork::new(a, stroke);
    fork.stem = Some(b);
    fork.shape(pixels_per_point, scratch)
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

    pub fn shape(self, pixels_per_point: f32, scratch: &mut Scratch) -> Shape {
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
            (None, &[a, b]) => strip(&[a, b]),
            (Some(end), []) | (None, &[end]) => strip(&[self.joint, end]),
            _ => false,
        };
        if !ok {
            return Shape::Noop;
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
    use crate::EdgeStyle;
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
    fn fan_density_tracks_physical_chord_error_and_fringe() {
        let density = |ppp| {
            let Shape::Mesh(mesh) = trunk(
                Pos2::ZERO,
                pos2(600., 0.),
                Stroke::new(240., Color32::WHITE),
                ppp,
                &mut Scratch::default(),
            ) else {
                panic!()
            };
            mesh.vertices.len()
        };
        assert!(density(3.) > density(1.));
    }

    #[test]
    fn coverage_multiplies_resolved_gradient_alpha_once() {
        let mut ink = ink();
        ink.start = Color32::from_white_alpha(128);
        ink.end = Color32::from_white_alpha(64);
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
