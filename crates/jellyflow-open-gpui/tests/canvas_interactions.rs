use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use jellyflow::{
    CanvasPoint, CanvasSize, Edge, EdgeFacts, EdgeId, Graph, GraphChange, GraphPolicy, GraphSource,
    GraphStore, Node, NodeFacts, NodeId, PortDirection, PortFacts, PortId, ViewPoint, ViewRect,
    ViewSize, ViewportTransform,
};
use jellyflow_open_gpui::{
    BackgroundVariant, CanvasContextMenuEvent, CanvasControlsConfig, CanvasDataSource,
    ContextMenuTarget, EdgeLabelContext, EdgeVisualStyle, GraphCanvas, GraphTheme, HudCorner,
    InputBindings, InputPreset, MiniMapConfig, NodeCard, NodeContext, NodeDef, NodeRegistry,
    NodeToolbarContext, PortDef, ToolbarPlacement, ViewportTransition,
};
use open_gpui::{
    AnyWindowHandle, AppContext, Bounds, Context, Focusable, InteractiveElement, IntoElement,
    KeyDownEvent, Keystroke, Modifiers, MouseButton, ParentElement, PinchEvent, Pixels, Point,
    PointerCancelEvent, PointerCancelReason, Render, ScrollDelta, ScrollEvent,
    StatefulInteractiveElement, Styled, TestAppContext, TouchPhase, VisualTestContext, Window,
    WindowMouseEvent, div, point, px, size,
};
use open_gpui_ui_components::gpui_adapter::init_text_input;
use open_gpui_ui_components::prelude::{Sizable, Size};
use open_gpui_ui_components::theme::set_app_theme_mode;
use open_gpui_ui_components::{TextInput, ThemeMode};

#[derive(Debug, Clone)]
struct DemoData {
    label: String,
    text: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum PortKind {
    #[default]
    Signal,
}

type DemoStore = GraphStore<DemoData, (), PortKind>;

struct DemoNode {
    ctx: NodeContext<DemoStore>,
    with_input: bool,
}

impl Render for DemoNode {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (label, text) = self.ctx.node_data(cx).map_or_else(
            || ("Node".into(), String::new()),
            |d| (d.label.clone(), d.text.clone()),
        );
        let mut card = NodeCard::new(label).width(200.0).row(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(self.ctx.port("in", cx))
                .child(self.ctx.port("out", cx)),
        );
        if self.with_input {
            let ctx = self.ctx.clone();
            let salt = self.ctx.node_id().as_u128() as u64;
            card = card.row(
                TextInput::new(("demo-input", salt), "Text")
                    .value(text)
                    .with_size(Size::Small)
                    .on_change(move |next, _, cx| {
                        ctx.update_node_data_coalesced(cx, "text", |d| d.text = next.clone());
                    }),
            );
        }
        card.build(&self.ctx, cx)
    }
}

fn demo_registry(with_input: bool) -> NodeRegistry<DemoStore> {
    let mut reg = NodeRegistry::new();
    reg.register(
        NodeDef::new("demo.node", "Demo", move |ctx, _, cx| {
            cx.new(|_| DemoNode { ctx, with_input })
        })
        .input("in", "In")
        .output("out", "Out"),
    );
    reg
}

fn spawn_demo_node(
    graph: &mut Graph<DemoData, (), PortKind>,
    label: &str,
    pos: CanvasPoint,
) -> (NodeId, PortId, PortId) {
    let nid = graph.add_node(Node::new(
        "demo.node",
        pos,
        DemoData {
            label: label.into(),
            text: "hello".into(),
        },
    ));
    let p_in = graph.add_port(PortDef::input("in", "In").to_port(nid));
    let p_out = graph.add_port(PortDef::output("out", "Out").to_port(nid));
    (nid, p_in, p_out)
}

fn active_window(win: AnyWindowHandle, cx: &TestAppContext) -> VisualTestContext {
    let mut visual = VisualTestContext::from_window(win, cx);
    let _ = visual.update(|window, _| window.activate_window());
    visual.run_until_parked();
    visual
}

fn settle_scheduled_frames(visual: &mut VisualTestContext) {
    for _ in 0..8 {
        if !visual.simulate_scheduled_frame() {
            return;
        }
    }
    assert!(
        !visual.frame_scheduled(),
        "the static canvas should stop requesting frames"
    );
}

#[open_gpui::test]
fn growing_canvas_mounts_newly_visible_nodes_without_input(cx: &mut TestAppContext) {
    let mut graph = Graph::new();
    spawn_demo_node(&mut graph, "Visible", CanvasPoint::new(30.0, 60.0));
    let (offscreen, _, _) = spawn_demo_node(&mut graph, "Offscreen", CanvasPoint::new(720.0, 60.0));
    let store = cx.new(|_| GraphStore::new(graph));
    let win = cx.open_window(size(px(400.0), px(300.0)), |_, cx| {
        GraphCanvas::new(store, demo_registry(false), cx)
    });
    let mut visual = active_window(win.into(), cx);
    settle_scheduled_frames(&mut visual);
    let canvas = win.entity(&visual).unwrap();
    assert!(visual.update(|_, cx| {
        !canvas
            .read(cx)
            .measured_node_sizes()
            .contains_key(&offscreen)
    }));

    visual.simulate_resize(size(px(1000.0), px(600.0)));
    settle_scheduled_frames(&mut visual);
    assert_eq!(
        visual.update(|_, cx| canvas.read(cx).viewport_size().width),
        1000.0
    );
    assert!(visual.update(|_, cx| {
        canvas
            .read(cx)
            .measured_node_sizes()
            .contains_key(&offscreen)
    }));
}

#[open_gpui::test]
fn first_frame_fit_measures_offscreen_nodes_before_setting_viewport(cx: &mut TestAppContext) {
    struct WideNode;
    impl Render for WideNode {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div().w(px(480.0)).h(px(120.0))
        }
    }

    let mut registry = NodeRegistry::new();
    registry.register(NodeDef::new("wide", "Wide", |_, _, cx| {
        cx.new(|_| WideNode)
    }));
    let mut graph: Graph = Graph::new();
    graph.add_node(Node::new("wide", CanvasPoint::new(40.0, 60.0), ()));
    let far = graph.add_node(Node::new("wide", CanvasPoint::new(1300.0, 60.0), ()));
    let store = cx.new(|_| GraphStore::new(graph));
    let win = cx.open_window(size(px(600.0), px(400.0)), |_, cx| {
        GraphCanvas::new(store, registry, cx)
            .with_fit_on_first_frame(true)
            .with_overview_zoom_threshold(Some(1.1))
    });
    let mut visual = active_window(win.into(), cx);
    settle_scheduled_frames(&mut visual);
    let canvas = win.entity(&visual).unwrap();
    let (far_size, right) = visual.update(|_, cx| {
        let canvas = canvas.read(cx);
        assert_eq!(canvas.mounted_node_count(), 1);
        let right = canvas
            .viewport()
            .screen_point_for_canvas(CanvasPoint::new(1780.0, 60.0));
        (
            canvas.measured_node_sizes().get(&far).copied(),
            right.unwrap().x,
        )
    });
    assert_eq!(far_size, Some(CanvasSize::new(480.0, 120.0)));
    assert!(
        (right - 552.0).abs() <= 1.0,
        "fitted right edge was {right}"
    );
}

#[open_gpui::test]
fn blueprint_mouse_chords_and_escape_preserve_pointer_ownership(cx: &mut TestAppContext) {
    let mut graph = Graph::new();
    let (node, _, _) = spawn_demo_node(&mut graph, "Drag me", CanvasPoint::new(40.0, 60.0));
    let store = cx.new(|_| GraphStore::new(graph));
    let source = store.clone();
    let menu_count = Arc::new(AtomicUsize::new(0));
    let callback_count = menu_count.clone();
    let win = cx.open_window(size(px(900.0), px(600.0)), |_, cx| {
        GraphCanvas::new(source, demo_registry(false), cx)
            .with_input_preset(InputPreset::Blueprint)
            .with_on_context_menu(move |_, _, _| {
                callback_count.fetch_add(1, Ordering::SeqCst);
            })
    });
    let mut visual = active_window(win.into(), cx);
    let canvas = win.entity(&visual).unwrap();
    let space = point(px(600.0), px(380.0));
    let end = point(px(660.0), px(410.0));
    let header = point(px(100.0), px(72.0));
    let moved_header = point(px(150.0), px(102.0));
    let mods = Modifiers::none();

    visual.simulate_mouse_down(space, MouseButton::Right, mods);
    visual.simulate_mouse_down(space, MouseButton::Left, mods);
    visual.simulate_mouse_up(space, MouseButton::Right, mods);
    visual.simulate_mouse_up(space, MouseButton::Left, mods);
    visual.simulate_mouse_move(end, None, mods);
    assert_eq!(
        visual.update(|_, cx| canvas.read(cx).viewport()),
        ViewportTransform::default()
    );
    assert_eq!(menu_count.load(Ordering::SeqCst), 1);

    visual.simulate_mouse_down(space, MouseButton::Right, mods);
    visual.simulate_mouse_down(space, MouseButton::Left, mods);
    visual.simulate_mouse_up(space, MouseButton::Left, mods);
    assert_eq!(menu_count.load(Ordering::SeqCst), 1);
    assert_eq!(
        visual.update(|window, _| window.captured_pointer().map(|c| c.button())),
        Some(MouseButton::Right)
    );
    visual.simulate_mouse_up(space, MouseButton::Right, mods);
    assert_eq!(menu_count.load(Ordering::SeqCst), 2);

    visual.simulate_mouse_down(header, MouseButton::Left, mods);
    visual.simulate_mouse_down(header, MouseButton::Right, mods);
    visual.simulate_mouse_up(header, MouseButton::Right, mods);
    visual.simulate_mouse_move(moved_header, Some(MouseButton::Left), mods);
    visual.simulate_mouse_up(moved_header, MouseButton::Left, mods);
    assert_eq!(
        visual.update(|_, cx| store.read(cx).graph().nodes[&node].pos),
        CanvasPoint::new(90.0, 90.0)
    );
    assert_eq!(menu_count.load(Ordering::SeqCst), 2);

    visual.simulate_mouse_down(space, MouseButton::Right, mods);
    visual.simulate_keystrokes("escape");
    assert!(visual.update(|window, _| window.captured_pointer().is_none()));
    visual.simulate_mouse_move(end, Some(MouseButton::Right), mods);
    visual.simulate_mouse_up(end, MouseButton::Right, mods);
    assert_eq!(
        visual.update(|_, cx| canvas.read(cx).viewport()),
        ViewportTransform::default()
    );
    assert_eq!(menu_count.load(Ordering::SeqCst), 2);
}

#[open_gpui::test]
fn canvas_recovers_after_a_host_consumes_mouse_up(cx: &mut TestAppContext) {
    let mut graph = Graph::new();
    let (node, _, _) = spawn_demo_node(&mut graph, "Drag me", CanvasPoint::new(40.0, 60.0));
    let store = cx.new(|_| GraphStore::new(graph));
    let source = store.clone();
    let win = cx.open_window(size(px(900.0), px(600.0)), |_, cx| {
        GraphCanvas::new(source, demo_registry(false), cx)
            .with_input_preset(InputPreset::Blueprint)
            .with_on_context_menu(|_, _, _| panic!("cancelled press opened context menu"))
    });
    let mut visual = active_window(win.into(), cx);
    let _subscription = visual.update(|window, _| {
        window.intercept_window_mouse_events(|event, _, cx| {
            if let WindowMouseEvent::Up(event) = event
                && event.button == MouseButton::Right
            {
                cx.stop_propagation();
            }
        })
    });
    let mods = Modifiers::none();
    let background = point(px(600.0), px(380.0));
    visual.simulate_mouse_down(background, MouseButton::Right, mods);
    assert!(visual.update(|window, _| window.captured_pointer().is_some()));
    visual.simulate_mouse_up(background, MouseButton::Right, mods);
    assert!(visual.update(|window, _| window.captured_pointer().is_none()));
    visual.simulate_drag(
        point(px(100.0), px(72.0)),
        point(px(150.0), px(102.0)),
        MouseButton::Left,
        mods,
    );
    assert_eq!(
        visual.update(|_, cx| store.read(cx).graph().nodes[&node].pos),
        CanvasPoint::new(90.0, 90.0)
    );
}

#[open_gpui::test]
fn right_click_cancels_click_to_connect_before_panning(cx: &mut TestAppContext) {
    let mut graph = Graph::new();
    let (_, _, out) = spawn_demo_node(&mut graph, "Source", CanvasPoint::new(40.0, 60.0));
    let (_, input, _) = spawn_demo_node(&mut graph, "Target", CanvasPoint::new(400.0, 60.0));
    let store = cx.new(|_| GraphStore::new(graph));
    let source = store.clone();
    let win = cx.open_window(size(px(900.0), px(600.0)), |_, cx| {
        GraphCanvas::new(source, demo_registry(false), cx)
            .with_input_bindings(InputBindings {
                connect_on_click: true,
                ..InputBindings::for_preset(InputPreset::Blueprint)
            })
            .with_on_context_menu(|_, _, _| {})
    });
    let mut visual = active_window(win.into(), cx);
    let canvas = win.entity(&visual).unwrap();
    let (start_port, target_port) = visual.update(|_, cx| {
        let port = |id| {
            let p = canvas
                .read(cx)
                .with_view(|v| v.port_anchor(store.read(cx), id).unwrap().point);
            point(px(p.x), px(p.y))
        };
        (port(out), port(input))
    });
    let mods = Modifiers::none();
    let background = point(px(620.0), px(380.0));

    visual.simulate_click(start_port, mods);
    assert_eq!(
        visual.update(|window, cx| canvas
            .read(cx)
            .port_visual_state(input, cx)
            .compatible
            .filter(|_| window.captured_pointer().is_none())),
        Some(true)
    );
    visual.simulate_event(PointerCancelEvent {
        reason: PointerCancelReason::PlatformCaptureLost,
    });
    assert_eq!(
        visual.update(|_, cx| canvas.read(cx).port_visual_state(input, cx).compatible),
        Some(true)
    );
    visual.simulate_mouse_down(background, MouseButton::Right, mods);
    visual.simulate_mouse_up(background, MouseButton::Right, mods);
    visual.simulate_click(target_port, mods);
    assert!(visual.update(|_, cx| store.read(cx).graph().edges.is_empty()));

    assert_eq!(
        visual.update(|_, cx| canvas.read(cx).port_visual_state(out, cx).compatible),
        Some(true)
    );
    visual.deactivate_window();
    let _ = visual.update(|window, _| window.activate_window());
    visual.run_until_parked();
    assert_eq!(
        visual.update(|_, cx| canvas.read(cx).port_visual_state(out, cx).compatible),
        None
    );

    visual.simulate_drag(
        background,
        point(px(660.0), px(410.0)),
        MouseButton::Right,
        mods,
    );
    assert_eq!(
        visual.update(|_, cx| canvas.read(cx).viewport().pan),
        CanvasPoint::new(40.0, 30.0)
    );
}

#[open_gpui::test]
fn modified_space_and_window_deactivation_do_not_latch_space_pan(cx: &mut TestAppContext) {
    let mut graph = Graph::new();
    let (node, _, _) = spawn_demo_node(&mut graph, "Drag me", CanvasPoint::new(40.0, 60.0));
    let store = cx.new(|_| GraphStore::new(graph));
    let source = store.clone();
    let win = cx.open_window(size(px(900.0), px(600.0)), |_, cx| {
        GraphCanvas::new(source, demo_registry(false), cx)
    });
    let mut visual = active_window(win.into(), cx);
    let canvas = win.entity(&visual).unwrap();
    let mods = Modifiers::none();
    let space_down = |modifiers| KeyDownEvent {
        keystroke: Keystroke {
            modifiers,
            ..Keystroke::parse("space").unwrap()
        },
        is_held: false,
        prefer_character_input: false,
    };
    visual.simulate_click(point(px(600.0), px(380.0)), mods);
    let secondary = visual.update(|_, cx| Modifiers::secondary_key(cx));
    visual.simulate_event(space_down(secondary));
    visual.simulate_drag(
        point(px(100.0), px(72.0)),
        point(px(150.0), px(102.0)),
        MouseButton::Left,
        mods,
    );
    assert_eq!(
        visual.update(|_, cx| store.read(cx).graph().nodes[&node].pos),
        CanvasPoint::new(90.0, 90.0)
    );

    visual.simulate_event(space_down(mods));
    visual.deactivate_window();
    let _ = visual.update(|window, _| window.activate_window());
    visual.run_until_parked();
    visual.simulate_drag(
        point(px(150.0), px(102.0)),
        point(px(190.0), px(132.0)),
        MouseButton::Left,
        mods,
    );
    assert_eq!(
        visual.update(|_, cx| store.read(cx).graph().nodes[&node].pos),
        CanvasPoint::new(130.0, 120.0)
    );
    assert_eq!(
        visual.update(|_, cx| canvas.read(cx).viewport()),
        ViewportTransform::default()
    );

    let header = point(px(190.0), px(132.0));
    let moved = point(px(230.0), px(162.0));
    visual.simulate_mouse_down(header, MouseButton::Left, mods);
    visual.simulate_mouse_move(moved, Some(MouseButton::Left), mods);
    visual.deactivate_window();
    let _ = visual.update(|window, _| window.activate_window());
    visual.run_until_parked();
    visual.simulate_mouse_up(moved, MouseButton::Left, mods);
    assert_eq!(
        visual.update(|_, cx| store.read(cx).graph().nodes[&node].pos),
        CanvasPoint::new(130.0, 120.0)
    );
}

#[open_gpui::test]
fn blueprint_binding_wins_over_interaction_config_and_custom_port_hit_area_is_used(
    cx: &mut TestAppContext,
) {
    let mut graph = Graph::new();
    let (_, _, out) = spawn_demo_node(&mut graph, "Source", CanvasPoint::new(40.0, 60.0));
    let (_, input, _) = spawn_demo_node(&mut graph, "Target", CanvasPoint::new(400.0, 60.0));
    let store = cx.new(|_| GraphStore::new(graph));
    let source = store.clone();
    let context_target = Arc::new(std::sync::Mutex::new(None));
    let received_target = context_target.clone();
    let win = cx.open_window(size(px(900.0), px(600.0)), |_, cx| {
        GraphCanvas::new(source, demo_registry(false), cx)
            .with_input_preset(InputPreset::Blueprint)
            .with_interaction_config(jellyflow::InteractionConfig::default())
            .with_theme(GraphTheme {
                port_hit_diameter: 80.0,
                ..GraphTheme::dark()
            })
            .with_on_context_menu(move |event, _, _| {
                *received_target.lock().unwrap() = Some(event.target);
            })
    });
    let mut visual = active_window(win.into(), cx);
    let canvas = win.entity(&visual).unwrap();
    let (start_port, target_port) = visual.update(|_, cx| {
        let port = |id| {
            let p = canvas
                .read(cx)
                .with_view(|v| v.port_anchor(store.read(cx), id).unwrap().point);
            point(px(p.x), px(p.y))
        };
        (port(out), port(input))
    });
    let mods = Modifiers::none();

    visual.simulate_click(start_port, mods);
    assert_eq!(
        visual.update(|_, cx| canvas.read(cx).port_visual_state(input, cx).compatible),
        None
    );
    let expanded_source = point(start_port.x - px(30.0), start_port.y);
    let expanded_target = point(target_port.x + px(30.0), target_port.y);
    visual.simulate_mouse_down(expanded_source, MouseButton::Left, mods);
    assert_eq!(
        visual.update(|_, cx| canvas.read(cx).port_visual_state(input, cx).compatible),
        Some(true),
    );
    visual.simulate_mouse_move(expanded_target, Some(MouseButton::Left), mods);
    assert_eq!(
        visual.update(|_, cx| canvas.read(cx).port_visual_state(input, cx).candidate_valid),
        Some(true),
    );
    visual.simulate_mouse_up(expanded_target, MouseButton::Left, mods);
    assert_eq!(visual.update(|_, cx| store.read(cx).graph().edges.len()), 1);
    visual.simulate_mouse_down(expanded_target, MouseButton::Right, mods);
    visual.simulate_mouse_up(expanded_target, MouseButton::Right, mods);
    assert_eq!(
        *context_target.lock().unwrap(),
        Some(ContextMenuTarget::Port(input))
    );
}

#[open_gpui::test]
fn typed_store_mounts_measures_drags_connects_and_selects_body(cx: &mut TestAppContext) {
    let registry = demo_registry(false);
    let mut graph = Graph::new();
    let (n1, _p1_in, p1_out) = spawn_demo_node(&mut graph, "First", CanvasPoint::new(40.0, 60.0));
    let (n2, p2_in, _p2_out) = spawn_demo_node(&mut graph, "Second", CanvasPoint::new(360.0, 60.0));

    let store = cx.new(|_| GraphStore::new(graph));
    let store_clone = store.clone();
    let reg_clone = registry.clone();

    let win = cx.open_window(size(px(1000.0), px(700.0)), move |_window, cx| {
        GraphCanvas::new(store_clone, reg_clone, cx).with_input_preset(InputPreset::Mouse)
    });
    let mut visual = active_window(win.into(), cx);
    let canvas_entity = win.entity(&visual).unwrap();

    // 1. Both nodes mounted & measured with zero JSON overhead
    let (mounted, p1_anchor, p2_anchor, n2_rect) = visual.update(|_, cx| {
        let canvas = canvas_entity.read(cx);
        let store_ref = store.read(cx);
        let (a1, a2, r2) = canvas.with_view(|v| {
            (
                v.port_anchor(store_ref, p1_out),
                v.port_anchor(store_ref, p2_in),
                v.node_rect(store_ref, n2),
            )
        });
        (canvas.mounted_node_count(), a1, a2, r2)
    });
    assert_eq!(mounted, 2);
    let a1 = p1_anchor.expect("p1 measured");
    let a2 = p2_anchor.expect("p2 measured");
    let r2 = n2_rect.expect("n2 measured");

    // 2. Clicking NodeCard BODY selects & raises n2 WITHOUT dragging it!
    let body_pt = point(
        px(r2.origin.x + r2.size.width * 0.5),
        px(r2.origin.y + r2.size.height - 8.0),
    );
    visual.simulate_mouse_down(body_pt, MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_move(
        point(body_pt.x + px(40.0), body_pt.y + px(20.0)),
        Some(MouseButton::Left),
        Modifiers::none(),
    );
    visual.simulate_mouse_up(
        point(body_pt.x + px(40.0), body_pt.y + px(20.0)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();
    let (n2_selected, n2_pos) = visual.update(|_, cx| {
        (
            canvas_entity.read(cx).is_node_selected(n2),
            store.read(cx).graph().nodes[&n2].pos,
        )
    });
    assert!(n2_selected, "clicking NodeCard body must select the node");
    assert_eq!(
        n2_pos,
        CanvasPoint::new(360.0, 60.0),
        "dragging on NodeCard body must NOT drag the card"
    );

    // 3. Click-to-connect: click p1_out, move across canvas, click p2_in -> creates edge!
    visual.simulate_mouse_down(
        point(px(a1.point.x), px(a1.point.y)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.simulate_mouse_up(
        point(px(a1.point.x), px(a1.point.y)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.simulate_mouse_move(
        point(px(a2.point.x), px(a2.point.y)),
        None,
        Modifiers::none(),
    );
    visual.simulate_mouse_down(
        point(px(a2.point.x), px(a2.point.y)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.simulate_mouse_up(
        point(px(a2.point.x), px(a2.point.y)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();
    assert_eq!(
        visual.update(|_, cx| store.read(cx).graph().edges.len()),
        1,
        "click-to-connect across canvas must create an edge"
    );

    // 4. Drag node 1 header by (+50, +30)
    visual.simulate_mouse_down(
        point(px(100.0), px(72.0)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.simulate_mouse_move(
        point(px(150.0), px(102.0)),
        Some(MouseButton::Left),
        Modifiers::none(),
    );
    visual.simulate_mouse_up(
        point(px(150.0), px(102.0)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();
    let pos_after = visual.update(|_, cx| store.read(cx).graph().nodes[&n1].pos);
    assert!((pos_after.x - 90.0).abs() < 2.0, "got {pos_after:?}");
    assert!((pos_after.y - 90.0).abs() < 2.0, "got {pos_after:?}");
}

#[open_gpui::test]
fn wheel_direction_pinch_zoom_drag_at_zoom_and_origin_alignment(cx: &mut TestAppContext) {
    let registry = demo_registry(false);
    let mut graph = Graph::new();
    // Node with centered origin (0.5, 0.5) at canvas (300, 200)!
    let n1 = graph.add_node(
        Node::new(
            "demo.node",
            CanvasPoint::new(300.0, 200.0),
            DemoData {
                label: "Centered".into(),
                text: String::new(),
            },
        )
        .with_origin((0.5, 0.5)),
    );
    let _p_in = graph.add_port(PortDef::input("in", "In").to_port(n1));
    let _p_out = graph.add_port(PortDef::output("out", "Out").to_port(n1));

    let store = cx.new(|_| GraphStore::new(graph));
    let store_clone = store.clone();
    let reg_clone = registry.clone();

    let win = cx.open_window(size(px(1000.0), px(700.0)), move |_window, cx| {
        GraphCanvas::new(store_clone, reg_clone, cx).with_input_preset(InputPreset::Mouse)
    });
    let mut visual = active_window(win.into(), cx);
    let canvas_entity = win.entity(&visual).unwrap();

    // 1. Verify centered origin rect: top-left must be at (300 - W/2, 200 - H/2)
    let rect = visual.update(|_, cx| {
        let canvas = canvas_entity.read(cx);
        canvas
            .with_view(|v| v.node_rect(store.read(cx), n1))
            .unwrap()
    });
    assert!((rect.origin.x - (300.0 - rect.size.width * 0.5)).abs() < 1.5);
    assert!((rect.origin.y - (200.0 - rect.size.height * 0.5)).abs() < 1.5);

    // Dragging the centered node's header at its visual top-left + (width/2, 12) must move it!
    let header_pt = point(
        px(rect.origin.x + rect.size.width * 0.5),
        px(rect.origin.y + 12.0),
    );
    visual.simulate_mouse_down(header_pt, MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_move(
        point(header_pt.x + px(40.0), header_pt.y + px(25.0)),
        Some(MouseButton::Left),
        Modifiers::none(),
    );
    visual.simulate_mouse_up(
        point(header_pt.x + px(40.0), header_pt.y + px(25.0)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();
    let moved_pos = visual.update(|_, cx| store.read(cx).graph().nodes[&n1].pos);
    assert!(
        (moved_pos.x - 340.0).abs() < 2.0 && (moved_pos.y - 225.0).abs() < 2.0,
        "origin=(0.5, 0.5) node header hit-test & drag must align visually (got {moved_pos:?})"
    );

    // 2. Scroll wheel UP (+delta.y) must zoom IN!
    let zoom_before = visual.update(|_, cx| canvas_entity.read(cx).viewport().zoom);
    visual.simulate_event(ScrollEvent {
        position: point(px(500.0), px(350.0)),
        delta: ScrollDelta::Pixels(point(px(0.0), px(60.0))),
        modifiers: Modifiers::none(),
        touch_phase: TouchPhase::Moved,
        ..Default::default()
    });
    visual.run_until_parked();
    let zoom_after_wheel = visual.update(|_, cx| canvas_entity.read(cx).viewport().zoom);
    assert!(
        zoom_after_wheel > zoom_before,
        "wheel UP (+delta.y) must zoom IN (before={zoom_before}, after={zoom_after_wheel})"
    );

    // 3. Trackpad PinchEvent (+delta) must zoom IN anchored at cursor!
    let pinch_anchor = point(px(400.0), px(300.0));
    let canvas_pt_before = visual.update(|_, cx| {
        canvas_entity
            .read(cx)
            .viewport()
            .canvas_point_at_screen(jellyflow::ViewPoint::new(400.0, 300.0))
            .unwrap()
    });
    visual.simulate_event(PinchEvent {
        position: pinch_anchor,
        delta: 0.25,
        modifiers: Modifiers::none(),
        phase: TouchPhase::Moved,
    });
    visual.run_until_parked();
    let (zoom_after_pinch, canvas_pt_after) = visual.update(|_, cx| {
        let vp = canvas_entity.read(cx).viewport();
        (
            vp.zoom,
            vp.canvas_point_at_screen(jellyflow::ViewPoint::new(400.0, 300.0))
                .unwrap(),
        )
    });
    assert!(zoom_after_pinch > zoom_after_wheel);
    assert!((canvas_pt_after.x - canvas_pt_before.x).abs() < 1.0);
    assert!((canvas_pt_after.y - canvas_pt_before.y).abs() < 1.0);

    // 4. Dragging at zoom != 1.0 tracks 1:1 in screen pixels!
    visual.update(|_, cx| {
        canvas_entity.update(cx, |c, cx| {
            c.set_viewport(
                ViewportTransform::new(CanvasPoint::default(), 0.5).unwrap(),
                cx,
            );
        });
    });
    visual.run_until_parked();
    let rect_zoomed = visual.update(|_, cx| {
        let canvas = canvas_entity.read(cx);
        canvas
            .with_view(|v| v.node_rect(store.read(cx), n1))
            .unwrap()
    });
    let screen_header = point(
        px((rect_zoomed.origin.x + rect_zoomed.size.width * 0.5) * 0.5),
        px((rect_zoomed.origin.y + 12.0) * 0.5),
    );
    let pos_before_zdrag = visual.update(|_, cx| store.read(cx).graph().nodes[&n1].pos);
    visual.simulate_mouse_down(screen_header, MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_move(
        point(screen_header.x + px(20.0), screen_header.y + px(10.0)),
        Some(MouseButton::Left),
        Modifiers::none(),
    );
    visual.simulate_mouse_up(
        point(screen_header.x + px(20.0), screen_header.y + px(10.0)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();
    let pos_after_zdrag = visual.update(|_, cx| store.read(cx).graph().nodes[&n1].pos);
    // +20px screen at 0.5x zoom = +40 canvas units; +10px = +20 canvas units!
    assert!(
        (pos_after_zdrag.x - (pos_before_zdrag.x + 40.0)).abs() < 2.0
            && (pos_after_zdrag.y - (pos_before_zdrag.y + 20.0)).abs() < 2.0,
        "drag at 0.5x zoom failed: before={pos_before_zdrag:?} after={pos_after_zdrag:?}"
    );
}

#[open_gpui::test]
fn text_input_focus_isolation_and_overview_mode_port_preservation(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.init_colors();
        init_text_input(cx);
        set_app_theme_mode(cx, ThemeMode::Dark).unwrap();
    });

    let registry = demo_registry(true);
    let mut graph = Graph::new();
    let (_n1, _p1_in, p1_out) =
        spawn_demo_node(&mut graph, "Editable", CanvasPoint::new(40.0, 60.0));
    let (_n2, p2_in, _p2_out) =
        spawn_demo_node(&mut graph, "Target", CanvasPoint::new(360.0, 60.0));
    graph.add_edge(Edge::new(p1_out, p2_in).with_label("exec"));

    let store = cx.new(|_| GraphStore::new(graph));
    let store_clone = store.clone();
    let reg_clone = registry.clone();

    let win = cx.open_window(size(px(1000.0), px(700.0)), move |_window, cx| {
        GraphCanvas::new(store_clone, reg_clone, cx).with_overview_zoom_threshold(Some(0.6))
    });
    let mut visual = active_window(win.into(), cx);
    let canvas_entity = win.entity(&visual).unwrap();

    // Enter overview mode (zoom = 0.4 < 0.6) and drag n1 -> port anchor MUST move with n1!
    let port_before = visual.update(|_, cx| {
        canvas_entity
            .read(cx)
            .with_view(|v| v.port_anchor(store.read(cx), p1_out).unwrap().point)
    });
    visual.update(|_, cx| {
        canvas_entity.update(cx, |c, cx| {
            c.set_viewport(
                ViewportTransform::new(CanvasPoint::default(), 0.4).unwrap(),
                cx,
            );
        });
    });
    visual.run_until_parked();

    let overview_center = point(px((40.0 + 100.0) * 0.4), px((60.0 + 40.0) * 0.4));
    visual.simulate_mouse_down(overview_center, MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_move(
        point(overview_center.x + px(40.0), overview_center.y),
        Some(MouseButton::Left),
        Modifiers::none(),
    );
    visual.simulate_mouse_up(
        point(overview_center.x + px(40.0), overview_center.y),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();

    let port_after = visual.update(|_, cx| {
        canvas_entity
            .read(cx)
            .with_view(|v| v.port_anchor(store.read(cx), p1_out).unwrap().point)
    });
    assert!(
        (port_after.x - (port_before.x + 100.0)).abs() < 3.0,
        "overview mode must preserve & reproject ports on drag (before={port_before:?}, after={port_after:?})"
    );
}

/// Zero-ceremony strongly typed custom external domain (NO GraphStore, NO serde_json::Value,
/// NO manual edge reverse indices — relies on GraphSource's default O(E) helpers!).
struct DialogueProject {
    revision: u64,
    lines: BTreeMap<NodeId, (CanvasPoint, String)>,
    ports: BTreeMap<PortId, (NodeId, String, PortDirection)>,
    links: BTreeMap<EdgeId, (PortId, PortId)>,
    changes_received: Arc<AtomicUsize>,
}

impl GraphSource for DialogueProject {
    fn revision(&self) -> Option<u64> {
        Some(self.revision)
    }
    fn node(&self, id: NodeId) -> Option<NodeFacts<'_>> {
        let (pos, _) = self.lines.get(&id)?;
        Some(NodeFacts {
            id,
            kind: Cow::Borrowed("dialogue.line"),
            pos: *pos,
            size: Some(CanvasSize::new(180.0, 80.0)),
            origin: (0.0, 0.0),
            hidden: false,
            draggable: None,
            selectable: None,
            deletable: None,
            resizable: None,
            z_index: 0,
            group: false,
        })
    }
    fn for_each_node(&self, f: &mut dyn FnMut(NodeFacts<'_>)) {
        for &id in self.lines.keys() {
            if let Some(facts) = self.node(id) {
                f(facts);
            }
        }
    }
    fn port(&self, id: PortId) -> Option<PortFacts<'_>> {
        let (node, key, direction) = self.ports.get(&id)?;
        Some(PortFacts {
            id,
            node: *node,
            key: Cow::Borrowed(key),
            direction: *direction,
            capacity: jellyflow::PortCapacity::default_for_direction(*direction),
            side: None,
        })
    }
    fn for_each_node_port(&self, node: NodeId, f: &mut dyn FnMut(PortFacts<'_>)) {
        for (&id, (owner, _, _)) in &self.ports {
            if *owner == node
                && let Some(p) = self.port(id)
            {
                f(p);
            }
        }
    }
    fn edge(&self, id: EdgeId) -> Option<EdgeFacts<'_>> {
        let &(from, to) = self.links.get(&id)?;
        Some(EdgeFacts {
            id,
            from,
            to,
            route: jellyflow::EdgeRoute::bezier(),
            label: None,
            hidden: false,
            selectable: None,
            deletable: None,
            reconnectable: None,
            interaction_width: None,
        })
    }
    fn for_each_edge(&self, f: &mut dyn FnMut(EdgeFacts<'_>)) {
        for &id in self.links.keys() {
            if let Some(e) = self.edge(id) {
                f(e);
            }
        }
    }
}

impl CanvasDataSource for DialogueProject {
    fn policy(&self) -> GraphPolicy {
        GraphPolicy::default()
    }
    fn apply_changes(&mut self, changes: &[GraphChange]) {
        self.changes_received
            .fetch_add(changes.len(), Ordering::SeqCst);
        for change in changes {
            if let GraphChange::MoveNodes(moves) = change {
                for &(id, pos) in moves {
                    if let Some(entry) = self.lines.get_mut(&id) {
                        entry.0 = pos;
                    }
                }
            }
        }
        self.revision += 1;
    }
}

struct DialogueNodeView {
    ctx: NodeContext<DialogueProject>,
}

impl Render for DialogueNodeView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let line = self.ctx.read_source(cx, |proj| {
            proj.lines
                .get(&self.ctx.node_id())
                .map_or_else(String::new, |(_, text)| text.clone())
        });
        NodeCard::new("Dialogue")
            .width(180.0)
            .row(div().text_xs().child(line))
            .build(&self.ctx, cx)
    }
}

#[open_gpui::test]
fn typed_external_domain_and_context_menu_targets_work_with_zero_json(cx: &mut TestAppContext) {
    let n1 = NodeId::new();
    let counter = Arc::new(AtomicUsize::new(0));
    let domain = cx.new(|_| DialogueProject {
        revision: 0,
        lines: BTreeMap::from([(n1, (CanvasPoint::new(50.0, 50.0), "Welcome hero!".into()))]),
        ports: BTreeMap::new(),
        links: BTreeMap::new(),
        changes_received: Arc::clone(&counter),
    });

    let mut reg = NodeRegistry::<DialogueProject>::new();
    reg.register(NodeDef::new("dialogue.line", "Dialogue", |ctx, _, cx| {
        cx.new(|_| DialogueNodeView { ctx })
    }));

    let last_target = Arc::new(std::sync::Mutex::new(None::<ContextMenuTarget>));
    let target_cb = Arc::clone(&last_target);

    let win = cx.open_window(size(px(800.0), px(600.0)), move |_window, cx| {
        GraphCanvas::new(domain, reg, cx).with_on_context_menu(
            move |ev: CanvasContextMenuEvent, _, _| {
                *target_cb.lock().unwrap() = Some(ev.target);
            },
        )
    });
    let mut visual = active_window(win.into(), cx);
    let canvas_entity = win.entity(&visual).unwrap();

    // Right-click on the node -> ContextMenuTarget::Node(n1)
    visual.simulate_mouse_down(
        point(px(100.0), px(80.0)),
        MouseButton::Right,
        Modifiers::none(),
    );
    visual.run_until_parked();
    assert_eq!(
        *last_target.lock().unwrap(),
        Some(ContextMenuTarget::Node(n1))
    );

    // Right-click on empty background -> ContextMenuTarget::Background
    visual.simulate_mouse_down(
        point(px(600.0), px(500.0)),
        MouseButton::Right,
        Modifiers::none(),
    );
    visual.run_until_parked();
    assert_eq!(
        *last_target.lock().unwrap(),
        Some(ContextMenuTarget::Background)
    );

    visual.update(|_, cx| {
        canvas_entity.update(cx, |canvas, cx| {
            canvas.apply_changes(
                &[GraphChange::MoveNodes(vec![(
                    n1,
                    CanvasPoint::new(120.0, 140.0),
                )])],
                cx,
            );
        });
    });
    assert_eq!(counter.load(Ordering::SeqCst), 1);
}

#[open_gpui::test]
fn wave3_resize_handle_source_reconnect_clipboard_minimap_and_controls(cx: &mut TestAppContext) {
    let registry = demo_registry(false);
    let mut graph = Graph::new();
    let (n1, _p1_in, p1_out) = spawn_demo_node(&mut graph, "SourceA", CanvasPoint::new(40.0, 60.0));
    let (n2, p2_in, _p2_out) = spawn_demo_node(&mut graph, "Target", CanvasPoint::new(360.0, 60.0));
    let (_n3, _p3_in, p3_out) =
        spawn_demo_node(&mut graph, "SourceB", CanvasPoint::new(40.0, 260.0));
    let edge_id = graph.add_edge(Edge::new(p1_out, p2_in).with_label("sig"));

    let store =
        cx.new(|_| GraphStore::new(graph).with_policy(GraphPolicy::default().with_resizable(true)));
    let store_clone = store.clone();
    let reg_clone = registry.clone();

    let win = cx.open_window(size(px(1000.0), px(700.0)), move |_window, cx| {
        GraphCanvas::new(store_clone, reg_clone, cx)
            .with_minimap(MiniMapConfig::default())
            .with_controls(CanvasControlsConfig::default())
    });
    let mut visual = active_window(win.into(), cx);
    let canvas_entity = win.entity(&visual).unwrap();

    // 1. Select n1 and drag its BottomRight corner resize handle by (+60, +40)
    let r1 = visual.update(|_, cx| {
        canvas_entity
            .read(cx)
            .with_view(|v| v.node_rect(store.read(cx), n1).unwrap())
    });
    visual.simulate_mouse_down(
        point(px(r1.origin.x + 20.0), px(r1.origin.y + 12.0)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.simulate_mouse_up(
        point(px(r1.origin.x + 20.0), px(r1.origin.y + 12.0)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();
    assert!(visual.update(|_, cx| canvas_entity.read(cx).is_node_selected(n1)));

    let br_handle = point(
        px(r1.origin.x + r1.size.width),
        px(r1.origin.y + r1.size.height),
    );
    visual.simulate_mouse_down(br_handle, MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_move(
        point(br_handle.x + px(60.0), br_handle.y + px(40.0)),
        Some(MouseButton::Left),
        Modifiers::none(),
    );
    visual.simulate_mouse_up(
        point(br_handle.x + px(60.0), br_handle.y + px(40.0)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();

    let resized = visual.update(|_, cx| store.read(cx).graph().nodes[&n1].size);
    let resized_sz = resized.expect("node should have explicit size after resize");
    assert!(
        (resized_sz.width - (r1.size.width + 60.0)).abs() < 3.0
            && (resized_sz.height - (r1.size.height + 40.0)).abs() < 3.0,
        "expected resized node ~({},{}) got {resized_sz:?}",
        r1.size.width + 60.0,
        r1.size.height + 40.0
    );

    // Undo reverts resize cleanly in 1 step
    assert!(visual.update(|_, cx| canvas_entity.update(cx, |c, cx| c.undo(cx))));
    visual.run_until_parked();
    assert_eq!(
        visual.update(|_, cx| store.read(cx).graph().nodes[&n1].size),
        None
    );

    // 2. Select edge and drag its floating SOURCE reconnect knob onto n3's output port!
    let (edge_mid, src_knob, p3_anchor) = visual.update(|_, cx| {
        let canvas = canvas_entity.read(cx);
        let src_ref = store.read(cx);
        canvas.with_view(|v| {
            let route = v.edge_route(edge_id).unwrap();
            let mid = route
                .path
                .sample(jellyflow::EdgePathAnchor::Center)
                .unwrap()
                .point;
            let src_s = route
                .path
                .sample(jellyflow::EdgePathAnchor::Source)
                .unwrap();
            let knob = CanvasPoint::new(
                route.endpoints.source.point.x + src_s.tangent.x * 14.0,
                route.endpoints.source.point.y + src_s.tangent.y * 14.0,
            );
            let p3 = v.port_anchor(src_ref, p3_out).unwrap().point;
            (mid, knob, p3)
        })
    });
    // Click edge midpoint to select edge
    visual.simulate_mouse_down(
        point(px(edge_mid.x), px(edge_mid.y)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.simulate_mouse_up(
        point(px(edge_mid.x), px(edge_mid.y)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();
    assert!(visual.update(|_, cx| canvas_entity.read(cx).selection().edges.contains(&edge_id)));

    // Drag Source reconnect knob from n1 to n3's output port!
    visual.simulate_mouse_down(
        point(px(src_knob.x), px(src_knob.y)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.simulate_mouse_move(
        point(px(p3_anchor.x), px(p3_anchor.y)),
        Some(MouseButton::Left),
        Modifiers::none(),
    );
    visual.simulate_mouse_up(
        point(px(p3_anchor.x), px(p3_anchor.y)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();
    let reconnected_from = visual.update(|_, cx| store.read(cx).graph().edges[&edge_id].from);
    assert_eq!(
        reconnected_from, p3_out,
        "dragging selected edge's Source knob must reconnect edge.from while preserving EdgeId"
    );

    // 3. Copy + Paste + Duplicate on GraphCanvas select newly pasted nodes
    visual.update(|_, cx| {
        canvas_entity.update(cx, |c, cx| {
            c.with_view(|_| {});
            c.center_on_canvas_point(CanvasPoint::new(200.0, 150.0), cx);
            c.zoom_by(1.5, cx);
        });
    });
    assert!(visual.update(|_, cx| (canvas_entity.read(cx).viewport().zoom - 1.5).abs() < 0.01));
    visual.update(|_, cx| {
        canvas_entity.update(cx, |c, cx| c.reset_zoom(cx));
    });
    assert!(visual.update(|_, cx| (canvas_entity.read(cx).viewport().zoom - 1.0).abs() < 0.01));

    // Select n2 via body click, copy, and paste!
    let r2 = visual.update(|_, cx| {
        let canvas = canvas_entity.read(cx);
        let vp = canvas.viewport();
        let rect = canvas.with_view(|v| v.node_rect(store.read(cx), n2).unwrap());
        vp.screen_point_for_canvas(CanvasPoint::new(
            rect.origin.x + rect.size.width * 0.5,
            rect.origin.y + rect.size.height - 8.0,
        ))
        .unwrap()
    });
    visual.simulate_mouse_down(
        point(px(r2.x), px(r2.y)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.simulate_mouse_up(
        point(px(r2.x), px(r2.y)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();
    assert!(visual.update(|_, cx| canvas_entity.update(cx, |c, cx| c.copy_selection(cx))));
    assert!(visual.update(|_, cx| canvas_entity.update(cx, |c, cx| c.paste(cx))));
    visual.run_until_parked();
    assert_eq!(visual.update(|_, cx| store.read(cx).graph().nodes.len()), 4);
}

#[open_gpui::test]
fn wave4_port_compatibility_rejection_badge_zoom_shortcuts_and_minimap_drag(
    cx: &mut TestAppContext,
) {
    let registry = demo_registry(false);
    let mut graph = Graph::new();
    let (_n1, _p1_in, p1_out) = spawn_demo_node(&mut graph, "Source", CanvasPoint::new(40.0, 80.0));
    let (_n2, p2_in_ok, _p2_out) =
        spawn_demo_node(&mut graph, "Compatible", CanvasPoint::new(360.0, 40.0));
    let (_n3, p3_in_bad, _p3_out) =
        spawn_demo_node(&mut graph, "Incompatible", CanvasPoint::new(360.0, 220.0));

    let store = cx.new(|_| {
        GraphStore::new(graph)
            .with_policy(GraphPolicy::default().with_resizable(true))
            .with_connection_validator(move |_, _from, to| {
                if to == p3_in_bad {
                    Err("signal mismatch: Float -> Vec3".to_owned())
                } else {
                    Ok(())
                }
            })
    });
    let store_clone = store.clone();
    let reg_clone = registry.clone();

    let win = cx.open_window(size(px(1000.0), px(700.0)), move |_window, cx| {
        GraphCanvas::new(store_clone, reg_clone, cx)
            .with_minimap(MiniMapConfig::default())
            .with_controls(CanvasControlsConfig::default())
            .with_grid_snap(Some(CanvasSize::new(24.0, 24.0)))
    });
    let mut visual = active_window(win.into(), cx);
    let canvas_entity = win.entity(&visual).unwrap();

    // Grid snap getter/setter roundtrip
    assert_eq!(
        visual.update(|_, cx| canvas_entity.read(cx).grid_snap()),
        Some(CanvasSize::new(24.0, 24.0))
    );
    visual.update(|_, cx| {
        canvas_entity.update(cx, |c, cx| c.set_grid_snap(None, cx));
    });
    assert_eq!(
        visual.update(|_, cx| canvas_entity.read(cx).grid_snap()),
        None
    );

    // 1. Live port compatibility + invalid rejection badge during wire drag
    let (p1_pt, p3_pt) = visual.update(|_, cx| {
        let canvas = canvas_entity.read(cx);
        let src = store.read(cx);
        canvas.with_view(|v| {
            (
                v.port_anchor(src, p1_out).unwrap().point,
                v.port_anchor(src, p3_in_bad).unwrap().point,
            )
        })
    });
    visual.simulate_mouse_down(
        point(px(p1_pt.x), px(p1_pt.y)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.simulate_mouse_move(
        point(px(p3_pt.x), px(p3_pt.y)),
        Some(MouseButton::Left),
        Modifiers::none(),
    );
    visual.run_until_parked();

    let (src_state, ok_state, bad_state) = visual.update(|_, cx| {
        let canvas = canvas_entity.read(cx);
        (
            canvas.port_visual_state(p1_out, cx),
            canvas.port_visual_state(p2_in_ok, cx),
            canvas.port_visual_state(p3_in_bad, cx),
        )
    });
    assert_eq!(src_state.compatible, None);
    assert_eq!(ok_state.compatible, Some(true));
    assert_eq!(bad_state.compatible, Some(false));
    assert_eq!(bad_state.candidate_valid, Some(false));

    // Release on invalid port does not create an edge and resets compatibility state
    visual.simulate_mouse_up(
        point(px(p3_pt.x), px(p3_pt.y)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();
    assert!(visual.update(|_, cx| store.read(cx).graph().edges.is_empty()));
    assert_eq!(
        visual.update(|_, cx| canvas_entity
            .read(cx)
            .port_visual_state(p2_in_ok, cx)
            .compatible),
        None
    );

    // 2. Keyboard zoom shortcuts (Cmd/Ctrl + =, -, 0)
    visual.simulate_keystrokes("secondary-=");
    visual.run_until_parked();
    let zoomed_in = visual.update(|_, cx| canvas_entity.read(cx).viewport().zoom);
    assert!(
        zoomed_in > 1.15,
        "secondary-= should zoom in when canvas is focused, got {zoomed_in}"
    );
    visual.simulate_keystrokes("secondary--");
    visual.run_until_parked();
    let zoomed_back = visual.update(|_, cx| canvas_entity.read(cx).viewport().zoom);
    assert!(
        (zoomed_back - 1.0).abs() < 0.02,
        "secondary-- should zoom back out near 1.0, got {zoomed_back}"
    );
    visual.simulate_keystrokes("secondary-= secondary-=");
    visual.run_until_parked();
    assert!(visual.update(|_, cx| canvas_entity.read(cx).viewport().zoom > 1.3));
    visual.simulate_keystrokes("secondary-0");
    visual.run_until_parked();
    let reset_zoom = visual.update(|_, cx| canvas_entity.read(cx).viewport().zoom);
    assert!(
        (reset_zoom - 1.0).abs() < 0.01,
        "secondary-0 should reset zoom to 1.0, got {reset_zoom}"
    );

    // 3. MiniMap click-and-drag pans viewport monotonically without projection runaway
    let before_pan = visual.update(|_, cx| canvas_entity.read(cx).viewport().pan);
    // MiniMap default is BottomRight 184x122 with 12px margin inside 1000x700 -> x in [804, 988], y in [566, 688]
    visual.simulate_mouse_down(
        point(px(830.0), px(600.0)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();
    let pan_start = visual.update(|_, cx| canvas_entity.read(cx).viewport().pan);
    visual.simulate_mouse_move(
        point(px(910.0), px(630.0)),
        Some(MouseButton::Left),
        Modifiers::none(),
    );
    visual.run_until_parked();
    let pan_mid = visual.update(|_, cx| canvas_entity.read(cx).viewport().pan);
    visual.simulate_mouse_move(
        point(px(950.0), px(650.0)),
        Some(MouseButton::Left),
        Modifiers::none(),
    );
    visual.run_until_parked();
    let pan_end = visual.update(|_, cx| canvas_entity.read(cx).viewport().pan);
    visual.simulate_mouse_up(
        point(px(950.0), px(650.0)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();

    assert_ne!(before_pan, pan_end);
    // Moving right/down in minimap moves camera right/down in world -> pan.x and pan.y decrease monotonically!
    assert!(
        pan_mid.x < pan_start.x && pan_end.x < pan_mid.x,
        "expected monotonic pan.x decrease during minimap right-drag: start={pan_start:?} mid={pan_mid:?} end={pan_end:?}"
    );
    assert!(
        pan_mid.y < pan_start.y && pan_end.y < pan_mid.y,
        "expected monotonic pan.y decrease during minimap down-drag: start={pan_start:?} mid={pan_mid:?} end={pan_end:?}"
    );

    let notifications = Arc::new(AtomicUsize::new(0));
    let count = notifications.clone();
    let _subscription = visual.update(|_, cx| {
        cx.observe(&canvas_entity, move |_, _| {
            count.fetch_add(1, Ordering::SeqCst);
        })
    });
    let minimap_point = point(px(830.0), px(600.0));
    visual.simulate_mouse_down(minimap_point, MouseButton::Left, Modifiers::none());
    assert!(visual.update(|window, _| window.captured_pointer().is_some()));
    let before_cancel = notifications.load(Ordering::SeqCst);
    visual.simulate_mouse_move(minimap_point, None, Modifiers::none());
    assert!(visual.update(|window, _| window.captured_pointer().is_none()));
    assert!(notifications.load(Ordering::SeqCst) > before_cancel);
    visual.simulate_mouse_up(minimap_point, MouseButton::Left, Modifiers::none());
}

#[open_gpui::test]
fn wave5_group_frame_backdrop_drag_alt_detach_and_edge_route_change(cx: &mut TestAppContext) {
    let mut registry = demo_registry(false);
    registry.register(NodeDef::new("demo.group", "Group", |ctx, _, cx| {
        cx.new(|_| GroupView { ctx })
    }));

    struct GroupView {
        ctx: NodeContext<DemoStore>,
    }
    impl Render for GroupView {
        fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let title = self
                .ctx
                .node_data(cx)
                .map_or_else(|| "Group".to_owned(), |d| d.label.clone());
            jellyflow_open_gpui::GroupFrame::new(title).build(&self.ctx, cx)
        }
    }

    let mut graph = Graph::new();
    let group_id = graph.add_node(Node::group_frame(
        "demo.group",
        jellyflow::CanvasRect::new(CanvasPoint::new(20.0, 20.0), CanvasSize::new(300.0, 220.0)),
        DemoData {
            label: "Stage 1".to_owned(),
            text: String::new(),
        },
    ));
    let (inner_id, _p1_in, p1_out) =
        spawn_demo_node(&mut graph, "Inner", CanvasPoint::new(60.0, 80.0));
    let (_outer_id, p2_in, _p2_out) =
        spawn_demo_node(&mut graph, "Outer", CanvasPoint::new(420.0, 80.0));
    let edge_id = graph.add_edge(Edge::new(p1_out, p2_in));

    let store =
        cx.new(|_| GraphStore::new(graph).with_policy(GraphPolicy::default().with_resizable(true)));
    let store_clone = store.clone();
    let reg_clone = registry.clone();

    let win = cx.open_window(size(px(1000.0), px(700.0)), move |_window, cx| {
        GraphCanvas::new(store_clone, reg_clone, cx)
            .with_minimap(MiniMapConfig::default())
            .with_interaction_config(jellyflow::InteractionConfig {
                alignment_snap_px: None,
                ..Default::default()
            })
    });
    let mut visual = active_window(win.into(), cx);
    let canvas_entity = win.entity(&visual).unwrap();

    // 1. Drag group header by (+50, +30) -> moves BOTH group frame and contained inner node!
    visual.simulate_mouse_down(
        point(px(60.0), px(34.0)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.simulate_mouse_move(
        point(px(110.0), px(64.0)),
        Some(MouseButton::Left),
        Modifiers::none(),
    );
    visual.simulate_mouse_up(
        point(px(110.0), px(64.0)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();

    let (group_pos, inner_pos) = visual.update(|_, cx| {
        let g = store.read(cx).graph();
        (g.nodes[&group_id].pos, g.nodes[&inner_id].pos)
    });
    assert!((group_pos.x - 70.0).abs() < 1.0 && (group_pos.y - 50.0).abs() < 1.0);
    assert!((inner_pos.x - 110.0).abs() < 1.0 && (inner_pos.y - 110.0).abs() < 1.0);

    // 1 Undo restores both group frame and inner node
    assert!(visual.update(|_, cx| canvas_entity.update(cx, |c, cx| c.undo(cx))));
    visual.run_until_parked();
    let (group_pos, inner_pos) = visual.update(|_, cx| {
        let g = store.read(cx).graph();
        (g.nodes[&group_id].pos, g.nodes[&inner_id].pos)
    });
    assert!((group_pos.x - 20.0).abs() < 1.0 && (inner_pos.x - 60.0).abs() < 1.0);

    // 2. Alt+Drag group header moves ONLY the group frame while inner node stays put!
    visual.simulate_mouse_down(
        point(px(60.0), px(34.0)),
        MouseButton::Left,
        Modifiers::alt(),
    );
    visual.simulate_mouse_move(
        point(px(90.0), px(44.0)),
        Some(MouseButton::Left),
        Modifiers::alt(),
    );
    visual.simulate_mouse_up(
        point(px(90.0), px(44.0)),
        MouseButton::Left,
        Modifiers::alt(),
    );
    visual.run_until_parked();
    let (group_pos, inner_pos) = visual.update(|_, cx| {
        let g = store.read(cx).graph();
        (g.nodes[&group_id].pos, g.nodes[&inner_id].pos)
    });
    assert!((group_pos.x - 50.0).abs() < 1.0 && (group_pos.y - 30.0).abs() < 1.0);
    assert!((inner_pos.x - 60.0).abs() < 1.0 && (inner_pos.y - 80.0).abs() < 1.0);

    // 3. GraphChange::SetEdgeRoute switches edge route cleanly and undoes in 1 step
    visual.update(|_, cx| {
        canvas_entity.update(cx, |c, cx| {
            c.apply_changes(
                &[GraphChange::SetEdgeRoute {
                    edge: edge_id,
                    route: jellyflow::EdgeRoute::orthogonal(),
                }],
                cx,
            );
        });
    });
    visual.run_until_parked();
    assert_eq!(
        visual.update(|_, cx| store.read(cx).graph().edges[&edge_id].route),
        jellyflow::EdgeRoute::orthogonal()
    );
    assert!(visual.update(|_, cx| canvas_entity.update(cx, |c, cx| c.undo(cx))));
    assert_eq!(
        visual.update(|_, cx| store.read(cx).graph().edges[&edge_id].route),
        jellyflow::EdgeRoute::bezier()
    );
}

#[open_gpui::test]
fn wave6_edge_bend_drag_reset_focus_node_and_registry_search(cx: &mut TestAppContext) {
    let mut registry = demo_registry(false);
    registry.register(
        NodeDef::new("math.multiply", "Multiply", |ctx, _, cx| {
            cx.new(|_| DemoNode {
                ctx,
                with_input: false,
            })
        })
        .category(["Shader", "Math"]),
    );
    registry.register(
        NodeDef::new("math.add", "Add", |ctx, _, cx| {
            cx.new(|_| DemoNode {
                ctx,
                with_input: false,
            })
        })
        .category(["Shader", "Math"]),
    );

    // 1. NodeRegistry::search ranks prefix matches ahead of substring/category matches
    let mul_hits = registry.search("mul");
    assert_eq!(
        mul_hits.first().map(|d| d.kind.as_str()),
        Some("math.multiply")
    );
    let cat_hits = registry.search("shader");
    assert_eq!(cat_hits.len(), 2);
    assert_eq!(registry.search("").len(), 3);

    let mut graph = Graph::new();
    let (_n1, _p1_in, p1_out) = spawn_demo_node(&mut graph, "Start", CanvasPoint::new(40.0, 80.0));
    let (n2, p2_in, _p2_out) = spawn_demo_node(&mut graph, "End", CanvasPoint::new(420.0, 220.0));
    let edge_id =
        graph.add_edge(Edge::new(p1_out, p2_in).with_route(jellyflow::EdgeRoute::smooth_step()));

    let store = cx.new(|_| GraphStore::new(graph));
    let store_clone = store.clone();
    let reg_clone = registry.clone();

    let win = cx.open_window(size(px(1000.0), px(700.0)), move |_window, cx| {
        GraphCanvas::new(store_clone, reg_clone, cx)
    });
    let mut visual = active_window(win.into(), cx);
    let canvas_entity = win.entity(&visual).unwrap();

    // 2. Select SmoothStep edge and drag its midpoint bend handle by (+40, +35)
    let bend_pt = visual.update(|_, cx| {
        canvas_entity
            .read(cx)
            .with_view(|v| v.edge_route(edge_id).unwrap().path.label.point)
    });
    // Click edge to select it
    visual.simulate_mouse_down(
        point(px(bend_pt.x), px(bend_pt.y)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.simulate_mouse_up(
        point(px(bend_pt.x), px(bend_pt.y)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();
    assert!(visual.update(|_, cx| canvas_entity.read(cx).selection().edges.contains(&edge_id)));

    // Drag midpoint bend handle!
    let drag_target = point(px(bend_pt.x + 40.0), px(bend_pt.y + 35.0));
    visual.simulate_mouse_down(
        point(px(bend_pt.x), px(bend_pt.y)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.simulate_mouse_move(drag_target, Some(MouseButton::Left), Modifiers::none());
    visual.simulate_mouse_up(drag_target, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();

    let custom_center = visual
        .update(|_, cx| store.read(cx).graph().edges[&edge_id].route.center())
        .expect("bending SmoothStep edge must persist custom center");
    assert!(
        (custom_center.x - (bend_pt.x + 40.0)).abs() < 2.0
            && (custom_center.y - (bend_pt.y + 35.0)).abs() < 2.0
    );

    // Reset edge bend -> restores center: None; Undo -> brings custom center back!
    assert!(
        visual.update(|_, cx| { canvas_entity.update(cx, |c, cx| c.reset_edge_bend(edge_id, cx)) })
    );
    visual.run_until_parked();
    assert_eq!(
        visual.update(|_, cx| store.read(cx).graph().edges[&edge_id].route.center()),
        None
    );
    assert!(visual.update(|_, cx| canvas_entity.update(cx, |c, cx| c.undo(cx))));
    assert_eq!(
        visual.update(|_, cx| store.read(cx).graph().edges[&edge_id].route.center()),
        Some(custom_center)
    );

    // 3. focus_node raises low zoom (>= 0.85), selects node, and centers it in viewport
    visual.update(|_, cx| {
        canvas_entity.update(cx, |c, cx| {
            c.set_viewport(
                ViewportTransform::new(CanvasPoint::new(-800.0, -600.0), 0.35).unwrap(),
                cx,
            );
            assert!(c.focus_node(n2, true, cx));
        });
    });
    visual.run_until_parked();
    let (zoom, selected, screen_n2) = visual.update(|_, cx| {
        let c = canvas_entity.read(cx);
        let vp = c.viewport();
        let center = c.with_view(|v| v.node_rect(store.read(cx), n2).unwrap().center().unwrap());
        (
            vp.zoom,
            c.is_node_selected(n2),
            vp.screen_point_for_canvas(center).unwrap(),
        )
    });
    assert!(selected);
    assert!(
        zoom >= 0.85,
        "focus_node should lift far-out zoom, got {zoom}"
    );
    assert!((screen_n2.x - 500.0).abs() < 2.0 && (screen_n2.y - 350.0).abs() < 2.0);
}

#[open_gpui::test]
fn wave7_reentrant_callbacks_blueprint_right_click_vs_pan_and_space_pan_on_node(
    cx: &mut TestAppContext,
) {
    let registry = demo_registry(false);
    let mut graph = Graph::new();
    let (n1, _p1_in, p1_out) = spawn_demo_node(&mut graph, "Shader", CanvasPoint::new(80.0, 80.0));
    let store = cx.new(|_| GraphStore::new(graph));
    let store_clone = store.clone();
    let reg_clone = registry.clone();

    let ctx_hits = Arc::new(AtomicUsize::new(0));
    let wire_hits = Arc::new(AtomicUsize::new(0));
    let ctx_hits_cb = Arc::clone(&ctx_hits);
    let wire_hits_cb = Arc::clone(&wire_hits);
    let canvas_slot: Arc<std::sync::Mutex<Option<open_gpui::WeakEntity<GraphCanvas<DemoStore>>>>> =
        Arc::new(std::sync::Mutex::new(None));
    let ctx_slot = Arc::clone(&canvas_slot);
    let wire_slot = Arc::clone(&canvas_slot);

    let win = cx.open_window(size(px(1000.0), px(700.0)), move |_window, cx| {
        GraphCanvas::new(store_clone, reg_clone, cx)
            .with_input_preset(InputPreset::Blueprint)
            .with_on_context_menu(move |_ev, _, cx| {
                // Re-entrantly reading AND mutating GraphCanvas must NOT panic!
                if let Some(c) = ctx_slot.lock().unwrap().as_ref().and_then(|w| w.upgrade()) {
                    let _ = c.read(cx).viewport();
                    c.update(cx, |this, cx| this.set_grid_snap(None, cx));
                }
                ctx_hits_cb.fetch_add(1, Ordering::SeqCst);
            })
            .with_on_wire_drop(move |_drop, _, cx| {
                if let Some(c) = wire_slot.lock().unwrap().as_ref().and_then(|w| w.upgrade()) {
                    let _ = c.read(cx).viewport();
                    c.update(cx, |this, cx| this.set_grid_snap(None, cx));
                }
                wire_hits_cb.fetch_add(1, Ordering::SeqCst);
            })
    });
    let mut visual = active_window(win.into(), cx);
    let canvas_entity = win.entity(&visual).unwrap();
    *canvas_slot.lock().unwrap() = Some(canvas_entity.downgrade());

    // 1. Blueprint zero-drag right-click emits on_context_menu (with re-entrant canvas update!)
    visual.simulate_mouse_down(
        point(px(600.0), px(400.0)),
        MouseButton::Right,
        Modifiers::none(),
    );
    visual.simulate_mouse_up(
        point(px(600.0), px(400.0)),
        MouseButton::Right,
        Modifiers::none(),
    );
    visual.run_until_parked();
    assert_eq!(ctx_hits.load(Ordering::SeqCst), 1);

    // 2. Blueprint right-button drag pans viewport WITHOUT emitting on_context_menu!
    let pan_before = visual.update(|_, cx| canvas_entity.read(cx).viewport().pan);
    visual.simulate_mouse_down(
        point(px(600.0), px(400.0)),
        MouseButton::Right,
        Modifiers::none(),
    );
    visual.simulate_mouse_move(
        point(px(680.0), px(450.0)),
        Some(MouseButton::Right),
        Modifiers::none(),
    );
    visual.simulate_mouse_up(
        point(px(680.0), px(450.0)),
        MouseButton::Right,
        Modifiers::none(),
    );
    visual.run_until_parked();
    let pan_after = visual.update(|_, cx| canvas_entity.read(cx).viewport().pan);
    assert_eq!(
        ctx_hits.load(Ordering::SeqCst),
        1,
        "right-drag pan must NOT emit context menu"
    );
    assert!(
        (pan_after.x - pan_before.x - 80.0).abs() < 2.0
            && (pan_after.y - pan_before.y - 50.0).abs() < 2.0,
        "right-drag must pan viewport (before={pan_before:?}, after={pan_after:?})"
    );

    // Reset viewport back to (0, 0) for predictable screen coordinates
    visual.update(|_, cx| {
        canvas_entity.update(cx, |c, cx| {
            c.set_viewport(ViewportTransform::default(), cx);
        });
    });
    visual.run_until_parked();

    // 3. Re-entrant on_wire_drop callback when dragging wire to empty canvas
    let p1_pt = visual.update(|_, cx| {
        canvas_entity
            .read(cx)
            .with_view(|v| v.port_anchor(store.read(cx), p1_out).unwrap().point)
    });
    visual.simulate_mouse_down(
        point(px(p1_pt.x), px(p1_pt.y)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.simulate_mouse_move(
        point(px(p1_pt.x + 120.0), px(p1_pt.y + 80.0)),
        Some(MouseButton::Left),
        Modifiers::none(),
    );
    visual.simulate_mouse_up(
        point(px(p1_pt.x + 120.0), px(p1_pt.y + 80.0)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();
    assert_eq!(wire_hits.load(Ordering::SeqCst), 1);

    // 4. Space + Left drag starting ON node header pans viewport without moving the node!
    let node_pos_before = visual.update(|_, cx| store.read(cx).graph().nodes[&n1].pos);
    let pan_before_space = visual.update(|_, cx| canvas_entity.read(cx).viewport().pan);
    visual.simulate_event(open_gpui::KeyDownEvent {
        keystroke: open_gpui::Keystroke::parse("space").unwrap(),
        is_held: false,
        prefer_character_input: false,
    });
    visual.simulate_mouse_down(
        point(px(140.0), px(92.0)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.simulate_mouse_move(
        point(px(210.0), px(132.0)),
        Some(MouseButton::Left),
        Modifiers::none(),
    );
    visual.simulate_mouse_up(
        point(px(210.0), px(132.0)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.simulate_event(open_gpui::KeyUpEvent {
        keystroke: open_gpui::Keystroke::parse("space").unwrap(),
    });
    visual.run_until_parked();
    let node_pos_after = visual.update(|_, cx| store.read(cx).graph().nodes[&n1].pos);
    let pan_after_space = visual.update(|_, cx| canvas_entity.read(cx).viewport().pan);
    assert_eq!(
        node_pos_after, node_pos_before,
        "Space+Left starting on node header must NOT drag node"
    );
    assert!(
        (pan_after_space.x - pan_before_space.x - 70.0).abs() < 2.0,
        "Space+Left starting on node header must pan canvas"
    );
}

#[open_gpui::test]
fn wave7_backdrop_group_edge_click_marquee_context_menu_and_text_input_typing(
    cx: &mut TestAppContext,
) {
    cx.update(|cx| {
        cx.init_colors();
        init_text_input(cx);
        set_app_theme_mode(cx, ThemeMode::Dark).unwrap();
    });

    let mut registry = demo_registry(true);
    registry.register(NodeDef::new("demo.group", "Group", |ctx, _, cx| {
        cx.new(|_| GroupBackdrop { ctx })
    }));
    struct GroupBackdrop {
        ctx: NodeContext<DemoStore>,
    }
    impl Render for GroupBackdrop {
        fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            jellyflow_open_gpui::GroupFrame::new("Container").build(&self.ctx, cx)
        }
    }

    let mut graph = Graph::new();
    let group_id = graph.add_node(Node::group_frame(
        "demo.group",
        jellyflow::CanvasRect::new(CanvasPoint::new(20.0, 20.0), CanvasSize::new(660.0, 320.0)),
        DemoData {
            label: "Container".into(),
            text: String::new(),
        },
    ));
    let (n1, _p1_in, p1_out) = spawn_demo_node(&mut graph, "Alpha", CanvasPoint::new(50.0, 80.0));
    let (n2, p2_in, _p2_out) = spawn_demo_node(&mut graph, "Beta", CanvasPoint::new(430.0, 80.0));
    let edge_id = graph.add_edge(Edge::new(p1_out, p2_in).with_label("flow"));

    let store = cx.new(|_| GraphStore::new(graph));
    let store_clone = store.clone();
    let reg_clone = registry.clone();
    let last_target = Arc::new(std::sync::Mutex::new(None::<ContextMenuTarget>));
    let target_cb = Arc::clone(&last_target);

    let win = cx.open_window(size(px(1000.0), px(700.0)), move |_window, cx| {
        GraphCanvas::new(store_clone, reg_clone, cx)
            .with_overview_zoom_threshold(Some(0.6))
            .with_on_context_menu(move |ev, _, _| {
                *target_cb.lock().unwrap() = Some(ev.target);
            })
    });
    let mut visual = active_window(win.into(), cx);
    let canvas_entity = win.entity(&visual).unwrap();

    // 1. Clicking edge midpoint INSIDE GroupFrame selects the edge!
    let mid = visual.update(|_, cx| {
        canvas_entity
            .read(cx)
            .with_view(|v| v.edge_route(edge_id).unwrap().path.label.point)
    });
    visual.simulate_mouse_down(
        point(px(mid.x), px(mid.y)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.simulate_mouse_up(
        point(px(mid.x), px(mid.y)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();
    assert!(
        visual.update(|_, cx| canvas_entity.read(cx).selection().edges.contains(&edge_id)),
        "clicking an edge inside a backdrop GroupFrame must select the edge"
    );

    // 2. Right-clicking edge inside GroupFrame targets Edge, while empty group interior targets Group!
    visual.simulate_mouse_down(
        point(px(mid.x), px(mid.y)),
        MouseButton::Right,
        Modifiers::none(),
    );
    visual.run_until_parked();
    assert_eq!(
        *last_target.lock().unwrap(),
        Some(ContextMenuTarget::Edge(edge_id))
    );
    visual.simulate_mouse_down(
        point(px(340.0), px(280.0)),
        MouseButton::Right,
        Modifiers::none(),
    );
    visual.run_until_parked();
    assert_eq!(
        *last_target.lock().unwrap(),
        Some(ContextMenuTarget::Node(group_id))
    );

    // 3. Zero-drag left-click on empty interior of GroupFrame selects group_id
    visual.simulate_mouse_down(
        point(px(340.0), px(280.0)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.simulate_mouse_up(
        point(px(340.0), px(280.0)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();
    assert!(visual.update(|_, cx| canvas_entity.read(cx).is_node_selected(group_id)));

    // 4. Dragging a marquee INSIDE GroupFrame selects n2!
    let r2 = visual.update(|_, cx| {
        canvas_entity
            .read(cx)
            .with_view(|v| v.node_rect(store.read(cx), n2).unwrap())
    });
    visual.simulate_mouse_down(
        point(px(400.0), px(65.0)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.simulate_mouse_move(
        point(
            px(r2.origin.x + r2.size.width + 10.0),
            px(r2.origin.y + r2.size.height + 10.0),
        ),
        Some(MouseButton::Left),
        Modifiers::none(),
    );
    visual.simulate_mouse_up(
        point(
            px(r2.origin.x + r2.size.width + 10.0),
            px(r2.origin.y + r2.size.height + 10.0),
        ),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();
    assert!(
        visual.update(|_, cx| canvas_entity.read(cx).is_node_selected(n2)),
        "marquee drag starting inside GroupFrame must select nodes"
    );

    // 5. Real TextInput typing + Backspace inside DemoNode edits text WITHOUT deleting the node!
    let r1 = visual.update(|_, cx| {
        canvas_entity
            .read(cx)
            .with_view(|v| v.node_rect(store.read(cx), n1).unwrap())
    });
    let input_pt = point(
        px(r1.origin.x + r1.size.width * 0.5),
        px(r1.origin.y + r1.size.height - 20.0),
    );
    visual.simulate_mouse_down(input_pt, MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_up(input_pt, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    visual.simulate_keystrokes("backspace");
    visual.run_until_parked();
    let (node_exists, text_after) = visual.update(|_, cx| {
        let g = store.read(cx).graph();
        (g.nodes.contains_key(&n1), g.nodes[&n1].data.text.clone())
    });
    assert!(
        node_exists,
        "Backspace inside focused TextInput must NOT delete the node"
    );
    assert_ne!(
        text_after, "hello",
        "Backspace inside focused TextInput must edit the text input value"
    );

    visual.simulate_click(input_pt, Modifiers::none());
    visual.update(|window, cx| {
        let focus = canvas_entity.read(cx).focus_handle(cx);
        assert!(focus.contains_focused(window, cx) && !focus.is_focused(window));
    });
    let second_body = point(
        px(r2.origin.x + r2.size.width * 0.5),
        px(r2.origin.y + 38.0),
    );
    visual.simulate_click(second_body, Modifiers::none());
    visual.update(|window, cx| {
        let canvas = canvas_entity.read(cx);
        assert!(canvas.is_node_selected(n2));
        assert!(canvas.focus_handle(cx).is_focused(window));
    });
    visual.simulate_keystrokes("backspace");
    visual.update(|_, cx| {
        let graph = store.read(cx).graph();
        assert!(!graph.nodes.contains_key(&n2));
        assert_eq!(graph.nodes[&n1].data.text, text_after);
        canvas_entity.update(cx, |canvas, cx| {
            assert!(canvas.undo(cx));
            canvas.set_viewport(
                ViewportTransform::new(CanvasPoint::default(), 0.4).unwrap(),
                cx,
            );
        });
    });
    visual.run_until_parked();

    visual.simulate_click(point(px(mid.x * 0.4), px(mid.y * 0.4)), Modifiers::none());
    assert!(visual.update(|_, cx| canvas_entity.read(cx).selection().edges.contains(&edge_id)));
    visual.simulate_drag(
        point(px(400.0 * 0.4), px(65.0 * 0.4)),
        point(
            px((r2.origin.x + r2.size.width + 10.0) * 0.4),
            px((r2.origin.y + r2.size.height + 10.0) * 0.4),
        ),
        MouseButton::Left,
        Modifiers::none(),
    );
    assert!(visual.update(|_, cx| canvas_entity.read(cx).is_node_selected(n2)));
}

#[cfg(feature = "ui-components")]
#[open_gpui::test]
fn wave7_standalone_huds_reactivity_and_ui_component_theme_modes(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.init_colors();
        init_text_input(cx);
        set_app_theme_mode(cx, ThemeMode::Dark).unwrap();
    });

    let registry = demo_registry(false);
    let mut graph = Graph::new();
    let (_n1, _p1_in, p1_out) = spawn_demo_node(&mut graph, "A", CanvasPoint::new(40.0, 60.0));
    let (_n2, p2_in, _p2_out) = spawn_demo_node(&mut graph, "B", CanvasPoint::new(340.0, 60.0));
    graph.add_edge(Edge::new(p1_out, p2_in).with_label("sig"));
    let store = cx.new(|_| GraphStore::new(graph));

    struct Shell {
        canvas: open_gpui::Entity<GraphCanvas<DemoStore>>,
        minimap: open_gpui::Entity<jellyflow_open_gpui::MiniMap<DemoStore>>,
        controls: open_gpui::Entity<jellyflow_open_gpui::CanvasControls<DemoStore>>,
    }
    impl Render for Shell {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .relative()
                .child(self.canvas.clone())
                .child(
                    div()
                        .absolute()
                        .left(px(12.0))
                        .bottom(px(12.0))
                        .child(self.controls.clone()),
                )
                .child(
                    div()
                        .absolute()
                        .right(px(12.0))
                        .bottom(px(12.0))
                        .child(self.minimap.clone()),
                )
        }
    }

    let store_clone = store.clone();
    let reg_clone = registry.clone();
    let win = cx.open_window(size(px(1000.0), px(700.0)), move |_window, cx| {
        let canvas = cx.new(|cx| {
            GraphCanvas::new(store_clone, reg_clone, cx)
                .with_theme_provider(jellyflow_open_gpui::ThemeProvider::ui_components())
        });
        let minimap = cx.new(|_| {
            jellyflow_open_gpui::MiniMap::new(canvas.downgrade(), MiniMapConfig::default())
        });
        let controls = cx.new(|_| {
            jellyflow_open_gpui::CanvasControls::new(
                canvas.downgrade(),
                CanvasControlsConfig::default(),
            )
        });
        Shell {
            canvas,
            minimap,
            controls,
        }
    });
    let mut visual = active_window(win.into(), cx);
    let shell = win.entity(&visual).unwrap();

    // Verify viewport_size measured and Dark/Light/HighContrast themes resolve distinctly
    let (vp_sz, dark_bg) = visual.update(|_, cx| {
        let c = shell.read(cx).canvas.read(cx);
        (c.viewport_size(), c.theme().background)
    });
    assert!(vp_sz.is_positive_finite());
    assert_eq!(dark_bg, jellyflow_open_gpui::GraphTheme::dark().background);

    visual.update(|_, cx| {
        set_app_theme_mode(cx, ThemeMode::Light).unwrap();
        let canvas = shell.read(cx).canvas.clone();
        canvas.update(cx, |c, cx| c.zoom_by(1.25, cx));
    });
    visual.run_until_parked();
    let light_bg = visual.update(|_, cx| shell.read(cx).canvas.read(cx).theme().background);
    assert_eq!(
        light_bg,
        jellyflow_open_gpui::GraphTheme::light().background
    );

    visual.update(|_, cx| {
        set_app_theme_mode(cx, ThemeMode::HighContrast).unwrap();
    });
    visual.run_until_parked();
    let hc_bg = visual.update(|_, cx| shell.read(cx).canvas.read(cx).theme().background);
    assert_ne!(hc_bg, dark_bg);
    assert_ne!(hc_bg, light_bg);
}

#[cfg(feature = "ui-components")]
#[open_gpui::test]
fn right_and_middle_gestures_over_text_input_and_unprevented_child_focus_claim(
    cx: &mut TestAppContext,
) {
    use open_gpui::InteractiveElement;

    cx.update(|cx| {
        cx.init_colors();
        init_text_input(cx);
        set_app_theme_mode(cx, ThemeMode::Dark).unwrap();
    });

    // Part 1: Blueprint canvas right-click context menu, right-drag pan, and middle-drag pan
    // starting directly over a node's TextInput must NOT be cancelled by `on_blur`.
    let registry = demo_registry(true);
    let mut graph = Graph::new();
    let (n1, _p1_in, _p1_out) = spawn_demo_node(&mut graph, "A", CanvasPoint::new(80.0, 80.0));
    let store = cx.new(|_| GraphStore::new(graph));

    let menu_hits = Arc::new(AtomicUsize::new(0));
    let menu_hits_cb = Arc::clone(&menu_hits);
    let store_clone = store.clone();
    let reg_clone = registry.clone();
    let win = cx.open_window(size(px(1000.0), px(700.0)), move |_window, cx| {
        GraphCanvas::new(store_clone, reg_clone, cx)
            .with_input_preset(InputPreset::Blueprint)
            .with_on_context_menu(move |_ev, _window, _cx| {
                menu_hits_cb.fetch_add(1, Ordering::SeqCst);
            })
    });
    let mut visual = active_window(win.into(), cx);
    let canvas_entity = win.entity(&visual).unwrap();

    // Start with the canvas focused (so letting a child TextInput steal focus on right/middle
    // mouse-down would trigger `on_blur` on the next draw and cancel the gesture).
    let input_pt = visual.update(|window, cx| {
        canvas_entity.read(cx).focus_handle(cx).focus(window, cx);
        let r1 = canvas_entity
            .read(cx)
            .with_view(|v| v.node_rect(store.read(cx), n1).unwrap());
        point(
            px(r1.origin.x + r1.size.width * 0.5),
            px(r1.origin.y + r1.size.height - 20.0),
        )
    });
    visual.run_until_parked();

    // Zero-drag right-click over TextInput opens the context menu.
    visual.simulate_mouse_down(input_pt, MouseButton::Right, Modifiers::none());
    visual.run_until_parked();
    visual.simulate_mouse_up(input_pt, MouseButton::Right, Modifiers::none());
    visual.run_until_parked();
    assert_eq!(
        menu_hits.load(Ordering::SeqCst),
        1,
        "right-clicking over a focusable TextInput must still emit the canvas context menu"
    );

    // Right-drag pan starting directly over TextInput pans the viewport without blur cancellation.
    let pan_before = visual.update(|_, cx| canvas_entity.read(cx).viewport().pan);
    visual.simulate_mouse_down(input_pt, MouseButton::Right, Modifiers::none());
    visual.run_until_parked();
    visual.simulate_mouse_move(
        point(input_pt.x + px(80.0), input_pt.y + px(24.0)),
        Some(MouseButton::Right),
        Modifiers::none(),
    );
    visual.simulate_mouse_up(
        point(input_pt.x + px(80.0), input_pt.y + px(24.0)),
        MouseButton::Right,
        Modifiers::none(),
    );
    visual.run_until_parked();
    let pan_after_right = visual.update(|_, cx| canvas_entity.read(cx).viewport().pan);
    assert!(
        pan_after_right.x - pan_before.x > 60.0,
        "right-drag pan starting over TextInput must pan viewport (before={pan_before:?}, after={pan_after_right:?})"
    );
    assert_eq!(
        menu_hits.load(Ordering::SeqCst),
        1,
        "right-drag pan must not also fire the context menu"
    );

    // Middle-drag pan starting directly over TextInput also works without blur cancellation.
    let input_pt_after_pan = visual.update(|_, cx| {
        let canvas = canvas_entity.read(cx);
        let vp = canvas.viewport();
        let r1 = canvas.with_view(|v| v.node_rect(store.read(cx), n1).unwrap());
        let c = vp
            .screen_point_for_canvas(jellyflow::CanvasPoint::new(
                r1.origin.x + r1.size.width * 0.5,
                r1.origin.y + r1.size.height - 20.0,
            ))
            .unwrap();
        point(px(c.x), px(c.y))
    });
    visual.simulate_mouse_down(input_pt_after_pan, MouseButton::Middle, Modifiers::none());
    visual.run_until_parked();
    visual.simulate_mouse_move(
        point(
            input_pt_after_pan.x + px(16.0),
            input_pt_after_pan.y + px(70.0),
        ),
        Some(MouseButton::Middle),
        Modifiers::none(),
    );
    visual.simulate_mouse_up(
        point(
            input_pt_after_pan.x + px(16.0),
            input_pt_after_pan.y + px(70.0),
        ),
        MouseButton::Middle,
        Modifiers::none(),
    );
    visual.run_until_parked();
    let pan_after_middle = visual.update(|_, cx| canvas_entity.read(cx).viewport().pan);
    assert!(
        pan_after_middle.y - pan_after_right.y > 50.0,
        "middle-drag pan starting over TextInput must pan viewport (before={pan_after_right:?}, after={pan_after_middle:?})"
    );

    // Part 2: A child widget that claims focus via `window.focus(&child_focus, cx)` WITHOUT calling
    // `window.prevent_default()` or `cx.stop_propagation()` (matching `NumberInput`'s outer container)
    // must keep focus both inside `NodeCard` and inside a custom node without `NodeCard`, while
    // clicking another node's empty body still returns focus to `GraphCanvas`.
    let card_child_focus: Arc<std::sync::Mutex<Option<open_gpui::FocusHandle>>> =
        Arc::new(std::sync::Mutex::new(None));
    let raw_child_focus: Arc<std::sync::Mutex<Option<open_gpui::FocusHandle>>> =
        Arc::new(std::sync::Mutex::new(None));

    struct UnpreventedFocusCardNode {
        ctx: NodeContext<DemoStore>,
        child_focus: open_gpui::FocusHandle,
    }
    impl Render for UnpreventedFocusCardNode {
        fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let child_focus = self.child_focus.clone();
            NodeCard::new("Card")
                .width(200.0)
                .row(
                    div()
                        .h(px(32.0))
                        .w_full()
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            window.focus(&child_focus, cx);
                        })
                        .child(div().w(px(1.0)).h(px(1.0)).track_focus(&self.child_focus))
                        .child("Focus Box"),
                )
                .build(&self.ctx, cx)
        }
    }

    struct UnpreventedFocusRawNode {
        child_focus: open_gpui::FocusHandle,
    }
    impl Render for UnpreventedFocusRawNode {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let child_focus = self.child_focus.clone();
            div()
                .w(px(180.0))
                .h(px(64.0))
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    window.focus(&child_focus, cx);
                })
                .child(div().w(px(1.0)).h(px(1.0)).track_focus(&self.child_focus))
                .child("Raw Focus Box")
        }
    }

    let mut reg2 = demo_registry(false);
    let card_slot = Arc::clone(&card_child_focus);
    reg2.register(NodeDef::new(
        "focus.card",
        "FocusCard",
        move |ctx, _, cx| {
            let focus = cx.focus_handle();
            *card_slot.lock().unwrap() = Some(focus.clone());
            cx.new(|_| UnpreventedFocusCardNode {
                ctx,
                child_focus: focus,
            })
        },
    ));
    let raw_slot = Arc::clone(&raw_child_focus);
    reg2.register(NodeDef::new("focus.raw", "FocusRaw", move |_ctx, _, cx| {
        let focus = cx.focus_handle();
        *raw_slot.lock().unwrap() = Some(focus.clone());
        cx.new(|_| UnpreventedFocusRawNode { child_focus: focus })
    }));

    let mut g2 = Graph::new();
    let card_node = g2.add_node(Node::new(
        "focus.card",
        CanvasPoint::new(60.0, 60.0),
        DemoData {
            label: "Card".into(),
            text: String::new(),
        },
    ));
    let raw_node = g2.add_node(Node::new(
        "focus.raw",
        CanvasPoint::new(340.0, 60.0),
        DemoData {
            label: "Raw".into(),
            text: String::new(),
        },
    ));
    let (plain_node, _, _) = spawn_demo_node(&mut g2, "Plain", CanvasPoint::new(600.0, 60.0));
    let store2 = cx.new(|_| GraphStore::new(g2));
    let store2_clone = store2.clone();
    let win2 = cx.open_window(size(px(1000.0), px(700.0)), move |_window, cx| {
        GraphCanvas::new(store2_clone, reg2, cx)
    });
    let mut visual2 = active_window(win2.into(), cx);
    let canvas2 = win2.entity(&visual2).unwrap();

    let (card_pt, raw_pt, plain_pt) = visual2.update(|_, cx| {
        let c = canvas2.read(cx);
        let s = store2.read(cx);
        let rc = c.with_view(|v| v.node_rect(s, card_node).unwrap());
        let rr = c.with_view(|v| v.node_rect(s, raw_node).unwrap());
        let rp = c.with_view(|v| v.node_rect(s, plain_node).unwrap());
        (
            point(
                px(rc.origin.x + rc.size.width * 0.5),
                px(rc.origin.y + rc.size.height - 20.0),
            ),
            point(
                px(rr.origin.x + rr.size.width * 0.5),
                px(rr.origin.y + rr.size.height * 0.5),
            ),
            point(
                px(rp.origin.x + rp.size.width * 0.5),
                px(rp.origin.y + 42.0),
            ),
        )
    });

    // Click inside NodeCard's unprevented focus-claiming child (twice, to test re-assertion too).
    for _ in 0..2 {
        visual2.simulate_click(card_pt, Modifiers::none());
        visual2.run_until_parked();
        visual2.update(|window, cx| {
            let f = card_child_focus.lock().unwrap().clone().unwrap();
            assert!(
                f.is_focused(window),
                "NodeCard body must yield focus when child claimed focus without prevent_default()"
            );
            assert!(canvas2.read(cx).is_node_selected(card_node));
        });
    }

    // Click inside a custom raw node's unprevented focus-claiming child (without NodeCard).
    visual2.simulate_click(raw_pt, Modifiers::none());
    visual2.run_until_parked();
    visual2.update(|window, _cx| {
        let f = raw_child_focus.lock().unwrap().clone().unwrap();
        assert!(
            f.is_focused(window),
            "canvas background must yield focus when a custom-node child claimed focus without prevent_default()"
        );
    });

    // Clicking another node's empty body returns focus back to GraphCanvas.
    visual2.simulate_click(plain_pt, Modifiers::none());
    visual2.run_until_parked();
    visual2.update(|window, cx| {
        let canvas = canvas2.read(cx);
        assert!(canvas.is_node_selected(plain_node));
        assert!(
            canvas.focus_handle(cx).is_focused(window),
            "clicking another node's empty body must restore canvas focus"
        );
    });
}

#[open_gpui::test]
fn background_variants_render_and_park_within_two_frames(cx: &mut TestAppContext) {
    assert_eq!(
        GraphTheme::default().background_variant,
        BackgroundVariant::Lines
    );
    let store = cx.new(|_| DemoStore::new(Graph::new()));
    let win = cx.open_window(size(px(400.0), px(300.0)), |_, cx| {
        GraphCanvas::new(store, demo_registry(false), cx)
            .with_background_variant(BackgroundVariant::Dots)
    });
    let mut visual = active_window(win.into(), cx);
    let canvas = win.entity(&visual).unwrap();

    let assert_background = |visual: &mut VisualTestContext, variant| {
        visual.run_until_parked();
        for _ in 0..2 {
            if !visual.simulate_scheduled_frame() {
                break;
            }
        }
        visual.update(|_, cx| {
            let canvas = canvas.read(cx);
            assert!(canvas.viewport_size().is_positive_finite());
            assert_eq!(canvas.theme().background_variant, variant);
        });
        assert!(
            !visual.frame_scheduled(),
            "{variant:?} kept requesting frames"
        );
    };
    assert_background(&mut visual, BackgroundVariant::Dots);
    for variant in [
        BackgroundVariant::Cross,
        BackgroundVariant::None,
        BackgroundVariant::Lines,
        BackgroundVariant::Dots,
    ] {
        visual.update(|_, cx| {
            canvas.update(cx, |canvas, cx| canvas.set_background_variant(variant, cx));
        });
        assert_background(&mut visual, variant);
    }
}

fn settle_after_input(visual: &mut VisualTestContext) {
    // Bursts of synthetic input share a timestamp. Let GPUI's compositor cadence expire
    // before checking whether the canvas itself keeps scheduling frames.
    visual
        .background_executor
        .advance_clock(Duration::from_secs(1));
    settle_scheduled_frames(visual);
}

const BUTTON_WIDTH: f32 = 48.0;
const BUTTON_HEIGHT: f32 = 20.0;

fn assert_button_bounds(bounds: Bounds<Pixels>, expected_origin: ViewPoint) {
    assert_eq!(bounds.size, size(px(BUTTON_WIDTH), px(BUTTON_HEIGHT)));
    let origin = ViewPoint::new(bounds.origin.x.as_f32(), bounds.origin.y.as_f32());
    assert!(
        origin.distance_to(expected_origin) <= 1.0,
        "expected button at {expected_origin:?}, got {origin:?}"
    );
}

fn click_canvas_button(visual: &mut VisualTestContext, origin: ViewPoint) -> Point<Pixels> {
    let position = point(
        px(origin.x + BUTTON_WIDTH * 0.5),
        px(origin.y + BUTTON_HEIGHT * 0.5),
    );
    visual.simulate_mouse_down(position, MouseButton::Left, Modifiers::none());
    assert!(
        visual.update(|window, _| window.captured_pointer().is_none()),
        "pressing the button started a canvas gesture"
    );
    visual.simulate_mouse_up(position, MouseButton::Left, Modifiers::none());
    position
}

fn canvas_wheel(position: Point<Pixels>, delta_y: f32) -> ScrollEvent {
    ScrollEvent {
        position,
        delta: ScrollDelta::Pixels(point(px(0.0), px(delta_y))),
        modifiers: Modifiers::none(),
        touch_phase: TouchPhase::Moved,
        ..Default::default()
    }
}

#[open_gpui::test]
fn custom_edge_label_uses_resolved_midpoint_and_isolates_clicks(cx: &mut TestAppContext) {
    let mut graph = Graph::new();
    let (_, _, output) = spawn_demo_node(&mut graph, "Source", CanvasPoint::new(40.0, 140.0));
    let (_, input, _) = spawn_demo_node(&mut graph, "Target", CanvasPoint::new(560.0, 140.0));
    let edge = graph.add_edge(
        Edge::new(output, input)
            .with_label("Flow")
            .with_route(jellyflow::EdgeRoute::smooth_step()),
    );
    let (_, _, other_out) = spawn_demo_node(&mut graph, "Source 2", CanvasPoint::new(40.0, 400.0));
    let (_, other_in, _) = spawn_demo_node(&mut graph, "Target 2", CanvasPoint::new(560.0, 400.0));
    graph.add_edge(Edge::new(other_out, other_in).with_label("Other Flow"));
    let store = cx.new(|_| GraphStore::new(graph));
    let renders = Rc::new(RefCell::new(Vec::new()));
    let clicks = Rc::new(RefCell::new(Vec::new()));
    let label_renders = Rc::clone(&renders);
    let label_clicks = Rc::clone(&clicks);
    let snap = CanvasSize::new(16.0, 16.0);
    let label_height = 34.0;
    let source = store.clone();
    let win = cx.open_window(size(px(1000.0), px(700.0)), |_, cx| {
        GraphCanvas::new(source, demo_registry(false), cx)
            .with_input_preset(InputPreset::Mouse)
            .with_edge_label_renderer(move |ctx: EdgeLabelContext<DemoStore>, window, cx| {
                let canvas = ctx.canvas.upgrade().expect("label has a live canvas");
                assert_eq!(canvas.read(cx).source(), &ctx.source);
                assert_eq!(canvas.read(cx).viewport().zoom, ctx.zoom);
                let state = window.use_state(cx, |_, _| ctx.edge);
                assert_eq!(
                    *state.read(cx),
                    ctx.edge,
                    "each label has its own element state"
                );
                let weak = ctx.canvas.clone();
                label_renders.borrow_mut().push(ctx);
                let clicks = Rc::clone(&label_clicks);
                Some(
                    div()
                        .id("test-edge-label-button")
                        .w(px(BUTTON_WIDTH))
                        .h(px(label_height))
                        .child("Flow")
                        .on_click(move |event, _, cx| {
                            weak.update(cx, |canvas, cx| canvas.set_grid_snap(Some(snap), cx))
                                .expect("label click can update the canvas");
                            clicks.borrow_mut().push(event.hitbox().displayed_bounds());
                        })
                        .into_any_element(),
                )
            })
    });
    let mut visual = active_window(win.into(), cx);
    settle_scheduled_frames(&mut visual);
    let canvas = win.entity(&visual).unwrap();
    let midpoint = visual.update(|_, cx| {
        let canvas = canvas.read(cx);
        let anchor = canvas.with_view(|view| view.edge_route(edge).unwrap().path.label.point);
        canvas.viewport().screen_point_for_canvas(anchor).unwrap()
    });

    for (index, (selected, offset)) in [(false, 10.0), (true, 12.0 + label_height)]
        .into_iter()
        .enumerate()
    {
        if selected {
            // The edge is pickable just to the left of the label's hitbox.
            visual.simulate_click(
                point(px(midpoint.x - 6.0), px(midpoint.y)),
                Modifiers::none(),
            );
            settle_scheduled_frames(&mut visual);
        }
        let selection = visual.update(|_, cx| canvas.read(cx).selection());
        assert!(selection.nodes.is_empty());
        assert_eq!(selection.edges.len(), usize::from(selected));
        assert_eq!(selection.edges.contains(&edge), selected);
        {
            let renders = renders.borrow();
            let ctx = renders.iter().rev().find(|ctx| ctx.edge == edge).unwrap();
            assert_eq!((ctx.edge, ctx.label.as_deref()), (edge, Some("Flow")));
            assert_eq!((ctx.selected, ctx.has_bend_handle), (selected, selected));
            assert!(ctx.screen_pos.distance_to(midpoint) <= 1.0);
        }

        let origin = ViewPoint::new(midpoint.x, midpoint.y - offset);
        let position = click_canvas_button(&mut visual, origin);
        assert_eq!(clicks.borrow().len(), index + 1);
        let bounds = clicks.borrow()[index];
        assert_eq!(bounds.size, size(px(BUTTON_WIDTH), px(label_height)));
        let actual = ViewPoint::new(bounds.origin.x.as_f32(), bounds.origin.y.as_f32());
        assert!(actual.distance_to(origin) < 1.0);
        assert_eq!(
            visual.update(|_, cx| canvas.read(cx).grid_snap()),
            Some(snap)
        );
        assert_eq!(
            visual.update(|_, cx| canvas.read(cx).selection()),
            selection
        );

        let viewport = visual.update(|_, cx| canvas.read(cx).viewport());
        visual.simulate_event(canvas_wheel(position, 60.0));
        assert_eq!(visual.update(|_, cx| canvas.read(cx).viewport()), viewport);
    }
}

#[open_gpui::test]
fn node_toolbar_tracks_selected_node_and_hides_during_gestures_and_overview(
    cx: &mut TestAppContext,
) {
    let mut graph = Graph::new();
    let (node, _, _) = spawn_demo_node(&mut graph, "Selected", CanvasPoint::new(180.0, 180.0));
    spawn_demo_node(&mut graph, "Other", CanvasPoint::new(610.0, 220.0));
    let store =
        cx.new(|_| GraphStore::new(graph).with_policy(GraphPolicy::default().with_resizable(true)));
    let renders = Rc::new(RefCell::new(Vec::new()));
    let clicks = Rc::new(RefCell::new(Vec::new()));
    let toolbar_renders = Rc::clone(&renders);
    let toolbar_clicks = Rc::clone(&clicks);
    let source = store.clone();
    let gap = 12.0;
    let win = cx.open_window(size(px(1000.0), px(700.0)), |_, cx| {
        GraphCanvas::new(source, demo_registry(false), cx)
            .with_input_preset(InputPreset::Mouse)
            .with_overview_zoom_threshold(Some(0.6))
            .with_node_toolbar(
                ToolbarPlacement::Top,
                gap,
                move |ctx: NodeToolbarContext<DemoStore>, _, cx| {
                    let canvas = ctx.canvas.upgrade().expect("toolbar has a live canvas");
                    assert_eq!(canvas.read(cx).source(), &ctx.source);
                    assert!(canvas.read(cx).is_node_selected(ctx.node));
                    toolbar_renders.borrow_mut().push(ctx);
                    let clicks = Rc::clone(&toolbar_clicks);
                    Some(
                        div()
                            .id("test-node-toolbar-button")
                            .w(px(BUTTON_WIDTH))
                            .h(px(BUTTON_HEIGHT))
                            .child("Edit")
                            .on_click(move |event, _, _| {
                                clicks.borrow_mut().push(event.hitbox().displayed_bounds());
                            })
                            .into_any_element(),
                    )
                },
            )
    });
    let mut visual = active_window(win.into(), cx);
    settle_scheduled_frames(&mut visual);
    let canvas = win.entity(&visual).unwrap();
    let mods = Modifiers::none();
    assert!(renders.borrow().is_empty(), "toolbar requires a selection");

    let screen_rect = |visual: &mut VisualTestContext| {
        visual.update(|_, cx| {
            let canvas = canvas.read(cx);
            let viewport = canvas.viewport();
            let rect = canvas.with_view(|v| v.node_rect(store.read(cx), node).unwrap());
            let origin = viewport.screen_point_for_canvas(rect.origin).unwrap();
            let size = ViewSize::new(
                rect.size.width * viewport.zoom,
                rect.size.height * viewport.zoom,
            );
            (ViewRect::new(origin, size), viewport)
        })
    };
    let assert_toolbar = |visual: &mut VisualTestContext, click_count| {
        let (rect, viewport) = screen_rect(visual);
        {
            let renders = renders.borrow();
            let ctx = renders
                .last()
                .expect("a single selected node has a toolbar");
            assert_eq!((ctx.node, ctx.zoom), (node, viewport.zoom));
            assert!(ctx.screen_rect.origin.distance_to(rect.origin) < 0.25);
            assert!((ctx.screen_rect.size.width - rect.size.width).abs() < 0.25);
            assert!((ctx.screen_rect.size.height - rect.size.height).abs() < 0.25);
        }
        let origin = ViewPoint::new(
            rect.origin.x + (rect.size.width - BUTTON_WIDTH) * 0.5,
            rect.origin.y - gap - BUTTON_HEIGHT,
        );
        let position = click_canvas_button(visual, origin);
        assert_eq!(clicks.borrow().len(), click_count);
        assert_button_bounds(clicks.borrow()[click_count - 1], origin);
        let selection = visual.update(|_, cx| canvas.read(cx).selection());
        assert_eq!(selection.nodes, [node].into());
        assert!(selection.edges.is_empty());
        visual.simulate_event(canvas_wheel(position, 60.0));
        assert_eq!(visual.update(|_, cx| canvas.read(cx).viewport()), viewport);
    };

    visual.simulate_click(point(px(240.0), px(192.0)), mods);
    settle_after_input(&mut visual);
    assert_toolbar(&mut visual, 1);

    let before_pan = screen_rect(&mut visual).0;
    visual.simulate_drag(
        point(px(730.0), px(480.0)),
        point(px(840.0), px(535.0)),
        MouseButton::Middle,
        mods,
    );
    settle_after_input(&mut visual);
    let after_pan = screen_rect(&mut visual).0;
    assert_ne!(after_pan.origin, before_pan.origin);
    assert_toolbar(&mut visual, 2);

    visual.update(|_, cx| canvas.update(cx, |canvas, cx| canvas.zoom_by(1.5, cx)));
    visual.run_until_parked();
    settle_after_input(&mut visual);
    let (zoomed, viewport) = screen_rect(&mut visual);
    assert_eq!(viewport.zoom, 1.5);
    assert_ne!(zoomed.origin, after_pan.origin);
    assert_toolbar(&mut visual, 3);

    let header = point(px(zoomed.origin.x + 40.0), px(zoomed.origin.y + 12.0));
    let dragged = point(header.x + px(48.0), header.y + px(36.0));
    let original_pos = visual.update(|_, cx| store.read(cx).graph().nodes[&node].pos);
    visual.simulate_mouse_down(header, MouseButton::Left, mods);
    let count = renders.borrow().len();
    visual.simulate_mouse_move(dragged, Some(MouseButton::Left), mods);
    settle_after_input(&mut visual);
    assert_eq!(
        renders.borrow().len(),
        count,
        "toolbar mounted during a node drag"
    );
    visual.simulate_mouse_up(dragged, MouseButton::Left, mods);
    settle_after_input(&mut visual);
    assert_ne!(
        visual.update(|_, cx| store.read(cx).graph().nodes[&node].pos),
        original_pos
    );
    assert_toolbar(&mut visual, 4);

    let (rect, _) = screen_rect(&mut visual);
    let handle = point(
        px(rect.origin.x + rect.size.width),
        px(rect.origin.y + rect.size.height),
    );
    let resized = point(handle.x + px(48.0), handle.y + px(36.0));
    let count = renders.borrow().len();
    visual.simulate_mouse_down(handle, MouseButton::Left, mods);
    visual.simulate_mouse_move(resized, Some(MouseButton::Left), mods);
    settle_after_input(&mut visual);
    assert_eq!(
        renders.borrow().len(),
        count,
        "toolbar mounted during a resize"
    );
    visual.simulate_mouse_up(resized, MouseButton::Left, mods);
    settle_after_input(&mut visual);
    assert!(visual.update(|_, cx| store.read(cx).graph().nodes[&node].size.is_some()));
    assert_toolbar(&mut visual, 5);

    let (rect, mut near_corner) = screen_rect(&mut visual);
    near_corner.pan.x -= (rect.origin.x + rect.size.width * 0.5) / near_corner.zoom;
    near_corner.pan.y += (4.0 - rect.origin.y) / near_corner.zoom;
    visual.update(|_, cx| canvas.update(cx, |canvas, cx| canvas.set_viewport(near_corner, cx)));
    settle_after_input(&mut visual);
    let corner_rect = screen_rect(&mut visual).0;
    let flipped = ViewPoint::new(0.0, corner_rect.origin.y + corner_rect.size.height + gap);
    click_canvas_button(&mut visual, flipped);
    assert_eq!(clicks.borrow().len(), 6);
    assert_button_bounds(clicks.borrow()[5], flipped);

    let count = renders.borrow().len();
    visual.update(|_, cx| {
        canvas.update(cx, |canvas, cx| {
            canvas.set_viewport(
                ViewportTransform::new(CanvasPoint::default(), 0.4).unwrap(),
                cx,
            );
        });
    });
    visual.run_until_parked();
    settle_after_input(&mut visual);
    assert!(visual.update(|_, cx| canvas.read(cx).is_node_selected(node)));
    assert_eq!(renders.borrow().len(), count, "toolbar mounted in overview");

    visual.update(|_, cx| {
        canvas.update(cx, |canvas, cx| {
            canvas.set_viewport(viewport, cx);
            canvas.select_all(cx);
        });
    });
    visual.run_until_parked();
    settle_after_input(&mut visual);
    assert_eq!(
        visual.update(|_, cx| canvas.read(cx).selection().nodes.len()),
        2
    );
    assert_eq!(
        renders.borrow().len(),
        count,
        "toolbar mounted for multiple nodes"
    );
}

fn advance_camera_frame(visual: &mut VisualTestContext) {
    visual
        .background_executor
        .advance_clock(Duration::from_millis(45));
    assert!(
        visual.simulate_scheduled_frame(),
        "the transition must schedule its next frame"
    );
}

#[open_gpui::test]
fn animated_fit_and_focus_progress_settle_and_yield_to_input(cx: &mut TestAppContext) {
    let mut graph = Graph::new();
    spawn_demo_node(&mut graph, "Source", CanvasPoint::new(60.0, 100.0));
    let (node, _, _) = spawn_demo_node(&mut graph, "Target", CanvasPoint::new(650.0, 290.0));
    let store = cx.new(|_| GraphStore::new(graph));
    let source = store.clone();
    let win = cx.open_window(size(px(1000.0), px(700.0)), |_, cx| {
        GraphCanvas::new(source, demo_registry(false), cx).with_input_preset(InputPreset::Mouse)
    });
    let mut visual = active_window(win.into(), cx);
    settle_scheduled_frames(&mut visual);
    let canvas = win.entity(&visual).unwrap();
    let start = ViewportTransform::new(CanvasPoint::default(), 0.55).unwrap();
    let transition = ViewportTransition::millis(120);
    let padding = InputBindings::for_preset(InputPreset::Mouse).fit_view_padding_px;
    let (fit, focus) = visual.update(|_, cx| {
        canvas.update(cx, |canvas, cx| {
            // The default camera APIs supply their final viewports before another frame.
            assert!(canvas.fit_view(false, cx));
            let fit = canvas.viewport();
            canvas.set_viewport(start, cx);
            assert!(canvas.focus_node(node, false, cx));
            (fit, canvas.viewport())
        })
    });
    assert!(start.zoom < fit.zoom);
    assert_eq!(focus.zoom, 0.85);

    let viewport =
        |visual: &mut VisualTestContext| visual.update(|_, cx| canvas.read(cx).viewport());
    let start_animation = |visual: &mut VisualTestContext, focus_node| {
        visual.update(|window, cx| {
            canvas.update(cx, |canvas, cx| {
                canvas.set_viewport(start, cx);
                let started = match focus_node {
                    Some(node) => canvas.focus_node_animated(node, padding, transition, window, cx),
                    None => canvas.fit_view_animated(false, transition, window, cx),
                };
                assert!(started);
                assert_eq!(canvas.viewport(), start);
            });
        });
    };
    for (focus_node, target) in [(None, fit), (Some(node), focus)] {
        start_animation(&mut visual, focus_node);
        let center = ViewPoint::new(500.0, 350.0);
        let target_center = target.canvas_point_at_screen(center).unwrap();
        let center_error = |viewport: ViewportTransform| {
            viewport
                .canvas_point_at_screen(center)
                .unwrap()
                .distance_to(target_center)
        };
        let mut previous = start;
        for _ in 0..2 {
            advance_camera_frame(&mut visual);
            let current = viewport(&mut visual);
            assert!(
                previous.zoom < current.zoom && current.zoom < target.zoom,
                "viewport was {current:?}"
            );
            assert!(center_error(current) < center_error(previous));
            previous = current;
        }
        advance_camera_frame(&mut visual);
        settle_scheduled_frames(&mut visual);
        assert_eq!(viewport(&mut visual), target);
        assert!(!visual.frame_scheduled());
    }

    start_animation(&mut visual, None);
    advance_camera_frame(&mut visual);
    let before_wheel = viewport(&mut visual);
    visual.simulate_event(canvas_wheel(point(px(500.0), px(350.0)), -60.0));
    let after_wheel = viewport(&mut visual);
    assert!(after_wheel.zoom < before_wheel.zoom);
    visual
        .background_executor
        .advance_clock(Duration::from_millis(180));
    settle_scheduled_frames(&mut visual);
    assert_eq!(
        viewport(&mut visual),
        after_wheel,
        "fit resumed after wheel input"
    );
    assert!(!visual.frame_scheduled());

    start_animation(&mut visual, Some(node));
    advance_camera_frame(&mut visual);
    let during_focus = viewport(&mut visual);
    let (header, before_drag) = visual.update(|_, cx| {
        let canvas = canvas.read(cx);
        let rect = canvas.with_view(|v| v.node_rect(store.read(cx), node).unwrap());
        let header = CanvasPoint::new(rect.origin.x + 60.0, rect.origin.y + 12.0);
        let screen = during_focus.screen_point_for_canvas(header).unwrap();
        (point(px(screen.x), px(screen.y)), rect.origin)
    });
    let dragged = point(header.x + px(35.0), header.y + px(30.0));
    let mods = Modifiers::none();
    visual.simulate_mouse_down(header, MouseButton::Left, mods);
    assert_eq!(
        visual.update(|window, _| window.captured_pointer().map(|capture| capture.button())),
        Some(MouseButton::Left)
    );
    visual.simulate_mouse_move(dragged, Some(MouseButton::Left), mods);
    visual
        .background_executor
        .advance_clock(Duration::from_millis(180));
    settle_scheduled_frames(&mut visual);
    assert_eq!(
        viewport(&mut visual),
        during_focus,
        "focus continued during the drag"
    );
    visual.simulate_mouse_up(dragged, MouseButton::Left, mods);
    settle_scheduled_frames(&mut visual);
    assert_ne!(
        visual.update(|_, cx| store.read(cx).graph().nodes[&node].pos),
        before_drag
    );
    assert_eq!(
        viewport(&mut visual),
        during_focus,
        "focus resumed after the drag"
    );
    assert!(!visual.frame_scheduled());
}

#[open_gpui::test]
fn tab_traverses_nodes_only_with_canvas_focus(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.init_colors();
        init_text_input(cx);
        set_app_theme_mode(cx, ThemeMode::Dark).unwrap();
    });
    let mut graph = Graph::new();
    let (first, _, _) = spawn_demo_node(&mut graph, "First", CanvasPoint::new(70.0, 100.0));
    let (second, _, _) = spawn_demo_node(&mut graph, "Second", CanvasPoint::new(400.0, 100.0));
    let (third, _, _) = spawn_demo_node(&mut graph, "Offscreen", CanvasPoint::new(1150.0, 100.0));
    let store = cx.new(|_| GraphStore::new(graph));
    let source = store.clone();
    let win = cx.open_window(size(px(1000.0), px(700.0)), |_, cx| {
        GraphCanvas::new(source, demo_registry(true), cx)
    });
    let mut visual = active_window(win.into(), cx);
    settle_scheduled_frames(&mut visual);
    let canvas = win.entity(&visual).unwrap();

    visual.simulate_click(point(px(600.0), px(600.0)), Modifiers::none());
    visual.update(|window, cx| {
        let canvas = canvas.read(cx);
        assert!(canvas.focus_handle(cx).is_focused(window));
        assert!(canvas.selection().is_empty());
        assert!(!canvas.measured_node_sizes().contains_key(&third));
    });
    let tab = |key| KeyDownEvent {
        keystroke: Keystroke::parse(key).unwrap(),
        is_held: false,
        prefer_character_input: false,
    };
    for (key, expected) in [
        ("tab", first),
        ("tab", second),
        ("shift-tab", first),
        ("shift-tab", third),
        ("tab", first),
    ] {
        let dispatch = visual.simulate_event_with_dispatch_snapshot(tab(key));
        assert!(dispatch.default_prevented() && dispatch.propagation_stopped());
        settle_after_input(&mut visual);
        visual.update(|window, cx| {
            let canvas = canvas.read(cx);
            assert!(canvas.focus_handle(cx).is_focused(window));
            assert_eq!(canvas.selection().nodes, [expected].into());
            assert!(canvas.measured_node_sizes().contains_key(&expected));
            let center = canvas.with_view(|v| {
                v.node_rect(store.read(cx), expected)
                    .unwrap()
                    .center()
                    .unwrap()
            });
            let screen = canvas.viewport().screen_point_for_canvas(center).unwrap();
            let size = canvas.viewport_size();
            assert!(
                (0.0..size.width).contains(&screen.x) && (0.0..size.height).contains(&screen.y)
            );
        });
    }

    let input = visual.update(|_, cx| {
        let canvas = canvas.read(cx);
        let rect = canvas.with_view(|v| v.node_rect(store.read(cx), first).unwrap());
        let input = CanvasPoint::new(
            rect.origin.x + rect.size.width * 0.5,
            rect.origin.y + rect.size.height - 20.0,
        );
        let screen = canvas.viewport().screen_point_for_canvas(input).unwrap();
        point(px(screen.x), px(screen.y))
    });
    visual.simulate_click(input, Modifiers::none());
    let (input_focus, selection, viewport) = visual.update(|window, cx| {
        let canvas = canvas.read(cx);
        let focus = canvas.focus_handle(cx);
        assert!(focus.contains_focused(window, cx) && !focus.is_focused(window));
        (
            window.focused(cx).unwrap(),
            canvas.selection(),
            canvas.viewport(),
        )
    });
    for key in ["tab", "shift-tab"] {
        let dispatch = visual.simulate_event_with_dispatch_snapshot(tab(key));
        assert!(dispatch.propagated() && !dispatch.default_prevented());
        visual.update(|window, cx| {
            let canvas = canvas.read(cx);
            assert!(input_focus.is_focused(window));
            assert_eq!(canvas.selection(), selection);
            assert_eq!(canvas.viewport(), viewport);
        });
    }
}

#[open_gpui::test]
fn default_transition_animates_existing_camera_commands_after_opt_in(cx: &mut TestAppContext) {
    let mut graph = Graph::new();
    spawn_demo_node(&mut graph, "Target", CanvasPoint::new(140.0, 180.0));
    let store = cx.new(|_| GraphStore::new(graph));
    let win = cx.open_window(size(px(800.0), px(600.0)), move |_, cx| {
        GraphCanvas::new(store, demo_registry(false), cx)
            .with_default_transition(Some(ViewportTransition::FAST))
    });
    let mut visual = active_window(win.into(), cx);
    settle_scheduled_frames(&mut visual);
    let canvas = win.entity(&visual).unwrap();
    let (start, target) = visual.update(|window, cx| {
        canvas.update(cx, |canvas, cx| {
            let start = canvas.viewport();
            assert!(canvas.fit_view_animated(false, ViewportTransition::INSTANT, window, cx));
            let target = canvas.viewport();
            canvas.set_viewport(start, cx);
            assert!(canvas.fit_view(false, cx));
            assert_eq!(canvas.viewport(), start);
            (start, target)
        })
    });
    visual.run_until_parked();
    advance_camera_frame(&mut visual);
    let first = visual.update(|_, cx| canvas.read(cx).viewport());
    assert!(first.zoom > start.zoom && first.zoom < target.zoom);
    for _ in 0..4 {
        if !visual.frame_scheduled() {
            break;
        }
        advance_camera_frame(&mut visual);
    }
    settle_scheduled_frames(&mut visual);
    assert_eq!(visual.update(|_, cx| canvas.read(cx).viewport()), target);
    assert!(!visual.frame_scheduled());
}

#[open_gpui::test]
fn camera_transition_survives_external_focus_and_native_cancellation(cx: &mut TestAppContext) {
    struct Host {
        canvas: open_gpui::Entity<GraphCanvas<DemoStore>>,
        button_focus: open_gpui::FocusHandle,
        keys: Rc<RefCell<Vec<String>>>,
    }

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let canvas = self.canvas.clone();
            let keys = Rc::clone(&self.keys);
            div()
                .size_full()
                .flex()
                .flex_col()
                .on_key_down(move |event, _, _| keys.borrow_mut().push(event.keystroke.key.clone()))
                .child(
                    div()
                        .h(px(40.0))
                        .flex_none()
                        .id("fit-button")
                        .track_focus(&self.button_focus)
                        .on_click(move |_, window, cx| {
                            canvas.update(cx, |canvas, cx| {
                                assert!(canvas.fit_view_animated(
                                    false,
                                    ViewportTransition::FAST,
                                    window,
                                    cx
                                ));
                            });
                        })
                        .child("Fit"),
                )
                .child(div().flex_1().min_h_0().child(self.canvas.clone()))
        }
    }

    let mut graph = Graph::new();
    spawn_demo_node(&mut graph, "Target", CanvasPoint::new(150.0, 170.0));
    let store = cx.new(|_| GraphStore::new(graph));
    let canvas = cx.new(|cx| GraphCanvas::new(store, demo_registry(false), cx));
    let keys = Rc::new(RefCell::new(Vec::new()));
    let window_canvas = canvas.clone();
    let window_keys = Rc::clone(&keys);
    let win = cx.open_window(size(px(800.0), px(600.0)), |window, cx| {
        cx.focus_view(&window_canvas, window);
        Host {
            canvas: window_canvas,
            button_focus: cx.focus_handle(),
            keys: window_keys,
        }
    });
    let mut visual = active_window(win.into(), cx);
    let host = win.entity(&visual).unwrap();
    settle_scheduled_frames(&mut visual);

    visual.simulate_keystrokes("secondary-shift-y secondary-shift-c secondary-shift-v secondary-shift-d secondary-shift-0 secondary-shift-- space");
    assert_eq!(&*keys.borrow(), &["y", "c", "v", "d", "0", "-"]);
    let start = ViewportTransform::default();
    let target = visual.update(|_, cx| {
        canvas.update(cx, |canvas, cx| {
            assert!(canvas.fit_view(false, cx));
            let target = canvas.viewport();
            canvas.set_viewport(start, cx);
            target
        })
    });
    visual.simulate_click(point(px(20.0), px(20.0)), Modifiers::none());
    assert!(visual.update(|window, cx| host.read(cx).button_focus.is_focused(window)));
    advance_camera_frame(&mut visual);
    let first = visual.update(|_, cx| canvas.read(cx).viewport());
    assert_ne!(first, start);
    assert_ne!(first, target);
    visual.simulate_event(PointerCancelEvent {
        reason: PointerCancelReason::PlatformCaptureLost,
    });
    advance_camera_frame(&mut visual);
    let second = visual.update(|_, cx| canvas.read(cx).viewport());
    assert_ne!(second, first);
    visual.deactivate_window();
    let _ = visual.update(|window, _| window.activate_window());
    settle_after_input(&mut visual);
    assert_eq!(visual.update(|_, cx| canvas.read(cx).viewport()), target);
    assert!(!visual.frame_scheduled());
}

#[open_gpui::test]
fn zoom_steps_accumulate_and_restarted_transitions_use_a_fresh_clock(cx: &mut TestAppContext) {
    let store = cx.new(|_| DemoStore::default());
    let transition = ViewportTransition::millis(160);
    let win = cx.open_window(size(px(800.0), px(600.0)), |_, cx| {
        GraphCanvas::new(store, demo_registry(false), cx).with_default_transition(Some(transition))
    });
    let mut visual = active_window(win.into(), cx);
    settle_scheduled_frames(&mut visual);
    let canvas = win.entity(&visual).unwrap();
    visual.update(|window, cx| {
        canvas.update(cx, |canvas, cx| {
            canvas.zoom_by_animated(1.3, transition, window, cx)
        });
    });
    visual
        .background_executor
        .advance_clock(Duration::from_millis(145));
    visual.update(|window, cx| {
        canvas.update(cx, |canvas, cx| {
            let start = ViewportTransform::default();
            canvas.set_viewport(start, cx);
            canvas.zoom_by_animated(1.2, transition, window, cx);
            canvas.zoom_by(1.2, cx);
            assert_eq!(canvas.viewport(), start);
        });
    });
    advance_camera_frame(&mut visual);
    let target = 1.2 * 1.2;
    let first = visual.update(|_, cx| canvas.read(cx).viewport().zoom);
    assert!(first > 1.0 && first < target);
    settle_after_input(&mut visual);
    let final_zoom = visual.update(|_, cx| canvas.read(cx).viewport().zoom);
    assert_eq!(final_zoom, target);
    assert!(!visual.frame_scheduled());
}

#[open_gpui::test]
fn invalid_focus_targets_preserve_selection_and_camera(cx: &mut TestAppContext) {
    let mut graph = Graph::new();
    let (visible, _, _) = spawn_demo_node(&mut graph, "Visible", CanvasPoint::new(100.0, 100.0));
    let (hidden, _, _) = spawn_demo_node(&mut graph, "Hidden", CanvasPoint::new(800.0, 600.0));
    graph.nodes.get_mut(&hidden).unwrap().hidden = true;
    let store = cx.new(|_| GraphStore::new(graph));
    let win = cx.open_window(size(px(800.0), px(600.0)), |_, cx| {
        GraphCanvas::new(store, demo_registry(false), cx)
    });
    let mut visual = active_window(win.into(), cx);
    let canvas = win.entity(&visual).unwrap();
    visual.update(|window, cx| {
        canvas.update(cx, |canvas, cx| {
            assert!(canvas.focus_node(visible, true, cx));
            let before = canvas.viewport();
            let invalid = [hidden, NodeId::new()];
            for node in invalid {
                assert!(!canvas.focus_node(node, true, cx));
                assert!(!canvas.focus_node_animated(
                    node,
                    48.0,
                    ViewportTransition::FAST,
                    window,
                    cx
                ));
            }
            assert!(!canvas.focus_nodes(&invalid, true, cx));
            assert!(!canvas.focus_nodes_animated(
                &invalid,
                true,
                48.0,
                ViewportTransition::FAST,
                window,
                cx
            ));
            assert_eq!(canvas.selection().nodes, [visible].into());
            assert_eq!(canvas.viewport(), before);
        });
    });
    settle_scheduled_frames(&mut visual);
    assert!(!visual.frame_scheduled());
}

#[open_gpui::test]
fn background_hud_and_connection_style_slots_receive_live_canvas_state(cx: &mut TestAppContext) {
    let mut graph = Graph::new();
    let (_, _, out) = spawn_demo_node(&mut graph, "Source", CanvasPoint::new(40.0, 140.0));
    let (_, input, _) = spawn_demo_node(&mut graph, "Target", CanvasPoint::new(560.0, 140.0));
    let store = cx.new(|_| GraphStore::new(graph));
    let source = store.clone();
    let backgrounds = Rc::new(RefCell::new(Vec::new()));
    let previews = Rc::new(RefCell::new(Vec::new()));
    let hud_clicks = Rc::new(RefCell::new(Vec::new()));
    let record_background = Rc::clone(&backgrounds);
    let record_preview = Rc::clone(&previews);
    let record_hud = Rc::clone(&hud_clicks);
    let win = cx.open_window(size(px(900.0), px(600.0)), |_, cx| {
        GraphCanvas::new(source, demo_registry(false), cx)
            .with_background_renderer(move |context, _, cx| {
                let canvas = context.canvas.upgrade().unwrap();
                assert_eq!(canvas.read(cx).source(), &context.source);
                record_background.borrow_mut().push(context.viewport);
                Some(
                    div()
                        .size_full()
                        .bg(context.theme.node_header_bg)
                        .into_any_element(),
                )
            })
            .with_hud_overlay(HudCorner::BottomRight, 16.0, move |context, _, cx| {
                assert_eq!(context.viewport_size, ViewSize::new(900.0, 600.0));
                assert!(
                    context
                        .canvas
                        .upgrade()
                        .is_some_and(|canvas| canvas.read(cx).source() == &context.source)
                );
                let clicks = Rc::clone(&record_hud);
                Some(
                    div()
                        .id("test-hud")
                        .w(px(BUTTON_WIDTH))
                        .h(px(BUTTON_HEIGHT))
                        .on_click(move |event, _, _| {
                            clicks.borrow_mut().push(event.hitbox().displayed_bounds())
                        })
                        .into_any_element(),
                )
            })
            .with_connection_style(move |preview, theme| {
                record_preview.borrow_mut().push((
                    preview.from_port,
                    preview.target_port,
                    preview.valid,
                ));
                EdgeVisualStyle::solid(theme.edge_hover, 3.0)
            })
    });
    let mut visual = active_window(win.into(), cx);
    settle_scheduled_frames(&mut visual);
    let canvas = win.entity(&visual).unwrap();
    let viewport = ViewportTransform::new(CanvasPoint::new(10.0, 20.0), 1.1).unwrap();
    visual.update(|_, cx| canvas.update(cx, |canvas, cx| canvas.set_viewport(viewport, cx)));
    settle_after_input(&mut visual);
    assert_eq!(backgrounds.borrow().last(), Some(&viewport));
    let hud = ViewPoint::new(900.0 - 16.0 - BUTTON_WIDTH, 600.0 - 16.0 - BUTTON_HEIGHT);
    let hud_click = click_canvas_button(&mut visual, hud);
    assert_button_bounds(hud_clicks.borrow()[0], hud);
    visual.simulate_event(canvas_wheel(hud_click, 60.0));
    assert_eq!(visual.update(|_, cx| canvas.read(cx).viewport()), viewport);

    let [from, to] = visual.update(|_, cx| {
        canvas.read(cx).with_view(|view| {
            [out, input].map(|port| {
                let center = view.port_geometry(port).unwrap().bounds.center().unwrap();
                let screen = view.viewport.screen_point_for_canvas(center).unwrap();
                point(px(screen.x), px(screen.y))
            })
        })
    });
    visual.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
    settle_scheduled_frames(&mut visual);
    assert_eq!(
        previews.borrow().last(),
        Some(&(out, Some(input), Some(true)))
    );
    visual.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    settle_after_input(&mut visual);
    assert_eq!(visual.update(|_, cx| store.read(cx).graph().edges.len()), 1);
    assert!(!visual.frame_scheduled());
}
