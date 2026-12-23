use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use gpui::{
    AppContext as _, Bounds, Modifiers, MouseButton, Pixels, Styled as _, TestAppContext,
    VisualTestContext, canvas as paint_element, div, fill, hsla, point, px, size,
};
use jellyflow::{
    BranchLayoutMode, BranchSide, CanvasPart, CanvasPoint, CanvasProfile, CanvasRect, CanvasSize,
    ChildDropZoneMode, DropIntent, DropMergeMode, Edge, EdgeAnchor, EdgeDropMode, EdgeId,
    EdgeRoute, Graph, GraphSource as _, GraphStore, HandlePosition, Node, ResizeHandle, ViewInsets,
    ViewPoint, ViewRect, ViewSize,
};
use jellyflow_gpui::{
    CanvasAppearance, CanvasPaintLayer, EdgeStyle, FlowCanvas, MiniMapNodeStyle, MiniMapPlacement,
    canvas_layer_painter, drop_preview_renderer, edge_label_renderer, edge_style_resolver,
    minimap_style_resolver, node_renderer,
};

use crate::support::{CanvasWithSidePane, mount_canvas, mount_with_side_pane};

fn world_rect(x: f32, y: f32, width: f32, height: f32) -> CanvasRect {
    CanvasRect::new(CanvasPoint::new(x, y), CanvasSize::new(width, height))
}

fn view_rect(bounds: Bounds<Pixels>) -> ViewRect {
    ViewRect::new(
        ViewPoint::new(bounds.origin.x.as_f32(), bounds.origin.y.as_f32()),
        ViewSize::new(bounds.size.width.as_f32(), bounds.size.height.as_f32()),
    )
}

fn card(x: f32, y: f32) -> Node<()> {
    Node::new("card", CanvasPoint::new(x, y), ()).with_fixed_size(CanvasSize::new(100.0, 60.0))
}

#[gpui::test]
fn paired_labels_clear_the_folded_header_and_share_exact_attach_geometry(cx: &mut TestAppContext) {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(100.0, 200.0));
    let b = graph.add_node(card(600.0, 200.0));
    let header = graph.add_node(
        Node::container_frame("frame", world_rect(280.0, 210.0, 240.0, 190.0), ())
            .with_container_collapsed(true),
    );
    let left = EdgeAnchor::side(HandlePosition::Left);
    let right = EdgeAnchor::side(HandlePosition::Right);
    let forward = graph.add_edge(
        Edge::with_anchors(a, right, b, left, ())
            .with_route(EdgeRoute::Straight)
            .with_label("forward"),
    );
    let reverse = graph.add_edge(
        Edge::with_anchors(b, left, a, right, ())
            .with_route(EdgeRoute::Straight)
            .with_label("reverse"),
    );
    let store = cx.new(|_| GraphStore::new(graph));
    let painted = Rc::new(RefCell::new(BTreeMap::<EdgeId, Bounds<Pixels>>::new()));
    let attach = Rc::new(Cell::new(None));
    let min_hit = ViewSize::new(150.0, 160.0);
    let (_, mut vcx, canvas) = mount_canvas(cx, {
        let painted = painted.clone();
        let attach = attach.clone();
        move |cx| {
            let mut profile = CanvasProfile::default();
            profile.scene.parallel_edge_spacing = 0.0;
            profile.drop.edge_drop_mode = EdgeDropMode::Attach;
            FlowCanvas::new(
                "paired-labels",
                store,
                node_renderer(|_, _, _, _| div()),
                cx,
            )
            .with_profile(profile)
            .with_appearance(CanvasAppearance::default().with_min_hit_size(min_hit))
            .with_edge_label_renderer(edge_label_renderer(move |_, ctx, _, _| {
                let edge = ctx.item.edge;
                let painted = painted.clone();
                paint_element(
                    |_, _, _| (),
                    move |bounds, (), _, _| {
                        painted.borrow_mut().insert(edge, bounds);
                    },
                )
                .w(px(150.0))
                .h(px(20.0))
            }))
            .with_edge_style_resolver(edge_style_resolver(|_, _, _| {
                EdgeStyle::default().with_label_knockout(2.0)
            }))
            .with_drop_preview_renderer(drop_preview_renderer(move |_, ctx, _, _| {
                attach.set(ctx.attach_label_rect);
                None
            }))
        }
    });

    let [first, second] = [forward, reverse].map(|edge| view_rect(painted.borrow()[&edge]));
    let header_rect = vcx.read(|cx| {
        let c = canvas.read(cx);
        let engine = c.engine();
        let preview = c.current_presentation(cx);
        let header_rect = engine
            .view()
            .effective_node_rect(header, &preview)
            .unwrap()
            .to_view_rect(c.viewport())
            .unwrap();
        assert!(!first.intersects(second));
        for (edge, rect) in [(forward, first), (reverse, second)] {
            assert!(!rect.intersects(header_rect));
            let hit = c
                .pick_detail(c.view_to_window(rect.center().unwrap()))
                .unwrap();
            assert_eq!(hit.part, CanvasPart::EdgeLabel { edge, slot: 0 });
            assert_eq!(hit.bounds, Some(rect));
            assert_eq!(
                engine.edge_label_bounds(edge),
                Some(rect.expand_to_min_size(min_hit))
            );
        }
        assert!(first.expand_to_min_size(min_hit).intersects(second));
        header_rect
    });

    let start = first.center().unwrap();
    let start = point(px(start.x), px(start.y));
    vcx.update(|window, cx| {
        canvas.update(cx, |c, cx| {
            let preview = c
                .update_external_drag("note", start, Modifiers::default(), window, cx)
                .unwrap();
            assert!(matches!(
                preview.intent,
                DropIntent::AttachToEdge { edge, label_slot: Some(0), .. } if edge == forward
            ));
        });
    });
    vcx.refresh().unwrap();
    assert_eq!(attach.get(), Some(first));
    vcx.update(|window, cx| {
        canvas.update(cx, |c, cx| assert!(c.cancel_external_drag(window, cx)));
    });
    vcx.refresh().unwrap();

    // W1-L label drag preserves the grab offset from the edge route anchor, so a horizontal
    // drag from the obstacle-avoided resting label lands on the edge line inside `header_rect`
    // regardless of which paired edge staggered to x=368 vs x=432.
    let end = point(start.x + px(30.0), start.y);
    vcx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    vcx.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::default());
    vcx.refresh().unwrap();
    vcx.read(|cx| {
        let c = canvas.read(cx);
        let drag = c.current_presentation(cx).dragging_edge_label.unwrap();
        assert_eq!((drag.edge, drag.label_index), (forward, 0));
        let dragged = view_rect(painted.borrow()[&forward]);
        let expected = drag.canvas_pos.to_view_point(c.viewport()).unwrap();
        assert!(
            dragged.center().unwrap().distance_to(expected) < 0.01,
            "{dragged:?} {drag:?} expected {expected:?}"
        );
        assert!(dragged.intersects(header_rect));
        assert!(!dragged.intersects(view_rect(painted.borrow()[&reverse])));
    });
    vcx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
}

#[gpui::test]
fn folded_container_mounts_its_header_and_routes_hidden_members_to_the_header(
    cx: &mut TestAppContext,
) {
    let mut graph: Graph = Graph::new();
    let expanded = world_rect(120.0, 140.0, 220.0, 180.0);
    let container = graph.add_node(
        Node::new("frame", expanded.center().unwrap(), ())
            .with_fixed_size(expanded.size)
            .with_origin((0.5, 0.5))
            .with_z_index(-1)
            .with_is_container(true)
            .with_container_collapsed(true),
    );
    let member = graph.add_node(card(180.0, 200.0).with_container(container));
    let outside = graph.add_node(card(560.0, 140.0));
    let edge = graph.add_edge(Edge::with_anchors(
        member,
        EdgeAnchor::side(HandlePosition::Right),
        outside,
        EdgeAnchor::side(HandlePosition::Left),
        (),
    ));
    let source = cx.new(|_| GraphStore::new(graph));
    let header = Rc::new(Cell::new(None));
    let (_, vcx, canvas) = mount_canvas(cx, {
        let header = header.clone();
        move |cx| {
            FlowCanvas::new(
                "folded-container",
                source,
                node_renderer(move |_, ctx, _, _| {
                    let header = header.clone();
                    let item = ctx.item;
                    paint_element(
                        |_, _, _| (),
                        move |bounds, (), _, _| {
                            if item.id == container {
                                assert!(item.container_collapsed);
                                assert_eq!(item.collapsed_member_count, 1);
                                header.set(Some(bounds));
                            }
                        },
                    )
                    .size_full()
                }),
                cx,
            )
        }
    });

    vcx.read(|cx| {
        let c = canvas.read(cx);
        let engine = c.engine();
        let visible = c.visible_node_ids();
        assert!(visible.contains(&container) && !visible.contains(&member));
        assert_eq!(engine.view().expanded_node_rect(container), Some(expanded));
        let mounted = header.get().unwrap();
        assert_eq!(mounted.origin, point(px(120.0), px(140.0)));
        assert_eq!(mounted.size, size(px(220.0), px(44.0)));
        let route = engine.view().edge_route(edge).unwrap();
        assert!(route.proxied);
        assert_eq!(route.effective_source, container);
        assert_eq!(route.endpoints.source.point, CanvasPoint::new(340.0, 162.0));
    });
}

#[gpui::test]
fn minimap_overlay_projects_extra_content_under_a_safe_area_lens_and_keeps_the_drag_projection(
    cx: &mut TestAppContext,
) {
    let mut graph: Graph = Graph::new();
    let node = graph.add_node(card(120.0, 140.0));
    let store = cx.new(|_| GraphStore::new(graph));
    let overlay = hsla(0.92, 0.8, 0.6, 1.0);
    let card_color = hsla(0.32, 0.8, 0.3, 1.0);
    let seen = Rc::new(Cell::new(None));
    let extra = world_rect(1400.0, 220.0, 200.0, 160.0);
    let canvas = cx.new({
        let seen = seen.clone();
        move |cx| {
            let mut profile = CanvasProfile::default();
            profile.camera.safe_insets = ViewInsets::new(30.0, 90.0, 50.0, 25.0);
            FlowCanvas::new(
                "minimap-overlay",
                store,
                node_renderer(|_, _, _, _| div()),
                cx,
            )
            .with_profile(profile)
            .with_minimap_style_resolver(minimap_style_resolver(move |_, _, _| {
                MiniMapNodeStyle::default().with_fill(card_color)
            }))
            .with_layer_painter(canvas_layer_painter(move |_, ctx, _, _| {
                if ctx.layer() == CanvasPaintLayer::BehindBackdrop {
                    let view = ViewPoint::new(20.0, 30.0);
                    let window = ctx.view_to_window(view);
                    assert_eq!(ctx.window_to_view(window), view);
                    assert_eq!(
                        ctx.canvas_to_window(ctx.window_to_canvas(window).unwrap()),
                        Some(window)
                    );
                    let world = ctx.window_to_canvas(window).unwrap();
                    let rect = world_rect(world.x, world.y, 30.0, 40.0);
                    assert_eq!(ctx.canvas_rect_to_window(rect).unwrap().origin, window);
                }
            }))
            .with_minimap_overlay_painter(move |source, ctx, window| {
                assert!(source.node(node).is_some());
                seen.set(Some(*ctx));
                let rect = ctx.canvas_rect_to_window(extra).unwrap();
                assert_eq!(Some(rect.origin), ctx.canvas_to_window(extra.origin));
                assert_eq!(
                    rect.origin,
                    ctx.view_to_window(ctx.projection.canvas_to_minimap(extra.origin))
                );
                let panel = ctx.projection.panel_rect;
                let ink = ViewRect::new(
                    ViewPoint::new(panel.left() - 12.0, panel.top() - 12.0),
                    ViewSize::new(panel.size.width + 24.0, panel.size.height + 24.0),
                );
                window.paint_quad(fill(ctx.view_rect_to_window(ink), overlay));
            })
        }
    });
    let (_, mut vcx, _) = mount_with_side_pane(cx, canvas.clone());
    vcx.update(|_, cx| canvas.update(cx, |c, cx| c.set_extra_content_bounds(Some(extra), cx)));
    vcx.refresh().unwrap();

    let context = seen.get().unwrap();
    assert!(context.projection.world.contains_rect(extra));
    assert!(!context.frozen);
    vcx.update(|window, cx| {
        let c = canvas.read(cx);
        let panel = c.minimap_window_bounds().unwrap();
        let lens = context
            .projection
            .canvas_rect_to_minimap(c.viewport_metrics().safe_canvas_rect().unwrap());
        assert!(panel.origin.x > px(context.projection.panel_rect.origin.x));
        assert_eq!(context.panel_rect, panel);
        assert_eq!(
            context.view_rect_to_window(context.projection.panel_rect),
            panel
        );
        let scale = window.scale_factor();
        let quads = window.painted_quads();
        let quad_index = |color| {
            quads
                .iter()
                .position(|q| q.background == gpui::solid_background(color))
                .unwrap()
        };
        let card = quad_index(card_color);
        let overlay = quad_index(overlay);
        let lens_quad = quad_index(c.appearance().theme.minimap_viewport_fill);
        assert!(card < overlay && overlay < lens_quad);
        let overlay = &quads[overlay];
        let lens_quad = &quads[lens_quad];
        let expected = context.view_rect_to_window(lens).scale(scale);
        for (actual, expected) in [
            (lens_quad.bounds.left(), expected.left()),
            (lens_quad.bounds.top(), expected.top()),
            (lens_quad.bounds.right(), expected.right()),
            (lens_quad.bounds.bottom(), expected.bottom()),
        ] {
            assert!((actual.as_f32() - expected.as_f32()).abs() <= 0.5);
        }
        assert_eq!(overlay.content_mask.bounds, panel.scale(scale));
        assert!(overlay.bounds.origin.x < overlay.content_mask.bounds.origin.x);
    });

    let start = context.view_to_window(context.projection.panel_rect.center().unwrap());
    let end = start + point(px(15.0), px(-9.0));
    vcx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    vcx.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::default());
    vcx.refresh().unwrap();
    let frozen = seen.get().unwrap();
    assert!(frozen.frozen);
    assert_eq!(frozen.projection, context.projection);
    vcx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
    vcx.refresh().unwrap();
    assert!(!seen.get().unwrap().frozen);
}

#[gpui::test]
fn external_badge_is_drawn_and_reachable_inside_a_380_pixel_split_pane(cx: &mut TestAppContext) {
    let mut graph: Graph = Graph::new();
    let frame = graph.add_node(Node::container_frame(
        "frame",
        world_rect(160.0, 80.0, 140.0, 250.0),
        (),
    ));
    let parent = graph.add_node(card(180.0, 150.0).with_container(frame));
    let store = cx.new(|_| GraphStore::new(graph));
    let seen = Rc::new(Cell::new(None));
    let canvas = cx.new({
        let seen = seen.clone();
        move |cx| {
            let mut profile = CanvasProfile::default();
            profile.camera.safe_insets = ViewInsets::new(0.0, 80.0, 0.0, 160.0);
            profile.drop.orientation = BranchLayoutMode::Right;
            profile.drop.external_child_zone = Some(ChildDropZoneMode::ExternalSideBadge {
                width_px: 80.0,
                height_px: 26.0,
                gap_px: 10.0,
            });
            profile.drop.enable_sibling_reorder = false;
            profile.drop.merge_mode = DropMergeMode::AltOnly;
            FlowCanvas::new("narrow-badge", store, node_renderer(|_, _, _, _| div()), cx)
                .with_profile(profile)
                .with_appearance(CanvasAppearance::default().with_minimap(MiniMapPlacement::Hidden))
                .with_drop_preview_renderer(drop_preview_renderer(move |_, ctx, _, _| {
                    seen.set(ctx.side_badge_screen_rects().into_iter().next());
                    None
                }))
        }
    });
    let side_focus = cx.update(|cx| cx.focus_handle());
    let window = cx.open_window(size(px(500.0), px(600.0)), {
        let canvas = canvas.clone();
        move |_, _| CanvasWithSidePane { canvas, side_focus }
    });
    let mut vcx = VisualTestContext::from_window(window.into(), cx);
    vcx.refresh().unwrap();
    let world = vcx.read(|cx| {
        let c = canvas.read(cx);
        assert_eq!(c.viewport_size().width, 380.0);
        c.canvas_to_window(CanvasPoint::new(195.0, 180.0)).unwrap()
    });
    let mut drag = |pos| {
        vcx.update(|window, cx| {
            canvas.update(cx, |c, cx| {
                c.update_external_drag("note", pos, Modifiers::default(), window, cx)
                    .unwrap()
            })
        })
    };
    let armed = drag(world);
    assert_eq!(
        armed.intent,
        DropIntent::InsideContainer { container: frame }
    );
    let badge = armed.side_badges_iter().next().unwrap();
    assert_eq!(badge.rect, world_rect(216.0, 167.0, 80.0, 26.0));
    assert!(!badge.active);
    let active = drag(point(px(370.0), px(180.0)));
    assert_eq!(
        active.intent,
        DropIntent::AsChild {
            parent,
            side: BranchSide::Right
        }
    );
    assert_eq!(active.badge_rect, Some(badge.rect));
    vcx.refresh().unwrap();
    vcx.update(|window, cx| {
        let c = canvas.read(cx);
        let (shown, rect) = seen.get().unwrap();
        assert!(shown.active);
        assert_eq!(shown.rect, badge.rect);
        let bounds = c.view_rect_to_window(rect);
        assert_eq!(Some(bounds), c.canvas_rect_to_window(badge.rect));
        assert_eq!(bounds.origin, point(px(336.0), px(167.0)));
        let expected = bounds.scale(window.scale_factor());
        assert!(window.painted_quads().iter().any(|quad| {
            quad.bounds == expected && quad.border_color == c.appearance().theme.drop_attach
        }));
    });
}

#[gpui::test]
fn group_resize_paints_its_handles_and_uses_the_live_bounds(cx: &mut TestAppContext) {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(100.0, 140.0).with_resizable(true));
    let b = graph.add_node(card(360.0, 230.0).with_resizable(true));
    let store = cx.new(|_| GraphStore::new(graph));
    let (_, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new("group-resize", store, node_renderer(|_, _, _, _| div()), cx)
            .with_appearance(CanvasAppearance::default().with_minimap(MiniMapPlacement::Hidden))
    });
    vcx.update(|_, cx| canvas.update(cx, |c, cx| assert!(c.select_nodes([a, b], cx))));
    vcx.refresh().unwrap();

    let start = point(px(460.0), px(290.0));
    let resting = world_rect(100.0, 140.0, 360.0, 150.0);
    let is_outline = |window: &gpui::Window, bounds: Bounds<Pixels>| {
        window.painted_quads().iter().any(|q| {
            matches!(q.border_style, gpui::BorderStyle::Dashed)
                && q.bounds == bounds.scale(window.scale_factor())
        })
    };
    vcx.update(|window, cx| {
        let c = canvas.read(cx);
        let part = c.pick_detail(start).unwrap().part;
        assert_eq!(
            part,
            CanvasPart::GroupResizeHandle(ResizeHandle::BottomRight)
        );
        assert!(is_outline(
            window,
            c.canvas_rect_to_window(resting).unwrap()
        ));
        let in_device_pixels = start.scale(window.scale_factor());
        let fill = gpui::solid_background(c.appearance().theme.handle_fill);
        assert!(
            window
                .painted_quads()
                .iter()
                .any(|q| { q.background == fill && q.bounds.contains(&in_device_pixels) })
        );
    });

    let end = point(px(540.0), px(330.0));
    vcx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    vcx.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::default());
    vcx.refresh().unwrap();
    vcx.update(|window, cx| {
        let c = canvas.read(cx);
        let resize = c.current_presentation(cx).group_resize.unwrap();
        assert_eq!(resize.bounds, world_rect(100.0, 140.0, 440.0, 190.0));
        assert_eq!(
            c.source().read(cx).node(b).unwrap().pos,
            CanvasPoint::new(360.0, 230.0)
        );
        assert!(is_outline(
            window,
            c.canvas_rect_to_window(resize.bounds).unwrap()
        ));
        assert!(!is_outline(
            window,
            c.canvas_rect_to_window(resting).unwrap()
        ));
    });
    vcx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
}

#[gpui::test]
fn equal_spacing_paints_both_spans_and_their_end_ticks(cx: &mut TestAppContext) {
    let mut graph: Graph = Graph::new();
    for x in [100.0, 400.0, 235.0] {
        graph.add_node(card(x, 220.0));
    }
    let store = cx.new(|_| GraphStore::new(graph));
    let (_, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new(
            "spacing-guide",
            store,
            node_renderer(|_, _, _, _| div()),
            cx,
        )
        .with_profile(CanvasProfile::workflow())
        .with_appearance(CanvasAppearance::default().with_minimap(MiniMapPlacement::Hidden))
    });

    let start = point(px(275.0), px(250.0));
    let end = point(px(293.0), px(250.0));
    vcx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    vcx.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::default());
    vcx.refresh().unwrap();
    vcx.update(|window, cx| {
        let c = canvas.read(cx);
        assert_eq!(c.current_presentation(cx).spacing_guides.len(), 1);
        let guide_color = gpui::solid_background(c.appearance().theme.guide);
        let quads = window.painted_quads();
        let scale = window.scale_factor();
        let painted = |x, y, width, height| {
            let expected =
                Bounds::new(point(px(x), px(y)), size(px(width), px(height))).scale(scale);
            quads
                .iter()
                .any(|q| q.background == guide_color && q.bounds == expected)
        };
        for x in [200.0, 350.0] {
            assert!(painted(x, 249.5, 50.0, 1.0));
            for end in [x, x + 50.0] {
                assert!(painted(end - 0.5, 247.0, 1.0, 6.0));
            }
        }
    });
    vcx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
}
