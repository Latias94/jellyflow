use super::*;
use gpui::{ScrollDelta, ScrollEvent, ScrollSource, TouchPhase};
use jellyflow::{
    CanvasProfile, EdgeDropMode, EdgeLabel, EdgeLabelPlacement, EdgeVisualRole, ViewPoint,
    ViewRect, ViewSize,
};
use jellyflow_gpui::{EdgeStyleTarget, RevealTarget};

#[gpui::test]
fn moved_wheel_notches_repick_in_both_directions_and_touch_owns_a_separate_stream(
    cx: &mut TestAppContext,
) {
    use TouchPhase::{Cancelled, Ended, Moved, Started};
    let source: Entity<GraphStore> = cx.new(|_| GraphStore::new(Graph::new()));
    let (_, mut vcx, canvas) = open_canvas(cx, move |cx| {
        let mut profile = CanvasProfile::default();
        profile.motion.wheel_zoom_smoothing = None;
        FlowCanvas::new("streams", source, node_renderer(|_, _, _, _| div()), cx)
            .with_profile(profile)
    });
    vcx.update(|_, cx| {
        canvas.update(cx, |c, cx| {
            c.set_occluders(
                &[ViewRect::new(
                    ViewPoint::default(),
                    ViewSize::new(150., 400.),
                )],
                cx,
            )
        })
    });
    vcx.refresh().unwrap();
    let hud = 60.;
    let canvas_x = 300.;
    let outside = -30.;
    let wheel = |x, touch_phase, delta| ScrollEvent {
        position: point(px(x), px(130.)),
        touch_phase,
        delta,
        modifiers: Modifiers::default(),
        source: ScrollSource::Pointer,
    };
    let notch = |x| wheel(x, Moved, ScrollDelta::Lines(point(0., 1.)));
    let precise = |x, phase, y| wheel(x, phase, ScrollDelta::Pixels(point(px(0.), px(y))));
    let view = |vcx: &VisualTestContext| vcx.read(|cx| canvas.read(cx).viewport());
    let initial = view(&vcx);
    vcx.simulate_event(notch(hud));
    assert_eq!(view(&vcx), initial);
    vcx.simulate_event(notch(canvas_x));
    let zoomed = view(&vcx);
    assert!(zoomed.zoom > initial.zoom);
    vcx.simulate_event(notch(hud));
    assert_eq!(view(&vcx), zoomed);

    // A precise stream may begin with Moved. Retain its original owner until End.
    vcx.simulate_event(precise(hud, Moved, 2.));
    vcx.simulate_event(precise(canvas_x, Moved, 3.));
    assert_eq!(view(&vcx), zoomed);
    vcx.simulate_event(ScrollEvent {
        source: ScrollSource::Touch,
        ..precise(canvas_x, Moved, 5.)
    });
    assert!(((view(&vcx).pan.y - zoomed.pan.y) * zoomed.zoom - 5.).abs() < 1e-4);
    vcx.simulate_event(precise(outside, Ended, 0.));
    vcx.simulate_event(precise(canvas_x, Moved, 4.));
    vcx.simulate_event(precise(hud, Moved, 6.));
    assert!(((view(&vcx).pan.y - zoomed.pan.y) * zoomed.zoom - 15.).abs() < 1e-4);
    vcx.simulate_event(precise(outside, Cancelled, 0.));
    let stopped = view(&vcx);
    vcx.simulate_event(precise(hud, Moved, 4.));
    assert_eq!(view(&vcx), stopped);
    // Explicit touch beats the unit heuristic even when the delta uses lines.
    vcx.simulate_event(ScrollEvent {
        source: ScrollSource::Touch,
        ..notch(canvas_x)
    });
    assert_eq!(view(&vcx).zoom, stopped.zoom);
    assert!(view(&vcx).pan.y > stopped.pan.y);
    vcx.simulate_event(wheel(hud, Started, ScrollDelta::Lines(point(0., 0.))));
    vcx.simulate_event(notch(canvas_x));
    assert_eq!(view(&vcx).zoom, stopped.zoom);
    vcx.simulate_event(wheel(outside, Ended, ScrollDelta::Lines(point(0., 0.))));
    vcx.simulate_event(notch(canvas_x));
    assert!(view(&vcx).zoom > stopped.zoom);
}

#[gpui::test]
fn peek_restores_folds_publishes_camera_events_and_transfers_return_point(cx: &mut TestAppContext) {
    let mut graph: Graph = Graph::new();
    let root =
        graph.add_node(Node::new("root", CanvasPoint::new(60., 100.), ()).with_collapsed(true));
    let child = graph.add_node(
        Node::new("child", CanvasPoint::new(1700., 100.), ()).with_branch_parent(root, 0),
    );
    let store = cx.new(|_| GraphStore::new(graph));
    let source = store.clone();
    let (_, mut vcx, canvas) = open_canvas(cx, move |cx| {
        FlowCanvas::new(
            "peek",
            source,
            node_renderer(|_, _, _, _| div().size_full()),
            cx,
        )
    });
    let events = observe_events(&mut vcx, &canvas);
    let peek = |c: &mut FlowCanvas<GraphStore>, cx: &mut Context<FlowCanvas<GraphStore>>| {
        c.begin_peek_reveal(RevealTarget::Node(child), Default::default(), None, cx)
            .unwrap()
    };
    vcx.update(|_, cx| {
        canvas.update(cx, |c, cx| {
            let initial = c.viewport();
            let plan = peek(c, cx);
            assert!(c.is_peek_reveal_active());
            assert_eq!(c.viewport(), plan.target_viewport);
            assert!(!c.engine().view().is_collapsed(root));
            peek(c, cx);
            assert!(c.end_peek_reveal(None, cx));
            assert!(!c.is_peek_reveal_active());
            assert!(c.engine().view().is_collapsed(root));
            assert_eq!(c.viewport(), initial);
            assert!(!c.end_peek_reveal(None, cx));
            peek(c, cx);
            let restore = c.commit_peek_reveal(cx).unwrap();
            assert!(!c.is_peek_reveal_active());
            assert_ne!(c.viewport(), initial);
            c.restore_reveal(&restore, None, cx);
            assert_eq!(c.viewport(), initial);
            peek(c, cx);
            store.update(cx, |s, _| *s = GraphStore::new(Graph::new()));
            assert!(c.commit_peek_reveal(cx).is_none());
            assert!(!c.is_peek_reveal_active());
        })
    });
    assert!(
        events
            .borrow()
            .iter()
            .filter(|event| matches!(
                event,
                FlowCanvasEvent::Engine(CanvasEvent::ViewportChanged { .. })
            ))
            .count()
            >= 4
    );
}

#[gpui::test]
fn minimap_scene_size_override_and_hide_cancel_capture(cx: &mut TestAppContext) {
    let mut graph: Graph = Graph::new();
    graph.add_node(Node::new("card", CanvasPoint::new(120., 100.), ()));
    let store = cx.new(|_| GraphStore::new(graph));
    let scene_size = ViewSize::new(184., 126.);
    let (_, mut vcx, canvas) = open_canvas(cx, move |cx| {
        let mut profile = CanvasProfile::default();
        profile.scene.minimap_size = scene_size;
        FlowCanvas::new(
            "map",
            store,
            node_renderer(|_, _, _, _| div().size_full()),
            cx,
        )
        .with_profile(profile)
    });
    for hide in [true, false] {
        let panel = vcx.read(|cx| canvas.read(cx).minimap_bounds().unwrap());
        assert_eq!(panel.size, scene_size);
        let pos = point(px(panel.origin.x + 10.), px(panel.origin.y + 10.));
        vcx.simulate_mouse_down(pos, MouseButton::Left, Modifiers::default());
        vcx.update(|_, cx| {
            canvas.update(cx, |c, cx| {
                assert_eq!(
                    c.engine().captured_button(),
                    Some(jellyflow::PointerButton::Left)
                );
                if hide {
                    c.set_minimap_placement(MiniMapPlacement::Hidden, cx);
                } else {
                    c.update_appearance(
                        |a| a.minimap_style.min_viewport = Some(ViewSize::new(1200., 900.)),
                        cx,
                    );
                }
                assert!(c.engine().captured_button().is_none());
                assert!(c.minimap_bounds().is_none());
            })
        });
        vcx.refresh().unwrap();
        assert_ne!(
            vcx.read(|cx| canvas.read(cx).pick_detail(pos).map(|h| h.part)),
            Some(CanvasPart::MiniMap)
        );
        vcx.simulate_mouse_up(pos, MouseButton::Left, Modifiers::default());
        vcx.update(|_, cx| {
            canvas.update(cx, |c, cx| {
                c.set_minimap_placement(MiniMapPlacement::BottomRight, cx)
            })
        });
        vcx.refresh().unwrap();
    }
}

#[gpui::test]
fn attachment_tracks_only_the_measured_slot_then_wire_leave_and_cancel(cx: &mut TestAppContext) {
    let mut graph: Graph = Graph::new();
    let mut card = |x| {
        graph.add_node(
            Node::new("node", CanvasPoint::new(x, 100.), ())
                .with_sizing(NodeSizing::fixed(100., 60.)),
        )
    };
    let a = card(40.);
    let b = card(600.);
    let anchor = |x| EdgeLabelPlacement::canvas_point(CanvasPoint::new(x, 130.));
    let edge = graph.add_edge(
        Edge::between_nodes(a, b)
            .with_route(jellyflow::EdgeRoute::Straight)
            .with_label("first")
            .with_label_placement(anchor(220.))
            .with_extra_label(EdgeLabel::new("second").with_placement(anchor(440.))),
    );
    let source = cx.new(|_| GraphStore::new(graph));
    let role = Rc::new(Cell::new(EdgeVisualRole::Default));
    let slots = Rc::new([Cell::new(false), Cell::new(false)]);
    let (_, mut vcx, canvas) = open_canvas(cx, {
        let role = role.clone();
        let slots = slots.clone();
        move |cx| {
            let mut profile = CanvasProfile::default();
            profile.drop.set_edge_drop_mode(EdgeDropMode::Attach);
            FlowCanvas::new(
                "attach",
                source,
                node_renderer(|_, _, _, _| div().size_full()),
                cx,
            )
            .with_profile(profile)
            .with_host_reduce_motion(true)
            .with_appearance(CanvasAppearance::default().with_min_hit_size(ViewSize::new(80., 48.)))
            .with_edge_label_renderer(edge_label_renderer(move |_, ctx, _, _| {
                slots[ctx.item.label_index].set(ctx.attach_target);
                div().w(px(40.)).h(px(16.))
            }))
            .with_edge_visual_style_resolver(Rc::new(move |_, target, resolved, _| {
                if let EdgeStyleTarget::Edge { .. } = target {
                    role.set(resolved.unwrap());
                }
                EdgeStyle::default().with_label_knockout(2.)
            }))
        }
    });
    let drag = |vcx: &mut VisualTestContext, x| {
        vcx.update(|w, cx| {
            canvas.update(cx, |c, cx| {
                c.update_external_drag("item", point(px(x), px(130.)), Modifiers::default(), w, cx)
            })
        });
        vcx.refresh().unwrap();
    };
    let badge = |vcx: &mut VisualTestContext| {
        vcx.update(|w, _| {
            let scale = w.scale_factor();
            w.painted_quads()
                .into_iter()
                .find(|q| {
                    q.border_color == CanvasTheme::default().drop_attach
                        && q.bounds.size.width.as_f32() == 16. * scale
                })
                .map(|q| {
                    (
                        q.bounds.origin.x.as_f32() / scale,
                        q.bounds.origin.y.as_f32() / scale,
                    )
                })
        })
    };
    for (x, slot, center) in [(250., 0, 220.), (470., 1, 440.)] {
        drag(&mut vcx, x);
        assert_eq!(
            role.get(),
            EdgeVisualRole::AttachTarget {
                label_slot: Some(slot)
            }
        );
        assert!(slots[slot].get());
        assert!(!slots[1 - slot].get());
        // A 40x16 visual inside an 80x48 hit rectangle. Badge follows the visual.
        assert_eq!(badge(&mut vcx), Some((center + 12., 114.)));
        vcx.read(|cx| {
            assert_eq!(
                canvas
                    .read(cx)
                    .engine()
                    .hit_plan()
                    .unwrap()
                    .edge_label_bounds_at(edge, slot)
                    .unwrap()
                    .size,
                ViewSize::new(80., 48.)
            )
        });
    }
    drag(&mut vcx, 340.);
    assert_eq!(
        role.get(),
        EdgeVisualRole::AttachTarget { label_slot: None }
    );
    assert!(slots.iter().all(|s| !s.get()));
    assert_eq!(badge(&mut vcx), Some((332., 122.)));
    drag(&mut vcx, -20.);
    assert!(!matches!(role.get(), EdgeVisualRole::AttachTarget { .. }));
    assert_eq!(badge(&mut vcx), None);
    drag(&mut vcx, 220.);
    assert!(slots[0].get());
    vcx.update(|_, cx| {
        canvas.update(cx, |c, cx| {
            c.set_drop_preview_renderer(
                Some(drop_preview_renderer(|_, _, _, _| {
                    Some(DropPreviewOverlay::replace(div()))
                })),
                cx,
            )
        })
    });
    vcx.refresh().unwrap();
    assert_eq!(badge(&mut vcx), None);
    vcx.update(|w, cx| canvas.update(cx, |c, cx| assert!(c.cancel_external_drag(w, cx))));
    vcx.refresh().unwrap();
    assert!(!matches!(role.get(), EdgeVisualRole::AttachTarget { .. }));
    assert!(slots.iter().all(|s| !s.get()));
}

#[gpui::test]
fn expanded_targets_keep_host_label_adornment_priority_and_suppression(cx: &mut TestAppContext) {
    use jellyflow::{AdornmentPlacement, NodeLayer};
    let mut graph: Graph = Graph::new();
    let node = graph.add_node(
        Node::new("body", CanvasPoint::new(100., 100.), ())
            .with_sizing(NodeSizing::fixed(100., 60.)),
    );
    let other = graph.add_node(Node::new("other", CanvasPoint::new(600., 100.), ()));
    let anchor = |x| EdgeLabelPlacement::canvas_point(CanvasPoint::new(x, 130.));
    let edge = graph.add_edge(
        Edge::between_nodes(node, other)
            .with_label("label")
            .with_label_placement(anchor(220.))
            .with_extra_label(EdgeLabel::new("hidden").with_placement(anchor(420.))),
    );
    let source = cx.new(|_| GraphStore::new(graph));
    let (_, vcx, canvas) = open_canvas(cx, move |cx| {
        FlowCanvas::new(
            "min-hit",
            source,
            node_renderer(|_, _, _, _| div().size_full()),
            cx,
        )
        .with_appearance(CanvasAppearance::default().with_min_hit_size(ViewSize::new(48., 40.)))
        .with_node_adornment_renderer(node_adornment_renderer(move |_, ctx, _, _| {
            if ctx.item.id != node {
                return vec![];
            }
            vec![NodeAdornment {
                role: Default::default(),
                slot: 5,
                placement: AdornmentPlacement::right_center(),
                layer: NodeLayer::Foreground,
                interactive: true,
                element: div().size(px(4.)).into_any_element(),
            }]
        }))
        .with_edge_label_renderer(edge_label_renderer(|_, ctx, _, _| {
            div().size(px(if ctx.item.label_index == 0 { 4. } else { 0. }))
        }))
        .with_layer_painter(canvas_layer_painter(|_, ctx, _, _| {
            if ctx.layer == CanvasPaintLayer::AboveForeground {
                ctx.register_host_part(
                    HostPartId(7),
                    Bounds::new(
                        ctx.bounds.origin + point(px(238.), px(128.)),
                        size(px(4.), px(4.)),
                    ),
                );
            }
        }))
    });
    vcx.read(|cx| {
        let c = canvas.read(cx);
        for (x, part) in [
            (187., CanvasPart::NodeAdornment { node, slot: 5 }),
            (205., CanvasPart::EdgeLabel { edge, slot: 0 }),
            (220., CanvasPart::Host(HostPartId(7))),
        ] {
            let hit = c.pick_detail(point(px(x), px(145.))).unwrap();
            assert_eq!(hit.part, part);
            assert_eq!(hit.bounds.unwrap().size, ViewSize::new(48., 40.));
        }
        assert_eq!(
            c.engine().hit_plan().unwrap().edge_label_bounds_at(edge, 1),
            None
        );
        assert!(!matches!(
            c.pick_detail(point(px(420.), px(130.))).unwrap().part,
            CanvasPart::EdgeLabel { .. }
        ));
    });
}
