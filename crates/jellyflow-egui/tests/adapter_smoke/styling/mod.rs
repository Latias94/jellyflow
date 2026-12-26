use egui::{
    Color32, Event, FullOutput, Modifiers, PointerButton, Pos2, Rect, Sense, Shape, Vec2, pos2,
    vec2,
};
use jellyflow::{
    CanvasEvent, CanvasPoint, CanvasSize, Edge, EdgeRoute, EmphasisMode, Graph, GraphStore,
    HitTarget, Node, NodeLod, ResizeHandle, Selection, SelectionMode, ViewPoint, ViewportTransform,
    ViewportTransition,
};
use jellyflow_egui::{
    CanvasAppearance, EdgeStyle, FlowCanvasCallbacks, FlowCanvasState, GridStyle, MiniMapPlacement,
    NodeRenderContext, ScreenOverlay,
};

use super::support::{
    assert_point, button, card, hit, raw_frame, run_frame, step_canvas, store_with_graph_clipboard,
    viewport_changes,
};

use egui::Stroke;
use jellyflow::{
    CanvasRect, EdgeId, EdgeLabelPlacement, EdgeMarkerKind, NodeId, ViewRect, ViewSize,
};
use jellyflow_egui::{
    CanvasPaintContext, CanvasPaintLayer, CanvasPart, EdgeLabelContext, HostPartId, RevealOptions,
    RevealOutcome, RevealPlan, RevealRestore, RevealTarget, RevealZoomPolicy,
};

mod rendering;

fn scene(placement: EdgeLabelPlacement) -> (GraphStore, NodeId, EdgeId) {
    let mut graph = Graph::new();
    graph.add_node(
        Node::new("backdrop", CanvasPoint::new(20., 100.), ())
            .with_fixed_size(CanvasSize::new(440., 110.))
            .with_z_index(-1),
    );
    let [left, right] = [40., 340.].map(|x| {
        graph.add_node(
            Node::new("card", CanvasPoint::new(x, 120.), ())
                .with_fixed_size(CanvasSize::new(100., 60.))
                .with_resizable(true),
        )
    });
    let edge = graph.add_edge(
        Edge::between_nodes(left, right)
            .with_route(EdgeRoute::Straight)
            .with_label("connection")
            .with_label_placement(placement),
    );
    (GraphStore::new(graph), left, edge)
}

fn inset_ui(ui: &mut egui::Ui) -> egui::Ui {
    ui.new_child(
        egui::UiBuilder::new().max_rect(Rect::from_min_size(pos2(32., 24.), vec2(600., 420.))),
    )
}

#[test]
fn paint_layers_share_the_world_projection_and_bracket_native_shapes() {
    use CanvasPaintLayer::{AboveBackdrop, AboveForeground, BehindBackdrop};
    let (mut store, left, _) = scene(EdgeLabelPlacement::Auto);
    let mut canvas = FlowCanvasState::default().with_appearance(
        CanvasAppearance::default()
            .with_grid(GridStyle::None)
            .with_minimap(MiniMapPlacement::BottomRight)
            .with_minimap_style(
                jellyflow_egui::MiniMapStyle::egui_defaults()
                    .with_min_viewport(ViewSize::default()),
            ),
    );
    canvas.select_node(&store, Some(left));
    let viewport = ViewportTransform::new(CanvasPoint::new(8., -4.), 1.25).unwrap();
    canvas.engine.set_viewport(viewport);
    let ctx = egui::Context::default();
    let mut layers = Vec::new();
    let mut render = |time| {
        run_frame(&ctx, raw_frame(time, vec![]), |ui| {
            layers.clear();
            let mut draw =
                |ui: &mut egui::Ui, source: &GraphStore, node: &mut NodeRenderContext<'_>| {
                    card(ui, source, node);
                    let fill = if node.item.z_index < 0 {
                        Color32::DARK_GREEN
                    } else {
                        Color32::BLUE
                    };
                    ui.painter().rect_filled(node.rect, 0, fill);
                };
            let mut paint = |p: &egui::Painter, _: &GraphStore, frame: &CanvasPaintContext| {
                layers.push(frame.layer());
                assert_eq!(frame.viewport, viewport);
                assert_eq!(frame.zoom(), 1.25);
                assert_eq!(frame.lod, NodeLod::Full);
                assert_eq!(frame.viewport_size, ViewSize::new(600., 420.));
                assert_eq!(p.clip_rect(), frame.rect);
                let world = CanvasRect::new(CanvasPoint::new(-8., 4.), CanvasSize::new(480., 336.));
                assert_eq!(frame.visible_canvas, Some(world));
                assert_eq!(frame.canvas_rect_to_screen(world), Some(frame.rect));
                let point = frame.canvas_to_screen(CanvasPoint::new(40., 120.)).unwrap();
                assert_eq!(point, pos2(92., 169.));
                assert_eq!(
                    frame.screen_to_canvas(point),
                    Some(CanvasPoint::new(40., 120.))
                );
                let local = ViewPoint::new(60., 145.);
                assert_eq!(frame.screen_to_view(point), local);
                assert_eq!(frame.view_to_screen(local), point);
                assert_eq!(
                    frame.view_rect_to_screen(ViewRect::new(local, ViewSize::new(20., 30.))),
                    Rect::from_min_size(point, vec2(20., 30.))
                );
                assert!(
                    frame
                        .canvas_to_screen(CanvasPoint::new(f32::NAN, 0.))
                        .is_none()
                );
                let color = match frame.layer() {
                    BehindBackdrop => Color32::RED,
                    AboveBackdrop => Color32::GREEN,
                    AboveForeground => Color32::MAGENTA,
                    _ => unreachable!(),
                };
                p.rect_filled(Rect::from_min_size(point, Vec2::splat(4.)), 0, color);
            };
            let mut label = |ui: &mut egui::Ui, _: &GraphStore, label: EdgeLabelContext| {
                ui.painter().rect_filled(label.rect, 0, Color32::YELLOW);
            };
            let mut cb = FlowCanvasCallbacks::new(&mut draw);
            cb.on_paint_layer(&mut paint).edge_label =
                Some(ScreenOverlay::new(vec2(64., 18.), &mut label));
            assert!(!canvas.show(&mut inset_ui(ui), &mut store, &mut cb).animated);
        })
    };
    render(0.);
    render(0.1);
    for i in 2..12 {
        render(i as f64 * 0.1);
    }
    let out = render(1.2);
    assert_eq!(layers, [BehindBackdrop, AboveBackdrop, AboveForeground]);
    assert!(
        out.viewport_output[&egui::ViewportId::ROOT]
            .repaint_delay
            .as_secs_f32()
            > 1.
    );
    let rect_index = |color| {
        out.shapes
            .iter()
            .position(|s| matches!(&s.shape, Shape::Rect(r) if r.fill == color))
            .unwrap()
    };
    let edge = out
        .shapes
        .iter()
        .position(|s| matches!(&s.shape, Shape::Vec(v) if !v.is_empty()))
        .unwrap();
    let handle = out
        .shapes
        .iter()
        .position(|s| matches!(&s.shape, Shape::Rect(r) if r.rect.size() == Vec2::splat(7.)))
        .unwrap();
    let map = canvas.minimap_screen_rect().unwrap();
    let panel = out
        .shapes
        .iter()
        .position(|s| matches!(&s.shape, Shape::Rect(r) if r.rect == map))
        .unwrap();
    let order = [
        rect_index(canvas.appearance.theme.background),
        rect_index(Color32::RED),
        rect_index(Color32::DARK_GREEN),
        rect_index(Color32::GREEN),
        edge,
        rect_index(Color32::BLUE),
        rect_index(Color32::YELLOW),
        rect_index(Color32::MAGENTA),
        handle,
        panel,
    ];
    assert!(order.windows(2).all(|pair| pair[0] < pair[1]), "{order:?}");
}

#[test]
fn marker_colors_resolve_per_endpoint_and_hollow_shapes_mask_the_shaft() {
    use EdgeMarkerKind::{Bar, CircleOpen, DiamondOpen};
    let (mut store, left, _) = scene(EdgeLabelPlacement::Auto);
    let mut canvas = FlowCanvasState::default();
    let bg = Color32::from_rgb(27, 41, 52);
    canvas.appearance.theme.background = bg;
    canvas.appearance.chrome.dimmed_edge_opacity = 0.5;
    let ctx = egui::Context::default();
    let mut draw = |canvas: &mut FlowCanvasState, time, style| {
        run_frame(&ctx, raw_frame(time, vec![]), |ui| {
            let mut resolve = |_: &GraphStore, _| style;
            let mut render = card;
            let mut cb = FlowCanvasCallbacks::new(&mut render);
            cb.edge_style = Some(&mut resolve);
            canvas.show(ui, &mut store, &mut cb);
        })
        .shapes
        .into_iter()
        .find_map(|s| match s.shape {
            Shape::Vec(v) if !v.is_empty() => Some(v),
            _ => None,
        })
        .unwrap()
    };
    let base = EdgeStyle::default()
        .with_marker_scale(2.)
        .with_gradient(Color32::WHITE, Color32::BLACK)
        .with_source_marker(CircleOpen)
        .with_target_marker(DiamondOpen);
    let style = base
        .with_marker_color(Color32::GREEN)
        .with_source_marker_color(Color32::RED)
        .with_target_marker_color(Color32::BLUE);
    let shapes = draw(&mut canvas, 0., style);
    let [.., Shape::Circle(ring), Shape::Path(diamond)] = shapes.as_slice() else {
        panic!("missing open markers")
    };
    assert_eq!(ring.center, pos2(147.6, 150.));
    assert_eq!(ring.radius + ring.stroke.width * 0.5, 7.6);
    assert_eq!(ring.fill, bg);
    let outline = |kind| {
        jellyflow::resolve_marker_stroke_width(kind, jellyflow::marker_metrics(kind, 1., 2.), 2.)
    };
    assert_eq!(ring.stroke, Stroke::new(outline(CircleOpen), Color32::RED));
    assert_eq!(
        diamond.points,
        [
            pos2(340., 150.),
            pos2(328.5, 158.),
            pos2(317., 150.),
            pos2(328.5, 142.)
        ]
    );
    assert_eq!(diamond.fill, bg);
    assert_eq!(
        diamond.stroke,
        egui::epaint::PathStroke::new(outline(DiamondOpen), Color32::BLUE)
    );
    let bars = base.with_source_marker(Bar).with_target_marker(Bar);
    for (time, style, colors) in [
        (0.1, bars, [Color32::WHITE, Color32::BLACK]),
        (
            0.2,
            bars.with_marker_color(Color32::GREEN)
                .with_target_marker_color(Color32::BLUE),
            [Color32::GREEN, Color32::BLUE],
        ),
        (
            0.3,
            bars.with_source_marker_color(Color32::RED)
                .with_marker_color(Color32::GREEN),
            [Color32::RED, Color32::GREEN],
        ),
    ] {
        let shapes = draw(&mut canvas, time, style);
        for ((shape, color), x) in shapes[shapes.len() - 2..]
            .iter()
            .zip(colors)
            .zip([143., 337.])
        {
            let Shape::Mesh(mesh) = shape else {
                panic!("missing bar mesh")
            };
            let core: Vec<_> = mesh.vertices.iter().filter(|v| v.color == color).collect();
            assert!(!core.is_empty(), "missing bar core vertices for {color:?}");
            let min_x = core.iter().map(|v| v.pos.x).fold(f32::INFINITY, f32::min);
            let max_x = core
                .iter()
                .map(|v| v.pos.x)
                .fold(f32::NEG_INFINITY, f32::max);
            let min_y = core.iter().map(|v| v.pos.y).fold(f32::INFINITY, f32::min);
            let max_y = core
                .iter()
                .map(|v| v.pos.y)
                .fold(f32::NEG_INFINITY, f32::max);
            assert!(((min_x + max_x) * 0.5 - x).abs() < 0.01);
            assert!((max_x - min_x - 3.6).abs() < 0.05);
            // Round cap adds half-width (1.8) at each end of the 20.8 bar span.
            assert!((max_y - min_y - (20.8 + 3.6)).abs() < 0.1);
        }
    }
    canvas.set_emphasis_mode(EmphasisMode::custom_nodes([left]));
    let initial = draw(&mut canvas, 0.4, style);
    assert!(
        matches!(initial.as_slice(), [.., Shape::Circle(ring), _] if ring.stroke.color == Color32::RED)
    );
    let transition = draw(&mut canvas, 0.45, style);
    assert!(
        matches!(transition.as_slice(), [.., Shape::Circle(ring), _] if (129..255).contains(&ring.stroke.color.a()))
    );
    for i in 5..15 {
        draw(&mut canvas, i as f64 * 0.1, style);
    }
    let shapes = draw(&mut canvas, 1.5, style);
    let [.., Shape::Circle(ring), Shape::Path(diamond)] = shapes.as_slice() else {
        panic!("missing dimmed markers")
    };
    assert_eq!(ring.stroke.color, Color32::RED.gamma_multiply(0.5));
    assert_eq!(
        diamond.stroke,
        egui::epaint::PathStroke::new(outline(DiamondOpen), Color32::BLUE.gamma_multiply(0.5))
    );
    let dimmed_bg = bg.gamma_multiply(0.5);
    assert_eq!((ring.fill, diamond.fill), (dimmed_bg, dimmed_bg));
}

#[test]
fn clamped_label_hits_both_wings_and_center_but_child_controls_keep_clicks() {
    for x in [8., 120., 232., 60.] {
        let (mut store, _, edge) =
            scene(EdgeLabelPlacement::canvas_point(CanvasPoint::new(20., 60.)));
        let mut canvas = FlowCanvasState::default();
        let ctx = egui::Context::default();
        let mut clicked = false;
        let local = ViewRect::new(ViewPoint::new(4., 44.), ViewSize::new(240., 32.));
        let screen = Rect::from_min_size(pos2(36., 68.), vec2(240., 32.));
        let pos = screen.left_center() + vec2(x, 0.);
        for (time, events) in [
            (0., vec![]),
            (
                0.1,
                vec![
                    Event::PointerMoved(pos),
                    button(pos, true),
                    button(pos, false),
                ],
            ),
        ] {
            run_frame(&ctx, raw_frame(time, events), |ui| {
                let mut label = |ui: &mut egui::Ui, _: &GraphStore, label: EdgeLabelContext| {
                    assert_eq!(label.rect, screen);
                    ui.painter().rect_filled(label.rect, 0, Color32::WHITE);
                    let control = Rect::from_center_size(
                        screen.left_center() + vec2(60., 0.),
                        vec2(30., 20.),
                    );
                    clicked |= ui
                        .interact(control, ui.scope_id().with("button"), Sense::click())
                        .clicked();
                };
                let mut render = card;
                let mut cb = FlowCanvasCallbacks::new(&mut render);
                cb.edge_label = Some(ScreenOverlay::new(screen.size(), &mut label));
                canvas.show(&mut inset_ui(ui), &mut store, &mut cb);
            });
            assert_eq!(
                canvas.engine.hit_plan().unwrap().edge_label_bounds(edge),
                Some(local)
            );
            assert_eq!(
                hit(&canvas, &store, pos - vec2(32., 24.)),
                HitTarget::Edge(edge)
            );
        }
        assert_eq!(clicked, x == 60.);
        assert_eq!(
            canvas.engine.view().selection().edges.contains(&edge),
            !clicked,
            "x = {x}"
        );
        step_canvas(&ctx, &mut canvas, &mut store, 0.2, vec![]);
        assert_eq!(
            canvas.engine.hit_plan().unwrap().edge_label_bounds(edge),
            None
        );
        assert_eq!(hit(&canvas, &store, pos2(236., 60.)), HitTarget::Background);
    }
}

#[test]
fn edge_label_clicks_and_context_menus_preserve_the_slot() {
    let mut graph = Graph::new();
    let [a, b] = [30., 450.].map(|x| {
        graph.add_node(
            Node::new("card", CanvasPoint::new(x, 120.), ())
                .with_fixed_size(CanvasSize::new(60., 60.)),
        )
    });
    let edge = graph.add_edge(
        Edge::between_nodes(a, b)
            .with_route(EdgeRoute::Straight)
            .with_label("first")
            .with_label_placement(EdgeLabelPlacement::along_path(0.25))
            .with_extra_label(
                jellyflow::EdgeLabel::new("second")
                    .with_placement(EdgeLabelPlacement::along_path(0.75)),
            ),
    );
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default().with_context_menu(true);
    let ctx = egui::Context::default();
    let mut step = |time, events| {
        let mut response = None;
        let mut centers = [Pos2::ZERO; 2];
        run_frame(&ctx, raw_frame(time, events), |ui| {
            let mut label = |ui: &mut egui::Ui, _: &GraphStore, label: EdgeLabelContext| {
                centers[label.item.label_index] = label.rect.center();
                ui.painter().rect_filled(label.rect, 0, Color32::WHITE);
            };
            let mut render = card;
            let mut cb = FlowCanvasCallbacks::new(&mut render);
            cb.edge_label = Some(ScreenOverlay::new(vec2(60., 24.), &mut label));
            response = Some(canvas.show(&mut inset_ui(ui), &mut store, &mut cb));
        });
        (response.unwrap(), centers)
    };
    let (_, centers) = step(0., vec![]);
    assert_ne!(centers[0], centers[1]);
    for (slot, pos) in centers.into_iter().enumerate() {
        let part = CanvasPart::EdgeLabel { edge, slot };
        let click = || {
            vec![
                Event::PointerMoved(pos),
                button(pos, true),
                button(pos, false),
            ]
        };
        let time = slot as f64 + 0.1;
        let (r, _) = step(time, click());
        assert_eq!(r.hovered_part(), Some(part));
        assert_eq!(r.clicked_edge_label(), Some((edge, slot)));
        assert_eq!(r.double_clicked_edge_label(), None);
        assert!(
            r.events
                .iter()
                .any(|e| matches!(e, CanvasEvent::PartClicked { part: p, .. } if *p == part))
        );
        let (r, _) = step(time + 0.1, click());
        assert_eq!(r.double_clicked_edge_label(), Some((edge, slot)));
        let secondary = |pressed| Event::PointerButton {
            pos,
            pressed,
            button: PointerButton::Secondary,
            modifiers: Modifiers::NONE,
        };
        let (r, _) = step(time + 0.2, vec![secondary(true), secondary(false)]);
        assert_eq!(r.context_menu().unwrap().part, part);
    }
}

#[test]
fn host_parts_follow_paint_layers_and_are_replaced_each_frame() {
    use CanvasPaintLayer::{AboveBackdrop, AboveForeground, BehindBackdrop};
    let (mut store, left, _) = scene(EdgeLabelPlacement::Auto);
    let mut canvas = FlowCanvasState::default();
    let ctx = egui::Context::default();
    let pos = pos2(112., 164.);
    let mut step = |time, layers: &[CanvasPaintLayer], events| {
        let mut response = None;
        run_frame(&ctx, raw_frame(time, events), |ui| {
            let mut paint = |_: &egui::Painter, _: &GraphStore, c: &CanvasPaintContext| {
                if layers.contains(&c.layer) {
                    let id = match c.layer {
                        BehindBackdrop => 1,
                        AboveBackdrop => 2,
                        AboveForeground => 3,
                        _ => unreachable!(),
                    };
                    c.register_host_part(
                        HostPartId(id),
                        Rect::from_min_size(c.rect.min, vec2(160., 200.)),
                    );
                }
            };
            let mut render = card;
            let mut cb = FlowCanvasCallbacks::new(&mut render);
            cb.on_paint_layer(&mut paint);
            response = Some(canvas.show(&mut inset_ui(ui), &mut store, &mut cb));
        });
        let r = response.unwrap();
        let detail = canvas.pick_detail(&store, pos).unwrap();
        assert_eq!(canvas.hovered_part(), Some(detail.part));
        assert_eq!(r.hovered_part(), Some(detail.part));
        let background = canvas.pick_detail(&store, pos2(90., 80.)).unwrap();
        let backdrop = canvas.pick_detail(&store, pos2(90., 132.)).unwrap();
        (r, detail, background.part, backdrop.part)
    };
    let (_, card, background, backdrop) =
        step(0., &[BehindBackdrop], vec![Event::PointerMoved(pos)]);
    assert_eq!(background, CanvasPart::Host(HostPartId(1)));
    assert!(matches!(backdrop, CanvasPart::Node(_)));
    assert_eq!(card.part, CanvasPart::Node(left));
    let (_, card, background, backdrop) = step(0.1, &[BehindBackdrop, AboveBackdrop], vec![]);
    assert_eq!(background, CanvasPart::Host(HostPartId(2)));
    assert_eq!(backdrop, background);
    assert_eq!(card.part, CanvasPart::Node(left));
    let all = &[BehindBackdrop, AboveBackdrop, AboveForeground];
    let (_, top, _, _) = step(0.2, all, vec![]);
    assert_eq!(top.part, CanvasPart::Host(HostPartId(3)));
    assert_eq!(
        top.bounds,
        Some(ViewRect::new(
            ViewPoint::default(),
            ViewSize::new(160., 200.)
        ))
    );
    let click = || vec![button(pos, true), button(pos, false)];
    let (r, _, _, _) = step(0.3, all, click());
    assert_eq!(r.clicked_host_part(), Some(HostPartId(3)));
    assert_eq!(r.double_clicked_host_part(), None);
    let (r, _, _, _) = step(0.4, all, click());
    assert_eq!(r.double_clicked_host_part(), Some(HostPartId(3)));
    let (_, detail, background, _) = step(0.5, &[], vec![]);
    assert_eq!(detail.part, CanvasPart::Node(left));
    assert_eq!(background, CanvasPart::Canvas);
}

#[test]
fn reveal_and_restore_preserve_folds_and_forward_camera_events_once() {
    let mut graph = Graph::new();
    let root =
        graph.add_node(Node::new("root", CanvasPoint::new(40., 80.), ()).with_collapsed(true));
    let child = graph.add_node(
        Node::new("child", CanvasPoint::new(1000., 120.), ())
            .with_branch_parent(root, 0)
            .with_fixed_size(CanvasSize::new(100., 60.)),
    );
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default();
    let ctx = egui::Context::default();
    let options = RevealOptions::default().with_zoom_policy(RevealZoomPolicy::MinZoom(1.5));
    assert!(canvas.reveal_node(&store, child, options, None).is_none());
    step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
    let initial = canvas.engine.viewport();
    assert!(
        canvas
            .reveal_node(&store, child, options.with_allow_unfold(false), None)
            .is_none()
    );
    let transition = Some(ViewportTransition::millis(300));
    canvas.reduce_motion = true;
    let plan: RevealPlan = canvas
        .reveal_node(&store, child, options, transition)
        .unwrap();
    assert!(plan.moved);
    assert_eq!(plan.unfolded_ancestors, [root]);
    assert!(!canvas.engine.view().is_collapsed(root));
    assert_eq!(plan.target_viewport.zoom, 1.5);
    assert_eq!(canvas.engine.viewport(), plan.target_viewport);
    assert!(!canvas.engine.needs_tick());
    assert_eq!(
        canvas.apply_reveal_checked(&store, &plan, transition),
        RevealOutcome::Stale
    );
    let response = step_canvas(&ctx, &mut canvas, &mut store, 0.1, vec![]);
    assert_eq!(viewport_changes(&response), [plan.target_viewport]);
    let restore: &RevealRestore = &plan.restore;
    canvas.restore_reveal(&store, restore, transition);
    assert!(canvas.engine.view().is_collapsed(root));
    assert_eq!(canvas.engine.viewport(), initial);
    assert!(!canvas.engine.needs_tick());
    let response = step_canvas(&ctx, &mut canvas, &mut store, 0.2, vec![]);
    assert_eq!(viewport_changes(&response), [initial]);
    assert!(viewport_changes(&step_canvas(&ctx, &mut canvas, &mut store, 0.3, vec![])).is_empty());
}

#[test]
fn world_shift_cancels_reveal_flight_at_the_rendered_zoom() {
    let (mut store, _, _) = scene(EdgeLabelPlacement::Auto);
    let mut canvas = FlowCanvasState::default();
    let ctx = egui::Context::default();
    let start = ViewportTransform::new(CanvasPoint::new(40., 30.), 2.).unwrap();
    canvas.engine.set_viewport(start);
    step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
    let rect = CanvasRect::new(CanvasPoint::new(900., 500.), CanvasSize::new(40., 20.));
    let plan = canvas
        .reveal_target(
            &store,
            RevealTarget::CanvasRect(rect),
            RevealOptions::default(),
            Some(ViewportTransition::millis(300)),
        )
        .unwrap();
    assert_eq!(canvas.engine.viewport_destination(), plan.target_viewport);
    assert!(canvas.engine.needs_tick());
    let before = canvas.engine.viewport();
    let shift = CanvasPoint::new(30., -20.);
    canvas.compensate_world_shift(shift);
    assert!(!canvas.engine.needs_tick());
    let after = canvas.engine.viewport();
    assert_eq!(after.zoom, 2.);
    assert_eq!(
        before.screen_point_for_canvas(rect.origin),
        after.screen_point_for_canvas(rect.origin + shift)
    );
    assert_eq!(
        viewport_changes(&step_canvas(&ctx, &mut canvas, &mut store, 0.1, vec![])),
        [after]
    );
    canvas.compensate_world_shift(CanvasPoint::default());
    assert!(viewport_changes(&step_canvas(&ctx, &mut canvas, &mut store, 0.2, vec![])).is_empty());
}

#[test]
fn node_lod_overrides_leave_canonical_measurements_and_other_cards_alone() {
    let mut graph = Graph::new();
    let [a, b] =
        [40., 300.].map(|x| graph.add_node(Node::new("auto", CanvasPoint::new(x, 70.), ())));
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default();
    let ctx = egui::Context::default();
    let mut render = |canvas: &mut FlowCanvasState, time| {
        let mut tiers = [None; 2];
        run_frame(&ctx, raw_frame(time, vec![]), |ui| {
            let mut node = |ui: &mut egui::Ui, _: &GraphStore, node: &mut NodeRenderContext<'_>| {
                tiers[usize::from(node.id() == b)] = Some(node.item.lod);
                let size = if node.item.lod == NodeLod::Full {
                    vec2(120., 80.)
                } else {
                    vec2(30., 20.)
                };
                ui.allocate_exact_size(size, Sense::hover());
            };
            canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut node));
        });
        assert_eq!(canvas.lod(), NodeLod::Full);
        assert_eq!(
            canvas.engine.view().node_size(a),
            Some(CanvasSize::new(120., 80.))
        );
        tiers.map(Option::unwrap)
    };
    assert_eq!(render(&mut canvas, 0.), [NodeLod::Full; 2]);
    assert!(canvas.set_node_lod_override(a, Some(NodeLod::Compact)));
    assert!(!canvas.set_node_lod_override(a, Some(NodeLod::Compact)));
    assert_eq!(render(&mut canvas, 0.1), [NodeLod::Compact, NodeLod::Full]);
    assert!(canvas.set_node_lod_override(a, None));
    assert!(canvas.set_node_lod_override(b, Some(NodeLod::Overview)));
    assert_eq!(render(&mut canvas, 0.2), [NodeLod::Full, NodeLod::Overview]);
    canvas.clear_node_lod_overrides();
    assert_eq!(render(&mut canvas, 0.3), [NodeLod::Full; 2]);
}

#[test]
fn reveal_uses_moves_and_folds_before_next_show() {
    let mut graph = Graph::new();
    let root = graph.add_node(Node::new("root", CanvasPoint::new(50., 80.), ()));
    let child = graph.add_node(
        Node::new("child", CanvasPoint::new(220., 80.), ())
            .with_branch_parent(root, 0)
            .with_fixed_size(CanvasSize::new(100., 60.)),
    );
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default();
    step_canvas(
        &egui::Context::default(),
        &mut canvas,
        &mut store,
        0.,
        vec![],
    );
    let options = RevealOptions::default();
    store
        .move_nodes([(child, CanvasPoint::new(3000., 80.))])
        .unwrap();
    let plan = canvas.reveal_node(&store, child, options, None).unwrap();
    assert!(plan.requested_delta_view.x < -1000.);
    store.set_collapsed(root, true).unwrap();
    assert!(
        canvas
            .reveal_node(&store, child, options.with_allow_unfold(false), None)
            .is_none()
    );
    let plan = canvas.reveal_node(&store, child, options, None).unwrap();
    assert_eq!(plan.unfolded_ancestors, [root]);
    assert!(canvas.engine.view().is_node_effectively_visible(child));
}

#[test]
fn empty_label_does_not_claim_background_or_card_but_widget_only_label_registers() {
    let (mut store, left, edge) = scene(EdgeLabelPlacement::canvas_point(CanvasPoint::new(
        160., 90.,
    )));
    let mut canvas = FlowCanvasState::default();
    let ctx = egui::Context::default();
    for interactive in [false, true] {
        run_frame(
            &ctx,
            raw_frame(if interactive { 0.1 } else { 0. }, vec![]),
            |ui| {
                let mut label = |ui: &mut egui::Ui, _: &GraphStore, label: EdgeLabelContext| {
                    ui.painter().add(Shape::Noop);
                    if interactive {
                        ui.interact(label.rect, ui.scope_id().with("hit"), Sense::click());
                    }
                };
                let mut render = card;
                let mut cb = FlowCanvasCallbacks::new(&mut render);
                cb.edge_label = Some(ScreenOverlay::new(vec2(240., 120.), &mut label));
                canvas.show(&mut inset_ui(ui), &mut store, &mut cb);
            },
        );
        assert_eq!(
            canvas
                .engine
                .hit_plan()
                .unwrap()
                .edge_label_bounds(edge)
                .is_some(),
            interactive
        );
        for (point, under) in [
            (pos2(160., 90.), HitTarget::Background),
            (pos2(210., 60.), HitTarget::Background),
            (pos2(80., 135.), HitTarget::Node(left)),
        ] {
            assert_eq!(
                hit(&canvas, &store, point),
                if interactive {
                    HitTarget::Edge(edge)
                } else {
                    under
                }
            );
        }
    }
}

#[test]
fn first_frame_label_slots_clip_the_shaft_without_restarting_its_style() {
    use jellyflow::EdgeLabel;
    use jellyflow_egui::{EdgeHalo, StrokeCap};
    for padding in [-1., f32::NAN, f32::INFINITY] {
        assert_eq!(
            EdgeStyle::default()
                .with_label_knockout(padding)
                .label_knockout,
            None
        );
    }
    let render = |knockout: bool| {
        let mut graph = Graph::new();
        let [a, b] = [12., 448.].map(|x| {
            graph.add_node(
                Node::new("topic", CanvasPoint::new(x, 100.), ())
                    .with_fixed_size(CanvasSize::new(40., 40.)),
            )
        });
        let edge = graph.add_edge(
            Edge::between_nodes(a, b)
                .with_route(EdgeRoute::Straight)
                .with_label("A")
                .with_label_placement(EdgeLabelPlacement::along_path(0.28))
                .with_extra_label(
                    EdgeLabel::new("Longer label")
                        .with_placement(EdgeLabelPlacement::along_path(0.65)),
                ),
        );
        let mut store = GraphStore::new(graph);
        let mut canvas = FlowCanvasState::default().with_appearance(
            CanvasAppearance::default()
                .with_grid(GridStyle::None)
                .with_minimap(MiniMapPlacement::Hidden),
        );
        canvas
            .engine
            .set_viewport(ViewportTransform::new(CanvasPoint::default(), 1.2).unwrap());
        let ctx = egui::Context::default();
        let mut labels = Vec::new();
        let mut sizes = Vec::new();
        let out = run_frame(&ctx, raw_frame(0.5, vec![]), |ui| {
            let mut style = |_: &GraphStore, _| {
                let style = EdgeStyle::default()
                    .with_gradient(Color32::RED, Color32::BLUE)
                    .with_taper(10., 2.)
                    .with_halo(EdgeHalo::new(Color32::GOLD).with_width(2.))
                    .with_cap(StrokeCap::Butt)
                    .with_dash(11., 6.)
                    .with_animated(true)
                    .with_speed(10.);
                if knockout {
                    style.with_label_knockout(3.)
                } else {
                    style
                }
            };
            let mut size = |p: &egui::Painter, _: &GraphStore, label: &EdgeLabelContext| {
                assert_eq!(label.zoom, 1.2);
                let size = p
                    .layout_no_wrap(
                        label.text.clone(),
                        egui::FontId::proportional(14. * label.zoom),
                        Color32::WHITE,
                    )
                    .size()
                    + vec2(8., 6.);
                sizes.push(size);
                size
            };
            let mut label = |ui: &mut egui::Ui, _: &GraphStore, label: EdgeLabelContext| {
                labels.push((label.item.label_index, ui.scope_id(), label.rect));
                ui.painter().text(
                    label.rect.center(),
                    egui::Align2::CENTER_CENTER,
                    label.text,
                    egui::FontId::proportional(14. * label.zoom),
                    Color32::WHITE,
                );
            };
            let mut draw =
                |ui: &mut egui::Ui, source: &GraphStore, node: &mut NodeRenderContext<'_>| {
                    card(ui, source, node);
                    ui.painter()
                        .rect_filled(node.rect, 6, Color32::from_rgb(59, 117, 150));
                };
            let mut callbacks = FlowCanvasCallbacks::new(&mut draw);
            callbacks.edge_style = Some(&mut style);
            callbacks.edge_label = Some(ScreenOverlay::with_size_resolver(&mut size, &mut label));
            assert!(
                canvas
                    .show(&mut inset_ui(ui), &mut store, &mut callbacks)
                    .animated
            );
        });
        assert_eq!((sizes.len(), labels.len()), (2, 2));
        assert_ne!(labels[0].1, labels[1].1);
        assert!(sizes[0].x < sizes[1].x);
        for &(i, _, rect) in &labels {
            let bounds = canvas.engine.edge_label_bounds_at(edge, i).unwrap();
            assert!((bounds.size.width - sizes[i].x).abs() < 0.001);
            assert_eq!(
                bounds.origin,
                ViewPoint::new(rect.left() - 32., rect.top() - 24.)
            );
            assert_eq!(
                hit(
                    &canvas,
                    &store,
                    rect.left_top() - vec2(32., 24.) + Vec2::splat(1.)
                ),
                HitTarget::Edge(edge)
            );
        }
        let meshes: Vec<_> = out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                Shape::Vec(v) => Some(v),
                _ => None,
            })
            .flatten()
            .filter_map(|s| match s {
                Shape::Mesh(m) => Some(m),
                _ => None,
            })
            .collect();
        // Shaft+halo batch followed by the default open Arrow marker ribbon mesh.
        assert_eq!(meshes.len(), 2);
        let meshes = super::support::split_halo(meshes[0]);
        assert_eq!(meshes.len(), 2);
        if knockout {
            for mesh in &meshes {
                for &(_, _, rect) in &labels {
                    assert!(
                        mesh.vertices
                            .iter()
                            .all(|v| !rect.expand(3.).contains(v.pos))
                    );
                    assert!(
                        mesh.vertices
                            .iter()
                            .any(|v| (rect.right()..rect.right() + 28.).contains(&v.pos.x))
                    );
                }
            }
        }
        (meshes[1].vertices.clone(), labels)
    };
    let (trimmed, labels) = render(true);
    let (original, _) = render(false);
    assert!(trimmed.len() < original.len());
    // Compare the whole vertex (position, taper and interpolated color) away from cuts.
    let outside = |v: &&egui::epaint::Vertex| {
        labels
            .iter()
            .all(|(_, _, r)| !r.expand(15.).contains(v.pos))
    };
    assert_eq!(
        trimmed.iter().filter(outside).collect::<Vec<_>>(),
        original.iter().filter(outside).collect::<Vec<_>>()
    );
}

#[test]
fn final_adornments_and_container_path_use_measured_geometry_without_resizing_the_card() {
    use jellyflow::{AdornmentPlacement, HullOptions, NodeLayer};
    use jellyflow_egui::{NodeAdornmentContext, NodeAdornments};
    let mut graph = Graph::new();
    let group = graph.add_node(
        Node::container_frame(
            "group",
            CanvasRect::new(CanvasPoint::new(20., 30.), CanvasSize::new(350., 200.)),
            (),
        )
        .with_z_index(-1),
    );
    let node = graph.add_node(
        Node::new("card", CanvasPoint::new(180., 130.), ())
            .with_origin((0.5, 0.5))
            .with_container(group),
    );
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default();
    canvas.engine.sync(&store);
    assert!(canvas.set_container_hull(group, Some(HullOptions::new(18., 12.))));
    let ctx = egui::Context::default();
    let mut step = |time, events| {
        let mut clicks = Vec::new();
        let mut calls = Vec::new();
        let mut center = Pos2::ZERO;
        let mut hovered = false;
        let mut anchor = None;
        let mut expected = None;
        let out = run_frame(&ctx, raw_frame(time, events), |ui| {
            let mut paint = |p: &egui::Painter, _: &GraphStore, f: &CanvasPaintContext| {
                if f.layer == CanvasPaintLayer::AboveBackdrop {
                    let hull = f.container_hull(group).unwrap();
                    expected = Some((
                        f.canvas_to_screen(hull.top_left_anchor()).unwrap(),
                        f.canvas_to_screen(hull.top_right_anchor()).unwrap(),
                    ));
                    f.paint_path_commands(
                        p,
                        hull.path(),
                        Some(Color32::DARK_GREEN),
                        Some(Stroke::new(2., Color32::GOLD)),
                        Some((6., 4.)),
                    );
                }
            };
            let mut adorn =
                |_: &GraphStore, c: &NodeAdornmentContext, art: &mut NodeAdornments<'_>| {
                    calls.push(c.item.id);
                    if c.item.id == group {
                        anchor = Some((c.hull_top_left_pos().unwrap(), c.hull_top_right.unwrap()));
                        return;
                    }
                    hovered = c.is_slot_hovered(42);
                    assert!(!c.is_slot_hovered(43));
                    assert_eq!(c.node_rect.size(), vec2(140., 80.));
                    art.passive(
                        NodeLayer::Backdrop,
                        AdornmentPlacement::top_right(),
                        vec2(40., 40.),
                        |r| Shape::circle_filled(r.center(), 20., Color32::BLUE),
                    );
                    art.interactive(
                        42,
                        AdornmentPlacement::right_center(),
                        Vec2::splat(24.),
                        |r| {
                            center = r.center();
                            Shape::circle_filled(center, 12., Color32::LIGHT_BLUE)
                        },
                    );
                };
            let mut draw =
                |ui: &mut egui::Ui, store: &GraphStore, n: &mut NodeRenderContext<'_>| {
                    card(ui, store, n);
                    if n.id() == node {
                        ui.painter()
                            .rect_filled(n.rect, 5, Color32::from_rgb(59, 117, 150));
                    }
                };
            let mut cb = FlowCanvasCallbacks::new(&mut draw);
            cb.node_adornments = Some(&mut adorn);
            cb.on_paint_layer(&mut paint);
            clicks = canvas.show(ui, &mut store, &mut cb).events;
        });
        assert_eq!(hovered, time > 0.);
        assert!(anchor.is_some());
        assert_eq!(anchor, expected);
        assert_eq!(calls, [group, node]);
        assert_eq!(
            canvas.engine.view().node_size(node),
            Some(CanvasSize::new(140., 80.))
        );
        assert_eq!(
            hit(&canvas, &store, center),
            HitTarget::NodeAdornment(node, 42)
        );
        let art = out.shapes.iter().find_map(|s| match &s.shape {
            Shape::Vec(v) if matches!(v.first(), Some(Shape::Path(p)) if p.fill == Color32::DARK_GREEN && p.points.len()>8) => Some(v),
            _ => None,
        }).expect("filled hull in the reserved backdrop slot");
        assert!(art.len() > 3, "dashes must split the outline");
        assert!(matches!(art.last(),Some(Shape::Circle(c)) if c.fill == Color32::BLUE));
        (center, clicks)
    };
    let (pos, _) = step(0., vec![]);
    step(0.05, vec![Event::PointerMoved(pos)]);
    step(0.1, vec![Event::PointerMoved(pos), button(pos, true)]);
    let (_, events) = step(0.2, vec![button(pos, false)]);
    assert!(
        events.contains(&CanvasEvent::NodeAdornmentClicked { node, slot: 42 }),
        "{events:?}"
    );
    assert_eq!(store.graph().nodes[&node].pos, CanvasPoint::new(180., 130.));
    assert!(canvas.engine.view().selection().is_empty());
    assert!(canvas.set_container_hull(group, None));
}

#[test]
fn passive_native_label_selects_edge_without_starting_a_range() {
    let (mut store, _, edge) = scene(EdgeLabelPlacement::Auto);
    let mut canvas = FlowCanvasState::default();
    let ctx = egui::Context::default();
    let mut step = |time, events| {
        let mut pos = Pos2::ZERO;
        run_frame(&ctx, raw_frame(time, events), |ui| {
            ui.style_mut().interaction.selectable_labels = true;
            let mut label = |ui: &mut egui::Ui, _: &GraphStore, _: EdgeLabelContext| {
                let r = ui.label("Connection");
                assert!(!r.sense.interactive());
                pos = r.rect.center();
            };
            let mut draw = card;
            let mut cb = FlowCanvasCallbacks::new(&mut draw);
            cb.edge_label = Some(ScreenOverlay::new(vec2(130., 36.), &mut label));
            canvas.show(ui, &mut store, &mut cb);
        });
        pos
    };
    let p = step(0., vec![]);
    step(
        0.1,
        vec![Event::PointerMoved(p), button(p, true), button(p, false)],
    );
    assert!(canvas.engine.view().selection().edges.contains(&edge));
}

#[test]
fn multi_clip_backdrop_preserves_late_foreground_shape_updates() {
    let mut store = store_with_graph_clipboard();
    let mut canvas = FlowCanvasState::default();
    let ctx = egui::Context::default();
    let out = run_frame(&ctx, raw_frame(0., vec![]), |ui| {
        let mut slot = None;
        let mut draw = |ui: &mut egui::Ui, _: &GraphStore, _: &mut NodeRenderContext<'_>| {
            slot = Some(ui.painter().add(Shape::Noop));
            ui.label("foreground");
        };
        let mut paint = |p: &egui::Painter, _: &GraphStore, c: &CanvasPaintContext| {
            if c.layer == CanvasPaintLayer::AboveBackdrop {
                for (x, color) in [(10., Color32::RED), (50., Color32::GREEN)] {
                    let rect = Rect::from_min_size(pos2(x, 30.), Vec2::splat(30.));
                    p.with_clip_rect(rect).rect_filled(rect, 0, color);
                }
            }
        };
        let mut cb = FlowCanvasCallbacks::new(&mut draw);
        cb.on_paint_layer(&mut paint);
        canvas.show(ui, &mut store, &mut cb);
        ui.painter().set(
            slot.unwrap(),
            Shape::circle_filled(pos2(80., 100.), 5., Color32::BLUE),
        );
    });
    let paints: Vec<_> = out
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            Shape::Rect(r) if [Color32::RED, Color32::GREEN].contains(&r.fill) => {
                assert_eq!(s.clip_rect, r.rect);
                Some(r.fill)
            }
            Shape::Circle(c) if c.fill == Color32::BLUE => Some(c.fill),
            Shape::Text(t) if t.galley.text() == "foreground" => Some(Color32::WHITE),
            _ => None,
        })
        .collect();
    assert_eq!(
        paints,
        [Color32::RED, Color32::GREEN, Color32::BLUE, Color32::WHITE]
    );
}

#[test]
fn named_bookmarks_and_focus_forward_events_once_across_profile_reset() {
    let (mut store, left, _) = scene(EdgeLabelPlacement::Auto);
    let mut canvas = FlowCanvasState::default();
    let ctx = egui::Context::default();
    step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
    canvas.save_bookmark("all");
    let initial = canvas.engine.viewport();
    assert!(canvas.set_focus_root(&store, Some(left)));
    canvas.focus_node(&store, left, 1.5, None);
    let focused = canvas.engine.viewport();
    assert_eq!(focused.zoom, 1.5);
    assert_eq!(
        viewport_changes(&step_canvas(&ctx, &mut canvas, &mut store, 0.1, vec![])),
        [focused]
    );
    canvas.save_bookmark("one");
    canvas.reset_profile_preserving_view(jellyflow::CanvasProfile::mindmap());
    assert_eq!(canvas.bookmarks().len(), 2);
    assert_eq!(canvas.bookmark("one").unwrap().focus_root, Some(left));
    assert!(!canvas.goto_bookmark(&store, "missing", None));
    assert!(canvas.goto_bookmark(&store, "all", None));
    let response = step_canvas(&ctx, &mut canvas, &mut store, 0.2, vec![]);
    assert_eq!(viewport_changes(&response), [initial]);
    assert_eq!(
        response
            .events
            .iter()
            .filter(|e| matches!(e, CanvasEvent::FocusRootChanged { root: None, .. }))
            .count(),
        1
    );
    let idle = step_canvas(&ctx, &mut canvas, &mut store, 0.3, vec![]);
    assert!(!idle.events.iter().any(|e| matches!(
        e,
        CanvasEvent::FocusRootChanged { .. } | CanvasEvent::ViewportChanged { .. }
    )));
    assert!(canvas.remove_bookmark("one"));
    assert!(canvas.bookmark("one").is_none());
}

#[test]
fn preview_cancellation_restores_the_camera_and_commit_records_one_navigation() {
    let (mut store, _, _) = scene(EdgeLabelPlacement::Auto);
    let mut canvas = FlowCanvasState::default();
    let ctx = egui::Context::default();
    step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
    let initial = canvas.engine.viewport();
    let preview = ViewportTransform::new(CanvasPoint::new(42., 12.), 2.).unwrap();
    assert!(canvas.begin_camera_preview());
    assert!(canvas.is_camera_preview_active());
    canvas.preview_viewport(preview);
    canvas.cancel_camera_preview(None);
    assert!(!canvas.is_camera_preview_active());
    assert!(!canvas.can_navigate_back());
    assert_eq!(
        viewport_changes(&step_canvas(&ctx, &mut canvas, &mut store, 0.1, vec![])),
        [preview, initial]
    );
    assert!(canvas.begin_camera_preview());
    canvas.preview_viewport(preview);
    canvas.commit_camera_preview(None);
    assert_eq!(canvas.engine.viewport(), preview);
    assert!(canvas.navigate_back(None));
    assert_eq!(canvas.engine.viewport(), initial);
    assert!(!canvas.can_navigate_back());
}

#[test]
fn focus_before_show_only_delivers_the_new_documents_camera_events() {
    let (mut first, node, _) = scene(EdgeLabelPlacement::Auto);
    let (mut second, other, _) = scene(EdgeLabelPlacement::Auto);
    let mut canvas = FlowCanvasState::default();
    let ctx = egui::Context::default();
    step_canvas(&ctx, &mut canvas, &mut first, 0., vec![]);
    canvas.focus_node(&first, node, 1.5, None);
    canvas.focus_node(&second, other, 2., None);
    let response = step_canvas(&ctx, &mut canvas, &mut second, 0.1, vec![]);
    assert_eq!(viewport_changes(&response), [canvas.engine.viewport()]);
}
