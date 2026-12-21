use jellyflow::geometry::{PopoverPlacement, place_popover_in_safe_area};
use jellyflow::grid::{MAX_GRID_TICKS, compute_grid_octaves, grid_axis_ticks};
use jellyflow::stroke::{
    DEFAULT_ANIMATED_DASH_PATTERN, EdgeVisualOptions, EdgeVisualRole, MAX_STROKE_WIDTH_PX,
    StrokeCap, marker_stroke_width_cap, resolve_edge_stroke_interval,
    resolve_edge_stroke_interval_with_cap, resolve_edge_visual_spec,
    resolve_summary_bracket_visual_state,
};
use jellyflow::{
    CanvasPoint, EdgeEndpointPosition, EdgeKind, EdgeMarkerKind, HandlePosition, MarkerMetrics,
    NodeEmphasis, NodeId, SummaryBracketPaintItem, ViewPoint, ViewRect, ViewSize, marker_metrics,
    resolve_marker_stroke_width, sample_polyline_marker_pose, straight_edge_path,
};

#[test]
fn marker_outlines_are_bounded_at_every_zoom() {
    use EdgeMarkerKind::*;

    for zoom in [0.04, 1.0, 8.0] {
        for scale in [0.5, 1.0, 1.35] {
            for kind in [
                None,
                Arrow,
                ArrowClosed,
                Circle,
                CircleOpen,
                Diamond,
                DiamondOpen,
                Bar,
                CrowFoot,
            ] {
                let metrics = marker_metrics(kind, zoom, scale);
                let (min, max) = match kind {
                    Arrow | DiamondOpen | CrowFoot => (1.4 * metrics.scale, 2.4 * metrics.scale),
                    CircleOpen => (1.4 * metrics.scale, 0.6 * metrics.radius_px),
                    Bar => {
                        let min = 1.8 * metrics.scale;
                        let max = (2.0 * metrics.center_inset_px - metrics.scale).max(min);
                        assert!(metrics.center_inset_px - max * 0.5 >= metrics.scale * 0.499);
                        (min, max)
                    }
                    _ => (0.0, 0.0),
                };
                assert_eq!(marker_stroke_width_cap(kind, metrics), max);
                let mid = (min + max) * 0.5;
                for (requested, expected) in [
                    (-1.0, min),
                    (f32::NAN, min),
                    (mid, mid),
                    (24.0, max),
                    (f32::INFINITY, max),
                ] {
                    assert_eq!(
                        resolve_marker_stroke_width(kind, metrics, requested),
                        expected
                    );
                }
            }
        }
    }

    let mut shallow = marker_metrics(Bar, 1.0, 1.0);
    shallow.center_inset_px = 0.5;
    assert_eq!(resolve_marker_stroke_width(Bar, shallow, 256.0), 1.8);
    let invisible = marker_metrics(Bar, 1.0, 0.0);
    assert_eq!(resolve_marker_stroke_width(Bar, invisible, 256.0), 0.0);
}

#[test]
fn crow_foot_marker_round_trips_with_snake_case() {
    let marker = EdgeMarkerKind::CrowFoot;
    let json = serde_json::to_string(&marker).unwrap();
    assert_eq!(json, r#""crow_foot""#);
    assert_eq!(
        serde_json::from_str::<EdgeMarkerKind>(&json).unwrap(),
        marker
    );
}

#[test]
fn crow_foot_metrics_scale_and_keep_the_outline_clear_of_the_border() {
    let marker = EdgeMarkerKind::CrowFoot;
    for (zoom, zoom_factor) in [(0.04, 0.75), (1.0, 1.0), (1.5625, 1.25), (8.0, 1.35)] {
        for marker_scale in [0.5, 1.0, 1.35] {
            let metrics = marker_metrics(marker, zoom, marker_scale);
            let scale = zoom_factor * marker_scale;
            assert!(metrics.is_visible());
            assert_eq!(metrics.scale, scale);
            assert_eq!(metrics.length_px, 10.0 * scale);
            assert_eq!(metrics.wing_px, 4.0 * scale);
            assert_eq!(metrics.radius_px, 0.0);
            assert_eq!(metrics.center_inset_px, 2.0 * scale);
            assert_eq!(metrics.chord_length_px, metrics.length_px);
            assert_eq!(metrics.shaft_trim_px, metrics.length_px);
            let maximum = marker_stroke_width_cap(marker, metrics);
            assert!(metrics.center_inset_px > maximum * std::f32::consts::FRAC_1_SQRT_2);
        }
    }
    for (zoom, marker_scale) in [
        (f32::NAN, 1.0),
        (f32::INFINITY, 1.0),
        (0.0, 1.0),
        (-1.0, 1.0),
        (1.0, 0.0),
        (1.0, -1.0),
        (1.0, f32::NAN),
        (1.0, f32::INFINITY),
        (1.0, f32::MAX),
    ] {
        let metrics = marker_metrics(marker, zoom, marker_scale);
        assert_eq!(metrics, MarkerMetrics::default());
        assert_eq!(resolve_marker_stroke_width(marker, metrics, 4.0), 0.0);
    }
}

#[test]
fn crow_foot_poses_point_outward_and_meet_the_shaft_at_both_ends() {
    let marker = EdgeMarkerKind::CrowFoot;
    let total = 100.0;
    let point_at = |distance: f64| ViewPoint::new((0.6 * distance) as f32, (0.8 * distance) as f32);
    let segments = [(point_at(0.0), point_at(total), total)];
    let interval = resolve_edge_stroke_interval(total, 2.0, 5.5, 1.0, 1.0, marker, marker).unwrap();
    for (from_start, tip, junction, sign, metrics) in [
        (
            true,
            interval.source_tip_px,
            interval.shaft.start,
            -1.0,
            interval.source_metrics,
        ),
        (
            false,
            interval.target_tip_px,
            interval.shaft.end,
            1.0,
            interval.target_metrics,
        ),
    ] {
        let pose = sample_polyline_marker_pose(
            &segments,
            interval.source_tip_px,
            interval.target_tip_px,
            tip,
            from_start,
            metrics,
        )
        .unwrap();
        let expected_direction = ViewPoint::new(0.6 * sign, 0.8 * sign);
        assert!(pose.direction.distance_to(expected_direction) < 1e-6);
        let expected_center = point_at(tip - f64::from(sign * metrics.center_inset_px));
        assert!(pose.inset_center().distance_to(expected_center) < 1e-5);
        let actual_junction = ViewPoint::new(
            pose.tip.x - pose.direction.x * metrics.length_px,
            pose.tip.y - pose.direction.y * metrics.length_px,
        );
        assert!(actual_junction.distance_to(point_at(junction)) < 1e-5);
    }
}

#[test]
fn projecting_caps_solve_the_radius_at_the_trimmed_position() {
    use EdgeMarkerKind::{Arrow, Bar, CrowFoot};

    for (source, target, expected_shaft) in
        [(Bar, Arrow, 3.5..93.0), (CrowFoot, CrowFoot, 12.0..84.5)]
    {
        let butt = resolve_edge_stroke_interval(100.0, 2.0, 5.5, 1.0, 1.0, source, target).unwrap();
        assert_eq!(butt.shaft, expected_shaft);
        for (width, end_width) in [(6.0, 6.0), (24.0, 8.0), (3.0, 31.0), (5.11, 2.03)] {
            for cap in [StrokeCap::Butt, StrokeCap::Round, StrokeCap::Square] {
                let interval = resolve_edge_stroke_interval_with_cap(
                    100.0, 2.0, 3.0, 1.0, 1.0, source, target, width, end_width, cap, 2.5,
                )
                .unwrap();
                assert_eq!(interval.path, 0.0..100.0);
                assert_eq!(interval.source_tip_px, 2.0);
                assert_eq!(interval.target_tip_px, 94.5);
                if cap == StrokeCap::Butt {
                    assert_eq!(interval, butt);
                } else {
                    let radius = |at: f64| {
                        (f64::from(width) + f64::from(end_width - width) * at / 100.0) * 0.5
                    };
                    let start = interval.shaft.start;
                    let end = interval.shaft.end;
                    assert!(interval.progress(start) > 0.0 && interval.progress(end) < 1.0);
                    assert!((start - radius(start) - butt.shaft.start).abs() < 1e-10);
                    assert!((end + radius(end) - butt.shaft.end).abs() < 1e-10);
                }
            }
        }
    }
}

#[test]
fn stroke_interval_respects_marker_overrides_visibility_and_exhaustion() {
    use EdgeMarkerKind::{
        Arrow, ArrowClosed, Bar, Circle, CircleOpen, CrowFoot, Diamond, DiamondOpen, None,
    };

    for kind in [None, ArrowClosed, Circle, CircleOpen, Diamond, DiamondOpen] {
        let backoff = if kind == None { 0.0 } else { 2.5 };
        let interval = resolve_edge_stroke_interval_with_cap(
            100.0,
            -5.0,
            -10.0,
            1.0,
            1.0,
            kind,
            kind,
            24.0,
            8.0,
            StrokeCap::Round,
            2.5,
        );
        assert_eq!(
            interval,
            resolve_edge_stroke_interval(100.0, 0.0, backoff, 1.0, 1.0, kind, kind)
        );
    }

    for (source, target) in [(Arrow, Bar), (CrowFoot, CrowFoot)] {
        let hidden = resolve_edge_stroke_interval_with_cap(
            60.0,
            2.0,
            3.0,
            1.0,
            0.0,
            source,
            target,
            24.0,
            8.0,
            StrokeCap::Round,
            2.5,
        )
        .unwrap();
        assert_eq!(hidden.shaft, 2.0..54.5);
        assert!(!hidden.source_metrics.is_visible() && !hidden.target_metrics.is_visible());
    }

    for (source, target) in [(Bar, Arrow), (CrowFoot, CrowFoot)] {
        for (width, end_width) in [(1.0, 64.0), (64.0, 1.0)] {
            let short = resolve_edge_stroke_interval_with_cap(
                5.0,
                0.0,
                0.0,
                1.0,
                1.0,
                source,
                target,
                width,
                end_width,
                StrokeCap::Round,
                -2.5,
            )
            .unwrap();
            assert!(short.shaft.is_empty());
            assert_eq!((short.source_tip_px, short.target_tip_px), (0.0, 5.0));
            assert!(short.source_metrics.is_visible() && short.target_metrics.is_visible());
        }
    }
    for (total, width) in [
        (0.0, 2.0),
        (5.5, 2.0),
        (f64::INFINITY, 2.0),
        (100.0, f32::NAN),
    ] {
        assert!(
            resolve_edge_stroke_interval_with_cap(
                total,
                0.0,
                3.0,
                1.0,
                1.0,
                Bar,
                Arrow,
                width,
                2.0,
                StrokeCap::Square,
                2.5,
            )
            .is_none()
        );
    }
}

#[test]
fn visual_spec_scales_both_taper_endpoints_and_assigns_role_halos() {
    use EdgeVisualRole::*;

    for kind in [EdgeKind::Flow, EdgeKind::Structural, EdgeKind::Reference] {
        let resting = if kind == EdgeKind::Structural {
            1.12
        } else {
            1.0
        };
        for (role, factor, alpha) in [
            (Default, resting, 0.0),
            (Dimmed, 0.9, 0.0),
            (Emphasized, 1.15, 0.14),
            (Hovered, 1.25, 0.22),
            (Selected, 1.45, 0.22),
            (
                AttachTarget {
                    label_slot: Some(1),
                },
                1.65,
                0.32,
            ),
            (SpliceTarget, 1.55, 0.28),
            (KnifeCut, 1.55, 0.28),
        ] {
            let spec = resolve_edge_visual_spec(
                EdgeVisualOptions::new(kind, 4.0, 5.0)
                    .with_role(role)
                    .with_end_width(3.0),
            )
            .unwrap();
            assert_eq!(spec.width_px, 10.0 * factor, "{kind:?} {role:?}");
            assert_eq!(spec.end_width_px, 6.0 * factor, "{kind:?} {role:?}");
            assert_eq!(spec.resting_width_px, 10.0 * resting);
            assert_eq!(spec.halo_alpha, alpha);
            assert_eq!(spec.halo_width_px, if alpha > 0.0 { 5.5 } else { 0.0 });
        }
    }

    for (width, zoom, expected) in [
        (f32::MAX, f32::MAX, MAX_STROKE_WIDTH_PX),
        (f32::MIN_POSITIVE, 0.04, 1.0),
        (f32::NAN, 4.0, 4.0),
        (-1.0, 1.0, 2.0),
    ] {
        let spec = resolve_edge_visual_spec(
            EdgeVisualOptions::new(EdgeKind::Flow, zoom, width).with_end_width(f32::INFINITY),
        )
        .unwrap();
        assert_eq!((spec.width_px, spec.end_width_px), (expected, expected));
    }
    for zoom in [f32::NAN, f32::INFINITY, 0.0, -1.0] {
        assert!(
            resolve_edge_visual_spec(EdgeVisualOptions::new(EdgeKind::Flow, zoom, 2.0)).is_none()
        );
    }
}

#[test]
fn dash_defaults_and_explicit_overrides_preserve_static_ink() {
    let cases = [
        (EdgeKind::Flow, false, None),
        (EdgeKind::Structural, false, None),
        (EdgeKind::Reference, false, Some((7.0, 5.0))),
        (EdgeKind::Reference, true, Some((4.0, 4.0))),
        (EdgeKind::Flow, true, Some((4.0, 4.0))),
    ];
    for (kind, proxied, inherited) in cases {
        let options = EdgeVisualOptions::new(kind, 2.0, 2.0).with_proxied(proxied);
        let resting = resolve_edge_visual_spec(options).unwrap();
        assert_eq!(
            (resting.dash, resting.moving, resting.phase_px),
            (inherited, false, 0.0)
        );

        let animated = options.with_animation(-24.0, 0.75);
        let spec = resolve_edge_visual_spec(animated).unwrap();
        assert_eq!(spec.dash, inherited.or(Some(DEFAULT_ANIMATED_DASH_PATTERN)));
        assert!(spec.moving);
        assert_eq!(spec.phase_px, -18.0);

        for stationary in [
            animated.with_reduce_motion(true),
            animated.with_role(EdgeVisualRole::Dimmed),
            animated.with_role(EdgeVisualRole::KnifeCut),
            options.with_animation(0.001, 0.75),
            options.with_animation(f32::NAN, 0.75),
            options.with_animation(f32::INFINITY, 0.75),
            options.with_animation(24.0, f64::MAX),
        ] {
            let spec = resolve_edge_visual_spec(stationary).unwrap();
            assert_eq!(
                (spec.dash, spec.moving, spec.phase_px),
                (inherited, false, 0.0)
            );
            let custom = resolve_edge_visual_spec(stationary.with_dash(0.1, f32::MAX)).unwrap();
            assert_eq!(custom.dash, Some((1.0, 4096.0)));
            assert!(!custom.moving);
            assert_eq!(custom.phase_px, 0.0);
        }

        let custom = resolve_edge_visual_spec(animated.with_dash(5.0, 3.0)).unwrap();
        assert_eq!(
            (custom.dash, custom.moving, custom.phase_px),
            (Some((5.0, 3.0)), true, -18.0)
        );
        for solid in [animated.without_dash(), animated.with_dash(5.0, f32::NAN)] {
            let spec = resolve_edge_visual_spec(solid).unwrap();
            assert_eq!((spec.dash, spec.moving, spec.phase_px), (None, false, 0.0));
        }
    }
}

#[test]
fn summary_brackets_use_selection_hover_then_emphasis() {
    let endpoint = |x| EdgeEndpointPosition {
        point: CanvasPoint::new(x, 0.0),
        position: HandlePosition::Top,
    };
    let path = straight_edge_path(endpoint(0.0), endpoint(100.0)).unwrap();
    let mut bracket = SummaryBracketPaintItem::new(
        NodeId::from_u64(1),
        NodeId::from_u64(2),
        HandlePosition::Top,
        path,
    );
    for (emphasis, resting) in [
        (NodeEmphasis::Normal, EdgeVisualRole::Default),
        (NodeEmphasis::Highlighted, EdgeVisualRole::Emphasized),
        (NodeEmphasis::Primary, EdgeVisualRole::Emphasized),
        (NodeEmphasis::Dimmed, EdgeVisualRole::Dimmed),
    ] {
        bracket.emphasis = emphasis;
        for (selected, hovered, role) in [
            (false, false, resting),
            (false, true, EdgeVisualRole::Hovered),
            (true, false, EdgeVisualRole::Selected),
            (true, true, EdgeVisualRole::Selected),
        ] {
            bracket.selected = selected;
            bracket.hovered = hovered;
            assert_eq!(resolve_summary_bracket_visual_state(&bracket), role);
        }
    }
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> ViewRect {
    ViewRect::new(ViewPoint::new(x, y), ViewSize::new(w, h))
}

#[test]
fn popover_centers_flips_and_clamps_within_a_translated_safe_area() {
    use PopoverPlacement::*;

    let safe = rect(10.0, 20.0, 200.0, 130.0);
    let anchor = rect(100.0, 70.0, 20.0, 10.0);
    let size = ViewSize::new(40.0, 30.0);
    for (side, expected) in [
        (AutoAroundPoint, (90.0, 85.0)),
        (Top, (90.0, 35.0)),
        (Bottom, (90.0, 85.0)),
        (Left, (55.0, 60.0)),
        (Right, (125.0, 60.0)),
    ] {
        assert_eq!(
            place_popover_in_safe_area(anchor, size, safe, side, 5.0, 0.0),
            ViewRect::new(ViewPoint::new(expected.0, expected.1), size)
        );
    }
    for (side, anchor, expected) in [
        (AutoAroundPoint, rect(198.0, 131.0, 8.0, 8.0), (170.0, 96.0)),
        (Top, rect(16.0, 21.0, 10.0, 8.0), (10.0, 34.0)),
        (Left, rect(11.0, 100.0, 8.0, 6.0), (24.0, 88.0)),
        (Right, rect(195.0, 145.0, 8.0, 6.0), (150.0, 120.0)),
        (Top, rect(80.0, 40.0, 20.0, 85.0), (70.0, 120.0)),
        (AutoAroundPoint, rect(-50.0, -20.0, 0.0, 0.0), (10.0, 20.0)),
    ] {
        let placed = place_popover_in_safe_area(anchor, size, safe, side, 5.0, 0.0);
        assert_eq!(
            placed,
            ViewRect::new(ViewPoint::new(expected.0, expected.1), size)
        );
    }
    assert_eq!(
        place_popover_in_safe_area(
            rect(100.0, 100.0, 20.0, 10.0),
            size,
            safe,
            Bottom,
            5.0,
            10.0
        ),
        rect(90.0, 65.0, 40.0, 30.0)
    );
    assert_eq!(
        place_popover_in_safe_area(
            rect(198.0, 131.0, 8.0, 8.0),
            size,
            safe,
            AutoAroundPoint,
            5.0,
            10.0
        ),
        rect(160.0, 96.0, 40.0, 30.0)
    );
}

#[test]
fn popover_stays_contained_at_ulp_boundaries_and_when_no_side_fits() {
    let safe = rect(0.2, 10.0, 70.01, 80.0);
    let fractional = place_popover_in_safe_area(
        rect(70.0, 24.0, 0.0, 0.0),
        ViewSize::new(25.3, 20.0),
        safe,
        PopoverPlacement::AutoAroundPoint,
        1.0,
        0.0,
    );
    assert_eq!(fractional.right(), safe.right());
    assert_eq!(fractional.top(), 25.0);

    let placed = place_popover_in_safe_area(
        rect(30.0, 50.0, 20.0, 20.0),
        ViewSize::new(500.0, 500.0),
        safe,
        PopoverPlacement::AutoAroundPoint,
        1.0,
        0.0,
    );
    assert_eq!(placed, safe);
    let size = ViewSize::new(40.0, 35.0);
    let safe = rect(10.0, 20.0, 80.0, 80.0);
    let anchor = rect(38.0, 40.0, 20.0, 38.0);
    let best = place_popover_in_safe_area(anchor, size, safe, PopoverPlacement::Top, 5.0, 0.0);
    assert_eq!(best, rect(28.0, 65.0, 40.0, 35.0));

    let far = rect(f32::MAX, f32::MAX, 0.0, 0.0);
    let placed =
        place_popover_in_safe_area(far, size, safe, PopoverPlacement::AutoAroundPoint, 8.0, 0.0);
    assert_eq!(placed, rect(50.0, 65.0, 40.0, 35.0));
}

#[test]
fn popover_rejects_invalid_inputs_and_clamps_negative_gap() {
    let safe = rect(0.0, 0.0, 100.0, 100.0);
    let anchor = rect(50.0, 50.0, 0.0, 0.0);
    let size = ViewSize::new(20.0, 20.0);
    let place = |anchor, size, safe, gap| {
        place_popover_in_safe_area(anchor, size, safe, PopoverPlacement::Bottom, gap, 0.0)
    };
    assert_eq!(
        place(anchor, size, safe, -5.0),
        rect(40.0, 50.0, 20.0, 20.0)
    );
    for invalid in [
        place(anchor, size, ViewRect::default(), 0.0),
        place(anchor, ViewSize::new(0.0, 20.0), safe, 0.0),
        place(anchor, ViewSize::new(f32::INFINITY, 20.0), safe, 0.0),
        place(rect(50.0, 50.0, -1.0, 0.0), size, safe, 0.0),
        place(rect(f32::NAN, 0.0, 0.0, 0.0), size, safe, 0.0),
        place(rect(f32::MAX, 0.0, f32::MAX, 0.0), size, safe, 0.0),
        place(anchor, size, safe, f32::NAN),
        place(anchor, size, safe, f32::INFINITY),
        place_popover_in_safe_area(anchor, size, safe, PopoverPlacement::Bottom, 0.0, 50.0),
        place_popover_in_safe_area(anchor, size, safe, PopoverPlacement::Bottom, 0.0, f32::NAN),
    ] {
        assert_eq!(invalid, ViewRect::default());
    }
}

#[test]
fn grid_tick_budget_preserves_in_range_phase_and_suppresses_dense_axes() {
    let extent = MAX_GRID_TICKS as f32 * 2.0;
    let ticks = grid_axis_ticks(-4.0, 1.0, 7.0, extent, 2.0, Some(4));
    assert_eq!(ticks.size_hint().1, Some(MAX_GRID_TICKS));
    assert_eq!(ticks.clone().count(), MAX_GRID_TICKS);
    let first = ticks.clone().next().unwrap();
    assert_eq!(first.pos_px, 7.0);
    assert!(!first.is_major);
    assert!(ticks.clone().nth(2).unwrap().is_major);
    assert_eq!(ticks.last().unwrap().pos_px, 7.0 + extent - 2.0);
    assert!(
        grid_axis_ticks(0.0, 1.0, 0.0, extent + 2.0, 2.0, None)
            .next()
            .is_none()
    );

    for step in [f32::from_bits(1), 1e-20, 1e-5] {
        let mut dense = grid_axis_ticks(f32::MAX, 1.0, -2.0, 1000.0, step, Some(3));
        assert_eq!(dense.size_hint(), (0, Some(0)));
        assert!(dense.next().is_none());
    }
    let [fine, coarse] = compute_grid_octaves(f32::MIN_POSITIVE, 1.0, false, true).unwrap();
    for layer in [fine, coarse] {
        assert!(layer.axis_ticks(0.0, 0.0, f32::MAX, None).next().is_none());
        assert_eq!(layer.axis_ticks(0.0, 0.0, layer.step_px, None).count(), 1);
    }
}
