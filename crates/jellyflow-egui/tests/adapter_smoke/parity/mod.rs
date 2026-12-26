use egui::{Color32, Event, Key, Modifiers, PointerButton, Pos2, Rect, Shape, Vec2, pos2, vec2};
use jellyflow::{
    CanvasEvent, CanvasPoint, CanvasSize, Edge, EdgeRoute, EmphasisMode, Graph, GraphStore,
    HandlePosition, Node, NodeLod, Port, PortDirection, Selection, SelectionMode, ViewPoint,
    ViewportTransform, ViewportTransition,
};
use jellyflow_egui::{
    CanvasAppearance, EdgeStyle, FlowCanvasCallbacks, FlowCanvasResponse, FlowCanvasState,
    MiniMapPlacement, NodeRenderContext, ScreenOverlay,
};

use super::support::{
    button, card, key, raw_frame, run_frame, step_canvas, store_with_graph_clipboard,
    viewport_changes,
};

mod host;
mod programmatic;
mod state;

use jellyflow::{CanvasProfile, EdgeDropMode, EdgeId, EdgeLabelPlacement, NodeId, ViewSize};
use jellyflow_egui::{CanvasPart, EdgeLabelContext, ExternalDragPayload, ToolMode};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

fn labeled_graph() -> (GraphStore, NodeId, EdgeId) {
    let mut graph = Graph::new();
    let [a, b] = [40., 500.].map(|x| {
        graph.add_node(
            Node::new("card", CanvasPoint::new(x, 120.), ())
                .with_fixed_size(CanvasSize::new(80., 60.)),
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
    (GraphStore::new(graph), a, edge)
}

fn attach_canvas() -> FlowCanvasState {
    let mut profile = CanvasProfile::shader_graph();
    profile.drop.set_edge_drop_mode(EdgeDropMode::Attach);
    profile.drop.external_allow_edge_attach = true;
    FlowCanvasState::new(profile)
}

#[test]
fn post_show_host_edits_discard_the_stale_pass() {
    let ctx = egui::Context::default();
    let (mut store, left, edge) = labeled_graph();
    let mut canvas = FlowCanvasState::default();
    for (time, edit_content) in [(0.0, true), (0.1, false)] {
        let mut passes = 0;
        run_frame(&ctx, raw_frame(time, vec![]), |ui| {
            canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut card));
            assert!(!canvas.sync_host_mutations(ui.ctx(), &store, "Unchanged canvas"));
            if passes == 0 {
                if edit_content {
                    store.update_edge_data(edge, |_| ()).unwrap();
                } else {
                    assert!(canvas.set_focus_root(&store, Some(left)));
                }
                assert!(canvas.sync_host_mutations(ui.ctx(), &store, "Host edit"));
            }
            passes += 1;
        });
        assert_eq!(passes, 2);
    }
    assert!(canvas.request_repaint_if_needed(&ctx));
    for i in 2..10 {
        step_canvas(&ctx, &mut canvas, &mut store, i as f64 * 0.1, vec![]);
    }
    assert!(!canvas.request_repaint_if_needed(&ctx));
}

#[test]
fn post_show_host_sync_skips_passes_without_a_canvas() {
    let ctx = egui::Context::default();
    let (mut store, _, edge) = labeled_graph();
    let mut canvas = FlowCanvasState::default();
    let mut passes = 0;
    run_frame(&ctx, raw_frame(0., vec![]), |ui| {
        if passes == 0 {
            canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut card));
            ui.ctx().request_discard("Change the mounted UI");
        } else {
            store.update_edge_data(edge, |_| ()).unwrap();
            assert!(!canvas.sync_host_mutations(ui.ctx(), &store, "Host edit"));
            assert!(!canvas.request_resync_discard(ui.ctx(), "Host payload edit"));
        }
        passes += 1;
    });
    assert_eq!(passes, 2);

    let out = run_frame(&ctx, raw_frame(0.1, vec![]), |ui| {
        assert!(!canvas.sync_host_mutations(ui.ctx(), &store, "Still unmounted"));
        assert!(!canvas.request_resync_discard(ui.ctx(), "Host payload edit"));
    });
    assert_eq!(out.platform_output.num_completed_passes, 1);
    assert!(!out.platform_output.requested_discard());
}

fn count_repaints(ctx: &egui::Context) -> Arc<AtomicUsize> {
    let requested = Arc::new(AtomicUsize::new(0));
    let observed = requested.clone();
    ctx.set_repaint_observer(move |_| {
        observed.fetch_add(1, Ordering::Relaxed);
    });
    requested
}

#[test]
fn rejected_host_discard_requests_a_repaint() {
    let ctx = egui::Context::default();
    ctx.options_mut(|options| options.max_passes = 1.try_into().unwrap());
    let requested = count_repaints(&ctx);
    let (mut store, _, edge) = labeled_graph();
    let mut canvas = FlowCanvasState::default();
    let out = run_frame(&ctx, raw_frame(0., vec![]), |ui| {
        canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut card));
        assert!(!canvas.engine.needs_tick());
        store.update_edge_data(edge, |_| ()).unwrap();
        let before = requested.load(Ordering::Relaxed);
        assert!(canvas.sync_host_mutations(ui.ctx(), &store, "Host edit"));
        assert!(!ui.ctx().will_discard());
        assert_eq!(requested.load(Ordering::Relaxed), before + 1);
    });
    assert_eq!(out.platform_output.num_completed_passes, 1);
    assert!(out.platform_output.requested_discard());

    run_frame(&ctx, raw_frame(0.1, vec![]), |ui| {
        canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut card));
        assert!(!canvas.sync_host_mutations(ui.ctx(), &store, "Already refreshed"));
        let before = requested.load(Ordering::Relaxed);
        assert!(canvas.request_resync_discard(ui.ctx(), "Host payload edit"));
        assert_eq!(requested.load(Ordering::Relaxed), before + 1);
    });
}

#[test]
fn unfocused_window_does_not_request_motion_repaints() {
    let ctx = egui::Context::default();
    let requested = count_repaints(&ctx);
    let mut canvas = FlowCanvasState::default();
    let target = ViewportTransform::new(CanvasPoint::new(20., 30.), 1.5).unwrap();
    canvas.navigate_to(target, Some(ViewportTransition::millis(250)));
    assert!(canvas.engine.needs_tick());

    for (time, focused, events, expected) in [
        (0., false, vec![], false),
        (0.1, true, vec![Event::WindowFocused(false)], false),
        (0.2, true, vec![], true),
    ] {
        let mut raw = raw_frame(time, events);
        raw.focused = focused;
        run_frame(&ctx, raw, |ui| {
            let before = requested.load(Ordering::Relaxed);
            assert_eq!(canvas.request_repaint_if_needed(ui.ctx()), expected);
            assert_eq!(
                requested.load(Ordering::Relaxed) - before,
                usize::from(expected)
            );
        });
    }
}

#[test]
fn peek_reveal_queues_effects_and_hands_off_the_return_point() {
    use jellyflow_egui::{RevealOptions, RevealTarget, RevealZoomPolicy};
    let ctx = egui::Context::default();
    let (mut store, left, _) = labeled_graph();
    let mut canvas = FlowCanvasState::default();
    let target = RevealTarget::Node(left);
    let options = RevealOptions::default().with_zoom_policy(RevealZoomPolicy::MinZoom(2.));
    let flight = Some(ViewportTransition::millis(250));
    assert!(
        canvas
            .begin_peek_reveal(&store, target, options, flight)
            .is_none()
    );
    step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
    canvas.reduce_motion = true;
    let start = canvas.engine.viewport();
    let plan = canvas
        .begin_peek_reveal(&store, target, options, flight)
        .unwrap();
    assert!(canvas.is_peek_reveal_active() && plan.moved);
    assert!(!canvas.engine.needs_tick());
    assert_eq!(
        viewport_changes(&step_canvas(&ctx, &mut canvas, &mut store, 0.1, vec![])),
        [plan.target_viewport]
    );
    assert!(canvas.end_peek_reveal(&store, flight));
    assert!(!canvas.end_peek_reveal(&store, None));
    assert_eq!(
        viewport_changes(&step_canvas(&ctx, &mut canvas, &mut store, 0.2, vec![])),
        [start]
    );
    canvas
        .begin_peek_reveal(&store, target, options, None)
        .unwrap();
    let restore = canvas.commit_peek_reveal().unwrap();
    assert!(!canvas.is_peek_reveal_active());
    assert!(canvas.commit_peek_reveal().is_none());
    assert_eq!(canvas.engine.viewport(), plan.target_viewport);
    canvas.restore_reveal(&store, &restore, None);
    assert_eq!(canvas.engine.viewport(), start);
}

#[test]
fn tool_and_focus_changes_cancel_palette_sessions_only_on_change() {
    for tool in [true, false] {
        let ctx = egui::Context::default();
        let (mut store, left, _) = labeled_graph();
        let mut canvas = attach_canvas();
        let pos = pos2(310., 150.);
        step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
        canvas.begin_external_drag(ExternalDragPayload::new("item", "Item"));
        step_canvas(
            &ctx,
            &mut canvas,
            &mut store,
            0.1,
            vec![button(pos, true), Event::PointerMoved(pos)],
        );
        assert!(canvas.engine.presentation(&store).drop_preview.is_some());
        canvas.set_tool_mode(canvas.tool_mode());
        assert!(!canvas.set_focus_root(&store, None));
        assert!(canvas.active_external_drag().is_some());
        if tool {
            canvas.set_tool_mode(ToolMode::Hand);
        } else {
            assert!(canvas.set_focus_root(&store, Some(left)));
        }
        assert!(canvas.active_external_drag().is_none());
        assert!(!canvas.engine.presentation(&store).has_active_gesture());
        for (i, event) in [
            Event::PointerMoved(pos2(-10., 0.)),
            Event::PointerMoved(pos),
            button(pos, false),
        ]
        .into_iter()
        .enumerate()
        {
            let result = step_canvas(
                &ctx,
                &mut canvas,
                &mut store,
                0.2 + i as f64 * 0.1,
                vec![event],
            );
            assert!(result.external_drop().is_none() && !result.drop_committed());
            assert!(
                canvas
                    .engine
                    .presentation(&store)
                    .external_payload_id
                    .is_none()
            );
        }
    }
}

#[test]
fn minimap_scene_updates_and_invalid_panels_release_capture() {
    for case in 0..3 {
        let ctx = egui::Context::default();
        let (mut store, _, _) = labeled_graph();
        let mut profile = CanvasProfile::default();
        profile.scene.minimap.placement = MiniMapPlacement::Hidden;
        profile.scene.minimap.size = ViewSize::new(184., 94.);
        let mut canvas = FlowCanvasState::new(profile);
        step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
        assert!(canvas.minimap_bounds().is_none());
        crate::support::configure_minimap(&mut canvas, |m| m.placement = MiniMapPlacement::TopLeft);
        step_canvas(&ctx, &mut canvas, &mut store, 0.1, vec![]);
        assert_eq!(
            canvas.minimap_bounds().unwrap().size,
            profile.scene.minimap.size
        );
        crate::support::configure_minimap(&mut canvas, |m| {
            m.size = ViewSize::new(120., 80.);
        });
        step_canvas(&ctx, &mut canvas, &mut store, 0.2, vec![]);
        let panel = canvas.minimap_screen_rect().unwrap();
        assert_eq!(panel.size(), vec2(120., 80.));
        let pos = panel.center();
        step_canvas(
            &ctx,
            &mut canvas,
            &mut store,
            0.3,
            vec![Event::PointerMoved(pos), button(pos, true)],
        );
        assert!(canvas.engine.captured_button().is_some());
        let mut input = raw_frame(0.4, vec![Event::PointerMoved(pos + vec2(20., 20.))]);
        match case {
            0 => crate::support::configure_minimap(&mut canvas, |m| {
                m.placement = MiniMapPlacement::Hidden
            }),
            1 => crate::support::configure_minimap(&mut canvas, |m| m.size = ViewSize::default()),
            _ => input.screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(300., 200.))),
        }
        let before = canvas.engine.viewport();
        run_frame(&ctx, input, |ui| {
            canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut card));
        });
        assert!(canvas.minimap_bounds().is_none());
        assert!(canvas.engine.captured_button().is_none() && ctx.dragged_id().is_none());
        assert_eq!(canvas.engine.viewport(), before);
    }
}

#[test]
fn attachment_tracks_only_the_measured_slot_and_clears_on_leave_and_cancel() {
    let ctx = egui::Context::default();
    let (mut store, _, edge) = labeled_graph();
    let mut canvas = attach_canvas()
        .with_appearance(CanvasAppearance::default().with_edge_label_min_hit_size(vec2(92., 48.)));
    let accent = canvas.appearance.theme.interaction.accent;
    let mut draw =
        |canvas: &mut FlowCanvasState, time, events, custom| {
            let mut labels = [Rect::NOTHING; 2];
            let mut highlighted = vec![];
            let mut preview = None;
            let mut opacity = 1.0;
            let out = run_frame(&ctx, raw_frame(time, events), |ui| {
                let mut label = |ui: &mut egui::Ui, _: &GraphStore, c: EdgeLabelContext| {
                    labels[c.item.label_index] = c.rect;
                    if c.attach_target {
                        highlighted.push(c.item.label_index);
                    }
                    ui.painter().rect_filled(c.rect, 10, Color32::DARK_GRAY);
                    ui.painter().text(
                        c.rect.center(),
                        egui::Align2::CENTER_CENTER,
                        c.text,
                        egui::FontId::proportional(12.),
                        Color32::WHITE,
                    );
                };
                let mut indicator =
                    |p: &egui::Painter, _: &GraphStore, c: jellyflow_egui::DropPreviewContext| {
                        opacity = p.opacity();
                        preview = Some(c.label_rect);
                        custom
                    };
                let mut render = card;
                let mut cb = FlowCanvasCallbacks::new(&mut render);
                cb.edge_label = Some(ScreenOverlay::new(vec2(60., 20.), &mut label));
                cb.drop_preview_painter = Some(&mut indicator);
                canvas.show(ui, &mut store, &mut cb);
            });
            let preview_color = accent.gamma_multiply(opacity);
            let mut badges = Vec::new();
            let mut rings = Vec::new();
            let mut wire = false;
            for entry in &out.shapes {
                match &entry.shape {
                    Shape::Circle(c) if c.fill == preview_color && c.radius == 9. => {
                        badges.push(c.center)
                    }
                    Shape::Rect(r) if r.stroke.color == preview_color && r.stroke.width == 2. => {
                        rings.push(r.rect)
                    }
                    Shape::Vec(shapes) => wire |= shapes.iter().any(
                        |s| matches!(s,Shape::Mesh(m) if m.vertices.iter().any(|v|v.color==accent)),
                    ),
                    _ => {}
                }
            }
            let attach = canvas.engine.presentation(&store).edge_attach_target();
            assert_eq!(wire, attach.is_some());
            assert_eq!(preview, attach.map(|(_, slot)| slot.map(|i| labels[i])));
            let slot = attach.and_then(|(_, slot)| slot);
            assert_eq!(highlighted, slot.into_iter().collect::<Vec<_>>());
            assert_eq!(
                rings,
                slot.filter(|_| !custom && opacity > 0.)
                    .map(|i| labels[i].expand(2.))
                    .into_iter()
                    .collect::<Vec<_>>()
            );
            if custom || attach.is_none() || opacity == 0. {
                assert!(badges.is_empty());
            } else {
                assert_eq!(
                    badges,
                    [slot.map_or(pos2(310., 150.), |i| labels[i].right_top())]
                );
            }
            (labels, attach, opacity)
        };
    let (labels, _, _) = draw(&mut canvas, 0., vec![], false);
    canvas.begin_external_drag(ExternalDragPayload::new("item", "Item"));
    let pos = labels[1].center() + vec2(0., 18.);
    assert!(!labels[1].contains(pos));
    let (_, attach, opacity) = draw(
        &mut canvas,
        0.1,
        vec![button(pos, true), Event::PointerMoved(pos)],
        false,
    );
    assert_eq!(attach, Some((edge, Some(1))));
    assert_eq!(opacity, 0.);
    let (_, attach, opacity) = draw(&mut canvas, 0.15, vec![], false);
    assert_eq!(attach, Some((edge, Some(1))));
    assert!(opacity > 0. && opacity < 1.);
    assert_eq!(
        draw(
            &mut canvas,
            0.2,
            vec![Event::PointerMoved(labels[0].center())],
            true
        )
        .1,
        Some((edge, Some(0)))
    );
    assert_eq!(
        draw(
            &mut canvas,
            0.3,
            vec![Event::PointerMoved(pos2(310., 150.))],
            false
        )
        .1,
        Some((edge, None))
    );
    assert_eq!(
        draw(
            &mut canvas,
            0.4,
            vec![Event::PointerMoved(pos2(-10., 50.))],
            false
        )
        .1,
        None
    );
    assert_eq!(
        draw(&mut canvas, 0.5, vec![Event::PointerMoved(pos)], false).1,
        Some((edge, Some(1)))
    );
    canvas.cancel_external_drag();
    assert_eq!(draw(&mut canvas, 0.6, vec![], false).1, None);
}

#[test]
fn offset_edge_action_clears_labels_and_blocks_palette_drop_at_its_actual_bounds() {
    let ctx = egui::Context::default();
    let (mut store, _, edge) = labeled_graph();
    let mut canvas = attach_canvas();
    let center = pos2(310., 150.);
    let action_rect = std::cell::Cell::new(egui::Rect::NOTHING);
    let labels = std::cell::Cell::new([egui::Rect::NOTHING; 2]);
    let mut draw = |canvas: &mut FlowCanvasState, time, events, action| {
        let mut response = None;
        run_frame(&ctx, raw_frame(time, events), |ui| {
            let mut label = |ui: &mut egui::Ui, _: &GraphStore, c: EdgeLabelContext| {
                let mut rects = labels.get();
                rects[c.item.label_index] = c.rect;
                labels.set(rects);
                if c.item.label_index == 0 {
                    ui.painter().rect_filled(c.rect, 4, Color32::BLUE);
                }
            };
            let mut overlay =
                |ui: &mut egui::Ui, _: &GraphStore, c: jellyflow_egui::EdgeHoverActionContext| {
                    action_rect.set(c.rect);
                    let _ = ui.put(c.rect, egui::Button::new("+"));
                };
            let mut render = card;
            let mut cb = FlowCanvasCallbacks::new(&mut render);
            cb.edge_label = Some(ScreenOverlay::new(vec2(240., 32.), &mut label));
            if action {
                cb.edge_hover_action = Some(ScreenOverlay::new(Vec2::splat(24.), &mut overlay));
            }
            response = Some(canvas.show(ui, &mut store, &mut cb));
        });
        response.unwrap()
    };
    draw(&mut canvas, 0., vec![], false);
    assert_eq!(
        draw(&mut canvas, 0.1, vec![Event::PointerMoved(center)], false).hovered_part(),
        Some(CanvasPart::EdgeLabel { edge, slot: 0 })
    );
    draw(&mut canvas, 0.2, vec![Event::PointerMoved(center)], true);
    let rect = action_rect.get();
    assert!(rect.is_positive());
    assert!(labels.get().iter().all(|r| !r.intersects(rect)));
    assert!(!rect.contains(center));
    let button_pos = rect.center();
    let action = draw(
        &mut canvas,
        0.25,
        vec![Event::PointerMoved(button_pos)],
        true,
    )
    .hovered_part();
    assert!(matches!(action, Some(CanvasPart::Overlay(_))));
    let border = button_pos + vec2(12., 11.);
    assert_eq!(
        draw(&mut canvas, 0.3, vec![Event::PointerMoved(border)], true).hovered_part(),
        action
    );
    assert_eq!(
        draw(
            &mut canvas,
            0.4,
            vec![Event::PointerMoved(button_pos)],
            true
        )
        .hovered_part(),
        action
    );
    canvas.begin_external_drag(ExternalDragPayload::new("item", "Item"));
    assert_eq!(
        draw(&mut canvas, 0.5, vec![button(button_pos, true)], true).hovered_part(),
        action
    );
    let result = draw(&mut canvas, 0.6, vec![button(button_pos, false)], true);
    assert!(!result.drop_committed() && result.external_drop().is_none());
    assert!(canvas.active_external_drag().is_none());
    assert_eq!(
        draw(&mut canvas, 0.7, vec![Event::PointerMoved(center)], false).hovered_part(),
        Some(CanvasPart::EdgeLabel { edge, slot: 0 })
    );
}

#[test]
fn labels_flip_below_the_hit_radius_and_stack_on_the_same_edge() {
    let ctx = egui::Context::default();
    let mut graph: Graph = Graph::new();
    let [left, right] = [40., 500.].map(|x| {
        graph.add_node(
            Node::new("card", CanvasPoint::new(x, 4.), ())
                .with_fixed_size(CanvasSize::new(80., 20.)),
        )
    });
    let edge = graph.add_edge(
        Edge::between_nodes(left, right)
            .with_route(EdgeRoute::orthogonal())
            .with_label("first")
            .with_extra_label(jellyflow::EdgeLabel::new("second")),
    );
    let mut store = GraphStore::new(graph);
    let mut profile = CanvasProfile::default();
    let hit_radius = 36.;
    profile.scene.handle_hit_radius_px = hit_radius;
    let mut canvas = FlowCanvasState::new(profile);
    let mut selection = Selection::default();
    selection.select_edge(edge, SelectionMode::Replace);
    canvas.engine.set_selection(&store, selection);
    let mut labels = [Rect::NOTHING; 2];
    let mut bend = Pos2::ZERO;
    let out = run_frame(&ctx, raw_frame(0., vec![]), |ui| {
        let origin = ui.min_rect().min.to_vec2();
        let mut label = |ui: &mut egui::Ui, _: &GraphStore, c: EdgeLabelContext| {
            assert!(c.item.has_bend_handle);
            bend = pos2(c.item.screen_pos.x, c.item.screen_pos.y) + origin;
            labels[c.item.label_index] = c.rect;
            ui.painter().rect_filled(c.rect, 4, Color32::LIGHT_GREEN);
        };
        let mut render = card;
        let mut callbacks = FlowCanvasCallbacks::new(&mut render);
        callbacks.edge_label = Some(ScreenOverlay::new(vec2(60., 20.), &mut label));
        canvas.show(ui, &mut store, &mut callbacks);
    });

    assert_eq!(bend.y, 14.);
    assert_eq!(
        canvas.pick_detail(&store, bend).unwrap().part,
        CanvasPart::EdgeBendHandle { edge, waypoint: 0 }
    );
    assert!(labels[0].top() >= bend.y + hit_radius + 1.);
    assert!(labels[1].top() >= labels[0].bottom() + 4.);
    for (slot, rect) in labels.into_iter().enumerate() {
        let hit = canvas.engine.edge_label_bounds_at(edge, slot).unwrap();
        assert_eq!(hit.origin, ViewPoint::new(rect.left(), rect.top()));
        assert_eq!(hit.size, ViewSize::new(rect.width(), rect.height()));
        assert_eq!(
            canvas
                .pick_detail(&store, pos2(rect.center().x, rect.top() + 0.5))
                .unwrap()
                .part,
            CanvasPart::EdgeLabel { edge, slot }
        );
        assert!(out.shapes.iter().any(|entry| {
            matches!(&entry.shape, Shape::Rect(shape) if shape.rect == rect && shape.fill == Color32::LIGHT_GREEN)
        }));
    }
}

#[test]
fn minimum_targets_preserve_paint_and_knockouts_and_obey_layer_priority() {
    use jellyflow::AdornmentPlacement;
    use jellyflow_egui::{
        CanvasPaintContext, CanvasPaintLayer, HostPartId, NodeAdornmentContext, NodeAdornments,
    };
    let ctx = egui::Context::default();
    let (mut store, left, edge) = labeled_graph();
    let mut canvas = FlowCanvasState::default();
    let mut expected = None;
    let host = HostPartId(42);
    for (index, minimum) in [0., 48., 240.].into_iter().enumerate() {
        canvas.appearance = CanvasAppearance::default()
            .with_background(jellyflow::CanvasBackground::none())
            .with_adornment_min_hit_size(Vec2::splat(minimum))
            .with_edge_label_min_hit_size(Vec2::splat(minimum))
            .with_host_part_min_hit_size(Vec2::splat(minimum));
        let mut pill = Rect::NOTHING;
        let mut art = Rect::NOTHING;
        let chip = Rect::from_center_size(pos2(295., 150.), Vec2::splat(8.));
        let out = run_frame(&ctx, raw_frame(index as f64, vec![]), |ui| {
            let mut paint = |_: &egui::Painter, _: &GraphStore, c: &CanvasPaintContext| {
                if c.layer == CanvasPaintLayer::AboveForeground {
                    c.register_host_part(host, chip);
                }
            };
            let mut adorn =
                |_: &GraphStore, c: &NodeAdornmentContext, a: &mut NodeAdornments<'_>| {
                    if c.item.id == left {
                        a.interactive(
                            9,
                            AdornmentPlacement::right_center(),
                            Vec2::splat(8.),
                            |r| {
                                art = r;
                                Shape::circle_filled(r.center(), 4., Color32::BLUE)
                            },
                        );
                    }
                };
            let mut label = |ui: &mut egui::Ui, _: &GraphStore, c: EdgeLabelContext| {
                if c.item.label_index == 0 {
                    pill = c.rect;
                    ui.painter().rect_filled(c.rect, 4, Color32::WHITE);
                }
            };
            let mut style = |_: &GraphStore, _: jellyflow::EdgeStyleTarget| {
                EdgeStyle::default().with_label_knockout(2.)
            };
            let mut render = card;
            let mut cb = FlowCanvasCallbacks::new(&mut render);
            cb.edge_style = Some(&mut style);
            cb.edge_label = Some(ScreenOverlay::new(Vec2::splat(8.), &mut label));
            cb.node_adornments = Some(&mut adorn);
            cb.on_paint_layer(&mut paint);
            canvas.show(ui, &mut store, &mut cb);
        });
        assert_eq!(pill.size(), Vec2::splat(8.));
        assert_eq!(art.size(), Vec2::splat(8.));
        assert_eq!(expected.get_or_insert(out.shapes.clone()), &out.shapes);
        let pick = |p| canvas.pick_detail(&store, p).unwrap().part;
        for (rect, part) in [
            (
                art,
                CanvasPart::NodeAdornment {
                    node: left,
                    slot: 9,
                },
            ),
            (pill, CanvasPart::EdgeLabel { edge, slot: 0 }),
            (chip, CanvasPart::Host(host)),
        ] {
            if index < 2 {
                assert_eq!(pick(rect.center() + vec2(0., 20.)) == part, index == 1);
            }
        }
        if index == 2 {
            assert_eq!(
                pick(pos2(165., 165.)),
                CanvasPart::EdgeLabel { edge, slot: 0 }
            );
            assert_eq!(pick(pos2(200., 165.)), CanvasPart::Host(host));
            assert_eq!(pick(pos2(405., 150.)), CanvasPart::Host(host));
            assert!(
                canvas
                    .engine
                    .hit_plan()
                    .unwrap()
                    .edge_label_bounds_at(edge, 1)
                    .is_none()
            );
        }
    }
}

#[test]
fn minimap_layers_edges_between_containers_and_nodes_and_clips_the_lens() {
    use jellyflow_egui::{MiniMapNodeStyle, MiniMapNodeTarget};
    let mut graph = Graph::new();
    graph.add_node(
        Node::new("panel", CanvasPoint::new(10., 20.), ())
            .with_z_index(-1)
            .with_fixed_size(CanvasSize::new(540., 240.)),
    );
    let [left, right] = [50., 450.].map(|x| {
        graph.add_node(
            Node::new("card", CanvasPoint::new(x, 80.), ())
                .with_fixed_size(CanvasSize::new(80., 60.)),
        )
    });
    graph.add_edge(Edge::between_nodes(left, right));
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default();
    crate::support::configure_minimap(&mut canvas, |m| {
        m.inner_padding_px = 0.;
    });
    canvas.appearance.minimap_style.edge_width = 3.25;
    canvas.select_node(&store, Some(left));
    canvas.set_emphasis_mode(EmphasisMode::Custom {
        nodes: [right].into(),
        edges: Default::default(),
    });
    let ctx = egui::Context::default();
    let mut selected = false;
    let out = run_frame(&ctx, raw_frame(0., vec![]), |ui| {
        let mut resolve = |_: &GraphStore, node: MiniMapNodeTarget| {
            let fill = if node.is_container {
                Color32::RED
            } else if node.node == left {
                selected = node.selected && node.emphasis == jellyflow::NodeEmphasis::Dimmed;
                Color32::MAGENTA
            } else {
                Color32::GREEN
            };
            MiniMapNodeStyle::default().with_fill(fill)
        };
        let mut draw = card;
        let mut callbacks = FlowCanvasCallbacks::new(&mut draw);
        callbacks.minimap_style = Some(&mut resolve);
        canvas.show(ui, &mut store, &mut callbacks);
    });
    assert!(selected);
    let panel = canvas.minimap_screen_rect().unwrap();
    let container = Color32::RED.gamma_multiply(canvas.appearance.chrome.dimmed_minimap_opacity);
    let edge = canvas.appearance.theme.minimap.edge;
    let mesh = super::support::mesh_with_color(&out, container);
    super::support::wire_index(mesh, edge, 3.25);
    let mut layers = vec![];
    for entry in &out.shapes {
        match &entry.shape {
            Shape::Mesh(m) if std::ptr::eq(m.as_ref(), mesh) => {
                let mut colors: Vec<_> = m
                    .vertices
                    .iter()
                    .map(|v| v.color)
                    .filter(|c| [container, edge, Color32::GREEN, Color32::MAGENTA].contains(c))
                    .collect();
                colors.dedup();
                for c in colors {
                    layers.push(if c == container {
                        "container"
                    } else if c == edge {
                        "edge"
                    } else {
                        "node"
                    });
                }
            }
            Shape::Rect(r) if r.fill == canvas.appearance.theme.minimap.viewport_fill => {
                assert!(panel.shrink(2.).contains_rect(r.rect));
                layers.push("lens");
            }
            _ => {}
        }
    }
    assert_eq!(layers, ["container", "edge", "node", "node", "lens"]);
}

#[test]
fn reduced_motion_and_highlight_resolve_dash_and_halo_independently() {
    let (mut store, _, edge) = labeled_graph();
    let mut canvas = FlowCanvasState::default();
    canvas.reduce_motion = true;
    canvas.appearance.default_edge_labels = false;
    let ctx = egui::Context::default();
    for (i, highlight) in [false, true].into_iter().enumerate() {
        if highlight {
            canvas.set_emphasis_mode(EmphasisMode::Custom {
                nodes: Default::default(),
                edges: [edge].into(),
            });
        }
        let out = run_frame(&ctx, raw_frame(i as f64, vec![]), |ui| {
            let mut resolve = |_: &GraphStore, _: jellyflow::EdgeStyleTarget| {
                EdgeStyle::default()
                    .with_animated(true)
                    .with_speed(12.)
                    .with_width(4.)
                    .with_target_marker(jellyflow::EdgeMarkerKind::None)
                    .with_cap(jellyflow::StrokeCap::Butt)
            };
            let mut render = card;
            let mut cb = FlowCanvasCallbacks::new(&mut render);
            cb.edge_style = Some(&mut resolve);
            assert!(!canvas.show(ui, &mut store, &mut cb).animated);
        });
        let meshes: Vec<_> = out
            .shapes
            .iter()
            .filter_map(|entry| match &entry.shape {
                Shape::Vec(shapes) => Some(shapes),
                _ => None,
            })
            .flatten()
            .filter_map(|shape| match shape {
                Shape::Mesh(m) => Some(m),
                _ => None,
            })
            .collect();
        assert_eq!(meshes.len(), 1);
        let meshes = super::support::mesh_runs(meshes[0]);
        assert_eq!(meshes.len(), if highlight { 2 } else { 1 });
        let shaft = meshes.last().unwrap();
        let solid: Vec<_> = shaft.vertices.iter().filter(|v| v.color.a() > 0).collect();
        assert_eq!(solid.len(), 4, "automatic dashes require active motion");
        let width = (solid[0].pos.y - solid[1].pos.y).abs();
        assert!((width - if highlight { 4.6 } else { 4. }).abs() < 0.01);
    }
}

#[test]
fn edge_label_measure_receives_live_attach_target() {
    let ctx = egui::Context::default();
    let (mut store, _, edge) = labeled_graph();
    let mut canvas = attach_canvas();
    let default_size = vec2(60.0, 20.0);
    let attach_size = vec2(140.0, 36.0);

    let mut draw = |canvas: &mut FlowCanvasState, time, events| {
        let mut measured = [None; 2];
        let mut rendered = [(Rect::NOTHING, false); 2];
        run_frame(&ctx, raw_frame(time, events), |ui| {
            let mut size = |_: &egui::Painter, _: &GraphStore, c: &EdgeLabelContext| {
                assert_eq!(c.item.edge, edge);
                measured[c.item.label_index] = Some(c.attach_target);
                if c.attach_target {
                    attach_size
                } else {
                    default_size
                }
            };
            let mut label = |ui: &mut egui::Ui, _: &GraphStore, c: EdgeLabelContext| {
                rendered[c.item.label_index] = (c.rect, c.attach_target);
                ui.painter().rect_filled(c.rect, 6.0, Color32::DARK_GRAY);
            };
            let mut render = card;
            let mut cb = FlowCanvasCallbacks::new(&mut render);
            cb.edge_label = Some(ScreenOverlay::with_size_resolver(&mut size, &mut label));
            canvas.show(ui, &mut store, &mut cb);
        });
        (measured, rendered)
    };

    let (measured, rendered) = draw(&mut canvas, 0.0, vec![]);
    assert_eq!(measured, [Some(false), Some(false)]);
    assert_eq!(rendered[0].0.size(), default_size);
    assert_eq!(rendered[1].0.size(), default_size);
    assert!(!rendered[0].1 && !rendered[1].1);

    let slot0_center = rendered[0].0.center();
    let slot1_center = rendered[1].0.center();

    canvas.begin_external_drag(ExternalDragPayload::new("item", "Item"));
    let (measured, rendered) = draw(
        &mut canvas,
        0.1,
        vec![
            button(slot1_center, true),
            Event::PointerMoved(slot1_center),
        ],
    );
    assert_eq!(measured, [Some(false), Some(true)]);
    assert_eq!(rendered[0].0.size(), default_size);
    assert_eq!(rendered[1].0.size(), attach_size);
    assert!(!rendered[0].1 && rendered[1].1);

    let (measured, rendered) = draw(&mut canvas, 0.2, vec![Event::PointerMoved(slot0_center)]);
    assert_eq!(measured, [Some(true), Some(false)]);
    assert_eq!(rendered[0].0.size(), attach_size);
    assert_eq!(rendered[1].0.size(), default_size);
    assert!(rendered[0].1 && !rendered[1].1);

    canvas.cancel_external_drag();
    let (measured, rendered) = draw(&mut canvas, 0.3, vec![]);
    assert_eq!(measured, [Some(false), Some(false)]);
    assert_eq!(rendered[0].0.size(), default_size);
    assert_eq!(rendered[1].0.size(), default_size);
    assert!(!rendered[0].1 && !rendered[1].1);
}
