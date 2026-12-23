use gpui::{
    AppContext as _, Entity, Modifiers, MouseButton, ParentElement as _, Styled as _,
    TestAppContext, div, hsla, point, px,
};
use jellyflow::{
    CanvasPoint, EdgeAnchor, Graph, GraphStore, HandlePosition, Node, NodeSizing, Port,
    PortDirection,
};
use jellyflow_gpui::{
    FlowCanvas, FlowCanvasEvent, node_hover_chrome_renderer, node_renderer,
    selection_overlay_renderer,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::support::mount_canvas;

#[gpui::test]
fn hover_and_selection_chrome_clear_the_top_connect_hit_area(cx: &mut TestAppContext) {
    let mut graph: Graph = Graph::new();
    let node = graph.add_node(
        Node::new("card", CanvasPoint::new(200., 160.), ())
            .with_sizing(NodeSizing::fixed(160., 80.)),
    );
    let store = cx.new(|_| GraphStore::new(graph));
    let hover = hsla(0.6, 0.8, 0.45, 1.);
    let selection = hsla(0.4, 0.7, 0.35, 1.);
    let (_, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new(
            "top-connect",
            store,
            node_renderer(|_, _, _, _| div().size_full().bg(gpui::rgb(0x293653))),
            cx,
        )
        .with_spatial_preset()
        .with_node_connect_handle_visibility(
            jellyflow::NodeConnectHandleVisibility::HoveredOrSelected,
        )
        .with_node_hover_chrome_renderer(node_hover_chrome_renderer(move |_, _, _, _| {
            div().w(px(120.)).h(px(28.)).bg(hover)
        }))
        .with_selection_overlay_renderer(selection_overlay_renderer(move |_, _, _, _| {
            div().w(px(120.)).h(px(28.)).bg(selection)
        }))
    });
    let connection = vcx.read(|cx| canvas.read(cx).profile().connection);
    let hit = connection
        .node_connect_handle_hit_radius_px
        .max(connection.node_connect_handle_radius_px);
    let y = 160. - connection.node_connect_handle_offset_px.max(hit + 1.);
    for (color, gap) in [(hover, 4.), (selection, 8.)] {
        if color == selection {
            vcx.simulate_mouse_move(point(px(500.), px(300.)), None, Modifiers::default());
            vcx.update(|_, cx| canvas.update(cx, |c, cx| c.select_node(Some(node), cx)));
        } else {
            vcx.simulate_mouse_move(point(px(280.), px(200.)), None, Modifiers::default());
        }
        vcx.refresh().unwrap();
        vcx.update(|w, _| {
            let quads = w.painted_quads();
            let rect = quads
                .iter()
                .find(|q| q.background == gpui::solid_background(color))
                .expect("chrome painted")
                .bounds;
            let scale = w.scale_factor();
            assert!(rect.left().as_f32() < 280. * scale && rect.right().as_f32() > 280. * scale);
            assert!(rect.bottom().as_f32() <= (y - hit - gap) * scale + 0.01);
        });
    }
    vcx.simulate_mouse_down(
        point(px(280.), px(y)),
        MouseButton::Left,
        Modifiers::default(),
    );
    vcx.simulate_mouse_move(
        point(px(280.), px(60.)),
        Some(MouseButton::Left),
        Modifiers::default(),
    );
    assert!(vcx.read(|cx| {
        canvas
            .read(cx)
            .current_presentation(cx)
            .connection_preview
            .is_some()
    }));
}

#[gpui::test]
fn four_outside_handles_start_wires_from_their_own_sides(cx: &mut TestAppContext) {
    use jellyflow::{EmptyWireDropPolicy, NodeConnectAnchorMode, WireDrop};

    let mut graph: Graph = Graph::new();
    let node = graph.add_node(
        Node::new("card", CanvasPoint::new(200.0, 160.0), ())
            .with_sizing(NodeSizing::fixed(160.0, 80.0)),
    );
    let store = cx.new(|_| GraphStore::new(graph));
    let renderer = node_renderer(|_: &Entity<GraphStore>, _, _, _| div().size_full());
    let (_, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        let mut canvas = FlowCanvas::new("four-handles", store, renderer, cx).with_spatial_preset();
        let mut profile = canvas.profile();
        profile.connection.node_connect_handle_visibility =
            jellyflow::NodeConnectHandleVisibility::HoveredOrSelected;
        profile.connection.empty_wire_drop = EmptyWireDropPolicy::EmitWireDrop;
        profile.connection.node_connect_anchor_mode = NodeConnectAnchorMode::PinHandleSide;
        canvas = canvas.with_profile(profile);
        canvas.select_node(Some(node), cx);
        canvas
    });
    let wires = Rc::new(RefCell::new(Vec::<WireDrop>::new()));
    let offset = vcx.update(|_, cx| {
        cx.subscribe(&canvas, {
            let wires = wires.clone();
            move |_, event, _| {
                if let FlowCanvasEvent::WireDropped(wire) = event {
                    wires.borrow_mut().push(*wire);
                }
            }
        })
        .detach();
        let connection = canvas.read(cx).profile().connection;
        connection
            .node_connect_handle_offset_px
            .max(connection.node_connect_handle_hit_radius_px + 1.0)
    });
    let end = gpui::point(px(550.0), px(340.0));
    for (side, x, y) in [
        (HandlePosition::Top, 280.0, 160.0 - offset),
        (HandlePosition::Right, 360.0 + offset, 200.0),
        (HandlePosition::Bottom, 280.0, 240.0 + offset),
        (HandlePosition::Left, 200.0 - offset, 200.0),
    ] {
        let start = gpui::point(px(x), px(y));
        vcx.simulate_mouse_down(start, gpui::MouseButton::Left, Modifiers::default());
        vcx.simulate_mouse_move(end, Some(gpui::MouseButton::Left), Modifiers::default());
        vcx.simulate_mouse_up(end, gpui::MouseButton::Left, Modifiers::default());
        vcx.refresh().unwrap();
        let wire = wires
            .borrow_mut()
            .pop()
            .expect("outside handle must emit a wire drop");
        assert_eq!(wire.from.node, node);
        assert_eq!(wire.from.anchor, EdgeAnchor::side(side));
    }
}

#[gpui::test]
fn port_compatibility_context_highlights_valid_and_dims_invalid_ports_during_connect(
    cx: &mut TestAppContext,
) {
    let mut graph = Graph::<String, (), &'static str>::new();
    let src_node = graph.add_node(
        Node::new("node", CanvasPoint::new(80.0, 140.0), "Source".to_owned())
            .with_sizing(NodeSizing::fixed(150.0, 80.0)),
    );
    let ok_node = graph.add_node(
        Node::new("node", CanvasPoint::new(360.0, 80.0), "FloatDst".to_owned())
            .with_sizing(NodeSizing::fixed(150.0, 80.0)),
    );
    let bad_node = graph.add_node(
        Node::new("node", CanvasPoint::new(360.0, 220.0), "TexDst".to_owned())
            .with_sizing(NodeSizing::fixed(150.0, 80.0)),
    );
    let mut p_out = Port::with_data(src_node, "out", PortDirection::Out, "float");
    p_out.side = Some(HandlePosition::Right);
    let out_port = graph.add_port(p_out);

    let mut p_ok = Port::with_data(ok_node, "in", PortDirection::In, "float");
    p_ok.side = Some(HandlePosition::Left);
    let ok_port = graph.add_port(p_ok);

    let mut p_bad = Port::with_data(bad_node, "tex", PortDirection::In, "tex2d");
    p_bad.side = Some(HandlePosition::Left);
    let bad_port = graph.add_port(p_bad);

    let store_val = GraphStore::new(graph).with_connection_validator(|g, from, to, _kind| {
        let (EdgeAnchor::Port(sp), EdgeAnchor::Port(tp)) = (from.anchor, to.anchor) else {
            return Ok(());
        };
        let s_ty = g.ports.get(&sp).map(|p| p.data);
        let t_ty = g.ports.get(&tp).map(|p| p.data);
        if s_ty == t_ty {
            Ok(())
        } else {
            Err("port type mismatch".into())
        }
    });
    let store = cx.new(|_| store_val);

    let seen_connecting = Rc::new(Cell::new(false));
    let seen_ok = Rc::new(Cell::new(None::<bool>));
    let seen_bad = Rc::new(Cell::new(None::<bool>));
    let sc = seen_connecting.clone();
    let sok = seen_ok.clone();
    let sbad = seen_bad.clone();

    let renderer = node_renderer(
        move |_src: &Entity<GraphStore<String, (), &'static str>>, ctx, _window, _cx| {
            sc.set(ctx.is_connecting());
            if ctx.id() == ok_node {
                sok.set(ctx.port_compatibility(ok_port));
            } else if ctx.id() == bad_node {
                sbad.set(ctx.port_compatibility(bad_port));
            }
            let body = div().size_full().flex().items_center().justify_end();
            if ctx.id() == src_node {
                body.child(ctx.track_port(out_port, HandlePosition::Right, div().size(px(10.0))))
            } else {
                body
            }
        },
    );

    let (_, mut vcx, _) = mount_canvas(cx, move |cx| {
        FlowCanvas::new("port-compat-canvas", store, renderer, cx).with_shader_graph_preset()
    });

    // At rest, no connection is active and compatibility queries return None.
    assert!(!seen_connecting.get());
    assert_eq!(seen_ok.get(), None);
    assert_eq!(seen_bad.get(), None);

    vcx.simulate_mouse_down(
        gpui::point(px(228.0), px(180.0)),
        gpui::MouseButton::Left,
        Modifiers::default(),
    );
    vcx.simulate_mouse_move(
        gpui::point(px(290.0), px(180.0)),
        Some(gpui::MouseButton::Left),
        Modifiers::default(),
    );
    vcx.refresh().expect("refresh during active wire drag");

    assert!(
        seen_connecting.get(),
        "is_connecting() must be true during wire drag"
    );
    assert_eq!(
        seen_ok.get(),
        Some(true),
        "compatible float input port must report Some(true)"
    );
    assert_eq!(
        seen_bad.get(),
        Some(false),
        "incompatible tex2d input port must report Some(false)"
    );
}

#[gpui::test]
fn zero_handle_programmatic_connect_and_body_modifier_work_in_gpui(cx: &mut TestAppContext) {
    use jellyflow_gpui::{NodeBodyConnectModifier, NodeConnectHandleVisibility};

    let mut graph: Graph = Graph::new();
    let a = graph.add_node(
        Node::new("a", CanvasPoint::new(100.0, 140.0), ())
            .with_sizing(NodeSizing::fixed(140.0, 80.0)),
    );
    let b = graph.add_node(
        Node::new("b", CanvasPoint::new(380.0, 140.0), ())
            .with_sizing(NodeSizing::fixed(140.0, 80.0)),
    );
    let store = cx.new(|_| GraphStore::new(graph));
    let (_, mut vcx, canvas) = mount_canvas(cx, {
        let store = store.clone();
        move |cx| {
            FlowCanvas::new(
                "zero-handle-connect",
                store,
                node_renderer(|_, _, _, _| div().size_full()),
                cx,
            )
            .with_spatial_preset()
            .with_show_node_connect_handles(false)
            .with_node_body_connect_modifier(NodeBodyConnectModifier::AltShift)
        }
    });
    assert_eq!(
        vcx.read(|cx| canvas
            .read(cx)
            .profile()
            .connection
            .node_connect_handle_visibility),
        NodeConnectHandleVisibility::NearestSideOnHover
    );

    // 1. Programmatic zero-handle connect arms, focuses canvas, and Escape cancels cleanly.
    let armed = vcx.update(|window, cx| {
        canvas.update(cx, |c, cx| c.begin_connect_from_node(a, None, window, cx))
    });
    assert!(armed);
    assert!(vcx.read(|cx| canvas.read(cx).is_connecting()));
    vcx.simulate_keystrokes("escape");
    assert!(!vcx.read(|cx| canvas.read(cx).is_connecting()));

    // 2. Programmatic connect -> move to target card -> click connects a -> b.
    let armed = vcx.update(|window, cx| {
        canvas.update(cx, |c, cx| c.begin_connect_from_node(a, None, window, cx))
    });
    assert!(armed);
    let target = point(px(450.0), px(180.0));
    vcx.simulate_mouse_move(target, None, Modifiers::default());
    vcx.simulate_mouse_down(target, MouseButton::Left, Modifiers::default());
    vcx.simulate_mouse_up(target, MouseButton::Left, Modifiers::default());
    vcx.refresh().unwrap();
    assert!(!vcx.read(|cx| canvas.read(cx).is_connecting()));
    vcx.read(|cx| {
        let edges = &store.read(cx).graph().edges;
        assert_eq!(edges.len(), 1);
        let edge = edges.values().next().unwrap();
        assert_eq!((edge.source, edge.target), (a, b));
    });

    // 3. Alt+Shift drag from b body back to a body connects directly with zero handles.
    let alt_shift = Modifiers {
        alt: true,
        shift: true,
        ..Modifiers::default()
    };
    let start_b = point(px(450.0), px(180.0));
    let end_a = point(px(170.0), px(180.0));
    vcx.simulate_mouse_move(start_b, None, alt_shift);
    vcx.simulate_mouse_down(start_b, MouseButton::Left, alt_shift);
    vcx.simulate_mouse_move(end_a, Some(MouseButton::Left), alt_shift);
    vcx.simulate_mouse_up(end_a, MouseButton::Left, alt_shift);
    vcx.refresh().unwrap();
    vcx.read(|cx| {
        assert_eq!(store.read(cx).graph().edges.len(), 2);
    });
}
