//! Public stroke geometry and buffer reuse, independent of any renderer.
use PathCommand::{CubicTo, LineTo, MoveTo};
use jellyflow::stroke::*;
use jellyflow::{CanvasPoint as P, EdgeCrossingGap, PathCommand, ViewPoint, ViewportTransform};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

const ORIGIN: P = P::new(0., 0.);
const LINE: [PathCommand; 2] = [MoveTo(ORIGIN), LineTo(P::new(40., 0.))];
const CURVE: [PathCommand; 2] = [
    MoveTo(ORIGIN),
    CubicTo {
        control1: P::new(40., 0.),
        control2: P::new(60., 50.),
        to: P::new(100., 50.),
    },
];

fn gap(fraction: f32, width: f32) -> EdgeCrossingGap {
    EdgeCrossingGap::new(ORIGIN, fraction, width)
}

#[test]
fn bridge_lift_is_independent_of_travel_direction_and_zoom() {
    let lift = 10. * 0.66;
    for (a, b, start, end, shift) in [
        (
            ORIGIN,
            P::new(40., 0.),
            P::new(15., 0.),
            P::new(25., 0.),
            P::new(0., -lift),
        ),
        (
            ORIGIN,
            P::new(0., 40.),
            P::new(0., 15.),
            P::new(0., 25.),
            P::new(lift, 0.),
        ),
    ] {
        for (a, b, start, end) in [(a, b, start, end), (b, a, end, start)] {
            for viewport in [
                ViewportTransform::default(),
                ViewportTransform::new(P::new(-512., 128.), 64.).unwrap(),
            ] {
                let mut out = Vec::new();
                assert!(build_bridge_path_into(
                    &[MoveTo(a), LineTo(b)],
                    viewport,
                    &[gap(0.5, 10. * viewport.zoom)],
                    &mut StrokeWalkScratch::default(),
                    &mut out
                ));
                assert_eq!(
                    out,
                    [
                        MoveTo(a),
                        LineTo(start),
                        CubicTo {
                            control1: P::new(start.x + shift.x, start.y + shift.y),
                            control2: P::new(end.x + shift.x, end.y + shift.y),
                            to: end,
                        },
                        LineTo(b)
                    ]
                );
            }
        }
    }
}

#[test]
fn bridge_fallback_clears_stale_output_without_copying_commands() {
    let mut walk = StrokeWalkScratch::default();
    let mut out = Vec::new();
    for (commands, gaps) in [
        (&LINE[..], &[gap(0.125, 12.)][..]),
        (&LINE, &[gap(0.875, 12.)]),
        (&CURVE, &[]),
        (
            &[MoveTo(ORIGIN), LineTo(P::new(f32::NAN, 0.))],
            &[gap(0.5, 5.)],
        ),
    ] {
        out.push(MoveTo(ORIGIN));
        assert!(!build_bridge_path_into(
            commands,
            ViewportTransform::default(),
            gaps,
            &mut walk,
            &mut out
        ));
        assert!(out.is_empty());
    }
}

#[test]
fn touching_cuts_finish_and_restart_on_opposite_sides_of_a_move() {
    let fork = P::new(100., 50.);
    let commands = [LINE[0], LINE[1], MoveTo(fork), LineTo(P::new(100., 90.))];
    let mut out = Vec::new();
    assert!(build_bridge_path_into(
        &commands,
        ViewportTransform::default(),
        &[gap(0.375, 24.), gap(0.5, 20.)],
        &mut StrokeWalkScratch::default(),
        &mut out
    ));
    let split = out.iter().position(|c| *c == MoveTo(fork)).unwrap();
    let bridges = |path: &[PathCommand]| {
        path.windows(2)
            .filter_map(|pair| match pair {
                [LineTo(from), CubicTo { to, .. }] => Some((*from, *to)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(bridges(&out[..split]), [(P::new(18., 0.), P::new(40., 0.))]);
    assert_eq!(bridges(&out[split..]), [(fork, P::new(100., 60.))]);
}

#[test]
fn bridge_can_span_several_segments_on_one_arm() {
    let mut out = Vec::new();
    let commands = [
        LINE[0],
        LineTo(P::new(18., 0.)),
        LineTo(P::new(22., 0.)),
        LINE[1],
    ];
    let mut walk = StrokeWalkScratch::default();
    let mut expected = Vec::new();
    let mut build = |path: &[PathCommand], out: &mut Vec<PathCommand>| {
        build_bridge_path_into(
            path,
            ViewportTransform::default(),
            &[gap(0.5, 10.)],
            &mut walk,
            out,
        )
    };
    assert!(build(&LINE, &mut expected));
    assert!(build(&commands, &mut out));
    assert_eq!(out, expected);
}

#[test]
fn soft_crossing_stops_match_coverage_and_hard_crossings_reset_buffers() {
    let spans = [10.0..50.0, 100.0..180.0];
    let mut cuts = spans.clone();
    let mut fades = vec![0.0..1.0, 1.0..2.0];
    let mut stops = vec![-1.];
    prepare_crossing_fades_into(true, &mut cuts, &mut fades, &mut stops);
    assert_eq!(fades, spans);
    assert_eq!(cuts, spans.each_ref().map(halo_fade_boundaries));
    assert_eq!(stops, [10., 19., 41., 50., 100., 118., 162., 180.]);
    for &[start, clear_start, clear_end, end] in stops.as_chunks::<4>().0 {
        for (d, alpha) in [
            (start, 1.),
            ((start + clear_start) * 0.5, 0.5),
            (clear_start, 0.),
            (clear_end, 0.),
            ((clear_end + end) * 0.5, 0.5),
            (end, 1.),
        ] {
            assert_eq!(crossing_coverage(&fades, d), alpha);
        }
    }
    let mut hard = spans.clone();
    prepare_crossing_fades_into(false, &mut hard, &mut fades, &mut stops);
    assert_eq!(hard, spans);
    assert!(fades.is_empty() && stops.is_empty());
}

fn collect(
    commands: &[PathCommand],
    viewport: ViewportTransform,
    widths: [f32; 2],
    cap: StrokeCap,
) -> Vec<Vec<ViewPoint>> {
    let mut polygons = Vec::new();
    let emitted = walk_tapered_stroke_outlines_into(
        commands,
        viewport,
        widths[0],
        widths[1],
        cap,
        &mut StrokeWalkScratch::default(),
        &mut RibbonScratch::default(),
        &mut Vec::new(),
        |points| {
            assert!(points.len() >= 4 && points.iter().all(|p| p.is_finite()));
            assert_eq!(points.first(), points.last());
            polygons.push(points.to_vec());
        },
    );
    assert_eq!(emitted, !polygons.is_empty());
    polygons
}

#[test]
fn cubic_round_caps_have_the_requested_endpoint_diameters() {
    let outlines = tapered_stroke_outlines(&CURVE, 12., 4.);
    assert_eq!(
        outlines,
        collect(
            &CURVE,
            ViewportTransform::default(),
            [12., 4.],
            StrokeCap::Round
        )
    );
    assert_eq!(outlines.len(), 1);
    for (center, radius) in [
        (ViewPoint::new(0., 0.), 6.),
        (ViewPoint::new(100., 50.), 2.),
    ] {
        let on_cap: Vec<_> = outlines[0]
            .iter()
            .filter(|p| (p.distance_to(center) - radius).abs() < 1e-4)
            .collect();
        assert!(on_cap.iter().any(|p| {
            on_cap
                .iter()
                .any(|q| (p.distance_to(**q) - 2. * radius).abs() < 1e-4)
        }));
    }
}

#[test]
fn uniform_screen_width_and_cap_extensions_survive_zoom() {
    let viewport = ViewportTransform::new(P::new(5., 10.), 2.).unwrap();
    for (cap, left, right) in [
        (StrokeCap::Butt, 10., 90.),
        (StrokeCap::Square, 6., 94.),
        (StrokeCap::Round, 6., 94.),
    ] {
        let polygons = collect(&LINE, viewport, [8.; 2], cap);
        assert_eq!(polygons.len(), 1);
        let polygon = &polygons[0];
        assert_eq!(polygon.iter().map(|p| p.x).reduce(f32::min), Some(left));
        assert_eq!(polygon.iter().map(|p| p.x).reduce(f32::max), Some(right));
        assert_eq!(polygon.iter().map(|p| p.y).reduce(f32::min), Some(16.));
        assert_eq!(polygon.iter().map(|p| p.y).reduce(f32::max), Some(24.));
        assert_eq!(polygon.len() > 5, cap == StrokeCap::Round);
    }
    assert_eq!(
        tapered_stroke_outlines(&LINE, f32::MAX, 4.),
        tapered_stroke_outlines(&LINE, MAX_STROKE_WIDTH_PX, 4.)
    );
}

#[test]
fn moves_split_polygons_but_keep_global_arc_length_progress() {
    for fork in [40., 200.] {
        let path = [
            LINE[0],
            LINE[1],
            MoveTo(P::new(fork, 0.)),
            LineTo(P::new(fork + 120., 0.)),
        ];
        let polygons = collect(
            &path,
            ViewportTransform::default(),
            [4., 20.],
            StrokeCap::Butt,
        );
        assert_eq!(polygons.len(), 2);
        for (polygon, a, b) in [
            (&polygons[0], (0., 2.), (40., 4.)),
            (&polygons[1], (fork, 4.), (fork + 120., 10.)),
        ] {
            assert_eq!(polygon.len(), 5);
            for (x, r) in [a, b] {
                assert!(
                    polygon.contains(&ViewPoint::new(x, r))
                        && polygon.contains(&ViewPoint::new(x, -r))
                );
            }
        }
    }
}

#[test]
fn hairpin_and_reversal_stay_finite() {
    let path = [
        LINE[0],
        LINE[1],
        LineTo(ORIGIN),
        CubicTo {
            control1: P::new(-80., 0.),
            control2: P::new(-80., 1.),
            to: P::new(0., 1.),
        },
    ];
    assert!(
        !collect(
            &path,
            ViewportTransform::default(),
            [18., 2.],
            StrokeCap::Round
        )
        .is_empty()
    );
}

#[test]
fn invalid_widths_viewports_and_degenerate_paths_emit_nothing() {
    let vp = ViewportTransform::default();
    for w in [0., -1., f32::NAN, f32::INFINITY] {
        for widths in [[w, 1.], [1., w]] {
            assert!(collect(&LINE, vp, widths, StrokeCap::Round).is_empty());
            assert!(tapered_stroke_outlines(&LINE, widths[0], widths[1]).is_empty());
        }
    }
    assert!(
        collect(
            &LINE,
            ViewportTransform { zoom: 0., ..vp },
            [1.; 2],
            StrokeCap::Butt
        )
        .is_empty()
    );
    for path in [
        &LINE[..0],
        &LINE[..1],
        &[LINE[0], LineTo(ORIGIN)],
        &[LINE[0], LINE[1], LineTo(P::new(f32::NAN, 0.))],
    ] {
        assert!(collect(path, vp, [1.; 2], StrokeCap::Round).is_empty());
        assert!(tapered_stroke_outlines(path, 1., 1.).is_empty());
    }
}

// Count only the calling thread, including the default realloc and alloc_zeroed
// implementations which both call alloc. Confined to this integration binary.
thread_local! { static ALLOCS: Cell<usize> = const { Cell::new(0) }; }
struct Counter;
#[global_allocator]
static ALLOCATOR: Counter = Counter;

// SAFETY: forward layouts and pointers unchanged to the system allocator.
unsafe impl GlobalAlloc for Counter {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _ = ALLOCS.try_with(|c| c.set(c.get().wrapping_add(1)));
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[test]
fn warmed_stroke_buffers_reuse_all_allocations() {
    let path = [CURVE[0], CURVE[1], LINE[0], LINE[1]];
    let viewport = ViewportTransform::default();
    let mut walk = StrokeWalkScratch::default();
    let mut ribbon = RibbonScratch::default();
    let (mut bridge, mut outline, mut fades, mut stops) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut paint = || {
        assert!(build_bridge_path_into(
            &path,
            viewport,
            &[gap(0.25, 8.), gap(0.875, 4.)],
            &mut walk,
            &mut bridge
        ));
        prepare_crossing_fades_into(true, &mut walk.gaps, &mut fades, &mut stops);
        assert_eq!(stops.len(), 8);
        let mut count = 0;
        assert!(walk_tapered_stroke_outlines_into(
            &path,
            viewport,
            8.,
            2.,
            StrokeCap::Round,
            &mut walk,
            &mut ribbon,
            &mut outline,
            |_| count += 1
        ));
        assert_eq!(count, 2);
    };
    paint();
    ALLOCS.set(0);
    for _ in 0..32 {
        paint();
    }
    assert_eq!(ALLOCS.get(), 0);
}
