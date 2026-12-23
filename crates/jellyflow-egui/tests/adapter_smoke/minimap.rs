use super::support::{color_bounds, mesh_with_color, wire_index};
use egui::{Color32, Event, Modifiers, PointerButton, Pos2, Rect, Sense, Shape, pos2, vec2};
use jellyflow::{
    CanvasPoint, CanvasSize, Edge, EdgeRoute, EmphasisMode, Graph, GraphStore, HitTarget, Node,
    ViewPoint,
};
use jellyflow_egui::{
    CanvasAppearance, EdgeStyle, FlowCanvasCallbacks, FlowCanvasState, MiniMapPlacement,
    NodeRenderContext,
};

use super::support::{
    assert_point, button, card, hit, raw_frame, run_frame, step_canvas, store_with_graph_clipboard,
    viewport_changes,
};

#[test]
fn minimap_paint_keeps_the_projection_frozen_through_the_drag() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(
        Node::new("near", CanvasPoint::new(100.0, 110.0), ())
            .with_fixed_size(CanvasSize::new(140.0, 80.0)),
    );
    graph.add_node(
        Node::new("far", CanvasPoint::new(1_900.0, 700.0), ())
            .with_fixed_size(CanvasSize::new(140.0, 80.0)),
    );
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default()
        .with_appearance(CanvasAppearance::default().with_minimap(MiniMapPlacement::TopLeft));
    let egui = egui::Context::default();
    let mut step = |time, events| {
        let output = run_frame(&egui, raw_frame(time, events), |ui| {
            let mut style = |_: &GraphStore, item: jellyflow_egui::MiniMapNodeTarget| {
                if item.node == a {
                    jellyflow_egui::MiniMapNodeStyle::default().with_fill(Color32::MAGENTA)
                } else {
                    jellyflow_egui::MiniMapNodeStyle::default()
                }
            };
            let mut render_card = card;
            let mut cb = FlowCanvasCallbacks::new(&mut render_card);
            cb.minimap_style = Some(&mut style);
            canvas.show(ui, &mut store, &mut cb);
        });
        let reported = color_bounds(mesh_with_color(&output, Color32::MAGENTA), Color32::MAGENTA);
        (reported, canvas.engine.viewport().pan)
    };
    let (original, initial_pan) = step(0.0, Vec::new());
    assert!(original.left() < 160.0 && original.top() < 100.0);
    let assert_frozen = |rect: Rect| {
        assert!(rect.min.distance(original.min) < 0.01);
        assert!(rect.max.distance(original.max) < 0.01);
    };
    let click = pos2(60.0, 55.0);
    assert_frozen(step(0.1, vec![Event::PointerMoved(click), button(click, true)]).0);
    let end = pos2(153.0, 55.0);
    let (during_drag, pan) = step(0.2, vec![Event::PointerMoved(end)]);
    assert_frozen(during_drag);
    assert_ne!(pan, initial_pan);
    let (after_drag, final_pan) = step(0.3, vec![button(end, false)]);
    assert!(after_drag.min.distance(original.min) > 0.5);
    assert_eq!(final_pan, pan);
}

#[test]
fn center_on_and_minimap_click_center_target_world_point() {
    let mut graph: Graph = Graph::new();
    let _near = graph.add_node(
        Node::new("n", CanvasPoint::new(0.0, 0.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 60.0)),
    );
    let _far = graph.add_node(
        Node::new("n", CanvasPoint::new(2000.0, 1200.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 60.0)),
    );
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default().with_appearance(
        CanvasAppearance::default()
            .with_minimap(jellyflow_egui::MiniMapPlacement::BottomRight)
            .with_minimap_style(
                jellyflow_egui::MiniMapStyle::egui_defaults()
                    .with_size(jellyflow::ViewSize::new(160.0, 100.0)),
            ),
    );
    let egui = egui::Context::default();
    let mut draw = |ui: &mut egui::Ui, _: &GraphStore, ctx: &mut NodeRenderContext<'_>| {
        ui.allocate_exact_size(vec2(100.0, 60.0) * ctx.zoom, Sense::hover());
    };

    let _ = run_frame(&egui, raw_frame(0.0, Vec::new()), |ui| {
        let mut cb = FlowCanvasCallbacks::new(&mut draw);
        canvas.show(ui, &mut store, &mut cb);
    });

    // `center_on` places the target world coordinate exactly at the viewport center (320, 240).
    let target = CanvasPoint::new(2050.0, 1230.0);
    assert!(canvas.center_on(target, 1.0, None));
    let screen = canvas
        .engine
        .viewport()
        .screen_point_for_canvas(target)
        .unwrap();
    assert!(
        (screen.x - 320.0).abs() < 0.5 && (screen.y - 240.0).abs() < 0.5,
        "center_on should place {target:?} at viewport center (320, 240), got {screen:?}"
    );

    // Clicking the bottom-right corner of the minimap (near `_far` at (2000, 1200)) must pan
    // to positive world coordinates near `_far`, NOT inverted negative space.
    let mm_click = pos2(640.0 - 16.0 - 20.0, 480.0 - 16.0 - 18.0);
    let _ = run_frame(
        &egui,
        raw_frame(
            0.05,
            vec![
                Event::PointerMoved(mm_click),
                Event::PointerButton {
                    pos: mm_click,
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
                Event::PointerButton {
                    pos: mm_click,
                    button: PointerButton::Primary,
                    pressed: false,
                    modifiers: Modifiers::NONE,
                },
            ],
        ),
        |ui| {
            let mut cb = FlowCanvasCallbacks::new(&mut draw);
            canvas.show(ui, &mut store, &mut cb);
        },
    );
    let center_world = canvas
        .engine
        .viewport()
        .canvas_point_at_screen(jellyflow::ViewPoint::new(320.0, 240.0))
        .unwrap();
    assert!(
        center_world.x > 1200.0 && center_world.y > 700.0,
        "clicking near far-right node on minimap must center in positive far world space, got {center_world:?}"
    );
}

#[test]
fn minimap_hit_uses_the_current_viewport_size_and_placement() {
    let ctx = egui::Context::default();
    let mut store = store_with_graph_clipboard();
    let mut canvas = FlowCanvasState::default().with_appearance(
        CanvasAppearance::default()
            .with_minimap(MiniMapPlacement::BottomRight)
            .with_minimap_style(
                jellyflow_egui::MiniMapStyle::egui_defaults()
                    .with_size(jellyflow::ViewSize::new(160.0, 100.0))
                    .with_min_viewport(jellyflow::ViewSize::new(560.0, 300.0)),
            ),
    );
    let mut step = |canvas: &mut FlowCanvasState, time, width, click: Option<Pos2>| {
        let events = click.map_or_else(Vec::new, |pos| {
            vec![
                Event::PointerMoved(pos),
                button(pos, true),
                button(pos, false),
            ]
        });
        let mut raw = raw_frame(time, events);
        raw.screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 480.0)));
        run_frame(&ctx, raw, |ui| {
            canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut card));
        });
        canvas.engine.viewport()
    };
    let initial = step(&mut canvas, 0.0, 640.0, None);
    assert_eq!(
        step(&mut canvas, 0.2, 500.0, Some(pos2(490.0, 420.0))),
        initial
    );

    let top_left = pos2(35.0, 45.0);
    canvas.appearance.minimap = MiniMapPlacement::TopLeft;
    let after_left_click = step(&mut canvas, 0.4, 640.0, Some(top_left));
    assert_ne!(after_left_click.pan, initial.pan);

    canvas.appearance.minimap = MiniMapPlacement::TopRight;
    assert_eq!(
        step(&mut canvas, 0.6, 640.0, Some(top_left)),
        after_left_click
    );
    assert_ne!(
        step(&mut canvas, 0.8, 640.0, Some(pos2(600.0, 45.0))).pan,
        after_left_click.pan
    );
}

#[test]
fn styled_minimap_matches_all_corners_and_frozen_custom_padding() {
    use jellyflow::{MiniMapProjection, ViewInsets, ViewRect, ViewSize};
    use jellyflow_egui::{CanvasTheme, MiniMapNodeStyle};
    let mut graph = Graph::new();
    let a = graph.add_node(
        Node::new("near", CanvasPoint::new(40.0, 80.0), ())
            .with_fixed_size(CanvasSize::new(120.0, 80.0)),
    );
    let b = graph.add_node(
        Node::new("far", CanvasPoint::new(820.0, 300.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 60.0)),
    );
    graph.add_edge(Edge::between_nodes(a, b));
    let mut store = GraphStore::new(graph);
    let ctx = egui::Context::default();
    let style = CanvasTheme::floating_minimap_dark()
        .with_insets(ViewInsets::new(13.0, 29.0, 37.0, 41.0))
        .with_size(ViewSize::new(180.0, 120.0))
        .with_min_viewport(ViewSize::new(300.0, 200.0))
        .with_inner_padding_px(24.0)
        .with_top_rim(Color32::RED)
        .with_show_edges(true)
        .with_edge_width(2.5);
    let mut canvas = FlowCanvasState::default()
        .with_appearance(CanvasAppearance::default().with_minimap_style(style));
    canvas.appearance.minimap_options.show_edges = false;
    let offset = vec2(30.0, 20.0);
    let size = ViewSize::new(600.0, 440.0);
    let draw = |canvas: &mut FlowCanvasState, store: &mut GraphStore, time, events| {
        run_frame(&ctx, raw_frame(time, events), |ui| {
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_size(
                offset.to_pos2(),
                vec2(size.width, size.height),
            )));
            let mut resolve =
                |_: &GraphStore, _| MiniMapNodeStyle::default().with_accent_bar(Color32::MAGENTA);
            let mut render = card;
            let mut cb = FlowCanvasCallbacks::new(&mut render);
            cb.minimap_style = Some(&mut resolve);
            canvas.show(&mut child, store, &mut cb);
        })
    };
    assert_eq!(canvas.minimap_bounds(), None);
    for (i, (placement, x, y)) in [
        (MiniMapPlacement::TopLeft, 41.0, 13.0),
        (MiniMapPlacement::TopRight, 391.0, 13.0),
        (MiniMapPlacement::BottomRight, 391.0, 283.0),
        (MiniMapPlacement::BottomLeft, 41.0, 283.0),
    ]
    .into_iter()
    .enumerate()
    {
        canvas.appearance.minimap = placement;
        let out = draw(&mut canvas, &mut store, i as f64 * 0.01, vec![]);
        let rect = ViewRect::new(ViewPoint::new(x, y), ViewSize::new(180.0, 120.0));
        assert_eq!(canvas.minimap_bounds(), Some(rect));
        assert_eq!(
            canvas.minimap_screen_rect(),
            Some(Rect::from_min_size(pos2(x, y) + offset, vec2(180.0, 120.0)))
        );
        assert_eq!(
            hit(&canvas, &store, pos2(x + 1.0, y + 1.0)),
            HitTarget::MiniMap
        );
        assert!(out.shapes.iter().any(|s| matches!(&s.shape, Shape::Rect(r) if r.fill == style.shadow.unwrap().color && r.blur_width > 0.0)));
        assert!(out.shapes.iter().any(|s| matches!(&s.shape, Shape::LineSegment {stroke, ..} if stroke.color == Color32::RED && stroke.width == 1.0)));
        let mesh = mesh_with_color(&out, Color32::MAGENTA);
        wire_index(mesh, canvas.appearance.theme.flow.gamma_multiply(0.45), 2.5);
        assert!(super::support::mesh_runs(mesh).iter().any(|run| {
            if !run.vertices.iter().any(|v| v.color == Color32::MAGENTA) {
                return false;
            }
            let rect = color_bounds(run, Color32::MAGENTA).expand(0.5);
            rect.height() <= 2.0 && rect.width() > rect.height()
        }));
    }
    let world = MiniMapProjection::world_bounds(
        &store,
        canvas.engine.view(),
        &canvas.engine.presentation(&store),
        size,
    )
    .unwrap();
    let frozen = canvas.minimap_bounds().unwrap();
    let map = MiniMapProjection::build(world, frozen, 24.0).unwrap();
    let screen = |world| {
        let p = map.canvas_to_minimap(world);
        pos2(p.x, p.y) + offset
    };
    let start = CanvasPoint::new(870.0, 330.0);
    let end = CanvasPoint::new(100.0, 120.0);
    let center = |canvas: &FlowCanvasState| {
        let p = canvas
            .engine
            .viewport()
            .canvas_point_at_screen(ViewPoint::new(300.0, 220.0))
            .unwrap();
        pos2(p.x, p.y)
    };
    draw(
        &mut canvas,
        &mut store,
        0.1,
        vec![
            Event::PointerMoved(screen(start)),
            button(screen(start), true),
        ],
    );
    assert_point(center(&canvas), pos2(start.x, start.y));
    canvas.appearance.minimap_style = style.with_inner_padding_px(2.0);
    canvas.appearance.minimap = MiniMapPlacement::TopRight;
    draw(
        &mut canvas,
        &mut store,
        0.2,
        vec![Event::PointerMoved(screen(end))],
    );
    assert_eq!(canvas.minimap_bounds(), Some(frozen));
    assert_point(center(&canvas), pos2(end.x, end.y));
    draw(
        &mut canvas,
        &mut store,
        0.3,
        vec![button(screen(end), false)],
    );
    assert_point(center(&canvas), pos2(end.x, end.y));
    canvas.appearance.minimap_style = style.with_min_viewport(ViewSize::new(800.0, 800.0));
    draw(&mut canvas, &mut store, 0.4, vec![]);
    assert_eq!(canvas.minimap_screen_rect(), None);
}

#[test]
fn minimap_override_preserves_scene_and_clicks_once_at_custom_padding() {
    use jellyflow::{CanvasProfile, MiniMapProjection, ViewInsets, ViewSize};
    use jellyflow_egui::MiniMapStyle;
    let mut profile = CanvasProfile::default();
    let insets = ViewInsets::new(27.0, 33.0, 47.0, 55.0);
    profile.scene.minimap_insets = Some(insets);
    profile.scene.minimap_min_viewport = ViewSize::new(650.0, 200.0);
    let style = MiniMapStyle::egui_defaults()
        .with_inner_padding_px(21.0)
        .with_size(ViewSize::new(182.0, 121.0));
    let mut canvas = FlowCanvasState::new(profile).with_appearance(
        CanvasAppearance::default()
            .with_minimap(MiniMapPlacement::TopLeft)
            .with_minimap_style(style),
    );
    let ctx = egui::Context::default();
    let mut store = store_with_graph_clipboard();
    step_canvas(&ctx, &mut canvas, &mut store, 0.0, vec![]);
    assert_eq!(canvas.minimap_bounds(), None);
    let style = style.with_min_viewport(ViewSize::default());
    canvas.appearance.minimap_style = style.with_insets(ViewInsets::all(10.0));
    step_canvas(&ctx, &mut canvas, &mut store, 0.1, vec![]);
    assert_eq!(
        canvas.minimap_bounds().unwrap().origin,
        ViewPoint::new(10.0, 10.0)
    );
    canvas.appearance.minimap_style = style;
    step_canvas(&ctx, &mut canvas, &mut store, 0.2, vec![]);
    let panel = canvas.minimap_bounds().unwrap();
    assert_eq!(panel.origin, ViewPoint::new(55.0, 27.0));
    assert_eq!(panel.size, ViewSize::new(182.0, 121.0));
    let size = ViewSize::new(640.0, 480.0);
    let world = MiniMapProjection::world_bounds(
        &store,
        canvas.engine.view(),
        &canvas.engine.presentation(&store),
        size,
    )
    .unwrap();
    let map = MiniMapProjection::build(world, panel, 21.0).unwrap();
    let pos = pos2(56.0, 28.0);
    let mut expected = canvas.engine.viewport();
    expected.pan = map.viewport_pan_for_center(
        map.minimap_to_canvas(ViewPoint::new(pos.x, pos.y)),
        expected,
        size,
    );
    let response = step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.3,
        vec![
            Event::PointerMoved(pos),
            button(pos, true),
            button(pos, false),
        ],
    );
    assert_eq!(viewport_changes(&response), [expected]);
    assert_eq!(canvas.engine.viewport(), expected);
    canvas.appearance.minimap = MiniMapPlacement::Hidden;
    step_canvas(&ctx, &mut canvas, &mut store, 0.4, vec![]);
    assert_eq!(canvas.engine.minimap_panel_rect(), None);
    assert_eq!(canvas.engine.profile().scene.minimap_insets, Some(insets));
    assert_eq!(
        canvas.engine.profile().scene.minimap_min_viewport,
        profile.scene.minimap_min_viewport
    );
}

#[test]
fn invalid_opacity_and_corner_radius_keep_dimmed_minimap_strips_inside_nodes() {
    use jellyflow_egui::{
        BackgroundPattern, CanvasBackground, CanvasChromeStyle, CanvasTheme, MiniMapNodeStyle,
    };
    let [fill, bar] = [Color32::YELLOW, Color32::MAGENTA];
    let mut graph = Graph::new();
    let [left, right] = [40.0, 320.0].map(|x| {
        graph.add_node(
            Node::new("node", CanvasPoint::new(x, 100.0), ())
                .with_fixed_size(CanvasSize::new(160.0, 100.0)),
        )
    });
    graph.add_edge(Edge::between_nodes(left, right).with_route(EdgeRoute::Straight));
    let mut store = GraphStore::new(graph);
    let ctx = egui::Context::default();
    let mut canvas = FlowCanvasState::default();
    canvas.appearance.minimap = MiniMapPlacement::BottomRight;
    step_canvas(&ctx, &mut canvas, &mut store, 0.0, vec![]);
    canvas.set_emphasis_mode(EmphasisMode::custom_nodes([left]));
    for i in 1..=12 {
        step_canvas(&ctx, &mut canvas, &mut store, i as f64 * 0.1, vec![]);
    }
    let defaults = CanvasChromeStyle::egui_defaults();
    for (invalid, radius) in [
        (f32::NAN, -4.0),
        (f32::INFINITY, f32::NAN),
        (f32::NEG_INFINITY, f32::INFINITY),
    ] {
        canvas.appearance.minimap_style.node_corner_radius = radius;
        canvas.appearance.chrome = defaults
            .with_dimmed_edge_opacity(invalid)
            .with_dimmed_minimap_opacity(invalid);
        canvas.appearance.background = Some(
            CanvasBackground::new(BackgroundPattern::None)
                .with_vignette(CanvasTheme::subtle_vignette_dark().with_strength(invalid)),
        );
        let out = run_frame(&ctx, raw_frame(1.3, vec![]), |ui| {
            let mut render = card;
            let mut cb = FlowCanvasCallbacks::new(&mut render);
            let mut style = |_: &GraphStore, _| {
                MiniMapNodeStyle::default()
                    .with_fill(fill)
                    .with_border(Color32::RED)
                    .with_accent_bar(bar)
            };
            cb.minimap_style = Some(&mut style);
            let mut edge = |_: &GraphStore, _| EdgeStyle::default().with_color(Color32::GREEN);
            cb.edge_style = Some(&mut edge);
            canvas.show(ui, &mut store, &mut cb);
        });
        assert!(
            out.shapes
                .iter()
                .filter(|s| matches!(s.shape, Shape::Mesh(_)))
                .count()
                == 1,
            "invalid vignette must be disabled"
        );
        let expected = Color32::GREEN.gamma_multiply(defaults.dimmed_edge_opacity);
        assert!(out.shapes.iter().any(|s| match &s.shape {
            Shape::Vec(v) => matches!(
                v.first(),
                Some(Shape::Mesh(mesh)) if mesh.vertices.iter().any(|v| v.color == expected)
            ),
            _ => false,
        }));
        let mesh = mesh_with_color(&out, fill);
        for opacity in [1.0, defaults.dimmed_minimap_opacity] {
            // Reconstruct the outside of the 1pt inside stroke and the AA edge.
            let node = color_bounds(mesh, fill.gamma_multiply(opacity)).expand(1.5);
            let strip = color_bounds(mesh, bar.gamma_multiply(opacity)).expand(0.5);
            assert!(node.contains_rect(strip), "{node:?} {strip:?}");
            assert_eq!(strip.width(), node.width());
            assert_eq!(strip.top(), node.top() + 1.0);
            assert_eq!(strip.height(), 2.0);
        }
    }
}

#[test]
fn minimap_paints_clamped_two_pixel_viewport_lens_on_large_zoomed_in_graph() {
    use jellyflow::{CanvasRect, ViewSize};
    use jellyflow_egui::{GridStyle, MiniMapStyle};

    let mut graph: Graph = Graph::new();
    graph.add_node(
        Node::new("origin", CanvasPoint::new(0.0, 0.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 60.0)),
    );
    graph.add_node(
        Node::new("far", CanvasPoint::new(100_000.0, 100_000.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 60.0)),
    );
    let mut store = GraphStore::new(graph);
    let ctx = egui::Context::default();
    let mut canvas = FlowCanvasState::default().with_appearance(
        CanvasAppearance::default()
            .with_grid(GridStyle::None)
            .with_minimap(MiniMapPlacement::BottomRight)
            .with_minimap_style(
                MiniMapStyle::egui_defaults()
                    .with_size(ViewSize::new(160.0, 100.0))
                    .with_viewport_corner_radius(4.0)
                    .with_viewport_border_width(2.0),
            ),
    );

    step_canvas(&ctx, &mut canvas, &mut store, 0.0, vec![]);
    assert!(canvas.center_on(CanvasPoint::new(50_000.0, 50_000.0), 4.0, None));

    let mut projected_lens = None;
    let out = run_frame(&ctx, raw_frame(0.1, vec![]), |ui| {
        let mut render = card;
        let viewport = canvas.engine.viewport();
        let visible = CanvasRect::new(
            viewport
                .canvas_point_at_screen(ViewPoint::new(0.0, 0.0))
                .unwrap(),
            CanvasSize::new(640.0 / viewport.zoom, 480.0 / viewport.zoom),
        );
        let mut callbacks = FlowCanvasCallbacks::new(&mut render).on_paint_minimap_overlay(
            |_: &egui::Painter, _: &GraphStore, map: &jellyflow_egui::MiniMapPaintContext| {
                projected_lens = Some(map.projection.canvas_rect_to_minimap(visible));
            },
        );
        canvas.show(ui, &mut store, &mut callbacks);
    });

    let projected = projected_lens.expect("minimap overlay should inspect projection");
    assert!((projected.size.width - 2.0).abs() < 1e-4, "{projected:?}");
    assert!((projected.size.height - 2.0).abs() < 1e-4, "{projected:?}");

    let panel_rect = canvas.minimap_screen_rect().expect("visible minimap");
    let lens_fill = canvas.appearance.theme.accent.gamma_multiply(0.10);
    let lens_stroke = canvas.appearance.theme.accent;
    let lens = out
        .shapes
        .iter()
        .find_map(|entry| match &entry.shape {
            Shape::Rect(rect)
                if rect.fill == lens_fill
                    && rect.stroke.color == lens_stroke
                    && panel_rect.contains_rect(rect.rect) =>
            {
                Some(rect)
            }
            _ => None,
        })
        .expect("2.0 px clamped minimap viewport lens must still be painted");
    assert!((lens.rect.width() - 2.0).abs() < 1e-4, "{:?}", lens.rect);
    assert!((lens.rect.height() - 2.0).abs() < 1e-4, "{:?}", lens.rect);
    assert!(lens.stroke.width > 0.0 && lens.stroke.width <= 1.0);
}

#[test]
fn deferred_minimap_panel_change_applies_on_drag_release_frame() {
    use jellyflow::{ViewInsets, ViewRect, ViewSize};
    use jellyflow_egui::MiniMapStyle;

    let mut graph: Graph = Graph::new();
    graph.add_node(
        Node::new("near", CanvasPoint::new(40.0, 80.0), ())
            .with_fixed_size(CanvasSize::new(120.0, 80.0)),
    );
    graph.add_node(
        Node::new("far", CanvasPoint::new(1_200.0, 600.0), ())
            .with_fixed_size(CanvasSize::new(120.0, 80.0)),
    );
    let mut store = GraphStore::new(graph);
    let ctx = egui::Context::default();
    let initial_style = MiniMapStyle::egui_defaults()
        .with_size(ViewSize::new(160.0, 100.0))
        .with_insets(ViewInsets::all(16.0))
        .with_inner_padding_px(12.0);
    let mut canvas = FlowCanvasState::default().with_appearance(
        CanvasAppearance::default()
            .with_minimap(MiniMapPlacement::TopLeft)
            .with_minimap_style(initial_style),
    );

    let initial_panel = ViewRect::new(ViewPoint::new(16.0, 16.0), ViewSize::new(160.0, 100.0));
    step_canvas(&ctx, &mut canvas, &mut store, 0.0, vec![]);
    assert_eq!(canvas.minimap_bounds(), Some(initial_panel));

    let press_pos = pos2(60.0, 55.0);
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.1,
        vec![Event::PointerMoved(press_pos), button(press_pos, true)],
    );
    assert!(canvas.engine.is_minimap_dragging());

    // Mutate placement and panel size mid-drag; core defers the change until release.
    let updated_style = initial_style
        .with_size(ViewSize::new(180.0, 120.0))
        .with_insets(ViewInsets::all(20.0))
        .with_inner_padding_px(4.0);
    let updated_panel = ViewRect::new(
        ViewPoint::new(640.0 - 20.0 - 180.0, 480.0 - 20.0 - 120.0),
        ViewSize::new(180.0, 120.0),
    );
    canvas.appearance.minimap = MiniMapPlacement::BottomRight;
    canvas.appearance.minimap_style = updated_style;

    let drag_pos = pos2(120.0, 55.0);
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.2,
        vec![Event::PointerMoved(drag_pos)],
    );
    assert!(canvas.engine.is_minimap_dragging());
    assert_eq!(canvas.minimap_bounds(), Some(initial_panel));

    // Releasing the minimap drag must flush the deferred panel change on this same frame.
    let release_out = run_frame(&ctx, raw_frame(0.3, vec![button(drag_pos, false)]), |ui| {
        canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut card));
    });
    assert!(!canvas.engine.is_minimap_dragging());
    assert_eq!(canvas.minimap_bounds(), Some(updated_panel));
    assert_eq!(canvas.engine.minimap_panel_rect(), Some(updated_panel));
    let expected_screen = Rect::from_min_size(
        pos2(updated_panel.origin.x, updated_panel.origin.y),
        vec2(updated_panel.size.width, updated_panel.size.height),
    );
    assert!(release_out.shapes.iter().any(|entry| {
        matches!(
            &entry.shape,
            Shape::Rect(rect)
                if rect.rect == expected_screen && rect.fill == canvas.appearance.theme.surface
        )
    }));
}
