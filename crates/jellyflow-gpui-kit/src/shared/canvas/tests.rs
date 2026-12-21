use super::{FlowCanvas, FlowCanvasEvent};
use crate::backend::{
    AnyWindowHandle, AppContext as _, ClipboardItem, Entity, Focusable as _, KeyDownEvent,
    KeyUpEvent, Keystroke, Modifiers, MouseButton, Styled as _, TestAppContext, VisualTestContext,
    div, point, px, size,
};
use crate::node_renderer;
use jellyflow::{
    CanvasPoint, CanvasSize, CustomPointerEvent, CustomPointerPhase, Graph, GraphSource,
    GraphStore, InputPreset, Node, NodeSizing, PointerButton, RevealOptions, RevealTarget,
    ToolMode, ViewInsets, ViewportTransition,
};
use std::{cell::RefCell, rc::Rc, time::Duration};

mod wave23;

type Canvas = FlowCanvas<GraphStore>;

fn card(x: f32, y: f32) -> Node<()> {
    Node::new("card", CanvasPoint::new(x, y), ()).with_sizing(NodeSizing::fixed(96., 64.))
}

fn mount(graph: Graph) -> (AnyWindowHandle, VisualTestContext, Entity<Canvas>) {
    let mut app = TestAppContext::single();
    app.update(|cx| cx.set_reduce_motion(false));
    let source = app.new(|_| GraphStore::new(graph));
    let window = app.open_window(size(px(900.), px(640.)), move |_, cx| {
        FlowCanvas::new(
            "adapter",
            source,
            node_renderer(|_, _, _, _| div().size_full()),
            cx,
        )
        .with_spatial_preset()
    });
    let canvas = window.root(&mut app).unwrap();
    let handle = window.into();
    let mut ui = VisualTestContext::from_window(handle, &app);
    ui.update(|window, cx| window.focus(&canvas.read(cx).focus_handle(cx), cx));
    ui.refresh().unwrap();
    (handle, ui, canvas)
}

fn next_tick(ui: &mut VisualTestContext) {
    ui.executor().advance_clock(Duration::from_millis(16));
    assert!(ui.update(|window, cx| window.simulate_next_frame(cx)) > 0);
}

fn settle(ui: &mut VisualTestContext, canvas: &Entity<Canvas>) {
    for _ in 0..80 {
        if !ui.read(|cx| canvas.read(cx).engine().needs_tick()) {
            return;
        }
        next_tick(ui);
    }
    panic!("animation did not settle");
}

#[test]
fn zoom_accumulates_at_safe_center_and_reset_retargets_a_running_spring() {
    let (_, mut ui, canvas) = mount(Graph::new());
    for insets in [ViewInsets::ZERO, ViewInsets::new(180., 24., 52., 16.)] {
        let spring = Some(ViewportTransition::SPRING);
        let anchor = ui.update(|window, cx| {
            canvas.update(cx, |canvas, cx| {
                canvas.set_safe_insets(insets, cx);
                let safe = canvas
                    .viewport_metrics()
                    .effective_safe_view_rect()
                    .unwrap();
                let anchor = canvas.view_to_window(safe.center().unwrap());
                let world = canvas.window_to_canvas(anchor).unwrap();
                for _ in 0..3 {
                    canvas.zoom_by(1.2, spring, window, cx);
                }
                assert!((canvas.engine().viewport_destination().zoom - 1.728).abs() < 1e-5);
                assert!(canvas.tick_scheduled.get());
                assert_eq!(canvas.viewport().zoom, 1.0);
                assert!(!canvas.can_navigate_back());
                (anchor, world)
            })
        });
        next_tick(&mut ui);
        ui.update(|window, cx| {
            canvas.update(cx, |canvas, cx| {
                assert!((1.0..1.728).contains(&canvas.viewport().zoom));
                let world = canvas.window_to_canvas(anchor.0).unwrap();
                assert!((world.x - anchor.1.x).abs() < 1e-3);
                assert!((world.y - anchor.1.y).abs() < 1e-3);
                canvas.reset_zoom(spring, window, cx);
                assert_eq!(canvas.engine().viewport_destination().zoom, 1.0);
                assert!(!canvas.can_navigate_back());
            });
        });
        settle(&mut ui, &canvas);
        assert_eq!(ui.read(|cx| canvas.read(cx).viewport().zoom), 1.0);
    }
}

#[test]
fn in_place_settings_preserve_the_camera_destination_and_native_drag() {
    let mut graph = Graph::new();
    let node = graph.add_node(card(110., 90.));
    let (_, mut ui, canvas) = mount(graph);
    ui.update(|window, cx| {
        canvas.update(cx, |canvas, cx| {
            canvas.set_zoom(1.6, Some(ViewportTransition::SPRING), window, cx);
            let destination = canvas.engine().viewport_destination();
            canvas.set_safe_insets(ViewInsets::all(28.), cx);
            canvas.set_context_menu_enabled(false, cx);
            assert_eq!(canvas.engine().viewport_destination(), destination);
            assert!(canvas.engine().needs_tick());
            canvas.reset_zoom(None, window, cx);
        });
    });
    settle(&mut ui, &canvas);
    ui.refresh().unwrap();
    let start = ui.read(|cx| {
        canvas
            .read(cx)
            .canvas_to_window(CanvasPoint::new(145., 120.))
            .unwrap()
    });
    let moved = point(start.x + px(55.), start.y + px(16.));
    let mods = Modifiers::default();
    ui.simulate_mouse_down(start, MouseButton::Left, mods);
    ui.simulate_mouse_move(moved, Some(MouseButton::Left), mods);
    ui.update(|_, cx| {
        canvas.update(cx, |canvas, cx| {
            assert_eq!(canvas.drag_roots(cx), vec![node]);
            canvas.set_safe_insets(ViewInsets::all(8.), cx);
            canvas.set_input_preset(InputPreset::Trackpad, cx);
            canvas.set_grid_snap(Some(CanvasSize::new(4., 4.)), cx);
            canvas.set_alignment_snap(Some(6.), cx);
            canvas.set_show_bend_handles(false, cx);
            assert_eq!(canvas.drag_roots(cx), vec![node]);
            assert_eq!(canvas.engine().captured_button(), Some(PointerButton::Left));
            assert!(!canvas.engine().needs_tick());
            let right = canvas.viewport_size().width - canvas.window_to_view(moved).x;
            canvas.set_safe_insets(ViewInsets::new(0., right, 0., 0.), cx);
            assert!(canvas.engine().needs_tick());
        });
    });
    ui.refresh().unwrap();
    assert!(ui.read(|cx| canvas.read(cx).tick_scheduled.get()));
    let before = ui.read(|cx| canvas.read(cx).viewport());
    next_tick(&mut ui);
    assert!(ui.read(|cx| canvas.read(cx).viewport().pan.x < before.pan.x));
    ui.simulate_mouse_up(moved, MouseButton::Left, mods);
    ui.read(|cx| {
        let canvas = canvas.read(cx);
        assert!(!canvas.has_active_gesture());
        assert!(canvas.source().read(cx).node(node).unwrap().pos.x > 150.);
    });
}

#[test]
fn async_layout_operations_schedule_the_first_tick_in_the_call() {
    let mut graph = Graph::new();
    let parent = graph.add_node(card(100., 100.));
    let child = graph.add_node(card(270., 120.).with_branch_parent(parent, 0));
    let (_, mut ui, canvas) = mount(graph);
    ui.update(|window, cx| {
        let before = canvas.read(cx).capture_layout_rect_snapshot(cx);
        canvas.read(cx).source().clone().update(cx, |store, cx| {
            assert!(
                store
                    .move_nodes([(child, CanvasPoint::new(380., 130.))])
                    .unwrap()
            );
            cx.notify();
        });
        canvas.update(cx, |canvas, cx| {
            assert!(canvas.animate_layout_from_rect_snapshot(&before, window, cx));
            assert!(canvas.is_layout_animating());
            assert!(canvas.tick_scheduled.get());
        });
    });
    settle(&mut ui, &canvas);
    ui.update(|window, cx| {
        canvas.update(cx, |canvas, cx| {
            canvas.spawn_layout_from(parent, [child], window, cx);
            assert!(canvas.tick_scheduled.get());
            assert_eq!(
                canvas.engine().presented_pos(child),
                Some(CanvasPoint::new(100., 100.))
            );
        });
    });
    settle(&mut ui, &canvas);
    ui.update(|window, cx| {
        canvas.update(cx, |canvas, cx| {
            assert!(canvas.set_view_collapsed_with_animation(
                parent,
                Some(true),
                false,
                window,
                cx
            ));
            assert!(!canvas.tick_scheduled.get());
            assert!(canvas.set_view_collapsed_with_animation(
                parent,
                Some(false),
                true,
                window,
                cx
            ));
            assert!(canvas.is_layout_animating());
            assert!(canvas.tick_scheduled.get());
        });
    });
    settle(&mut ui, &canvas);
}

fn pointer_events(
    ui: &mut VisualTestContext,
    canvas: &Entity<Canvas>,
) -> Rc<RefCell<Vec<CustomPointerEvent>>> {
    let events = Rc::new(RefCell::new(Vec::new()));
    let captured = events.clone();
    ui.update(|_, cx| {
        cx.subscribe(canvas, move |_, event, _| {
            if let FlowCanvasEvent::CustomPointer(event) = event {
                captured.borrow_mut().push(*event);
            }
        })
        .detach();
    });
    events
}

#[test]
fn custom_pointer_strokes_end_once_across_space_pan_and_host_takeovers() {
    use CustomPointerPhase::{Cancel, Down, Move, Up};
    let (_, mut ui, canvas) = mount(Graph::new());
    let events = pointer_events(&mut ui, &canvas);
    ui.update(|_, cx| canvas.update(cx, |canvas, cx| canvas.set_tool_mode(ToolMode::Custom, cx)));
    let origin = point(px(420.), px(280.));
    let end = point(px(480.), px(315.));
    let mods = Modifiers::default();
    let space = Keystroke::parse("space").unwrap();
    ui.simulate_event(KeyDownEvent {
        keystroke: space.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    ui.simulate_mouse_down(origin, MouseButton::Left, mods);
    ui.simulate_mouse_move(end, Some(MouseButton::Left), mods);
    ui.simulate_mouse_up(end, MouseButton::Left, mods);
    ui.simulate_event(KeyUpEvent { keystroke: space });
    assert!(events.borrow().is_empty());
    assert_ne!(
        ui.read(|cx| canvas.read(cx).viewport().pan),
        CanvasPoint::default()
    );

    let phases = || {
        events
            .borrow()
            .iter()
            .map(|event| event.phase)
            .collect::<Vec<_>>()
    };
    ui.simulate_mouse_down(origin, MouseButton::Left, mods);
    ui.simulate_mouse_move(end, Some(MouseButton::Left), mods);
    ui.simulate_mouse_up(end, MouseButton::Left, mods);
    assert_eq!(phases(), [Down, Move, Up]);
    let world = ui.read(|cx| canvas.read(cx).window_to_canvas(end).unwrap());
    assert_eq!(events.borrow().last().unwrap().canvas_pos, world);

    for takeover in 0..4 {
        events.borrow_mut().clear();
        ui.update(|_, cx| {
            canvas.update(cx, |canvas, cx| {
                canvas.set_external_text_editing(false, cx);
                canvas.set_tool_mode(ToolMode::Custom, cx);
            })
        });
        let document = ui.read(|cx| canvas.read(cx).source().read(cx).document_key());
        ui.simulate_mouse_down(origin, MouseButton::Left, mods);
        ui.update(|_, cx| match takeover {
            0 => canvas.update(cx, |canvas, cx| canvas.set_tool_mode(ToolMode::Hand, cx)),
            1 => canvas.read(cx).source().clone().update(cx, |store, cx| {
                *store = GraphStore::new(Graph::new());
                cx.notify();
            }),
            2 => canvas.update(cx, |canvas, cx| canvas.set_external_text_editing(true, cx)),
            _ => canvas.update(cx, |canvas, cx| {
                canvas.reset_profile_preserving_view(canvas.profile(), cx)
            }),
        });
        assert_eq!(phases(), [Down, Cancel]);
        assert_eq!(events.borrow()[1].document, document);
        ui.simulate_mouse_up(origin, MouseButton::Left, mods);
        assert_eq!(phases(), [Down, Cancel]);
        assert!(!ui.read(|cx| canvas.read(cx).has_active_gesture()));
    }
}

#[test]
fn window_peek_releases_pointer_capture_and_schedules_camera_motion() {
    let mut graph = Graph::new();
    let focus = graph.add_node(card(100., 90.));
    let outside = graph.add_node(card(1450., 110.));
    let (_, mut ui, canvas) = mount(graph);
    let events = pointer_events(&mut ui, &canvas);
    ui.update(|window, cx| {
        canvas.update(cx, |canvas, cx| {
            canvas.set_focus_root(Some(focus), false, window, cx);
            canvas.set_tool_mode(ToolMode::Custom, cx);
        });
    });
    ui.simulate_mouse_down(
        point(px(410.), px(270.)),
        MouseButton::Left,
        Modifiers::default(),
    );
    ui.update(|window, cx| {
        canvas.update(cx, |canvas, cx| {
            let options = RevealOptions::default().with_allow_exit_focus_root(true);
            let plan = canvas
                .begin_peek_reveal_in_window(
                    RevealTarget::Node(outside),
                    options,
                    Some(ViewportTransition::SPRING),
                    window,
                    cx,
                )
                .unwrap();
            assert!(plan.moved);
            assert_eq!(canvas.engine().view().focus_root(), None);
            assert!(canvas.capture_focus.is_none());
            assert!(canvas.tick_scheduled.get());
        });
    });
    assert_eq!(
        events.borrow().last().unwrap().phase,
        CustomPointerPhase::Cancel
    );
    next_tick(&mut ui);
    ui.update(|window, cx| {
        canvas.update(cx, |canvas, cx| {
            assert!(canvas.end_peek_reveal_in_window(Some(ViewportTransition::SPRING), window, cx));
            assert_eq!(canvas.engine().view().focus_root(), Some(focus));
            assert!(canvas.tick_scheduled.get());
        });
    });
    settle(&mut ui, &canvas);
}

#[test]
fn external_editor_owns_shortcuts_without_breaking_inline_escape() {
    let mut graph = Graph::new();
    let node = graph.add_node(card(100., 90.));
    let (handle, mut ui, canvas) = mount(graph);
    let moved = CanvasPoint::new(130., 115.);
    ui.update(|window, cx| {
        canvas.read(cx).source().clone().update(cx, |store, cx| {
            store.move_nodes([(node, moved)]).unwrap();
            cx.notify();
        });
        canvas.update(cx, |canvas, cx| {
            canvas.select_node(Some(node), cx);
            assert!(canvas.copy_selection(cx));
            canvas.set_external_text_editing(true, cx);
            assert!(canvas.is_external_text_editing() && canvas.is_text_editing());
            assert!(!canvas.undo(window, cx));
            canvas.delete_selection(window, cx);
        });
        cx.write_to_clipboard(ClipboardItem::new_string("host editor text".into()));
    });
    let [undo, paste] = if cfg!(target_os = "macos") {
        ["cmd-z", "cmd-v"]
    } else {
        ["ctrl-z", "ctrl-v"]
    };
    for key in ["delete", "backspace", "escape", undo, paste] {
        ui.dispatch_keystroke(handle, Keystroke::parse(key).unwrap());
    }
    ui.read(|cx| {
        let canvas = canvas.read(cx);
        assert!(canvas.selection().nodes.contains(&node));
        let store = canvas.source().read(cx);
        assert_eq!(store.graph().nodes.len(), 1);
        assert_eq!(store.node(node).unwrap().pos, moved);
    });
    ui.update(|_, cx| {
        canvas.update(cx, |canvas, cx| {
            canvas.set_external_text_editing(false, cx);
            canvas.begin_edit(node, cx);
            assert!(canvas.is_text_editing());
        })
    });
    ui.dispatch_keystroke(handle, Keystroke::parse("escape").unwrap());
    assert!(!ui.read(|cx| canvas.read(cx).is_text_editing()));
}
