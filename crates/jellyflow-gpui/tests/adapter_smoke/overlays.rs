use gpui::{
    AppContext as _, Bounds, Entity, InteractiveElement as _, Keystroke, Modifiers, MouseButton,
    ParentElement as _, Point, StatefulInteractiveElement as _, Styled as _, TestAppContext, div,
    point, px, size,
};
use jellyflow::{CanvasPoint, Edge, Graph, GraphStore, Node, NodeSizing, ViewportTransform};
use jellyflow_gpui::{
    FlowCanvas, edge_hover_action_renderer, node_hover_chrome_renderer, node_renderer,
    selection_overlay_renderer,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::support::{mount_canvas, mount_with_side_pane};

#[gpui::test]
fn screen_space_chrome_clamps_and_handles_clicks_without_measuring_nodes(cx: &mut TestAppContext) {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(Node::new("card", CanvasPoint::new(24.0, 12.0), ()));
    let b = graph.add_node(Node::new("card", CanvasPoint::new(324.0, 12.0), ()));
    let edge = graph.add_edge(Edge::between_nodes(a, b).with_route(jellyflow::EdgeRoute::Straight));
    let store = cx.new(|_| GraphStore::new(graph));
    let renderer =
        node_renderer(|_src: &Entity<GraphStore>, _, _, _| div().w(px(120.0)).h(px(64.0)));
    let toolbar_bounds = Rc::new(Cell::new(None::<Bounds<gpui::Pixels>>));
    let toolbar_clicks = Rc::new(Cell::new(0));
    let edge_clicks = Rc::new(Cell::new(0));
    let node_chrome = Rc::new(Cell::new(None));
    let (_, mut vcx, canvas) = mount_canvas(cx, {
        let toolbar_bounds = toolbar_bounds.clone();
        let toolbar_clicks = toolbar_clicks.clone();
        let edge_clicks = edge_clicks.clone();
        let node_chrome = node_chrome.clone();
        move |cx| {
            let canvas = cx.entity().downgrade();
            FlowCanvas::new("screen-chrome", store, renderer, cx)
                .with_selection_overlay_renderer(selection_overlay_renderer(
                    move |_, ctx, _, app| {
                        let canvas = canvas.upgrade().unwrap();
                        assert!(
                            canvas
                                .read(app)
                                .engine()
                                .view()
                                .selection()
                                .nodes
                                .contains(&a)
                        );
                        assert_eq!(ctx.selected_nodes, [a]);
                        assert_eq!(ctx.zoom, 1.0);
                        assert_eq!(ctx.bounds.size, jellyflow::ViewSize::new(120.0, 64.0));
                        let bounds = toolbar_bounds.clone();
                        let clicks = toolbar_clicks.clone();
                        div()
                            .relative()
                            .child(
                                gpui::canvas(
                                    move |rect, _, _| bounds.set(Some(rect)),
                                    |_, (), _, _| {},
                                )
                                .absolute()
                                .size_full(),
                            )
                            .child(div().id("toolbar").w(px(240.0)).h(px(24.0)).on_click(
                                move |_, _, _| {
                                    clicks.set(clicks.get() + 1);
                                },
                            ))
                    },
                ))
                .with_edge_hover_action_renderer(edge_hover_action_renderer(move |_, ctx, _, _| {
                    assert_eq!(ctx.edge, edge);
                    assert_eq!(ctx.screen_pos, jellyflow::ViewPoint::new(234.0, 44.0));
                    let clicks = edge_clicks.clone();
                    div().id("splice").size(px(32.0)).on_click(move |_, _, _| {
                        clicks.set(clicks.get() + 1);
                    })
                }))
                .with_node_hover_chrome_renderer(node_hover_chrome_renderer(move |_, ctx, _, _| {
                    node_chrome.set(Some(ctx.item.screen_rect()));
                    div().size(px(24.0))
                }))
        }
    });
    let measured = vcx.read(|cx| canvas.read(cx).engine().view().measured_node_sizes());
    assert_eq!(measured[&a], jellyflow::CanvasSize::new(120.0, 64.0));
    vcx.update(|_, cx| canvas.update(cx, |c, cx| assert!(c.select_node(Some(a), cx))));
    vcx.refresh().unwrap();
    assert_eq!(toolbar_bounds.get().unwrap().origin, point(px(6.), px(6.)));

    let empty_corner = Point::new(px(8.0), px(8.0));
    vcx.simulate_mouse_move(empty_corner, None, Modifiers::default());
    vcx.simulate_mouse_down(empty_corner, gpui::MouseButton::Left, Modifiers::default());
    assert!(vcx.read(|cx| canvas.read(cx).engine().captured_button().is_none()));
    vcx.simulate_mouse_up(empty_corner, gpui::MouseButton::Left, Modifiers::default());
    assert_eq!(toolbar_clicks.get(), 1);

    let node_point = Point::new(px(60.0), px(45.0));
    vcx.simulate_mouse_move(node_point, None, Modifiers::default());
    vcx.refresh().unwrap();
    let rect = node_chrome.get().expect("node hover chrome rendered");
    assert_eq!(rect.origin, jellyflow::ViewPoint::new(24.0, 12.0));
    assert_eq!(rect.size, jellyflow::ViewSize::new(120.0, 64.0));

    // Node hover chrome is painted and registered above the overlapping toolbar.
    vcx.read(|cx| {
        let c = canvas.read(cx);
        let part = |x| c.pick_detail(point(px(x), px(16.))).unwrap().part;
        assert_eq!(
            part(130.),
            jellyflow::CanvasPart::Overlay(jellyflow::OverlayId::new(0))
        );
        assert_eq!(
            part(90.),
            jellyflow::CanvasPart::Overlay(jellyflow::OverlayId::new(2))
        );
    });
    let midpoint = Point::new(px(234.0), px(44.0));
    vcx.simulate_mouse_move(midpoint, None, Modifiers::default());
    vcx.refresh().unwrap();
    let button_corner = Point::new(px(222.0), px(56.0));
    vcx.simulate_mouse_move(button_corner, None, Modifiers::default());
    vcx.refresh().unwrap();
    vcx.simulate_click(button_corner, Modifiers::default());
    assert_eq!(edge_clicks.get(), 1);
    vcx.read(|cx| {
        let engine = canvas.read(cx).engine();
        assert!(engine.view().selection().nodes.contains(&a));
        assert!(engine.view().selection().edges.is_empty());
        assert_eq!(engine.view().measured_node_sizes(), measured);
        assert!(!engine.needs_tick());
    });
}

#[gpui::test]
fn custom_layers_project_world_geometry_inside_the_canvas_clip(cx: &mut TestAppContext) {
    use jellyflow::{CanvasRect, CanvasSize, ViewSize};
    use jellyflow_gpui::{
        CanvasLayerPainter, CanvasPaintContext, CanvasPaintLayer, canvas_layer_painter,
    };

    let store = cx.new(|_| GraphStore::new(Graph::new()));
    let frames = Rc::new(RefCell::new(Vec::<CanvasPaintContext>::new()));
    let observed = frames.clone();
    let painter: CanvasLayerPainter<GraphStore> = canvas_layer_painter(move |_, ctx, window, _| {
        assert_eq!(window.content_mask().bounds, ctx.bounds);
        if ctx.layer == CanvasPaintLayer::AboveForeground {
            let rect = CanvasRect::new(CanvasPoint::new(13., 8.), CanvasSize::new(7., 9.));
            ctx.register_host_part(
                jellyflow::HostPartId(42),
                ctx.canvas_rect_to_window(rect).unwrap(),
            );
        }
        observed.borrow_mut().push(ctx.clone());
    });
    let canvas = cx.new(|cx| {
        let canvas = FlowCanvas::new("layers", store, node_renderer(|_, _, _, _| div()), cx)
            .with_layer_painter(painter);
        canvas
            .engine_mut()
            .set_viewport(ViewportTransform::new(CanvasPoint::new(-10., 5.), 2.).unwrap());
        canvas
    });
    let (_, mut vcx, _) = mount_with_side_pane(cx, canvas.clone());
    vcx.read(|cx| {
        let c = canvas.read(cx);
        assert!(c.pick_detail(point(px(10.), px(30.))).is_none());
        let detail = c.pick_detail(point(px(130.), px(30.))).unwrap();
        assert_eq!(
            detail.part,
            jellyflow::CanvasPart::Host(jellyflow::HostPartId(42))
        );
        assert_eq!(
            detail.bounds.unwrap().origin,
            jellyflow::ViewPoint::new(6., 26.)
        );
    });
    let painted = frames.take();
    assert!(!painted.is_empty());
    for pass in painted.chunks(3) {
        assert_eq!(
            pass.iter()
                .map(CanvasPaintContext::layer)
                .collect::<Vec<_>>(),
            [
                CanvasPaintLayer::BehindBackdrop,
                CanvasPaintLayer::AboveBackdrop,
                CanvasPaintLayer::AboveForeground,
            ]
        );
        for ctx in pass {
            assert_eq!(ctx.zoom(), 2.);
            assert_eq!(ctx.viewport_size, ViewSize::new(780., 640.));
            let visible = ctx.visible_canvas.unwrap();
            assert_eq!(visible.origin, CanvasPoint::new(10., -5.));
            assert_eq!(ctx.canvas_rect_to_window(visible), Some(ctx.bounds));
            let rect = CanvasRect::new(CanvasPoint::new(13., 8.), CanvasSize::new(7., 9.));
            let origin = point(px(126.), px(26.));
            assert_eq!(ctx.canvas_to_window(rect.origin), Some(origin));
            assert_eq!(
                ctx.canvas_rect_to_window(rect),
                Some(Bounds::new(origin, size(px(14.), px(18.))))
            );
            assert!(
                ctx.canvas_to_window(CanvasPoint::new(f32::NAN, 0.))
                    .is_none()
            );
            assert!(
                ctx.canvas_rect_to_window(CanvasRect::new(rect.origin, CanvasSize::default()))
                    .is_none()
            );
        }
    }
    vcx.update(|_, cx| canvas.update(cx, |c, cx| c.set_layer_painter(None, cx)));
    vcx.refresh().unwrap();
    assert!(frames.borrow().is_empty());
    assert!(!vcx.read(|cx| canvas.read(cx).engine().needs_tick()));
}

#[gpui::test]
fn ghost_slot_borrows_dispatch_view_and_clears_on_escape(cx: &mut TestAppContext) {
    let mut graph: Graph = Graph::new();
    let card = |x, y| {
        Node::new("card", CanvasPoint::new(x, y), ()).with_sizing(NodeSizing::fixed(80., 40.))
    };
    let moving = graph.add_node(card(100., 100.));
    let target = graph.add_node(card(400., 200.));
    let store = cx.new(|_| GraphStore::new(graph));
    let ghost = CanvasPoint::new(560., 310.);
    let (handle, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new(
            "ghost-slot",
            store,
            node_renderer(|_, _, _, _| div().size_full()),
            cx,
        )
        .with_mindmap_preset()
        .with_drag_preview(move |store, view, preview, roots| {
            assert_eq!(roots, [moving]);
            assert_eq!(view.doc_pos(target), Some(store.graph().nodes[&target].pos));
            (preview.target_node == Some(target)).then(|| [(target, ghost)].into_iter().collect())
        })
    });
    vcx.simulate_mouse_down(
        point(px(140.), px(120.)),
        MouseButton::Left,
        Modifiers::default(),
    );
    vcx.simulate_mouse_move(
        point(px(440.), px(202.)),
        Some(MouseButton::Left),
        Modifiers::default(),
    );
    vcx.read(|cx| {
        let c = canvas.read(cx);
        assert_eq!(
            c.engine().view().drag_preview_overrides().get(&target),
            Some(&ghost)
        );
        assert_eq!(
            c.engine().drop_probe_pos(target),
            Some(CanvasPoint::new(400., 200.))
        );
    });
    vcx.dispatch_keystroke(handle, Keystroke::parse("escape").unwrap());
    vcx.read(|cx| {
        let c = canvas.read(cx);
        assert!(c.view_snapshot().drag_preview_overrides().is_empty());
        assert!(c.selection().nodes.contains(&moving));
    });
    vcx.dispatch_keystroke(handle, Keystroke::parse("escape").unwrap());
    assert!(vcx.read(|cx| canvas.read(cx).selection().is_empty()));
}

#[gpui::test]
fn default_drop_chrome_rotates_sibling_caps_and_marks_detach(cx: &mut TestAppContext) {
    use jellyflow::{BranchLayoutMode, CanvasProfile, DropIntent};
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(Node::new("root", CanvasPoint::new(80., 140.), ()));
    graph.add_node(
        Node::new("child", CanvasPoint::new(400., 200.), ())
            .with_sizing(NodeSizing::fixed(100., 60.))
            .with_branch_parent(root, 1),
    );
    let store = cx.new(|_| GraphStore::new(graph));
    let (_, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new(
            "drop-chrome",
            store,
            node_renderer(|_, _, _, _| div().size_full()),
            cx,
        )
        .with_host_reduce_motion(true)
    });
    let color = vcx.read(|cx| canvas.read(cx).appearance().theme.drop_insert);
    for mode in [
        BranchLayoutMode::TopDown,
        BranchLayoutMode::BottomUp,
        BranchLayoutMode::Right,
        BranchLayoutMode::Left,
        BranchLayoutMode::Bilateral,
    ] {
        let vertical = matches!(mode, BranchLayoutMode::TopDown | BranchLayoutMode::BottomUp);
        let pos = if vertical {
            point(px(402.), px(230.))
        } else {
            point(px(450.), px(202.))
        };
        let endpoints = vcx.update(|w, cx| {
            canvas.update(cx, |c, cx| {
                let mut profile = CanvasProfile::mindmap();
                profile.drop.orientation = mode;
                profile.drop.enable_detach_zone = true;
                c.set_profile(profile, cx);
                let preview = c
                    .update_external_drag("card", pos, Modifiers::default(), w, cx)
                    .unwrap();
                let DropIntent::InsertSibling {
                    indicator_start,
                    indicator_end,
                    ..
                } = preview.intent
                else {
                    panic!("expected sibling insertion for {mode:?}");
                };
                [indicator_start, indicator_end]
                    .map(|p| c.viewport().screen_point_for_canvas(p).unwrap())
            })
        });
        assert_eq!(endpoints[0].x == endpoints[1].x, vertical);
        assert_eq!(endpoints[0].y == endpoints[1].y, !vertical);
        vcx.refresh().unwrap();
        vcx.update(|w, _| {
            let scale = w.scale_factor();
            let quads = w.painted_quads();
            for p in endpoints {
                assert!(
                    quads.iter().any(|q| {
                        let center = q.bounds.center();
                        q.background.as_solid() == Some(color)
                            && (center.x.as_f32() - p.x * scale).abs() < 0.6
                            && (center.y.as_f32() - p.y * scale).abs() < 0.6
                    }),
                    "missing {mode:?} cap at {p:?}"
                );
            }
        });
        vcx.update(|w, cx| canvas.update(cx, |c, cx| c.cancel_external_drag(w, cx)));
    }
    vcx.simulate_mouse_down(
        point(px(450.), px(230.)),
        MouseButton::Left,
        Modifiers::default(),
    );
    vcx.simulate_mouse_move(
        point(px(640.), px(390.)),
        Some(MouseButton::Left),
        Modifiers::default(),
    );
    vcx.refresh().unwrap();
    vcx.update(|w, cx| {
        let c = canvas.read(cx);
        assert!(matches!(
            c.drop_preview(cx).unwrap().intent,
            DropIntent::DetachBranch { .. }
        ));
        let scale = w.scale_factor();
        let pill_bg = c.appearance().theme.edge_label_bg;
        assert!(w.painted_quads().iter().any(|q| {
            q.border_color == color
                && q.border_style == gpui::BorderStyle::Solid
                && q.background.as_solid() == Some(pill_bg)
                && q.bounds.size.width.as_f32() >= 66.0 * scale - 0.5
        }));
    });
}
