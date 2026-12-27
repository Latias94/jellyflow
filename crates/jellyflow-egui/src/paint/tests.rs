#[path = "../../tests/adapter_smoke/mesh_runs.rs"]
mod mesh_runs;
use super::*;
use jellyflow::compute_grid_octaves;

use crate::{EdgeHalo, EdgeStyle, StrokeCap};
pub(super) fn untrimmed(length: f64) -> jellyflow::EdgeStrokeInterval {
    jellyflow::resolve_edge_stroke_interval(
        length,
        0.,
        0.,
        1.,
        1.,
        EdgeMarkerKind::None,
        EdgeMarkerKind::None,
    )
    .unwrap()
}

#[test]
fn path_dashes_share_one_budget_and_reject_invalid_widths() {
    let ctx = egui::Context::default();
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
        let projection = Projection {
            rect: Rect::from_min_size(Pos2::ZERO, Vec2::splat(500.)),
            viewport: ViewportTransform::default(),
        };
        let commands = [
            PathCommand::MoveTo(CanvasPoint::new(0., 40.)),
            PathCommand::LineTo(CanvasPoint::new(490., 40.)),
        ]
        .repeat(10);
        for width in [f32::NAN, f32::INFINITY, f32::MAX] {
            HullScratch::default().paint(
                ui.painter(),
                projection,
                &commands,
                None,
                Some(Stroke::new(width, Color32::RED)),
                Some((0.1, 0.1)),
            );
        }
    });
    out.textures_delta.clear();
    let mut count = 0;
    for shape in out.shapes {
        if let Shape::LineSegment { stroke, .. } = shape.shape {
            assert_eq!(stroke.width, MAX_STROKE_WIDTH_PX);
            count += 1;
        }
    }
    assert_eq!(count, MAX_VISIBLE_DASHES);
}

#[test]
fn grid_octaves_cross_fade_at_world_aligned_thresholds() {
    for (spacing, step, coarse) in [
        (13.9, 27.8, 0.000606414),
        (14.0, 14.0, 1.0),
        (16.0, 16.0, 324.0 / 343.0),
        (28.0, 28.0, 0.0),
        (28.1, 28.1, 0.0),
    ] {
        let [(fine_step, a), (coarse_step, b)] = compute_grid_octaves(spacing, 1., false, true)
            .unwrap()
            .map(|o| (o.step_px, o.alpha));
        assert_eq!((fine_step, coarse_step), (step, step * 2.0));
        assert!((b - coarse).abs() < 1e-6 && (a - (1.0 - coarse)).abs() < 1e-6);
    }
    assert_eq!(
        compute_grid_octaves(7.0, 1., false, false)
            .unwrap()
            .map(|o| (o.step_px, o.alpha)),
        [(14.0, 1.0), (28.0, 0.0)]
    );
}

#[test]
fn knife_cut_resolves_cut_ink() {
    assert_feedback(true, false, jellyflow::EdgeVisualRole::KnifeCut);
}

#[test]
fn splice_target_resolves_splice_ink() {
    assert_feedback(false, true, jellyflow::EdgeVisualRole::SpliceTarget);
}

#[test]
fn knife_cut_takes_priority_over_splice() {
    assert_feedback(true, true, jellyflow::EdgeVisualRole::KnifeCut);
}

fn assert_feedback(cut: bool, splice: bool, expected: jellyflow::EdgeVisualRole) {
    use jellyflow::{CanvasSize, DropPreview, Edge, Graph, Node};
    let mut graph: Graph = Graph::new();
    let card = |x| {
        Node::new("card", CanvasPoint::new(x, 200.), ()).with_fixed_size(CanvasSize::new(80., 40.))
    };
    let a = graph.add_node(card(0.));
    let b = graph.add_node(card(600.));
    let edge = graph.add_edge(Edge::between_nodes(a, b));
    let mut view = CanvasView::new();
    view.sync_graph(&graph);
    let mut presentation = InteractionPresentation::default();
    if cut {
        presentation.cut_edges.insert(edge);
    }
    presentation.drop_preview = splice.then_some(DropPreview::new(
        DropIntent::SpliceEdge {
            edge,
            canvas_pos: CanvasPoint::new(300., 220.),
        },
        None,
        None,
    ));
    let plan = view.build_edge_paint_plan_for_edges(&graph, &presentation, &[edge]);
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(800., 500.));
    let mut painter = EdgePainter {
        batch: &mut EdgeBatch::default(),
        projection: Projection {
            rect,
            viewport: ViewportTransform::default(),
        },
        clip: rect,
        debug_knockouts: None,
        pixels_per_point: 1.,
        appearance: &CanvasAppearance::default(),
        crossings: Default::default(),
        time: 0.,
        reduce_motion: false,
    };
    let mut seen = Vec::new();
    let mut render = |_: &mut egui::Ui, _: &Graph, _: &mut crate::NodeRenderContext<'_>| {};
    let mut resolve = |_: &Graph, target: EdgeStyleTarget| {
        seen.push(target.role());
        EdgeStyle::default().with_taper(f32::MAX, f32::MAX)
    };
    let mut callbacks = FlowCanvasCallbacks::new(&mut render);
    callbacks.edge_style = Some(&mut resolve);
    let mut frame = FramePlan::default();
    frame.edge_plan = plan;
    frame.presentation = presentation;
    painter.resolve(&graph, &frame, &mut callbacks);
    let (shapes, _) = painter.edges(&view, &frame.edge_plan, &edges::LabelBounds::default());
    assert_eq!(seen, [expected]);
    let palette = &painter.appearance.theme.edges;
    let color = if expected == jellyflow::EdgeVisualRole::KnifeCut {
        palette.cut
    } else {
        palette.splice
    };
    let Some(Shape::Mesh(mesh)) = shapes.iter().find(|s| matches!(s, Shape::Mesh(_))) else {
        panic!("missing edge mesh")
    };
    assert!(!mesh.vertices.is_empty());
    assert!(mesh.vertices.iter().all(|v| v.pos.is_finite()));
    let shaft = mesh.vertices.iter().position(|v| v.color == color).unwrap();
    assert!(shaft > 0);
    let mut bounds = Rect::NOTHING;
    for vertex in &mesh.vertices[shaft..] {
        bounds.extend_with(vertex.pos);
    }
    assert!(bounds.height() <= MAX_STROKE_WIDTH_PX + 2.);
}

#[test]
fn nearly_collinear_tapered_bends_have_finite_vertices() {
    let points = [
        pos2(0., 0.),
        pos2(50., 0.),
        pos2(50.01, 0.00001),
        pos2(90., 0.00002),
        pos2(140., 0.00002),
        pos2(160., 20.),
    ];
    let segments: Vec<_> = points
        .windows(2)
        .map(|p| stroke_segment(p[0], p[1]))
        .collect();
    let palette = EdgeInkPalette::new(Color32::TRANSPARENT, Color32::RED);
    let ink = resolve_color32_ink(
        EdgeInkInput::new(
            EdgeKind::Flow,
            EdgeStyle::default()
                .with_gradient(Color32::RED, Color32::BLUE)
                .with_taper(20., 1.),
            1.0,
            20.0,
        ),
        &palette,
    )
    .unwrap();
    let mut shapes = Vec::new();
    let length = segments.iter().map(|s| s.2).sum();
    assert!(ribbon::paint(
        &mut shapes,
        Rect::EVERYTHING,
        &segments,
        &untrimmed(length),
        &mut ribbon::Scratch::default(),
        ribbon::RibbonPaintStyle {
            debug_knockouts: None,
            gaps: &[],
            knockouts: &[],
            pixels_per_point: 1.,
            ink: &ink,
            origin: Pos2::ZERO,
        }
    ));
    let [Shape::Mesh(mesh)] = shapes.as_slice() else {
        panic!("missing ribbon")
    };
    assert!(!mesh.vertices.is_empty());
    assert!(
        mesh.vertices
            .iter()
            .all(|v| v.pos.is_finite() && v.pos.x.abs() < 200. && v.pos.y.abs() < 40.)
    );
}

#[test]
fn foldback_rounds_the_tip_at_the_same_gradient_and_taper_stop() {
    let palette = EdgeInkPalette::new(Color32::TRANSPARENT, Color32::RED);
    let ink = resolve_color32_ink(
        EdgeInkInput::new(
            EdgeKind::Flow,
            EdgeStyle::default()
                .with_gradient(Color32::RED, Color32::BLUE)
                .with_taper(10.0, 2.0)
                .with_cap(StrokeCap::Butt),
            1.0,
            10.0,
        ),
        &palette,
    )
    .unwrap();
    let a = pos2(10.0, 20.0);
    let b = pos2(60.0, 20.0);
    let mut shapes = Vec::new();
    assert!(ribbon::paint(
        &mut shapes,
        Rect::EVERYTHING,
        &[stroke_segment(a, b), stroke_segment(b, a)],
        &untrimmed(100.),
        &mut ribbon::Scratch::default(),
        ribbon::RibbonPaintStyle {
            debug_knockouts: None,
            gaps: &[],
            knockouts: &[],
            pixels_per_point: 1.,
            ink: &ink,
            origin: Pos2::ZERO,
        }
    ));
    let [Shape::Mesh(mesh)] = shapes.as_slice() else {
        panic!("missing ribbon")
    };
    let joint = blend(ink.start_color, ink.end_color, 0.5);
    let tip: Vec<_> = mesh
        .vertices
        .iter()
        .filter(|v| v.color == joint && v.pos.x >= b.x)
        .collect();
    assert!(tip.len() > 4);
    for vertex in tip {
        let radius = vertex.pos.distance(b);
        assert!(radius == 0. || (radius - 3.).abs() < 0.001);
    }
    assert!((63.5..=63.651).contains(&mesh.calc_bounds().right()));
}

#[test]
fn fork_opacity_width_and_animation_follow_the_resolved_wing() {
    use jellyflow::{CanvasSize, EdgeRoute, Graph, Node, StructuralConnectorMode};
    let mut graph: Graph = Graph::new();
    let card = |x, y| {
        Node::new("topic", CanvasPoint::new(x, y), ()).with_fixed_size(CanvasSize::new(80., 40.))
    };
    let root = graph.add_node(card(20., 120.));
    let upper = graph.add_node(card(220., 20.).with_branch_parent(root, 0));
    graph.add_node(card(220., 220.).with_branch_parent(root, 1));
    let mut view = CanvasView::new();
    view.set_structural_connectors(StructuralConnectorMode::derived(EdgeRoute::fork_spine()));
    view.sync_graph(&graph);
    let presentation = InteractionPresentation::default();
    let mut plan = view.build_edge_paint_plan(&graph, ViewSize::new(400., 300.), &presentation);
    assert_eq!(plan.shared_trunks.len(), 1);
    assert_eq!(
        plan.trunk_commands(&plan.shared_trunks[0]).unwrap().len(),
        6
    );
    let jellyflow::TrunkGeometryKind::OrthogonalFork { junction: joint } =
        plan.shared_trunks[0].geometry
    else {
        panic!()
    };
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(400., 300.));
    let mut painter = EdgePainter {
        batch: &mut EdgeBatch::default(),
        projection: Projection {
            rect,
            viewport: ViewportTransform::default(),
        },
        clip: rect,
        debug_knockouts: None,
        pixels_per_point: 1.,
        appearance: &CanvasAppearance::default(),
        crossings: Default::default(),
        time: 0.,
        reduce_motion: false,
    };
    let blue = Color32::from_rgba_unmultiplied(20, 80, 160, 128);
    let mut appearance = CanvasAppearance::default();
    for (mixed, all_dim, opacity) in [
        (true, true, 0.5),
        (false, true, 0.5),
        (false, false, 0.5),
        (true, true, 0.),
    ] {
        plan.shared_trunks[0].all_dimmed = all_dim;
        appearance.chrome.dimmed_edge_opacity = opacity;
        let mut painter = EdgePainter {
            appearance: &appearance,
            batch: &mut *painter.batch,
            debug_knockouts: None,
            ..painter
        };
        for item in &mut plan.resting_edges {
            item.emphasis_dim = f32::from(all_dim || item.target == upper);
            item.emphasis = if all_dim || item.target == upper {
                NodeEmphasis::Dimmed
            } else {
                NodeEmphasis::Normal
            };
        }
        let mut render = |_: &mut egui::Ui, _: &Graph, _: &mut crate::NodeRenderContext<'_>| {};
        let mut callbacks = FlowCanvasCallbacks::new(&mut render);
        let mut resolve = |_: &Graph, target: EdgeStyleTarget| {
            if matches!(target, EdgeStyleTarget::SharedTrunk { .. }) {
                // Test the solid tee independently of the animated dashed child legs.
                return EdgeStyle::default().with_animated(false);
            }
            let first = matches!(target, EdgeStyleTarget::Edge {item, ..} if item.target == upper);
            let color = if mixed && first { Color32::RED } else { blue };
            EdgeStyle::default()
                .with_width(if first { 6. } else { 8. })
                .with_color(color)
                .with_halo(EdgeHalo::new(blue).with_width(3.))
                .with_animated(true)
                .with_speed(15.)
        };
        callbacks.edge_style = Some(&mut resolve);
        let mut frame = FramePlan::default();
        frame.edge_plan = plan.clone();
        frame.presentation = presentation.clone();
        painter.resolve(&graph, &frame, &mut callbacks);
        let (shapes, animated) =
            painter.edges(&view, &frame.edge_plan, &edges::LabelBounds::default());
        assert_eq!(animated, !all_dim && opacity > 0.);
        if opacity == 0. {
            continue;
        }
        let expected = if mixed {
            painter.appearance.theme.edges.structural
        } else {
            blue
        }
        .gamma_multiply(if all_dim { opacity } else { 1. });
        let [Shape::Mesh(batch)] = shapes.as_slice() else {
            panic!()
        };
        let parts = mesh_runs::mesh_runs(batch);
        let mesh = &parts[0];
        assert!(
            mesh.vertices
                .iter()
                .all(|v| v.color == expected || v.color == Color32::TRANSPARENT)
        );
        assert!(
            mesh.vertices
                .iter()
                .any(|v| v.color == expected && v.pos == pos2(joint.x + 6.0 * 1.12 * 0.5, joint.y))
        );
        // A point just off the center avoids sampling a shared triangle boundary.
        let sample = pos2(joint.x + 0.25, joint.y + 0.125);
        let coverage = shapes
            .iter()
            .map(|shape| {
                let Shape::Mesh(mesh) = shape else { panic!() };
                mesh.indices
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .filter(|tri| {
                        let [a, b, c] = tri.map(|i| mesh.vertices[i as usize].pos);
                        let signs = [(a, b), (b, c), (c, a)]
                            .map(|(p, q)| (sample - p).dot((q - p).rot90()));
                        signs.iter().all(|s| *s > 0.) || signs.iter().all(|s| *s < 0.)
                    })
                    .count()
            })
            .sum::<usize>();
        assert_eq!(coverage, 1);
    }

    // Projection and clipping can round both endpoints onto the same pixel.
    plan.resting_edges.clear();
    painter.projection.rect.min = pos2(1e12, 1e12);
    let mut render = |_: &mut egui::Ui, _: &Graph, _: &mut crate::NodeRenderContext<'_>| {};
    let mut callbacks = FlowCanvasCallbacks::new(&mut render);
    let mut frame = FramePlan::default();
    frame.edge_plan = plan;
    frame.presentation = presentation;
    painter.resolve(&graph, &frame, &mut callbacks);
    let (shapes, _) = painter.edges(&view, &frame.edge_plan, &edges::LabelBounds::default());
    assert!(shapes.is_empty());
}

#[test]
fn high_contrast_themes_meet_wcag_aaa_on_both_surfaces() {
    fn luminance(c: Color32) -> f64 {
        assert_eq!(c.a(), 255);
        let linear = |v: u8| {
            let x = f64::from(v) / 255.;
            if x <= 0.04045 {
                x / 12.92
            } else {
                ((x + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(c.r()) + 0.7152 * linear(c.g()) + 0.0722 * linear(c.b())
    }
    for t in [
        CanvasTheme::high_contrast_light(),
        CanvasTheme::high_contrast_dark(),
    ] {
        for base in [t.surface.background, t.surface.card] {
            let contrast = |ink| {
                let (a, b) = (luminance(base), luminance(ink));
                (a.max(b) + 0.05) / (a.min(b) + 0.05)
            };
            assert!(contrast(t.surface.ink) >= 20.0);
            for grid in [t.surface.grid, t.surface.grid_major] {
                assert!(contrast(grid) >= 3.0, "{grid:?} on {base:?}");
            }
            for ink in [
                t.edges.structural,
                t.edges.flow,
                t.edges.reference,
                t.edges.proxied,
                t.interaction.accent,
                t.edges.valid,
                t.edges.invalid,
                t.edges.cut,
                t.edges.splice,
                t.drop.splice,
                t.drop.merge_stroke,
                t.interaction.lasso_stroke,
                t.drop.external_stroke,
            ] {
                assert!(
                    contrast(ink) >= 7.0,
                    "{ink:?} on {base:?}: {}",
                    contrast(ink)
                );
            }
        }
    }
}

#[test]
fn indicators_intersect_the_host_clip_and_skip_disjoint_safe_areas() {
    use jellyflow::{CanvasEngine, CanvasProfile, Graph, Node, OffscreenIndicatorPolicy};
    let mut graph: Graph = Graph::new();
    graph.add_node(Node::new("far", CanvasPoint::new(1400., 120.), ()));
    let mut profile = CanvasProfile::default();
    profile.scene.offscreen_indicators = OffscreenIndicatorPolicy::standard();
    let mut engine = CanvasEngine::new(profile);
    let projection = Projection {
        rect: Rect::from_min_size(Pos2::ZERO, vec2(640., 480.)),
        viewport: ViewportTransform::default(),
    };
    let mount = engine.begin_frame(&graph, projection.size());
    let mut frame = engine.finish_frame(&graph, mount, []);
    assert_eq!(frame.offscreen_indicators().len(), 1);
    let ctx = egui::Context::default();
    let host = Rect::from_min_max(pos2(100., 10.), pos2(630., 440.));
    let mut hits = jellyflow::FrameHits::default();
    let mut buffers = IndicatorBuffers::default();
    for safe in [
        projection.rect.shrink(20.),
        Rect::from_min_size(Pos2::ZERO, vec2(80., 80.)),
    ] {
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let painter = ui.painter_at(host);
            hits.clear();
            for indicator in indicators(
                &painter,
                projection,
                &frame,
                safe,
                &Default::default(),
                &mut hits,
                &[],
                &mut buffers,
            ) {
                indicator.paint(
                    ui,
                    &painter,
                    ui.unique_id(),
                    &CanvasTheme::light(),
                    HitTarget::Background,
                    &|_: jellyflow::CanvasA11yElement<'_>| None,
                );
            }
        });
        out.textures_delta.clear();
        let clips: Vec<_> = out
            .shapes
            .iter()
            .filter_map(|s| matches!(&s.shape, Shape::Path(_)).then_some(s.clip_rect))
            .collect();
        if host.intersects(safe) {
            assert_eq!(clips, [host.intersect(safe)]);
        } else {
            assert!(clips.is_empty());
            let item = frame.offscreen_indicators()[0];
            assert_eq!(
                hits.indicator_override(item.representative),
                Some(jellyflow::IndicatorOverride::Suppressed)
            );
            assert_eq!(
                engine.publish_frame_hits_reusing(&mut frame, &mut hits),
                jellyflow::PublishHitsOutcome::Published
            );
            assert_eq!(
                frame
                    .hit_plan
                    .pick(engine.view(), &graph, item.screen_rect.center().unwrap()),
                HitTarget::Background
            );
        }
    }
}

#[test]
fn lasso_and_marquee_use_their_own_tokens() {
    use jellyflow::paint::{InteractionOverlayScene, OverlayLayer, OverlayPrimitive};
    let mut scene = InteractionOverlayScene::default();
    scene.points.extend([
        ViewPoint::new(60., 40.),
        ViewPoint::new(180., 40.),
        ViewPoint::new(120., 100.),
    ]);
    scene.primitives.push((
        OverlayLayer::Lasso,
        OverlayPrimitive::Polyline {
            start: 0,
            len: 3,
            closed: true,
        },
    ));
    scene.primitives.push((
        OverlayLayer::Marquee,
        OverlayPrimitive::Marquee {
            rect: ViewRect::new(ViewPoint::new(30., 25.), ViewSize::new(20., 18.)),
            radius: 2.,
            width: 1.,
        },
    ));
    let theme = CanvasTheme::light();
    let colors = &theme.interaction;
    let mut out = egui::Context::default().run_ui(egui::RawInput::default(), |ui| {
        interaction(
            ui.painter(),
            Projection {
                rect: ui.max_rect(),
                viewport: Default::default(),
            },
            &theme,
            &scene,
            &Default::default(),
            &mut Vec::new(),
            false,
            || {},
        );
    });
    out.textures_delta.clear();
    assert!(out.shapes.iter().any(|s|matches!(&s.shape,Shape::Mesh(m) if m.vertices.iter().any(|v|v.color==colors.lasso_fill))));
    assert!(out.shapes.iter().any(|s|matches!(&s.shape,Shape::Path(p) if p.stroke==egui::epaint::PathStroke::new(1.75,colors.lasso_stroke))));
    assert!(out.shapes.iter().any(|s|matches!(&s.shape,Shape::Rect(r) if r.fill==colors.marquee_fill && r.stroke.color==colors.marquee_stroke)));
}

#[test]
fn hull_preparation_reuses_contour_segments_and_dash_storage() {
    let ctx = egui::Context::default();
    let mut output = ctx.run_ui(Default::default(), |ui| {
        let mut scratch = HullScratch::default();
        let mut draw = || {
            scratch.paint(
                ui.painter(),
                Projection {
                    rect: ui.max_rect(),
                    viewport: ViewportTransform::default(),
                },
                &[
                    PathCommand::MoveTo(CanvasPoint::new(10., 10.)),
                    PathCommand::LineTo(CanvasPoint::new(120., 10.)),
                    PathCommand::LineTo(CanvasPoint::new(120., 90.)),
                    PathCommand::LineTo(CanvasPoint::new(10., 10.)),
                ],
                Some(Color32::GOLD),
                Some(Stroke::new(2., Color32::BLUE)),
                Some((6., 4.)),
            );
            let walk = &scratch.walk;
            assert!(scratch.points.capacity() >= 4 && walk.run.capacity() >= 2);
            (
                scratch.points.as_ptr(),
                walk.flatten_segments.as_ptr(),
                walk.screen_segments.as_ptr(),
                walk.intervals.as_ptr(),
                walk.run.as_ptr(),
            )
        };
        let first = draw();
        assert_eq!(draw(), first);
    });
    output.textures_delta.clear();
}

#[test]
fn drop_preview_paints_external_canvas_and_solid_attachment_dot() {
    let ctx = egui::Context::default();
    let mut a = CanvasAppearance::default();
    a.drop_preview.linked_attachment = false;
    a.theme.drop.attach = Color32::GOLD;
    a.theme.drop.external_fill = Color32::RED;
    a.theme.drop.external_stroke = Color32::BLUE;
    let pos = CanvasPoint::new(100., 80.);
    let mut frame = FramePlan::default();
    frame.drop_preview_opacity = 1.;
    let mut out = ctx.run_ui(Default::default(), |ui| {
        let mut draw =
            |_: &mut egui::Ui, _: &jellyflow::Graph, _: &mut crate::NodeRenderContext<'_>| {};
        for intent in [
            DropIntent::Canvas { pos },
            DropIntent::AttachToEdge {
                edge: jellyflow::EdgeId::from_u64(1),
                position: pos,
                label_slot: None,
                progress: 0.5,
            },
        ] {
            frame.presentation.drop_preview = Some(jellyflow::DropPreview::new(intent, None, None));
            drop_preview(
                ui.painter(),
                Projection {
                    rect: ui.max_rect(),
                    viewport: frame.viewport,
                },
                &a,
                &frame,
                &jellyflow::Graph::new(),
                None,
                &mut Default::default(),
                &mut FlowCanvasCallbacks::new(&mut draw),
            );
        }
    });
    out.textures_delta.clear();
    assert!(out.shapes.iter().any(|s| matches!(&s.shape, Shape::Circle(c) if c.fill == Color32::RED && c.stroke.color == Color32::BLUE)));
    assert!(out.shapes.iter().any(
        |s| matches!(&s.shape, Shape::Circle(c) if c.fill == Color32::GOLD && c.stroke.width == 0.)
    ));
}

#[test]
fn deleted_rainbow_leg_and_trunk_keep_their_own_ink_across_exit_frames() {
    use jellyflow::{
        CanvasEngine, CanvasProfile, CanvasSize, Edge, EdgeAnchor, EdgeRoute, Graph, GraphStore,
        HandlePosition, Node,
    };
    let mut graph: Graph = Graph::new();
    let card = |x, y| {
        Node::new("topic", CanvasPoint::new(x, y), ()).with_fixed_size(CanvasSize::new(80., 40.))
    };
    let root = graph.add_node(card(20., 140.));
    let ids = [40., 260.].map(|y| {
        let child = graph.add_node(card(400., y));
        graph.add_edge(
            Edge::with_anchors(
                root,
                EdgeAnchor::side(HandlePosition::Right),
                child,
                EdgeAnchor::side(HandlePosition::Left),
                (),
            )
            .with_route(EdgeRoute::organic_trunk()),
        )
    });
    let mut store = GraphStore::new(graph);
    let mut profile = CanvasProfile::default();
    profile.motion.exit_ghost.enabled = true;
    let mut engine = CanvasEngine::new(profile);
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(640., 480.));
    let mut painter = EdgePainter {
        batch: &mut EdgeBatch::default(),
        projection: Projection {
            rect,
            viewport: ViewportTransform::default(),
        },
        clip: rect,
        debug_knockouts: None,
        pixels_per_point: 1.,
        appearance: &CanvasAppearance::default(),
        crossings: Default::default(),
        time: 0.,
        reduce_motion: false,
    };
    let frame = |engine: &mut CanvasEngine, store: &GraphStore| {
        engine.sync(store);
        let mount = engine.begin_frame(store, ViewSize::new(640., 480.));
        engine.finish_frame(store, mount, [])
    };
    let live = frame(&mut engine, &store);
    let mut render = |_: &mut egui::Ui, _: &GraphStore, _: &mut crate::NodeRenderContext<'_>| {};
    let hidden = EdgeStyle::default()
        .with_color(Color32::RED)
        .with_opacity(0.);
    let leg = EdgeStyle::default()
        .with_gradient(Color32::GREEN, Color32::BLUE)
        .with_taper(9., 4.)
        .with_opacity(0.7)
        .with_halo(EdgeHalo::new(Color32::GOLD).with_width(3.))
        .with_target_marker(EdgeMarkerKind::Bar);
    let stem = leg
        .with_color(Color32::MAGENTA)
        .with_source_marker(EdgeMarkerKind::Arrow);
    let mut resolve = |_: &GraphStore, target: EdgeStyleTarget| match target {
        EdgeStyleTarget::SharedTrunk { .. } => stem,
        _ if target.authored_edge() == Some(ids[0]) => hidden,
        _ => leg,
    };
    painter.resolve(
        &store,
        &live,
        &mut FlowCanvasCallbacks::new(&mut render).with_edge_style_resolver(&mut resolve),
    );
    painter.edges(engine.view(), &live.edge_plan, &Default::default());
    let live_leg = (0..live.edge_plan.resting_edges.len())
        .find_map(|i| painter.batch.ink_plan.resting_edge(i))
        .copied()
        .unwrap();
    assert!(live_leg.shared_leg);
    store.delete([], ids);
    let gone = frame(&mut engine, &store);
    assert_eq!(
        (gone.exiting_edges.len(), gone.exiting_trunks.len()),
        (2, 1)
    );
    for color in [None, Some(Color32::LIGHT_BLUE)] {
        let mut paint = |explicit: bool| {
            let mut resolve = |_: &GraphStore, target: EdgeStyleTarget| {
                let base = if !explicit {
                    EdgeStyle::default()
                } else if matches!(target, EdgeStyleTarget::ExitingTrunk { .. }) {
                    stem
                } else if matches!(target, EdgeStyleTarget::ExitingEdge {item} if item.view_edge.authored_edge() == Some(ids[0]))
                {
                    hidden
                } else {
                    leg
                };
                color.map_or(base, |c| base.with_color(c))
            };
            painter.resolve(
                &store,
                &gone,
                &mut FlowCanvasCallbacks::new(&mut render).with_edge_style_resolver(&mut resolve),
            );
            let index = gone
                .exiting_edges
                .iter()
                .position(|item| item.view_edge.authored_edge() == Some(ids[1]))
                .unwrap();
            let exiting = painter.batch.ink_plan.exiting_edge(index).unwrap();
            assert!(exiting.shared_leg);
            assert_eq!(exiting.width_px, live_leg.width_px);
            assert_eq!(exiting.source_backoff_px, live_leg.source_backoff_px);
            assert_eq!(exiting.source_marker, EdgeMarkerKind::None);
            painter.exits(&gone)
        };
        let actual = paint(false);
        assert!(!actual.is_empty());
        assert_eq!(actual, paint(true));
        painter.edges(engine.view(), &gone.edge_plan, &Default::default());
    }
}
