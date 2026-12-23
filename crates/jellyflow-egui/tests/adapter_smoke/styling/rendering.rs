use std::cell::Cell;

use super::*;

#[test]
fn edge_lod_simplifies_fades_and_hides_markers_independently() {
    use jellyflow::{CanvasProfile, EdgeLodPolicy, EdgeMarkerKind, EdgeVisualRole};
    let ctx = egui::Context::default();
    let mut graph = Graph::new();
    let [left, right] = [40., 520.].map(|x| {
        graph.add_node(
            Node::new("card", CanvasPoint::new(x, 160.), ())
                .with_fixed_size(CanvasSize::new(80., 60.)),
        )
    });
    let edge = graph.add_edge(
        Edge::between_nodes(left, right)
            .with_route(EdgeRoute::Straight)
            .with_target_marker(EdgeMarkerKind::Circle),
    );
    let mut store = GraphStore::new(graph);
    let mut profile = CanvasProfile::default();
    profile.scene.edge_lod_policy = EdgeLodPolicy::adaptive();
    let mut canvas = FlowCanvasState::new(profile)
        .with_appearance(CanvasAppearance::default().with_grid(GridStyle::None));
    for (time, zoom, selected, simplified, marker, fade) in [
        (0., 0.5, false, false, true, 1.0),
        (0.1, 0.4, false, false, false, 1.0),
        (0.2, 0.3, false, true, false, 1.0),
        (0.3, 0.2, false, true, false, 0.45),
        (0.4, 0.2, true, false, true, 1.0),
    ] {
        let mut selection = Selection::default();
        if selected {
            selection.select_edge(edge, SelectionMode::Replace);
        }
        canvas.engine.set_selection(&store, selection);
        canvas.navigate_to(
            ViewportTransform::new(CanvasPoint::default(), zoom).unwrap(),
            None,
        );
        let out = run_frame(&ctx, raw_frame(time, vec![]), |ui| {
            let mut node = card;
            let mut style = |_: &GraphStore, target: jellyflow_egui::EdgeStyleTarget, role| {
                assert_eq!(target.authored_edge(), Some(edge));
                assert_eq!(
                    role,
                    if selected {
                        EdgeVisualRole::Selected
                    } else {
                        EdgeVisualRole::Default
                    }
                );
                EdgeStyle::default()
                    .with_color(Color32::BLUE)
                    .with_marker_color(Color32::RED)
                    .with_target_marker(EdgeMarkerKind::Circle)
                    .with_opacity(0.7)
                    .with_dash(5., 5.)
                    .with_animated(true)
                    .with_speed(24.)
            };
            let mut callbacks =
                FlowCanvasCallbacks::new(&mut node).with_edge_visual_style_resolver(&mut style);
            assert_eq!(
                canvas.show(ui, &mut store, &mut callbacks).animated,
                !simplified
            );
        });
        let shapes = out
            .shapes
            .iter()
            .find_map(|entry| match &entry.shape {
                Shape::Vec(shapes) if !shapes.is_empty() => Some(shapes),
                _ => None,
            })
            .unwrap();
        let shaft = Color32::BLUE.gamma_multiply(0.7 * fade);
        let marker_color = Color32::RED.gamma_multiply(0.7 * fade);
        assert_eq!(
            shapes
                .iter()
                .any(|s| matches!(s, Shape::Circle(c) if c.fill == marker_color)),
            marker
        );
        if simplified {
            let [Shape::Path(path)] = shapes.as_slice() else {
                panic!("expected one solid LOD stroke");
            };
            assert_eq!(path.points.len(), 2);
            assert_eq!(path.stroke.color, egui::epaint::ColorMode::Solid(shaft));
            assert!(path.points[0].distance(path.points[1]) > 70.);
        } else {
            assert!(shapes.iter().any(
                |s| matches!(s, Shape::Mesh(mesh) if mesh.vertices.iter().any(|v| v.color == shaft))
            ));
        }
    }
}

#[test]
fn behind_backdrop_reads_the_live_hull_and_preserves_both_clips() {
    use CanvasPaintLayer::{AboveBackdrop, AboveForeground, BehindBackdrop};
    let ctx = egui::Context::default();
    let mut graph = Graph::new();
    let frame = graph.add_node(
        Node::container_frame(
            "group",
            CanvasRect::new(CanvasPoint::new(32., 40.), CanvasSize::new(400., 280.)),
            (),
        )
        .with_z_index(-10),
    );
    let member = graph.add_node(
        Node::new("member", CanvasPoint::new(100., 100.), ())
            .with_fixed_size(CanvasSize::new(120., 64.))
            .with_container(frame),
    );
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default()
        .with_appearance(CanvasAppearance::default().with_grid(GridStyle::None));
    canvas.engine.sync(&store);
    assert!(canvas.set_container_hull(frame, Some(jellyflow::HullOptions::new(16., 8.))));
    let draw = |canvas: &mut FlowCanvasState, store: &mut GraphStore, time| {
        let mut anchors = Vec::new();
        let output = run_frame(&ctx, raw_frame(time, vec![]), |ui| {
            let mut node =
                |ui: &mut egui::Ui, source: &GraphStore, n: &mut NodeRenderContext<'_>| {
                    card(ui, source, n);
                    ui.painter().rect_filled(
                        n.rect,
                        6.,
                        if n.id() == frame {
                            Color32::BLUE
                        } else {
                            Color32::GOLD
                        },
                    );
                };
            let mut layer = |p: &egui::Painter, _: &GraphStore, context: &CanvasPaintContext| {
                let hull = context.container_hull(frame).unwrap();
                let anchor = context.canvas_to_screen(hull.top_right_anchor()).unwrap();
                anchors.push((context.layer, anchor));
                let colors = match context.layer {
                    BehindBackdrop => [Color32::RED, Color32::LIGHT_RED],
                    AboveBackdrop => [Color32::GREEN, Color32::LIGHT_GREEN],
                    AboveForeground => return,
                    _ => unreachable!(),
                };
                p.circle_filled(anchor, 7., colors[0]);
                p.with_clip_rect(p.clip_rect().shrink(24.))
                    .circle_filled(anchor, 4., colors[1]);
            };
            let mut callbacks = FlowCanvasCallbacks::new(&mut node);
            canvas.show(ui, store, callbacks.on_paint_layer(&mut layer));
        });
        let [a, b, c] = anchors.as_slice() else {
            panic!("expected three paint layers");
        };
        assert_eq!(
            [a.0, b.0, c.0],
            [BehindBackdrop, AboveBackdrop, AboveForeground]
        );
        assert_eq!(a.1, b.1);
        assert_eq!(a.1, c.1);
        let circle_index = |fill| {
            output
                .shapes
                .iter()
                .position(|s| matches!(s.shape, Shape::Circle(c) if c.fill == fill))
                .unwrap()
        };
        let card_index = |fill| {
            output
                .shapes
                .iter()
                .position(|s| matches!(&s.shape, Shape::Rect(r) if r.fill == fill))
                .unwrap()
        };
        let indices = [
            circle_index(Color32::RED),
            circle_index(Color32::LIGHT_RED),
            card_index(Color32::BLUE),
            circle_index(Color32::GREEN),
            circle_index(Color32::LIGHT_GREEN),
            card_index(Color32::GOLD),
        ];
        assert!(indices.windows(2).all(|i| i[0] < i[1]));
        assert_eq!(
            output.shapes[indices[0]].clip_rect.shrink(24.),
            output.shapes[indices[1]].clip_rect
        );
        assert_eq!(
            output.shapes[indices[3]].clip_rect.shrink(24.),
            output.shapes[indices[4]].clip_rect
        );
        a.1
    };
    let before = draw(&mut canvas, &mut store, 0.);
    canvas.apply_layout_animated(&mut store, |s| {
        s.move_nodes([(member, CanvasPoint::new(240., 150.))])
            .unwrap()
    });
    assert_eq!(draw(&mut canvas, &mut store, 10.), before);
    let live = draw(&mut canvas, &mut store, 10.016);
    assert!(live.x > before.x && live.x < before.x + 140.);
}
use jellyflow::{AlignmentAxis, GraphSource, ViewInsets};
use jellyflow_egui::{
    EdgeHoverActionContext, EdgeStyleTarget, MiniMapNodeStyle, MiniMapNodeTarget,
    MiniMapPaintContext, MiniMapStyle, NodeHoverChromeContext, SelectionOverlayContext,
};

fn canvas_without_minimap() -> FlowCanvasState {
    FlowCanvasState::default().with_appearance(
        CanvasAppearance::default()
            .with_grid(GridStyle::None)
            .with_minimap(MiniMapPlacement::Hidden),
    )
}

#[test]
fn minimap_overlay_projects_extra_bounds_between_the_scene_and_safe_lens() {
    let (mut store, _, _) = scene(EdgeLabelPlacement::Auto);
    let mut canvas = FlowCanvasState::default().with_appearance(
        CanvasAppearance::default()
            .with_grid(GridStyle::None)
            .with_minimap(MiniMapPlacement::BottomRight)
            .with_minimap_style(
                MiniMapStyle::egui_defaults()
                    .with_min_viewport(ViewSize::default())
                    .with_edge_width(2.5),
            ),
    );
    canvas.set_safe_insets(ViewInsets::new(12., 40., 18., 28.));
    let ctx = egui::Context::default();
    run_frame(&ctx, raw_frame(0., vec![]), |ui| {
        canvas.show(
            &mut inset_ui(ui),
            &mut store,
            &mut FlowCanvasCallbacks::new(&mut card),
        );
    });
    let ink = CanvasRect::new(CanvasPoint::new(850., 60.), CanvasSize::new(180., 90.));
    assert!(canvas.set_extra_content_bounds(Some(ink)));
    assert_eq!(canvas.extra_content_bounds(), Some(ink));
    let clip = Rect::from_min_max(pos2(32., 24.), pos2(612., 444.));
    let draw = |canvas: &mut FlowCanvasState, store: &mut GraphStore, time, events| {
        let mut observed = None;
        let out = run_frame(&ctx, raw_frame(time, events), |ui| {
            let mut child = inset_ui(ui);
            child.set_clip_rect(clip.intersect(child.clip_rect()));
            let mut render = card;
            let mut style = |_: &GraphStore, node: MiniMapNodeTarget| {
                MiniMapNodeStyle::default().with_fill(if node.is_container {
                    Color32::DARK_GREEN
                } else {
                    Color32::BLUE
                })
            };
            let mut callbacks = FlowCanvasCallbacks::new(&mut render).on_paint_minimap_overlay(
                |painter: &egui::Painter, _: &GraphStore, map: &MiniMapPaintContext| {
                    assert_eq!(
                        map.view_rect_to_screen(map.projection.panel_rect),
                        map.panel_rect
                    );
                    assert_eq!(painter.clip_rect(), map.panel_rect.intersect(clip));
                    let projected_ink = map.canvas_rect_to_screen(ink).unwrap();
                    assert_eq!(map.canvas_to_screen(ink.origin), Some(projected_ink.min));
                    assert_point(
                        projected_ink.max,
                        map.view_to_screen(
                            map.projection.canvas_to_minimap(ink.checked_max().unwrap()),
                        ),
                    );
                    painter.rect_filled(projected_ink, 0., Color32::YELLOW);
                    painter.rect_filled(map.panel_rect.expand(8.), 0., Color32::MAGENTA);
                    observed = Some(*map);
                },
            );
            callbacks.minimap_style = Some(&mut style);
            canvas.show(&mut child, store, &mut callbacks);
        });
        (out, observed.unwrap())
    };

    let (out, map) = draw(&mut canvas, &mut store, 0.1, vec![]);
    assert!(map.projection.world.contains_rect(ink));
    assert!(!map.frozen);
    assert_eq!(canvas.minimap_screen_rect(), Some(map.panel_rect));
    let rect_index = |color| {
        out.shapes
            .iter()
            .position(|entry| matches!(&entry.shape, Shape::Rect(rect) if rect.fill == color))
            .unwrap()
    };
    let mesh = crate::support::mesh_with_color(&out, Color32::DARK_GREEN);
    let wire =
        crate::support::wire_index(mesh, canvas.appearance.theme.flow.gamma_multiply(0.45), 2.5);
    let index = |color| mesh.vertices.iter().position(|v| v.color == color).unwrap();
    assert!(index(Color32::DARK_GREEN) < wire && wire < index(Color32::BLUE));
    let scene = out
        .shapes
        .iter()
        .position(|s| matches!(&s.shape,Shape::Mesh(m) if std::ptr::eq(mesh,m.as_ref())))
        .unwrap();
    let metrics = canvas.engine.viewport_metrics(ViewSize::new(600., 420.));
    let lens_bounds = map
        .view_rect_to_screen(
            map.projection
                .canvas_rect_to_minimap(metrics.safe_canvas_rect().unwrap()),
        )
        .intersect(map.panel_rect.shrink(2.));
    let lens = out.shapes.iter().position(|entry| {
        matches!(&entry.shape, Shape::Rect(rect) if rect.rect == lens_bounds && rect.stroke.color == canvas.appearance.theme.accent)
    }).unwrap();
    let overlay = rect_index(Color32::MAGENTA);
    assert_eq!(
        out.shapes[overlay].clip_rect,
        map.panel_rect.intersect(clip)
    );
    assert!(out.shapes[overlay].clip_rect.right() < map.panel_rect.right());
    let order = [scene, overlay, lens];
    assert!(order.windows(2).all(|pair| pair[0] < pair[1]), "{order:?}");

    let pos = map.panel_rect.center();
    let (_, pressed) = draw(
        &mut canvas,
        &mut store,
        0.2,
        vec![Event::PointerMoved(pos), button(pos, true)],
    );
    assert!(pressed.frozen);
    assert_eq!(pressed.projection, map.projection);
    let far_ink = CanvasRect::new(CanvasPoint::new(1800., 360.), ink.size);
    assert!(canvas.set_extra_content_bounds(Some(far_ink)));
    let (_, held) = draw(&mut canvas, &mut store, 0.3, vec![]);
    assert_eq!(held, pressed);
    let (_, released) = draw(&mut canvas, &mut store, 0.4, vec![button(pos, false)]);
    assert!(!released.frozen);
    assert!(released.projection.world.contains_rect(far_ink));
}

#[test]
fn paired_edge_labels_measure_together_and_visual_hits_win_over_expansion() {
    let mut graph = Graph::new();
    let [left, right] = [40., 420.].map(|x| {
        graph.add_node(
            Node::new("card", CanvasPoint::new(x, 140.), ())
                .with_fixed_size(CanvasSize::new(80., 60.)),
        )
    });
    let edges = [(left, right), (right, left)].map(|(a, b)| {
        graph.add_edge(
            Edge::between_nodes(a, b)
                .with_route(EdgeRoute::Straight)
                .with_label("wide label"),
        )
    });
    let mut store = GraphStore::new(graph);
    let minimum = vec2(224., 140.);
    let mut canvas = canvas_without_minimap();
    canvas.appearance = canvas.appearance.with_edge_label_min_hit_size(minimum);
    let ctx = egui::Context::default();
    let mut labels = Vec::new();
    let measured = Cell::new(0);
    run_frame(&ctx, raw_frame(0., vec![]), |ui| {
        let mut size = |_: &egui::Painter, _: &GraphStore, label: &EdgeLabelContext| {
            assert_eq!(label.rect.size(), Vec2::ZERO);
            measured.set(measured.get() + 1);
            vec2(164., 32.)
        };
        let mut paint = |ui: &mut egui::Ui, _: &GraphStore, label: EdgeLabelContext| {
            assert_eq!(measured.get(), 2);
            assert_eq!(ui.clip_rect(), label.rect);
            ui.painter().rect_filled(label.rect, 0., Color32::YELLOW);
            labels.push((label.item.edge, label.rect));
        };
        let mut render = card;
        let mut callbacks = FlowCanvasCallbacks::new(&mut render);
        callbacks.edge_label = Some(ScreenOverlay::with_size_resolver(&mut size, &mut paint));
        canvas.show(&mut inset_ui(ui), &mut store, &mut callbacks);
    });
    assert_eq!(labels.len(), 2);
    let rects = edges.map(|edge| labels.iter().find(|(id, _)| *id == edge).unwrap().1);
    assert!(!rects[0].intersects(rects[1]), "{rects:?}");
    for (slot, (edge, rect)) in edges.into_iter().zip(rects).enumerate() {
        assert!(Rect::from_center_size(rects[1 - slot].center(), minimum).contains(rect.center()));
        let center = canvas.pick_detail(&store, rect.center()).unwrap();
        assert_eq!(center.part, CanvasPart::EdgeLabel { edge, slot: 0 });
        let visual = center.bounds.unwrap();
        assert_eq!(visual.size, ViewSize::new(164., 32.));
        assert_point(canvas.view_to_screen(visual.origin).unwrap(), rect.min);
    }
}

#[test]
fn collapsed_header_clips_native_content_proxies_edges_and_obstructs_auto_labels() {
    let mut graph = Graph::new();
    let [left, right] = [40., 490.].map(|x| {
        graph.add_node(
            Node::new("card", CanvasPoint::new(x, 145.), ())
                .with_fixed_size(CanvasSize::new(70., 60.)),
        )
    });
    let container = graph.add_node(
        Node::new("group", CanvasPoint::new(290., 220.), ())
            .with_is_container(true)
            .with_container_collapsed(true)
            .with_origin((0.5, 0.5))
            .with_z_index(-1)
            .with_fixed_size(CanvasSize::new(160., 140.)),
    );
    let member = graph.add_node(
        Node::new("member", CanvasPoint::new(245., 205.), ())
            .with_container(container)
            .with_fixed_size(CanvasSize::new(70., 60.)),
    );
    let proxy = graph.add_edge(Edge::between_nodes(member, right).with_route(EdgeRoute::Straight));
    let edge = graph.add_edge(
        Edge::between_nodes(left, right)
            .with_route(EdgeRoute::Straight)
            .with_label("link"),
    );
    let mut store = GraphStore::new(graph);
    let mut canvas = canvas_without_minimap();
    let ctx = egui::Context::default();
    let header = Rect::from_min_size(pos2(242., 174.), vec2(160., 44.));
    let draw = |canvas: &mut FlowCanvasState, store: &mut GraphStore, time, events| {
        let mut label_rect = None;
        let mut endpoints = None;
        let out = run_frame(&ctx, raw_frame(time, events), |ui| {
            let mut draw_card =
                |ui: &mut egui::Ui, source: &GraphStore, node: &mut NodeRenderContext<'_>| {
                    assert_ne!(node.id(), member);
                    if node.id() == container {
                        assert!(node.item.container_collapsed);
                        assert_eq!(node.item.collapsed_member_count, 1);
                        assert_eq!(node.item.explicit_size, Some(CanvasSize::new(160., 44.)));
                        assert_eq!(node.rect, header);
                        assert_eq!(ui.max_rect(), header);
                        ui.painter().rect_filled(
                            Rect::from_min_size(header.min, vec2(160., 140.)),
                            0.,
                            Color32::DARK_GREEN,
                        );
                    }
                    card(ui, source, node);
                };
            let mut style = |_: &GraphStore, target: EdgeStyleTarget| match target {
                EdgeStyleTarget::Edge {
                    effective_source,
                    effective_target,
                    proxied,
                    ..
                } if target.authored_edge() == Some(proxy) => {
                    endpoints = Some((effective_source, effective_target, proxied));
                    EdgeStyle::default()
                }
                _ => EdgeStyle::default()
                    .with_color(Color32::RED)
                    .with_label_knockout(2.),
            };
            let mut paint = |ui: &mut egui::Ui, _: &GraphStore, label: EdgeLabelContext| {
                if label.item.edge == edge {
                    label_rect = Some(label.rect);
                    ui.painter().rect_filled(label.rect, 0., Color32::YELLOW);
                }
            };
            let mut callbacks = FlowCanvasCallbacks::new(&mut draw_card);
            callbacks.edge_style = Some(&mut style);
            callbacks.edge_label = Some(ScreenOverlay::new(vec2(124., 24.), &mut paint));
            canvas.show(&mut inset_ui(ui), store, &mut callbacks);
        });
        assert_eq!(endpoints, Some((container, right, true)));
        (out, label_rect.unwrap())
    };
    let (out, resting) = draw(&mut canvas, &mut store, 0., vec![]);
    assert!(!resting.intersects(header));
    assert!(out.shapes.iter().any(|entry| {
        matches!(&entry.shape, Shape::Rect(rect) if rect.fill == Color32::DARK_GREEN && rect.rect.height() == 140.)
            && entry.clip_rect == header
    }));
    assert_eq!(
        canvas.engine.view().expanded_node_rect(container),
        Some(CanvasRect::new(
            CanvasPoint::new(210., 150.),
            CanvasSize::new(160., 140.)
        ))
    );

    let start = resting.center();
    draw(
        &mut canvas,
        &mut store,
        0.1,
        vec![Event::PointerMoved(start), button(start, true)],
    );
    let pointer = pos2(380., 199.);
    let (out, dragged) = draw(
        &mut canvas,
        &mut store,
        0.2,
        vec![Event::PointerMoved(pointer)],
    );
    let preview = canvas
        .engine
        .presentation(&store)
        .dragging_edge_label
        .unwrap();
    assert_eq!((preview.edge, preview.label_index), (edge, 0));
    assert_point(
        dragged.center(),
        canvas.canvas_to_screen(preview.canvas_pos).unwrap(),
    );
    assert!(dragged.intersects(header));
    let stroke: Vec<_> = out
        .shapes
        .iter()
        .filter_map(|entry| match &entry.shape {
            Shape::Vec(shapes) => Some(shapes.as_slice()),
            _ => None,
        })
        .flatten()
        .filter_map(|shape| match shape {
            Shape::Mesh(mesh) => Some(&mesh.vertices),
            _ => None,
        })
        .flatten()
        .filter(|vertex| vertex.color == Color32::RED)
        .collect();
    assert!(stroke.iter().any(|vertex| vertex.pos.x < dragged.left()));
    assert!(stroke.iter().any(|vertex| vertex.pos.x > dragged.right()));
    assert!(stroke.iter().all(|vertex| !dragged.contains(vertex.pos)));
    assert_eq!(
        canvas.pick_detail(&store, dragged.center()).unwrap().part,
        CanvasPart::EdgeLabel { edge, slot: 0 }
    );

    let (_, committed) = draw(&mut canvas, &mut store, 0.3, vec![button(pointer, false)]);
    assert_eq!(store.edge(edge).unwrap().label_placement, preview.placement);
    assert_point(committed.center(), dragged.center());
}

#[test]
fn group_resize_paints_a_dashed_box_and_moves_its_handles_with_the_preview() {
    let mut graph = Graph::new();
    let nodes = [(100., 100.), (325., 220.)].map(|(x, y)| {
        graph.add_node(
            Node::new("card", CanvasPoint::new(x, y), ())
                .with_fixed_size(CanvasSize::new(120., 72.))
                .with_resizable(true),
        )
    });
    let mut store = GraphStore::new(graph);
    let mut canvas = canvas_without_minimap();
    let mut selection = Selection::default();
    selection.nodes.extend(nodes);
    canvas.engine.set_selection(&store, selection);
    let ctx = egui::Context::default();
    let draw = |canvas: &mut FlowCanvasState, store: &mut GraphStore, time, events| {
        run_frame(&ctx, raw_frame(time, events), |ui| {
            canvas.show(
                &mut inset_ui(ui),
                store,
                &mut FlowCanvasCallbacks::new(&mut card),
            );
        })
    };
    let handle_at = |out: &FullOutput, center| {
        out.shapes.iter().any(|entry| matches!(&entry.shape, Shape::Rect(shape)
            if shape.rect.center() == center && shape.stroke.width == 1. && shape.rect.width() < 10.))
    };
    let dash_on_top = |out: &FullOutput, bounds: Rect| {
        out.shapes.iter().any(|entry| {
            if let Shape::Path(path) = &entry.shape {
                matches!(path.points.as_slice(), [a, b]
                    if a.y == bounds.top() && b.y == bounds.top() && ((b.x - a.x) - 5.).abs() < 0.001)
            } else {
                false
            }
        })
    };

    let initial = Rect::from_min_max(pos2(132., 124.), pos2(477., 316.));
    let start = initial.right_bottom();
    let resting = draw(&mut canvas, &mut store, 0., vec![]);
    assert!(dash_on_top(&resting, initial));
    assert!(handle_at(&resting, initial.left_top()));
    assert!(handle_at(&resting, start));
    assert_eq!(
        canvas.pick_detail(&store, start).unwrap().target,
        HitTarget::GroupResize(ResizeHandle::BottomRight)
    );

    draw(
        &mut canvas,
        &mut store,
        0.1,
        vec![Event::PointerMoved(start), button(start, true)],
    );
    let target = start + vec2(55., 45.);
    let live = draw(
        &mut canvas,
        &mut store,
        0.2,
        vec![Event::PointerMoved(target)],
    );
    let preview = canvas.engine.presentation(&store).group_resize.unwrap();
    let preview_rect = canvas.canvas_rect_to_screen(preview.bounds).unwrap();
    assert_eq!(preview_rect, Rect::from_min_max(initial.min, target));
    assert!(dash_on_top(&live, preview_rect));
    assert!(handle_at(&live, preview_rect.right_bottom()));
    assert!(!handle_at(&live, start));
}

#[test]
fn equal_spacing_guides_paint_both_spans_and_four_end_ticks() {
    for vertical in [false, true] {
        let point = |along| {
            if vertical {
                CanvasPoint::new(220., along)
            } else {
                CanvasPoint::new(along, 180.)
            }
        };
        let size = if vertical {
            CanvasSize::new(60., 88.)
        } else {
            CanvasSize::new(88., 60.)
        };
        let mut graph = Graph::new();
        let [_, moving, _] = [68., 182., 328.]
            .map(|along| graph.add_node(Node::new("card", point(along), ()).with_fixed_size(size)));
        let mut store = GraphStore::new(graph);
        let mut canvas = canvas_without_minimap();
        canvas.set_alignment_snap(Some(8.));
        let ctx = egui::Context::default();
        let draw = |canvas: &mut FlowCanvasState, store: &mut GraphStore, time, events| {
            run_frame(&ctx, raw_frame(time, events), |ui| {
                canvas.show(
                    &mut inset_ui(ui),
                    store,
                    &mut FlowCanvasCallbacks::new(&mut card),
                );
            })
        };
        draw(&mut canvas, &mut store, 0., vec![]);
        let a = canvas.canvas_to_screen(point(182.)).unwrap() + vec2(24., 24.);
        let b = canvas.canvas_to_screen(point(200.)).unwrap() + vec2(24., 24.);
        draw(
            &mut canvas,
            &mut store,
            0.1,
            vec![Event::PointerMoved(a), button(a, true)],
        );
        let out = draw(&mut canvas, &mut store, 0.2, vec![Event::PointerMoved(b)]);
        let presentation = canvas.engine.presentation(&store);
        let [guide] = presentation.spacing_guides.as_slice() else {
            panic!("one equal-spacing guide")
        };
        assert_eq!(
            guide.axis,
            if vertical {
                AlignmentAxis::Vertical
            } else {
                AlignmentAxis::Horizontal
            }
        );
        assert_eq!(
            canvas
                .engine
                .view()
                .effective_node_rect(moving, &presentation)
                .unwrap()
                .origin,
            point(198.)
        );
        let accent = Stroke::new(1., canvas.appearance.theme.accent);
        let painted = |start, end| {
            out.shapes.iter().any(|entry| {
            matches!(&entry.shape, Shape::LineSegment { points, stroke } if *stroke == accent && *points == [start, end])
        })
        };
        let tick = if vertical { vec2(3., 0.) } else { vec2(0., 3.) };
        for (a, b) in [guide.span_a, guide.span_b] {
            let a = canvas.canvas_to_screen(a).unwrap();
            let b = canvas.canvas_to_screen(b).unwrap();
            assert!(painted(a, b));
            assert!(painted(a - tick, a + tick));
            assert!(painted(b - tick, b + tick));
        }
    }
}

#[test]
fn selection_node_hover_and_edge_hover_chrome_mount_at_their_resolved_sizes() {
    let (mut store, left, edge) = scene(EdgeLabelPlacement::Auto);
    let mut canvas = canvas_without_minimap();
    canvas.select_node(&store, Some(left));
    let ctx = egui::Context::default();
    let sizes = [vec2(118., 22.), vec2(72., 16.), vec2(86., 26.)];
    let mut draw = |time, events| {
        let measured = [Cell::new(0), Cell::new(0), Cell::new(0)];
        let rendered = [Cell::new(None), Cell::new(None), Cell::new(None)];
        run_frame(&ctx, raw_frame(time, events), |ui| {
            let mut selection_size =
                |_: &egui::Painter, _: &GraphStore, panel: &SelectionOverlayContext| {
                    measured[0].set(measured[0].get() + 1);
                    assert_eq!(panel.selected_nodes, [left]);
                    assert_eq!(panel.rect.size(), Vec2::ZERO);
                    sizes[0]
                };
            let mut hover_size =
                |_: &egui::Painter, _: &GraphStore, panel: &NodeHoverChromeContext| {
                    measured[1].set(measured[1].get() + 1);
                    assert_eq!(panel.item.id, left);
                    assert_eq!(panel.rect.size(), Vec2::ZERO);
                    sizes[1]
                };
            let mut action_size =
                |_: &egui::Painter, _: &GraphStore, panel: &EdgeHoverActionContext| {
                    measured[2].set(measured[2].get() + 1);
                    assert_eq!(panel.edge, edge);
                    assert_eq!(
                        panel.rect,
                        Rect::from_min_size(panel.screen_pos, Vec2::ZERO)
                    );
                    sizes[2]
                };
            let mut selection =
                |ui: &mut egui::Ui, _: &GraphStore, panel: SelectionOverlayContext| {
                    assert_eq!(ui.clip_rect(), panel.rect);
                    assert!(rendered[0].replace(Some(panel.rect)).is_none());
                };
            let mut hover = |ui: &mut egui::Ui, _: &GraphStore, panel: NodeHoverChromeContext| {
                assert_eq!(ui.clip_rect(), panel.rect);
                assert!(rendered[1].replace(Some(panel.rect)).is_none());
            };
            let mut action = |ui: &mut egui::Ui, _: &GraphStore, panel: EdgeHoverActionContext| {
                assert_eq!(ui.clip_rect(), panel.rect);
                assert!(rendered[2].replace(Some(panel.rect)).is_none());
            };
            let mut render = card;
            let mut callbacks = FlowCanvasCallbacks::new(&mut render);
            callbacks.selection_overlay = Some(ScreenOverlay::with_size_resolver(
                &mut selection_size,
                &mut selection,
            ));
            callbacks.node_hover_chrome = Some(ScreenOverlay::with_size_resolver(
                &mut hover_size,
                &mut hover,
            ));
            callbacks.edge_hover_action = Some(ScreenOverlay::with_size_resolver(
                &mut action_size,
                &mut action,
            ));
            canvas.show(&mut inset_ui(ui), &mut store, &mut callbacks);
        });
        std::array::from_fn::<_, 3, _>(|index| {
            let rect = rendered[index].get();
            assert_eq!(measured[index].get(), usize::from(rect.is_some()));
            rect.map(|rect| rect.size())
        })
    };
    assert_eq!(draw(0., vec![]), [Some(sizes[0]), None, None]);
    assert_eq!(
        draw(0.1, vec![Event::PointerMoved(pos2(122., 174.))]),
        [Some(sizes[0]), Some(sizes[1]), None]
    );
    assert_eq!(
        draw(0.2, vec![Event::PointerMoved(pos2(272., 174.))]),
        [Some(sizes[0]), None, Some(sizes[2])]
    );
}
