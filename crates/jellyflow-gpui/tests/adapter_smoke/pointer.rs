use gpui::{
    AppContext as _, Entity, Focusable as _, InteractiveElement as _, Keystroke, Modifiers,
    MouseButton, ParentElement as _, StatefulInteractiveElement as _, Styled as _, TestAppContext,
    div, point, px,
};
use jellyflow::{
    CanvasEvent, CanvasPoint, Graph, GraphSource as _, GraphStore, InputPreset, Node, NodeSizing,
    ToolMode,
};
use jellyflow_gpui::{FlowCanvas, FlowCanvasEvent, node_renderer};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::support::{mount_canvas, mount_with_side_pane};

#[gpui::test]
fn clicking_embedded_editor_yields_backspace_and_delete_to_the_editor(cx: &mut TestAppContext) {
    let mut graph = Graph::<String, (), ()>::new();
    let node_id = graph.add_node(
        Node::new(
            "card",
            CanvasPoint::new(100.0, 100.0),
            "editable".to_owned(),
        )
        .with_sizing(NodeSizing::fixed(200.0, 90.0)),
    );
    let store = cx.new(|_| GraphStore::new(graph));
    let child_focus = cx.update(|cx| cx.focus_handle());
    let child_focus_render = child_focus.clone();
    let editor_keys = Rc::new(RefCell::new(Vec::<String>::new()));
    let render_keys = editor_keys.clone();

    let renderer = node_renderer(
        move |_src: &Entity<GraphStore<String, (), ()>>, _ctx, _window, _cx| {
            let focus = child_focus_render.clone();
            let keys = render_keys.clone();
            div()
                .size_full()
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    window.focus(&focus, cx)
                })
                .child(
                    div()
                        .w(px(80.0))
                        .h(px(30.0))
                        .track_focus(&child_focus_render)
                        .on_key_down(move |event, _, _| {
                            keys.borrow_mut().push(event.keystroke.key.clone());
                        })
                        .child("editor"),
                )
        },
    );
    let (window, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new("embedded-editor", store.clone(), renderer, cx)
    });

    vcx.update(|window, cx| {
        canvas.update(cx, |c, cx| {
            assert!(c.select_node(Some(node_id), cx));
        });
        window.focus(&canvas.read(cx).focus_handle(cx), cx);
    });
    vcx.refresh().unwrap();

    // Click the editor's larger press region outside its native focus hitbox.
    let editor = point(px(190.0), px(150.0));
    vcx.simulate_mouse_down(editor, MouseButton::Left, Modifiers::default());
    vcx.update(|window, cx| {
        assert!(child_focus.is_focused(window));
        assert_eq!(canvas.read(cx).engine().captured_button(), None);
    });
    vcx.simulate_mouse_up(editor, MouseButton::Left, Modifiers::default());
    vcx.refresh().unwrap();
    for key in ["backspace", "delete"] {
        vcx.dispatch_keystroke(window, Keystroke::parse(key).unwrap());
    }
    assert_eq!(editor_keys.borrow().as_slice(), ["backspace", "delete"]);
    vcx.read(|cx| {
        let canvas = canvas.read(cx);
        assert!(canvas.selection().nodes.contains(&node_id));
        assert!(
            canvas
                .source()
                .read(cx)
                .graph()
                .nodes
                .contains_key(&node_id)
        );
        assert!(!canvas.source().read(cx).can_undo());
    });

    vcx.update(|window, cx| {
        window.focus(&canvas.read(cx).focus_handle(cx), cx);
        canvas.update(cx, |c, cx| c.set_tool_mode(ToolMode::Hand, cx));
    });
    vcx.refresh().unwrap();
    vcx.simulate_mouse_down(editor, MouseButton::Left, Modifiers::default());
    vcx.update(|window, cx| {
        let canvas = canvas.read(cx);
        assert!(canvas.focus_handle(cx).is_focused(window));
        assert_eq!(
            canvas.engine().captured_button(),
            Some(jellyflow::PointerButton::Left)
        );
    });
    vcx.simulate_mouse_up(editor, MouseButton::Left, Modifiers::default());
}

#[gpui::test]
fn first_middle_and_right_pan_capture_focus_from_the_side_pane(cx: &mut TestAppContext) {
    let store = cx.new(|_| GraphStore::new(Graph::new()));
    let renderer = node_renderer(|_: &Entity<GraphStore>, _, _, _| div().size_full());
    let canvas = cx.new(|cx| {
        FlowCanvas::new("pan-canvas", store, renderer, cx)
            .with_input_preset(InputPreset::Blueprint)
            .with_context_menu(true)
    });
    let (_, mut vcx, side_focus) = mount_with_side_pane(cx, canvas.clone());
    let start = point(px(400.0), px(300.0));
    let end = point(px(480.0), px(340.0));
    for button in [MouseButton::Middle, MouseButton::Right] {
        vcx.update(|window, cx| window.focus(&side_focus, cx));
        vcx.refresh().unwrap();
        let before = vcx.read(|cx| canvas.read(cx).viewport().pan);
        vcx.simulate_mouse_down(start, button, Modifiers::default());
        vcx.update(|window, cx| assert!(canvas.read(cx).focus_handle(cx).is_focused(window)));
        vcx.simulate_mouse_move(end, Some(button), Modifiers::default());
        vcx.simulate_mouse_up(end, button, Modifiers::default());
        vcx.read(|cx| {
            let canvas = canvas.read(cx);
            assert_eq!(
                canvas.viewport().pan,
                CanvasPoint::new(before.x + 80.0, before.y + 40.0)
            );
            assert_eq!(canvas.engine().captured_button(), None);
        });
    }
}

#[gpui::test]
fn source_policy_default_draggable_false_blocks_node_drag(cx: &mut TestAppContext) {
    let mut graph = Graph::<String, (), ()>::new();
    let node_id = graph.add_node(
        Node::new("card", CanvasPoint::new(100.0, 100.0), "locked".to_owned())
            .with_sizing(NodeSizing::fixed(160.0, 80.0)),
    );
    let mut policy = jellyflow::GraphPolicy::default();
    policy.default_draggable = false;
    let store = cx.new(|_| GraphStore::new(graph).with_policy(policy));
    let renderer =
        node_renderer(|_src: &Entity<GraphStore<String, (), ()>>, _ctx, _, _| div().size_full());
    let (_window, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        // Notice: NO `.with_policy(...)` override — FlowCanvas must honor `store.policy()`!
        FlowCanvas::new("policy-locked", store, renderer, cx)
    });

    vcx.simulate_mouse_down(
        gpui::point(px(160.0), px(140.0)),
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    vcx.simulate_mouse_move(
        gpui::point(px(320.0), px(260.0)),
        Some(gpui::MouseButton::Left),
        gpui::Modifiers::default(),
    );
    vcx.simulate_mouse_up(
        gpui::point(px(320.0), px(260.0)),
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    vcx.refresh().expect("refresh after drag attempt");

    let pos = vcx.read(|cx| canvas.read(cx).source().read(cx).graph().nodes[&node_id].pos);
    assert_eq!(
        pos,
        CanvasPoint::new(100.0, 100.0),
        "FlowCanvas must honor GraphStore::policy().default_draggable == false"
    );
}

#[gpui::test]
fn only_a_native_release_commits_a_captured_drag(cx: &mut TestAppContext) {
    let mut graph: Graph = Graph::new();
    let original = CanvasPoint::new(100.0, 100.0);
    let node =
        graph.add_node(Node::new("card", original, ()).with_sizing(NodeSizing::fixed(160.0, 80.0)));
    let store = cx.new(|_| GraphStore::new(graph));
    let renderer = node_renderer(|_: &Entity<GraphStore>, _, _, _| div().size_full());
    let (_, mut vcx, canvas) = mount_canvas(cx, {
        let store = store.clone();
        move |cx| FlowCanvas::new("captured-drag", store, renderer, cx).with_spatial_preset()
    });
    let start = gpui::point(px(150.0), px(135.0));
    let end = gpui::point(px(250.0), px(195.0));
    for release in ["no button", "focus lost", "mouse up"] {
        vcx.simulate_mouse_down(start, gpui::MouseButton::Left, Modifiers::default());
        vcx.simulate_mouse_move(end, Some(gpui::MouseButton::Left), Modifiers::default());
        vcx.read(|cx| {
            let canvas = canvas.read(cx);
            assert!(canvas.selection().nodes.contains(&node));
            assert_eq!(
                canvas.engine().captured_button(),
                Some(jellyflow::PointerButton::Left)
            );
            assert_eq!(store.read(cx).graph().nodes[&node].pos, original);
        });
        match release {
            "no button" => vcx.simulate_mouse_move(end, None, Modifiers::default()),
            "focus lost" => vcx.update(|window, cx| window.blur(cx)),
            _ => {}
        }
        vcx.simulate_mouse_up(end, gpui::MouseButton::Left, Modifiers::default());
        vcx.refresh().unwrap();
        vcx.read(|cx| {
            assert!(canvas.read(cx).engine().captured_button().is_none());
            let expected = if release == "mouse up" {
                CanvasPoint::new(200.0, 160.0)
            } else {
                original
            };
            assert_eq!(
                store.read(cx).graph().nodes[&node].pos,
                expected,
                "{release}"
            );
        });
    }
}

#[gpui::test]
fn nodrag_child_fires_click_without_dragging_parent_card(cx: &mut TestAppContext) {
    let mut graph = Graph::<String, (), ()>::new();
    let node_id = graph.add_node(
        Node::new("card", CanvasPoint::new(100.0, 100.0), "card".to_owned())
            .with_sizing(NodeSizing::fixed(200.0, 100.0)),
    );
    let store = cx.new(|_| GraphStore::new(graph));

    let clicks = Rc::new(Cell::new(0_usize));
    let clicks_c = clicks.clone();
    let renderer = node_renderer(
        move |_src: &Entity<GraphStore<String, (), ()>>, ctx, _window, _cx| {
            let clicks_btn = clicks_c.clone();
            div().size_full().flex().flex_col().child(
                ctx.nodrag(
                    div()
                        .id("inner-tag-btn")
                        .w(px(120.0))
                        .h(px(40.0))
                        .on_click(move |_, _, _| {
                            clicks_btn.set(clicks_btn.get() + 1);
                        })
                        .child("Tag"),
                ),
            )
        },
    );
    let (_window, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new("nodrag-canvas", store, renderer, cx)
    });

    // Click and drag slightly inside the `ctx.nodrag(...)` button at (140, 120).
    vcx.simulate_mouse_down(
        gpui::point(px(140.0), px(120.0)),
        gpui::MouseButton::Left,
        Modifiers::default(),
    );
    vcx.simulate_mouse_move(
        gpui::point(px(170.0), px(125.0)),
        Some(gpui::MouseButton::Left),
        Modifiers::default(),
    );
    vcx.simulate_mouse_up(
        gpui::point(px(170.0), px(125.0)),
        gpui::MouseButton::Left,
        Modifiers::default(),
    );
    vcx.refresh().expect("refresh after nodrag click");

    assert_eq!(clicks.get(), 1, "inner button click handler must fire");
    let pos = vcx.read(|cx| canvas.read(cx).source().read(cx).graph().nodes[&node_id].pos);
    assert_eq!(
        pos,
        CanvasPoint::new(100.0, 100.0),
        "dragging over ctx.nodrag child must NOT move parent card"
    );
}

#[gpui::test]
fn inline_edit_requests_suspend_shortcuts_and_restore_canvas_focus(cx: &mut TestAppContext) {
    let mut graph: Graph = Graph::new();
    let node =
        graph.add_node(Node::new("card", CanvasPoint::new(120.0, 100.0), ()).with_muted(true));
    let store = cx.new(|_| GraphStore::new(graph));
    let editor_focus = cx.update(|cx| cx.focus_handle());
    let rendered_editing = Rc::new(Cell::new(false));
    let renderer = node_renderer({
        let editor_focus = editor_focus.clone();
        let rendered_editing = rendered_editing.clone();
        move |_: &Entity<GraphStore>, ctx, _, _| {
            assert!(ctx.is_muted());
            rendered_editing.set(ctx.is_editing());
            div().size(px(100.0)).track_focus(&editor_focus)
        }
    });
    let (window, mut vcx, canvas) = mount_canvas(cx, {
        let store = store.clone();
        move |cx| FlowCanvas::new("edit", store, renderer, cx)
    });
    let requested = Rc::new(Cell::new(None));
    vcx.update(|window, cx| {
        let request = requested.clone();
        cx.subscribe(&canvas, move |_, event, _| {
            if let FlowCanvasEvent::Engine(CanvasEvent::EditRequested(node)) = event {
                request.set(Some(*node));
            }
        })
        .detach();
        window.focus(&canvas.read(cx).focus_handle(cx), cx);
        canvas.update(cx, |c, cx| assert!(c.select_node(Some(node), cx)));
    });
    vcx.refresh().unwrap();
    vcx.dispatch_keystroke(window, Keystroke::parse("f2").unwrap());
    assert_eq!(requested.get(), Some(node));

    vcx.update(|_, cx| canvas.update(cx, |c, cx| c.begin_edit(node, cx)));
    vcx.refresh().unwrap();
    assert!(rendered_editing.get());
    vcx.simulate_event(gpui::KeyDownEvent {
        keystroke: Keystroke::parse("escape").unwrap(),
        is_held: false,
        prefer_character_input: true,
    });
    assert_eq!(vcx.read(|cx| canvas.read(cx).editing_node()), Some(node));
    vcx.dispatch_keystroke(window, Keystroke::parse("space").unwrap());
    vcx.dispatch_keystroke(window, Keystroke::parse("backspace").unwrap());
    assert!(vcx.read(|cx| store.read(cx).node(node).is_some()));

    vcx.update(|window, cx| {
        window.focus(&editor_focus, cx);
        assert!(editor_focus.is_focused(window));
        canvas.update(cx, |c, cx| c.end_edit(window, cx));
        assert!(canvas.read(cx).focus_handle(cx).is_focused(window));
        assert_eq!(canvas.read(cx).editing_node(), None);
    });
    vcx.refresh().unwrap();
    assert!(!rendered_editing.get());
    vcx.dispatch_keystroke(window, Keystroke::parse("space").unwrap());

    vcx.update(|_, cx| {
        canvas.update(cx, |c, cx| c.begin_edit(node, cx));
        store.update(cx, |store, cx| {
            store
                .mutate(|graph| graph.nodes.get_mut(&node).unwrap().hidden = true)
                .unwrap();
            cx.notify();
        });
    });
    assert_eq!(vcx.read(|cx| canvas.read(cx).editing_node()), None);
    vcx.update(|_, cx| {
        store.update(cx, |store, cx| {
            assert!(store.undo());
            cx.notify();
        });
    });
    vcx.update(|_, cx| {
        canvas.update(cx, |c, cx| c.begin_edit(node, cx));
        assert_eq!(canvas.read(cx).editing_node(), Some(node));
        store.update(cx, |store, cx| {
            store.delete([node], []);
            cx.notify();
        });
    });
    assert_eq!(vcx.read(|cx| canvas.read(cx).editing_node()), None);
}
