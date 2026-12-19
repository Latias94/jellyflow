extern crate gpui_kit as gpui;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gpui::base::{GlobalState, Root, TextSelection};
use gpui::{
    AnyWindowHandle, AppContext as _, Context, Entity, Focusable as _, Keystroke, Modifiers,
    MouseButton, ParentElement as _, Pixels, Point, Styled as _, TestAppContext, VisualTestContext,
    div, point, px, size,
};
use jellyflow::{
    CanvasEvent, CanvasPoint, Edge, Graph, GraphStore, Node, NodeId, NodeSizing, PointerButton,
    TextDragPolicy,
};
use jellyflow_gpui_kit::{FlowCanvas, FlowCanvasEvent, node_renderer};

type Store = GraphStore<(), (), ()>;
type Canvas = FlowCanvas<Store>;

fn mount(
    cx: &mut TestAppContext,
    wrapped: bool,
    build: impl FnOnce(&mut Context<Canvas>) -> Canvas + 'static,
) -> (AnyWindowHandle, VisualTestContext, Entity<Canvas>) {
    let viewport = size(px(900.0), px(640.0));
    let (handle, canvas) = if wrapped {
        cx.update(gpui_kit::init);
        let window = cx.open_window(viewport, move |window, cx| {
            let canvas = cx.new(build);
            Root::new(canvas, window, cx)
        });
        let root = window.root(cx).unwrap();
        let canvas = cx.read(|cx| root.read(cx).view().clone().downcast::<Canvas>().unwrap());
        (window.into(), canvas)
    } else {
        let window = cx.open_window(viewport, move |_, cx| build(cx));
        let canvas = window.root(cx).unwrap();
        (window.into(), canvas)
    };
    let mut vcx = VisualTestContext::from_window(handle, cx);
    vcx.refresh().unwrap();
    (handle, vcx, canvas)
}

fn mount_canvas(
    cx: &mut TestAppContext,
    wrapped: bool,
) -> (AnyWindowHandle, VisualTestContext, Entity<Canvas>, NodeId) {
    let mut graph = Graph::new();
    let node = graph.add_node(
        Node::new("card", CanvasPoint::new(100.0, 100.0), ())
            .with_sizing(NodeSizing::fixed(240.0, 110.0)),
    );
    let store = cx.new(|_| GraphStore::new(graph));
    let build = move |cx: &mut Context<Canvas>| {
        let renderer = node_renderer(|_: &Entity<Store>, ctx, _, _| {
            div()
                .size_full()
                .flex()
                .flex_col()
                .child(div().h(px(40.0)).child("Header"))
                .child(
                    div()
                        .h(px(50.0))
                        .cursor_text()
                        .child(ctx.selectable_text("selectable-body", "Alpha Beta Gamma")),
                )
        });
        FlowCanvas::new("selectable-text-canvas", store, renderer, cx).with_spatial_preset()
    };
    let (handle, vcx, canvas) = mount(cx, wrapped, build);
    (handle, vcx, canvas, node)
}

fn begin_press(vcx: &mut VisualTestContext, position: Point<Pixels>) {
    vcx.simulate_mouse_move(position, None, Modifiers::default());
    vcx.simulate_mouse_down(position, MouseButton::Left, Modifiers::default());
}

fn finish_drag(vcx: &mut VisualTestContext, position: Point<Pixels>) {
    vcx.simulate_mouse_move(position, Some(MouseButton::Left), Modifiers::default());
    vcx.simulate_mouse_up(position, MouseButton::Left, Modifiers::default());
    vcx.refresh().unwrap();
}

fn assert_text_policy(cx: &mut TestAppContext, wrapped: bool) {
    let (window, mut vcx, canvas, node) = mount_canvas(cx, wrapped);
    let start = point(px(102.0), px(148.0));
    let end = point(px(280.0), px(148.0));

    // SelectText leaves the card in place and lets the layer own selection.
    vcx.update(|_, cx| {
        canvas.update(cx, |c, cx| {
            let mut profile = c.profile();
            profile.text = TextDragPolicy::SelectText;
            c.set_profile(profile, cx);
        });
    });
    vcx.refresh().unwrap();
    begin_press(&mut vcx, start);
    assert!(!vcx.read(GlobalState::is_text_selection_suppressed));
    finish_drag(&mut vcx, end);
    let selected = vcx.update(TextSelection::selected_text);
    assert!(selected.contains("Alpha"), "selected {selected:?}");
    assert_eq!(
        vcx.read(|cx| canvas.read(cx).source().read(cx).graph().nodes[&node].pos),
        CanvasPoint::new(100.0, 100.0),
    );

    let copy_modifiers = Modifiers {
        control: cfg!(not(target_os = "macos")),
        platform: cfg!(target_os = "macos"),
        ..Modifiers::default()
    };
    vcx.dispatch_keystroke(
        window,
        Keystroke {
            modifiers: copy_modifiers,
            key: "c".into(),
            key_char: None,
        },
    );
    let clipboard = vcx.read(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(clipboard.as_deref(), Some(selected.trim()));
    vcx.dispatch_keystroke(window, Keystroke::parse("escape").unwrap());
    assert!(!vcx.update(TextSelection::has_selection));

    // The same text hit must drag the card and suppress the window layer on mouse down.
    vcx.update(|_, cx| {
        canvas.update(cx, |c, cx| {
            let mut profile = c.profile();
            profile.text = TextDragPolicy::DragCardUnlessEditing;
            c.set_profile(profile, cx);
        });
    });
    vcx.refresh().unwrap();
    begin_press(&mut vcx, start);
    assert!(vcx.read(GlobalState::is_text_selection_suppressed));
    finish_drag(&mut vcx, end);
    assert!(!vcx.update(TextSelection::has_selection));
    let new_pos = CanvasPoint::new(278.0, 100.0);
    assert_eq!(
        vcx.read(|cx| canvas.read(cx).source().read(cx).graph().nodes[&node].pos),
        new_pos
    );

    // Registering an editor yields the same card's text back to the active layer.
    vcx.update(|_, cx| canvas.update(cx, |c, cx| c.set_editing_node(Some(node), cx)));
    vcx.refresh().unwrap();
    begin_press(&mut vcx, point(px(280.0), px(148.0)));
    finish_drag(&mut vcx, point(px(458.0), px(148.0)));
    assert!(vcx.update(TextSelection::has_selection));
    assert_eq!(
        vcx.read(|cx| canvas.read(cx).source().read(cx).graph().nodes[&node].pos),
        new_pos
    );
}

#[gpui_kit::test]
fn standalone_canvas_arbitrates_text_selection_and_card_drag(cx: &mut TestAppContext) {
    assert_text_policy(cx, false);
}

#[gpui_kit::test]
fn kit_root_canvas_arbitrates_text_selection_and_card_drag(cx: &mut TestAppContext) {
    assert_text_policy(cx, true);
}

fn assert_canvas_owned_presses_suppress_text_selection(cx: &mut TestAppContext, wrapped: bool) {
    let (_, mut vcx, canvas, node) = mount_canvas(cx, wrapped);
    vcx.update(|_, cx| {
        canvas.update(cx, |c, cx| {
            let mut profile = c.profile();
            profile.text = TextDragPolicy::SelectText;
            c.set_profile(profile, cx);
        });
    });
    vcx.refresh().unwrap();

    let text_start = point(px(102.0), px(148.0));
    let text_end = point(px(175.0), px(148.0));
    let header = point(px(180.0), px(125.0));
    let background = point(px(65.0), px(70.0));
    let shift = Modifiers {
        shift: true,
        ..Modifiers::default()
    };
    for (start, end) in [(header, header), (background, text_end)] {
        begin_press(&mut vcx, text_start);
        finish_drag(&mut vcx, text_end);
        assert!(vcx.update(TextSelection::has_selection));

        vcx.simulate_mouse_move(start, None, shift);
        assert!(!vcx.update(|window, cx| TextSelection::is_selectable_at(start, window, cx)));
        vcx.simulate_mouse_down(start, MouseButton::Left, shift);
        assert!(vcx.read(GlobalState::is_text_selection_suppressed));
        assert_eq!(
            vcx.read(|cx| canvas.read(cx).engine().captured_button()),
            Some(PointerButton::Left),
        );
        if start != end {
            vcx.simulate_mouse_move(end, Some(MouseButton::Left), shift);
        }
        vcx.simulate_mouse_up(end, MouseButton::Left, shift);
        assert!(vcx.update(TextSelection::selected_text).is_empty());
        assert!(!vcx.update(TextSelection::has_selection));
        vcx.refresh().unwrap();
    }
    vcx.read(|cx| {
        let canvas = canvas.read(cx);
        assert!(canvas.selection().nodes.contains(&node));
        assert_eq!(
            canvas.source().read(cx).graph().nodes[&node].pos,
            CanvasPoint::new(100.0, 100.0),
        );
    });
}

#[gpui_kit::test]
fn standalone_canvas_suppresses_text_selection_on_header_and_background(cx: &mut TestAppContext) {
    assert_canvas_owned_presses_suppress_text_selection(cx, false);
}

#[gpui_kit::test]
fn initialized_kit_root_suppresses_text_selection_on_header_and_background(
    cx: &mut TestAppContext,
) {
    assert_canvas_owned_presses_suppress_text_selection(cx, true);
}

#[gpui_kit::test]
fn kit_clipboard_shortcuts_forward_copy_and_paste_events(cx: &mut TestAppContext) {
    let mut graph = Graph::new();
    let a = graph.add_node(Node::new("a", CanvasPoint::new(100.0, 100.0), ()));
    let b = graph.add_node(Node::new("b", CanvasPoint::new(350.0, 100.0), ()));
    graph.add_edge(Edge::between_nodes(a, b));
    let store = cx.new(|_| GraphStore::new(graph));
    let renderer = node_renderer(|_: &Entity<Store>, _, _, _| div().size(px(90.0)));
    let (handle, mut vcx, canvas) = mount(cx, false, move |cx| {
        FlowCanvas::new("clipboard", store, renderer, cx)
    });
    let events = Rc::new(RefCell::new(Vec::new()));
    vcx.update(|window, cx| {
        let events = events.clone();
        cx.subscribe(&canvas, move |_, event, _| {
            if matches!(
                event,
                FlowCanvasEvent::ClipboardCopied
                    | FlowCanvasEvent::Engine(CanvasEvent::ClipboardPasted { .. })
            ) {
                events.borrow_mut().push(event.clone());
            }
        })
        .detach();
        window.focus(&canvas.read(cx).focus_handle(cx), cx);
        canvas.update(cx, |canvas, cx| assert!(canvas.select_nodes([a, b], cx)));
    });
    vcx.refresh().unwrap();
    for key in ["c", "v", "d"] {
        vcx.dispatch_keystroke(
            handle,
            Keystroke {
                modifiers: Modifiers {
                    control: !cfg!(target_os = "macos"),
                    platform: cfg!(target_os = "macos"),
                    ..Modifiers::default()
                },
                key: key.into(),
                key_char: None,
            },
        );
    }
    let events = events.borrow();
    let [FlowCanvasEvent::ClipboardCopied, pasted, duplicated] = events.as_slice() else {
        panic!("expected copy, paste and duplicate events, got {events:?}");
    };
    for event in [pasted, duplicated] {
        let FlowCanvasEvent::Engine(CanvasEvent::ClipboardPasted { nodes, edges }) = event else {
            panic!("expected paste event, got {event:?}");
        };
        assert_eq!((nodes.len(), edges.len()), (2, 1));
    }
}

#[gpui_kit::test]
fn kit_native_frame_callbacks_settle_a_layout_animation(cx: &mut TestAppContext) {
    let mut graph = Graph::new();
    let origin = CanvasPoint::new(100.0, 100.0);
    let target = CanvasPoint::new(350.0, 100.0);
    let root = graph.add_node(Node::new("root", origin, ()).with_collapsed(true));
    let child = graph.add_node(Node::new("child", target, ()).with_branch_parent(root, 0));
    let store = cx.new(|_| GraphStore::new(graph));
    let renderer = node_renderer(|_: &Entity<Store>, _, _, _| div().size(px(90.0)));
    let (_, mut vcx, canvas) = mount(cx, false, move |cx| {
        FlowCanvas::new("fold", store, renderer, cx)
    });
    let measured_events = Rc::new(std::cell::Cell::new(0usize));
    let measured_counter = measured_events.clone();
    let layout_settled_events = Rc::new(std::cell::Cell::new(0usize));
    let layout_settled_counter = layout_settled_events.clone();
    vcx.update(|window, cx| {
        cx.subscribe(&canvas, move |_, event, _| {
            if matches!(event, FlowCanvasEvent::GeometryMeasured) {
                measured_counter.set(measured_counter.get() + 1);
            } else if matches!(
                event,
                FlowCanvasEvent::Engine(CanvasEvent::LayoutAnimationSettled)
            ) {
                layout_settled_counter.set(layout_settled_counter.get() + 1);
            }
        })
        .detach();
        cx.set_reduce_motion(false);
        canvas.update(cx, |canvas, cx| canvas.toggle_collapse(root, window, cx));
    });
    assert!(vcx.read(|cx| canvas.read(cx).is_layout_animating()));

    let mut previous_x = origin.x;
    let mut frames = 0;
    for _ in 0..32 {
        if !vcx.read(|cx| canvas.read(cx).engine().needs_tick()) {
            break;
        }
        vcx.executor().advance_clock(Duration::from_millis(16));
        assert!(vcx.update(|window, cx| window.simulate_next_frame(cx)) > 0);
        vcx.read(|cx| {
            let canvas = canvas.read(cx);
            let presentation = canvas.engine().presentation(canvas.source().read(cx));
            if let Some(pos) = presentation.node_visual_overrides.get(&child) {
                assert!(pos.x > previous_x && pos.x < target.x);
                previous_x = pos.x;
                frames += 1;
            }
        });
    }
    assert!(frames > 1);
    assert!(!vcx.read(|cx| canvas.read(cx).engine().needs_tick()));
    assert!(!vcx.read(|cx| canvas.read(cx).is_layout_animating()));
    assert_eq!(layout_settled_events.get(), 1);
    // Settling allows the newly revealed child's first canonical measurement, emitting one
    // deferred GeometryMeasured notification before the canvas goes completely idle.
    let measured_before_drain = measured_events.get();
    vcx.update(|window, cx| {
        assert_eq!(window.simulate_next_frame(cx), 1);
        assert_eq!(window.simulate_next_frame(cx), 0);
    });
    assert_eq!(measured_events.get(), measured_before_drain + 1);
}

#[gpui_kit::test]
fn styled_panel_and_safe_camera_work_on_both_kit_backends(cx: &mut TestAppContext) {
    use jellyflow::{EdgeMarkerKind, ViewInsets, ViewPoint, ViewRect, ViewSize};
    use jellyflow_gpui_kit::{
        BackgroundVignette, CanvasAppearance, CanvasBackground, CanvasChromeStyle, CanvasTheme,
        EdgeStyle, MiniMapNodeStyle, MiniMapPlacement, MiniMapStyle, StrokeCap,
        edge_style_resolver, minimap_style_resolver,
    };
    let mut graph = Graph::new();
    let a = graph.add_node(
        Node::new("a", CanvasPoint::new(100.0, 160.0), ())
            .with_sizing(NodeSizing::fixed(160.0, 80.0)),
    );
    let b = graph.add_node(
        Node::new("b", CanvasPoint::new(540.0, 260.0), ())
            .with_sizing(NodeSizing::fixed(160.0, 80.0)),
    );
    graph.add_edge(Edge::between_nodes(a, b));
    let store = cx.new(|_| GraphStore::new(graph));
    let insets = ViewInsets::new(48.0, 24.0, 80.0, 16.0);
    let theme = CanvasTheme::dark();
    let panel = ViewRect::new(ViewPoint::new(16.0, 48.0), ViewSize::new(180.0, 90.0));
    let appearance = CanvasAppearance::default()
        .with_theme(theme)
        .with_minimap(MiniMapPlacement::TopLeft)
        .with_minimap_style(
            MiniMapStyle::floating_dark()
                .with_insets(insets)
                .with_size(panel.size)
                .with_show_edges(false)
                .with_inner_padding_px(12.0),
        )
        .with_background(
            CanvasBackground::cross(24.0, 3.0, 1.0)
                .with_major_every(5)
                .with_vignette(BackgroundVignette::subtle_dark()),
        )
        .with_chrome(CanvasChromeStyle::default().with_connect_handle_show_plus(true));
    let (_, mut vcx, canvas) = mount(cx, false, move |cx| {
        FlowCanvas::new(
            "wave2",
            store,
            node_renderer(|_, _, _, _| div().size_full()),
            cx,
        )
        .with_spatial_preset()
        .with_appearance(appearance)
        .with_minimap_style_resolver(minimap_style_resolver(move |_, _, _| {
            MiniMapNodeStyle::default().with_accent_bar(theme.edge_hover)
        }))
        .with_edge_style_resolver(edge_style_resolver(move |_, _, _| {
            EdgeStyle::default()
                .with_taper(5.0, 1.5)
                .with_gradient(theme.edge_flow, theme.edge_reference)
                .with_halo(theme.grid, 4.0)
                .with_line_cap(StrokeCap::Round)
                .with_target_marker(EdgeMarkerKind::Arrow)
                .with_endpoint_backoff(6.0, 8.0)
        }))
    });
    vcx.update(|w, cx| {
        canvas.update(cx, |c, cx| {
            assert_eq!(c.minimap_bounds(), Some(panel));
            c.set_safe_insets(insets, cx);
            assert!(c.fit_nodes_with_insets(&[a, b], insets, None, w, cx));
            assert_eq!(c.safe_insets(), insets);
            assert!(!c.engine().needs_tick());
        })
    });
    vcx.refresh().unwrap();
    let before = vcx.read(|cx| canvas.read(cx).viewport());
    begin_press(&mut vcx, point(px(40.0), px(70.0)));
    assert!(vcx.read(|cx| canvas.read(cx).is_viewport_moving()));
    finish_drag(&mut vcx, point(px(124.0), px(90.0)));
    vcx.read(|cx| {
        let c = canvas.read(cx);
        assert_ne!(c.viewport(), before);
        assert!(!c.is_viewport_moving() && !c.engine().needs_tick());
    });
}
