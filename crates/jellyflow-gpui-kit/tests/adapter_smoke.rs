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
                        .child(ctx.selectable_text("selectable-body", "  Alpha Beta Gamma  ")),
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
    assert!(
        selected.starts_with(' ') || selected.ends_with(' '),
        "{selected:?}"
    );
    assert_eq!(clipboard.as_deref(), Some(selected.as_str()));
    vcx.dispatch_keystroke(window, Keystroke::parse("escape").unwrap());
    assert!(!vcx.update(TextSelection::has_selection));

    // The Kit projection may omit a range consisting solely of whitespace.
    // Copy still belongs to that selection even with a selected graph node.
    vcx.update(|_, cx| canvas.update(cx, |c, cx| c.select_node(Some(node), cx)));
    vcx.refresh().unwrap();
    begin_press(&mut vcx, start);
    finish_drag(&mut vcx, point(px(116.), px(148.)));
    assert!(vcx.update(|w, cx| canvas.update(cx, |c, cx| c.has_text_selection(w, cx))));
    vcx.dispatch_keystroke(window, measured_canvas::command("c"));
    assert!(!vcx.read(|cx| canvas.read(cx).source().read(cx).has_clipboard()));
    vcx.dispatch_keystroke(window, Keystroke::parse("escape").unwrap());
    vcx.update(|_, cx| canvas.update(cx, |c, cx| c.clear_selection(cx)));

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
        canvas.update(cx, |canvas, cx| {
            canvas.toggle_view_collapsed(root, window, cx)
        });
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
        CanvasAppearance, CanvasBackground, CanvasChromeStyle, CanvasTheme, ConnectHandleGlyph,
        ConnectHandleVisualStyle, EdgeStyle, MiniMapNodeStyle, MiniMapPlacement, StrokeCap,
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
    let accent = theme.edges.hover;
    let panel = ViewRect::new(ViewPoint::new(16.0, 48.0), ViewSize::new(180.0, 90.0));
    let appearance = CanvasAppearance::default()
        .with_theme(theme.clone())
        .with_minimap_style(CanvasTheme::floating_minimap_dark())
        .with_minimap_show_edges(false)
        .with_background(
            CanvasBackground::cross(24.0, 3.0, 1.0)
                .with_major_every(5)
                .with_vignette(CanvasTheme::subtle_vignette_dark()),
        )
        .with_chrome(
            CanvasChromeStyle::default()
                .with_connect_handle_visual_style(ConnectHandleVisualStyle::Progressive)
                .with_connect_handle_hover_glyph(ConnectHandleGlyph::Plus),
        );
    let (_, mut vcx, canvas) = mount(cx, false, move |cx| {
        let mut profile = jellyflow::CanvasProfile::spatial_hypertext();
        profile.scene.minimap.placement = MiniMapPlacement::TopLeft;
        profile.scene.minimap.insets = insets;
        profile.scene.minimap.size = panel.size;
        profile.scene.minimap.inner_padding_px = 12.;
        FlowCanvas::new(
            "wave2",
            store,
            node_renderer(|_, _, _, _| div().size_full()),
            cx,
        )
        .with_profile(profile)
        .with_appearance(appearance)
        .with_minimap_style_resolver(minimap_style_resolver(move |_, _, _| {
            MiniMapNodeStyle::default().with_accent_bar(accent)
        }))
        .with_edge_style_resolver(edge_style_resolver(move |_, _, _| {
            EdgeStyle::default()
                .with_taper(5.0, 1.5)
                .with_gradient(theme.edges.flow, theme.edges.reference)
                .with_halo(jellyflow_gpui_kit::EdgeHalo::new(theme.surface.grid).with_width(4.0))
                .with_cap(StrokeCap::Round)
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
        .with_drop_handler(move |store, _view, request| {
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
                    ExternalDragPayload::new(id, "card").with_body("text"),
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
        .with_edge_style_resolver(edge_style_resolver(move |_, target, _| match target {
            EdgeStyleTarget::SummaryBracket { item } => {
                let jellyflow::SummaryBracketPaintItem {
                    summary_node,
                    parent,
                    branch_depth,
                    root_branch,
                    selected,
                    hovered,
                    emphasis,
                    ..
                } = *item;
                assert_eq!((summary_node, parent), (summary, root));
                assert_eq!((branch_depth, root_branch), (1, Some(summary)));
                assert_eq!(emphasis, NodeEmphasis::Normal);
                observed.borrow_mut().push((selected, hovered));
                EdgeStyle::default()
                    .with_color(ink)
                    .with_width(3.)
                    .with_dash(8., 4.)
                    .with_cap(StrokeCap::Square)
                    .with_halo(jellyflow_gpui_kit::EdgeHalo::new(ink).with_width(2.))
                    .with_target_marker(EdgeMarkerKind::Circle)
            }
            EdgeStyleTarget::SharedTrunk { .. } => EdgeStyle::default(),
            EdgeStyleTarget::Edge { item, .. } if item.target == fork => EdgeStyle::default()
                .with_color(gpui::hsla(0.3, 0.8, 0.5, 1.))
                .with_width(5.),
            EdgeStyleTarget::Edge { item, .. } if item.target == floating => EdgeStyle::default()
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
        assert_eq!(plan.shared_trunks.len(), 1);
        assert_eq!(
            plan.trunk_commands(&plan.shared_trunks[0]).unwrap().len(),
            4
        );
        assert_eq!(plan.resting_edges.len(), 2);
        for item in &plan.resting_edges {
            assert_eq!(item.source_side, plan.shared_trunks[0].group.side);
            assert_eq!(item.trunk_group.is_some(), item.target == fork);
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
        // Circle target marker (radius 3.8 at zoom 1.0) sits tangentially inset along the
        // brace tip arriving from spine x=552 to rim x=504 (center x = 504 + 3.8 = 507.8).
        assert!((center.x.as_f32() / scale - 507.8).abs() < 1.);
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
            if matches!(target, EdgeStyleTarget::SharedTrunk { .. }) {
                return EdgeStyle::default();
            }
            assert!(target.is_derived_structural());
            assert_eq!(target.authored_edge(), None);
            let EdgeStyleTarget::Edge { item, .. } = target else {
                unreachable!()
            };
            let jellyflow::EdgePaintItem {
                view_edge,
                source,
                target,
                effective_source,
                effective_target,
                branch_depth,
                root_branch,
                ..
            } = *item;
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
        assert_eq!(plan.shared_trunks.len(), 2);
        for parent in [root, a] {
            assert_eq!(
                plan.shared_trunks
                    .iter()
                    .filter(|t| t.group.parent == parent)
                    .map(|t| plan.trunk_commands(t).unwrap().len() / 2)
                    .sum::<usize>(),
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

mod measured_canvas {
    use super::*;
    use gpui::{IntoElement, hsla};
    use jellyflow_gpui_kit::{
        CanvasPaintLayer, EdgeStyle, NodeAdornment, TextSelectionHost, canvas_layer_painter,
        edge_label_renderer, edge_style_resolver, node_adornment_renderer,
    };
    use std::cell::Cell;
    fn open_canvas<S: jellyflow::GraphCommandTarget + 'static>(
        cx: &mut TestAppContext,
        build: impl FnOnce(&mut Context<FlowCanvas<S>>) -> FlowCanvas<S> + 'static,
    ) -> (AnyWindowHandle, VisualTestContext, Entity<FlowCanvas<S>>) {
        let w = cx.open_window(size(px(900.), px(640.)), move |_, cx| build(cx));
        let canvas = w.root(cx).unwrap();
        let handle = w.into();
        let mut vcx = VisualTestContext::from_window(handle, cx);
        vcx.refresh().unwrap();
        (handle, vcx, canvas)
    }
    pub(super) fn command(key: &str) -> Keystroke {
        Keystroke {
            modifiers: Modifiers {
                control: !cfg!(target_os = "macos"),
                platform: cfg!(target_os = "macos"),
                ..Modifiers::default()
            },
            key: key.into(),
            key_char: None,
        }
    }
    use jellyflow_gpui_kit::{CanvasPart, HostPartId, RevealOutcome};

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

    #[gpui_kit::test]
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

    #[gpui_kit::test]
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

    #[gpui_kit::test]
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

    #[gpui_kit::test]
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

    #[gpui_kit::test]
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

    #[gpui_kit::test]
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
            Node::new("a", CanvasPoint::new(40., 100.), ())
                .with_sizing(NodeSizing::fixed(100., 60.)),
        );
        let b = graph.add_node(
            Node::new("b", CanvasPoint::new(600., 100.), ())
                .with_sizing(NodeSizing::fixed(100., 60.)),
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
                    .with_halo(
                        jellyflow_gpui_kit::EdgeHalo::new(hsla(0.2, 1., 0.5, 0.4)).with_width(5.),
                    )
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

    #[gpui_kit::test]
    fn border_adornments_leave_body_size_and_handle_priority_intact(cx: &mut TestAppContext) {
        use jellyflow::{AdornmentPlacement, CanvasSize, HitTarget, NodeLayer, ViewPoint};
        let mut graph: Graph = Graph::new();
        let id = graph.add_node(
            Node::new("body", CanvasPoint::new(100., 100.), ())
                .with_sizing(NodeSizing::auto())
                .with_resizable(true),
        );
        let source = cx.new(|_| GraphStore::new(graph));
        let hovered = Rc::new(Cell::new(false));
        let observed = hovered.clone();
        let (_, mut vcx, canvas) = open_canvas(cx, move |cx| {
            FlowCanvas::new(
                "adornment",
                source,
                node_renderer(|_, _, _, _| div().w(px(160.)).h(px(80.))),
                cx,
            )
            .with_spatial_preset()
            .with_node_adornment_renderer(node_adornment_renderer(move |_, ctx, _, _| {
                observed.set(ctx.is_slot_hovered(7));
                assert!(!ctx.is_slot_hovered(8));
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
                if let FlowCanvasEvent::Engine(CanvasEvent::NodeAdornmentClicked {
                    node,
                    slot: 7,
                }) = event
                {
                    assert_eq!(*node, id);
                    clicks.set(clicks.get() + 1);
                }
            })
            .detach();
        });
        vcx.simulate_mouse_move(point(px(244.), px(124.)), None, Modifiers::default());
        vcx.refresh().unwrap();
        assert!(hovered.get());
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

    #[gpui_kit::test]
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

    #[gpui_kit::test]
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
        vcx.update(|w, cx| {
            canvas.update(cx, |c, cx| c.sync_modifiers(Modifiers::default(), w, cx))
        });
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
        vcx.update(|_, cx| canvas.update(cx, |c, cx| assert!(c.copy_selection(cx))));
        selected.set(true);
        vcx.dispatch_keystroke(window, command("v"));
        assert!(!selected.get());
        assert_eq!(
            vcx.read(|cx| canvas.read(cx).source().read(cx).graph().nodes.len()),
            2
        );
        selected.set(true);
        vcx.dispatch_keystroke(window, Keystroke::parse("delete").unwrap());
        assert!(!selected.get());
        assert_eq!(
            vcx.read(|cx| canvas.read(cx).source().read(cx).graph().nodes.len()),
            1
        );
    }

    #[gpui_kit::test]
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
        vcx.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string("old".into())));
        vcx.dispatch_keystroke(window, command("v"));
        assert_eq!(
            vcx.read(|cx| canvas.read(cx).source().read(cx).graph().nodes.len()),
            1
        );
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

    #[gpui_kit::test]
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
}

struct Pair {
    left: Option<Entity<Canvas>>,
    right: Entity<Canvas>,
    split: f32,
}

impl gpui::Render for Pair {
    fn render(&mut self, _: &mut gpui::Window, _: &mut Context<Self>) -> impl gpui::IntoElement {
        use gpui::IntoElement;
        let left = match &self.left {
            Some(canvas) => canvas.clone().into_any_element(),
            None => div()
                .pt(px(70.))
                .pl(px(50.))
                .child(gpui::base::SelectableText::new("external", "Outside text"))
                .into_any_element(),
        };
        div()
            .size_full()
            .flex()
            .child(div().w(px(self.split)).h_full().child(left))
            .child(
                div()
                    .w(px(880. - self.split))
                    .h_full()
                    .child(self.right.clone()),
            )
    }
}

fn text_canvas(cx: &mut TestAppContext, name: &'static str) -> Entity<Canvas> {
    let mut graph: Graph = Graph::new();
    let node = graph.add_node(
        Node::new("text", CanvasPoint::new(50., 70.), ()).with_sizing(NodeSizing::fixed(230., 90.)),
    );
    let store = cx.new(|_| GraphStore::new(graph));
    cx.new(|cx| {
        let mut canvas = FlowCanvas::new(
            name,
            store,
            node_renderer(move |_, ctx, _, _| {
                div().size_full().child(ctx.selectable_text(
                    "body",
                    if name == "left" {
                        "Alpha Beta Gamma"
                    } else {
                        "Sibling only"
                    },
                ))
            }),
            cx,
        );
        let mut profile = canvas.profile();
        profile.text = TextDragPolicy::SelectWhenSelected;
        canvas.set_profile(profile, cx);
        canvas.select_node(Some(node), cx);
        canvas
    })
}

#[gpui_kit::test]
fn neighboring_canvas_cannot_claim_copy_or_clear_a_native_range(cx: &mut TestAppContext) {
    let left = text_canvas(cx, "left");
    let right = text_canvas(cx, "right");
    let window = cx.open_window(size(px(880.), px(480.)), |_, _| Pair {
        left: Some(left.clone()),
        right: right.clone(),
        split: 440.,
    });
    let mut vcx = VisualTestContext::from_window(window.into(), cx);
    vcx.refresh().unwrap();
    begin_press(&mut vcx, point(px(52.), px(78.)));
    vcx.simulate_mouse_move(
        point(px(180.), px(78.)),
        Some(MouseButton::Left),
        Modifiers::default(),
    );
    finish_drag(&mut vcx, point(px(610.), px(78.)));
    let text = vcx.update(TextSelection::selected_text);
    assert!(
        text.contains("Alpha") && !text.contains("Sibling"),
        "{text:?}"
    );
    vcx.dispatch_keystroke(window.into(), measured_canvas::command("c"));
    let clipboard = vcx.read(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(clipboard.as_deref(), Some(text.as_str()));
    vcx.update(|w, cx| {
        assert!(left.update(cx, |c, cx| c.has_text_selection(w, cx)));
        assert!(!right.update(cx, |c, cx| c.has_text_selection(w, cx)));
        w.focus(&right.read(cx).focus_handle(cx), cx);
    });
    vcx.refresh().unwrap();
    vcx.dispatch_keystroke(window.into(), measured_canvas::command("c"));
    assert!(vcx.read(|cx| right.read(cx).source().read(cx).has_clipboard()));
    vcx.dispatch_keystroke(window.into(), Keystroke::parse("escape").unwrap());
    assert_eq!(vcx.update(TextSelection::selected_text), text);
}

#[gpui_kit::test]
fn moved_and_resized_canvas_keeps_text_ownership_on_cut(cx: &mut TestAppContext) {
    let right = text_canvas(cx, "right");
    let window = cx.open_window(size(px(880.), px(480.)), |_, _| Pair {
        left: None,
        right: right.clone(),
        split: 300.,
    });
    let pair = window.root(cx).unwrap();
    let mut vcx = VisualTestContext::from_window(window.into(), cx);
    vcx.refresh().unwrap();
    begin_press(&mut vcx, point(px(352.), px(78.)));
    finish_drag(&mut vcx, point(px(470.), px(78.)));
    assert!(vcx.update(TextSelection::selected_text).contains("Sibling"));
    vcx.update(|_, cx| {
        pair.update(cx, |pair, cx| {
            pair.split = 480.;
            cx.notify();
        })
    });
    vcx.refresh().unwrap();
    assert!(vcx.update(|w, cx| right.update(cx, |c, cx| c.has_text_selection(w, cx))));
    vcx.dispatch_keystroke(window.into(), measured_canvas::command("x"));
    assert_eq!(
        vcx.read(|cx| right.read(cx).source().read(cx).graph().nodes.len()),
        1
    );
    vcx.dispatch_keystroke(window.into(), Keystroke::parse("escape").unwrap());
    assert!(!vcx.update(TextSelection::has_selection));
    assert_eq!(vcx.read(|cx| right.read(cx).selection().nodes.len()), 1);
}

#[gpui_kit::test]
fn shift_click_in_another_canvas_cannot_extend_the_previous_range(cx: &mut TestAppContext) {
    let left = text_canvas(cx, "left");
    let right = text_canvas(cx, "right");
    right.update(cx, |c, cx| {
        let mut profile = c.profile();
        profile.text = TextDragPolicy::SelectText;
        c.set_profile(profile, cx);
    });
    let window = cx.open_window(size(px(880.), px(480.)), |_, _| Pair {
        left: Some(left),
        right,
        split: 440.,
    });
    let mut vcx = VisualTestContext::from_window(window.into(), cx);
    vcx.refresh().unwrap();
    begin_press(&mut vcx, point(px(52.), px(78.)));
    finish_drag(&mut vcx, point(px(180.), px(78.)));
    assert!(vcx.update(TextSelection::selected_text).contains("Alpha"));
    vcx.simulate_click(
        point(px(550.), px(78.)),
        Modifiers {
            shift: true,
            ..Default::default()
        },
    );
    assert!(!vcx.update(TextSelection::has_selection));
}

#[gpui_kit::test]
fn dragging_from_a_non_canvas_pane_stops_at_canvas_entry(cx: &mut TestAppContext) {
    let right = text_canvas(cx, "right");
    let window = cx.open_window(size(px(880.), px(480.)), |_, _| Pair {
        left: None,
        right,
        split: 440.,
    });
    let mut vcx = VisualTestContext::from_window(window.into(), cx);
    vcx.refresh().unwrap();
    begin_press(&mut vcx, point(px(52.), px(78.)));
    vcx.simulate_mouse_move(
        point(px(170.), px(78.)),
        Some(MouseButton::Left),
        Modifiers::default(),
    );
    let text = vcx.update(TextSelection::selected_text);
    assert!(text.contains("Outside"), "{text:?}");
    finish_drag(&mut vcx, point(px(610.), px(78.)));
    assert_eq!(vcx.update(TextSelection::selected_text), text);
}

#[gpui_kit::test]
fn dual_standalone_canvases_suppress_card_double_clicks_before_word_selection(
    cx: &mut TestAppContext,
) {
    let left = text_canvas(cx, "left");
    let right = text_canvas(cx, "right");
    let window = cx.open_window(size(px(880.), px(480.)), |_, _| Pair {
        left: Some(left.clone()),
        right,
        split: 440.,
    });
    let mut vcx = VisualTestContext::from_window(window.into(), cx);
    for policy in [
        TextDragPolicy::SelectWhenSelected,
        TextDragPolicy::DragCardUnlessEditing,
    ] {
        vcx.update(|_, cx| {
            left.update(cx, |c, cx| {
                c.clear_selection(cx);
                let mut profile = c.profile();
                profile.text = policy;
                c.set_profile(profile, cx);
            })
        });
        vcx.refresh().unwrap();
        let position = point(px(64.), px(78.));
        vcx.simulate_mouse_move(position, None, Modifiers::default());
        vcx.simulate_event(gpui::MouseDownEvent {
            position,
            button: MouseButton::Left,
            modifiers: Modifiers::default(),
            click_count: 2,
            first_mouse: false,
        });
        assert!(vcx.read(GlobalState::is_text_selection_suppressed));
        assert!(!vcx.update(TextSelection::has_selection));
        vcx.simulate_mouse_up(position, MouseButton::Left, Modifiers::default());
    }
}

#[gpui_kit::test]
fn full_selection_publishes_one_resolved_programmatic_event(cx: &mut TestAppContext) {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(Node::new("root", CanvasPoint::default(), ()));
    let child = graph
        .add_node(Node::new("child", CanvasPoint::new(300., 100.), ()).with_branch_parent(root, 0));
    let edge = graph.add_edge(Edge::between_nodes(root, child));
    let source = cx.new(|_| GraphStore::new(graph));
    let (_, mut vcx, canvas) = mount(cx, false, move |cx| {
        FlowCanvas::new(
            "selection",
            source,
            node_renderer(|_, _, _, _| div().size_full()),
            cx,
        )
        .with_profile(
            jellyflow::CanvasProfile::mindmap()
                .with_derived_structural_connectors(jellyflow::EdgeRoute::fork_spine()),
        )
    });
    let events = Rc::new(RefCell::new(Vec::new()));
    let mut selection = jellyflow::Selection::default();
    selection.nodes.insert(root);
    selection.edges.insert(edge);
    selection.structural_branches.insert(child);
    vcx.update(|_, cx| {
        let events = events.clone();
        cx.subscribe(&canvas, move |_, event, _| {
            if let FlowCanvasEvent::Engine(CanvasEvent::SelectionChanged {
                selection,
                origin: jellyflow::ChangeOrigin::Programmatic,
            }) = event
            {
                events.borrow_mut().push(selection.clone());
            }
        })
        .detach();
        canvas.update(cx, |c, cx| {
            assert!(c.set_selection(selection.clone(), cx));
            assert!(!c.set_selection(selection.clone(), cx));
            assert_eq!(c.selection(), selection);
        });
    });
    assert_eq!(*events.borrow(), vec![selection]);
}

#[gpui_kit::test]
fn passthrough_copy_reaches_the_parent_action(cx: &mut TestAppContext) {
    use gpui::InteractiveElement as _;
    struct Parent(Entity<Canvas>, Rc<std::cell::Cell<bool>>);
    impl gpui::Render for Parent {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut Context<Self>,
        ) -> impl gpui::IntoElement {
            let handled = self.1.clone();
            div()
                .size_full()
                .on_action(move |_: &gpui::base::input::Copy, _, _| handled.set(true))
                .child(self.0.clone())
        }
    }
    let canvas = text_canvas(cx, "left");
    let handled = Rc::new(std::cell::Cell::new(false));
    let window = cx.open_window(size(px(500.), px(320.)), |_, _| {
        Parent(canvas.clone(), handled.clone())
    });
    let mut vcx = VisualTestContext::from_window(window.into(), cx);
    vcx.update(|w, cx| {
        w.focus(&canvas.read(cx).focus_handle(cx), cx);
        canvas.update(cx, |c, cx| {
            c.set_tool_mode(jellyflow::ToolMode::Passthrough, cx)
        });
    });
    vcx.refresh().unwrap();
    vcx.dispatch_action(gpui::base::input::Copy);
    assert!(handled.get());
    vcx.dispatch_keystroke(window.into(), measured_canvas::command("c"));
    assert!(!vcx.read(|cx| canvas.read(cx).source().read(cx).has_clipboard()));
}

#[gpui_kit::test]
fn copy_action_respects_the_external_editor_fence(cx: &mut TestAppContext) {
    let (window, mut vcx, canvas, node) = mount_canvas(cx, true);
    vcx.update(|w, cx| {
        w.focus(&canvas.read(cx).focus_handle(cx), cx);
        canvas.update(cx, |canvas, cx| {
            assert!(canvas.select_node(Some(node), cx));
            canvas.set_external_text_editing(true, cx);
        });
    });
    vcx.refresh().unwrap();
    vcx.dispatch_action(gpui::base::input::Copy);
    vcx.dispatch_keystroke(window, measured_canvas::command("c"));
    assert!(!vcx.read(|cx| canvas.read(cx).source().read(cx).has_clipboard()));

    vcx.update(|_, cx| {
        canvas.update(cx, |canvas, cx| canvas.set_external_text_editing(false, cx));
    });
    vcx.dispatch_action(gpui::base::input::Copy);
    assert!(vcx.read(|cx| canvas.read(cx).source().read(cx).has_clipboard()));
}

#[gpui_kit::test]
fn root_keyboard_copy_respects_unbind_and_resolver_but_menu_copy_still_works(
    cx: &mut TestAppContext,
) {
    use jellyflow::{KeyBindingOverride, KeyChord, KeymapOverrides, LogicalKey};
    let (window, mut ui, canvas, node) = mount_canvas(cx, true);
    ui.update(|w, cx| {
        w.focus(&canvas.read(cx).focus_handle(cx), cx);
        canvas.update(cx, |c, cx| {
            c.select_node(Some(node), cx);
            let mut map = KeymapOverrides::default();
            map.unbind(KeyChord::secondary(LogicalKey::Char('c')));
            c.set_keymap_overrides(map, cx);
        });
    });
    ui.refresh().unwrap();
    ui.dispatch_keystroke(window, measured_canvas::command("c"));
    assert!(!ui.read(|cx| canvas.read(cx).source().read(cx).has_clipboard()));
    ui.update(|_, cx| {
        canvas.update(cx, |c, cx| {
            c.set_keymap_overrides(KeymapOverrides::default(), cx);
            c.set_key_resolver(Some(Rc::new(|_| KeyBindingOverride::Unbound)));
        })
    });
    ui.dispatch_keystroke(window, measured_canvas::command("c"));
    assert!(!ui.read(|cx| canvas.read(cx).source().read(cx).has_clipboard()));
    ui.dispatch_action(gpui::base::input::Copy);
    assert!(ui.read(|cx| canvas.read(cx).source().read(cx).has_clipboard()));
}

#[gpui_kit::test]
fn root_tab_and_reverse_tab_obey_pane_navigation(cx: &mut TestAppContext) {
    use jellyflow::TabNavigationPolicy::*;
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(Node::new("a", CanvasPoint::new(40., 100.), ()));
    let b = graph.add_node(Node::new("b", CanvasPoint::new(340., 100.), ()));
    let store = cx.new(|_| GraphStore::new(graph));
    let (_, mut ui, canvas) = mount(cx, true, move |cx| {
        FlowCanvas::new(
            "tabs",
            store,
            node_renderer(|_, _, _, _| div().size_full()),
            cx,
        )
    });
    for policy in [CycleNodes, ExitAtBoundary, Host] {
        ui.update(|window, cx| {
            window.focus(&canvas.read(cx).focus_handle(cx), cx);
            canvas.update(cx, |c, cx| {
                c.set_tab_navigation_policy(policy, cx);
                c.select_node(Some(a), cx);
            });
        });
        ui.refresh().unwrap();
        let selected = |ui: &VisualTestContext, node| {
            ui.read(|cx| canvas.read(cx).selection().nodes.contains(&node))
        };
        ui.simulate_keystrokes("tab");
        assert!(selected(&ui, if policy == Host { a } else { b }));
        if policy == Host {
            continue;
        }
        ui.simulate_keystrokes("shift-tab");
        assert!(selected(&ui, a));
        ui.simulate_keystrokes("shift-tab");
        assert!(selected(&ui, if policy == CycleNodes { b } else { a }));
    }
}

#[gpui_kit::test]
fn root_tab_handoff_focuses_adjacent_controls(cx: &mut TestAppContext) {
    use gpui::InteractiveElement as _;
    use jellyflow::{KeyChord, KeymapOverrides, LogicalKey, ModifiersState, TabNavigationPolicy};
    struct Parent(gpui::FocusHandle, Entity<Canvas>, gpui::FocusHandle);
    impl gpui::Render for Parent {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut Context<Self>,
        ) -> impl gpui::IntoElement {
            div()
                .size_full()
                .child(div().track_focus(&self.0).child("Before"))
                .child(self.1.clone())
                .child(div().track_focus(&self.2).child("After"))
        }
    }
    cx.update(gpui_kit::init);
    let mut graph: Graph = Graph::new();
    let node = graph.add_node(Node::new("card", CanvasPoint::new(40., 100.), ()));
    let store = cx.new(|_| GraphStore::new(graph));
    let canvas = cx.new(|cx| FlowCanvas::new("tabs", store, node_renderer(|_, _, _, _| div()), cx));
    let before = cx.update(|cx| cx.focus_handle().tab_index(0).tab_stop(true));
    let after = cx.update(|cx| cx.focus_handle().tab_index(0).tab_stop(true));
    let parent = cx.new(|_| Parent(before.clone(), canvas.clone(), after.clone()));
    let window = cx.open_window(size(px(900.), px(640.)), move |window, cx| {
        Root::new(parent, window, cx)
    });
    let mut ui = VisualTestContext::from_window(window.into(), cx);
    let mut unbound = KeymapOverrides::default();
    for mods in [ModifiersState::NONE, ModifiersState::SHIFT] {
        unbound.unbind(KeyChord::new(LogicalKey::Tab, mods));
    }
    for map in [
        unbound,
        KeymapOverrides::host_only(),
        KeymapOverrides::default(),
    ] {
        for (key, target) in [("tab", &after), ("shift-tab", &before)] {
            ui.update(|window, cx| {
                window.focus(&canvas.read(cx).focus_handle(cx), cx);
                canvas.update(cx, |c, cx| {
                    c.set_tab_navigation_policy(TabNavigationPolicy::ExitAtBoundary, cx);
                    c.set_keymap_overrides(map.clone(), cx);
                    c.select_node(Some(node), cx);
                });
            });
            ui.refresh().unwrap();
            ui.simulate_keystrokes(key);
            ui.update(|window, _| assert!(target.is_focused(window), "{key} {map:?}"));
        }
    }
}
