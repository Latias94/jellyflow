use super::*;

// Degree elevation of the quadratic through its midpoint gives the exact cubic.
fn check(y: [f32; 4], expected: &[f32]) {
    for first in [false, true] {
        let mut graph: Graph = Graph::new();
        let mut node = |x, y: f32| {
            graph.add_node(node_at(x, y - 8.).with_fixed_size(CanvasSize::new(16., 16.)))
        };
        let (a, b, c, d) = (
            node(-16., 0.),
            node(96., 0.),
            node(-16., y[0]),
            node(96., y[3]),
        );
        let wire = |from, to| {
            Edge::with_anchors(
                from,
                EdgeAnchor::side(HandlePosition::Right),
                to,
                EdgeAnchor::side(HandlePosition::Left),
                (),
            )
        };
        graph.add_edge(
            wire(a, b)
                .with_route(EdgeRoute::Straight)
                .with_id(EdgeId::from_u64(if first { 2 } else { 1 })),
        );
        let mid = CanvasPoint::new(48., (y[0] + 3. * y[1] + 3. * y[2] + y[3]) / 8.);
        let curve = graph.add_edge(
            wire(c, d)
                .with_route(EdgeRoute::arc(0.).with_center(Some(mid)))
                .with_id(EdgeId::from_u64(if first { 1 } else { 2 })),
        );
        let store = GraphStore::new(graph);
        let mut profile = CanvasProfile::default();
        profile.scene.edge_crossings = EdgeCrossingPolicy::Gap {
            width_px: 10.,
            max_crossings: 4,
        };
        let mut engine = CanvasEngine::new(profile);
        engine.set_viewport(ViewportTransform::new(CanvasPoint::new(24., 24.), 4.).unwrap());
        let mut mount = MountPlan::default();
        let mut frame = FramePlan::default();
        let mut stroke = StrokeWalkScratch::default();
        for step in 0..20 {
            if step == 12 {
                engine.set_frame_budget_policy(FrameBudgetPolicy {
                    crossing_budget: CrossingBudgetPolicy::MinZoom(5.),
                    ..Default::default()
                });
            }
            if step == 15 {
                engine.animate_viewport_to(
                    ViewportTransform::new(CanvasPoint::new(28., 24.), 4.).unwrap(),
                    ViewportTransition::millis(120),
                );
                engine.set_frame_budget_policy(FrameBudgetPolicy {
                    crossing_budget: CrossingBudgetPolicy::DeferDuringCameraMotion,
                    ..Default::default()
                });
                assert!(engine.is_camera_active());
            }
            if step == 18 {
                for _ in 0..10 {
                    engine.tick(&store, 0.05);
                }
                assert!(!engine.is_camera_active());
            }
            let n = allocations(|| {
                engine.begin_frame_into(&store, ViewSize::new(720., 400.), &mut mount);
                assert_eq!(
                    engine.finish_frame_into(&store, &mut mount, &[], &mut frame),
                    FinishFrameStatus::Accepted
                );
            });
            if step >= 4 {
                assert_eq!(n, 0);
            }
            let plan = &frame.edge_plan;
            let lower = &plan.resting_edges[0];
            let upper = &plan.resting_edges[1];
            assert_eq!(lower.authored_edge() == Some(curve), first);
            let commands = plan
                .paint_commands(if first { lower } else { upper }, engine.view())
                .unwrap();
            assert_eq!(
                commands,
                &[
                    PathCommand::MoveTo(CanvasPoint::new(0., y[0])),
                    PathCommand::CubicTo {
                        control1: CanvasPoint::new(32., y[1]),
                        control2: CanvasPoint::new(64., y[2]),
                        to: CanvasPoint::new(96., y[3])
                    }
                ]
            );
            let gaps = plan.crossing_gaps(lower);
            if (12..18).contains(&step) {
                assert!(gaps.is_empty());
                continue;
            }
            assert_eq!(gaps.len(), expected.len());
            let projection = allocations(|| {
                let len = frame.project_edge_stroke_into(lower, &mut stroke).unwrap();
                assert_eq!(stroke.gaps.len(), gaps.len());
                for (cut, gap) in stroke.gaps.iter().zip(gaps) {
                    assert!(
                        ((cut.start + cut.end) * 0.5 - f64::from(gap.arc_fraction) * len).abs()
                            < 1e-5
                    );
                    assert!((cut.end - cut.start - 10.).abs() < 1e-5);
                }
            });
            if step >= 4 {
                assert_eq!(projection, 0);
            }
            assert!(plan.crossing_gaps(upper).is_empty());
            for (gap, &x) in gaps.iter().zip(expected) {
                assert!((gap.center_canvas.x - x).abs() < 0.0001, "{gap:?}");
                assert!(gap.center_canvas.y.abs() < 1e-6);
                assert_eq!(gap.width_px, 10.);
                if !first {
                    assert!((gap.arc_fraction - x / 96.).abs() < 1e-6);
                }
            }
        }
    }
}
#[test]
fn fine_crossing_has_zero_pixel_drift() {
    check([-9. / 16., 5. / 16., 11. / 16., 9. / 16.], &[24.]);
}
#[test]
fn fine_crossing_finds_both_transverse_cuts() {
    check([-0.25, 0.25, 0.25, -0.25], &[20.8, 75.2]);
}

#[test]
fn shared_upper_polyline_reuses_visible_segment_storage() {
    let mut graph: Graph = Graph::new();
    for i in 1..=33 {
        let y = if i == 33 { 0. } else { i as f32 * 10. };
        let a = graph.add_node(node_at(-16., y - 8.).with_fixed_size(CanvasSize::new(16., 16.)));
        let b = graph.add_node(
            node_at(400., if i == 33 { 322. } else { y - 8. })
                .with_fixed_size(CanvasSize::new(16., 16.)),
        );
        let mut edge = Edge::with_anchors(
            a,
            EdgeAnchor::side(HandlePosition::Right),
            b,
            EdgeAnchor::side(HandlePosition::Left),
            (),
        )
        .with_id(EdgeId::from_u64(i))
        .with_route(EdgeRoute::Straight);
        if i == 33 {
            let points = (1..=20000)
                .map(|j| CanvasPoint::new(200., j as f32 - 20000.))
                .collect();
            edge = edge
                .with_waypoints(points)
                .with_route(EdgeRoute::polyline());
        }
        graph.add_edge(edge);
    }
    let store = GraphStore::new(graph);
    let mut profile = CanvasProfile::default();
    profile.scene.edge_crossings = EdgeCrossingPolicy::Gap {
        width_px: 4.,
        max_crossings: 32,
    };
    let mut engine = CanvasEngine::new(profile);
    let mut mount = MountPlan::default();
    let mut frame = FramePlan::default();
    for step in 0..8 {
        let n = allocations(|| {
            engine.begin_frame_into(&store, ViewSize::new(420., 360.), &mut mount);
            assert_eq!(
                engine.finish_frame_into(&store, &mut mount, &[], &mut frame),
                FinishFrameStatus::Accepted
            );
        });
        assert_eq!(
            frame
                .edge_plan
                .resting_edges
                .iter()
                .filter(|e| !frame.edge_plan.crossing_gaps(e).is_empty())
                .count(),
            32
        );
        if step >= 4 {
            assert_eq!(n, 0);
        }
    }
}
