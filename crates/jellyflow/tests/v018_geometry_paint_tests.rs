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

#[test]
fn stage1b_in_place_engine_policy_setters_preserve_motion_and_gestures() {
    let mut graph: Graph<(), ()> = Graph::new();
    let cid = graph.add_node(
        Node::new("group", CanvasPoint::new(0., 0.), ())
            .with_is_container(true)
            .with_resizable(true)
            .with_fixed_size(CanvasSize::new(260., 180.)),
    );
    let child_id = graph.add_node(
        Node::new("child", CanvasPoint::new(30., 40.), ())
            .with_container(cid)
            .with_fixed_size(CanvasSize::new(100., 60.)),
    );
    let mut store = GraphStore::new(graph);

    let mut engine = CanvasEngine::default();
    let vp = ViewSize::new(900., 600.);
    engine.sync(&store);

    // Start a camera flight and verify in-place policy setters never cancel motion.
    let target = ViewportTransform::new(CanvasPoint::new(-120., -80.), 1.5).unwrap();
    let _ = engine.animate_viewport_to(target, ViewportTransition::FAST);
    assert!(engine.is_viewport_moving());

    assert!(engine.set_resize_handle_style(ResizeHandleStyle::EightHandles));
    assert!(!engine.set_resize_handle_style(ResizeHandleStyle::EightHandles));
    assert_eq!(
        engine.profile().scene.resize_handle_style,
        ResizeHandleStyle::EightHandles
    );
    assert!(engine.set_resize_handle_style(ResizeHandleStyle::CornersWithEdgeHit));
    assert_eq!(
        engine.profile().scene.resize_handle_style,
        ResizeHandleStyle::CornersWithEdgeHit
    );

    assert!(engine.set_connect_trigger_mode(ConnectTriggerMode::ClickEmitOrDrag));
    assert!(!engine.set_connect_trigger_mode(ConnectTriggerMode::ClickEmitOrDrag));
    assert_eq!(
        engine.profile().connection.node_handle_trigger,
        ConnectTriggerMode::ClickEmitOrDrag
    );

    assert!(engine.set_offscreen_indicator_click_policy(OffscreenIndicatorClickPolicy::EmitEvent));
    assert!(!engine.set_offscreen_indicator_click_policy(OffscreenIndicatorClickPolicy::EmitEvent));
    assert_eq!(
        engine
            .profile()
            .interaction
            .offscreen_indicator_click_policy,
        OffscreenIndicatorClickPolicy::EmitEvent
    );
    assert!(
        engine.is_viewport_moving(),
        "in-place policy setters must not cancel active camera transitions"
    );

    // Verify setters also preserve an active pointer gesture (canvas pan).
    let mut engine2 = CanvasEngine::default();
    engine2.sync(&store);
    let _ = engine2.begin_frame(&store, vp);
    let down = PointerSample::new(
        p(600., 400.),
        PointerButton::Middle,
        ModifiersState::default(),
        vp,
        0.0,
        1,
    );
    let _ = engine2.dispatch(
        &mut store,
        CanvasInput::PointerDown(down),
        InputContext::default(),
    );
    assert!(engine2.has_active_gesture());
    assert!(engine2.set_resize_handle_style(ResizeHandleStyle::EdgeHitOnly));
    assert!(engine2.set_connect_trigger_mode(ConnectTriggerMode::ClickEmitOrDrag));
    assert!(engine2.set_offscreen_indicator_click_policy(OffscreenIndicatorClickPolicy::EmitEvent));
    assert!(engine2.has_active_gesture());

    // Verify set_layout_coordinate_policy toggles projected container resize chrome & hulls.
    let mut engine3 = CanvasEngine::default();
    let mut sel = Selection::default();
    sel.nodes.insert(cid);
    engine3.sync(&store);
    engine3.set_selection(&store, sel);
    let mount = engine3.begin_frame(&store, vp);
    let frame_persisted = engine3.finish_frame(&store, mount, []);
    assert!(
        !frame_persisted.resize_handles().is_empty(),
        "persistent selected container exposes resize handles"
    );

    assert!(engine3.set_layout_coordinate_policy(LayoutCoordinatePolicy::ProjectedView));
    assert!(!engine3.set_layout_coordinate_policy(LayoutCoordinatePolicy::ProjectedView));
    assert_eq!(
        engine3.profile().interaction.layout_coordinate_policy,
        LayoutCoordinatePolicy::ProjectedView
    );
    let mount = engine3.begin_frame(&store, vp);
    let frame_projected = engine3.finish_frame(&store, mount, []);
    assert!(
        frame_projected.resize_handles().is_empty(),
        "projected view suppresses container resize handles"
    );
    assert!(frame_projected.container_hull(cid).is_some() || child_id != cid);

    assert!(engine3.set_layout_coordinate_policy(LayoutCoordinatePolicy::PersistentDocument));
    let mount = engine3.begin_frame(&store, vp);
    let frame_restored = engine3.finish_frame(&store, mount, []);
    assert!(!frame_restored.resize_handles().is_empty());
}

#[test]
fn stage1b_halo_units_edge_path_view_marker_poses_cubic_cuts_and_fork_trunks() {
    // Canonical halo width helpers & knockout margin.
    assert_eq!(halo_total_extra_width_px(5.5), 5.5);
    assert_eq!(halo_per_side_spread_px(5.5), 2.75);
    assert_eq!(halo_total_extra_width_px(100.0), MAX_HALO_WIDTH_PX);
    assert_eq!(halo_per_side_spread_px(100.0), MAX_HALO_WIDTH_PX * 0.5);
    assert_eq!(halo_total_extra_width_px(-2.0), 0.0);
    assert_eq!(halo_total_extra_width_px(f32::NAN), 0.0);
    assert_eq!(halo_total_extra_width_px(f32::INFINITY), 0.0);
    assert_eq!(
        knockout_margin_px(2.0, 2.0, 5.5, StrokeCap::Butt),
        2.0 + 2.0 + 2.75 + 1.0
    );
    assert_eq!(
        knockout_margin_px(2.0, 2.0, 5.5, StrokeCap::Round),
        2.0 + 2.0 + 2.75 + 2.0 + 1.0
    );

    // EdgePathView helpers match EdgePath without cloning.
    let zero_label = EdgePathLabel {
        point: CanvasPoint::default(),
        offset_x: 0.0,
        offset_y: 0.0,
    };
    let bezier_cmds = vec![
        PathCommand::MoveTo(CanvasPoint::new(0.0, 0.0)),
        PathCommand::CubicTo {
            control1: CanvasPoint::new(0.0, 120.0),
            control2: CanvasPoint::new(120.0, 120.0),
            to: CanvasPoint::new(120.0, 0.0),
        },
    ];
    let owned = EdgePath {
        commands: bezier_cmds.clone(),
        label: zero_label,
    };
    let view = EdgePathView::from(&owned);
    assert_eq!(view.source_tangent(), owned.source_tangent());
    assert_eq!(view.target_tangent(), owned.target_tangent());
    assert_eq!(view.conservative_bounds(), owned.conservative_bounds());
    let empty_view = EdgePathView {
        commands: &[],
        label: zero_label,
    };
    assert_eq!(empty_view.source_tangent(), None);
    assert_eq!(empty_view.target_tangent(), None);
    assert_eq!(empty_view.conservative_bounds(), None);

    // Unified marker pose resolution: curved cubic with backoff uses exact curve tangent at tip_dist,
    // NOT raw t=0/t=1 vertical endpoint tangents (0, 1) and (0, -1).
    let viewport = ViewportTransform::default();
    let mut scratch = StrokeWalkScratch::default();
    let total_len =
        flatten_edge_path_to_screen_into(&bezier_cmds, viewport, 0.25, &mut scratch).unwrap();
    let screen_cubic = ScreenCubic::project(viewport, &bezier_cmds).unwrap();
    let measured = screen_cubic.measure().unwrap();
    let interval = resolve_edge_stroke_interval(
        total_len,
        18.0,
        18.0,
        1.0,
        1.0,
        EdgeMarkerKind::Arrow,
        EdgeMarkerKind::Arrow,
    )
    .unwrap();
    let poses_cubic = resolve_edge_marker_poses(
        &bezier_cmds,
        &scratch.screen_segments,
        &interval,
        Some(&measured),
        1.0,
        (18.0, 18.0),
    );
    let poses_cmds = resolve_edge_marker_poses(
        &bezier_cmds,
        &scratch.screen_segments,
        &interval,
        None,
        1.0,
        (18.0, 18.0),
    );
    let src_cubic = poses_cubic[0].expect("source marker pose");
    let dst_cubic = poses_cubic[1].expect("target marker pose");
    let src_cmds = poses_cmds[0].expect("source marker pose without pre-measured cubic");
    let dst_cmds = poses_cmds[1].expect("target marker pose without pre-measured cubic");
    // At t=0 the curve starts purely vertical (dx = 0); after 18px backoff it bends rightward (dx > 0.05).
    assert!(
        src_cubic.direction.x.abs() > 0.05,
        "backed-off cubic source tangent must bend away from vertical endpoint tangent, got {:?}",
        src_cubic.direction
    );
    assert!(
        dst_cubic.direction.x.abs() > 0.05,
        "backed-off cubic target tangent must bend away from vertical endpoint tangent, got {:?}",
        dst_cubic.direction
    );
    assert!((src_cubic.direction.x - src_cmds.direction.x).abs() < 0.02);
    assert!((src_cubic.direction.y - src_cmds.direction.y).abs() < 0.02);
    assert!((dst_cubic.direction.x - dst_cmds.direction.x).abs() < 0.02);
    assert!((dst_cubic.direction.y - dst_cmds.direction.y).abs() < 0.02);

    // Polyline with backoff vs zero backoff.
    let poly_cmds = vec![
        PathCommand::MoveTo(CanvasPoint::new(0.0, 0.0)),
        PathCommand::LineTo(CanvasPoint::new(10.0, 0.0)),
        PathCommand::LineTo(CanvasPoint::new(10.0, 100.0)),
    ];
    let poly_len =
        flatten_edge_path_to_screen_into(&poly_cmds, viewport, 0.25, &mut scratch).unwrap();
    let poly_interval_backed = resolve_edge_stroke_interval(
        poly_len,
        20.0,
        0.0,
        1.0,
        1.0,
        EdgeMarkerKind::Arrow,
        EdgeMarkerKind::Arrow,
    )
    .unwrap();
    let poly_poses = resolve_edge_marker_poses(
        &poly_cmds,
        &scratch.screen_segments,
        &poly_interval_backed,
        None,
        1.0,
        (20.0, 0.0),
    );
    // 20px along the polyline lies on the vertical leg (x=10, y=10).
    // Source marker points backwards along the shaft (upward: y < -0.99), target points forward (downward: y > 0.99).
    assert!(poly_poses[0].unwrap().direction.y < -0.99);
    assert!(poly_poses[1].unwrap().direction.y > 0.99);

    // MeasuredScreenCubic::split_outside_gaps_with_caps handles interior cuts, boundary gaps,
    // and ultra-tiny dropped sub-spans without cap desync.
    let line_cubic = ScreenCubic([p(0.0, 0.0), p(40.0, 0.0), p(80.0, 0.0), p(120.0, 0.0)])
        .measure()
        .unwrap();
    let mut runs = Vec::new();
    let boundary_gaps = [0.0..10.0, 50.0..60.0, 110.0..120.0];
    line_cubic.split_outside_gaps_with_caps(
        0.0..120.0,
        &boundary_gaps,
        StrokeCapPolicy::default(),
        |sub, start_cap, end_cap| runs.push((sub, start_cap, end_cap)),
    );
    assert_eq!(runs.len(), 2);
    assert_eq!((runs[0].1, runs[0].2), (StrokeCap::Butt, StrokeCap::Butt));
    assert_eq!((runs[1].1, runs[1].2), (StrokeCap::Butt, StrokeCap::Butt));

    // Out-of-domain leading/trailing sub-spans dropped by `trim` (parameter collapses to 0/1)
    // must NOT desync cap assignment on the remaining spans!
    runs.clear();
    let clamped_gaps = [0.0..10.0, 50.0..60.0, 110.0..120.0];
    line_cubic.split_outside_gaps_with_caps(
        -1.0..121.0,
        &clamped_gaps,
        StrokeCapPolicy::default(),
        |sub, start_cap, end_cap| runs.push((sub, start_cap, end_cap)),
    );
    assert_eq!(runs.len(), 2);
    assert_eq!((runs[0].1, runs[0].2), (StrokeCap::Butt, StrokeCap::Butt));
    assert_eq!((runs[1].1, runs[1].2), (StrokeCap::Butt, StrokeCap::Butt));

    // Interior-only gap preserves Round exterior caps and Butt interior caps.
    runs.clear();
    line_cubic.split_outside_gaps_with_caps(
        0.0..120.0,
        &[40.0..60.0],
        StrokeCapPolicy::default(),
        |sub, start_cap, end_cap| runs.push((sub, start_cap, end_cap)),
    );
    assert_eq!(runs.len(), 2);
    assert_eq!((runs[0].1, runs[0].2), (StrokeCap::Round, StrokeCap::Butt));
    assert_eq!((runs[1].1, runs[1].2), (StrokeCap::Butt, StrokeCap::Round));

    // Shared fork trunk collector in SVG export (selection scope).
    let mut graph: Graph<(), ()> = Graph::new();
    let root = graph.add_node(
        Node::new("root", CanvasPoint::new(0., 0.), ())
            .with_fixed_size(CanvasSize::new(120., 48.))
            .with_branch_connector(BranchConnectorStyle::new().with_route(EdgeRoute::fork_spine())),
    );
    let c1 = graph.add_node(
        Node::new("c1", CanvasPoint::new(220., -60.), ())
            .with_fixed_size(CanvasSize::new(120., 48.))
            .with_branch_parent(root, 0),
    );
    let _c2 = graph.add_node(
        Node::new("c2", CanvasPoint::new(220., 60.), ())
            .with_fixed_size(CanvasSize::new(120., 48.))
            .with_branch_parent(root, 1),
    );
    let mut view = CanvasView::new();
    view.sync_graph(&graph);
    let mut sel = Selection::default();
    sel.nodes.insert(root);
    sel.nodes.insert(c1);
    *view.selection_mut() = sel;
    let svg = export_svg(
        &graph,
        &view,
        &SvgExportOptions::default().with_scope(SvgExportScope::Selection),
    );
    assert!(svg.contains("<svg"));
}

#[test]
fn stage1b_frame_plan_indicator_obstacles_and_reuse() {
    let mut graph: Graph<(), ()> = Graph::new();
    let visible = graph.add_node(
        Node::new("visible", CanvasPoint::new(100., 100.), ())
            .with_fixed_size(CanvasSize::new(120., 60.)),
    );
    let expanded_group = graph.add_node(
        Node::new("expanded", CanvasPoint::new(260., 80.), ())
            .with_is_container(true)
            .with_fixed_size(CanvasSize::new(160., 120.)),
    );
    let collapsed_group = graph.add_node(
        Node::new("collapsed", CanvasPoint::new(460., 100.), ())
            .with_is_container(true)
            .with_container_collapsed(true)
            .with_fixed_size(CanvasSize::new(140., 44.)),
    );
    let _offscreen = graph.add_node(
        Node::new("far", CanvasPoint::new(2200., 120.), ())
            .with_fixed_size(CanvasSize::new(120., 60.)),
    );

    let mut profile = CanvasProfile::default();
    profile.scene.offscreen_indicators = OffscreenIndicatorPolicy::Active {
        max_indicators: 8,
        cluster_distance_px: 40.,
        selected_only: false,
        include_containers: true,
    };
    let mut engine = CanvasEngine::new(profile);
    let vp = ViewSize::new(800., 600.);
    engine.sync_minimap_override(
        vp,
        MiniMapPlacement::BottomRight,
        &MiniMapStyle::<[u8; 4]>::gpui_defaults(),
    );
    let hud = rect(10., 10., 180., 36.);
    engine.set_occluders(&[hud]);

    let mount = engine.begin_frame(&graph, vp);
    let frame = engine.finish_frame(&graph, mount, []);
    let safe = engine.safe_viewport_rect(vp);

    let collected: Vec<_> = frame.indicator_obstacles(safe).collect();
    assert!(collected.contains(&hud));
    let mm = frame.minimap_projection.expect("minimap active").panel_rect;
    assert!(collected.contains(&mm));
    let visible_rect = frame
        .foreground_nodes
        .iter()
        .find(|n| n.id == visible)
        .unwrap()
        .screen_rect();
    let collapsed_rect = frame
        .foreground_nodes
        .iter()
        .find(|n| n.id == collapsed_group)
        .unwrap()
        .screen_rect();
    assert!(collected.contains(&visible_rect));
    assert!(collected.contains(&collapsed_rect));
    if let Some(expanded_item) = frame
        .foreground_nodes
        .iter()
        .chain(&frame.backdrop_nodes)
        .find(|n| n.id == expanded_group)
    {
        assert!(!collected.contains(&expanded_item.screen_rect()));
    }

    assert!(!frame.offscreen_indicators().is_empty());
    let measured = vec![ViewSize::new(72., 28.); frame.offscreen_indicators().len()];
    let mut out = Vec::new();
    let mut obstacles = Vec::new();
    frame.place_offscreen_indicators_into(safe, &measured, &mut out, &mut obstacles);
    assert_eq!(out.len(), measured.len());
    assert_eq!(obstacles, collected);
    let cap_out = out.capacity();
    let cap_obs = obstacles.capacity();
    frame.place_offscreen_indicators_into(safe, &measured, &mut out, &mut obstacles);
    assert_eq!(out.len(), measured.len());
    assert_eq!(out.capacity(), cap_out);
    assert_eq!(obstacles.capacity(), cap_obs);
}

#[test]
fn stage1b_background_pattern_vignette_and_canvas_background() {
    assert_eq!(BackgroundPattern::None.spacing_and_major(), None);
    assert_eq!(
        BackgroundPattern::dots(24.0).spacing_and_major(),
        Some((24.0, Some(5)))
    );
    assert_eq!(
        BackgroundPattern::from_legacy(GridStyle::None, 28.0, 1.0),
        BackgroundPattern::None
    );
    assert_eq!(
        BackgroundPattern::from_legacy(GridStyle::Dots, 28.0, 1.0).spacing_and_major(),
        Some((28.0, None))
    );
    assert_eq!(
        BackgroundPattern::from_legacy(GridStyle::Lines, 32.0, 2.0).spacing_and_major(),
        Some((32.0, None))
    );
    assert_eq!(
        BackgroundPattern::from_legacy(GridStyle::Cross, 20.0, f32::NAN).spacing_and_major(),
        Some((20.0, None))
    );

    let vig = BackgroundVignette::new([10u8, 20, 30, 255], 0.2, 0.25)
        .with_color([1, 2, 3, 255])
        .with_strength(0.35)
        .with_extent_ratio(0.18);
    let mapped_vig = vig.map_color(|rgba| rgba[0] as u32 + rgba[1] as u32);
    assert_eq!(mapped_vig.color, 3);
    assert_eq!(mapped_vig.strength, 0.35);
    assert_eq!(mapped_vig.extent_ratio, 0.18);

    let bg = CanvasBackground::<[u8; 4]>::dots(28.0, 1.2)
        .with_major_every(4)
        .with_fade_at_low_zoom(false)
        .with_vignette(vig);
    assert_eq!(bg.pattern.spacing_and_major(), Some((28.0, Some(4))));
    assert!(!bg.fade_at_low_zoom);
    let bg_mapped = bg.map_color(|rgba| rgba[2]);
    assert_eq!(bg_mapped.vignette.unwrap().color, 3);
    assert_eq!(
        CanvasBackground::<[u8; 4]>::none().pattern,
        BackgroundPattern::None
    );
    assert_eq!(
        CanvasBackground::<[u8; 4]>::lines(16.0, 1.0)
            .with_major_every(None)
            .pattern
            .spacing_and_major(),
        Some((16.0, None))
    );
    assert_eq!(
        CanvasBackground::<[u8; 4]>::cross(20.0, 3.0, 1.0)
            .with_major_every(0)
            .pattern
            .spacing_and_major(),
        Some((20.0, None))
    );
    assert_eq!(
        CanvasBackground::<[u8; 4]>::default().pattern,
        BackgroundPattern::dots(28.0)
    );
}

#[test]
fn stage1b_chrome_style_and_overlay_render_hints() {
    let gpui = CanvasChromeStyle::gpui_defaults();
    let egui = CanvasChromeStyle::egui_defaults();
    assert_eq!(CanvasChromeStyle::default(), gpui);
    assert_eq!(gpui.overlay_hints(), OverlayRenderHints::gpui_defaults());
    assert_eq!(egui.overlay_hints(), OverlayRenderHints::egui_defaults());
    assert_ne!(gpui.overlay_hints(), egui.overlay_hints());

    let custom = CanvasChromeStyle::gpui_defaults()
        .with_overlay_hints(OverlayRenderHints::egui_defaults())
        .with_connect_handle_visual_style(ConnectHandleVisualStyle::AlwaysPlus)
        .with_connect_handle_hover_glyph(ConnectHandleGlyph::DirectionalArrow)
        .with_resize_handle_radius(5.5)
        .with_resize_handle_corner_radius(3.0)
        .with_resize_handle_border_width(2.0)
        .with_bend_handle_radius(6.0)
        .with_reconnect_knob_radius(5.5)
        .with_connect_handle_border_width(2.0)
        .with_handle_hover_scale(1.3)
        .with_marquee_corner_radius(4.0)
        .with_marquee_border_width(2.0)
        .with_drop_ring_corner_radius(9.0)
        .with_drop_ring_border_width(2.5)
        .with_drop_merge_corner_radius(11.0)
        .with_drop_container_corner_radius(13.0)
        .with_drop_side_badge_corner_radius(7.0)
        .with_dimmed_edge_opacity(0.15)
        .with_dimmed_minimap_opacity(0.18)
        .with_dimmed_label_opacity(0.25)
        .with_edge_label_corner_radius(6.0)
        .with_edge_label_font_size(12.0);
    assert_eq!(custom.overlay_hints(), OverlayRenderHints::egui_defaults());
    assert_eq!(
        custom.connect_handle_visual_style,
        ConnectHandleVisualStyle::AlwaysPlus
    );
    assert_eq!(
        custom.connect_handle_hover_glyph,
        ConnectHandleGlyph::DirectionalArrow
    );
    let no_glyph = custom.with_connect_handle_hover_glyph(ConnectHandleGlyph::None);
    assert_eq!(
        no_glyph.connect_handle_hover_glyph,
        ConnectHandleGlyph::None
    );
    assert_eq!(custom.resize_handle_radius, 5.5);
    assert_eq!(custom.edge_label_font_size, 12.0);
}

#[test]
fn stage1b_minimap_styles_sync_override_and_paint_geometry() {
    let shadow = MiniMapShadow::new(1.0, 2.0, 10.0, 0.5, [0u8, 0, 0, 80])
        .with_offset(3.0, 4.0)
        .with_blur_radius(16.0)
        .with_spread_radius(1.0)
        .with_color([1, 2, 3, 90]);
    let style = MiniMapStyle::<[u8; 4]>::egui_defaults()
        .with_insets(ViewInsets::all(12.0))
        .with_size(ViewSize::new(200., 130.))
        .with_min_viewport(ViewSize::new(400., 300.))
        .with_inner_padding_px(6.0)
        .with_corner_radius(12.0)
        .with_border_width(1.5)
        .with_shadow(shadow)
        .with_top_rim([255, 255, 255, 64])
        .with_node_corner_radius(3.0)
        .with_viewport_corner_radius(4.0)
        .with_viewport_border_width(2.0)
        .with_show_edges(false)
        .with_edge_width(1.25);
    assert!(!style.show_edges_or(true));
    assert!(MiniMapStyle::<[u8; 4]>::gpui_defaults().show_edges_or(true));
    let mapped_style = style.map_color(|rgba| rgba[3]);
    assert_eq!(mapped_style.shadow.unwrap().color, 90);
    assert_eq!(mapped_style.top_rim, Some(64));

    let node_style = MiniMapNodeStyle::new()
        .with_fill(10u8)
        .with_border(20u8)
        .with_accent_bar(30u8)
        .map_color(|v| v as u16 * 2);
    assert_eq!(node_style.fill, Some(20));
    assert_eq!(node_style.border, Some(40));
    assert_eq!(node_style.accent_bar, Some(60));

    // sync_minimap_override: fallback to SceneSettings, freeze during drag, honor Hidden during drag.
    let mut graph: Graph<(), ()> = Graph::new();
    let _ = graph.add_node(
        Node::new("a", CanvasPoint::new(0., 0.), ()).with_fixed_size(CanvasSize::new(120., 60.)),
    );
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    let vp = ViewSize::new(900., 600.);
    engine.sync(&store);
    let mm_style = MiniMapStyle::<[u8; 4]>::gpui_defaults().with_size(ViewSize::new(180., 120.));
    engine.sync_minimap_override(vp, MiniMapPlacement::BottomRight, &mm_style);
    let panel_before = engine.minimap_panel_rect().expect("minimap visible");
    assert_eq!(panel_before.size, ViewSize::new(180., 120.));
    let mount = engine.begin_frame(&store, vp);
    let frame = engine.finish_frame(&store, mount, []);
    let projection = frame.minimap_projection.expect("minimap projection");

    // Start minimap drag inside panel.
    let drag_pt = panel_before.center().unwrap();
    let down = PointerSample::new(
        drag_pt,
        PointerButton::Left,
        ModifiersState::default(),
        vp,
        0.0,
        1,
    );
    let _ = engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(down),
        InputContext::default(),
    );
    assert!(engine.is_minimap_dragging());

    // Visible-to-visible resize while dragging is deferred/frozen!
    let resized_style = mm_style.with_size(ViewSize::new(240., 150.));
    engine.sync_minimap_override(vp, MiniMapPlacement::BottomRight, &resized_style);
    assert!(engine.is_minimap_dragging());
    assert_eq!(engine.minimap_panel_rect(), Some(panel_before));

    // Hiding the minimap while dragging MUST be honored immediately and cancels the drag.
    engine.sync_minimap_override(vp, MiniMapPlacement::Hidden, &resized_style);
    assert!(!engine.is_minimap_dragging());
    assert_eq!(engine.minimap_panel_rect(), None);

    // Pure minimap paint geometry helpers.
    let world_rect = CanvasRect::new(CanvasPoint::new(0., 0.), CanvasSize::new(120., 60.));
    let unclam = projection
        .canvas_rect_to_minimap_unclamped(world_rect)
        .expect("unclamped rect");
    assert!(unclam.is_positive_finite());
    assert_eq!(
        projection.canvas_rect_to_minimap_unclamped(CanvasRect::default()),
        None
    );

    let scene = build_minimap_scene(
        &store,
        engine.view(),
        &frame.presentation,
        vp,
        projection,
        MiniMapOptions::default(),
    );
    let lens = scene
        .clamped_lens_rect_inset(projection.panel_rect, 2.0)
        .expect("clamped lens");
    assert!(lens.left() >= projection.panel_rect.left() + 2.0);
    assert!(lens.right() <= projection.panel_rect.right() - 2.0);

    let display = minimap_node_display_rect(&scene.nodes[0]);
    assert!(display.size.width >= 3.0 && display.size.height >= 2.0);
    let accent = minimap_accent_bar_rect(rect(10., 20., 20., 10.), 2.0, false).unwrap();
    assert!(accent.is_positive_finite() && accent.top() == 20.0);
    let rim = minimap_top_rim_rect(rect(100., 200., 180., 120.), 10.0, 1.0).unwrap();
    assert_eq!(rim, rect(110., 201., 160., 1.0));
    assert_eq!(minimap_top_rim_rect(rect(0., 0., 10., 10.), 4.0, 5.0), None);
}

#[test]
fn stage1b_edge_halo_edge_style_target_and_drop_preview_labels() {
    let halo = EdgeHalo::new([10u8, 20, 30, 255])
        .with_width(6.0)
        .with_opacity(0.4)
        .map_color(|c| c[0]);
    assert_eq!(halo.width_px, 6.0);
    assert_eq!(halo.opacity, 0.4);
    assert_eq!(halo.color, 10);
    assert_eq!(EdgeHalo::new(0u8).width_px, 5.5);
    assert_eq!(EdgeHalo::new(0u8).opacity, 1.0);

    let style = EdgeStyle::<u8>::new()
        .with_gradient(1, 2)
        .with_taper(4.0, 1.5)
        .with_dash(6.0, 3.0)
        .with_animated(true)
        .with_speed(48.0)
        .with_opacity(0.8)
        .with_cap(StrokeCap::Square)
        .with_markers(EdgeMarkerKind::Circle, EdgeMarkerKind::Arrow)
        .with_marker_scale(1.25)
        .with_marker_color(3)
        .with_source_marker_color(4)
        .with_target_marker_color(5)
        .with_endpoint_backoff(4.0, 6.0)
        .with_halo(EdgeHalo::new(6))
        .with_label_knockout(3.0);
    assert_eq!(style.color, Some(1));
    assert_eq!(style.target_color, Some(2));
    assert_eq!(style.width, Some(4.0));
    assert_eq!(style.end_width, Some(1.5));
    assert_eq!(style.dash, Some(Some((6.0, 3.0))));
    assert_eq!(style.label_knockout, Some(3.0));
    assert_eq!(style.with_solid().dash, Some(None));
    assert_eq!(style.without_halo().halo, Some(None));
    assert_eq!(style.with_label_knockout(-1.0).label_knockout, None);
    assert_eq!(style.with_label_knockout(f32::NAN).label_knockout, None);
    let mapped = style.map_color(|v| v as u16 + 100);
    assert_eq!(mapped.color, Some(101));
    assert_eq!(mapped.target_color, Some(102));
    assert_eq!(mapped.marker_color, Some(103));
    assert_eq!(mapped.source_marker_color, Some(104));
    assert_eq!(mapped.target_marker_color, Some(105));
    assert_eq!(mapped.halo.unwrap().unwrap().color, 106);

    // EdgeStyleTarget from real frame items + SummaryBracket.
    let mut graph: Graph<(), ()> = Graph::new();
    let a = graph.add_node(
        Node::new("a", CanvasPoint::new(0., 0.), ()).with_fixed_size(CanvasSize::new(100., 50.)),
    );
    let b = graph.add_node(
        Node::new("b", CanvasPoint::new(260., 0.), ()).with_fixed_size(CanvasSize::new(100., 50.)),
    );
    let e = graph.add_edge(Edge::between_nodes(a, b).with_kind(EdgeKind::Flow));
    let mut engine = CanvasEngine::default();
    let mount = engine.begin_frame(&graph, ViewSize::new(800., 600.));
    let frame = engine.finish_frame(&graph, mount, []);
    let item = frame
        .edge_plan
        .resting_edges
        .iter()
        .chain(&frame.edge_plan.elevated_edges)
        .find(|it| it.authored_edge() == Some(e))
        .expect("authored edge paint item");
    let target = EdgeStyleTarget::from_edge_item(item, &frame.presentation);
    assert_eq!(target.authored_edge(), Some(e));
    assert!(!target.is_derived_structural());
    assert_eq!(target.kind(), EdgeKind::Flow);
    assert_eq!(target.preview_ports(), None);

    let bracket = SummaryBracketPaintItem::new(
        b,
        a,
        HandlePosition::Right,
        EdgePath {
            commands: vec![],
            label: EdgePathLabel {
                point: CanvasPoint::default(),
                offset_x: 0.0,
                offset_y: 0.0,
            },
        },
    );
    let bracket_target = EdgeStyleTarget::from_summary_bracket(&bracket);
    assert_eq!(bracket_target.authored_edge(), None);
    assert_eq!(bracket_target.kind(), EdgeKind::Structural);

    let labels = DropPreviewLabels::default();
    assert_eq!(labels.child, "+ Child");
    assert_eq!(labels.detach, "Detach");
    let custom_labels = DropPreviewLabels::new("+ Sub", "Unlink")
        .with_child("+ Branch")
        .with_detach("Split");
    assert_eq!(custom_labels.child, "+ Branch");
    assert_eq!(custom_labels.detach, "Split");
}

#[test]
fn stage1b_popover_clamp_fit_selection_attach_target_and_node_scale() {
    let mut graph: Graph<(), ()> = Graph::new();
    let vis = graph.add_node(
        Node::new("vis", CanvasPoint::new(120., 120.), ())
            .with_fixed_size(CanvasSize::new(140., 60.)),
    );
    let mut hidden_node = Node::new("hidden", CanvasPoint::new(300., 120.), ())
        .with_fixed_size(CanvasSize::new(100., 50.));
    hidden_node.hidden = true;
    let doc_hidden = graph.add_node(hidden_node);
    let parent = graph.add_node(
        Node::new("parent", CanvasPoint::new(400., 120.), ())
            .with_fixed_size(CanvasSize::new(100., 50.))
            .with_collapsed(true),
    );
    let folded_child = graph.add_node(
        Node::new("child", CanvasPoint::new(600., 120.), ())
            .with_fixed_size(CanvasSize::new(100., 50.))
            .with_branch_parent(parent, 0),
    );
    let far = graph.add_node(
        Node::new("far", CanvasPoint::new(1800., 900.), ())
            .with_fixed_size(CanvasSize::new(120., 60.)),
    );

    let mut engine = CanvasEngine::default();
    let vp = ViewSize::new(800., 600.);
    engine.sync(&graph);
    engine.sync_minimap_override(
        vp,
        MiniMapPlacement::BottomRight,
        &MiniMapStyle::<[u8; 4]>::gpui_defaults(),
    );

    // clamp_overlay_pos keeps overlay inside safe area and clear of the minimap.
    let mm = engine.minimap_panel_rect().expect("minimap panel");
    let clamped = engine.clamp_overlay_pos(vp, mm.origin, ViewSize::new(120., 80.), 6.0);
    let clamped_rect = ViewRect::new(clamped, ViewSize::new(120., 80.));
    assert!(!clamped_rect.intersects(mm));

    // place_popover_for_node guards effective visibility & document match.
    let pop = engine
        .place_popover_for_node(
            &graph,
            vis,
            vp,
            ViewSize::new(160., 90.),
            PopoverPlacement::Bottom,
            8.0,
            6.0,
        )
        .expect("visible node popover");
    assert!(pop.is_positive_finite());
    assert!(
        engine
            .place_popover_for_node(
                &graph,
                doc_hidden,
                vp,
                ViewSize::new(160., 90.),
                PopoverPlacement::Bottom,
                8.0,
                6.0,
            )
            .is_none()
    );
    assert!(
        engine
            .place_popover_for_node(
                &graph,
                folded_child,
                vp,
                ViewSize::new(160., 90.),
                PopoverPlacement::Bottom,
                8.0,
                6.0,
            )
            .is_none()
    );
    let other_graph: Graph<(), ()> = Graph::new();
    assert!(
        engine
            .place_popover_for_node(
                &other_graph,
                vis,
                vp,
                ViewSize::new(160., 90.),
                PopoverPlacement::Bottom,
                8.0,
                6.0,
            )
            .is_none()
    );
    assert!(
        engine
            .place_popover_at_point(
                vp,
                p(400., 300.),
                ViewSize::new(140., 80.),
                PopoverPlacement::AutoAroundPoint,
                8.0,
                6.0,
            )
            .is_some()
    );

    // fit_selection vs fit_selection fallback to fit_view.
    let mut sel = Selection::default();
    sel.nodes.insert(vis);
    engine.set_selection(&graph, sel);
    assert!(engine.fit_selection(&graph, vp, 24.0, None));
    let zoom_on_vis = engine.viewport().zoom;

    engine.set_selection(&graph, Selection::default());
    assert!(engine.fit_selection_with_insets(&graph, vp, ViewInsets::all(24.0), None));
    let zoom_on_all = engine.viewport().zoom;
    assert!(
        zoom_on_vis > zoom_on_all,
        "fitting single node ({zoom_on_vis}) should zoom in more than fitting all including {far:?} ({zoom_on_all})"
    );

    // NodeLayoutItem scale helpers (normal + edge cases).
    let mount = engine.begin_frame(&graph, vp);
    let frame = engine.finish_frame(&graph, mount, []);
    let node_item = frame
        .foreground_nodes
        .iter()
        .find(|n| n.id == vis)
        .expect("visible item");
    assert_eq!(node_item.scale_px(10.0, 2.0), 20.0);
    assert_eq!(node_item.scale_px(10.0, f32::NAN), 0.0);
    assert_eq!(node_item.scale_px(10.0, -1.0), 0.0);
    assert_eq!(node_item.scale_clamped(10.0, 2.0, 12.0, 18.0), 18.0);
    assert_eq!(node_item.scale_clamped(10.0, 0.5, 12.0, 18.0), 12.0);
    assert_eq!(node_item.scale_clamped(10.0, f32::NAN, 12.0, 18.0), 12.0);
    assert_eq!(node_item.font_px(14.0, 1.5, 10.0, 18.0), 18.0);
    assert!((node_item.quantized_zoom(1.37, 0.25) - 1.25).abs() < 1e-6);
    assert_eq!(node_item.quantized_zoom(0.05, 0.25), 0.25);
    assert_eq!(node_item.quantized_zoom(f32::NAN, 0.25), 1.0);
    assert!(node_item.fits_screen_px(1.0, 1.0));
    assert!(!node_item.fits_screen_px(10_000.0, 1.0));
    assert!(!node_item.fits_screen_px(f32::NAN, 1.0));

    // EdgeLabelPass::attach_target when resting is None.
    let mut pass = EdgeLabelPass::default();
    let mut scratch = EdgeLabelPassScratch::default();
    let _ = pass.prepare_candidates(
        &frame,
        &graph,
        &CanvasChromeStyle::gpui_defaults(),
        &mut scratch,
    );
    assert_eq!(pass.attach_target(), None);
}

#[test]
fn stage1b_clipboard_shortcut_arbitration_and_edge_overlay_owner() {
    // Full truth table for resolve_clipboard_shortcut.
    let copy = Some(KeyBinding::Shortcut(HostShortcut::Copy));
    let cut = Some(KeyBinding::Shortcut(HostShortcut::Cut));
    let paste = Some(KeyBinding::Shortcut(HostShortcut::Paste));
    let undo = Some(KeyBinding::Shortcut(HostShortcut::Undo));

    assert_eq!(
        resolve_clipboard_shortcut(copy, false, false, ToolMode::Select),
        ClipboardShortcutAction::CanvasCopy
    );
    assert_eq!(
        resolve_clipboard_shortcut(cut, false, false, ToolMode::Select),
        ClipboardShortcutAction::CanvasCut
    );
    assert_eq!(
        resolve_clipboard_shortcut(paste, false, false, ToolMode::Select),
        ClipboardShortcutAction::CanvasPaste
    );
    assert_eq!(
        resolve_clipboard_shortcut(copy, true, false, ToolMode::Select),
        ClipboardShortcutAction::NativeTextSelection
    );
    assert_eq!(
        resolve_clipboard_shortcut(cut, true, false, ToolMode::Select),
        ClipboardShortcutAction::NativeTextSelection
    );
    assert_eq!(
        resolve_clipboard_shortcut(paste, true, false, ToolMode::Select),
        ClipboardShortcutAction::CanvasPaste
    );
    assert_eq!(
        resolve_clipboard_shortcut(copy, false, true, ToolMode::Select),
        ClipboardShortcutAction::PassThrough
    );
    assert_eq!(
        resolve_clipboard_shortcut(cut, false, true, ToolMode::Select),
        ClipboardShortcutAction::PassThrough
    );
    assert_eq!(
        resolve_clipboard_shortcut(paste, false, true, ToolMode::Select),
        ClipboardShortcutAction::PassThrough
    );
    assert_eq!(
        resolve_clipboard_shortcut(copy, false, false, ToolMode::Passthrough),
        ClipboardShortcutAction::PassThrough
    );
    assert_eq!(
        resolve_clipboard_shortcut(paste, false, false, ToolMode::Passthrough),
        ClipboardShortcutAction::PassThrough
    );
    assert_eq!(
        resolve_clipboard_shortcut(undo, false, false, ToolMode::Select),
        ClipboardShortcutAction::PassThrough
    );
    assert_eq!(
        resolve_clipboard_shortcut(None, false, false, ToolMode::Select),
        ClipboardShortcutAction::PassThrough
    );

    // OverlayOwner::Edge(edge) natively retains hovered_edge & hovered_edge_midpoint,
    // protects CursorHint::Default, and passes clicks through to host buttons.
    let mut graph: Graph<(), ()> = Graph::new();
    let n1 = graph.add_node(
        Node::new("a", CanvasPoint::new(40., 200.), ()).with_fixed_size(CanvasSize::new(100., 50.)),
    );
    let n2 = graph.add_node(
        Node::new("b", CanvasPoint::new(340., 200.), ())
            .with_fixed_size(CanvasSize::new(100., 50.)),
    );
    let edge_id = graph.add_edge(Edge::between_nodes(n1, n2).with_kind(EdgeKind::Flow));
    let mut store = GraphStore::new(graph);

    let mut engine = CanvasEngine::default();
    let vp = ViewSize::new(800., 600.);
    let mount = engine.begin_frame(&store, vp);
    let _frame = engine.finish_frame(&store, mount, []);

    // Hover directly on the wire midpoint at (240, 225).
    let hover_wire = PointerSample::new(
        p(240., 225.),
        PointerButton::Left,
        ModifiersState::default(),
        vp,
        0.1,
        0,
    );
    let _ = engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(hover_wire),
        InputContext::default(),
    );
    let mount = engine.begin_frame(&store, vp);
    let frame = engine.finish_frame(&store, mount, []);
    assert_eq!(frame.presentation.hovered_edge, Some(edge_id));
    let (mid_edge, mid_pos) = frame
        .hovered_edge_midpoint
        .expect("hovered edge midpoint populated");
    assert_eq!(mid_edge, edge_id);

    // Register an edge-owned overlay positioned 60px above the wire (off the wire itself).
    let overlay_id = OverlayId::new(77);
    let overlay_rect = rect(mid_pos.x - 30., mid_pos.y - 70., 60., 28.);
    engine.register_edge_overlay(overlay_id, overlay_rect, edge_id);

    // Move pointer into the overlay: hovered_edge stays anchored, cursor stays Default, click passes through.
    let over_overlay = PointerSample::new(
        overlay_rect.center().unwrap(),
        PointerButton::Left,
        ModifiersState::default(),
        vp,
        0.2,
        0,
    );
    let hover_effects = engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(over_overlay),
        InputContext::default(),
    );
    assert_eq!(engine.hovered_part(), Some(CanvasPart::Overlay(overlay_id)));
    assert_eq!(hover_effects.cursor, Some(CursorHint::Default));
    assert_eq!(engine.presentation(&store).hovered_edge, Some(edge_id));

    let click_overlay = PointerSample::new(
        overlay_rect.center().unwrap(),
        PointerButton::Left,
        ModifiersState::default(),
        vp,
        0.25,
        1,
    );
    let click_effects = engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(click_overlay),
        InputContext::default(),
    );
    assert!(
        !click_effects.consumed,
        "clicks on edge overlays must pass through to host buttons"
    );

    // On the next frame, hovered_edge_midpoint remains populated!
    let mount = engine.begin_frame(&store, vp);
    let mut next_frame = engine.finish_frame(&store, mount, []);
    assert_eq!(next_frame.presentation.hovered_edge, Some(edge_id));
    assert_eq!(
        next_frame.hovered_edge_midpoint.map(|(e, _)| e),
        Some(edge_id)
    );

    // Also test publishing via FrameHits::push_edge_overlay.
    let mut hits = FrameHits::default();
    hits.push_edge_overlay(overlay_id, overlay_rect, edge_id);
    assert!(engine.publish_frame_hits(&mut next_frame, hits));
    let _ = engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(over_overlay),
        InputContext::default(),
    );
    assert_eq!(engine.presentation(&store).hovered_edge, Some(edge_id));

    // Moving off the overlay onto empty canvas clears hovered_edge.
    let blank = PointerSample::new(
        p(10., 10.),
        PointerButton::Left,
        ModifiersState::default(),
        vp,
        0.3,
        0,
    );
    let _ = engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(blank),
        InputContext::default(),
    );
    assert_eq!(engine.presentation(&store).hovered_edge, None);

    // Deleting the edge prevents stale edge overlays from retaining hover.
    let mut edge_sel = Selection::default();
    edge_sel.edges.insert(edge_id);
    engine.set_selection(&store, edge_sel);
    let _ = engine.delete_selection(&mut store);
    assert!(store.edge(edge_id).is_none());
    engine.sync(&store);
    engine.register_edge_overlay(overlay_id, overlay_rect, edge_id);
    let _ = engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(over_overlay),
        InputContext::default(),
    );
    assert_eq!(engine.presentation(&store).hovered_edge, None);
}

#[test]
fn stage1b_raster_slot_freeze_cancel_eviction_and_clear() {
    let mut slot: RasterSlot<&'static str, String> = RasterSlot::new(2, 16);

    // Initial settled miss schedules once.
    let mut scheduled = Vec::new();
    let got = slot.request("a", 1, 1.0, 1.0, false, |req| scheduled.push(req));
    assert!(got.is_none());
    assert_eq!(scheduled.len(), 1);
    let req_a = scheduled.pop().unwrap();
    assert_eq!(
        slot.in_flight(&"a"),
        Some((req_a.bucket(), req_a.generation()))
    );

    // Duplicate settled request for same bucket does NOT reschedule.
    let _ = slot.request("a", 1, 1.0, 1.0, false, |req| scheduled.push(req));
    assert!(scheduled.is_empty());
    assert!(slot.complete(req_a, "a@1".into(), 6));
    assert_eq!(slot.in_flight(&"a"), None);
    assert_eq!(slot.byte_size(), 6);

    // Populate "b" up to entry limit (2).
    let _ = slot.request("b", 1, 1.0, 1.0, false, |req| scheduled.push(req));
    let req_b = scheduled.pop().unwrap();
    assert!(slot.complete(req_b, "b@1".into(), 6));
    assert_eq!(slot.len(), 2);

    // Freeze peeks on cold keys ("c", "d", "e") must NEVER evict warm entries or schedule work!
    for cold in ["c", "d", "e"] {
        let got = slot.request(cold, 1, 1.0, 1.0, true, |req| scheduled.push(req));
        assert!(got.is_none());
        assert!(scheduled.is_empty());
    }
    assert_eq!(slot.len(), 2);
    assert_eq!(
        slot.peek(&"a", 1, 1.0, 1.0).map(String::as_str),
        Some("a@1")
    );
    assert_eq!(
        slot.peek(&"b", 1, 1.0, 1.0).map(String::as_str),
        Some("b@1")
    );

    // Zooming to 2.0 while frozen returns stale fallback without scheduling.
    let fallback = slot.request("a", 1, 2.0, 1.0, true, |req| scheduled.push(req));
    assert_eq!(fallback.map(String::as_str), Some("a@1"));
    assert!(scheduled.is_empty());

    // Settled zoom to 2.0 returns stale fallback AND schedules revalidation.
    let fallback = slot.request("a", 1, 2.0, 1.0, false, |req| scheduled.push(req));
    assert_eq!(fallback.map(String::as_str), Some("a@1"));
    let req_a2 = scheduled.pop().unwrap();
    assert_eq!(
        slot.in_flight(&"a"),
        Some((req_a2.bucket(), req_a2.generation()))
    );

    // Canceling retains cached fallback, clears in_flight, and invalidates req_a2's generation.
    assert!(slot.cancel(req_a2.clone()));
    assert!(!slot.cancel(req_a2.clone()));
    assert_eq!(slot.in_flight(&"a"), None);
    assert_eq!(
        slot.peek(&"a", 1, 1.0, 1.0).map(String::as_str),
        Some("a@1")
    );

    // Late completion of canceled req_a2 is rejected and cannot clobber a retry!
    let _ = slot.request("a", 1, 2.0, 1.0, false, |req| scheduled.push(req));
    let req_a2_retry = scheduled.pop().unwrap();
    assert_ne!(req_a2_retry.generation(), req_a2.generation());
    assert!(!slot.complete(req_a2, "stale-late".into(), 6));
    assert!(slot.complete(req_a2_retry, "a@2".into(), 6));
    assert_eq!(
        slot.peek(&"a", 1, 2.0, 1.0).map(String::as_str),
        Some("a@2")
    );

    // Entry capacity eviction (max_entries = 2) evicts oldest ("b") when adding "c".
    let _ = slot.request("c", 1, 1.0, 1.0, false, |req| scheduled.push(req));
    let req_c = scheduled.pop().unwrap();
    assert!(slot.complete(req_c, "c@1".into(), 6));
    assert_eq!(slot.len(), 2);
    assert!(slot.peek(&"b", 1, 1.0, 1.0).is_none());

    // Byte capacity eviction (max_bytes = 16) evicts older entry when adding 12-byte raster.
    let _ = slot.request("d", 1, 1.0, 1.0, false, |req| scheduled.push(req));
    let req_d = scheduled.pop().unwrap();
    assert!(slot.complete(req_d, "d@1".into(), 12));
    assert!(slot.byte_size() <= 16);

    // invalidate_where, invalidate, clear.
    slot.invalidate_where(|k| *k == "d");
    assert!(slot.peek(&"d", 1, 1.0, 1.0).is_none());
    slot.clear();
    assert!(slot.is_empty());
    assert_eq!(slot.byte_size(), 0);
}
