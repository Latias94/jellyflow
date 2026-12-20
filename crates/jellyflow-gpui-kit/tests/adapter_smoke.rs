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
fn paint_layers_labels_and_reveal_work_on_both_kit_backends(cx: &mut TestAppContext) {
    use jellyflow::NodeLod;
    use jellyflow_gpui_kit::{
        CanvasLayerPainter, CanvasPaintLayer, RevealOptions, RevealPlan, RevealRestore,
        RevealTarget, RevealZoomPolicy, canvas_layer_painter,
    };
    let mut graph = Graph::new();
    let a = graph.add_node(Node::new("a", CanvasPoint::new(40., 100.), ()));
    let b = graph.add_node(Node::new("b", CanvasPoint::new(600., 100.), ()));
    let edge = graph.add_edge(Edge::between_nodes(a, b).with_label("Measured label"));
    let store = cx.new(|_| GraphStore::new(graph));
    let layers = Rc::new(RefCell::new(Vec::new()));
    let seen = layers.clone();
    let painter: CanvasLayerPainter<Store> = canvas_layer_painter(move |_, ctx, _, _| {
        let visible = ctx.visible_canvas.unwrap();
        assert_eq!(
            ctx.canvas_to_window(visible.origin),
            Some(ctx.bounds.origin)
        );
        assert_eq!(ctx.canvas_rect_to_window(visible), Some(ctx.bounds));
        assert_eq!(ctx.zoom(), 1.);
        seen.borrow_mut().push(ctx.layer());
    });
    let (_, mut vcx, canvas) = mount(cx, false, move |cx| {
        FlowCanvas::new(
            "layers",
            store,
            node_renderer(|_, _, _, _| div().size_full()),
            cx,
        )
        .with_layer_painter(painter)
    });
    assert!(layers.borrow().ends_with(&[
        CanvasPaintLayer::BehindBackdrop,
        CanvasPaintLayer::AboveBackdrop,
        CanvasPaintLayer::AboveForeground
    ]));
    vcx.update(|_, cx| {
        canvas.update(cx, |c, cx| {
            assert!(
                c.engine()
                    .hit_plan()
                    .unwrap()
                    .edge_label_bounds(edge)
                    .is_some()
            );
            c.set_layer_painter(None, cx);
            let opts = RevealOptions::default().with_zoom_policy(RevealZoomPolicy::MinZoom(1.5));
            let plan: RevealPlan = c.reveal_node(a, opts, None, cx).unwrap();
            assert_eq!(c.viewport(), plan.target_viewport);
            let restore: RevealRestore = plan.restore;
            c.restore_reveal(&restore, None, cx);
            assert_eq!(c.viewport(), restore.viewport);
            assert!(
                c.reveal_target(RevealTarget::Node(b), RevealOptions::default(), None, cx)
                    .is_some()
            );
            let pan = c.viewport().pan;
            let delta = CanvasPoint::new(32., -8.);
            c.compensate_world_shift(delta, cx);
            assert_eq!(c.viewport().pan, pan - delta);
            assert!(c.set_node_lod_override(a, Some(NodeLod::Overview), cx));
            c.clear_node_lod_overrides(cx);
            assert_eq!(c.engine().view().node_lod_override(a), None);
            assert!(!c.engine().needs_tick());
        });
    });
}

#[gpui_kit::test]
fn endpoint_marker_styles_paint_on_both_kit_backends(cx: &mut TestAppContext) {
    use jellyflow::EdgeMarkerKind;
    use jellyflow_gpui_kit::{EdgeStyle, edge_style_resolver};
    let mut graph = Graph::new();
    let a = graph.add_node(Node::new("a", CanvasPoint::new(40., 100.), ()));
    let b = graph.add_node(Node::new("b", CanvasPoint::new(600., 100.), ()));
    let first = graph.add_edge(Edge::between_nodes(a, b));
    graph.add_edge(Edge::between_nodes(b, a));
    let store = cx.new(|_| GraphStore::new(graph));
    let source = gpui::hsla(0.05, 0.9, 0.5, 1.);
    let target = gpui::hsla(0.75, 0.9, 0.5, 1.);
    let (_, mut vcx, canvas) = mount(cx, false, move |cx| {
        FlowCanvas::new(
            "markers",
            store,
            node_renderer(|_, _, _, _| div().size_full()),
            cx,
        )
        .with_edge_style_resolver(edge_style_resolver(move |_, item, _| {
            let style = EdgeStyle::default()
                .with_source_marker_color(source)
                .with_target_marker_color(target);
            if item.authored_edge() == Some(first) {
                style
                    .with_source_marker(EdgeMarkerKind::CircleOpen)
                    .with_target_marker(EdgeMarkerKind::DiamondOpen)
            } else {
                style
                    .with_source_marker(EdgeMarkerKind::Bar)
                    .with_target_marker(EdgeMarkerKind::CircleOpen)
            }
        }))
    });
    vcx.update(|window, _| {
        let quads = window.painted_quads();
        for color in [source, target] {
            assert!(
                quads
                    .iter()
                    .any(|q| q.border_color == color && q.border_widths.top.as_f32() > 0.)
            );
        }
    });
    assert!(!vcx.read(|cx| canvas.read(cx).engine().needs_tick()));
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

#[gpui_kit::test]
fn external_drop_has_one_commit_or_one_host_fallback(cx: &mut TestAppContext) {
    use jellyflow::{ApplyOutcome, CommitError, DropCommitOutcome, GraphChange};
    use jellyflow_gpui_kit::ExternalDragPayload;
    let mut graph: Graph = Graph::new();
    let node = graph.add_node(Node::new("card", CanvasPoint::new(80., 80.), ()));
    let moved = CanvasPoint::new(250., 260.);
    let store = cx.new(|_| GraphStore::new(graph));
    let calls = Rc::new(RefCell::new(Vec::new()));
    let observed = calls.clone();
    let (_, mut vcx, canvas) = mount(cx, false, move |cx| {
        FlowCanvas::new(
            "atomic-drop",
            store,
            node_renderer(|_, _, _, _| div().size_full()),
            cx,
        )
        .with_mindmap_preset()
        .with_drop_handler(move |store, request| {
            let id = request.external_payload_id.unwrap();
            observed.borrow_mut().push(id.clone());
            match id.as_str() {
                "fallback" => DropCommitOutcome::Unhandled,
                "noop" => DropCommitOutcome::Noop,
                "reject" => DropCommitOutcome::Rejected(CommitError::ReadOnly),
                "commit" => {
                    let mut batch = request.default_batch;
                    assert_eq!(
                        batch.expected_geometry_rev,
                        Some(store.revisions().geometry)
                    );
                    batch
                        .changes
                        .push(GraphChange::MoveNodes(vec![(node, moved)]));
                    let ApplyOutcome::Applied(receipt) = store.apply_change_batch(&batch) else {
                        panic!("expected a committed move")
                    };
                    DropCommitOutcome::Committed {
                        receipt,
                        semantic_completed: true,
                    }
                }
                _ => unreachable!(),
            }
        })
    });
    let events = Rc::new(RefCell::new(Vec::new()));
    vcx.update(|_, cx| {
        let events = events.clone();
        cx.subscribe(&canvas, move |_, event, _| {
            events.borrow_mut().push(event.clone())
        })
        .detach();
    });
    let ids = ["commit", "fallback", "noop", "reject"];
    for id in ids {
        vcx.update(|window, cx| {
            canvas.update(cx, |c, cx| {
                let result = c.commit_external_drag(
                    ExternalDragPayload::new(id, "card", "text"),
                    point(px(520.), px(230.)),
                    Modifiers::default(),
                    window,
                    cx,
                );
                assert_eq!(result.is_some(), id != "reject");
                assert_eq!(c.engine().view().doc_pos(node), Some(moved));
                assert_eq!(c.source().read(cx).graph().nodes[&node].pos, moved);
            })
        });
    }
    assert_eq!(calls.borrow().as_slice(), ids);
    let events = events.borrow();
    let fallbacks: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            FlowCanvasEvent::ExternalDrop { payload, .. } => Some(payload.id.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(fallbacks, ["fallback"]);
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, FlowCanvasEvent::GraphMutated))
            .count(),
        1
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(
                e,
                FlowCanvasEvent::Engine(CanvasEvent::DropCommitted { .. })
            ))
            .count(),
        1
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, FlowCanvasEvent::MutationRejected(CommitError::ReadOnly)))
            .count(),
        1
    );
}

#[gpui_kit::test]
fn ghost_slot_borrows_dispatch_view_and_clears_on_escape(cx: &mut TestAppContext) {
    let mut graph: Graph = Graph::new();
    let card = |x, y| {
        Node::new("card", CanvasPoint::new(x, y), ()).with_sizing(NodeSizing::fixed(80., 40.))
    };
    let moving = graph.add_node(card(100., 100.));
    let target = graph.add_node(card(400., 200.));
    let store = cx.new(|_| GraphStore::new(graph));
    let ghost = CanvasPoint::new(560., 310.);
    let (handle, mut vcx, canvas) = mount(cx, false, move |cx| {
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

#[gpui_kit::test]
fn summary_bracket_and_mixed_fork_use_independent_styles(cx: &mut TestAppContext) {
    use jellyflow::{
        BranchAttachment, BranchConnectorStyle, BranchSummary, CanvasProfile, EdgeMarkerKind,
        EdgeRoute, FloatingStrategy, NodeEmphasis,
    };
    use jellyflow_gpui_kit::{EdgeStyle, EdgeStyleTarget, StrokeCap, edge_style_resolver};

    let mut graph: Graph = Graph::new();
    let card = |x, y| {
        Node::new("card", CanvasPoint::new(x, y), ()).with_sizing(NodeSizing::fixed(80., 40.))
    };
    let root = graph.add_node(card(100., 180.));
    let fork = graph.add_node(card(400., 100.).with_branch_parent(root, 0));
    let floating = graph.add_node(
        card(400., 260.)
            .with_branch_parent(root, 1)
            .with_branch_connector(BranchConnectorStyle::new().with_attachment(
                BranchAttachment::Floating(FloatingStrategy::RectIntersection),
            )),
    );
    let summary = graph
        .add_node(card(600., 180.).with_branch_summary(BranchSummary::new(root, [fork, floating])));
    let store = cx.new(|_| GraphStore::new(graph));
    let ink = gpui::hsla(0.8, 0.9, 0.5, 1.);
    let seen = Rc::new(RefCell::new(Vec::new()));
    let observed = seen.clone();
    let (_, mut vcx, canvas) = mount(cx, false, move |cx| {
        FlowCanvas::new(
            "mixed-fork",
            store,
            node_renderer(|_, _, _, _| div().size_full()),
            cx,
        )
        .with_profile(
            CanvasProfile::mindmap().with_derived_structural_connectors(EdgeRoute::fork_spine()),
        )
        .with_edge_style_resolver(edge_style_resolver(move |_, target, _| match *target {
            EdgeStyleTarget::SummaryBracket {
                summary_node,
                parent,
                branch_depth,
                root_branch,
                selected,
                hovered,
                emphasis,
            } => {
                assert_eq!((summary_node, parent), (summary, root));
                assert_eq!((branch_depth, root_branch), (1, Some(summary)));
                assert_eq!(emphasis, NodeEmphasis::Normal);
                observed.borrow_mut().push((selected, hovered));
                EdgeStyle::default()
                    .with_color(ink)
                    .with_width(3.)
                    .with_dash(8., 4.)
                    .with_line_cap(StrokeCap::Square)
                    .with_halo(ink, 2.)
                    .with_target_marker(EdgeMarkerKind::Circle)
            }
            EdgeStyleTarget::Edge { target, .. } if target == fork => EdgeStyle::default()
                .with_color(gpui::hsla(0.3, 0.8, 0.5, 1.))
                .with_width(5.),
            EdgeStyleTarget::Edge { target, .. } if target == floating => EdgeStyle::default()
                .with_color(gpui::hsla(0.6, 0.8, 0.5, 1.))
                .with_width(2.),
            _ => panic!("unexpected target {target:?}"),
        }))
    });
    assert_eq!(seen.borrow().last(), Some(&(false, false)));
    vcx.read(|cx| {
        let c = canvas.read(cx);
        let plan = c.view_snapshot().build_edge_paint_plan(
            c.source().read(cx),
            c.viewport_size(),
            &c.current_presentation(cx),
        );
        assert_eq!(plan.fork_trunks.len(), 2);
        assert_eq!(plan.resting_edges.len(), 2);
        for item in &plan.resting_edges {
            assert_eq!(item.source_side, plan.fork_trunks[0].side);
            assert_eq!(item.has_fork_trunk, item.target == fork);
        }
    });
    // GPUI can split the circular marker into several quads with the same bounds.
    vcx.update(|window, _| {
        let quads = window.painted_quads();
        let marker = quads
            .iter()
            .find(|q| {
                q.background == gpui::solid_background(ink) && q.corner_radii.top_left.as_f32() > 0.
            })
            .expect("painted bracket endpoint");
        let center = marker.bounds.center();
        let scale = window.scale_factor();
        assert!((center.x.as_f32() / scale - 504.).abs() < 1.);
        assert!((center.y.as_f32() / scale - 300.).abs() < 1.);
    });
    let pos = point(px(630.), px(200.));
    vcx.simulate_mouse_move(pos, None, Modifiers::default());
    vcx.refresh().unwrap();
    assert_eq!(seen.borrow().last(), Some(&(false, true)));
    vcx.simulate_click(pos, Modifiers::default());
    vcx.refresh().unwrap();
    assert!(seen.borrow().last().unwrap().0);
}

#[gpui_kit::test]
fn derived_fork_styles_and_hits_need_no_authored_edge(cx: &mut TestAppContext) {
    use jellyflow::{CanvasProfile, EdgeRoute, ViewEdgeId};
    use jellyflow_gpui_kit::{
        EdgeStyle, EdgeStyleTarget, edge_hover_action_renderer, edge_style_resolver,
    };
    let mut graph: Graph = Graph::new();
    let card = |x, y| {
        Node::new("card", CanvasPoint::new(x, y), ()).with_sizing(NodeSizing::fixed(80., 40.))
    };
    let root = graph.add_node(card(100., 180.));
    let a = graph.add_node(card(400., 180.).with_branch_parent(root, 1));
    let b = graph.add_node(card(400., 300.).with_branch_parent(root, 2));
    let leaf = graph.add_node(card(650., 130.).with_branch_parent(a, 1));
    let store = cx.new(|_| GraphStore::new(graph));
    let red = gpui::hsla(0.01, 0.82, 0.54, 1.);
    let blue = gpui::hsla(0.58, 0.82, 0.54, 1.);
    let seen = Rc::new(RefCell::new(std::collections::BTreeSet::new()));
    let observed = seen.clone();
    let (_, mut vcx, canvas) = mount(cx, false, move |cx| {
        FlowCanvas::new(
            "derived-fork",
            store,
            node_renderer(|_, _, _, _| div().size_full().bg(gpui::rgb(0x36445b)).rounded_md()),
            cx,
        )
        .with_profile(
            CanvasProfile::mindmap().with_derived_structural_connectors(EdgeRoute::fork_spine()),
        )
        .with_context_menu(true)
        .with_edge_hover_action_renderer(edge_hover_action_renderer(|_, _, _, _| -> gpui::Div {
            panic!("derived branch has no authored action")
        }))
        .with_edge_style_resolver(edge_style_resolver(move |_, target, _| {
            assert!(target.is_derived_structural());
            assert_eq!(target.authored_edge(), None);
            let EdgeStyleTarget::Edge {
                view_edge,
                source,
                target,
                effective_source,
                effective_target,
                branch_depth,
                root_branch,
                ..
            } = *target
            else {
                unreachable!()
            };
            assert_eq!(view_edge, ViewEdgeId::Structural(target));
            assert_eq!((source, target), (effective_source, effective_target));
            observed
                .borrow_mut()
                .insert((source, target, branch_depth, root_branch));
            EdgeStyle::default()
                .with_color(if root_branch == Some(a) { red } else { blue })
                .with_width(6. / f32::from(branch_depth))
        }))
    });
    assert_eq!(
        *seen.borrow(),
        [
            (root, a, 1, Some(a)),
            (root, b, 1, Some(b)),
            (a, leaf, 2, Some(a))
        ]
        .into_iter()
        .collect()
    );
    vcx.read(|cx| {
        let c = canvas.read(cx);
        let plan = c.view_snapshot().build_edge_paint_plan(
            c.source().read(cx),
            c.viewport_size(),
            &c.current_presentation(cx),
        );
        // Each parent emits its horizontal stem plus vertical spine segment as deduplicated trunks.
        assert_eq!(plan.fork_trunks.len(), 4);
        for parent in [root, a] {
            assert_eq!(
                plan.fork_trunks
                    .iter()
                    .filter(|t| t.parent == parent)
                    .count(),
                2
            );
        }
    });
    let pos = point(px(300.), px(200.));
    vcx.simulate_mouse_move(pos, None, Modifiers::default());
    vcx.refresh().unwrap();
    vcx.simulate_click(pos, Modifiers::default());
    let selection = vcx.read(|cx| canvas.read(cx).selection());
    assert!(selection.structural_branches.contains(&a));
    assert!(selection.edges.is_empty());
    let menu = Rc::new(std::cell::Cell::new(None));
    vcx.update(|_, cx| {
        let menu = menu.clone();
        cx.subscribe(&canvas, move |_, event, _| {
            if let FlowCanvasEvent::ContextMenu(request) = event {
                menu.set(Some(request.target));
            }
        })
        .detach();
    });
    vcx.simulate_mouse_down(pos, MouseButton::Right, Modifiers::default());
    vcx.simulate_mouse_up(pos, MouseButton::Right, Modifiers::default());
    assert_eq!(menu.get(), Some(jellyflow::HitTarget::StructuralBranch(a)));
}
