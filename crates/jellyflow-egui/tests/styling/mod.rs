use super::*;
use egui::Stroke;
use jellyflow::{
    CanvasRect, EdgeId, EdgeLabelPlacement, EdgeMarkerKind, NodeId, ViewRect, ViewSize,
};
use jellyflow_egui::{
    CanvasPaintContext, CanvasPaintLayer, EdgeLabelContext, RevealOptions, RevealPlan,
    RevealRestore, RevealTarget, RevealZoomPolicy,
};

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
            .with_minimap_min_viewport(Vec2::ZERO),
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
    let out = render(0.2);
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
    assert_eq!(ring.center, pos2(140., 150.));
    assert_eq!(ring.radius, 7.6);
    assert_eq!(ring.fill, bg);
    assert_eq!(ring.stroke, Stroke::new(3.2, Color32::RED));
    assert_eq!(
        diamond.points,
        [
            pos2(340., 150.),
            pos2(322., 158.),
            pos2(308., 150.),
            pos2(322., 142.)
        ]
    );
    assert_eq!(diamond.fill, bg);
    assert_eq!(
        diamond.stroke,
        egui::epaint::PathStroke::new(3., Color32::BLUE)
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
            .zip([140., 340.])
        {
            let Shape::LineSegment { points, stroke } = shape else {
                panic!("missing bar")
            };
            assert_eq!(*stroke, Stroke::new(3.6, color));
            assert_eq!(points[0].x, x);
            assert_eq!(points[1].x, x);
            assert!((points[0].distance(points[1]) - 20.8).abs() < 0.001);
        }
    }
    canvas.set_emphasis_mode(EmphasisMode::custom_nodes([left]));
    let shapes = draw(&mut canvas, 0.4, style);
    let [.., Shape::Circle(ring), Shape::Path(diamond)] = shapes.as_slice() else {
        panic!("missing dimmed markers")
    };
    assert_eq!(ring.stroke.color, Color32::RED.gamma_multiply(0.5));
    assert_eq!(
        diamond.stroke,
        egui::epaint::PathStroke::new(3., Color32::BLUE.gamma_multiply(0.5))
    );
    assert_eq!((ring.fill, diamond.fill), (bg, bg));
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
    assert!(plan.pan_delta_view.x < -1000.);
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
