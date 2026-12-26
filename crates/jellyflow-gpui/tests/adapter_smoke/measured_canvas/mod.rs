use gpui::{
    AppContext as _, Bounds, Context, Entity, Focusable as _, IntoElement, Keystroke, Modifiers,
    MouseButton, Styled as _, TestAppContext, VisualTestContext, div, hsla, point, px, size,
};
use jellyflow::{CanvasEvent, CanvasPoint, Edge, Graph, GraphStore, Node, NodeSizing};
use jellyflow_gpui::{
    CanvasAppearance, CanvasTheme, DropPreviewOverlay, EdgeStyle, FlowCanvas, FlowCanvasEvent,
    MiniMapPlacement, drop_preview_renderer, edge_style_resolver, node_renderer,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::support::secondary_keystroke;

mod retained;

use super::support::mount_canvas as open_canvas;
use jellyflow_gpui::{
    CanvasPaintLayer, NodeAdornment, TextSelectionHost, canvas_layer_painter, edge_label_renderer,
    node_adornment_renderer,
};
fn command(key: &str) -> Keystroke {
    secondary_keystroke(key, false)
}
use jellyflow_gpui::{CanvasPart, HostPartId, RevealOutcome};

fn observe_events(
    vcx: &mut VisualTestContext,
    canvas: &Entity<FlowCanvas<GraphStore>>,
) -> Rc<RefCell<Vec<FlowCanvasEvent>>> {
    let events = Rc::new(RefCell::new(Vec::new()));
    vcx.update(|_, cx| {
        let events = events.clone();
        cx.subscribe(canvas, move |_, event: &FlowCanvasEvent, _| {
            events.borrow_mut().push(event.clone())
        })
        .detach();
    });
    events
}

#[gpui::test]
fn label_clicks_and_menus_preserve_the_measured_slot(cx: &mut TestAppContext) {
    use jellyflow::{EdgeLabel, EdgeLabelPlacement};
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(Node::new("a", CanvasPoint::new(20., 100.), ()));
    let b = graph.add_node(Node::new("b", CanvasPoint::new(640., 100.), ()));
    let anchor = |x| EdgeLabelPlacement::canvas_point(CanvasPoint::new(x, 240.));
    let edge = graph.add_edge(
        Edge::between_nodes(a, b)
            .with_label("first")
            .with_label_placement(anchor(280.))
            .with_extra_label(EdgeLabel::new("second").with_placement(anchor(480.))),
    );
    let source = cx.new(|_| GraphStore::new(graph));
    let (_, mut vcx, canvas) = open_canvas(cx, move |cx| {
        FlowCanvas::new(
            "label-slots",
            source,
            node_renderer(|_, _, _, _| div().size_full()),
            cx,
        )
        .with_context_menu(true)
        .with_edge_label_renderer(edge_label_renderer(|_, _, _, _| {
            div().w(px(60.)).h(px(24.))
        }))
    });
    let events = observe_events(&mut vcx, &canvas);
    for (slot, x) in [300., 500.].into_iter().enumerate() {
        let pos = point(px(x), px(240.));
        let part = CanvasPart::EdgeLabel { edge, slot };
        vcx.simulate_mouse_move(pos, None, Modifiers::default());
        vcx.refresh().unwrap();
        vcx.read(|cx| {
            let c = canvas.read(cx);
            assert_eq!(c.hovered_part(), Some(part));
            let hit = c.pick_detail(pos).unwrap();
            assert_eq!(hit.part, part);
            assert_eq!(hit.bounds.unwrap().size.width, 60.);
        });
        events.borrow_mut().clear();
        let mods = Modifiers {
            shift: true,
            ..Default::default()
        };
        for _ in 0..2 {
            vcx.simulate_click(pos, mods);
            vcx.refresh().unwrap();
        }
        vcx.simulate_mouse_down(pos, MouseButton::Right, Modifiers::default());
        vcx.simulate_mouse_up(pos, MouseButton::Right, Modifiers::default());
        let events = events.borrow();
        let clicks: Vec<_> = events
            .iter()
            .filter_map(|event| match event {
                FlowCanvasEvent::EdgeLabelClicked {
                    edge,
                    slot,
                    canvas_pos,
                    modifiers,
                } => Some((*edge, *slot, *canvas_pos, modifiers.shift)),
                _ => None,
            })
            .collect();
        assert_eq!(clicks, [(edge, slot, CanvasPoint::new(x, 240.), true); 2]);
        assert!(events.iter().any(|e| matches!(
            e,
            FlowCanvasEvent::EdgeLabelDoubleClicked { edge: id, slot: index, .. }
                if *id == edge && *index == slot
        )));
        assert!(events.iter().any(|e| matches!(
            e,
            FlowCanvasEvent::ContextMenu(request)
                if request.part == part && request.target == jellyflow::HitTarget::Edge(edge)
        )));
    }
}

#[gpui::test]
fn host_parts_share_frame_order_and_survive_press_redraw(cx: &mut TestAppContext) {
    let mut graph: Graph = Graph::new();
    let node = graph.add_node(
        Node::new("card", CanvasPoint::new(100., 100.), ())
            .with_sizing(NodeSizing::fixed(200., 100.)),
    );
    let source = cx.new(|_| GraphStore::new(graph));
    let (_, mut vcx, canvas) = open_canvas(cx, move |cx| {
        FlowCanvas::new(
            "host-parts",
            source,
            node_renderer(|_, _, _, _| div().size_full()),
            cx,
        )
        .with_layer_painter(canvas_layer_painter(|_, ctx, _, _| {
            let (id, x) = match ctx.layer {
                CanvasPaintLayer::AboveBackdrop => (HostPartId(10), 50.),
                CanvasPaintLayer::AboveForeground => (HostPartId(20), 200.),
                _ => return,
            };
            let rect = gpui::Bounds::new(
                ctx.bounds.origin + point(px(x), px(120.)),
                size(px(250.), px(60.)),
            );
            ctx.register_host_part(id, rect);
        }))
    });
    let events = observe_events(&mut vcx, &canvas);
    let at = |x| point(px(x), px(150.));
    assert_eq!(
        vcx.read(|cx| canvas.read(cx).pick_detail(at(150.)).unwrap().part),
        CanvasPart::Node(node)
    );
    for (x, id) in [(75., HostPartId(10)), (250., HostPartId(20))] {
        let pos = at(x);
        vcx.simulate_mouse_move(pos, None, Modifiers::default());
        vcx.refresh().unwrap();
        vcx.read(|cx| {
            let c = canvas.read(cx);
            assert_eq!(c.hovered_part(), Some(CanvasPart::Host(id)));
            assert_eq!(c.pick_detail(pos).unwrap().part, CanvasPart::Host(id));
        });
        events.borrow_mut().clear();
        for _ in 0..2 {
            vcx.simulate_mouse_down(pos, MouseButton::Left, Modifiers::default());
            vcx.refresh().unwrap();
            vcx.simulate_mouse_up(pos, MouseButton::Left, Modifiers::default());
            vcx.refresh().unwrap();
        }
        let events = events.borrow();
        let clicks = events.iter().filter(|e| {
            matches!(
                e,
                FlowCanvasEvent::HostPartClicked { part, canvas_pos, .. }
                    if *part == id && *canvas_pos == CanvasPoint::new(x, 150.)
            )
        });
        assert_eq!(clicks.count(), 2);
        assert!(events.iter().any(|e| matches!(
            e, FlowCanvasEvent::HostPartDoubleClicked { part, .. } if *part == id
        )));
    }
    vcx.update(|_, cx| canvas.update(cx, |c, cx| c.set_layer_painter(None, cx)));
    vcx.refresh().unwrap();
    vcx.read(|cx| {
        let c = canvas.read(cx);
        assert_eq!(
            c.pick_detail(at(250.)).unwrap().part,
            CanvasPart::Node(node)
        );
        assert_ne!(c.hovered_part(), Some(CanvasPart::Host(HostPartId(20))));
    });
}

#[gpui::test]
fn wheel_sources_keep_the_start_owner_until_end_or_blur(cx: &mut TestAppContext) {
    use gpui::{
        ScrollDelta, ScrollEvent,
        TouchPhase::{Ended, Moved, Started},
    };
    use jellyflow::{ViewPoint, ViewRect, ViewSize};
    let source: Entity<GraphStore> = cx.new(|_| GraphStore::new(Graph::new()));
    let (_, mut vcx, canvas) = open_canvas(cx, move |cx| {
        let mut profile = jellyflow::CanvasProfile::default();
        profile.motion.wheel_zoom_smoothing = None;
        FlowCanvas::new("wheel", source, node_renderer(|_, _, _, _| div()), cx)
            .with_profile(profile)
    });
    vcx.update(|window, _| window.activate_window());
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        window.focus(&canvas.read(cx).focus_handle(cx), cx);
        canvas.update(cx, |c, cx| {
            c.set_occluders(
                &[ViewRect::new(
                    ViewPoint::default(),
                    ViewSize::new(160., 400.),
                )],
                cx,
            )
        });
    });
    vcx.refresh().unwrap();
    let panel = point(px(60.), px(150.));
    let free = point(px(300.), px(150.));
    let wheel = |position, touch_phase, delta| ScrollEvent {
        position,
        touch_phase,
        delta,
        modifiers: Modifiers::default(),
        source: gpui::ScrollSource::default(),
    };
    let pixels = |y| ScrollDelta::Pixels(point(px(0.), px(y)));
    let viewport = |vcx: &VisualTestContext| vcx.read(|cx| canvas.read(cx).viewport());
    let initial = viewport(&vcx);
    vcx.simulate_event(wheel(panel, Started, pixels(0.)));
    vcx.simulate_event(wheel(free, Moved, pixels(10.)));
    assert_eq!(viewport(&vcx), initial);
    vcx.simulate_event(wheel(free, Ended, pixels(0.)));
    vcx.simulate_event(wheel(free, Started, pixels(10.)));
    vcx.simulate_event(wheel(panel, Moved, pixels(15.)));
    assert_eq!(viewport(&vcx).pan.y, 25.);
    assert_eq!(viewport(&vcx).zoom, initial.zoom);
    vcx.simulate_event(wheel(panel, Ended, pixels(0.)));
    vcx.simulate_event(wheel(panel, Moved, pixels(10.)));
    assert_eq!(viewport(&vcx).pan.y, 25.);
    vcx.update(|window, cx| window.blur(cx));
    vcx.refresh().unwrap();
    vcx.simulate_event(wheel(free, Moved, ScrollDelta::Lines(point(0., 1.))));
    assert!(viewport(&vcx).zoom > initial.zoom);

    let zoomed = viewport(&vcx);
    vcx.deactivate_window();
    vcx.simulate_event(wheel(panel, Moved, pixels(10.)));
    assert_eq!(viewport(&vcx), zoomed);
}

#[gpui::test]
fn child_wheel_and_pinch_blocks_are_independent(cx: &mut TestAppContext) {
    use gpui::{PinchEvent, ScrollDelta, ScrollEvent, TouchPhase};
    let mut graph: Graph = Graph::new();
    let first = graph.add_node(
        Node::new("first", CanvasPoint::new(80., 100.), ())
            .with_sizing(NodeSizing::fixed(160., 80.)),
    );
    graph.add_node(
        Node::new("second", CanvasPoint::new(350., 100.), ())
            .with_sizing(NodeSizing::fixed(160., 80.)),
    );
    let source = cx.new(|_| GraphStore::new(graph));
    let (_, mut vcx, canvas) = open_canvas(cx, move |cx| {
        FlowCanvas::new(
            "child-axes",
            source,
            node_renderer(move |_, ctx, _, _| {
                let body = div().w(px(160.)).h(px(80.));
                if ctx.id() == first {
                    ctx.nowheel(body)
                } else {
                    ctx.nopinch(body)
                }
            }),
            cx,
        )
    });
    let a = point(px(150.), px(140.));
    let b = point(px(420.), px(140.));
    let wheel = |position, touch_phase| ScrollEvent {
        position,
        touch_phase,
        delta: ScrollDelta::Pixels(point(px(0.), px(5.))),
        modifiers: Modifiers::default(),
        source: gpui::ScrollSource::default(),
    };
    let pinch = |position, phase| PinchEvent {
        position,
        phase,
        delta: 0.1,
        modifiers: Modifiers::default(),
    };
    vcx.simulate_event(wheel(a, TouchPhase::Started));
    vcx.simulate_event(wheel(b, TouchPhase::Moved));
    vcx.simulate_event(wheel(b, TouchPhase::Ended));
    assert_eq!(vcx.read(|cx| canvas.read(cx).viewport().pan.y), 0.);
    vcx.simulate_event(wheel(b, TouchPhase::Started));
    vcx.simulate_event(wheel(a, TouchPhase::Ended));
    assert_eq!(vcx.read(|cx| canvas.read(cx).viewport().pan.y), 10.);
    vcx.simulate_event(pinch(b, TouchPhase::Started));
    vcx.simulate_event(pinch(a, TouchPhase::Ended));
    assert_eq!(vcx.read(|cx| canvas.read(cx).viewport().zoom), 1.);
    vcx.simulate_event(pinch(a, TouchPhase::Started));
    vcx.simulate_event(pinch(b, TouchPhase::Ended));
    assert!((vcx.read(|cx| canvas.read(cx).viewport().zoom) - 1.21).abs() < 0.001);
}

#[gpui::test]
fn checked_reveal_rejects_a_stale_camera_without_moving_it(cx: &mut TestAppContext) {
    let mut graph: Graph = Graph::new();
    let node = graph.add_node(
        Node::new("distant", CanvasPoint::new(1600., 120.), ())
            .with_sizing(NodeSizing::fixed(140., 60.)),
    );
    let source = cx.new(|_| GraphStore::new(graph));
    let (_, mut vcx, canvas) = open_canvas(cx, move |cx| {
        FlowCanvas::new(
            "checked-reveal",
            source,
            node_renderer(|_, _, _, _| div()),
            cx,
        )
    });
    vcx.update(|window, cx| {
        canvas.update(cx, |c, cx| {
            let target = jellyflow::RevealTarget::Node(node);
            let plan = c.plan_reveal(target, Default::default(), cx).unwrap();
            c.set_zoom(1.2, None, window, cx);
            let before = c.viewport();
            assert_eq!(
                c.apply_reveal_checked(&plan, None, cx),
                RevealOutcome::Stale
            );
            assert_eq!(c.viewport(), before);
            let fresh = c.plan_reveal(target, Default::default(), cx).unwrap();
            assert_eq!(
                c.apply_reveal_checked(&fresh, None, cx),
                RevealOutcome::Revealed
            );
            assert_eq!(c.viewport(), fresh.target_viewport);
        })
    });
}

#[gpui::test]
fn measured_labels_and_knockout_share_the_final_frame(cx: &mut TestAppContext) {
    use jellyflow::{EdgeLabel, EdgeLabelPlacement, ViewPoint};
    for bad in [-1., f32::NAN, f32::INFINITY] {
        assert_eq!(
            EdgeStyle::default().with_label_knockout(bad).label_knockout,
            jellyflow::LabelKnockout::Disabled
        );
    }
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(
        Node::new("a", CanvasPoint::new(40., 100.), ()).with_sizing(NodeSizing::fixed(100., 60.)),
    );
    let b = graph.add_node(
        Node::new("b", CanvasPoint::new(600., 100.), ()).with_sizing(NodeSizing::fixed(100., 60.)),
    );
    let anchor = |x| EdgeLabelPlacement::canvas_point(CanvasPoint::new(x, 130.));
    let edge = graph.add_edge(
        Edge::between_nodes(a, b)
            .with_label("first")
            .with_label_placement(anchor(230.))
            .with_extra_label(EdgeLabel::new("second").with_placement(anchor(440.)))
            .with_extra_label(EdgeLabel::new("empty").with_placement(anchor(520.))),
    );
    let source = cx.new(|_| GraphStore::new(graph));
    let cover = Rc::new(Cell::new(false));
    let covered = cover.clone();
    let (_, mut vcx, canvas) = open_canvas(cx, move |cx| {
        FlowCanvas::new(
            "label-hits",
            source,
            node_renderer(|_, _, _, _| div().size_full()),
            cx,
        )
        .with_edge_label_renderer(edge_label_renderer(move |_, label, _, _| {
            let i = label.item.label_index;
            assert_eq!(
                label.label.as_deref(),
                Some(["first", "second", "empty"][i])
            );
            if i == 2 {
                return div().size(px(0.));
            }
            if covered.get() {
                div().size(px(1800.))
            } else {
                div().w(px(50.)).h(px(22.))
            }
        }))
        .with_edge_style_resolver(edge_style_resolver(|_, _, _| {
            EdgeStyle::default()
                .with_label_knockout(3.)
                .with_taper(10., 2.)
                .with_gradient(hsla(0., 1., 0.5, 1.), hsla(0.6, 1., 0.5, 1.))
                .with_halo(jellyflow_gpui::EdgeHalo::new(hsla(0.2, 1., 0.5, 0.4)).with_width(5.))
                .with_dash(12., 4.)
                .with_animated(true)
                .with_speed(36.)
        }))
    });
    vcx.read(|cx| {
        let c = canvas.read(cx);
        let engine = c.engine();
        let plan = engine.hit_plan().unwrap();
        assert_eq!(plan.all_edge_label_bounds().len(), 2);
        for (index, x) in [230., 440.].into_iter().enumerate() {
            let rect = plan.edge_label_bounds_at(edge, index).unwrap();
            assert_eq!(Some(rect), engine.edge_label_bounds_at(edge, index));
            assert_eq!(rect.center(), Some(ViewPoint::new(x, 130.)));
            assert_eq!(rect.size.width, 50.);
        }
        assert!(plan.edge_label_bounds_at(edge, 2).is_none());
    });
    // Drain pending geometry and native selection-layer callbacks before comparing frames.
    let mut callbacks = |occluded, reduced| {
        cover.set(occluded);
        vcx.update(|_, cx| {
            cx.set_reduce_motion(reduced);
            canvas.update(cx, |_, cx| cx.notify());
        });
        vcx.refresh().unwrap();
        vcx.update(|window, cx| window.simulate_next_frame(cx));
        vcx.refresh().unwrap();
        vcx.update(|window, cx| window.simulate_next_frame(cx))
    };
    let moving = callbacks(false, false);
    let hidden = callbacks(true, false);
    let reduced = callbacks(false, true);
    assert_eq!(hidden, reduced);
    assert_eq!(moving, hidden + 1);
}

#[gpui::test]
fn border_adornments_leave_body_size_and_handle_priority_intact(cx: &mut TestAppContext) {
    use jellyflow::{AdornmentPlacement, CanvasSize, HitTarget, NodeLayer, ViewPoint};
    let mut graph: Graph = Graph::new();
    let id = graph.add_node(
        Node::new("body", CanvasPoint::new(100., 100.), ())
            .with_sizing(NodeSizing::auto())
            .with_resizable(true),
    );
    let source = cx.new(|_| GraphStore::new(graph));
    let (_, mut vcx, canvas) = open_canvas(cx, move |cx| {
        FlowCanvas::new(
            "adornment",
            source,
            node_renderer(|_, _, _, _| div().w(px(160.)).h(px(80.))),
            cx,
        )
        .with_spatial_preset()
        .with_node_connect_handle_visibility(
            jellyflow::NodeConnectHandleVisibility::HoveredOrSelected,
        )
        .with_node_adornment_renderer(node_adornment_renderer(move |_, ctx, _, _| {
            assert_ne!(ctx.item.layer, NodeLayer::MeasureOnly);
            assert_eq!(ctx.item.screen_rect().size.width, 160.);
            vec![NodeAdornment {
                role: Default::default(),
                slot: 7,
                placement: AdornmentPlacement::right_center(),
                layer: NodeLayer::Foreground,
                interactive: true,
                element: div().w(px(94.)).h(px(108.)).into_any_element(),
            }]
        }))
    });
    let clicks = Rc::new(Cell::new(0));
    vcx.update(|_, cx| {
        let clicks = clicks.clone();
        cx.subscribe(&canvas, move |_, event, _| {
            if let FlowCanvasEvent::Engine(CanvasEvent::NodeAdornmentClicked { node, slot: 7 }) =
                event
            {
                assert_eq!(*node, id);
                clicks.set(clicks.get() + 1);
            }
        })
        .detach();
    });
    vcx.simulate_click(point(px(244.), px(124.)), Modifiers::default());
    assert_eq!(clicks.get(), 1);
    vcx.update(|_, cx| {
        canvas.update(cx, |c, cx| {
            assert_eq!(
                c.engine().view().node_size(id),
                Some(CanvasSize::new(160., 80.))
            );
            assert_eq!(
                c.source().read(cx).graph().nodes[&id].pos,
                CanvasPoint::new(100., 100.)
            );
            assert!(!c.has_active_gesture());
            c.select_node(Some(id), cx);
        })
    });
    vcx.refresh().unwrap();
    vcx.read(|cx| {
        let c = canvas.read(cx);
        let engine = c.engine();
        let plan = engine.hit_plan().unwrap();
        let pick = |x, y| plan.pick(engine.view(), c.source().read(cx), ViewPoint::new(x, y));
        let connection = c.profile().connection;
        let offset = connection
            .node_connect_handle_offset_px
            .max(connection.node_connect_handle_hit_radius_px + 1.);
        assert_eq!(pick(244., 124.), HitTarget::NodeAdornment(id, 7));
        assert!(matches!(pick(260., 100.), HitTarget::Resize(..)));
        assert!(matches!(pick(260. + offset, 140.), HitTarget::Connect(..)));
    });
}

#[gpui::test]
fn layer_painter_and_badge_see_live_member_hull(cx: &mut TestAppContext) {
    use jellyflow::{CanvasRect, CanvasSize, HullOptions};
    let mut graph: Graph = Graph::new();
    let owner = graph.add_node(Node::container_frame(
        "group",
        CanvasRect::new(CanvasPoint::new(60., 70.), CanvasSize::new(580., 400.)),
        (),
    ));
    graph.add_node(
        Node::new("member", CanvasPoint::new(140., 120.), ())
            .with_sizing(NodeSizing::fixed(160., 80.))
            .with_container(owner),
    );
    let source = cx.new(|_| GraphStore::new(graph));
    let live = Rc::new(Cell::new(None));
    let draw = live.clone();
    let anchor = Rc::new(Cell::new(None));
    let badge = anchor.clone();
    let (_, mut vcx, canvas) = open_canvas(cx, move |cx| {
        let mut c = FlowCanvas::new(
            "hulls",
            source,
            node_renderer(|_, _, _, _| div().size_full()),
            cx,
        )
        .with_node_adornment_renderer(node_adornment_renderer(move |_, context, _, _| {
            if context.item.id == owner {
                badge.set(context.hull_top_right);
            }
            vec![]
        }))
        .with_layer_painter(canvas_layer_painter(move |_, frame, window, _| {
            let hull = frame.container_hull(owner).unwrap();
            let corner = frame
                .viewport
                .screen_point_for_canvas(hull.top_right_anchor());
            draw.set(corner);
            let color = hsla(0.6, 0.7, 0.5, 0.5);
            frame.paint_path_commands(
                window,
                hull.path(),
                Some(color),
                Some((color, 2.)),
                (frame.layer() == CanvasPaintLayer::AboveBackdrop).then_some((6., 4.)),
            );
        }));
        assert!(c.set_container_hull(owner, Some(HullOptions::new(12., 8.)), cx));
        c
    });
    let before = live.get().unwrap();
    assert_eq!(live.get(), anchor.get());
    let resting = vcx.read(|cx| canvas.read(cx).container_hull(owner).unwrap());
    let start = point(px(200.), px(160.));
    let end = point(px(280.), px(190.));
    vcx.simulate_mouse_move(start, None, Modifiers::default());
    vcx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    vcx.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::default());
    vcx.refresh().unwrap();
    assert_eq!(live.get(), anchor.get());
    assert!(live.get().unwrap().x > before.x + 60.);
    assert_eq!(
        vcx.read(|cx| canvas.read(cx).container_hull(owner)),
        Some(resting)
    );
    vcx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
}

#[gpui::test]
fn native_text_drives_cursor_and_owns_whitespace_copy(cx: &mut TestAppContext) {
    use gpui::{App, Bounds, ClipboardItem, CursorStyle, Pixels, Point, Window};
    use jellyflow::TextDragPolicy;
    struct Host(Rc<Cell<bool>>);
    impl TextSelectionHost for Host {
        fn is_selectable_at(&self, position: Point<Pixels>, _: &Window, _: &mut App) -> bool {
            position.x < px(210.)
        }
        fn has_owned_text_selection(
            &self,
            bounds: Bounds<Pixels>,
            _: &mut Window,
            _: &mut App,
        ) -> bool {
            self.0.get() && bounds.contains(&point(px(150.), px(130.)))
        }
        fn selected_text(&self, _: &mut Window, _: &mut App) -> String {
            " \t  ".into()
        }
        fn clear(&self, _: &mut Window, _: &mut App) {
            self.0.set(false);
        }
    }
    let mut graph: Graph = Graph::new();
    let id = graph.add_node(
        Node::new("text", CanvasPoint::new(100., 100.), ())
            .with_sizing(NodeSizing::fixed(180., 80.)),
    );
    let store = cx.new(|_| GraphStore::new(graph));
    let selected = Rc::new(Cell::new(false));
    let host = Host(selected.clone());
    let (window, mut vcx, canvas) = open_canvas(cx, move |cx| {
        let canvas = FlowCanvas::new(
            "native",
            store,
            node_renderer(|_, _, _, _| div().size_full()),
            cx,
        )
        .with_text_selection_host(host);
        let mut profile = canvas.profile();
        profile.text = TextDragPolicy::SelectWhenSelected;
        canvas.with_profile(profile)
    });
    vcx.update(|w, cx| w.focus(&canvas.read(cx).focus_handle(cx), cx));
    vcx.simulate_mouse_move(point(px(150.), px(130.)), None, Modifiers::default());
    let cursor = |vcx: &VisualTestContext| vcx.read(|cx| canvas.read(cx).cursor_style());
    assert_ne!(cursor(&vcx), CursorStyle::IBeam);
    vcx.update(|_, cx| canvas.update(cx, |c, cx| c.select_node(Some(id), cx)));
    assert_eq!(cursor(&vcx), CursorStyle::IBeam);
    vcx.simulate_event(gpui::KeyDownEvent {
        keystroke: Keystroke::parse("space").unwrap(),
        is_held: false,
        prefer_character_input: false,
    });
    assert_ne!(cursor(&vcx), CursorStyle::IBeam);
    vcx.simulate_event(gpui::KeyUpEvent {
        keystroke: Keystroke::parse("space").unwrap(),
    });
    assert_eq!(cursor(&vcx), CursorStyle::IBeam);
    vcx.update(|w, cx| {
        canvas.update(cx, |c, cx| {
            let mut profile = c.profile();
            profile.text = TextDragPolicy::SelectWithModifier;
            c.set_profile(profile, cx);
            c.sync_modifiers(
                Modifiers {
                    alt: true,
                    ..Default::default()
                },
                w,
                cx,
            );
        })
    });
    assert_eq!(cursor(&vcx), CursorStyle::IBeam);
    vcx.update(|w, cx| canvas.update(cx, |c, cx| c.sync_modifiers(Modifiers::default(), w, cx)));
    assert_ne!(cursor(&vcx), CursorStyle::IBeam);
    selected.set(true);
    assert!(vcx.update(|w, cx| canvas.update(cx, |c, cx| c.has_text_selection(w, cx))));
    vcx.update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string("old".into())));
    vcx.dispatch_keystroke(window, command("c"));
    assert_eq!(
        vcx.read(|cx| cx.read_from_clipboard().unwrap().text())
            .as_deref(),
        Some(" \t  ")
    );
    vcx.dispatch_keystroke(window, command("x"));
    assert!(vcx.read(|cx| {
        canvas
            .read(cx)
            .source()
            .read(cx)
            .graph()
            .nodes
            .contains_key(&id)
    }));
    vcx.dispatch_keystroke(window, Keystroke::parse("escape").unwrap());
    assert!(!selected.get());
    assert!(vcx.read(|cx| canvas.read(cx).selection().nodes.contains(&id)));
}

#[gpui::test]
fn cut_and_paste_arbitrate_native_and_graph_clipboards(cx: &mut TestAppContext) {
    let mut graph: Graph = Graph::new();
    let id = graph.add_node(Node::new("a", CanvasPoint::new(100., 100.), ()));
    let source = cx.new(|_| GraphStore::new(graph));
    let (window, mut vcx, canvas) = open_canvas(cx, move |cx| {
        FlowCanvas::new(
            "cut",
            source,
            node_renderer(|_, _, _, _| div().size_full()),
            cx,
        )
    });
    let events = Rc::new(RefCell::new(Vec::new()));
    vcx.update(|w, cx| {
        let events = events.clone();
        cx.subscribe(&canvas, move |_, event, _| {
            events.borrow_mut().push(event.clone())
        })
        .detach();
        w.focus(&canvas.read(cx).focus_handle(cx), cx);
    });
    vcx.dispatch_keystroke(window, command("v"));
    assert!(events.borrow().iter().any(|event| matches!(event,
        FlowCanvasEvent::PasteRequested(request) if !request.has_graph_clipboard && request.text.is_none()
    )));
    events.borrow_mut().clear();
    vcx.update(|_, cx| {
        canvas.update(cx, |c, cx| {
            c.select_node(Some(id), cx);
            c.begin_edit(id, cx);
        });
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("old".into()));
    });
    vcx.dispatch_keystroke(window, command("x"));
    assert_eq!(
        vcx.read(|cx| canvas.read(cx).source().read(cx).graph().nodes.len()),
        1
    );
    vcx.update(|w, cx| canvas.update(cx, |c, cx| c.end_edit(w, cx)));
    vcx.dispatch_keystroke(window, command("x"));
    assert!(vcx.read(|cx| canvas.read(cx).source().read(cx).graph().nodes.is_empty()));
    vcx.dispatch_keystroke(window, command("v"));
    assert_eq!(
        vcx.read(|cx| canvas.read(cx).source().read(cx).graph().nodes.len()),
        1
    );
    vcx.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(" new ".into())));
    vcx.dispatch_keystroke(window, command("v"));
    let requests: Vec<_> = events
        .borrow()
        .iter()
        .filter_map(|event| match event {
            FlowCanvasEvent::PasteRequested(request) => Some(request.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].text.as_deref(), Some(" new "));
    assert!(requests[0].has_graph_clipboard);
    assert!(
        vcx.update(|w, cx| canvas.update(cx, |c, cx| c.paste_clipboard(
            CanvasPoint::new(10., 20.),
            w,
            cx
        )))
    );
    assert_eq!(
        events
            .borrow()
            .iter()
            .filter(|e| matches!(
                e,
                FlowCanvasEvent::Engine(CanvasEvent::ClipboardPasted { .. })
            ))
            .count(),
        2
    );
    assert_eq!(
        vcx.read(|cx| canvas.read(cx).source().read(cx).graph().nodes.len()),
        2
    );
}

#[gpui::test]
fn read_only_source_preserves_duplicate_rejection(cx: &mut TestAppContext) {
    let mut graph: Graph = Graph::new();
    let id = graph.add_node(Node::new("a", CanvasPoint::new(100., 100.), ()));
    let source = cx.new(|_| jellyflow::ReadOnly::new(GraphStore::new(graph)));
    let (_, mut vcx, canvas) = open_canvas(cx, move |cx| {
        FlowCanvas::new(
            "read-only",
            source,
            node_renderer(|_, _, _, _| div().size_full()),
            cx,
        )
    });
    let rejected = Rc::new(Cell::new(false));
    vcx.update(|window, cx| {
        let observed = rejected.clone();
        cx.subscribe(&canvas, move |_, e, _| {
            if matches!(
                e,
                FlowCanvasEvent::MutationRejected(jellyflow::CommitError::ReadOnly)
            ) {
                observed.set(true);
            }
        })
        .detach();
        canvas.update(cx, |c, cx| {
            assert!(c.select_node(Some(id), cx));
            assert!(!c.duplicate_selection(CanvasPoint::new(10., 10.), window, cx));
        });
    });
    assert!(rejected.get());
}
