use super::*;
use crate::BackgroundVignette;
use crate::backend::{PaintedPath, hsla};

fn pt(x: f32, y: f32) -> ScreenPoint {
    point(px(x), px(y))
}

fn signed_area(points: &[ScreenPoint]) -> f32 {
    points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .map(|(a, b)| a.x.as_f32() * b.y.as_f32() - a.y.as_f32() * b.x.as_f32())
        .sum::<f32>()
        * 0.5
}

#[test]
fn foldbacks_split_without_resetting_taper_or_gradient() {
    let run = [(pt(0., 0.), 0.), (pt(100., 0.), 100.), (pt(0., 0.), 200.)];
    let mut ends = Vec::new();
    ribbon_runs(
        &run,
        StrokeCap::Round,
        |d| 6.0 - d as f32 / 50.0,
        |sections| {
            assert_eq!(sections.len(), 2);
            let outline = ribbon_outline(sections);
            assert_eq!(outline.len(), 18);
            assert!(signed_area(&outline) < -500.0);
            for s in sections {
                ends.push((s.distance, (s.left.y - s.right.y).as_f32().abs()));
            }
        },
    );
    assert_eq!(ends, [(0., 12.), (100., 8.), (100., 8.), (200., 4.)]);
    let acute = [run[0], run[1], (pt(10., 35.), 196.57)];
    ribbon_runs(
        &acute,
        StrokeCap::Butt,
        |_| 5.,
        |sections| {
            assert_eq!(sections.len(), 3);
            let miter = sections[1].left - sections[1].center;
            assert!((5.0..=10.001).contains(&miter.x.as_f32().hypot(miter.y.as_f32())));
        },
    );
}

#[test]
fn overlapping_round_dashes_use_nonzero_winding_at_rest_and_in_motion() {
    let bounds = Bounds::new(pt(-20., -20.), size(px(160.), px(40.)));
    for phase in [0.0, -3.5] {
        let mut builder = ribbon_builder();
        let mut contours = 0;
        visible_runs(
            &[(pt(0., 0.), pt(120., 0.), 120.)],
            bounds,
            Some((8., 4.)),
            phase,
            |run| {
                ribbon_runs(
                    run,
                    StrokeCap::Round,
                    |d| 6.0 - (d / 120.) as f32,
                    |sections| {
                        let outline = ribbon_outline(sections);
                        assert!(signed_area(&outline) < 0.0);
                        contours += 1;
                        builder.add_polygon(&outline, true);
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
        (pt(0., 0.), 0.),
        (pt(100., 0.), 100.),
        (pt(100., 100.), 200.),
        (pt(0., 100.), 300.),
    ];
    let gray = |l| hsla(0., 0., l, 1.);
    for end_radius in [6., 2.] {
        ribbon_runs(
            &run,
            StrokeCap::Round,
            |d| 6. + (end_radius - 6.) * (d / 300.) as f32,
            |sections| {
                let mut bands = vec![];
                gradient_bands(
                    sections,
                    300.,
                    gray(0.),
                    gray(1.),
                    |points, angle, from, to, join| {
                        assert_eq!(join.is_some(), bands.len() < 2);
                        if let Some(join) = join {
                            let backing = joint_backing(join, 0.5);
                            assert_eq!(backing[1], points[1]);
                            assert_eq!(backing[4], points[2]);
                            assert!(signed_area(&backing) < 0.);
                        }
                        bands.push((points.to_vec(), angle, from, to));
                    },
                );
                assert_eq!(bands.len(), 3);
                for (i, angle) in [90., 180., 270.].into_iter().enumerate() {
                    let (p, actual_angle, from, to) = &bands[i];
                    assert_eq!(*actual_angle, angle);
                    assert_eq!(from.color, gray(i as f32 / 3.));
                    assert_eq!(to.color, gray((i + 1) as f32 / 3.));
                    assert!(from.percentage < to.percentage);
                    assert!(from.percentage > 0. && to.percentage < 1.);
                    assert_eq!(p.len(), if i == 1 { 4 } else { 11 });
                    if i > 0 {
                        let prev = &bands[i - 1].0;
                        assert_eq!(prev[1], p[0]);
                        assert_eq!(prev[2], *p.last().unwrap());
                    }
                }
            },
        );
    }
}

#[test]
fn vignette_trapezoids_tile_the_ring_once_and_reject_nonfinite_inputs() {
    let bounds = Bounds::new(pt(15., 31.), size(px(200.), px(100.)));
    let v = BackgroundVignette::new(hsla(0., 0., 0., 1.), 0.25, 0.2);
    let mut panels = Vec::new();
    vignette_panels(bounds, v, |points, paint| panels.push((points, paint)));
    assert_eq!(panels.len(), 4);
    for (i, angle) in [180., 270., 0., 90.].into_iter().enumerate() {
        let (points, paint) = panels[i];
        let next = panels[(i + 1) % 4].0;
        assert_eq!([points[1], points[2]], [next[0], next[3]]);
        assert_eq!(signed_area(&points), (200. * 100. - 120. * 60.) / 4.);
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
    for invalid in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0., -2.] {
        let style = EdgeStyle::default().with_taper(4., invalid);
        assert_eq!(positive(style.end_width), None);
        assert_eq!(positive(style.stroke_width), Some(4.));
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
    graph.add_node(card(420., 60.).with_branch_parent(upper, 0));
    graph.add_node(card(420., 180.).with_branch_parent(upper, 1));
    let mut view = CanvasView::new();
    view.set_structural_connectors(StructuralConnectorMode::DerivedFromBranchHierarchy {
        route: EdgeRoute::fork_spine(),
    });
    view.sync_graph(&graph);
    let plan = view.build_edge_paint_plan(
        &graph,
        ViewSize::new(600., 480.),
        &InteractionPresentation::default(),
    );
    let appearance = CanvasAppearance::default();
    let green = hsla(0.4, 0.7, 0.5, 1.);
    let rose = hsla(0.95, 0.7, 0.5, 1.);
    let mut painted = Vec::new();
    paint_fork_trunks(
        &plan,
        &appearance,
        1.,
        2.,
        |item| {
            EdgeStyle::default()
                .with_color(if item.root_branch == Some(upper) {
                    green
                } else {
                    rose
                })
                .with_width(3.)
        },
        |trunk, color, width| {
            let expected = if trunk.parent == root {
                (appearance.theme.edge_structural, 2.)
            } else {
                (green, 3.)
            };
            assert_eq!((color, width), (expected.0, expected.1 * 1.15));
            painted.push(*trunk);
        },
    );
    assert_eq!(painted, plan.fork_trunks);
    for parent in [root, upper] {
        let wing: Vec<_> = painted.iter().filter(|t| t.parent == parent).collect();
        assert_eq!(wing.len(), 3);
        assert!(
            wing.iter()
                .any(|t| t.start.y == t.end.y && t.start.x < t.end.x)
        );
        assert!(
            wing.iter()
                .any(|t| t.start.x == t.end.x && t.start.y < t.end.y)
        );
        assert!(
            wing.iter()
                .any(|t| t.start.x == t.end.x && t.start.y > t.end.y)
        );
    }
}
