use super::*;
use jellyflow_egui::CanvasTheme;

#[test]
fn built_in_pill_measures_knocks_out_and_publishes_expanded_click_and_drag_hits() {
    for (enabled, knockout) in [(true, true), (true, false), (false, false)] {
        let (mut store, _, edge) = scene(EdgeLabelPlacement::along_path(0.5));
        let ctx = egui::Context::default();
        let mut canvas = FlowCanvasState::default();
        assert!(canvas.appearance.default_edge_labels);
        canvas.appearance.default_edge_labels = enabled;
        canvas.appearance.chrome.edge_label_font_size = 14.;
        canvas.appearance.chrome.edge_label_corner_radius = 5.;
        canvas.appearance.chrome.edge_label_padding_x = 11.;
        canvas.appearance.chrome.edge_label_padding_y = 4.;
        canvas.appearance.min_hit_sizes.edge_label = ViewSize::new(144., 48.);
        let colors = canvas.appearance.theme.labels;
        let mut calls = 0;
        let out = run_frame(&ctx, raw_frame(0., vec![]), |ui| {
            let mut style = |_: &GraphStore, t: jellyflow::EdgeStyleTarget| {
                calls += 1;
                assert_eq!(t.authored_edge(), Some(edge));
                let style = EdgeStyle::default()
                    .with_color(Color32::RED)
                    .with_target_marker(EdgeMarkerKind::None);
                if knockout {
                    style
                } else {
                    style.without_label_knockout()
                }
            };
            canvas.show(
                ui,
                &mut store,
                &mut FlowCanvasCallbacks::new(&mut card).with_edge_style_resolver(&mut style),
            );
        });
        assert_eq!(calls, 1);
        let text = out.shapes.iter().find_map(|s| match &s.shape {
            Shape::Text(t) if t.galley.text() == "connection" => Some(t),
            _ => None,
        });
        let pill = out.shapes.iter().find_map(|s| match &s.shape {
            Shape::Rect(r) if r.fill == colors.background && r.stroke.color == colors.border => {
                Some(r)
            }
            _ => None,
        });
        let hit = canvas.engine.edge_label_bounds_at(edge, 0);
        let runs: Vec<_> = out
            .shapes
            .iter()
            .filter_map(|s| {
                if let Shape::Vec(v) = &s.shape {
                    Some(v)
                } else {
                    None
                }
            })
            .flatten()
            .filter_map(|s| {
                if let Shape::Mesh(m) = s {
                    Some(crate::support::mesh_runs(m))
                } else {
                    None
                }
            })
            .flatten()
            .collect();
        if !enabled {
            assert!(pill.is_none() && hit.is_none() && text.is_none());
            assert_eq!(runs.len(), 1);
            assert!(runs[0].calc_bounds().contains(pos2(240., 150.)));
            continue;
        }
        let pill = pill.unwrap();
        assert_eq!(pill.corner_radius.nw, 5);
        let rect = pill.rect;
        assert!((rect.size() - text.unwrap().galley.size() - vec2(22., 8.)).length() < 0.01);
        if !knockout {
            assert_eq!(runs.len(), 1);
            assert!(runs[0].calc_bounds().contains(rect.center()));
            assert!(hit.is_some());
            continue;
        }
        assert_eq!(runs.len(), 2);
        assert!(
            runs[0].calc_bounds().right() <= rect.left()
                && runs[1].calc_bounds().left() >= rect.right()
        );
        let hit = canvas.view_rect_to_screen(hit.unwrap()).unwrap();
        assert_eq!(hit.size(), vec2(144., 48.));
        let p = hit.left_center() + vec2(2., 0.);
        assert!(!rect.contains(p));
        let response = step_canvas(
            &ctx,
            &mut canvas,
            &mut store,
            0.1,
            vec![Event::PointerMoved(p), button(p, true), button(p, false)],
        );
        assert_eq!(response.clicked_edge_label(), Some((edge, 0)));
        let p = canvas
            .view_rect_to_screen(canvas.engine.edge_label_bounds_at(edge, 0).unwrap())
            .unwrap()
            .center();
        step_canvas(
            &ctx,
            &mut canvas,
            &mut store,
            0.6,
            vec![Event::PointerMoved(p), button(p, true)],
        );
        step_canvas(
            &ctx,
            &mut canvas,
            &mut store,
            0.7,
            vec![Event::PointerMoved(p + vec2(16., 31.))],
        );
        let drag = canvas
            .engine
            .presentation(&store)
            .dragging_edge_label
            .unwrap();
        assert_eq!((drag.edge, drag.label_index), (edge, 0));
    }
}

#[test]
fn external_ghost_uses_native_surface_and_semantic_feedback_in_both_polarities() {
    assert_eq!(CanvasTheme::default(), CanvasTheme::dark());
    for theme in [CanvasTheme::light(), CanvasTheme::dark()] {
        assert_ne!(theme.drop.merge_stroke, theme.edges.invalid);
        assert_ne!(
            theme.interaction.lasso_stroke,
            theme.interaction.marquee_stroke
        );
        let mut canvas = FlowCanvasState::default();
        canvas.appearance.theme = theme.clone();
        let mut store = GraphStore::default();
        let ctx = egui::Context::default();
        step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
        canvas.begin_external_drag(jellyflow_egui::ExternalDragPayload::new("card", "Topic"));
        let p = pos2(100., 100.);
        let out = run_frame(
            &ctx,
            raw_frame(0.1, vec![button(p, true), Event::PointerMoved(p)]),
            |ui| {
                canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut card));
            },
        );
        assert!(out.shapes.iter().any(|s|matches!(&s.shape,Shape::Rect(r) if r.fill==theme.drop.external_fill && r.stroke.color==theme.drop.external_stroke)));
    }
}

#[test]
fn hull_styles_are_opt_in_and_the_per_container_callback_takes_precedence() {
    let ctx = egui::Context::default();
    let mut graph = Graph::new();
    let group = graph.add_node(
        Node::container_frame(
            "Group",
            CanvasRect::new(CanvasPoint::new(40., 60.), CanvasSize::new(300., 200.)),
            (),
        )
        .with_z_index(-1),
    );
    graph.add_node(
        Node::new("Member", CanvasPoint::new(100., 100.), ())
            .with_fixed_size(CanvasSize::new(120., 64.))
            .with_container(group),
    );
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default();
    canvas.engine.sync(&store);
    assert!(canvas.set_container_hull(group, Some(jellyflow::HullOptions::new(16., 8.))));
    let solid = jellyflow::ContainerHullStyle {
        fill: Some(Color32::GOLD),
        stroke: Some(Color32::BLUE),
        stroke_width: 2.,
        dash: None,
    };
    for mode in 0..5 {
        if mode == 1 {
            canvas.appearance.hull_style = Some(solid);
        }
        let mut calls = 0;
        let out = run_frame(&ctx, raw_frame(mode as f64, vec![]), |ui| {
            let mut draw = |ui: &mut egui::Ui, g: &GraphStore, n: &mut NodeRenderContext<'_>| {
                card(ui, g, n);
                if n.id() == group {
                    ui.painter().rect_filled(n.rect, 0, Color32::GREEN);
                }
            };
            let mut style = |_: &GraphStore, id| {
                calls += 1;
                assert_eq!(id, group);
                match mode {
                    2 => jellyflow::ContainerHullOverride::Style(jellyflow::ContainerHullStyle {
                        dash: Some([6., 4.]),
                        ..solid
                    }),
                    3 => jellyflow::ContainerHullOverride::Hide,
                    _ => jellyflow::ContainerHullOverride::Inherit,
                }
            };
            let mut layer =
                |p: &egui::Painter, _: &GraphStore, c: &jellyflow_egui::CanvasPaintContext| {
                    if c.layer == jellyflow::CanvasPaintLayer::BehindBackdrop {
                        p.rect_filled(c.rect, 0, Color32::MAGENTA);
                    }
                };
            let mut cb = FlowCanvasCallbacks::new(&mut draw);
            cb.paint_layer = Some(&mut layer);
            if mode >= 2 {
                cb.hull_style = Some(&mut style);
            }
            canvas.show(ui, &mut store, &mut cb);
        });
        assert_eq!(calls, usize::from(mode >= 2));
        // The adapter batches same-clip backdrop art into the reserved slot.
        let shapes: Vec<_> = out
            .shapes
            .iter()
            .flat_map(|s| match &s.shape {
                Shape::Vec(batch) => batch.as_slice(),
                shape => std::slice::from_ref(shape),
            })
            .collect();
        let fill = shapes.iter().position(
            |s| matches!(s,Shape::Mesh(m) if m.vertices.iter().any(|v| v.color == Color32::GOLD)),
        );
        let card = shapes
            .iter()
            .position(|s| matches!(s,Shape::Rect(r) if r.fill==Color32::GREEN))
            .unwrap();
        let strokes = shapes
            .iter()
            .filter(|s| match s {
                Shape::Path(path) => {
                    path.stroke == egui::epaint::PathStroke::new(2., Color32::BLUE)
                }
                Shape::LineSegment { stroke, .. } => stroke.color == Color32::BLUE,
                _ => false,
            })
            .count();
        if matches!(mode, 1 | 2 | 4) {
            let behind = shapes
                .iter()
                .position(|s| matches!(s, Shape::Rect(r) if r.fill == Color32::MAGENTA))
                .unwrap();
            assert!(behind < fill.unwrap() && fill.unwrap() < card);
            if mode != 2 {
                assert_eq!(strokes, 1);
            } else {
                assert!(strokes > 8);
            }
        } else {
            assert!(fill.is_none());
            assert_eq!(strokes, 0);
        }
    }
}

#[test]
fn single_indicator_measures_count_and_padding_before_publishing_hits() {
    let mut graph = Graph::new();
    let far = graph.add_node(
        Node::new("Far", CanvasPoint::new(1400., 170.), ())
            .with_fixed_size(CanvasSize::new(50., 40.)),
    );
    let mut store = GraphStore::new(graph);
    let ctx = egui::Context::default();
    let mut canvas = FlowCanvasState::default();
    canvas.set_offscreen_indicator_policy(jellyflow::OffscreenIndicatorPolicy::standard());
    for show in [false, true] {
        canvas.appearance.indicator_style = jellyflow::OffscreenIndicatorStyle {
            show_single_count: show,
            corner_radius_px: 4.,
            font_size_px: 16.,
            padding_x_px: 17.,
            padding_y_px: 5.,
            min_height_px: 36.,
        };
        let out = run_frame(&ctx, raw_frame(if show { 0.1 } else { 0. }, vec![]), |ui| {
            canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut card));
        });
        let rect = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Rect(r) if r.corner_radius.nw == 4 && r.rect.height() == 36. => Some(r.rect),
                _ => None,
            })
            .unwrap();
        assert_eq!(
            canvas.pick_detail(&store, rect.center()).unwrap().part,
            CanvasPart::OffscreenIndicator {
                representative: far
            }
        );
        assert_eq!(
            out.shapes
                .iter()
                .any(|s| matches!(&s.shape,Shape::Text(t) if t.galley.text()=="1")),
            show
        );
        assert_eq!(rect.width() > 44., show);
    }
}
