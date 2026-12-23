//! External host coverage for the shared v0.18 paint pipeline.
#![forbid(unsafe_code)]
use jellyflow::*;
fn p(x: f32, y: f32) -> ViewPoint {
    ViewPoint::new(x, y)
}
fn rect(x: f32, y: f32, w: f32, h: f32) -> ViewRect {
    ViewRect::new(p(x, y), ViewSize::new(w, h))
}
fn sample(x: f32, y: f32, d: f64) -> StrokeSample {
    StrokeSample {
        point: p(x, y),
        distance_px: d,
    }
}

#[test]
fn screen_pipeline_resets_on_error_and_preserves_absolute_distance() {
    let commands = [
        PathCommand::MoveTo(CanvasPoint::new(0., 0.)),
        PathCommand::LineTo(CanvasPoint::new(50., 0.)),
    ];
    let path = flatten_commands(&commands, EdgeFlattenOptions::default()).unwrap();
    assert_eq!(
        path.project_point(CanvasPoint::new(25., 5.))
            .unwrap()
            .progress,
        0.5
    );
    let viewport = ViewportTransform {
        zoom: 2.,
        ..Default::default()
    };
    let mut s = StrokeWalkScratch::default();
    let clip = rect(0., -1., 100., 2.);
    let mut capacities = None;
    for _ in 0..3 {
        let len = flatten_edge_path_to_screen_into(&commands, viewport, 0.1, &mut s).unwrap();
        assert_eq!(len, 100.);
        assert_eq!(s.flatten_segments, path.segments);
        let gap = EdgeCrossingGap::new(CanvasPoint::default(), 0.5, 10.);
        resolve_crossing_arc_gaps_into(len, &[gap, gap], &mut s.gaps);
        expand_knockout_rects_into(&[rect(11., -1., 8., 2.)], 1., &mut s.knockouts);
        let mut expected = [0.0..10., 20.0..45., 55.0..100.].into_iter();
        assert!(walk_visible_stroke_runs_with_scratch(
            &s.screen_segments,
            0.0..len,
            clip,
            &s.knockouts,
            &s.gaps,
            None,
            0.,
            0,
            &mut s.intervals,
            &mut s.run,
            |run| {
                assert_eq!(
                    Some(run[0].distance_px..run[1].distance_px),
                    expected.next()
                );
            }
        ));
        assert_eq!(expected.next(), None);
        assert!(!segments_intersect_rect_with_gaps_scratch(
            &s.screen_segments,
            0.0..len,
            rect(46., -1., 8., 2.),
            &s.knockouts,
            &s.gaps,
            &mut s.intervals
        ));
        let cap = [
            s.flatten_segments.capacity(),
            s.screen_segments.capacity(),
            s.intervals.capacity(),
            s.run.capacity(),
            s.gaps.capacity(),
            s.knockouts.capacity(),
        ];
        assert_eq!(*capacities.get_or_insert(cap), cap);
    }
    let policy = StrokeCapPolicy::default();
    assert_eq!(
        policy.caps(0.0..45., 0.0..100., &s.gaps),
        [StrokeCap::Round, StrokeCap::Butt]
    );
    assert_eq!(
        policy.caps(55.0..100., 0.0..100., &s.gaps),
        [StrokeCap::Butt, StrokeCap::Round]
    );
    assert_eq!(
        flatten_edge_path_to_screen_into(&commands[1..], viewport, 0.1, &mut s),
        None
    );
    assert!(s.screen_segments.is_empty() && s.flatten_segments.is_empty());
}

#[test]
fn hull_and_knockout_visitors_reuse_their_contours() {
    let rects = [CanvasRect::new(
        CanvasPoint::default(),
        CanvasSize::new(20., 10.),
    )];
    let mut scratch = HullScratch::default();
    let first = compute_rounded_hull_with_scratch(&rects, 3., 2., &mut scratch).unwrap();
    assert_eq!(first, &compute_rounded_hull(&rects, 3., 2.).unwrap());
    let ptr = first.path().as_ptr();
    assert!(compute_rounded_hull_with_scratch(&[], 3., 2., &mut scratch).is_none());
    assert_eq!(
        compute_rounded_hull_with_scratch(&rects, 3., 2., &mut scratch)
            .unwrap()
            .path()
            .as_ptr(),
        ptr
    );
    let mut s = StrokeWalkScratch::default();
    let mut spans = Vec::new();
    walk_knockout_polyline_spans_with_scratch(
        &[p(0., 0.), p(10., 0.), p(20., 0.)],
        &[100., 110., 120.],
        &[rect(5., -1., 10., 2.)],
        &mut s.intervals,
        &mut s.run,
        |run| spans.push(run.to_vec()),
    );
    assert_eq!(
        spans,
        [
            vec![sample(0., 0., 100.), sample(5., 0., 105.)],
            vec![sample(15., 0., 115.), sample(20., 0., 120.)]
        ]
    );
}

#[test]
fn native_cubics_split_at_arc_distances_and_use_tip_tangent() {
    let c = ScreenCubic([p(0., 0.), p(0., 100.), p(100., 100.), p(100., 0.)])
        .measure()
        .unwrap();
    assert!((c.length() - 200.).abs() < 1e-6);
    let mut pieces = Vec::new();
    c.split_outside_gaps(10.0..195., &[45.0..55., 90.0..110.], |piece| {
        pieces.push(piece)
    });
    assert_eq!(pieces.len(), 3);
    for (piece, expected) in pieces.iter().zip([35., 35., 85.]) {
        assert!((piece.length() - expected).abs() < 1e-4);
    }
    let interval = resolve_edge_stroke_interval(
        c.length(),
        100.,
        0.,
        1.,
        1.,
        EdgeMarkerKind::Bar,
        EdgeMarkerKind::Bar,
    )
    .unwrap();
    let pose = c.marker_pose(&interval, true).unwrap();
    assert!(
        pose.tip.distance_to(p(50., 75.)) < 1e-4 && pose.direction.distance_to(p(-1., 0.)) < 1e-5
    );
    let flat = ScreenCubic([p(0., 0.), p(0., 0.), p(0., 0.), p(20., 0.)])
        .measure()
        .unwrap();
    let i = resolve_edge_stroke_interval(
        20.,
        0.,
        0.,
        1.,
        1.,
        EdgeMarkerKind::Bar,
        EdgeMarkerKind::None,
    )
    .unwrap();
    assert_eq!(flat.marker_pose(&i, true).unwrap().direction, p(-1., 0.));
    assert!(flat.trim(25.0..30.).is_none());
}

#[test]
fn every_visible_marker_has_a_canonical_outline() {
    use EdgeMarkerKind as K;
    for kind in [
        K::Arrow,
        K::ArrowClosed,
        K::Diamond,
        K::DiamondOpen,
        K::Circle,
        K::CircleOpen,
        K::Bar,
        K::CrowFoot,
    ] {
        let m = marker_metrics(kind, 1., 1.);
        let pose = MarkerPose::new(p(20., 50.), p(1., 0.), m);
        let s = resolve_marker_shape(kind, pose, 40., Default::default()).unwrap();
        assert!(s.cull_bounds.is_positive_finite());
        assert_eq!(s.stroke_width_px, marker_stroke_width_cap(kind, m));
        assert_eq!(
            s.fill_mode,
            match kind {
                K::CircleOpen | K::DiamondOpen => MarkerFillMode::BackgroundMask,
                K::Circle | K::Diamond | K::ArrowClosed => MarkerFillMode::Fill,
                _ => MarkerFillMode::Stroke,
            }
        );
        match s.geometry {
            MarkerGeometry::Circle {
                center,
                outer_radius_px,
                stroke_radius_px,
            } => {
                assert_eq!(center, pose.inset_center());
                assert_eq!(outer_radius_px, m.radius_px);
                assert!(
                    (stroke_radius_px + s.stroke_width_px * 0.5 - outer_radius_px).abs() < 1e-5
                );
                assert!((s.cull_bounds.right() - pose.tip.x).abs() < 1e-4);
            }
            MarkerGeometry::CrowFoot(lines) => assert!(
                lines
                    .iter()
                    .flatten()
                    .all(|&v| s.cull_bounds.contains_point(v))
            ),
            MarkerGeometry::Bar(points) => {
                assert!(points.iter().all(|&v| s.cull_bounds.contains_point(v)))
            }
            MarkerGeometry::Arrow(points) | MarkerGeometry::Triangle(points) => {
                assert!(points.iter().all(|&v| s.cull_bounds.contains_point(v)))
            }
            MarkerGeometry::Diamond(points) => {
                assert!(points.iter().all(|&v| s.cull_bounds.contains_point(v)))
            }
        }
    }
}

#[test]
fn scanlines_clip_self_crossings_and_bound_the_work() {
    let bow = [p(0., 0.), p(10., 10.), p(0., 10.), p(10., 0.)];
    let mut scratch = Vec::new();
    let mut rows = 0;
    let mut area = 0.;
    walk_even_odd_scanlines(&bow, rect(0., 0., 10., 10.), 1000., &mut scratch, |r| {
        rows += 1;
        area += r.size.width * r.size.height;
    });
    assert_eq!(rows, paint::MAX_SCANLINES);
    assert!((area - 50.).abs() < 0.01);
    let concave = [
        p(0., 0.),
        p(8., 0.),
        p(8., 8.),
        p(6., 8.),
        p(6., 2.),
        p(2., 2.),
        p(2., 8.),
        p(0., 8.),
    ];
    let mut spans = Vec::new();
    walk_even_odd_scanlines(&concave, rect(1., 4., 6., 1.), 1., &mut scratch, |r| {
        spans.push(r)
    });
    assert_eq!(spans, [rect(1., 4., 1., 1.), rect(6., 4., 1., 1.)]);
}

#[test]
fn physical_geometry_and_overlay_fallback() {
    for bad in [0., -1., f32::NAN, f32::INFINITY] {
        assert!(ViewPoint::from_physical(1., 2., bad).is_none());
        assert!(ViewSize::from_physical(bad, 2., 1.).is_none());
    }
    assert_eq!(ViewPoint::from_physical(-4., 0., 2.), Some(p(-2., 0.)));
    assert_eq!(
        ViewSize::from_physical(20., 10., 2.),
        Some(ViewSize::new(10., 5.))
    );
    let safe = rect(0., 0., 100., 60.);
    let size = ViewSize::new(30., 20.);
    let place = |area: ViewRect| Some(ViewRect::new(area.origin, size));
    assert_eq!(
        place_overlay_avoiding_panel(safe, size, Some(rect(0., 0., 20., 10.)), 2., place),
        Some(rect(0., 12., 30., 20.))
    );
    assert_eq!(
        place_overlay_avoiding_panel(safe, size, Some(safe), 0., place),
        place(safe)
    );
    let panels = build_vignette_trapezoids(safe, 0.25).unwrap();
    assert_eq!(
        panels[0].vertices,
        [p(0., 0.), p(100., 0.), p(75., 15.), p(25., 15.)]
    );
    assert_eq!(panels[0].vertices[2], panels[1].vertices[3]);
    assert!(build_vignette_trapezoids(safe, f32::NAN).is_none());
    assert_eq!(CanvasChromeStyle::gpui_defaults().resize_handle_radius, 4.);
    assert_eq!(CanvasChromeStyle::egui_defaults().resize_handle_radius, 3.5);
}

#[test]
fn ribbon_join_groups_and_bands_preserve_fans_and_seams() {
    let run = [
        sample(0., 0., 0.),
        sample(30., 0., 30.),
        sample(30., 30., 60.),
    ];
    let points = run.map(|s| s.point);
    let r = [3.; 3];
    let mut scratch = RibbonScratch::default();
    assert_eq!(
        solve_ribbon_joins_with_scratch(&points, &r, 0.65, &mut scratch),
        solve_ribbon_joins_with_fringe(&points, &r, 0.65)
    );
    assert_eq!(
        solve_ribbon_inner_joins_with_scratch(&points, &r, 1., &mut scratch),
        solve_ribbon_inner_joins(&points, &r, 1.)
    );
    let mut bands = GradientBandBuilder::default();
    let mut polygon = Vec::new();
    let mut visits = 0;
    solve_ribbon_sections_with_scratch(
        &run,
        StrokeCap::Round,
        |_| 3.,
        |sections| {
            ribbon_outline_polygon_into(sections, &mut polygon);
            assert_eq!(polygon.first(), polygon.last());
            assert!(!polygon.is_empty());
            bands.walk(
                sections,
                2.,
                |_, _| false,
                |band| {
                    assert_eq!(band.fan, visits == 1);
                    assert_eq!(band.joint_backing.is_some(), visits < 2);
                    assert_eq!(band.outline.first(), band.outline.last());
                    visits += 1;
                },
            );
            bands.walk(
                sections,
                2.,
                |first, next| first == 0. && next == 60.,
                |band| assert_eq!(band.outline, polygon),
            );
        },
        &mut scratch,
    );
    assert_eq!(visits, 3);
}

#[test]
fn mesh_supports_ink_mixed_caps_fringe_and_atomic_rollback() {
    let mut mesh = RibbonMeshBuilder::default();
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    let run = [
        sample(0., 0., 10.),
        sample(20., 0., 30.),
        sample(20., 20., 50.),
    ];
    let options = RibbonMeshOptions {
        caps: [StrokeCap::Square, StrokeCap::Butt],
        per_point_half_width: Some(&[2., 3., 4.]),
        ..Default::default()
    };
    assert!(mesh.append(&run, 0.0..100., options, &mut vertices, &mut indices));
    assert!(
        vertices
            .iter()
            .any(|v| v.pos == p(-2., 2.) && v.progress == 0.1)
    );
    assert!(
        vertices
            .iter()
            .any(|v| v.pos == p(24., 20.) && v.progress == 0.5)
    );
    assert!(vertices.iter().any(|v| v.coverage == 0.));
    assert!(vertices.iter().all(|v| v.coverage == 0. || v.pos.y <= 20.));
    let sizes = (vertices.len(), indices.len());
    let huge = [sample(0., 0., 0.), sample(f32::MAX, 0., 1.)];
    let bad = RibbonMeshOptions {
        half_widths: [1., f32::MAX],
        caps: [StrokeCap::Butt, StrokeCap::Square],
        ..Default::default()
    };
    assert!(!mesh.append(&huge, 0.0..1., bad, &mut vertices, &mut indices));
    assert_eq!(sizes, (vertices.len(), indices.len()));
    assert!(mesh.append_fork(
        p(0., 0.),
        p(0., 30.),
        [p(-15., 0.), p(15., 0.)],
        Default::default(),
        &mut vertices,
        &mut indices
    ));
    assert!(
        indices[sizes.1..]
            .iter()
            .all(|&i| (sizes.0..vertices.len()).contains(&(i as usize)))
    );
    assert_eq!(indices.len() % 3, 0);
    let mut counts = [0; 2];
    for (i, scale) in [1., 4.].into_iter().enumerate() {
        vertices.clear();
        indices.clear();
        assert!(mesh.append(
            &run,
            0.0..60.,
            RibbonMeshOptions {
                pixels_per_point: scale,
                fringe_px: 0.,
                ..Default::default()
            },
            &mut vertices,
            &mut indices
        ));
        assert!(vertices.iter().all(|v| v.coverage == 1.));
        counts[i] = vertices.len();
    }
    assert!(counts[1] > counts[0]);
}

type Cache = SwrRasterCache<&'static str, u32>;
fn request(cache: &mut Cache, key: &'static str, rev: u64, scale: f32) -> (u32, u64) {
    let SwrLookup::Empty {
        request_bucket,
        generation,
    } = cache.lookup(key, rev, scale, false)
    else {
        panic!("expected a miss")
    };
    (request_bucket, generation)
}
#[test]
fn raster_tokens_do_not_survive_new_requests_content_or_invalidation() {
    let mut c = Cache::new(4, 10);
    let (a, g) = request(&mut c, "a", 1, 1.);
    assert_eq!(request(&mut c, "a", 1, 1.001), (a, g));
    assert!(c.commit("a", 1, a, g, 7, 4));
    assert!(!c.commit("a", 1, a, g, 9, 4));
    assert_eq!(c.lookup("a", 1, 1., true), SwrLookup::Exact(&7));
    let SwrLookup::StaleFallback {
        cached,
        cached_scale,
        request_bucket: b,
        generation: h,
    } = c.lookup("a", 1, 2., true)
    else {
        panic!()
    };
    assert_eq!((*cached, cached_scale), (7, 1.));
    assert_eq!(request(&mut c, "a", 1, 2.), (b, h));
    let (d, k) = request(&mut c, "a", 1, 3.);
    assert!(!c.commit("a", 1, b, h, 8, 4));
    let (e, l) = request(&mut c, "a", 2, 3.);
    assert_eq!(c.byte_size(), 0);
    assert!(!c.commit("a", 1, d, k, 8, 4));
    c.invalidate(&"a");
    let (f, m) = request(&mut c, "a", 2, 3.);
    assert!(!c.commit("a", 2, e, l, 8, 4));
    assert!(c.commit("a", 2, f, m, 9, 4));
}
#[test]
fn raster_lru_obeys_both_budgets_and_prefix_invalidation() {
    let mut c = Cache::new(2, 10);
    let insert = |c: &mut Cache, key, size| {
        let (b, g) = request(c, key, 1, 1.);
        assert!(c.commit(key, 1, b, g, 7, size));
    };
    insert(&mut c, "x/a", 3);
    insert(&mut c, "x/b", 3);
    assert_eq!(c.lookup("x/a", 1, 1., false), SwrLookup::Exact(&7));
    insert(&mut c, "y", 4);
    assert!(!c.invalidate(&"x/b"));
    assert_eq!(c.byte_size(), 7);
    c.invalidate_prefix("x/");
    assert_eq!(c.byte_size(), 4);
    insert(&mut c, "z", 8);
    assert_eq!(c.len(), 1);
    assert_eq!(c.byte_size(), 8);
    let (b, g) = request(&mut c, "z", 1, 2.);
    assert!(!c.commit("z", 1, b, g, 9, 11));
    assert_eq!(c.lookup("z", 1, 1., true), SwrLookup::Exact(&7));
}

#[test]
fn thick_round_shaft_has_flat_interior_cuts_in_vector_outlines() {
    let mut scratch = RibbonScratch::default();
    let mut outline = Vec::new();
    let gaps = [20.0..30., 50.0..60.];
    let mut count = 0;
    for_each_shaft_segment(0.0..100., &gaps, |span| {
        let caps = StrokeCapPolicy::default().caps(span.clone(), 0.0..100., &gaps);
        let run = [span.start, span.end].map(|d| sample(d as f32, 0., d));
        solve_ribbon_sections_with_caps(
            &run,
            caps,
            |_| 12.,
            |sections| {
                ribbon_outline_polygon_into(sections, &mut outline);
                if span.start > 0. {
                    assert!(outline.iter().all(|p| p.x >= span.start as f32));
                }
                if span.end < 100. {
                    assert!(outline.iter().all(|p| p.x <= span.end as f32));
                }
                assert_eq!(sections[0].round_cap, span.start == 0.);
                assert_eq!(sections[1].round_cap, span.end == 100.);
                count += 1;
            },
            &mut scratch,
        );
    });
    assert_eq!(count, 3);
}

#[test]
fn graph_clipboard_requires_the_same_document_and_live_gesture() {
    let id = GraphId::from_u64(1);
    let a = DocumentKey::new(id, Some(1));
    let b = DocumentKey::new(id, Some(2));
    let mut tracker = ClipboardOwnershipTracker::default();
    let mut scope = PasteGestureScope::default();
    let state = NativeClipboardState::Empty;
    tracker.observe_native(state);
    tracker.mark_graph_copy(a);
    scope.begin(b, 1);
    assert_eq!(
        tracker.decide_paste(&mut scope, b, 1, state),
        ClipboardPasteDecision::Delegate
    );
    scope.begin(a, 1);
    scope.cancel();
    assert_eq!(
        tracker.decide_paste(&mut scope, a, 1, state),
        ClipboardPasteDecision::Delegate
    );
    scope.begin(a, 1);
    assert_eq!(
        tracker.decide_paste(&mut scope, a, 2, state),
        ClipboardPasteDecision::Delegate
    );
    scope.begin(a, 1);
    assert_eq!(
        tracker.decide_paste(&mut scope, a, 1, state),
        ClipboardPasteDecision::TryGraph
    );
    tracker.native_changed(state);
    assert!(tracker.ownership(a).is_none());
}
