use open_gpui::{EntityId, VisualTestContext};

use super::*;

const NATIVE_CONTROL_SELECTOR: &str = "jellyflow-test-overlay-admission-control";

#[derive(Default)]
struct NativeControlObservations {
    capture: Cell<u32>,
    bubble: Cell<u32>,
    renders: Cell<u32>,
    identity: Cell<Option<EntityId>>,
}

struct NativeControlNode {
    content: Entity<InteractiveRoutedNode>,
    node: NodeId,
    observed: Rc<NativeControlObservations>,
}

impl Render for NativeControlNode {
    fn render(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl open_gpui::IntoElement {
        let control = (self.node == NodeId::from_u128(10)).then(|| {
            let state = window.use_keyed_state("native-control-state", cx, |_, _| ());
            self.observed.identity.set(Some(state.entity_id()));
            self.observed.renders.set(self.observed.renders.get() + 1);
            let capture = Rc::clone(&self.observed);
            let bubble = Rc::clone(&self.observed);
            div()
                .id("native-control")
                .debug_selector(|| NATIVE_CONTROL_SELECTOR.to_owned())
                .absolute()
                .left(px(16.0))
                .top(px(8.0))
                .w(px(80.0))
                .h(px(24.0))
                .capture_any_mouse_down(move |_, _, _| {
                    capture.capture.set(capture.capture.get() + 1);
                })
                .on_mouse_down(MouseButton::Left, move |_, _, _| {
                    bubble.bubble.set(bubble.bubble.get() + 1);
                })
        });
        let selector = test_node_selector(self.node);
        div()
            .debug_selector(move || selector.clone())
            .relative()
            .size_full()
            .child(self.content.clone())
            .children(control)
    }
}

fn mount_native_control_scene(
    cx: &mut open_gpui::TestAppContext,
    observed: Rc<NativeControlObservations>,
) -> (
    GraphRuntime,
    Entity<OpenGpuiSceneHost>,
    &mut VisualTestContext,
) {
    let runtime = GraphRuntime::builder(catalog())
        .build(unconnected_graph())
        .expect("valid admission graph");
    let view = runtime
        .attach_view(ViewSessionOptions::default())
        .expect("attach admission view");
    let mut registry = OpenGpuiNodeRegistry::builder();
    register_test_renderer(&mut registry, move |binding, _, cx| {
        let node = binding.read(cx).authoring().unwrap().node_id();
        let content = cx.new(|_| InteractiveRoutedNode {
            binding,
            events: Rc::new(Cell::new(0)),
        });
        cx.new(|_| NativeControlNode {
            content,
            node,
            observed: Rc::clone(&observed),
        })
    });
    let captured = Rc::new(RefCell::new(None));
    let scene_host = Rc::clone(&captured);
    let (_, cx) = cx.add_window_view(move |_, cx| {
        let host = cx.new(|_| {
            OpenGpuiSceneHost::new(
                view,
                registry.seal(&catalog()).expect("valid admission registry"),
                viewport(),
            )
            .expect("valid admission host")
        });
        *scene_host.borrow_mut() = Some(host.clone());
        InteractiveScene { host }
    });
    let host = captured.borrow().clone().expect("mounted admission host");
    (runtime, host, cx)
}

fn acquire_source_activity(
    host: &Entity<OpenGpuiSceneHost>,
    cx: &mut VisualTestContext,
    kind: OpenGpuiActivityKind,
) -> OpenGpuiActivityLease {
    cx.update_entity(host, |host, cx| {
        let lease = host
            .retained_nodes
            .active_in_order()
            .find(|(instance, _)| instance.node() == NodeId::from_u128(10))
            .expect("mounted source node")
            .1
            .activity
            .acquire(kind)
            .expect("source activity lease");
        cx.notify();
        lease
    })
}

fn scroll_graph(cx: &mut VisualTestContext) {
    cx.simulate_event(ScrollEvent {
        position: point(px(700.0), px(500.0)),
        delta: ScrollDelta::Lines(point(0.0, 1.0)),
        modifiers: Default::default(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
    });
}

#[open_gpui::test]
fn node_overlay_preserves_native_mouse_phases_and_blocks_new_graph_input_until_close(
    cx: &mut open_gpui::TestAppContext,
) {
    let observed = Rc::new(NativeControlObservations::default());
    let (runtime, host, cx) = mount_native_control_scene(cx, Rc::clone(&observed));
    draw(cx);
    cx.update_entity(&host, |host, cx| {
        set_selection_by_id(&host.view, [NodeId::from_u128(10)], []).unwrap();
        cx.notify();
    });
    draw(cx);
    let root_focus = cx.update(|window, cx| {
        let focus = host.read(cx).interaction_owner.focus_handle().unwrap();
        window.focus(&focus, cx);
        focus
    });
    let graph = runtime.snapshot().unwrap();
    let history = runtime.history_state().unwrap();
    let (selection, viewport) = cx.read_entity(&host, |host, _| {
        (
            host.view.selection().unwrap(),
            host.view.viewport_transform().unwrap(),
        )
    });
    let overlay = acquire_source_activity(&host, cx, OpenGpuiActivityKind::Overlay);
    draw(cx);
    cx.read_entity(&host, |host, _| {
        assert!(
            host.interaction_owner
                .native_capability()
                .graph_input_blocked()
        );
    });

    let control = cx.debug_bounds(NATIVE_CONTROL_SELECTOR).unwrap();
    cx.simulate_mouse_down(control.center(), MouseButton::Left, Default::default());
    cx.simulate_mouse_up(control.center(), MouseButton::Left, Default::default());
    assert_eq!(observed.capture.get(), 1);
    assert_eq!(observed.bubble.get(), 1);

    let node = cx
        .debug_bounds(&test_node_selector(NodeId::from_u128(11)))
        .unwrap()
        .center();
    let port = cx.debug_bounds("jellyflow-test-output-port").unwrap();
    let blank = point(px(700.0), px(500.0));
    for (position, button) in [
        (node, MouseButton::Left),
        (port.center(), MouseButton::Left),
        (blank, MouseButton::Left),
        (blank, MouseButton::Middle),
    ] {
        cx.simulate_mouse_down(position, button, Default::default());
        assert!(
            cx.update(|window, _| window.captured_pointer()).is_none(),
            "an overlay must refuse new graph capture at {position:?}",
        );
        let end = point(position.x + px(24.0), position.y + px(16.0));
        cx.simulate_mouse_move(end, Some(button), Default::default());
        cx.simulate_mouse_up(end, button, Default::default());
    }
    scroll_graph(cx);
    cx.simulate_event(PinchEvent {
        position: blank,
        delta: 0.2,
        modifiers: Default::default(),
        phase: TouchPhase::Moved,
    });
    for key in ["right", "delete", "f"] {
        simulate_key_press(cx, key);
    }
    let port_activation = cx.read_entity(&host, |host, _| {
        OpenGpuiPortEvent::Activation(OpenGpuiPortActivationEvent::new(
            current_port_drag_owner(host, NodeId::from_u128(10), PortId::from_u128(20)),
            OpenGpuiPortActivationSource::Keyboard,
        ))
    });
    cx.update(|window, cx| {
        host.update(cx, |host, cx| {
            let target = host
                .view
                .node_lifetime_key(NodeId::from_u128(11))
                .unwrap()
                .unwrap();
            assert!(!host.activate_node_action(
                target,
                jellyflow_runtime::interaction::SelectionMode::Replace,
                window,
                cx,
            ));
            host.handle_port_event(port_activation, window, cx);
        });
    });
    draw(cx);

    assert!(graph.ptr_eq(&runtime.snapshot().unwrap()));
    assert_eq!(runtime.history_state().unwrap(), history);
    cx.read_entity(&host, |host, _| {
        assert_eq!(host.view.selection().unwrap(), selection);
        assert_eq!(host.view.viewport_transform().unwrap(), viewport);
        assert_eq!(
            host.interaction_presentation().phase(),
            CanvasInteractionPhase::Idle
        );
        assert!(host.active_port_drag().is_none());
        assert!(!host.active_scene_gesture());
    });
    cx.update(|window, cx| {
        assert!(window.captured_pointer().is_none());
        assert_eq!(window.focused(cx), Some(root_focus));
    });

    drop(overlay);
    cx.update_entity(&host, |_, cx| cx.notify());
    draw(cx);
    cx.read_entity(&host, |host, _| {
        assert!(
            !host
                .interaction_owner
                .native_capability()
                .graph_input_blocked()
        );
    });
    cx.simulate_mouse_down(node, MouseButton::Left, Default::default());
    cx.simulate_mouse_up(node, MouseButton::Left, Default::default());
    scroll_graph(cx);
    draw(cx);
    cx.read_entity(&host, |host, _| {
        assert_ne!(host.view.selection().unwrap(), selection);
        assert_ne!(host.view.viewport_transform().unwrap(), viewport);
    });
    let port = cx.debug_bounds("jellyflow-test-output-port").unwrap();
    cx.simulate_mouse_down(port.center(), MouseButton::Left, Default::default());
    assert!(cx.update(|window, _| window.captured_pointer()).is_some());
    cx.read_entity(&host, |host, _| assert!(host.active_port_drag().is_some()));
    simulate_key_press(cx, "escape");
    cx.simulate_mouse_up(port.center(), MouseButton::Left, Default::default());
    draw(cx);
    assert!(graph.ptr_eq(&runtime.snapshot().unwrap()));
    assert_eq!(runtime.history_state().unwrap(), history);
}

#[open_gpui::test]
fn focus_pinned_native_surface_keeps_keyed_state_and_allows_graph_pan(
    cx: &mut open_gpui::TestAppContext,
) {
    let observed = Rc::new(NativeControlObservations::default());
    let (runtime, host, cx) = mount_native_control_scene(cx, Rc::clone(&observed));
    draw(cx);
    let graph = runtime.snapshot().unwrap();
    let history = runtime.history_state().unwrap();
    let identity = observed.identity.get().expect("native keyed state");
    let renders = observed.renders.get();
    let control_size = cx.debug_bounds(NATIVE_CONTROL_SELECTOR).unwrap().size;
    let focus = acquire_source_activity(&host, cx, OpenGpuiActivityKind::Focus);
    cx.update_entity(&host, |host, cx| {
        host.view
            .set_viewport(ViewportTransform::new(CanvasPoint::default(), 0.5).unwrap())
            .unwrap();
        cx.notify();
    });
    cx.update(|window, _| window.refresh());
    draw(cx);

    assert!(observed.renders.get() > renders);
    assert_eq!(observed.identity.get(), Some(identity));
    assert_eq!(
        cx.debug_bounds(NATIVE_CONTROL_SELECTOR).unwrap().size,
        control_size
    );
    let before_pan = cx.read_entity(&host, |host, _| {
        let mounted = host
            .retained_nodes
            .active_in_order()
            .find(|(instance, _)| instance.node() == NodeId::from_u128(10))
            .unwrap()
            .1;
        assert!(mounted.has_pinned_detail_surface());
        assert!(
            !host
                .interaction_owner
                .native_capability()
                .graph_input_blocked()
        );
        host.view.viewport_transform().unwrap()
    });
    let start = point(px(700.0), px(500.0));
    let end = point(px(740.0), px(530.0));
    cx.simulate_mouse_down(start, MouseButton::Middle, Default::default());
    assert!(cx.update(|window, _| window.captured_pointer()).is_some());
    cx.simulate_mouse_move(end, Some(MouseButton::Middle), Default::default());
    cx.simulate_mouse_up(end, MouseButton::Middle, Default::default());
    cx.update(|window, _| window.refresh());
    draw(cx);

    cx.read_entity(&host, |host, _| {
        let after_pan = host.view.viewport_transform().unwrap();
        assert_ne!(after_pan.pan, before_pan.pan);
        assert_eq!(after_pan.zoom, before_pan.zoom);
        assert!(!host.active_scene_gesture());
    });
    assert_eq!(observed.identity.get(), Some(identity));
    assert!(cx.update(|window, _| window.captured_pointer()).is_none());
    cx.update_entity(&host, |host, cx| {
        host.view
            .set_viewport(ViewportTransform::new(CanvasPoint::default(), 1.0).unwrap())
            .unwrap();
        cx.notify();
    });
    cx.update(|window, _| window.refresh());
    draw(cx);
    assert_eq!(observed.identity.get(), Some(identity));
    assert!(graph.ptr_eq(&runtime.snapshot().unwrap()));
    assert_eq!(runtime.history_state().unwrap(), history);
    drop(focus);
    cx.update_entity(&host, |_, cx| cx.notify());
    draw(cx);
}
