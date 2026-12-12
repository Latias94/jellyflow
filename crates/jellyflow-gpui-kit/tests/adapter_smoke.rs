extern crate gpui_kit as gpui;

use gpui::base::{GlobalState, Root, TextSelection};
use gpui::{
    AnyWindowHandle, AppContext as _, Context, Entity, Keystroke, Modifiers, MouseButton,
    ParentElement as _, Pixels, Point, Styled as _, TestAppContext, VisualTestContext, div, point,
    px, size,
};
use jellyflow::{CanvasPoint, Graph, GraphStore, Node, NodeId, NodeSizing, TextDragPolicy};
use jellyflow_gpui_kit::{FlowCanvas, node_renderer};

type Store = GraphStore<(), (), ()>;
type Canvas = FlowCanvas<Store>;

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
    let viewport = size(px(900.0), px(640.0));
    let (handle, canvas) = if wrapped {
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
