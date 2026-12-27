use super::edges::{paint_fork_trunks, resolve_test_wire};
use super::grid::vignette_panels;
use super::stroke::{
    add_outline, gradient_bands, ribbon_builder, screen_length, screen_segments, stroke_clip,
};
use super::{ScreenPoint, opacity, view_to_window};
use crate::BackgroundVignette;
use crate::backend::{
    Bounds, ContentMask, Hsla, linear_color_stop, linear_gradient, point, px, size,
};
use crate::backend::{PaintedPath, hsla};
use crate::{CanvasAppearance, EdgeStyle, StrokeCap};
use jellyflow::{
    CanvasPoint, CanvasView, DropIntent, DropPreview, EdgeInkInput, EdgeKind, EdgeMarkerKind,
    EdgePaintPlan, EdgeStrokeInterval, InteractionPresentation, MAX_HALO_WIDTH_PX,
    MAX_STROKE_WIDTH_PX, MAX_VISIBLE_DASHES, NodeEmphasis, NodeId, PathCommand, StrokeSample,
    SummaryBracketPaintItem, ViewEdgeId, ViewPoint, ViewRect, ViewSize, ViewportTransform,
    resolve_edge_stroke_interval, ribbon_outline_polygon, sanitize_dash_pattern,
    solve_ribbon_sections, walk_visible_stroke_runs,
};

fn pt(x: f32, y: f32) -> ScreenPoint {
    point(px(x), px(y))
}

fn untrimmed(total: f64) -> EdgeStrokeInterval {
    resolve_edge_stroke_interval(
        total,
        0.,
        0.,
        1.,
        1.,
        EdgeMarkerKind::None,
        EdgeMarkerKind::None,
    )
    .unwrap()
}

fn sample((point, distance_px): (ViewPoint, f64)) -> StrokeSample {
    StrokeSample { point, distance_px }
}

fn signed_area(points: &[ViewPoint]) -> f32 {
    points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .map(|(a, b)| a.x * b.y - a.y * b.x)
        .sum::<f32>()
        * 0.5
}

#[test]
fn resize_outline_uses_the_requested_dash_period_and_live_bounds() {
    let mask = ContentMask {
        bounds: Bounds::new(pt(0., 0.), size(px(700.), px(480.))),
    };
    let render = |width, dash| {
        let rect = Bounds::new(pt(100., 140.), size(px(width), px(150.)));
        let path = super::interaction::group_resize_path(rect, dash).unwrap();
        let painted = PaintedPath::new(path, 1., mask, hsla(0., 0., 0., 1.).into());
        let (mut paints, mut curves) = (Vec::new(), Vec::new());
        painted.append_to(&mut paints, &mut curves, &mut Vec::new());
        assert_eq!(paints[0].bounds, rect.dilate(px(0.5)).scale(1.));
        curves.len()
    };
    let resting = render(360., (5., 4.));
    assert!(resting > render(360., (10., 8.)));
    assert!(resting < render(440., (5., 4.)));
}

#[test]
fn paint_path_commands_emits_fill_solid_stroke_and_dash_geometry() {
    use crate::{CanvasPaintContext, CanvasPaintLayer};
    use jellyflow::{CanvasEngine, CanvasProfile, FrameHits, Graph};
    use std::{cell::RefCell, rc::Rc};

    let graph: Graph = Graph::new();
    let mut engine = CanvasEngine::new(CanvasProfile::default());
    let viewport_size = ViewSize::new(700., 480.);
    let mount = engine.begin_frame(&graph, viewport_size);
    let frame = engine.finish_frame(&graph, mount, []);
    let bounds = Bounds::new(pt(30., 40.), size(px(700.), px(480.)));
    let context = CanvasPaintContext {
        viewport: frame.viewport,
        lod: frame.stats().lod,
        frame: Rc::new(frame),
        hits: Rc::new(RefCell::new(FrameHits::default())),
        min_hit_size: ViewSize::default(),
        hit_clip: ViewRect::new(ViewPoint::default(), viewport_size),
        layer: CanvasPaintLayer::AboveForeground,
        bounds,
        viewport_size,
        visible_canvas: None,
    };
    let commands = [
        PathCommand::MoveTo(CanvasPoint::new(80., 90.)),
        PathCommand::LineTo(CanvasPoint::new(380., 90.)),
        PathCommand::LineTo(CanvasPoint::new(380., 190.)),
        PathCommand::LineTo(CanvasPoint::new(80., 190.)),
        PathCommand::LineTo(CanvasPoint::new(80., 90.)),
    ];
    let fill = hsla(0.3, 0.8, 0.45, 1.);
    let stroke = hsla(0.6, 0.8, 0.45, 1.);
    let render = |dash| {
        let mut output = Vec::new();
        context.for_each_command_path(
            &commands,
            Some(fill),
            Some((stroke, 2.)),
            dash,
            |path, color| {
                let painted = PaintedPath::new(path, 1., ContentMask { bounds }, color.into());
                let mut paints = Vec::new();
                let mut curves = Vec::new();
                painted.append_to(&mut paints, &mut curves, &mut Vec::new());
                assert!(painted.tile_count() > 0 && !curves.is_empty());
                assert_eq!(paints[0].color, color.into());
                output.push((color, curves.len()));
            },
        );
        output
    };
    let solid = render(None);
    let dashed = render(Some((8., 6.)));
    assert_eq!([solid[0].0, solid[1].0], [fill, stroke]);
    assert_eq!(dashed.len(), 2);
    assert_eq!(dashed[0], solid[0]);
    assert_eq!(dashed[1].0, stroke);
    assert!(dashed[1].1 > solid[1].1);
    assert_eq!(render(Some((0., 6.))), solid);
}

#[test]
fn foldbacks_and_short_bends_keep_round_outer_edges_at_the_joint_color() {
    let gray = |l| hsla(0., 0., l, 0.5);
    for end in [
        ViewPoint::new(0., 0.),
        ViewPoint::new(10., 35.),
        ViewPoint::new(10., -35.),
        ViewPoint::new(100., 1.),
    ] {
        let joint = ViewPoint::new(100., 0.);
        let total = 100. + screen_length(end, joint);
        let run = [(ViewPoint::new(0., 0.), 0.), (joint, 100.), (end, total)].map(sample);
        let radius = |d: f64| 6.0 - d as f32 / 50.0;
        let mut bands = Vec::new();
        solve_ribbon_sections(&run, StrokeCap::Butt, radius, |sections| {
            let arc: Vec<_> = sections.iter().filter(|s| s.center == joint).collect();
            assert!(arc.len() > 2);
            // A short final leg shares the cap anchor, while a reversal pivots at the bend.
            let inner = if end.y == 1. {
                sections.last().unwrap().left
            } else {
                joint
            };
            for section in arc {
                assert_eq!(section.distance_px, 100.);
                let outer = if section.left == inner {
                    section.right
                } else {
                    assert_eq!(section.right, inner);
                    section.left
                };
                assert!((outer.distance_to(joint) - 4.).abs() < 0.001);
            }
            assert!(signed_area(&ribbon_outline_polygon(sections)) < 0.);
            gradient_bands(
                &mut Default::default(),
                2.,
                sections,
                &untrimmed(total),
                gray(0.),
                gray(1.),
                |points, angle, from, to, _| {
                    assert!(angle.is_finite());
                    assert!(signed_area(points) < 0.);
                    bands.push((from.color, to.color));
                },
            );
        });
        let at_joint = gray((100. / total) as f32);
        assert_eq!(bands.first().unwrap().0, gray(0.));
        assert_eq!(bands.last().unwrap().1, gray(1.));
        assert!(bands.windows(2).all(|w| w[0].1 == w[1].0));
        assert!(bands.contains(&(at_joint, at_joint)));
    }
}

#[test]
fn overlapping_round_dashes_use_nonzero_winding_at_rest_and_in_motion() {
    let bounds = Bounds::new(pt(-20., -20.), size(px(160.), px(40.)));
    for phase in [0.0, 3.5] {
        let mut builder = ribbon_builder();
        let mut contours = 0;
        walk_visible_stroke_runs(
            &[(ViewPoint::new(0., 0.), ViewPoint::new(120., 0.), 120.)],
            0.0..120.,
            stroke_clip(bounds, 20.),
            &[],
            Some((8., 4.)),
            phase,
            MAX_VISIBLE_DASHES,
            |run| {
                solve_ribbon_sections(
                    run,
                    StrokeCap::Round,
                    |d| 6.0 - (d / 120.) as f32,
                    |sections| {
                        let outline = ribbon_outline_polygon(sections);
                        assert!(signed_area(&outline) < 0.0);
                        contours += 1;
                        add_outline(&mut builder, ScreenPoint::default(), &outline);
                    },
                );
            },
        );
        assert_eq!(contours, 10);
        let path = PaintedPath::new(
            builder.build().unwrap(),
            1.,
            ContentMask { bounds },
            hsla(0., 0., 0., 1.).into(),
        );
        assert!(path.tile_count() > 0);
        let mut paints = vec![];
        path.append_to(&mut paints, &mut vec![], &mut vec![]);
        assert!(!paints[0].even_odd.as_bool());
    }
}

#[test]
fn u_turn_gradient_uses_arc_distance_and_identical_join_vertices() {
    let run = [
        (ViewPoint::new(0., 0.), 0.),
        (ViewPoint::new(100., 0.), 100.),
        (ViewPoint::new(100., 100.), 200.),
        (ViewPoint::new(0., 100.), 300.),
    ]
    .map(sample);
    let gray = |l| hsla(0., 0., l, 1.);
    for end_radius in [6., 2.] {
        solve_ribbon_sections(
            &run,
            StrokeCap::Round,
            |d| 6. + (end_radius - 6.) * (d / 300.) as f32,
            |sections| {
                let mut bands = vec![];
                gradient_bands(
                    &mut Default::default(),
                    2.,
                    sections,
                    &untrimmed(300.),
                    gray(0.),
                    gray(1.),
                    |points, angle, from, to, join| {
                        assert_eq!(join.is_some(), bands.len() < 4);
                        if let Some(join) = join {
                            let backing = join;
                            assert!(points.contains(&backing[1]));
                            assert!(points.contains(&backing[4]));
                            assert!(signed_area(&backing) < 0.);
                        }
                        assert!(signed_area(points) < 0.);
                        bands.push((points.to_vec(), angle, from, to));
                    },
                );
                assert_eq!(bands.len(), 5);
                for (i, angle) in [90., 180., 270.].into_iter().enumerate() {
                    let (p, actual_angle, from, to) = &bands[2 * i];
                    assert_eq!(*actual_angle, angle);
                    assert_eq!(from.color, gray(i as f32 / 3.));
                    assert_eq!(to.color, gray((i + 1) as f32 / 3.));
                    assert!(from.percentage < to.percentage);
                    assert!(from.percentage > 0. && to.percentage < 1.);
                    assert_eq!(p.len(), if i == 1 { 5 } else { 12 });
                    if i > 0 {
                        let prev = &bands[2 * i - 2].0;
                        let (fan, _, start, end) = &bands[2 * i - 1];
                        assert_eq!(start.color, from.color);
                        assert_eq!(end.color, from.color);
                        assert_eq!(prev[1], p[0]);
                        for vertex in [prev[1], prev[2], p[p.len() - 2]] {
                            assert!(fan.contains(&vertex));
                        }
                    }
                }
            },
        );
    }
}

#[test]
fn vignette_trapezoids_tile_the_ring_once_and_reject_nonfinite_inputs() {
    let bounds = Bounds::new(pt(15., 31.), size(px(200.), px(100.)));
    let v = BackgroundVignette::new([0, 0, 0, 255], 0.25, 0.2);
    let mut panels = Vec::new();
    vignette_panels(bounds, v, |points, paint| panels.push((points, paint)));
    assert_eq!(panels.len(), 4);
    for (i, angle) in [180., 270., 0., 90.].into_iter().enumerate() {
        let (points, paint) = panels[i];
        let next = panels[(i + 1) % 4].0;
        assert_eq!([points[1], points[2]], [next[0], next[3]]);
        assert_eq!(
            signed_area(&points.map(|p| ViewPoint::new(p.x.as_f32(), p.y.as_f32()))),
            (200. * 100. - 120. * 60.) / 4.
        );
        assert_eq!(
            paint,
            linear_gradient(
                angle,
                linear_color_stop(hsla(0., 0., 0., v.strength), 0.),
                linear_color_stop(hsla(0., 0., 0., 0.), 1.)
            )
        );
    }
    for invalid in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        for bad in [v.with_strength(invalid), v.with_extent_ratio(invalid)] {
            vignette_panels(bounds, bad, |_, _| panic!("invalid vignette was painted"));
        }
    }
}

#[test]
fn invalid_end_widths_disable_taper_and_opacities_stay_finite() {
    let appearance = CanvasAppearance::default();
    for invalid in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0., -2.] {
        let style = EdgeStyle::default().with_taper(4., invalid);
        let (wire, _) = resolve_test_wire(
            EdgeInkInput::new(EdgeKind::Flow, style, 1., appearance.edge_width),
            &appearance,
        );
        assert!(!wire.0.tapered);
        assert_eq!(wire.0.width_px, 4.);
        assert_eq!(wire.0.end_width_px, 4.);
        assert!((0.0..=1.0).contains(&opacity(invalid)));
    }
}

#[test]
fn fork_stems_and_both_spine_arms_use_the_shared_wing_stroke() {
    use jellyflow::{CanvasSize, EdgeRoute, Graph, Node, StructuralConnectorMode};
    let mut graph: Graph = Graph::new();
    let card = |x, y| {
        Node::new("topic", CanvasPoint::new(x, y), ()).with_fixed_size(CanvasSize::new(80., 40.))
    };
    let root = graph.add_node(card(20., 220.));
    let upper = graph.add_node(card(220., 120.).with_branch_parent(root, 0));
    graph.add_node(card(220., 320.).with_branch_parent(root, 1));
    let first_child = graph.add_node(card(420., 60.).with_branch_parent(upper, 0));
    graph.add_node(card(420., 180.).with_branch_parent(upper, 1));
    let mut view = CanvasView::new();
    view.set_structural_connectors(StructuralConnectorMode::derived(EdgeRoute::fork_spine()));
    view.sync_graph(&graph);
    let mut plan = view.build_edge_paint_plan(
        &graph,
        ViewSize::new(600., 480.),
        &InteractionPresentation::default(),
    );
    // Only an adjacent prefix of the resting layer may move into the fill.
    let mut order = plan.clone();
    let last = order.shared_trunks.len() - 1;
    let member = *order
        .resting_edges
        .iter()
        .find(|e| e.trunk_group == Some(order.shared_trunks[last].group))
        .unwrap();
    let mut ordinary = member;
    ordinary.trunk_group = None;
    order.resting_edges = vec![member, ordinary, member];
    order.elevated_edges = vec![member];
    assert_eq!(super::edges::adjacent_legs(&order, last), &[member]);
    assert!(super::edges::adjacent_legs(&order, 0).is_empty());
    order.resting_edges.swap(0, 1);
    assert!(super::edges::adjacent_legs(&order, last).is_empty());
    let appearance = CanvasAppearance::default();
    let green = hsla(0.4, 0.7, 0.5, 1.);
    let rose = hsla(0.95, 0.7, 0.5, 1.);
    let mut painted = Vec::new();
    paint_fork_trunks(
        &plan,
        &appearance,
        1.,
        |_, item| {
            EdgeStyle::default()
                .with_color(if item.root_branch == Some(upper) {
                    green
                } else {
                    rose
                })
                .with_width(3.)
        },
        |trunks, color, width| {
            let expected = if trunks[0].group.parent == root {
                (appearance.theme.edges.structural, 3.)
            } else {
                (green, 3.)
            };
            assert_eq!((color, width), (expected.0, expected.1 * 1.12));
            painted.extend_from_slice(trunks);
        },
    );
    assert_eq!(painted.len(), plan.shared_trunks.len());
    assert!(painted.iter().all(|t| plan.shared_trunks.contains(t)));
    for item in &mut plan.resting_edges {
        item.emphasis = if item.effective_source == root || item.target == first_child {
            NodeEmphasis::Dimmed
        } else {
            NodeEmphasis::Normal
        };
    }
    let bounds = Bounds::new(pt(0., 0.), size(px(600.), px(480.)));
    for t in &mut plan.shared_trunks {
        t.all_dimmed = t.group.parent == root;
    }
    let mut groups = 0;
    paint_fork_trunks(
        &plan,
        &appearance,
        1.,
        |_, item| {
            let color = if item.root_branch == Some(upper) {
                green
            } else {
                rose
            };
            EdgeStyle::default()
                .with_color(Hsla { a: 0.5, ..color })
                .with_width(6.)
        },
        |trunks, color, width| {
            groups += 1;
            assert_eq!(plan.trunk_commands(&trunks[0]).unwrap().len(), 6);
            assert_eq!(width, 6. * 1.12);
            if trunks[0].group.parent == root {
                let mut expected = appearance.theme.edges.structural;
                expected.a *= appearance.chrome.dimmed_edge_opacity;
                assert_eq!(color, expected);
            } else {
                assert_eq!(color.a, 0.5);
            }
            let mut builder = super::stroke::ribbon_builder();
            for pair in plan.trunk_commands(&trunks[0]).unwrap().as_chunks::<2>().0 {
                let [
                    jellyflow::PathCommand::MoveTo(a),
                    jellyflow::PathCommand::LineTo(b),
                ] = pair
                else {
                    panic!()
                };
                let run = [a, b].map(|p| jellyflow::StrokeSample {
                    point: view.viewport().screen_point_for_canvas(*p).unwrap(),
                    distance_px: a.distance_to(*p) as f64,
                });
                jellyflow::solve_ribbon_sections(
                    &run,
                    jellyflow::StrokeCap::Round,
                    |_| width * 0.5,
                    |sections| {
                        super::stroke::add_outline(
                            &mut builder,
                            bounds.origin,
                            &jellyflow::ribbon_outline_polygon(sections),
                        )
                    },
                );
            }
            let path = builder.build().unwrap();
            let path = PaintedPath::new(path, 1., ContentMask { bounds }, color.into());
            let mut paints = Vec::new();
            path.append_to(&mut paints, &mut vec![], &mut vec![]);
            assert_eq!(paints.len(), 1);
            assert!(!paints[0].even_odd.as_bool());
        },
    );
    assert_eq!(groups, 2);
    for parent in [root, upper] {
        let t = painted.iter().find(|t| t.group.parent == parent).unwrap();
        let commands = plan.trunk_commands(t).unwrap();
        assert!(
            matches!(commands,[jellyflow::PathCommand::MoveTo(a),jellyflow::PathCommand::LineTo(b),jellyflow::PathCommand::MoveTo(c),jellyflow::PathCommand::LineTo(d),jellyflow::PathCommand::MoveTo(e),jellyflow::PathCommand::LineTo(f)] if a.y==b.y && a.x<b.x && b==c && c==e && c.x==d.x && e.x==f.x && d.y>c.y && f.y<e.y)
        );
    }
}

// Only the hovered floating sibling is elevated.
fn mixed_branches(
    route: jellyflow::EdgeRoute,
) -> (CanvasView, EdgePaintPlan, NodeId, NodeId, NodeId) {
    use jellyflow::{
        BranchAttachment, BranchConnectorStyle, BranchSummary, CanvasSize, EdgeRoute,
        FloatingStrategy, Graph, Node, StructuralConnectorMode,
    };
    let mut graph: Graph = Graph::new();
    let card = |x, y| {
        Node::new("topic", CanvasPoint::new(x, y), ()).with_fixed_size(CanvasSize::new(80., 40.))
    };
    let root = graph.add_node(
        card(20., 140.).with_branch_connector(BranchConnectorStyle::new().with_route(route)),
    );
    let fork = graph.add_node(card(220., 30.).with_branch_parent(root, 0));
    let underline = graph.add_node(
        card(220., 100.)
            .with_branch_parent(root, 1)
            .with_branch_connector(
                BranchConnectorStyle::new().with_attachment(BranchAttachment::bottom_underline(1)),
            ),
    );
    let floating_branch = |y, order| {
        card(220., y)
            .with_branch_parent(root, order)
            .with_branch_connector(BranchConnectorStyle::new().with_attachment(
                BranchAttachment::Floating(FloatingStrategy::RectIntersection),
            ))
    };
    let floating = graph.add_node(floating_branch(230., 2));
    let resting_floating = graph.add_node(floating_branch(320., 3));
    graph.add_node(
        card(370., 130.).with_branch_summary(BranchSummary::new(root, [fork, underline, floating])),
    );
    let mut view = CanvasView::new();
    view.set_structural_connectors(StructuralConnectorMode::derived(EdgeRoute::fork_spine()));
    view.sync_graph(&graph);
    let mut presentation = InteractionPresentation::default();
    presentation.hovered_structural_branch = Some(floating);
    let plan = view.build_edge_paint_plan(&graph, ViewSize::new(600., 480.), &presentation);
    (view, plan, underline, floating, resting_floating)
}

#[test]
fn mixed_siblings_cannot_recolor_or_narrow_the_fork() {
    let (_, plan, _, _, resting_floating) = mixed_branches(jellyflow::EdgeRoute::fork_spine());
    assert_eq!(plan.resting_edges.len(), 3);
    assert_eq!(plan.elevated_edges.len(), 1);
    assert!(plan.elevated_edges[0].trunk_group.is_none());
    let fork = plan
        .resting_edges
        .iter()
        .find(|item| item.trunk_group.is_some())
        .unwrap();
    let resting_floating = plan
        .resting_edges
        .iter()
        .find(|item| item.target == resting_floating)
        .unwrap();
    assert!(resting_floating.trunk_group.is_none() && !resting_floating.hovered);
    assert!(
        plan.resting_edges
            .iter()
            .chain(&plan.elevated_edges)
            .all(|item| (item.effective_source, item.source_side)
                == (fork.effective_source, fork.source_side))
    );
    let green = hsla(0.4, 0.7, 0.5, 1.);
    let orange = hsla(0.1, 0.7, 0.5, 1.);
    for other in [green, hsla(0.95, 0.7, 0.5, 1.)] {
        let mut painted = 0;
        paint_fork_trunks(
            &plan,
            &CanvasAppearance::default(),
            1.,
            |_, item| {
                if item.trunk_group.is_some() {
                    EdgeStyle::default().with_color(green).with_width(5.)
                } else if item.target == resting_floating.target {
                    EdgeStyle::default().with_color(orange).with_width(1.)
                } else {
                    EdgeStyle::default().with_color(other).with_width(2.)
                }
            },
            |trunks, color, width| {
                assert_eq!((color, width), (green, 5. * 1.12));
                painted += trunks.len();
            },
        );
        assert!(painted > 0);
        assert_eq!(painted, plan.shared_trunks.len());
    }

    // Invalid (zero, negative, NaN) style.width falls back to appearance.edge_width,
    // matching Wire::resolve instead of skipping the wing or resolving zero width.
    let appearance = CanvasAppearance::default();
    let expected_width = appearance.edge_width * 1.12;
    for bad_width in [0.0, -3.0, f32::NAN, f32::INFINITY] {
        let mut painted = 0;
        paint_fork_trunks(
            &plan,
            &appearance,
            1.0,
            |_, _| EdgeStyle::default().with_color(green).with_width(bad_width),
            |trunks, color, width| {
                assert_eq!(color, green);
                assert!((width - expected_width).abs() < 1e-5, "got {width}");
                painted += trunks.len();
            },
        );
        assert_eq!(painted, plan.shared_trunks.len());
    }
}

#[test]
fn summary_stroke_uses_structural_feedback_and_dims_custom_halos() {
    let (_, mut plan, _, _, _) = mixed_branches(jellyflow::EdgeRoute::fork_spine());
    let item = &mut plan.summary_brackets[0];
    let appearance = CanvasAppearance::default();
    let stroke = |item: &SummaryBracketPaintItem, style| {
        resolve_test_wire(
            EdgeInkInput::from_summary_bracket(item, style, 1., appearance.edge_width),
            &appearance,
        )
        .0
    };
    let resting = stroke(item, EdgeStyle::default());
    assert_eq!(resting.0.start_color, appearance.theme.edges.structural);
    assert!(resting.0.halo.is_none());
    item.emphasis = NodeEmphasis::Dimmed;
    item.emphasis_dim = 1.;
    let ink = hsla(0.4, 0.7, 0.5, 0.8);
    let style = EdgeStyle::default()
        .with_color(ink)
        .with_width(4.)
        .with_dash(6., 3.)
        .with_halo(crate::EdgeHalo::new(ink).with_width(4.))
        .with_cap(StrokeCap::Square);
    let dim = stroke(item, style);
    let alpha = ink.a * appearance.chrome.dimmed_edge_opacity;
    assert_eq!(dim.0.start_color, Hsla { a: alpha, ..ink });
    assert_eq!(dim.0.width_px, 4. * 0.9);
    assert_eq!(dim.0.dash, Some((6., 3.)));
    assert_eq!(dim.0.halo.unwrap().color.a, alpha);
    assert_eq!(dim.0.cap, StrokeCap::Square);
    item.hovered = true;
    item.hover_progress = 1.;
    item.emphasis_dim = 0.;
    let hover = stroke(item, EdgeStyle::default());
    assert_eq!(hover.0.start_color, appearance.theme.edges.hover);
    assert!(hover.0.width_px > resting.0.width_px && hover.0.halo.is_some());
    item.selected = true;
    let selected = stroke(item, EdgeStyle::default());
    assert_eq!(selected.0.start_color, appearance.theme.edges.selected);
    assert!(selected.0.width_px > hover.0.width_px && selected.0.halo.is_some());
    assert_eq!(stroke(item, style).0.start_color, ink);
}

#[test]
fn tapered_underline_floating_and_summary_geometry_at_three_zooms() {
    let (view, plan, underline, floating, _) =
        mixed_branches(jellyflow::EdgeRoute::mindmap_branch());
    let underline = view.structural_route(underline).unwrap();
    let floating = view.structural_route(floating).unwrap();
    let bracket = &plan.summary_brackets[0];
    assert!(matches!(
        underline.path.commands.as_slice(),
        [
            PathCommand::MoveTo(_),
            PathCommand::CubicTo { .. },
            PathCommand::LineTo(_)
        ]
    ));
    assert!(floating.trunk_segment.is_none());
    assert_ne!(floating.endpoints.target.point.y, 250.);
    assert!(matches!(
        floating.path.commands.as_slice(),
        [PathCommand::MoveTo(_), PathCommand::CubicTo { .. }]
    ));
    let bounds = Bounds::new(pt(0., 0.), size(px(2000.), px(1200.)));
    for zoom in [0.25, 1., 4.] {
        let viewport = ViewportTransform::new(CanvasPoint::new(0., 0.), zoom).unwrap();
        let appearance = CanvasAppearance::default();
        let (wire, _) = resolve_test_wire(
            EdgeInkInput::from_summary_bracket(
                bracket,
                EdgeStyle::default().with_taper(6., 1.8),
                zoom,
                appearance.edge_width,
            ),
            &appearance,
        );
        assert!((wire.0.width_px - (6. * zoom.sqrt()).max(1.) * 1.12).abs() < 1e-4);
        assert!(wire.0.tapered);
        assert!((wire.0.end_width_px - (1.8 * zoom.sqrt()).max(1.) * 1.12).abs() < 1e-4);
        for path in [
            jellyflow::EdgePathView::from(&underline.path),
            jellyflow::EdgePathView::from(&floating.path),
            plan.bracket_path(bracket).unwrap(),
        ] {
            let owned = path.to_owned();
            assert!(owned.is_finite());
            let segments = screen_segments(viewport, path).unwrap();
            let total: f64 = segments.iter().map(|s| s.2).sum();
            assert!(total.is_finite() && total > 0.);
            let mut builder = ribbon_builder();
            let mut runs = 0;
            walk_visible_stroke_runs(
                &segments,
                0.0..total,
                stroke_clip(bounds, 0.),
                &[],
                None,
                0.,
                MAX_VISIBLE_DASHES,
                |run| {
                    runs += 1;
                    assert_eq!(run.len(), segments.len() + 1);
                    assert_eq!(run.last().unwrap().distance_px, total);
                    let interval = untrimmed(total);
                    let radius = |d| wire.radius_at(d, &interval, 0.);
                    let mut contours = 0;
                    solve_ribbon_sections(run, StrokeCap::Round, radius, |sections| {
                        contours += 1;
                        for section in sections {
                            let r = radius(section.distance_px);
                            for vertex in [section.left, section.right] {
                                let offset = vertex.distance_to(section.center);
                                assert!(
                                    offset == 0.
                                        || (r - 0.001..=1.59 * r + 0.001).contains(&offset)
                                );
                            }
                        }
                        let outline = ribbon_outline_polygon(sections);
                        assert!(outline.iter().all(|p| p.is_finite()));
                        add_outline(&mut builder, ScreenPoint::default(), &outline);
                    });
                    if let Some(PathCommand::LineTo(end)) = path.commands.last() {
                        assert_eq!(contours, 1);
                        let near = viewport
                            .screen_point_for_canvas(underline.endpoints.target.point)
                            .unwrap();
                        assert_eq!(run[run.len() - 2].point, near);
                        assert_eq!(
                            run.last().unwrap().point,
                            viewport.screen_point_for_canvas(*end).unwrap()
                        );
                    }
                },
            );
            assert_eq!(runs, 1);
            let painted = PaintedPath::new(
                builder.build().unwrap(),
                1.,
                ContentMask { bounds },
                wire.0.start_color.into(),
            );
            assert!(painted.tile_count() > 0);
        }
    }
}

#[test]
fn invalid_defaults_and_extreme_tapers_produce_finite_ribbons() {
    let (_, plan, _, _, _) = mixed_branches(jellyflow::EdgeRoute::fork_spine());
    let bracket = &plan.summary_brackets[0];
    let zoom = 4.;
    for invalid in [f32::NAN, f32::INFINITY, -1., 0.] {
        let appearance = CanvasAppearance::default().with_edge_width(invalid);
        for style in [
            EdgeStyle::default(),
            EdgeStyle::default().with_taper(f32::MAX, f32::MAX),
        ] {
            let (wire, _) = resolve_test_wire(
                EdgeInkInput::from_summary_bracket(bracket, style, zoom, appearance.edge_width),
                &appearance,
            );
            assert!(wire.0.width_px > 0. && wire.0.width_px <= MAX_STROKE_WIDTH_PX);
            if style.end_width.is_some() {
                assert!(wire.0.tapered);
                assert_eq!(wire.0.end_width_px, MAX_STROKE_WIDTH_PX);
            }
            let run = [
                (ViewPoint::new(0., 0.), 0.),
                (ViewPoint::new(400., 0.), 400.),
                (ViewPoint::new(400., 400.), 800.),
            ]
            .map(sample);
            let mut points = Vec::new();
            solve_ribbon_sections(
                &run,
                StrokeCap::Round,
                |d| wire.radius_at(d, &untrimmed(800.), 0.),
                |sections| {
                    points.extend(ribbon_outline_polygon(sections));
                },
            );
            assert!(!points.is_empty());
            assert!(points.iter().all(|p| p.is_finite()));
        }
    }
}

#[test]
fn cardinal_reversals_sweep_outward() {
    for (dx, dy) in [(1., 0.), (-1., 0.), (0., -1.), (0., 1.)] {
        let joint = ViewPoint::new(100., 100.);
        let a = ViewPoint::new(100. - 50. * dx, 100. - 50. * dy);
        let run = [(a, 0.), (joint, 50.), (a, 100.)].map(sample);
        solve_ribbon_sections(
            &run,
            StrokeCap::Butt,
            |_| 6.,
            |sections| {
                let reach = sections
                    .iter()
                    .flat_map(|s| [s.left, s.right])
                    .map(|p| (p.x - joint.x) * dx + (p.y - joint.y) * dy)
                    .fold(0.0_f32, f32::max);
                assert!((5.9..=6.01).contains(&reach), "{dx} {dy}: {reach}");
            },
        );
    }
}

#[test]
fn one_pixel_z_bend_preserves_distant_straights() {
    let run = [
        (ViewPoint::new(0., 0.), 0.),
        (ViewPoint::new(100., 0.), 100.),
        (ViewPoint::new(100., 1.), 101.),
        (ViewPoint::new(200., 1.), 201.),
    ]
    .map(sample);
    solve_ribbon_sections(
        &run,
        StrokeCap::Butt,
        |_| 6.,
        |sections| {
            assert!(sections.iter().all(|s| s.left.y - s.right.y == 12.));
            for (x, y) in [(94., 0.), (106., 1.)] {
                assert!(
                    sections.iter().any(|s| s.left == ViewPoint::new(x, y + 6.)
                        && s.right == ViewPoint::new(x, y - 6.))
                );
            }
        },
    );
}

#[test]
fn extreme_halos_and_dashes_are_bounded_and_follow_the_shaft() {
    let appearance = CanvasAppearance::default();
    let bounds = Bounds::new(pt(0., 0.), size(px(200.), px(100.)));
    for width in [1_000_000., f32::MAX] {
        let style = EdgeStyle::default()
            .with_width(220.)
            .with_dash(1., 1.)
            .with_animated(true)
            .with_speed(3.)
            .with_halo(crate::EdgeHalo::new(appearance.theme.edges.structural).with_width(width));
        let (wire, _) = resolve_test_wire(
            EdgeInkInput::new(EdgeKind::Flow, style, 1., appearance.edge_width)
                .with_motion(false, 1.),
            &appearance,
        );
        assert_eq!(wire.0.width_px, 220.);
        let extra = wire.0.halo_extra_width_px();
        assert_eq!(extra, MAX_HALO_WIDTH_PX);
        assert_eq!(
            wire.radius_at(1., &untrimmed(2.), extra),
            MAX_STROKE_WIDTH_PX * 0.5
        );
        let a = ViewPoint::new(-268_435_456., 50.);
        let b = ViewPoint::new(1_000_000., 50.);
        let mut count = 0;
        walk_visible_stroke_runs(
            &[(a, b, screen_length(a, b))],
            0.0..f64::INFINITY,
            stroke_clip(bounds, MAX_STROKE_WIDTH_PX),
            &[],
            wire.0.dash,
            wire.0.phase_px,
            MAX_VISIBLE_DASHES,
            |run| {
                count += 1;
                assert_eq!(run[1].point.x - run[0].point.x, 1.);
                assert_eq!(run[0].point.x.rem_euclid(2.), 1.);
            },
        );
        assert_eq!(count, 356);
    }
}

#[test]
fn splice_intent_identifies_target_without_preview_hint() {
    use jellyflow::EdgeId;
    let edge = EdgeId::new();
    let mut presentation = InteractionPresentation::default();
    presentation.drop_preview = Some(DropPreview::new(
        DropIntent::SpliceEdge {
            edge,
            canvas_pos: CanvasPoint::default(),
        },
        None,
        None,
    ));
    assert!(presentation.is_edge_splice_target(ViewEdgeId::Authored(edge)));
    assert!(!presentation.is_edge_splice_target(ViewEdgeId::Authored(EdgeId::new())));
}

#[test]
fn knockout_keeps_absolute_dash_phase_gradient_and_taper_across_holes() {
    let gap = ViewRect::new(ViewPoint::new(24., -5.), ViewSize::new(21., 10.));
    let appearance = CanvasAppearance::default();
    let (wire, animated) = resolve_test_wire(
        EdgeInkInput::new(
            EdgeKind::Flow,
            EdgeStyle::default()
                .with_taper(10., 2.)
                .with_source_marker(EdgeMarkerKind::Circle)
                .with_target_marker(EdgeMarkerKind::ArrowClosed)
                .with_endpoint_backoff(6., 4.)
                .with_dash(6., 4.)
                .with_animated(true)
                .with_speed(2.),
            1.,
            appearance.edge_width,
        )
        .with_motion(false, 1.),
        &appearance,
    );
    assert!(animated);
    let total = 100.;
    let interval = wire.stroke_interval(total, 1.).unwrap();
    assert!(interval.shaft.start > 6. && interval.shaft.end < 96.);
    let mut runs = Vec::new();
    let clip = ViewRect::new(ViewPoint::new(0., -10.), ViewSize::new(120., 40.));
    walk_visible_stroke_runs(
        &[(ViewPoint::new(0., 0.), ViewPoint::new(100., 0.), total)],
        interval.shaft.clone(),
        clip,
        &[gap],
        wire.0.dash,
        wire.0.phase_px,
        MAX_VISIBLE_DASHES,
        |run| runs.push(run.to_vec()),
    );
    assert!(runs[0][0].distance_px >= interval.shaft.start);
    let tail = runs.iter().find(|run| run[0].distance_px == 45.).unwrap();
    assert_eq!(tail[0].distance_px, 45.);
    assert_eq!(tail[1].distance_px, 48.);
    assert_eq!(view_to_window(pt(12., 20.), tail[0].point), pt(57., 20.));
    assert!(runs.iter().any(|run| run[0].distance_px == 52.));
    let gray = |l| hsla(0., 0., l, 1.);
    let mut colors = Vec::new();
    solve_ribbon_sections(
        tail,
        StrokeCap::Butt,
        |d| wire.radius_at(d, &interval, 0.),
        |sections| {
            assert!((screen_length(sections[0].left, sections[0].right) - 6.4).abs() < 0.001);
            gradient_bands(
                &mut Default::default(),
                2.,
                sections,
                &interval,
                gray(0.),
                gray(1.),
                |_, _, from, to, _| colors.push((from.color, to.color)),
            );
        },
    );
    assert_eq!(colors, [(gray(0.45), gray(0.48))]);
}

#[test]
fn knockout_keeps_subpixel_segments_after_long_prefix() {
    let long = 33_554_432.;
    let gap = ViewRect::new(ViewPoint::new(0.25, -1.), ViewSize::new(0.5, 2.));
    let segments = [
        (ViewPoint::new(-long, 0.), ViewPoint::default(), long.into()),
        (ViewPoint::default(), ViewPoint::new(1., 0.), 1.),
    ];
    let clip = ViewRect::new(ViewPoint::new(0., -2.), ViewSize::new(10., 4.));
    let mut spans = Vec::new();
    walk_visible_stroke_runs(
        &segments,
        0.0..f64::INFINITY,
        clip,
        &[gap],
        None,
        0.,
        MAX_VISIBLE_DASHES,
        |run| spans.push((run[0].distance_px, run[1].distance_px)),
    );
    let prefix = f64::from(long);
    assert_eq!(
        spans,
        [(prefix, prefix + 0.25), (prefix + 0.75, prefix + 1.)]
    );
}

#[test]
fn animation_requires_visible_stroke_gradient_or_halo() {
    let clear = hsla(0., 0., 0., 0.);
    let ink = hsla(0., 0., 0., 1.);
    let appearance = CanvasAppearance::default();
    let animated = |style| {
        resolve_test_wire(
            EdgeInkInput::new(EdgeKind::Flow, style, 1., appearance.edge_width),
            &appearance,
        )
        .1
    };
    let mut style = EdgeStyle::default()
        .with_color(clear)
        .with_animated(true)
        .with_speed(3.);
    assert!(!animated(style));
    style.target_color = Some(clear);
    assert!(!animated(
        style.with_halo(crate::EdgeHalo::new(clear).with_width(2.))
    ));
    assert!(animated(
        style.with_halo(crate::EdgeHalo::new(ink).with_width(2.))
    ));
    style.target_color = Some(ink);
    assert!(animated(style));
    assert!(!animated(
        style
            .with_opacity(0.)
            .with_halo(crate::EdgeHalo::new(ink).with_width(3.))
    ));
    assert!(!animated(style.with_solid()));
    for invalid in [0., -1., f32::NAN, f32::INFINITY] {
        assert!(!animated(style.with_dash(invalid, 1.)));
        assert!(!animated(style.with_dash(1., invalid)));
    }
}

#[test]
fn tiny_dashes_only_expand_inside_the_viewport() {
    let dash = sanitize_dash_pattern((1e-12, 1e-12));
    assert_eq!(dash, Some((1., 1.)));
    let clip = ViewRect::new(ViewPoint::default(), ViewSize::new(100., 100.));
    let mut count = 0;
    walk_visible_stroke_runs(
        &[(ViewPoint::new(-1e8, 5.), ViewPoint::new(1e8, 5.), 2e8)],
        0.0..f64::INFINITY,
        clip,
        &[],
        dash,
        0.,
        MAX_VISIBLE_DASHES,
        |run| {
            assert!(run.iter().all(|s| clip.contains_point(s.point)));
            count += 1;
        },
    );
    assert_eq!(count, 50);
}

#[test]
fn marker_scale_and_port_backoff_apply_to_the_complete_shaft() {
    let appearance = CanvasAppearance::default();
    for scale in [0., -1., f32::NAN, f32::INFINITY, 1.] {
        let (wire, _) = resolve_test_wire(
            EdgeInkInput::new(
                EdgeKind::Flow,
                EdgeStyle::default()
                    .with_source_marker(EdgeMarkerKind::Circle)
                    .with_target_marker(EdgeMarkerKind::ArrowClosed)
                    .with_marker_scale(scale)
                    .with_endpoint_backoff(3., 5.),
                1.,
                appearance.edge_width,
            )
            .with_markers(EdgeMarkerKind::None, EdgeMarkerKind::ArrowClosed, 7.),
            &appearance,
        );
        let interval = wire.stroke_interval(100., 1.).unwrap();
        assert_eq!(interval.source_tip_px, 3.);
        assert_eq!(interval.target_tip_px, 88.);
        assert_eq!(interval.source_metrics.is_visible(), scale == 1.);
        assert_eq!(interval.target_metrics.is_visible(), scale == 1.);
        if scale == 1. {
            assert!(interval.shaft.start > 3. && interval.shaft.end < 88.);
        } else {
            assert_eq!(interval.shaft, 3.0..88.0);
        }
        assert!(wire.stroke_interval(14., 1.).is_none());
    }
}

#[test]
fn minimap_lens_clamps_to_panel_and_skips_empty_intersections() {
    let rect = |x, y, w, h| ViewRect::new(ViewPoint::new(x, y), ViewSize::new(w, h));
    let panel = rect(40., 30., 100., 80.);
    let lens = |viewport| {
        let scene = jellyflow::MiniMapScene {
            viewport_rect: viewport,
            ..Default::default()
        };
        scene.clamped_lens_rect(panel)
    };
    assert_eq!(lens(rect(0., 0., 200., 200.)), Some(panel));
    assert_eq!(
        lens(rect(90., 10., 80., 60.)),
        Some(rect(90., 30., 50., 40.))
    );
    assert_eq!(lens(rect(141., 40., 20., 40.)), None);
}

#[test]
fn high_contrast_palettes_have_aaa_text_and_semantic_ink() {
    use crate::{
        CanvasTheme,
        backend::{Rgba, WindowAppearance},
    };
    fn luminance(color: Hsla) -> f64 {
        assert_eq!(color.a, 1.);
        let c = Rgba::from(color);
        let linear = |channel: f32| {
            let v = f64::from(channel);
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
    }
    for (theme, appearances) in [
        (
            CanvasTheme::high_contrast_light(),
            [WindowAppearance::Light, WindowAppearance::VibrantLight],
        ),
        (
            CanvasTheme::high_contrast_dark(),
            [WindowAppearance::Dark, WindowAppearance::VibrantDark],
        ),
    ] {
        for appearance in appearances {
            assert_eq!(
                CanvasTheme::high_contrast_for_window_appearance(appearance),
                theme
            );
        }
        for surface in [
            theme.surface.background,
            theme.labels.background,
            theme.interaction.handle_fill,
            theme.minimap.background,
        ] {
            let contrast = |color| {
                let (a, b) = (luminance(surface), luminance(color));
                (a.max(b) + 0.05) / (a.min(b) + 0.05)
            };
            assert!((contrast(theme.labels.text) - 21.).abs() < 1e-6);
            for ink in [
                theme.edges.structural,
                theme.edges.flow,
                theme.edges.reference,
                theme.edges.proxied,
                theme.edges.hover,
                theme.edges.selected,
                theme.labels.border,
                theme.edges.valid,
                theme.edges.invalid,
                theme.interaction.guide,
                theme.interaction.marquee_stroke,
                theme.interaction.lasso_stroke,
                theme.drop.insert,
                theme.drop.attach,
                theme.drop.merge_stroke,
                theme.drop.container_stroke,
                theme.drop.splice,
                theme.interaction.cut_line,
                theme.edges.cut,
                theme.interaction.handle_stroke,
                theme.minimap.edge,
                theme.minimap.node,
                theme.minimap.node_selected,
                theme.minimap.border,
                theme.minimap.viewport_stroke,
            ] {
                assert!(contrast(ink) >= 7., "{ink:?} on {surface:?}");
            }
        }
    }
}

#[test]
fn native_arrow_trim_inverts_screen_arc_at_both_ends() {
    use jellyflow::ScreenCubic as Cubic;
    let appearance = CanvasAppearance::default();
    let (wire, _) = resolve_test_wire(
        EdgeInkInput::new(
            EdgeKind::Flow,
            EdgeStyle::default()
                .with_source_marker(EdgeMarkerKind::Arrow)
                .with_target_marker(EdgeMarkerKind::Arrow)
                .with_endpoint_backoff(12., 23.),
            1.,
            appearance.edge_width,
        ),
        &appearance,
    );
    assert!(wire.native_eligible(&[], &[]));
    let p = ViewPoint::new;
    let curve = Cubic([p(0., 0.), p(0., 100.), p(100., 100.), p(100., 0.)]);
    assert!((curve.length() - 200.).abs() < 0.0001);
    let interval = wire.stroke_interval(200., 1.).unwrap();
    let shaft = curve
        .measure()
        .unwrap()
        .trim(interval.shaft.clone())
        .unwrap();
    // For this arch |B'(t)| = 300(1 - 2t + 2t²). Invert its exact primitive independently.
    let expected = |distance: f64| {
        let (mut a, mut b) = (0., 1.);
        for _ in 0..48 {
            let t = (a + b) * 0.5;
            if 300. * t - 300. * t * t + 200. * t * t * t < distance {
                a = t;
            } else {
                b = t;
            }
        }
        let t = a as f32;
        p(100. * t * t * (3. - 2. * t), 300. * t * (1. - t))
    };
    assert!(shaft.0[0].distance_to(expected(interval.shaft.start)) < 0.002);
    assert!(shaft.0[3].distance_to(expected(interval.shaft.end)) < 0.002);
    assert!((shaft.length() - (interval.shaft.end - interval.shaft.start)).abs() < 0.002);
    let stationary = Cubic([p(0., 0.), p(0., 0.), p(0., 0.), p(100., 0.)]);
    let shaft = stationary.measure().unwrap().trim(0.03..88.).unwrap();
    assert!((shaft.0[0].x - 0.03).abs() < 0.001 && (shaft.0[3].x - 88.).abs() < 0.001);
    assert!(stationary.measure().unwrap().trim(50.0..50.0).is_none());
}

#[test]
fn crossing_gaps_split_the_shaft_and_keep_native_curves() {
    let appearance = CanvasAppearance::default();
    let (mut wire, _) = resolve_test_wire(
        EdgeInkInput::new(
            EdgeKind::Flow,
            EdgeStyle::default().with_target_marker(EdgeMarkerKind::Arrow),
            1.,
            appearance.edge_width,
        ),
        &appearance,
    );
    let gaps = [jellyflow::EdgeCrossingGap::new(
        CanvasPoint::new(50., 0.),
        0.5,
        12.,
    )];
    assert!(wire.native_eligible(&[], &gaps));
    let clip = ViewRect::new(ViewPoint::new(-1., -1.), ViewSize::new(102., 2.));
    assert!(!wire.native_eligible(&[clip], &[]));
    let interval = wire.stroke_interval(100., 1.).unwrap();
    let mut runs = Vec::new();
    jellyflow::walk_visible_stroke_runs_with_gaps(
        &[(ViewPoint::default(), ViewPoint::new(100., 0.), 100.)],
        interval.shaft.clone(),
        clip,
        &[],
        &jellyflow::resolve_crossing_arc_gaps(100., &gaps),
        None,
        0.,
        MAX_VISIBLE_DASHES,
        |run| runs.push((run[0].distance_px, run.last().unwrap().distance_px)),
    );
    assert_eq!(
        runs,
        [(interval.shaft.start, 44.), (56., interval.shaft.end)]
    );
    wire.0.dash = Some((3., 4.));
    assert!(!wire.native_eligible(&[], &[]));
    wire.0.dash = None;
    wire.0.tapered = true;
    assert!(!wire.native_eligible(&[], &[]));
    wire.0.tapered = false;
    wire.0.has_gradient = true;
    assert!(!wire.native_eligible(&[], &[]));
    wire.0.has_gradient = false;
    wire.0.source_marker = EdgeMarkerKind::Circle;
    assert!(!wire.native_eligible(&[], &[]));
}

#[test]
fn merged_gradient_bounds_the_entire_span_including_alpha() {
    let run = [
        sample((ViewPoint::default(), 0.)),
        sample((ViewPoint::new(1., 0.), 1.)),
    ];
    solve_ribbon_sections(
        &run,
        StrokeCap::Butt,
        |_| 2.,
        |pair| {
            let sections: Vec<_> = (0..=100)
                .map(|i| {
                    let mut section = pair[0];
                    section.distance_px = f64::from(i);
                    section.center.x = i as f32;
                    section.left.x = i as f32;
                    section.right.x = i as f32;
                    section
                })
                .collect();
            for (a, b) in [
                (hsla(0., 0., 0., 1.), hsla(0., 0., 0.08, 1.)),
                (hsla(0., 0., 0., 0.9), hsla(0., 0., 0., 1.)),
            ] {
                let mut bands = 0;
                let mut last = a;
                gradient_bands(
                    &mut Default::default(),
                    2.,
                    &sections,
                    &untrimmed(100.),
                    a,
                    b,
                    |outline, angle, from, to, _| {
                        assert_eq!(from.color, last);
                        last = to.color;
                        assert!(angle.is_finite() && signed_area(outline) < 0.);
                        let x = crate::backend::Rgba::from(from.color);
                        let y = crate::backend::Rgba::from(to.color);
                        for d in [x.r - y.r, x.g - y.g, x.b - y.b, x.a - y.a] {
                            assert!(d.abs() <= 1. / 255. + 1e-6);
                        }
                        bands += 1;
                    },
                );
                assert_eq!(last, b);
                assert!(bands > 1 && bands < 100, "{bands} bands");
            }
        },
    );
}

#[test]
fn low_contrast_curve_merges_complete_joint_fans_without_losing_outline() {
    let run = [
        sample((ViewPoint::new(0., 0.), 0.)),
        sample((ViewPoint::new(50., 0.), 50.)),
        sample((ViewPoint::new(50., 50.), 100.)),
    ];
    let mut bands = 0;
    solve_ribbon_sections(
        &run,
        StrokeCap::Round,
        |_| 3.,
        |sections| {
            assert!(sections.len() > 3);
            gradient_bands(
                &mut Default::default(),
                2.,
                sections,
                &untrimmed(100.),
                hsla(0., 0., 0., 1.),
                hsla(0., 0., 0.003, 1.),
                |outline, angle, _, _, join| {
                    assert_eq!(outline, ribbon_outline_polygon(sections));
                    assert!(angle.is_finite() && join.is_none());
                    bands += 1;
                },
            );
        },
    );
    assert_eq!(bands, 1);
}

#[test]
fn fallback_ribbon_crossing_cuts_use_butt_while_endpoints_keep_configured_cap() {
    use jellyflow::{
        EdgeCrossingGap, RibbonScratch, StrokeCapPolicy, resolve_crossing_arc_gaps,
        solve_ribbon_sections_with_caps, walk_visible_stroke_runs_with_gaps,
    };

    let gaps = resolve_crossing_arc_gaps(
        100.0,
        &[EdgeCrossingGap::new(CanvasPoint::new(50.0, 0.0), 0.5, 12.0)],
    );
    let segments = [(ViewPoint::new(0.0, 0.0), ViewPoint::new(100.0, 0.0), 100.0)];
    let clip = ViewRect::new(ViewPoint::new(-20.0, -20.0), ViewSize::new(140.0, 40.0));
    let shaft = 0.0..100.0;
    let radius = 4.0_f32;

    for endpoint_cap in [StrokeCap::Round, StrokeCap::Square] {
        let policy = StrokeCapPolicy {
            endpoint_cap,
            crossing_cut_cap: StrokeCap::Butt,
        };
        let mut scratch = RibbonScratch::default();
        let mut extents = Vec::new();
        walk_visible_stroke_runs_with_gaps(
            &segments,
            shaft.clone(),
            clip,
            &[],
            &gaps,
            None,
            0.0,
            MAX_VISIBLE_DASHES,
            |run| {
                let caps = policy.caps(
                    run[0].distance_px..run[run.len() - 1].distance_px,
                    shaft.clone(),
                    &gaps,
                );
                solve_ribbon_sections_with_caps(
                    run,
                    caps,
                    |_| radius,
                    |sections| {
                        let outline = ribbon_outline_polygon(sections);
                        let min_x = outline.iter().map(|p| p.x).fold(f32::INFINITY, f32::min);
                        let max_x = outline
                            .iter()
                            .map(|p| p.x)
                            .fold(f32::NEG_INFINITY, f32::max);
                        extents.push((caps, min_x, max_x));
                    },
                    &mut scratch,
                );
            },
        );
        assert_eq!(extents.len(), 2);
        assert_eq!(extents[0].0, [endpoint_cap, StrokeCap::Butt]);
        assert!((extents[0].1 - (-radius)).abs() < 0.01);
        assert!(
            (extents[0].2 - 44.0).abs() < 0.01,
            "interior crossing cut must terminate flush at 44.0, got {}",
            extents[0].2
        );
        assert_eq!(extents[1].0, [StrokeCap::Butt, endpoint_cap]);
        assert!(
            (extents[1].1 - 56.0).abs() < 0.01,
            "interior crossing cut must start flush at 56.0, got {}",
            extents[1].1
        );
        assert!((extents[1].2 - (100.0 + radius)).abs() < 0.01);
    }
}

#[test]
fn connect_handle_always_plus_rest_contrast_and_directional_arrow_opacity() {
    use super::interaction::{overlay_line_color, overlay_plus_color};
    use crate::{CanvasChromeStyle, CanvasTheme};
    use jellyflow::{
        CanvasEngine, CanvasProfile, CanvasSize, ConnectHandleGlyph, ConnectHandleVisualStyle,
        Graph, Node,
        paint::{
            InteractionOverlayScene, OverlayLayer, OverlayPrimitive,
            build_interaction_overlay_primitives,
        },
    };

    let mut graph: Graph = Graph::new();
    let node = graph.add_node(
        Node::new("card", CanvasPoint::new(120., 120.), ())
            .with_fixed_size(CanvasSize::new(160., 90.)),
    );
    let mut profile = CanvasProfile::default();
    profile.connection.node_connect_handle_visibility =
        jellyflow::NodeConnectHandleVisibility::HoveredOrSelected;
    let mut engine = CanvasEngine::new(profile);
    engine.select_node(&graph, Some(node));
    let mount = engine.begin_frame(&graph, ViewSize::new(800., 600.));
    let mut frame = engine.finish_frame(&graph, mount, []);
    assert!(!frame.connect_handles().is_empty());

    let theme = CanvasTheme::light();
    let mut scene = InteractionOverlayScene::default();
    let always_plus = CanvasChromeStyle::gpui_defaults()
        .with_connect_handle_visual_style(ConnectHandleVisualStyle::AlwaysPlus);
    build_interaction_overlay_primitives(&frame, &always_plus, &mut scene);
    let plus = scene
        .layer(OverlayLayer::Handles)
        .find_map(|p| match *p {
            OverlayPrimitive::Plus {
                opacity,
                hot,
                filled,
                ..
            } => Some((opacity, hot, filled)),
            _ => None,
        })
        .expect("AlwaysPlus must emit Plus primitive at rest");
    assert_eq!(plus, (1.0, false, false));
    // At rest, the handle background is handle_fill; the '+' glyph must use handle_stroke to stay visible.
    let rest_color = overlay_plus_color(&theme, plus.2, plus.1, plus.0);
    assert_eq!(rest_color, theme.interaction.handle_stroke);
    assert_ne!(rest_color, theme.interaction.handle_fill);
    // When hot or filled, the handle background is handle_stroke; the '+' glyph flips to handle_fill.
    assert_eq!(
        overlay_plus_color(&theme, true, false, 1.0),
        theme.interaction.handle_fill
    );
    assert_eq!(
        overlay_plus_color(&theme, false, true, 1.0),
        theme.interaction.handle_fill
    );

    // DirectionalArrow under Progressive style fades via stroke opacity, keeping full width = 1.5.
    let mut hovered_connect = frame.connect_handles()[0];
    hovered_connect.hover_progress = 0.4;
    frame.hit_plan = jellyflow::HitPlan::default();
    frame.active_connect_handle = Some(hovered_connect);
    // Test direct primitive with fractional opacity on Handles layer.
    let directional = CanvasChromeStyle::gpui_defaults()
        .with_connect_handle_visual_style(ConnectHandleVisualStyle::Progressive)
        .with_connect_handle_hover_glyph(ConnectHandleGlyph::DirectionalArrow);
    build_interaction_overlay_primitives(&frame, &directional, &mut scene);
    let arrow_lines: Vec<_> = scene
        .layer(OverlayLayer::Handles)
        .filter_map(|p| match *p {
            OverlayPrimitive::Line { width, opacity, .. } => Some((width, opacity)),
            _ => None,
        })
        .collect();
    assert_eq!(arrow_lines.len(), 3);
    for (width, alpha) in arrow_lines {
        assert_eq!(width, 1.5);
        assert!((alpha - 1.0).abs() < 1e-5);
    }
    let partial = overlay_line_color(&theme, OverlayLayer::Handles, 0.35);
    assert!((partial.a - theme.interaction.handle_fill.a * 0.35).abs() < 1e-5);
}

#[test]
fn drop_preview_fades_ink_alpha_with_scene_opacity() {
    use super::drop_preview::drop_preview_colors;
    use crate::CanvasTheme;

    let theme = CanvasTheme::dark();
    let opacity = 0.35;
    for intent in [
        DropIntent::DetachBranch {
            pos: CanvasPoint::new(100., 100.),
        },
        DropIntent::MergeInto {
            target: NodeId::from_u64(1),
        },
        DropIntent::InsideContainer {
            container: NodeId::from_u64(2),
        },
        DropIntent::SpliceEdge {
            edge: jellyflow::EdgeId::new(),
            canvas_pos: CanvasPoint::new(100., 100.),
        },
        DropIntent::AsChild {
            parent: NodeId::from_u64(3),
            side: jellyflow::BranchSide::Right,
        },
    ] {
        let (full_bg, full_ink) = drop_preview_colors(intent, &theme, 1.0);
        let (faded_bg, faded_ink) = drop_preview_colors(intent, &theme, opacity);
        assert!((faded_bg.a - full_bg.a * opacity).abs() < 1e-5);
        assert!(
            (faded_ink.a - full_ink.a * opacity).abs() < 1e-5,
            "ink alpha must scale by scene.opacity for {intent:?}"
        );
    }
}

#[test]
fn indicator_buffers_avoid_hud_occluders_and_ignore_expanded_containers() {
    use super::IndicatorBuffers;
    use jellyflow::{
        CanvasEngine, CanvasProfile, CanvasRect, CanvasSize, Graph, Node, OffscreenIndicatorPolicy,
    };

    let mut graph: Graph = Graph::new();
    // Large expanded container covering the viewport should NOT repel offscreen indicators.
    graph.add_node(Node::container_frame(
        "container",
        CanvasRect::new(CanvasPoint::new(0., 0.), CanvasSize::new(780., 580.)),
        (),
    ));
    // Far-right offscreen card triggers a right-edge offscreen indicator.
    graph.add_node(
        Node::new("far", CanvasPoint::new(2200., 280.), ())
            .with_fixed_size(CanvasSize::new(120., 60.)),
    );
    let mut profile = CanvasProfile::default();
    profile.scene.offscreen_indicators = OffscreenIndicatorPolicy::standard();
    let mut engine = CanvasEngine::new(profile);
    let viewport_size = ViewSize::new(800., 600.);
    let safe = engine.safe_viewport_rect(viewport_size);

    let mount = engine.begin_frame(&graph, viewport_size);
    let baseline_frame = engine.finish_frame(&graph, mount, []);
    let mut baseline = IndicatorBuffers::default();
    baseline.prepare(
        &baseline_frame,
        safe,
        |item| (item.screen_rect.size, None),
        &mut jellyflow::FrameHits::default(),
        &[],
    );
    assert_eq!(baseline.items.len(), 1);
    let mut hits = jellyflow::FrameHits::default();
    let mut blocked = IndicatorBuffers::default();
    blocked.prepare(
        &baseline_frame,
        safe,
        |_| (ViewSize::new(57., 33.), None),
        &mut hits,
        &[safe],
    );
    assert_eq!(blocked.items.len(), 1);
    assert_eq!(
        hits.indicator_override(blocked.items[0].representative),
        Some(jellyflow::IndicatorOverride::Suppressed)
    );
    blocked.prepare(
        &baseline_frame,
        ViewRect::default(),
        |item| (item.screen_rect.size, None),
        &mut hits,
        &[],
    );
    assert_eq!(blocked.items, baseline_frame.offscreen_indicators());
    assert_eq!(
        hits.indicator_override(blocked.items[0].representative),
        Some(jellyflow::IndicatorOverride::Suppressed)
    );
    let default_rect = baseline.items[0].screen_rect;
    assert!(default_rect.is_positive_finite());

    // Place a HUD occluder directly over the default pill slot.
    let hud_occluder = ViewRect::new(
        ViewPoint::new(default_rect.origin.x - 4., default_rect.origin.y - 4.),
        ViewSize::new(default_rect.size.width + 8., default_rect.size.height + 8.),
    );
    engine.set_occluders(&[hud_occluder]);
    let mount = engine.begin_frame(&graph, viewport_size);
    let occluded_frame = engine.finish_frame(&graph, mount, []);
    let mut placed = IndicatorBuffers::default();
    placed.prepare(
        &occluded_frame,
        safe,
        |item| (item.screen_rect.size, None),
        &mut jellyflow::FrameHits::default(),
        &[],
    );
    assert_eq!(placed.items.len(), 1);
    let shifted_rect = placed.items[0].screen_rect;
    assert!(
        !shifted_rect.intersects(hud_occluder),
        "indicator {shifted_rect:?} must avoid HUD occluder {hud_occluder:?}"
    );
}

#[test]
fn minimap_clamp_decoration_rejects_nonfinite_and_caps_at_half_min_extent() {
    use super::minimap::{clamp_decoration, sanitize_minimap_shadow};
    use jellyflow::paint::MiniMapShadow;

    let rect = ViewRect::new(ViewPoint::new(10., 20.), ViewSize::new(120., 80.));
    assert_eq!(clamp_decoration(4.0, rect), 4.0);
    assert_eq!(clamp_decoration(0.0, rect), 0.0);
    assert_eq!(clamp_decoration(-3.0, rect), 0.0);
    assert_eq!(clamp_decoration(100.0, rect), 40.0);
    for invalid in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert_eq!(clamp_decoration(invalid, rect), 0.0);
    }
    let bad_rect = ViewRect::new(
        ViewPoint::default(),
        ViewSize::new(f32::INFINITY, f32::INFINITY),
    );
    assert_eq!(clamp_decoration(5.0, bad_rect), 0.0);

    // Shadow sanitization drops non-finite fields and clamps extreme finite bounds safely.
    assert!(
        sanitize_minimap_shadow(MiniMapShadow::new(f32::NAN, 0.0, 4.0, 0.0, Hsla::black()))
            .is_none()
    );
    assert!(
        sanitize_minimap_shadow(MiniMapShadow::new(
            0.0,
            f32::INFINITY,
            4.0,
            0.0,
            Hsla::black()
        ))
        .is_none()
    );
    let clamped_hi =
        sanitize_minimap_shadow(MiniMapShadow::new(1e38, 1e38, 1e38, 1e38, Hsla::black()))
            .expect("finite extreme shadow must clamp");
    assert_eq!(clamped_hi.offset, point(px(128.0), px(128.0)));
    assert_eq!(clamped_hi.blur_radius, px(256.0));
    assert_eq!(clamped_hi.spread_radius, px(128.0));
    let clamped_lo = sanitize_minimap_shadow(MiniMapShadow::new(
        -1e38,
        -1e38,
        -50.0,
        -1e38,
        Hsla::black(),
    ))
    .expect("negative extreme shadow must clamp");
    assert_eq!(clamped_lo.offset, point(px(-128.0), px(-128.0)));
    assert_eq!(clamped_lo.blur_radius, px(0.0));
    assert_eq!(clamped_lo.spread_radius, px(-128.0));
}

#[test]
fn native_wire_paint_rejects_nonfinite_backoffs_and_pads_culling_for_markers() {
    use super::Wire;
    use super::stroke::StrokeBuffers;
    use crate::backend::{
        Context, IntoElement, Render, Styled as _, TestAppContext, VisualTestContext, Window,
        canvas,
    };
    use jellyflow::EdgePathView;
    use std::cell::RefCell;
    use std::rc::Rc;

    struct WireProbe {
        results: Rc<RefCell<Vec<(&'static str, bool)>>>,
    }

    impl Render for WireProbe {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let appearance = CanvasAppearance::default();
            let base_wire = move |style: EdgeStyle, source_marker, target_marker| {
                resolve_test_wire(
                    EdgeInkInput::new(
                        EdgeKind::Flow,
                        style.with_color(hsla(0.55, 0.8, 0.5, 1.)).with_width(2.0),
                        1.0,
                        2.0,
                    )
                    .with_markers(source_marker, target_marker, 0.0),
                    &appearance,
                )
                .0
            };
            let results = self.results.clone();
            canvas(
                |_, _, _| (),
                move |bounds, (), window, _| {
                    let viewport = ViewportTransform::default();
                    let mut scratch = StrokeBuffers::default();
                    let inside = [
                        PathCommand::MoveTo(CanvasPoint::new(10., 50.)),
                        PathCommand::LineTo(CanvasPoint::new(190., 50.)),
                    ];
                    let above_line = [
                        PathCommand::MoveTo(CanvasPoint::new(20., -8.)),
                        PathCommand::LineTo(CanvasPoint::new(180., -8.)),
                    ];
                    let above_cubic = [
                        PathCommand::MoveTo(CanvasPoint::new(20., -8.)),
                        PathCommand::CubicTo {
                            control1: CanvasPoint::new(70., -10.),
                            control2: CanvasPoint::new(130., -10.),
                            to: CanvasPoint::new(180., -8.),
                        },
                    ];

                    let mut out = results.borrow_mut();
                    out.clear();
                    let mut run = |name, wire: Wire, cmds: &[PathCommand]| {
                        let painted = wire.paint(
                            bounds,
                            viewport,
                            EdgePathView {
                                commands: cmds,
                                label: jellyflow::EdgePathLabel {
                                    point: CanvasPoint::default(),
                                    offset_x: 0.0,
                                    offset_y: 0.0,
                                },
                            },
                            (&[], &[]),
                            &mut scratch,
                            window,
                        );
                        out.push((name, painted));
                    };

                    run(
                        "finite_inside",
                        base_wire(
                            EdgeStyle::default(),
                            EdgeMarkerKind::None,
                            EdgeMarkerKind::None,
                        ),
                        &inside,
                    );
                    for (name, style) in [
                        (
                            "source_neg_inf",
                            EdgeStyle::default().with_endpoint_backoff(f32::NEG_INFINITY, 0.0),
                        ),
                        (
                            "target_neg_inf",
                            EdgeStyle::default().with_endpoint_backoff(0.0, f32::NEG_INFINITY),
                        ),
                        (
                            "source_pos_inf",
                            EdgeStyle::default().with_endpoint_backoff(f32::INFINITY, 0.0),
                        ),
                        (
                            "target_nan",
                            EdgeStyle::default().with_endpoint_backoff(0.0, f32::NAN),
                        ),
                    ] {
                        run(
                            name,
                            base_wire(style, EdgeMarkerKind::None, EdgeMarkerKind::None),
                            &inside,
                        );
                    }

                    // At y = -8 with stroke width 2.0, an unmarked wire is culled, while a
                    // visible Arrow with marker_scale = 2.0 (wing 9px, length 19px) extends into
                    // the viewport and must not be culled for either straight lines or cubics.
                    let big_marker = EdgeStyle::default().with_marker_scale(2.0);
                    let target_arrow =
                        base_wire(big_marker, EdgeMarkerKind::None, EdgeMarkerKind::Arrow);
                    let source_arrow =
                        base_wire(big_marker, EdgeMarkerKind::Arrow, EdgeMarkerKind::None);
                    let unmarked = base_wire(
                        EdgeStyle::default(),
                        EdgeMarkerKind::None,
                        EdgeMarkerKind::None,
                    );
                    let line_view = EdgePathView {
                        commands: &above_line,
                        label: jellyflow::EdgePathLabel {
                            point: CanvasPoint::default(),
                            offset_x: 0.0,
                            offset_y: 0.0,
                        },
                    };
                    assert_eq!(unmarked.marker_culling_extent(viewport.zoom), 0.0);
                    assert!(target_arrow.marker_culling_extent(viewport.zoom) >= 19.0);
                    assert!(source_arrow.marker_culling_extent(viewport.zoom) >= 19.0);
                    assert!(!super::stroke::edge_intersects_bounds(
                        bounds,
                        viewport,
                        line_view.commands,
                        unmarked.0.width_px + unmarked.marker_culling_extent(viewport.zoom),
                    ));
                    assert!(super::stroke::edge_intersects_bounds(
                        bounds,
                        viewport,
                        line_view.commands,
                        target_arrow.0.width_px + target_arrow.marker_culling_extent(viewport.zoom),
                    ));
                    assert!(super::stroke::edge_intersects_bounds(
                        bounds,
                        viewport,
                        line_view.commands,
                        source_arrow.0.width_px + source_arrow.marker_culling_extent(viewport.zoom),
                    ));
                    run("above_line_no_marker", unmarked, &above_line);
                    run(
                        "above_cubic_no_marker",
                        base_wire(
                            EdgeStyle::default(),
                            EdgeMarkerKind::None,
                            EdgeMarkerKind::None,
                        ),
                        &above_cubic,
                    );
                    run("above_cubic_target_arrow", target_arrow, &above_cubic);
                    run("above_cubic_source_arrow", source_arrow, &above_cubic);
                },
            )
            .size_full()
        }
    }

    let results = Rc::new(RefCell::new(Vec::<(&'static str, bool)>::new()));
    let mut app = TestAppContext::single();
    let window = app.open_window(size(px(200.), px(100.)), {
        let results = results.clone();
        move |_, _| WireProbe { results }
    });
    let mut ui = VisualTestContext::from_window(window.into(), &app);
    ui.refresh().unwrap();

    let observed = results.borrow();
    assert_eq!(
        observed.as_slice(),
        &[
            ("finite_inside", true),
            ("source_neg_inf", false),
            ("target_neg_inf", false),
            ("source_pos_inf", false),
            ("target_nan", false),
            ("above_line_no_marker", false),
            ("above_cubic_no_marker", false),
            ("above_cubic_target_arrow", true),
            ("above_cubic_source_arrow", true),
        ]
    );
}

#[test]
fn one_style_per_edge_bracket_and_trunk_reuses_storage_for_corridors() {
    use jellyflow::{EdgeStyleTarget, FramePlan};
    let (_, plan, _, _, _) = mixed_branches(jellyflow::EdgeRoute::fork_spine());
    let expected = [
        plan.resting_edges.len() + plan.elevated_edges.len(),
        plan.summary_brackets.len(),
        plan.shared_trunks.len(),
    ];
    assert!(expected.iter().all(|n| *n > 0));
    let mut frame = FramePlan::default();
    frame.edge_plan = plan;
    let mut ink = jellyflow::EdgeInkPlan::new();
    let appearance = CanvasAppearance::default();
    let mut previous = None;
    for _ in 0..3 {
        let mut calls = [0; 3];
        ink.resolve_frame_into(
            &frame,
            &appearance.theme.edges,
            Default::default(),
            super::scale_alpha,
            |c| c.a > 0.,
            |target| {
                calls[match target {
                    EdgeStyleTarget::Edge { .. } => 0,
                    EdgeStyleTarget::SummaryBracket { .. } => 1,
                    EdgeStyleTarget::SharedTrunk { .. } => 2,
                    _ => panic!("unexpected target {target:?}"),
                }] += 1;
                EdgeStyle::default().with_width(12.)
            },
        );
        assert!(ink.corridor_half_width_px() >= 6.);
        assert_eq!(calls, expected);
        let storage = [
            ink.resting_edge(0).or_else(|| ink.elevated_edge(0)),
            ink.summary_bracket(0),
            ink.shared_trunk(0),
        ]
        .map(|slot| std::ptr::from_ref(slot.unwrap()));
        assert_eq!(*previous.get_or_insert(storage), storage);
    }
}

#[test]
fn disabled_emphasis_keeps_host_width_and_equal_colors_stay_native() {
    let appearance =
        CanvasAppearance::default().with_edge_emphasis(jellyflow::EdgeEmphasisMode::None);
    let color = appearance.theme.edges.flow;
    let style = EdgeStyle::default()
        .with_width(3.)
        .with_gradient(color, color);
    for role in [
        jellyflow::EdgeVisualRole::Selected,
        jellyflow::EdgeVisualRole::Hovered,
    ] {
        let (wire, _) = resolve_test_wire(
            EdgeInkInput::new(EdgeKind::Flow, style, 1., 2.).with_role(role),
            &appearance,
        );
        assert_eq!(wire.0.width_px, 3.);
        assert!(wire.native_eligible(&[], &[]));
    }
}
