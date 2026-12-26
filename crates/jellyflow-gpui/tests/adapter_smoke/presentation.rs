use gpui::{
    AppContext as _, Bounds, Entity, Modifiers, MouseButton, Point, Styled as _, TestAppContext,
    VisualTestContext, div, hsla, point, px,
};
use jellyflow::{
    CanvasEvent, CanvasPoint, Edge, Graph, GraphStore, HandlePosition, Node, NodeId, NodeSizing,
    ViewportTransform, ViewportTransition,
};
use jellyflow_gpui::{
    CanvasAppearance, CanvasTheme, EdgeStyle, ExternalDragPayload, FlowCanvas, FlowCanvasEvent,
    MiniMapPlacement, edge_hover_action_renderer, edge_style_resolver, node_hover_chrome_renderer,
    node_renderer, selection_overlay_renderer,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use super::support::{mount_canvas, mount_with_side_pane};

use jellyflow::{
    CanvasProfile, CanvasRect, CanvasSize, EdgeMarkerKind, MiniMapProjection, PanInertia,
    ViewInsets, ViewPoint, ViewRect, ViewSize,
};
use jellyflow_gpui::{
    CanvasBackground, CanvasChromeStyle, ConnectHandleGlyph, ConnectHandleVisualStyle,
    MiniMapNodeStyle, MiniMapStyle, StrokeCap, edge_label_renderer, minimap_style_resolver,
};

fn graph() -> (Graph, NodeId, NodeId) {
    let mut graph = Graph::new();
    let a = graph.add_node(
        Node::new("a", CanvasPoint::new(120.0, 140.0), ())
            .with_sizing(NodeSizing::fixed(160.0, 80.0)),
    );
    let b = graph.add_node(
        Node::new("b", CanvasPoint::new(600.0, 260.0), ())
            .with_sizing(NodeSizing::fixed(160.0, 80.0)),
    );
    graph.add_edge(Edge::between_nodes(a, b).with_label("link"));
    (graph, a, b)
}
fn close(a: ViewPoint, b: ViewPoint) {
    assert!(
        (a.x - b.x).abs() < 0.01 && (a.y - b.y).abs() < 0.01,
        "{a:?} vs {b:?}"
    );
}

#[gpui::test]
fn minimap_custom_panel_paints_picks_and_freezes_in_window_coordinates(cx: &mut TestAppContext) {
    let store = cx.new(|_| GraphStore::new(graph().0));
    let size = ViewSize::new(200.0, 128.0);
    let rim = hsla(0.1, 0.8, 0.7, 1.0);
    let accent = hsla(0.3, 0.8, 0.7, 1.0);
    let style = CanvasTheme::floating_minimap_light().with_top_rim(rim);
    let canvas = cx.new(move |cx| {
        let mut profile = CanvasProfile::default();
        profile.scene.minimap.insets = ViewInsets::new(23.0, 31.0, 47.0, 59.0);
        profile.scene.minimap.size = size;
        profile.scene.minimap.min_viewport = ViewSize::new(300., 200.);
        profile.scene.minimap.inner_padding_px = 21.;
        FlowCanvas::new(
            "panel",
            store,
            node_renderer(|_, _, _, _| div().size_full()),
            cx,
        )
        .with_profile(profile)
        .with_appearance(
            CanvasAppearance::default()
                .with_minimap_style(style)
                .with_minimap_show_edges(false),
        )
        .with_minimap_style_resolver(minimap_style_resolver(move |_, _, _| {
            MiniMapNodeStyle::default().with_accent_bar(accent)
        }))
    });
    let (_, mut vcx, _) = mount_with_side_pane(cx, canvas.clone());
    for (corner, x, y) in [
        (MiniMapPlacement::BottomRight, 549.0, 465.0),
        (MiniMapPlacement::TopRight, 549.0, 23.0),
        (MiniMapPlacement::BottomLeft, 59.0, 465.0),
        (MiniMapPlacement::TopLeft, 59.0, 23.0),
    ] {
        vcx.update(|_, cx| canvas.update(cx, |c, cx| c.set_minimap_placement(corner, cx)));
        vcx.refresh().unwrap();
        vcx.read(|cx| {
            let c = canvas.read(cx);
            assert_eq!(
                c.minimap_bounds(),
                Some(ViewRect::new(ViewPoint::new(x, y), size))
            );
            let engine = c.engine();
            let hits = engine.hit_plan().unwrap();
            assert_eq!(engine.minimap_panel_rect(), c.minimap_bounds());
            assert_eq!(hits.minimap_panel_rect(), c.minimap_bounds());
            assert_eq!(
                hits.pick(
                    engine.view(),
                    c.source().read(cx),
                    ViewPoint::new(x + 1.0, y + 1.0)
                ),
                jellyflow::HitTarget::MiniMap
            );
            assert_eq!(
                c.minimap_window_bounds().unwrap().origin,
                point(px(x + 120.0), px(y))
            );
        });
    }
    vcx.update(|w, _| {
        let quads = w.painted_quads();
        for color in [rim, accent] {
            assert!(
                quads
                    .iter()
                    .any(|q| q.background == gpui::solid_background(color)
                        && q.bounds.size.height.as_f32() <= 2.0 * w.scale_factor())
            );
        }
    });
    let projection = vcx.read(|cx| {
        let c = canvas.read(cx);
        let world = MiniMapProjection::world_bounds(
            c.source().read(cx),
            c.engine().view(),
            &c.current_presentation(cx),
            c.viewport_size(),
        )
        .unwrap();
        let expected = MiniMapProjection::build(world, c.minimap_bounds().unwrap(), 21.0).unwrap();
        let source = c.source().read(cx);
        let mut engine = c.engine_mut();
        let mount = engine.begin_frame(source, c.viewport_size());
        let frame = engine.finish_frame(source, mount, []);
        assert_eq!(frame.minimap_projection, Some(expected));
        expected
    });
    let first = point(px(184.0), px(64.0));
    vcx.simulate_mouse_down(first, MouseButton::Left, Modifiers::default());
    let check = |vcx: &VisualTestContext, p: Point<gpui::Pixels>| {
        vcx.read(|cx| {
            let c = canvas.read(cx);
            let expected =
                projection.minimap_to_canvas(ViewPoint::new(p.x.as_f32() - 120.0, p.y.as_f32()));
            close(
                c.viewport().screen_point_for_canvas(expected).unwrap(),
                ViewPoint::new(390.0, 320.0),
            );
        })
    };
    check(&vcx, first);
    vcx.update(|_, cx| {
        canvas.update(cx, |c, cx| {
            c.set_minimap_placement(MiniMapPlacement::BottomRight, cx)
        })
    });
    vcx.refresh().unwrap();
    assert_eq!(
        vcx.read(|cx| canvas.read(cx).minimap_bounds()),
        Some(projection.panel_rect)
    );
    let last = point(px(325.0), px(98.0));
    vcx.simulate_mouse_move(last, Some(MouseButton::Left), Modifiers::default());
    check(&vcx, last);
    vcx.simulate_mouse_up(last, MouseButton::Left, Modifiers::default());
    check(&vcx, last);
    vcx.update(|_, cx| {
        canvas.update(cx, |c, cx| {
            let mut profile = c.profile();
            profile.scene.minimap.min_viewport = ViewSize::new(1000., 900.);
            c.set_profile(profile, cx);
        })
    });
    vcx.refresh().unwrap();
    assert!(vcx.read(|cx| canvas.read(cx).minimap_window_bounds().is_none()));
}

#[gpui::test]
fn minimap_masks_interior_and_hidden_removes_native_and_public_hits(cx: &mut TestAppContext) {
    let store = cx.new(|_| GraphStore::new(graph().0));
    let accent = hsla(0.27, 0.84, 0.51, 1.0);
    let (_, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        let mut profile = CanvasProfile::default();
        profile.scene.minimap.insets = ViewInsets::all(17.);
        profile.scene.minimap.inner_padding_px = 0.;
        let style = MiniMapStyle::default().with_top_rim(hsla(0.12, 0.52, 0.4, 1.0));
        FlowCanvas::new(
            "mask",
            store,
            node_renderer(|_, _, _, _| div().size_full()),
            cx,
        )
        .with_profile(profile)
        .with_appearance(CanvasAppearance::default().with_minimap_style(style))
        .with_minimap_style_resolver(minimap_style_resolver(move |_, _, _| {
            MiniMapNodeStyle::default().with_accent_bar(accent)
        }))
    });
    let panel = vcx.read(|cx| canvas.read(cx).minimap_bounds().unwrap());
    assert_eq!(panel.origin.x + panel.size.width, 883.0);
    assert_eq!(panel.origin.y + panel.size.height, 623.0);
    vcx.update(|w, cx| {
        let c = canvas.read(cx);
        let theme = &c.appearance().theme;
        let quads = w.painted_quads();
        let mask = c.minimap_window_bounds().unwrap().scale(w.scale_factor());
        for color in [accent, theme.minimap.node, theme.minimap.viewport_fill] {
            let mut matching = quads
                .iter()
                .filter(|q| q.background == gpui::solid_background(color))
                .peekable();
            assert!(matching.peek().is_some());
            // GPUI can tighten the content mask further for rounded border strips.
            for q in matching {
                assert_eq!(
                    q.content_mask.bounds.intersect(&mask),
                    q.content_mask.bounds
                );
                if color == accent {
                    assert_eq!(q.content_mask.bounds, mask);
                }
            }
        }
        let rim = c.appearance().minimap_style.top_rim.unwrap();
        assert!(
            quads
                .iter()
                .any(|q| q.background == gpui::solid_background(rim)
                    && q.content_mask.bounds != mask)
        );
    });
    let old = panel.center().unwrap();
    for placement in [MiniMapPlacement::TopLeft, MiniMapPlacement::Hidden] {
        vcx.update(|_, cx| {
            canvas.update(cx, |c, cx| {
                let mut profile = c.profile();
                profile.scene.minimap.insets = ViewInsets::new(19.0, 35.0, 24.0, 71.0);
                c.set_profile(profile, cx);
                c.set_minimap_placement(placement, cx);
                assert_eq!(
                    c.minimap_bounds().map(|r| r.origin),
                    (placement == MiniMapPlacement::TopLeft).then_some(ViewPoint::new(71.0, 19.0))
                );
            })
        });
        vcx.refresh().unwrap();
        vcx.read(|cx| {
            let c = canvas.read(cx);
            let engine = c.engine();
            let hits = engine.hit_plan().unwrap();
            assert_eq!(hits.minimap_panel_rect(), c.minimap_bounds());
            assert_eq!(engine.minimap_panel_rect(), c.minimap_bounds());
            for pos in [old, ViewPoint::new(80.0, 30.0)] {
                assert_eq!(
                    hits.pick(engine.view(), c.source().read(cx), pos)
                        == jellyflow::HitTarget::MiniMap,
                    c.minimap_bounds().is_some_and(|r| r.contains_point(pos))
                );
            }
        });
    }
    let before = vcx.read(|cx| canvas.read(cx).viewport());
    let p = point(px(old.x), px(old.y));
    vcx.simulate_mouse_down(p, MouseButton::Left, Modifiers::default());
    vcx.simulate_mouse_up(p, MouseButton::Left, Modifiers::default());
    assert_eq!(before, vcx.read(|cx| canvas.read(cx).viewport()));
}

#[gpui::test]
fn reduce_motion_before_first_tick_reports_snap_then_settle_once(cx: &mut TestAppContext) {
    let store = cx.new(|_| GraphStore::new(graph().0));
    let (_, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        let mut profile = CanvasProfile::default();
        profile.bindings.wheel_mode = jellyflow::WheelMode::Zoom;
        profile.motion.wheel_zoom_smoothing = Some(jellyflow::ViewportTransition::seconds(0.3));
        FlowCanvas::new(
            "motion",
            store,
            node_renderer(|_, _, _, _| div().size_full()),
            cx,
        )
        .with_profile(profile)
    });
    let events = Rc::new(RefCell::new(Vec::new()));
    vcx.update(|_, cx| {
        let events = events.clone();
        cx.subscribe(&canvas, move |_, ev, _| match *ev {
            FlowCanvasEvent::Engine(CanvasEvent::ViewportChanged { viewport, origin }) => {
                events.borrow_mut().push((viewport, Some(origin)))
            }
            FlowCanvasEvent::ViewportSettled { viewport, .. } => {
                events.borrow_mut().push((viewport, None))
            }
            _ => {}
        })
        .detach();
    });
    for entry in ["render", "input", "navigate", "zoom"] {
        events.borrow_mut().clear();
        vcx.update(|_, cx| cx.set_reduce_motion(false));
        let origin = if entry == "input" {
            vcx.simulate_event(gpui::ScrollEvent {
                position: point(px(450.0), px(320.0)),
                delta: gpui::ScrollDelta::Lines(point(0.0, -3.0)),
                modifiers: Modifiers::default(),
                touch_phase: gpui::TouchPhase::Moved,
                source: gpui::ScrollSource::default(),
            });
            jellyflow::ChangeOrigin::User
        } else {
            vcx.update(|w, cx| {
                canvas.update(cx, |c, cx| {
                    c.zoom_by(1.2, Some(ViewportTransition::SPRING), w, cx)
                })
            });
            jellyflow::ChangeOrigin::Programmatic
        };
        let dest = vcx.read(|cx| {
            let c = canvas.read(cx);
            assert!(c.engine().needs_tick(), "{entry}");
            assert_ne!(c.viewport(), c.engine().viewport_destination());
            c.engine().viewport_destination()
        });
        assert!(events.borrow().is_empty());
        vcx.update(|w, cx| {
            cx.set_reduce_motion(true);
            match entry {
                "input" => {
                    w.simulate_next_frame(cx);
                }
                "navigate" => canvas.update(cx, |c, cx| c.navigate_forward(None, w, cx)),
                "zoom" => canvas.update(cx, |c, cx| c.set_zoom(dest.zoom, None, w, cx)),
                _ => {}
            }
        });
        vcx.refresh().unwrap();
        vcx.update(|w, cx| w.simulate_next_frame(cx));
        vcx.run_until_parked();
        assert_eq!(
            *events.borrow(),
            [(dest, Some(origin)), (dest, None)],
            "{entry}"
        );
        assert!(!vcx.read(|cx| canvas.read(cx).is_viewport_moving()));
    }
}

#[gpui::test]
fn safe_camera_keeps_anchor_and_settles_once_after_spring_and_coast(cx: &mut TestAppContext) {
    let (graph, a, b) = graph();
    let store = cx.new(|_| GraphStore::new(graph));
    let (_, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        let mut profile = CanvasProfile::default();
        profile.motion.pan_inertia = Some(PanInertia::crisp());
        FlowCanvas::new(
            "camera",
            store,
            node_renderer(|_, _, _, _| div().size_full()),
            cx,
        )
        .with_profile(profile)
    });
    let events = Rc::new(Cell::new(0));
    let safe = ViewInsets::new(80.0, 200.0, 40.0, 20.0);
    let center = ViewPoint::new(360.0, 340.0);
    let world = CanvasPoint::new(400.0, 250.0);
    let rect = CanvasRect::new(
        CanvasPoint::new(100.0, 100.0),
        CanvasSize::new(600.0, 300.0),
    );
    vcx.update(|w, cx| {
        cx.set_reduce_motion(false);
        let count = events.clone();
        cx.subscribe(&canvas, move |_, ev, _| {
            if matches!(ev, FlowCanvasEvent::ViewportSettled { .. }) {
                count.set(count.get() + 1)
            }
        })
        .detach();
        canvas.update(cx, |c, cx| {
            c.set_safe_insets(safe, cx);
            assert_eq!(c.safe_insets(), safe);
            assert!(c.fit_bounds_with_insets(rect, safe, Some(ViewportTransition::SPRING), w, cx));
        });
    });
    let settle = |vcx: &mut VisualTestContext, count| {
        assert_eq!(events.get(), count - 1);
        assert!(vcx.read(|cx| canvas.read(cx).is_viewport_moving()));
        for _ in 0..150 {
            if !vcx.read(|cx| canvas.read(cx).engine().needs_tick()) {
                break;
            }
            assert_eq!(events.get(), count - 1);
            vcx.executor().advance_clock(Duration::from_millis(16));
            assert!(vcx.update(|w, cx| w.simulate_next_frame(cx)) > 0);
        }
        assert!(!vcx.read(
            |cx| canvas.read(cx).is_viewport_moving() || canvas.read(cx).engine().needs_tick()
        ));
        assert_eq!(events.get(), count);
        assert_eq!(vcx.update(|w, cx| w.simulate_next_frame(cx)), 0);
    };
    settle(&mut vcx, 1);
    vcx.update(|w, cx| {
        canvas.update(cx, |c, cx| {
            c.set_zoom(1.8, Some(ViewportTransition::SPRING), w, cx)
        })
    });
    vcx.executor().advance_clock(Duration::from_millis(48));
    vcx.update(|w, cx| w.simulate_next_frame(cx));
    close(
        vcx.read(|cx| {
            canvas
                .read(cx)
                .viewport()
                .screen_point_for_canvas(world)
                .unwrap()
        }),
        center,
    );
    settle(&mut vcx, 2);
    vcx.update(|w, cx| {
        canvas.update(cx, |c, cx| {
            close(c.viewport().screen_point_for_canvas(world).unwrap(), center);
            c.zoom_by(1.2, None, w, cx);
            close(c.viewport().screen_point_for_canvas(world).unwrap(), center);
            assert!(c.fit_bounds(rect, 10.0, None, w, cx));
            assert!(c.fit_view_with_insets(safe, None, w, cx));
            assert!(c.fit_nodes_with_insets(&[a, b], safe, None, w, cx));
            c.select_node(Some(a), cx);
            assert!(c.fit_selection_with_insets(safe, None, w, cx));
            close(
                c.viewport()
                    .screen_point_for_canvas(CanvasPoint::new(200.0, 180.0))
                    .unwrap(),
                center,
            );
            assert!(c.back_to_content_with_insets(safe, None, w, cx));
            assert!(c.center_on_with_insets(world, 1.0, safe, None, w, cx));
            close(c.viewport().screen_point_for_canvas(world).unwrap(), center);
        })
    });
    events.set(0);
    let pan = |x| point(px(x), px(450.0));
    vcx.simulate_mouse_down(pan(320.0), MouseButton::Middle, Modifiers::default());
    for x in [340.0, 360.0, 380.0, 400.0] {
        vcx.executor().advance_clock(Duration::from_millis(16));
        vcx.simulate_mouse_move(pan(x), Some(MouseButton::Middle), Modifiers::default());
    }
    vcx.simulate_mouse_up(pan(400.0), MouseButton::Middle, Modifiers::default());
    let released = vcx.read(|cx| canvas.read(cx).viewport());
    settle(&mut vcx, 1);
    assert!(vcx.read(|cx| canvas.read(cx).viewport().pan.x) > released.pan.x);
}

#[gpui::test]
fn debug_scene_paints_extra_bounds_wire_endpoints_and_registered_chrome(cx: &mut TestAppContext) {
    let (graph, a, _) = graph();
    let store = cx.new(|_| GraphStore::new(graph));
    let (_, mut ui, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new(
            "debug-scene",
            store,
            node_renderer(|_, _, _, _| div().size_full()),
            cx,
        )
        .with_selection_overlay_renderer(selection_overlay_renderer(|_, _, _, _| {
            div().w(px(100.)).h(px(28.))
        }))
    });
    let extra = CanvasRect::new(CanvasPoint::new(360., 360.), CanvasSize::new(170., 80.));
    ui.update(|_, cx| {
        canvas.update(cx, |c, cx| {
            c.set_extra_content_bounds(Some(extra), cx);
            c.select_node(Some(a), cx);
            c.set_debug_overlay(jellyflow::DebugOverlayOptions::all(), cx);
        })
    });
    ui.refresh().unwrap();
    ui.update(|window, cx| {
        let c = canvas.read(cx);
        let quads = window.painted_quads();
        let outlined = |bounds: Bounds<gpui::Pixels>, color| {
            let color: gpui::Hsla = gpui::rgb(color).into();
            quads
                .iter()
                .any(|q| q.bounds == bounds.scale(window.scale_factor()) && q.border_color == color)
        };
        assert!(outlined(c.canvas_rect_to_window(extra).unwrap(), 0x16c9cb));
        let overlay = c
            .engine()
            .hit_plan()
            .unwrap()
            .overlay_debug_rects()
            .next()
            .unwrap();
        assert!(outlined(c.view_rect_to_window(overlay), 0xff58ba));
        // The graph has no explicit ports, so both dots come from the wire.
        let lime = gpui::solid_background(gpui::rgb(0xaff343));
        let mut dots = quads
            .iter()
            .filter(|q| q.background == lime)
            .map(|q| q.bounds);
        let first = dots.next().unwrap();
        assert!(dots.any(|bounds| bounds != first));
    });
}

#[gpui::test]
fn hud_occlusion_pauses_external_drag_and_safe_area_clamps_chrome(cx: &mut TestAppContext) {
    let (graph, a, _) = graph();
    let store = cx.new(|_| GraphStore::new(graph));
    let toolbar = Rc::new(Cell::new(None));
    let hover = Rc::new(Cell::new(None));
    let action = Rc::new(Cell::new(None));
    let probe = |cell: Rc<Cell<Option<Bounds<gpui::Pixels>>>>| {
        gpui::canvas(move |b, _, _| cell.set(Some(b)), |_, _, _, _| {})
            .w(px(100.0))
            .h(px(28.0))
    };
    let (_, mut vcx, canvas) = mount_canvas(cx, {
        let (toolbar, hover, action) = (toolbar.clone(), hover.clone(), action.clone());
        move |cx| {
            FlowCanvas::new(
                "hud",
                store,
                node_renderer(|_, _, _, _| div().size_full()),
                cx,
            )
            .with_spatial_preset()
            .with_selection_overlay_renderer(selection_overlay_renderer(move |_, _, _, _| {
                probe(toolbar.clone())
            }))
            .with_node_hover_chrome_renderer(node_hover_chrome_renderer(move |_, _, _, _| {
                probe(hover.clone())
            }))
            .with_edge_hover_action_renderer(edge_hover_action_renderer(move |_, _, _, _| {
                probe(action.clone())
            }))
        }
    });
    let hud = ViewRect::new(ViewPoint::new(100.0, 110.0), ViewSize::new(200.0, 120.0));
    vcx.update(|_, cx| {
        canvas.update(cx, |c, cx| {
            c.set_occluders(&[hud], cx);
            assert_eq!(c.occluders(), [hud]);
        })
    });
    let card = point(px(200.0), px(195.0));
    let before = vcx.read(|cx| canvas.read(cx).viewport());
    vcx.simulate_event(gpui::ScrollEvent {
        position: card,
        delta: gpui::ScrollDelta::Pixels(point(px(0.0), px(-100.0))),
        modifiers: Modifiers::default(),
        touch_phase: gpui::TouchPhase::Moved,
        source: gpui::ScrollSource::default(),
    });
    vcx.simulate_event(gpui::PinchEvent {
        position: card,
        delta: 0.5,
        modifiers: Modifiers::default(),
        phase: gpui::TouchPhase::Moved,
    });
    assert_eq!(vcx.read(|cx| canvas.read(cx).viewport()), before);
    vcx.simulate_click(card, Modifiers::default());
    assert!(vcx.read(|cx| canvas.read(cx).selection().nodes.is_empty()));
    vcx.update(|w, cx| {
        canvas.update(cx, |c, cx| {
            let other = point(px(680.0), px(300.0));
            assert!(
                c.update_external_drag("text", other, Modifiers::default(), w, cx)
                    .is_some()
            );
            assert!(
                c.update_external_drag("text", card, Modifiers::default(), w, cx)
                    .is_none()
            );
            assert!(c.drop_preview(cx).is_none());
            assert!(!c.engine().needs_tick());
            assert!(
                c.update_external_drag("text", other, Modifiers::default(), w, cx)
                    .is_some()
            );
            assert!(
                c.commit_external_drag(
                    ExternalDragPayload::new("text", "title").with_body("body"),
                    card,
                    Modifiers::default(),
                    w,
                    cx
                )
                .is_none()
            );
            c.set_occluders(&[], cx);
            c.update_appearance(|appearance| appearance.overlay_margin_px = 0., cx);
            c.set_safe_insets(ViewInsets::new(150.0, 0.0, 100.0, 170.0), cx);
            c.select_node(Some(a), cx);
        })
    });
    vcx.refresh().unwrap();
    let bar = toolbar.get().unwrap();
    let safe = Bounds::new(point(px(170.), px(150.)), gpui::size(px(730.), px(390.)));
    assert_eq!(safe.intersect(&bar), bar);
    assert!(!bar.intersects(&Bounds::new(
        point(px(100.), px(110.)),
        gpui::size(px(200.), px(110.))
    )));
    vcx.simulate_mouse_move(card, None, Modifiers::default());
    vcx.refresh().unwrap();
    assert_eq!(safe.intersect(&hover.get().unwrap()), hover.get().unwrap());
    assert!(!hover.get().unwrap().intersects(&toolbar.get().unwrap()));
    vcx.update(|_, cx| {
        canvas.update(cx, |c, cx| {
            c.set_safe_insets(ViewInsets::new(260.0, 0.0, 0.0, 0.0), cx)
        })
    });
    vcx.refresh().unwrap();
    vcx.simulate_mouse_move(point(px(440.0), px(240.0)), None, Modifiers::default());
    vcx.refresh().unwrap();
    let safe = Bounds::new(point(px(0.), px(260.)), gpui::size(px(900.), px(380.)));
    assert_eq!(
        safe.intersect(&action.get().unwrap()),
        action.get().unwrap()
    );
}

#[gpui::test]
fn tapered_wires_paint_custom_caps_halo_markers_and_label_geometry(cx: &mut TestAppContext) {
    let store = cx.new(|_| GraphStore::new(graph().0));
    let marker = hsla(0.03, 0.9, 0.6, 1.0);
    let label_seen = Rc::new(Cell::new(false));
    let label = label_seen.clone();
    let style = EdgeStyle::default()
        .with_taper(8.0, 1.5)
        .with_gradient(hsla(0.6, 0.7, 0.5, 1.0), hsla(0.4, 0.7, 0.5, 1.0))
        .with_halo(jellyflow_gpui::EdgeHalo::new(hsla(0.5, 0.8, 0.6, 0.25)).with_width(4.0))
        .with_cap(StrokeCap::Round)
        .with_source_marker(EdgeMarkerKind::Circle)
        .with_target_marker(EdgeMarkerKind::Arrow)
        .with_marker_scale(1.5)
        .with_marker_color(marker)
        .with_endpoint_backoff(12.0, 16.0);
    let (_, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new(
            "wire",
            store,
            node_renderer(|_, _, _, _| div().size_full()),
            cx,
        )
        .with_edge_label_renderer(edge_label_renderer(move |_, ctx, _, _| {
            assert_eq!(ctx.tangent, ctx.item.tangent);
            assert_eq!(ctx.kind, ctx.item.kind);
            assert!(ctx.tangent.is_finite());
            label.set(true);
            div()
        }))
        .with_edge_style_resolver(edge_style_resolver(move |_, _, _| style))
    });
    assert!(label_seen.get());
    vcx.update(|w, _| {
        let quads = w.painted_quads();
        let circle = quads
            .iter()
            .find(|q| {
                q.background == gpui::solid_background(marker)
                    && q.corner_radii.top_left.as_f32() > 0.0
            })
            .unwrap();
        // GPUI snaps bounds to device pixels but keeps the exact scaled corner radii.
        let width = 2.0 * circle.corner_radii.top_left.as_f32() / w.scale_factor();
        assert!((width - 11.4).abs() < 0.01);
        assert!(circle.bounds.origin.x.as_f32() / w.scale_factor() > 280.0);
    });
    for cap in [StrokeCap::Butt, StrokeCap::Square, StrokeCap::Round] {
        vcx.update(|_, cx| {
            canvas.update(cx, |c, cx| {
                c.set_edge_style_resolver(
                    Some(edge_style_resolver(move |_, _, _| {
                        let mut next = style
                            .with_cap(cap)
                            .with_dash(10.0, 8.0)
                            .without_halo()
                            .with_source_marker(EdgeMarkerKind::None);
                        next.target_color = None;
                        next
                    })),
                    cx,
                )
            })
        });
        vcx.refresh().unwrap();
        assert!(vcx.update(|w, _| {
            w.painted_quads()
                .iter()
                .all(|q| q.background != gpui::solid_background(marker))
        }));
    }
    assert!(!vcx.read(|cx| canvas.read(cx).engine().needs_tick()));
}

#[gpui::test]
fn background_and_connect_handles_follow_world_and_hover_state(cx: &mut TestAppContext) {
    let (graph, a, b) = graph();
    let store = cx.new(|_| GraphStore::new(graph));
    let major = hsla(0.9, 0.6, 0.6, 1.0);
    let theme = CanvasTheme::dark().with_grid_major(major);
    let vignette = CanvasTheme::subtle_vignette_dark();
    let appearance = CanvasAppearance::default()
        .with_theme(theme.clone())
        .with_background(
            CanvasBackground::dots(32.0, 1.0)
                .with_major_every(4)
                .with_vignette(vignette),
        )
        .with_chrome(
            CanvasChromeStyle::default()
                .with_connect_handle_visual_style(ConnectHandleVisualStyle::Progressive)
                .with_connect_handle_hover_glyph(ConnectHandleGlyph::Plus)
                .with_handle_hover_scale(1.5),
        );
    let side = Rc::new(Cell::new(None));
    let target = Rc::new(Cell::new(false));
    let (_, mut vcx, canvas) = mount_canvas(cx, {
        let side = side.clone();
        let target = target.clone();
        let appearance = appearance.clone();
        move |cx| {
            let mut c = FlowCanvas::new(
                "handles",
                store,
                node_renderer(move |_, ctx, _, _| {
                    if ctx.id() == a {
                        side.set(ctx.hovered_connect_side());
                    }
                    if ctx.id() == b {
                        target.set(ctx.is_connection_target());
                    }
                    div().size_full()
                }),
                cx,
            )
            .with_spatial_preset()
            .with_node_connect_handle_visibility(
                jellyflow::NodeConnectHandleVisibility::HoveredOrSelected,
            )
            .with_appearance(appearance);
            c.select_node(Some(a), cx);
            c
        }
    });
    vcx.update(|w, _| {
        let quads = w.painted_quads();
        let at = |x: f32, color| {
            quads.iter().any(|q| {
                q.background == gpui::solid_background(color)
                    && (q.bounds.origin.x.as_f32() + q.bounds.size.width.as_f32() * 0.5
                        - x * w.scale_factor())
                    .abs()
                        < 0.01
            })
        };
        assert!(at(128.0, major) && at(32.0, theme.surface.grid));
        let from = gpui::linear_color_stop(
            gpui::Hsla {
                a: vignette.strength,
                ..gpui::Hsla::from(gpui::rgba(u32::from_be_bytes(vignette.color)))
            },
            0.0,
        );
        let to = gpui::linear_color_stop(
            gpui::Hsla {
                a: 0.0,
                ..gpui::Hsla::from(gpui::rgba(u32::from_be_bytes(vignette.color)))
            },
            1.0,
        );
        for angle in [0.0, 90.0, 180.0, 270.0] {
            assert!(
                !quads
                    .iter()
                    .any(|q| q.background == gpui::linear_gradient(angle, from, to)),
                "vignette quads double-blend the corners"
            );
        }
    });
    let handle = point(px(296.0), px(180.0));
    vcx.simulate_mouse_move(handle, None, Modifiers::default());
    for _ in 0..24 {
        vcx.refresh().unwrap();
        vcx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        vcx.update(|w, cx| w.simulate_next_frame(cx));
    }
    vcx.refresh().unwrap();
    assert_eq!(side.get(), Some(HandlePosition::Right));
    vcx.update(|w, _| {
        let quads = w.painted_quads();
        let target = handle.scale(w.scale_factor());
        // Odd device-pixel stroke widths (e.g. 1.5 logical px = 3 device px at 2x) snap by 0.5 device px.
        let centered: Vec<_> = quads
            .iter()
            .filter(|q| {
                let c = q.bounds.center();
                (c.x.as_f32() - target.x.as_f32()).abs() <= 1.0
                    && (c.y.as_f32() - target.y.as_f32()).abs() <= 1.0
            })
            .collect();
        // A rounded quad can be split into multiple masked strips. Check both plus arms independently.
        for horizontal in [true, false] {
            assert!(centered.iter().any(|q| q.background
                == gpui::solid_background(theme.interaction.handle_fill)
                && if horizontal {
                    q.bounds.size.width > q.bounds.size.height
                } else {
                    q.bounds.size.width < q.bounds.size.height
                }));
        }
        assert!(
            centered
                .iter()
                .any(|q| (q.bounds.size.width.as_f32() - 15.0 * w.scale_factor()).abs() < 0.1)
        );
    });
    vcx.simulate_mouse_down(handle, MouseButton::Left, Modifiers::default());
    let end = point(px(602.0), px(300.0));
    vcx.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::default());
    vcx.refresh().unwrap();
    assert!(target.get());
    vcx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
    for bg in [
        CanvasBackground::lines(32.0, 1.0),
        CanvasBackground::cross(32.0, 3.0, 1.0),
        CanvasBackground::none(),
    ] {
        vcx.update(|w, cx| {
            canvas.update(cx, |c, cx| {
                c.set_appearance(
                    appearance.clone().with_background(bg.with_major_every(3)),
                    cx,
                );
                c.set_zoom(0.35, None, w, cx);
            })
        });
        vcx.refresh().unwrap();
    }
    assert!(!vcx.read(|cx| canvas.read(cx).engine().needs_tick()));
}

#[gpui::test]
fn major_grid_lines_stay_world_aligned_across_octaves(cx: &mut TestAppContext) {
    let store = cx.new(|_| GraphStore::new(Graph::new()));
    let major = hsla(0.82, 0.55, 0.5, 1.0);
    let appearance = CanvasAppearance::default()
        .with_theme(CanvasTheme::light().with_grid_major(major))
        .with_background(CanvasBackground::lines(28.0, 1.0).with_major_every(4));
    let (_, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new(
            "grid",
            store,
            node_renderer(|_: &Entity<GraphStore>, _, _, _| div()),
            cx,
        )
        .with_appearance(appearance)
        .with_minimap_placement(MiniMapPlacement::Hidden)
    });
    // A translated origin skips the first major mark. At 14 px the coarse octave
    // must be identical to the fine octave just below the threshold.
    for (zoom, alpha, spacing) in [
        (0.49999, 1.0, 28.0),
        (0.5, 1.0, 28.0),
        (0.50001, 1.0, 28.0),
        (0.75, 0.5, 21.0),
        (0.75, 0.5, 42.0),
    ] {
        vcx.update(|_, cx| {
            canvas.update(cx, |c, cx| {
                c.engine_mut().set_viewport(
                    ViewportTransform::new(CanvasPoint::new(-18.0, 8.0), zoom).unwrap(),
                );
                cx.notify();
            })
        });
        vcx.refresh().unwrap();
        vcx.update(|w, _| {
            let expected = (spacing * 4.0 - 18.0 * zoom) * w.scale_factor();
            let color = gpui::solid_background(gpui::Hsla { a: alpha, ..major });
            assert!(
                w.painted_quads().iter().any(|q| q.background == color
                    && (q.bounds.center().x.as_f32() - expected).abs() <= 0.6),
                "missing major line at {expected} for zoom {zoom}"
            );
        });
    }
}

#[test]
fn appearance_and_external_payload_builders_are_ergonomic() {
    let mut appearance = CanvasAppearance::default();
    assert_eq!(appearance.background, CanvasBackground::legacy_dots(28.));
    assert_eq!(
        CanvasProfile::default().scene.minimap.placement,
        MiniMapPlacement::BottomRight
    );

    appearance.theme = CanvasTheme::dark();
    assert!(appearance.theme.surface.background.l < 0.25);

    let light = CanvasTheme::light();
    assert!(light.surface.background.l > 0.9);

    let payload = ExternalDragPayload::new("p1", "Section 2.1")
        .with_body("Measured variable height")
        .with_source_ref("p. 4, para 2");
    assert_eq!(payload.id, "p1");
    assert_eq!(payload.source_ref.as_deref(), Some("p. 4, para 2"));
}
