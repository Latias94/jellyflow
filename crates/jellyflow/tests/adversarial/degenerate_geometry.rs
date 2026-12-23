//! Degenerate & adversarial geometry torture tests.
//!
//! Exercises narrow/zero/huge coordinates, coincident endpoints, NaN/inf guards,
//! extreme zoom scales, narrow IndentOutline parents, radial diagonal braces,
//! thick markers, and tight-viewport label clearance.

use jellyflow::{
    BranchLayoutMode, BranchSummary, CanvasEngine, CanvasPoint, CanvasProfile, CanvasSize, Edge,
    EdgeEndpointPosition, EdgeMarkerKind, EdgePosition, EdgeRoute, Graph, GraphStore,
    HandlePosition, Node, StructuralConnectorMode, ViewPoint, ViewRect, ViewSize,
    ViewportTransform, marker_metrics, resolve_edge_label_rect, resolve_edge_path,
    sample_polyline_marker_pose_with_tangent,
};

const VIEW: ViewSize = ViewSize::new(1000.0, 700.0);

#[test]
fn crowded_batch_label_solver_keeps_finite_positions_in_a_tiny_viewport() {
    use jellyflow::{EdgeLabelCandidate, resolve_edge_label_rects};

    let viewport = ViewRect::new(ViewPoint::new(5.0, 10.0), ViewSize::new(7.0, 9.0));
    let valid = EdgeLabelCandidate::new(ViewPoint::new(0.0, 0.0), ViewSize::new(100.0, 20.0))
        .with_bend_handle(Some((ViewPoint::new(10.0, 15.0), f32::INFINITY)));
    let mut candidates = vec![valid; 300];
    candidates.extend([
        EdgeLabelCandidate::new(ViewPoint::new(f32::INFINITY, 0.0), valid.size),
        EdgeLabelCandidate::new(valid.center, ViewSize::new(0.0, 0.0)),
        EdgeLabelCandidate::new(valid.center, ViewSize::new(f32::NAN, 20.0)),
    ]);
    let dirty = ViewRect::new(ViewPoint::new(f32::NAN, 0.0), valid.size);
    let placed = resolve_edge_label_rects(viewport, &candidates, &[dirty, viewport]);
    assert!(
        placed[..300]
            .iter()
            .all(|r| r.is_some_and(ViewRect::is_positive_finite))
    );
    assert_eq!(&placed[300..], &[None, None, None]);
    assert_eq!(
        placed,
        resolve_edge_label_rects(viewport, &candidates, &[dirty, viewport])
    );
}

#[test]
fn degenerate_routes_and_nan_inf_inputs_never_panic_or_emit_nonfinite_geometry() {
    let extreme_points = [
        CanvasPoint::new(0.0, 0.0),
        CanvasPoint::new(1e-4, -1e-4),
        CanvasPoint::new(1e5, -1e5),
        CanvasPoint::new(-5000.0, 5000.0),
    ];
    let dirty_centers = [
        None,
        Some(CanvasPoint::new(0.0, 0.0)),
        Some(CanvasPoint::new(50.0, -500.0)),
        Some(CanvasPoint::new(f32::NAN, 10.0)),
        Some(CanvasPoint::new(10.0, f32::INFINITY)),
    ];
    let handles = [
        HandlePosition::Left,
        HandlePosition::Right,
        HandlePosition::Top,
        HandlePosition::Bottom,
    ];

    for &p0 in &extreme_points {
        for &p1 in &extreme_points {
            for &h0 in &handles {
                for &h1 in &handles {
                    let endpoints = EdgePosition {
                        source: EdgeEndpointPosition {
                            point: p0,
                            position: h0,
                        },
                        target: EdgeEndpointPosition {
                            point: p1,
                            position: h1,
                        },
                    };
                    for &center in &dirty_centers {
                        let routes = [
                            EdgeRoute::Straight,
                            EdgeRoute::Arc {
                                curvature: 0.0,
                                center,
                            },
                            EdgeRoute::Arc {
                                curvature: 1.5,
                                center,
                            },
                            EdgeRoute::Arc {
                                curvature: f32::NAN,
                                center,
                            },
                            EdgeRoute::Bezier {
                                curvature: 0.0,
                                center,
                            },
                            EdgeRoute::Bezier {
                                curvature: 2.0,
                                center,
                            },
                            EdgeRoute::smooth_step().with_center(center),
                            EdgeRoute::orthogonal().with_center(center),
                            EdgeRoute::mindmap_branch(),
                            EdgeRoute::fork_spine(),
                        ];
                        for route in routes {
                            if let Some(path) = resolve_edge_path(route, endpoints) {
                                assert!(
                                    path.label.point.is_finite(),
                                    "non-finite label for route={route:?} p0={p0:?} p1={p1:?}"
                                );
                                if let Some(bounds) = path.conservative_bounds() {
                                    assert!(
                                        bounds.is_finite(),
                                        "non-finite bounds for route={route:?}"
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn narrow_and_inverted_indent_outline_parents_never_detach_or_cut_backwards() {
    let cases = [
        // Narrow parent (width=5) with slightly indented child (left=7): rail must not overshoot parent.right() or child.left().
        (
            CanvasPoint::new(0.0, 0.0),
            CanvasSize::new(5.0, 24.0),
            CanvasPoint::new(7.0, 60.0),
            CanvasSize::new(80.0, 24.0),
        ),
        // Flush-left child (child.left == parent.left).
        (
            CanvasPoint::new(100.0, 0.0),
            CanvasSize::new(120.0, 32.0),
            CanvasPoint::new(100.0, 70.0),
            CanvasSize::new(100.0, 32.0),
        ),
        // Child dragged to the left AND above parent.
        (
            CanvasPoint::new(200.0, 200.0),
            CanvasSize::new(120.0, 32.0),
            CanvasPoint::new(40.0, 60.0),
            CanvasSize::new(100.0, 32.0),
        ),
        // Canonical wide parent with indented child below.
        (
            CanvasPoint::new(40.0, 40.0),
            CanvasSize::new(140.0, 36.0),
            CanvasPoint::new(84.0, 110.0),
            CanvasSize::new(120.0, 32.0),
        ),
    ];

    for (p_pos, p_size, c_pos, c_size) in cases {
        let mut graph = Graph::<()>::new();
        let parent = graph.add_node(Node::new("t", p_pos, ()).with_fixed_size(p_size));
        let mut child_node = Node::new("t", c_pos, ()).with_fixed_size(c_size);
        child_node.branch_parent = Some(parent);
        let child = graph.add_node(child_node);
        let store = GraphStore::new(graph);

        let mut profile = CanvasProfile::mindmap();
        profile.scene.structural_connectors =
            StructuralConnectorMode::derived(EdgeRoute::mindmap_branch());
        profile.drop.orientation = BranchLayoutMode::IndentOutline;
        let mut engine = CanvasEngine::new(profile);
        engine.sync(&store);

        let route = engine
            .view()
            .structural_route(child)
            .expect("outline structural route");
        let p_rect = engine.view().node_rect(&store, parent).unwrap();
        // Source point MUST stay attached to parent's bounding box (never floating in mid-air outside parent!).
        assert!(
            route.endpoints.source.point.x >= p_rect.left() - 1e-2
                && route.endpoints.source.point.x <= p_rect.right() + 1e-2
                && route.endpoints.source.point.y >= p_rect.top() - 1e-2
                && route.endpoints.source.point.y <= p_rect.bottom() + 1e-2,
            "outline source detached from parent: source={:?} p_rect={p_rect:?}",
            route.endpoints.source.point
        );
        assert!(route.bounds.is_finite());
    }
}

#[test]
fn resolve_edge_label_rect_survives_tiny_viewports_and_many_sibling_labels() {
    let viewports = [
        ViewRect::new(ViewPoint::default(), ViewSize::new(1000.0, 700.0)),
        ViewRect::new(ViewPoint::default(), ViewSize::new(120.0, 48.0)),
        ViewRect::new(ViewPoint::default(), ViewSize::new(0.0, 0.0)),
    ];
    for vp in viewports {
        let mut placed = Vec::new();
        let handle = Some((ViewPoint::new(60.0, 14.0), 16.0));
        for idx in 0..4 {
            let center = ViewPoint::new(60.0, 14.0 + idx as f32 * 4.0);
            let rect =
                resolve_edge_label_rect(center, ViewSize::new(72.0, 18.0), vp, handle, &placed)
                    .expect("label rect should remain valid");
            assert!(rect.is_positive_finite());
            if vp.size.height >= 200.0 {
                for &other in &placed {
                    let overlaps_y = rect.origin.y < other.origin.y + other.size.height
                        && other.origin.y < rect.origin.y + rect.size.height;
                    assert!(
                        !overlaps_y,
                        "sibling labels overlapped: {rect:?} vs {other:?}"
                    );
                }
            }
            placed.push(rect);
        }
    }
    assert!(
        resolve_edge_label_rect(
            ViewPoint::new(f32::NAN, 10.0),
            ViewSize::new(40.0, 20.0),
            ViewRect::new(ViewPoint::default(), VIEW),
            None,
            &[],
        )
        .is_none()
    );
}

#[test]
fn extreme_zooms_markers_and_radial_overlapping_summary_stay_finite() {
    for zoom in [0.04_f32, 0.25, 1.0, 8.0] {
        for kind in [
            EdgeMarkerKind::None,
            EdgeMarkerKind::Arrow,
            EdgeMarkerKind::ArrowClosed,
            EdgeMarkerKind::Circle,
            EdgeMarkerKind::CircleOpen,
            EdgeMarkerKind::Bar,
        ] {
            let metrics = marker_metrics(kind, 1.0, zoom);
            let segs = [(ViewPoint::new(0.0, 0.0), ViewPoint::new(100.0, 0.0), 100.0)];
            if let Some(pose) = sample_polyline_marker_pose_with_tangent(
                &segs, 0.0, 100.0, 100.0, false, metrics, None,
            ) {
                assert!(pose.tip.is_finite() && pose.direction.is_finite());
            }
        }
    }

    // Overlapping radial summary card (negative gaps on all 4 axes) falls back cleanly via center delta.
    let mut g = Graph::<()>::new();
    let r = g.add_node(
        Node::new("t", CanvasPoint::new(0.0, 0.0), ()).with_fixed_size(CanvasSize::new(80.0, 40.0)),
    );
    let mut c = Node::new("t", CanvasPoint::new(100.0, 100.0), ())
        .with_fixed_size(CanvasSize::new(100.0, 40.0));
    c.branch_parent = Some(r);
    let cid = g.add_node(c);
    let mut s = Node::new("t", CanvasPoint::new(120.0, 110.0), ())
        .with_fixed_size(CanvasSize::new(80.0, 40.0));
    s.branch_summary = Some(BranchSummary::new(r, vec![cid]));
    g.add_node(s);
    g.add_edge(Edge::reference(r, cid).with_route(EdgeRoute::arc(0.2)));
    let store = GraphStore::new(g);
    let mut profile = CanvasProfile::mindmap();
    profile.scene.structural_connectors =
        StructuralConnectorMode::derived(EdgeRoute::mindmap_branch());
    profile.drop.orientation = BranchLayoutMode::Radial;
    let mut engine = CanvasEngine::new(profile);
    engine.sync(&store);
    engine.set_viewport(ViewportTransform::new(CanvasPoint::default(), 0.05).unwrap());
    let mount = engine.begin_frame(&store, VIEW);
    let frame = engine.finish_frame(&store, mount, []);
    assert!(frame.viewport.is_valid());
    for brace in &frame.edge_plan.summary_brackets {
        assert!(
            frame
                .edge_plan
                .bracket_path(brace)
                .unwrap()
                .label
                .point
                .is_finite()
        );
    }
}
