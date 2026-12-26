use egui::{Color32, Event, Pos2, Rect, Sense, Shape, Vec2, pos2, vec2};
use jellyflow::{
    CanvasPoint, CanvasSize, Edge, EdgeRoute, Graph, GraphStore, HandlePosition, Node, Port,
    PortDirection, ViewportTransform,
};
use jellyflow_egui::{
    EdgeStyle, FlowCanvasCallbacks, FlowCanvasState, NodeRenderContext, ScreenOverlay,
};

use super::support::{assert_point, button, card, raw_frame, run_frame, step_canvas};

#[test]
fn zero_idle_repaint_contract_and_animated_edge_toggle() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(
        Node::new("n", CanvasPoint::new(40.0, 60.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 50.0)),
    );
    let b = graph.add_node(
        Node::new("n", CanvasPoint::new(280.0, 60.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 50.0)),
    );
    graph.add_edge(Edge::between_nodes(a, b));
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default();
    let egui = egui::Context::default();

    let mut draw = |ui: &mut egui::Ui, _: &GraphStore, ctx: &mut NodeRenderContext<'_>| {
        ui.allocate_exact_size(vec2(100.0, 50.0) * ctx.zoom, Sense::hover());
    };

    let mut run_once = |canvas: &mut FlowCanvasState, time: f64, anim: bool| {
        let mut edge_style = |_: &GraphStore, _: jellyflow::EdgeStyleTarget| {
            if anim {
                EdgeStyle::default()
                    .with_dash(8.0, 5.0)
                    .with_animated(true)
                    .with_speed(42.0)
            } else {
                EdgeStyle::default()
            }
        };
        let mut cb = FlowCanvasCallbacks::new(&mut draw);
        cb.edge_style = Some(&mut edge_style);
        let mut resp_anim = false;
        let out = run_frame(&egui, raw_frame(time, Vec::new()), |ui| {
            resp_anim = canvas.show(ui, &mut store, &mut cb).animated;
        });
        let repaint_delay = out.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
        (resp_anim, repaint_delay)
    };

    let _ = run_once(&mut canvas, 0.0, false);
    let _ = run_once(&mut canvas, 0.05, false);
    let (is_anim, delay_idle) = run_once(&mut canvas, 0.10, false);
    assert!(!is_anim);
    assert!(
        delay_idle.as_secs_f32() > 1.0,
        "resting canvas must not schedule immediate repaints, got {delay_idle:?}"
    );

    let (is_anim, delay_anim) = run_once(&mut canvas, 0.15, true);
    assert!(is_anim);
    assert!(
        delay_anim.is_zero(),
        "animated wires must request immediate repaint, got {delay_anim:?}"
    );

    let _ = run_once(&mut canvas, 0.20, false);
    let (is_anim, delay_restored) = run_once(&mut canvas, 0.25, false);
    assert!(!is_anim);
    assert!(delay_restored.as_secs_f32() > 1.0);

    canvas.set_host_reduce_motion(true);
    for time in [0.30, 0.35, 0.40] {
        assert!(!run_once(&mut canvas, time, true).0);
    }
    assert!(!egui.has_requested_repaint());
    canvas.set_host_reduce_motion(false);
    assert!(egui.has_requested_repaint());
    assert!(run_once(&mut canvas, 0.45, true).0);
}

#[test]
fn grid_lines_keep_world_phase_after_extreme_pan() {
    let ctx = egui::Context::default();
    let mut store = GraphStore::default();
    let mut canvas = FlowCanvasState::default();
    canvas.appearance.background =
        jellyflow::CanvasBackground::lines(15., 1.).with_fade_at_low_zoom(false);
    canvas.engine.set_viewport(ViewportTransform {
        pan: CanvasPoint::new(-150_000_000., 0.),
        zoom: 0.98,
    });
    let output = run_frame(&ctx, raw_frame(0., vec![]), |ui| {
        canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut card));
    });
    let first = output.shapes.iter().find_map(|entry| match &entry.shape {
        Shape::LineSegment { points, stroke }
            if stroke.color == canvas.appearance.theme.surface.grid
                && points[0].x == points[1].x =>
        {
            Some(points[0].x)
        }
        _ => None,
    });
    assert_eq!(first, Some(0.));
}

#[test]
fn grid_tiers_follow_world_pan_and_fade_with_vignette() {
    use jellyflow_egui::{BackgroundPattern, CanvasBackground, CanvasTheme};
    let ctx = egui::Context::default();
    let mut store = GraphStore::new(Graph::new());
    let mut canvas = FlowCanvasState::default();
    let theme = canvas.appearance.theme.clone();
    let mut draw = |time, pattern, zoom| {
        canvas.appearance.background =
            CanvasBackground::new(pattern).with_vignette(CanvasTheme::subtle_vignette_dark());
        canvas.engine.set_viewport(ViewportTransform {
            pan: CanvasPoint::new(-30.0, -30.0),
            zoom,
        });
        run_frame(&ctx, raw_frame(time, vec![]), |ui| {
            canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut card));
        })
    };
    let dots = draw(0.0, BackgroundPattern::dots(20.0), 1.0);
    let t = 8.0_f32 / 14.0;
    let fine = 1.0 - t * t * (3.0 - 2.0 * t);
    for (center, color, radius) in [
        (pos2(70.0, 70.0), theme.surface.grid_major, 1.5),
        (pos2(90.0, 70.0), theme.surface.grid, 1.0),
    ] {
        let color = color.gamma_multiply(fine);
        let mesh = super::support::mesh_with_color(&dots, color);
        let mut reference = egui::Mesh::default();
        egui::epaint::Tessellator::new(1., Default::default(), [1, 1], vec![]).tessellate_circle(
            egui::epaint::CircleShape::filled(center, radius, color),
            &mut reference,
        );
        assert!(
            mesh.vertices
                .windows(reference.vertices.len())
                .any(|v| v == reference.vertices)
        );
    }
    let vignette = dots
        .shapes
        .iter()
        .find_map(|entry| match &entry.shape {
            Shape::Mesh(mesh) if mesh.indices.len() == 24 => Some(mesh),
            _ => None,
        })
        .unwrap();
    assert!(vignette.is_valid());
    assert_eq!(vignette.indices.len(), 24);
    assert_eq!(
        vignette
            .vertices
            .iter()
            .filter(|vertex| vertex.color.a() == 0)
            .count(),
        4
    );
    assert_eq!(vignette.calc_bounds().size(), vec2(640.0, 480.0));
    for pattern in [
        BackgroundPattern::lines(20.0),
        BackgroundPattern::cross(20.0),
    ] {
        let out = draw(0.1, pattern, 1.0);
        for color in [theme.surface.grid, theme.surface.grid_major] {
            let expected = color.gamma_multiply(fine);
            if matches!(pattern, BackgroundPattern::Lines { .. }) {
                assert!(out.shapes.iter().any(
                    |e| matches!(&e.shape,Shape::LineSegment{stroke,..} if stroke.color == expected)
                ));
            } else {
                let mesh = super::support::mesh_with_color(&out, expected);
                assert!(mesh.indices.len() > 24);
            }
        }
    }
    let faded = draw(0.2, BackgroundPattern::dots(20.0), 0.6);
    assert!(faded.shapes.iter().any(|e| matches!(&e.shape, Shape::Mesh(m) if m.indices.len()>24 && m.vertices.iter().any(|v| (1..255).contains(&v.color.a())))));
}

#[test]
fn ribbon_taper_gradient_halo_markers_and_backoff_share_endpoints() {
    use jellyflow::EdgeMarkerKind;
    use jellyflow_egui::{EdgeHalo, StrokeCap};
    let mut graph = Graph::new();
    let left = graph.add_node(
        Node::new("left", CanvasPoint::new(40.0, 120.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 60.0)),
    );
    let right = graph.add_node(
        Node::new("right", CanvasPoint::new(340.0, 120.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 60.0)),
    );
    graph.add_edge(
        Edge::between_nodes(left, right)
            .with_route(EdgeRoute::Straight)
            .with_label("link"),
    );
    let mut store = GraphStore::new(graph);
    let ctx = egui::Context::default();
    let mut canvas = FlowCanvasState::default();
    let style = EdgeStyle::default()
        .with_taper(12.0, 4.0)
        .with_cap(StrokeCap::Butt)
        .with_endpoint_backoff(10.0, 20.0)
        .with_solid();
    let mut draw = |time, style| {
        run_frame(&ctx, raw_frame(time, vec![]), |ui| {
            let mut resolve = |_: &GraphStore, _: jellyflow::EdgeStyleTarget| style;
            let mut label =
                |_: &mut egui::Ui, _: &GraphStore, label: jellyflow_egui::EdgeLabelContext| {
                    assert!(label.tangent().x > 0.99);
                    assert_eq!(label.kind(), label.item.kind);
                };
            let mut render = card;
            let mut callbacks = FlowCanvasCallbacks::new(&mut render);
            callbacks.edge_style = Some(&mut resolve);
            callbacks.edge_label = Some(ScreenOverlay::new(vec2(24.0, 12.0), &mut label));
            canvas.show(ui, &mut store, &mut callbacks);
        })
        .shapes
        .into_iter()
        .find_map(|entry| match entry.shape {
            Shape::Vec(shapes) if !shapes.is_empty() => Some(shapes),
            _ => None,
        })
        .unwrap()
    };
    let styled = draw(
        0.0,
        style
            .with_gradient(Color32::RED, Color32::BLUE)
            .with_halo(EdgeHalo::new(Color32::GREEN).with_width(5.0))
            .with_source_marker(EdgeMarkerKind::Circle)
            .with_target_marker(EdgeMarkerKind::ArrowClosed)
            .with_marker_scale(2.0)
            .with_marker_color(Color32::MAGENTA),
    );
    let [
        Shape::Mesh(batch),
        Shape::Circle(source),
        Shape::Path(target),
    ] = styled.as_slice()
    else {
        panic!("expected halo, ribbon and markers");
    };
    let [glow, stroke] = super::support::split_halo(batch);
    assert!(glow.is_valid() && stroke.is_valid());
    assert!(
        glow.vertices
            .iter()
            .any(|vertex| vertex.color == Color32::GREEN)
    );
    // Both trims and marker chords consume part of the original 200-point gradient.
    let interval = jellyflow::resolve_edge_stroke_interval(
        200.,
        10.,
        20.,
        1.,
        2.,
        EdgeMarkerKind::Circle,
        EdgeMarkerKind::ArrowClosed,
    )
    .unwrap();
    let radius = |d| 6. - 4. * interval.progress(d) as f32;
    assert!(
        (glow.calc_bounds().height()
            - (radius(interval.shaft.start) + jellyflow::halo_per_side_spread_px(5.0)) * 2.)
            .abs()
            < 0.001
    );
    for d in [interval.shaft.start, interval.shaft.end] {
        let t = interval.progress(d) as f32;
        let color: Color32 = (egui::Rgba::from(Color32::RED) * (1. - t)
            + egui::Rgba::from(Color32::BLUE) * t)
            .into();
        let expected = pos2(140. + d as f32, 150. + radius(d));
        assert!(
            stroke
                .vertices
                .iter()
                .any(|v| v.color == color && v.pos.distance(expected) < 0.001)
        );
    }
    assert_point(source.center, pos2(157.6, 150.0));
    assert!((source.radius - 7.6).abs() < 0.01);
    assert_eq!(source.fill, Color32::MAGENTA);
    assert_point(target.points[0], pos2(320.0, 150.0));
    assert_eq!(target.fill, Color32::MAGENTA);
    let solid = draw(
        0.1,
        style
            .with_color(Color32::RED)
            .without_halo()
            .with_cap(StrokeCap::Square)
            .with_source_marker(EdgeMarkerKind::None)
            .with_target_marker(EdgeMarkerKind::None),
    );
    let [Shape::Mesh(mesh)] = solid.as_slice() else {
        panic!("expected one solid ribbon");
    };
    let core_bounds = |mesh: &egui::Mesh| {
        let mut rect = Rect::NOTHING;
        for vertex in &mesh.vertices {
            if vertex.color != Color32::TRANSPARENT {
                rect.extend_with(vertex.pos);
            }
        }
        rect
    };
    assert_eq!(core_bounds(mesh).x_range(), egui::Rangef::new(144.2, 322.4));
    let marked = style.with_target_marker(EdgeMarkerKind::Circle);
    let unit_scale = draw(0.12, marked.with_marker_scale(1.));
    assert_eq!(draw(0.12, marked), unit_scale);
    let no_markers = draw(
        0.12,
        style
            .with_target_marker(EdgeMarkerKind::None)
            .with_source_marker(EdgeMarkerKind::None),
    );
    assert_ne!(unit_scale, no_markers);
    for invalid in [f32::NAN, f32::INFINITY, -2., 0.] {
        assert_eq!(draw(0.13, marked.with_marker_scale(invalid)), no_markers);
    }
    let unmarked = EdgeStyle::default().with_target_marker(EdgeMarkerKind::None);
    for invalid in [f32::NAN, f32::INFINITY, -2.0, 0.0] {
        let uniform = draw(0.15, unmarked.with_taper(8.0, invalid));
        assert!(
            matches!(uniform.as_slice(), [Shape::Mesh(mesh)] if (core_bounds(mesh).height() - 8.0).abs() < 0.01)
        );
        let fallback = draw(0.16, unmarked.with_taper(invalid, invalid));
        assert!(
            matches!(fallback.as_slice(), [Shape::Mesh(mesh)] if (core_bounds(mesh).height() - 2.0).abs() < 0.01)
        );
    }
    let dashed = draw(0.2, style.with_dash(12.0, 8.0).with_cap(StrokeCap::Round));
    assert!(
        matches!(&dashed[0], Shape::Mesh(mesh) if mesh.is_valid() && mesh.vertices.len() > 100)
    );
}

#[test]
fn animated_edges_survive_dash_gaps_but_idle_when_static_or_clipped() {
    let mut graph = Graph::new();
    let [a, b] = [40.0, 143.0].map(|x| {
        graph.add_node(
            Node::new("node", CanvasPoint::new(x, 60.0), ())
                .with_fixed_size(CanvasSize::new(100.0, 50.0)),
        )
    });
    graph.add_edge(Edge::between_nodes(a, b).with_route(EdgeRoute::Straight));
    let mut store = GraphStore::new(graph);
    let ctx = egui::Context::default();
    let mut canvas = FlowCanvasState::default();
    let mut draw = |time, style, reduce, clipped| {
        canvas.reduce_motion = reduce;
        let mut animated = false;
        let out = run_frame(&ctx, raw_frame(time, vec![]), |ui| {
            if clipped {
                ui.set_clip_rect(Rect::from_min_size(Pos2::ZERO, Vec2::splat(30.0)));
            }
            let mut resolve = |_: &GraphStore, _: jellyflow::EdgeStyleTarget| style;
            let mut render = card;
            let mut cb = FlowCanvasCallbacks::new(&mut render);
            cb.edge_style = Some(&mut resolve);
            animated = canvas.show(ui, &mut store, &mut cb).animated;
        });
        let painted = out
            .shapes
            .iter()
            .any(|s| matches!(&s.shape, Shape::Vec(v) if !v.is_empty()));
        (animated, painted)
    };
    let style = EdgeStyle::default()
        .with_target_marker(jellyflow::EdgeMarkerKind::None)
        .with_dash(4.0, 16.0)
        .with_animated(true)
        .with_speed(10.0);
    assert_eq!(draw(0.0, style, false, false), (true, true));
    assert_eq!(draw(0.5, style, false, false), (true, false));
    assert_eq!(draw(0.6, style, true, false), (false, true));
    assert!(!draw(0.7, style, false, true).0);
    for idle in [
        style.with_speed(0.0),
        style.with_speed(f32::NAN),
        style.with_speed(f32::INFINITY),
        style.with_solid().with_animated(true).with_speed(36.0),
        style.with_dash(0.0, 5.0),
    ] {
        assert_eq!(draw(1.0, idle, false, false), (false, true));
    }
}

#[test]
fn wire_preview_advances_and_schedules_repaint_unless_motion_is_reduced() {
    use jellyflow_egui::EdgeStyleTarget;
    let mut graph = Graph::new();
    let node = graph.add_node(
        Node::new("left", CanvasPoint::new(100.0, 150.0), ())
            .with_fixed_size(CanvasSize::new(160.0, 100.0)),
    );
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default().with_spatial_preset();
    canvas.select_node(&store, Some(node));
    let ctx = egui::Context::default();
    let start = pos2(276.0, 200.0);
    step_canvas(&ctx, &mut canvas, &mut store, 0.0, vec![]);
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.1,
        vec![Event::PointerMoved(start), button(start, true)],
    );
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.2,
        vec![Event::PointerMoved(pos2(500.0, 200.0))],
    );
    let mut draw = |time, reduce| {
        canvas.reduce_motion = reduce;
        let out = run_frame(&ctx, raw_frame(time, vec![]), |ui| {
            let mut resolve = |_: &GraphStore, target: jellyflow::EdgeStyleTarget| {
                assert!(matches!(target, EdgeStyleTarget::ConnectionPreview { .. }));
                EdgeStyle::default()
                    .with_color(Color32::MAGENTA)
                    .with_dash(8.0, 6.0)
                    .with_animated(true)
                    .with_speed(10.0)
            };
            let mut render = card;
            let mut cb = FlowCanvasCallbacks::new(&mut render);
            cb.edge_style = Some(&mut resolve);
            assert_eq!(canvas.show(ui, &mut store, &mut cb).animated, !reduce);
        });
        if !reduce {
            assert!(
                out.viewport_output[&egui::ViewportId::ROOT]
                    .repaint_delay
                    .is_zero()
            );
        }
        out.shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Mesh(mesh) => {
                    let core: Vec<Pos2> = mesh
                        .vertices
                        .iter()
                        .filter(|v| v.color == Color32::MAGENTA)
                        .map(|v| v.pos)
                        .collect();
                    (!core.is_empty()).then_some(core)
                }
                _ => None,
            })
            .expect("missing preview dash")
    };
    assert_ne!(draw(0.3, false), draw(0.5, false));
    assert_eq!(draw(0.7, true), draw(0.9, true));
}

#[test]
fn inset_target_port_and_explicit_backoff_trim_shaft_and_marker_across_bend() {
    use jellyflow::EdgeMarkerKind;
    let mut graph = Graph::new();
    let [a, b] = [40.0, 340.0].map(|x| {
        graph.add_node(
            Node::new("node", CanvasPoint::new(x, 120.0), ())
                .with_fixed_size(CanvasSize::new(100.0, 60.0)),
        )
    });
    let output = graph.add_port(Port::new(a, "out", PortDirection::Out));
    let input = graph.add_port(Port::new(b, "in", PortDirection::In));
    graph.add_edge(
        Edge::between_ports(a, output, b, input)
            .with_route(EdgeRoute::polyline())
            .with_waypoints(vec![
                CanvasPoint::new(350.0, 80.0),
                CanvasPoint::new(350.0, 150.0),
            ]),
    );
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default();
    let out = run_frame(&egui::Context::default(), raw_frame(0.0, vec![]), |ui| {
        let mut render =
            |ui: &mut egui::Ui, graph: &GraphStore, node: &mut NodeRenderContext<'_>| {
                card(ui, graph, node);
                let (port, side, x) = if node.id() == a {
                    (output, HandlePosition::Right, 132.0)
                } else {
                    (input, HandlePosition::Left, 360.0)
                };
                node.track_port(
                    ui,
                    port,
                    side,
                    Rect::from_min_size(pos2(x, 146.0), Vec2::splat(8.0)),
                );
            };
        let mut resolve = |_: &GraphStore, _: jellyflow::EdgeStyleTarget| {
            EdgeStyle::default()
                .with_solid()
                .with_target_marker(EdgeMarkerKind::ArrowClosed)
                .with_endpoint_backoff(0.0, 4.0)
        };
        let mut cb = FlowCanvasCallbacks::new(&mut render);
        cb.edge_style = Some(&mut resolve);
        canvas.show(ui, &mut store, &mut cb);
    });
    let shapes = out
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            Shape::Vec(v) if !v.is_empty() => Some(v),
            _ => None,
        })
        .unwrap();
    let [.., Shape::Mesh(shaft), Shape::Path(marker)] = shapes.as_slice() else {
        panic!("missing shaft or arrow")
    };
    // 20 px inset + 1.5 px clearance + 4 px style trim crosses the final 10 px segment;
    // ArrowClosed trims the painted shaft 6.8 px back into the triangle base while keeping the
    // marker tip at `tip`.
    let tip = pos2(350.0, 134.5);
    let shaft_end_expected = tip - vec2(0.0, 6.8);
    let has_core = |p: Pos2| {
        shaft
            .vertices
            .iter()
            .any(|v| v.color != Color32::TRANSPARENT && v.pos.distance(p) < 0.05)
    };
    assert!(has_core(shaft_end_expected));
    assert!(has_core(shaft_end_expected - vec2(1.0, 0.0)));
    assert!(has_core(shaft_end_expected + vec2(1.0, 0.0)));
    let shaft_end = shaft
        .vertices
        .iter()
        .filter(|v| v.color != Color32::TRANSPARENT && (v.pos.x - 350.0).abs() <= 1.5)
        .map(|v| v.pos.y)
        .fold(f32::NEG_INFINITY, f32::max);
    assert!(shaft_end >= shaft_end_expected.y && shaft_end <= shaft_end_expected.y + 1.01);
    assert_point(marker.points[0], tip);
    assert_point(
        (marker.points[1] + marker.points[2].to_vec2()) * 0.5,
        tip - vec2(0.0, 9.5),
    );
}
