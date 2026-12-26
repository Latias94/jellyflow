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

mod blackbox_v017;
mod v018;
mod wave23;
mod wave3;
mod wave4;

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
fn replacing_the_engine_invalidates_edit_tokens_even_when_generations_match() {
    let mut graph = Graph::new();
    let node = graph.add_node(card(100., 100.));
    let (_, mut ui, canvas) = mount(graph);
    ui.update(|window, cx| {
        canvas.update(cx, |c, cx| {
            c.begin_edit(node, cx);
            let old = c.active_edit_generation().unwrap();
            c.with_engine_mut(cx, |engine, source| {
                let pane = engine.pane_id();
                let generation = engine.edit_generation();
                *engine = jellyflow::CanvasEngine::default();
                engine.sync(source);
                engine.begin_edit(node);
                assert_ne!(engine.pane_id(), pane);
                assert_eq!(engine.edit_generation(), generation);
            });
            let current = c.active_edit_generation().unwrap();
            assert_ne!(old, current);
            let policy = jellyflow::EndEditFocusPolicy::RestoreIfOwned;
            assert!(!c.end_edit_if_current(old, policy, window, cx));
            assert_eq!(c.editing_node(), Some(node));
            assert!(c.end_edit_if_current(current, policy, window, cx));
        });
    });
}

#[test]
fn reopening_the_same_editor_inside_engine_mutation_invalidates_late_completions() {
    use jellyflow::{EditEndReason, EndEditFocusPolicy};

    let mut graph = Graph::new();
    let node = graph.add_node(card(100., 100.));
    let (_, mut ui, canvas) = mount(graph);
    ui.update(|window, cx| {
        canvas.update(cx, |c, cx| {
            c.begin_edit(node, cx);
            let old = c.active_edit_generation().unwrap();
            c.begin_edit(node, cx);
            assert_eq!(c.active_edit_generation(), Some(old));

            let policy = EndEditFocusPolicy::RestoreIfOwned;
            c.with_engine_mut(cx, |engine, _| {
                // Both calls drain their own events before the adapter sees pending effects.
                assert!(engine.end_edit(EditEndReason::Host, policy, false).redraw);
                assert!(engine.begin_edit(node).redraw);
            });
            let current = c.active_edit_generation().unwrap();
            assert!(!c.end_edit_if_current(old, policy, window, cx));
            assert_eq!(c.editing_node(), Some(node));
            assert!(c.end_edit_if_current(current, policy, window, cx));
            assert_eq!(c.active_edit_generation(), None);
        });
    });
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
                assert!(canvas.tick_scheduled.is_scheduled());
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
    assert!(ui.read(|cx| canvas.read(cx).tick_scheduled.is_scheduled()));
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
            assert!(canvas.tick_scheduled.is_scheduled());
        });
    });
    settle(&mut ui, &canvas);
    ui.update(|window, cx| {
        canvas.update(cx, |canvas, cx| {
            canvas.spawn_layout_from(parent, [child], window, cx);
            assert!(canvas.tick_scheduled.is_scheduled());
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
            assert!(!canvas.tick_scheduled.is_scheduled());
            assert!(canvas.set_view_collapsed_with_animation(
                parent,
                Some(false),
                true,
                window,
                cx
            ));
            assert!(canvas.is_layout_animating());
            assert!(canvas.tick_scheduled.is_scheduled());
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
            canvas.set_focus_root(Some(focus), window, cx);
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
            assert!(canvas.tick_scheduled.is_scheduled());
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
            assert!(canvas.tick_scheduled.is_scheduled());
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

#[test]
fn debug_layers_are_opt_in_and_click_through_and_card_labels_follow_selection() {
    use jellyflow::{DebugOverlayOptions, OffscreenIndicatorPolicy};
    let mut graph = Graph::new();
    let id = graph.add_node(card(220., 200.));
    graph.add_node(card(1800., 200.));
    graph.add_node(card(1800., 201.));
    let (mut ui, canvas) = wave23::mount_custom(
        graph,
        crate::node_renderer_mut(move |_, ctx, _, _| {
            assert!(ctx.accessible_label().is_none());
            ctx.set_accessible_label("Outline");
            assert_eq!(ctx.accessible_label(), Some("Outline"));
            div().size_full()
        }),
        |canvas| {
            let mut profile = jellyflow::CanvasProfile::default();
            profile.scene.offscreen_indicators = OffscreenIndicatorPolicy::standard();
            canvas.with_profile(profile)
        },
    );
    let pos = point(px(235.), px(210.));
    let (initial, part) = ui.update(|window, cx| {
        let c = canvas.read(cx);
        assert_eq!(c.debug_overlay(), DebugOverlayOptions::Off);
        assert_eq!(c.diagnostics().total_nodes, 3);
        assert_eq!(
            c.accessible_summary(),
            "Canvas, 3 nodes, 0 selected, 0 edges, 100% zoom"
        );
        assert_eq!(c.accessible_node_label(id).as_deref(), Some("Outline"));
        assert_eq!(c.selection_announcement(), "Selection cleared");
        (
            window.painted_quads().len(),
            c.pick_detail(pos).unwrap().part,
        )
    });
    ui.update(|_, cx| {
        canvas.update(cx, |c, cx| {
            c.set_debug_overlay(DebugOverlayOptions::all(), cx)
        })
    });
    ui.refresh().unwrap();
    ui.update(|window, cx| {
        canvas.update(cx, |c, cx| {
            assert_eq!(c.debug_overlay(), DebugOverlayOptions::all());
            assert!(window.painted_quads().len() > initial);
            assert_eq!(c.pick_detail(pos).unwrap().part, part);
            assert!(!c.tick_scheduled.is_scheduled());
            c.set_debug_overlay(DebugOverlayOptions::Off, cx);
            assert!(c.select_node(Some(id), cx));
            assert_eq!(
                c.accessible_node_label(id).as_deref(),
                Some("Outline, selected")
            );
            assert_eq!(c.selection_announcement(), "Outline selected");
        })
    });
    ui.refresh().unwrap();
    assert!(ui.read(|cx| canvas.read(cx).accessible_summary().contains("1 selected")));
}

#[test]
fn remote_receipts_schedule_motion_and_deleted_cards_only_paint_vector_shells() {
    use jellyflow::{ApplyOutcome, Edge, GraphChange, MotionProfile};
    let mut graph = Graph::new();
    let a = graph.add_node(card(100., 100.));
    let b = graph.add_node(card(420., 160.));
    graph.add_edge(Edge::between_nodes(a, b));
    let shells = Rc::new(RefCell::new(None));
    let capture = shells.clone();
    let (mut ui, canvas) = wave23::mount_custom(
        graph,
        node_renderer(|store: &Entity<GraphStore>, ctx, _, cx| {
            assert!(
                store.read(cx).node(ctx.id()).is_some(),
                "renderer called after deletion"
            );
            div().size_full()
        }),
        move |canvas| {
            canvas.with_layer_painter(crate::canvas_layer_painter(move |_, p, _, _| {
                *capture.borrow_mut() = p
                    .frame
                    .exiting_nodes
                    .first()
                    .map(|item| (*item, p.frame.exiting_edges.len()));
            }))
        },
    );
    let remote = |ui: &mut VisualTestContext, change, animated| {
        ui.update(|window, cx| {
            canvas.update(cx, |c, cx| {
                let receipt = c.source().update(cx, |s, _| {
                    match s.apply_remote_changes(&[change]).unwrap() {
                        ApplyOutcome::Applied(receipt) => receipt,
                        other => panic!("remote edit failed: {other:?}"),
                    }
                });
                if animated {
                    c.sync_remote_receipt_animated(&receipt, window, cx)
                } else {
                    c.sync_remote_receipt(&receipt, window, cx)
                }
            })
        })
    };
    ui.update(|_, cx| canvas.update(cx, |c, cx| c.set_motion_profile(MotionProfile::fluid(), cx)));
    let moved = remote(
        &mut ui,
        GraphChange::MoveNodes(vec![(a, CanvasPoint::new(170., 110.))]),
        true,
    );
    assert!(moved.needs_visual_frame && moved.needs_tick);
    assert!(ui.read(|cx| canvas.read(cx).tick_scheduled.is_scheduled()));
    settle(&mut ui, &canvas);
    ui.refresh().unwrap();
    let deleted = remote(
        &mut ui,
        GraphChange::Delete {
            nodes: vec![b],
            edges: vec![],
        },
        false,
    );
    assert!(deleted.redraw && deleted.needs_visual_frame && !deleted.needs_tick);
    ui.refresh().unwrap();
    next_tick(&mut ui);
    ui.refresh().unwrap();
    let (item, edge_count) = shells.borrow().unwrap();
    assert_eq!((item.id, edge_count), (b, 1));
    assert!(item.scale < 1. && item.opacity > 0. && item.opacity < 1.);
    let rect = super::super::paint::shell_rect(&item);
    assert_eq!(
        rect.center(),
        jellyflow::ViewRect::new(item.screen_top_left, item.screen_size).center()
    );
    assert!(rect.size.width < item.screen_size.width);
    ui.update(|w, cx| {
        let c = canvas.read(cx);
        assert!(!c.visible_node_ids().contains(&b));
        // GPUI snaps the corners independently when it submits a quad.
        let bounds = super::super::paint::view_rect_to_window(c.viewport_bounds.get().origin, rect);
        let expected = crate::backend::Bounds::from_corners(
            w.pixel_snap_point(bounds.origin),
            w.pixel_snap_point(bounds.bottom_right()),
        )
        .scale(w.scale_factor());
        assert!(
            w.painted_quads()
                .iter()
                .any(|q| q.bounds == expected && q.border_color.a > 0.)
        );
    });
    for _ in 0..20 {
        if !ui.read(|cx| canvas.read(cx).engine().needs_visual_frame()) {
            break;
        }
        next_tick(&mut ui);
    }
    ui.refresh().unwrap();
    assert!(shells.borrow().is_none());
    ui.read(|cx| {
        let c = canvas.read(cx);
        assert!(!c.engine().needs_visual_frame() && !c.tick_scheduled.is_scheduled());
        assert_eq!(c.diagnostics().total_nodes, 1);
    });
}

#[test]
fn only_latest_core_wake_settles_and_refresh_does_not_replace_it() {
    use crate::backend::{ScrollDelta, ScrollEvent, ScrollSource, TouchPhase};
    let (_, mut ui, canvas) = mount(Graph::new());
    ui.update(|_, cx| {
        canvas.update(cx, |c, cx| {
            let mut motion = c.profile().motion;
            motion.wheel_zoom_smoothing = None;
            c.set_motion_profile(motion, cx);
            c.set_viewport_settle_delay(Duration::from_millis(100));
        })
    });
    let wheel = ScrollEvent {
        position: point(px(360.), px(220.)),
        delta: ScrollDelta::Lines(point(0., -2.)),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::default(),
    };
    let wake = |ui: &VisualTestContext| {
        ui.read(|cx| {
            let c = canvas.read(cx);
            let wake = c.engine().pending_viewport_settle_wake();
            assert_eq!(wake, c.viewport_settle_task.as_ref().map(|(wake, _)| *wake));
            wake
        })
    };
    ui.simulate_event(wheel.clone());
    let first = wake(&ui).unwrap();
    ui.executor().advance_clock(Duration::from_millis(60));
    ui.simulate_event(wheel);
    let current = wake(&ui).unwrap();
    assert!(current.generation > first.generation);
    assert_eq!(first.document, current.document);
    ui.update(|_, cx| {
        canvas.update(cx, |c, cx| {
            let stale = c
                .engine_mut()
                .on_viewport_settle_timer_elapsed_for(first.generation);
            assert!(!stale.redraw);
            c.publish_effects(stale, cx);
        })
    });
    ui.executor().advance_clock(Duration::from_millis(60));
    ui.refresh().unwrap();
    assert_eq!(wake(&ui), Some(current));
    ui.executor().advance_clock(Duration::from_millis(45));
    ui.run_until_parked();
    assert_eq!(wake(&ui), None);
    assert!(!ui.read(|cx| canvas.read(cx).is_viewport_moving()));
}

#[test]
fn select_all_paints_dual_focus_rings_on_every_mounted_card() {
    let mut graph = Graph::new();
    for x in [132., 410.] {
        graph.add_node(card(x, 190.));
    }
    let (handle, mut ui, canvas) = mount(graph);
    ui.update(|_, cx| {
        canvas.update(cx, |c, cx| {
            c.set_node_renderer(
                node_renderer(|_, ctx, _, _| {
                    let radius = 16.;
                    ctx.set_corner_radius(radius);
                    div().size_full().rounded(px(radius))
                }),
                cx,
            )
        })
    });
    let key = if cfg!(target_os = "macos") {
        "cmd-a"
    } else {
        "ctrl-a"
    };
    ui.dispatch_keystroke(handle, Keystroke::parse(key).unwrap());
    ui.refresh().unwrap();
    ui.update(|window, cx| {
        let c = canvas.read(cx);
        let theme = &c.appearance().theme;
        assert!(c.engine().keyboard_focus_visible());
        assert_eq!(c.selection().nodes.len(), 2);
        let quads = window.painted_quads();
        let scale = window.scale_factor();
        for x in [132., 410.] {
            for (pad, width, color) in [
                (5., 5., theme.surface.background),
                (4., 2., theme.interaction.focus),
            ] {
                let expected =
                    crate::backend::Bounds::new(point(px(x), px(190.)), size(px(96.), px(64.)))
                        .dilate(px(pad))
                        .scale(scale);
                assert!(quads.iter().any(|q| q.bounds == expected
                    && q.border_color == color
                    && q.border_widths.top.as_f32() == width * scale
                    && q.corner_radii.top_left.as_f32() == (16. + pad) * scale));
            }
        }
    });
}

#[test]
fn blank_and_missing_titles_use_node_ids_and_include_displayed_state() {
    let mut graph = Graph::new();
    let mut locked = card(220., 200.).with_muted(true);
    locked.locked = true;
    let id = graph.add_node(locked);
    let plain = graph.add_node(card(380., 200.));
    let (mut ui, canvas) = wave23::mount_custom(
        graph,
        crate::node_renderer_mut(move |_, ctx, _, _| {
            if ctx.id() == id {
                ctx.set_accessible_label("  \t  ");
            }
            div().size_full()
        }),
        |canvas| canvas,
    );
    ui.update(|_, cx| {
        canvas.update(cx, |c, cx| {
            assert_eq!(
                c.accessible_node_label(plain).unwrap(),
                format!("Node {plain}")
            );
            assert_eq!(
                c.accessible_node_label(id).unwrap(),
                format!("Node {id}, muted, locked")
            );
            assert!(c.select_node(Some(id), cx));
            assert_eq!(
                c.accessible_node_label(id).unwrap(),
                format!("Node {id}, selected, muted, locked")
            );
            assert_eq!(c.selection_announcement(), "1 node selected");
        })
    });
}

#[test]
fn instant_profile_publishes_one_camera_snap_and_settlement_after_idle() {
    use jellyflow::{CanvasEvent, MotionProfile};
    let (_, mut ui, canvas) = mount(Graph::new());
    ui.executor().advance_clock(Duration::from_secs(5));
    let target = ui.update(|window, cx| {
        canvas.update(cx, |c, cx| {
            c.set_zoom(2., Some(ViewportTransition::millis(40)), window, cx);
            c.engine().viewport_destination()
        })
    });
    next_tick(&mut ui);
    let events = Rc::new(RefCell::new(Vec::new()));
    ui.update(|_, cx| {
        let events = events.clone();
        cx.subscribe(&canvas, move |_, event, _| match *event {
            FlowCanvasEvent::Engine(CanvasEvent::ViewportChanged { viewport, .. }) => {
                events.borrow_mut().push(("changed", viewport))
            }
            FlowCanvasEvent::ViewportSettled { viewport, .. } => {
                events.borrow_mut().push(("settled", viewport))
            }
            _ => {}
        })
        .detach();
        canvas.update(cx, |c, cx| {
            assert!(c.is_viewport_moving());
            assert!(c.viewport().zoom > 1. && c.viewport().zoom < target.zoom);
            c.set_motion_profile(MotionProfile::instant(), cx);
            assert_eq!(c.viewport(), target);
            assert!(!c.is_viewport_moving());
            assert!(!c.engine().needs_visual_frame());
        });
    });
    ui.refresh().unwrap();
    ui.run_until_parked();
    assert_eq!(*events.borrow(), [("changed", target), ("settled", target)]);
}

#[test]
fn dimmed_container_wash_paints_once_below_its_highlighted_member() {
    use crate::backend::{Hsla, rgb, solid_background};
    use jellyflow::{CanvasProfile, EmphasisMode, MotionProfile};
    let mut graph = Graph::new();
    let container = graph.add_node(
        card(100., 100.)
            .with_is_container(true)
            .with_z_index(-1)
            .with_sizing(NodeSizing::fixed(340., 210.)),
    );
    let member = graph.add_node(card(180., 160.).with_container(container));
    let (mut ui, canvas) = wave23::mount_custom(
        graph,
        node_renderer(move |_, ctx, _, _| {
            div().size_full().bg(rgb(if ctx.id() == member {
                0x16bd88
            } else {
                0x475569
            }))
        }),
        |canvas| {
            canvas
                .with_profile(CanvasProfile::default().with_motion(MotionProfile::instant()))
                .with_emphasis_mode(EmphasisMode::selection_lineage(true, true))
        },
    );
    ui.update(|_, cx| canvas.update(cx, |c, cx| assert!(c.select_node(Some(member), cx))));
    ui.refresh().unwrap();
    ui.update(|window, cx| {
        let background = canvas.read(cx).appearance().theme.surface.background;
        let wash = solid_background(Hsla {
            a: 0.16,
            ..background
        });
        let quads = window.painted_quads();
        // Rounded quads can split into masked strips. Sample one point in the overlap.
        let sample = point(px(220.), px(190.)).scale(window.scale_factor());
        let expected = [
            solid_background(rgb(0x475569)),
            wash,
            solid_background(rgb(0x16bd88)),
        ];
        let fills: Vec<_> = quads
            .iter()
            .filter(|q| q.bounds.contains(&sample) && q.content_mask.bounds.contains(&sample))
            .map(|q| q.background)
            .filter(|bg| expected.contains(bg))
            .collect();
        assert_eq!(fills, expected);
    });
}

#[test]
fn resize_burst_keeps_only_the_latest_settle_wake() {
    let (_, mut ui, canvas) = mount(Graph::new());
    let events = Rc::new(RefCell::new(Vec::new()));
    ui.update(|_, cx| {
        let events = events.clone();
        cx.subscribe(&canvas, move |_, event, _| {
            if let FlowCanvasEvent::ViewportSettled { viewport_size, .. } = *event {
                events.borrow_mut().push(viewport_size);
            }
        })
        .detach();
        canvas.update(cx, |c, _| {
            c.set_viewport_settle_delay(Duration::from_millis(100))
        });
    });
    for width in [940., 980.] {
        ui.simulate_resize(size(px(width), px(640.)));
        ui.refresh().unwrap();
        ui.run_until_parked();
        ui.executor().advance_clock(Duration::from_millis(60));
        assert!(ui.read(|cx| canvas.read(cx).is_viewport_moving()));
        assert!(events.borrow().is_empty());
    }
    ui.executor().advance_clock(Duration::from_millis(40));
    ui.run_until_parked();
    assert_eq!(*events.borrow(), [jellyflow::ViewSize::new(980., 640.)]);
    assert!(!ui.read(|cx| canvas.read(cx).is_viewport_moving()));
}

#[test]
fn deferred_minimap_override_flushes_immediately_on_pointer_up_and_cancel_active_gesture() {
    use crate::{CanvasAppearance, MiniMapPlacement};

    let mut graph = Graph::new();
    graph.add_node(card(140., 120.));
    let (_, mut ui, canvas) = mount(graph);
    let mods = Modifiers::default();

    let bottom_right = ui.read(|cx| canvas.read(cx).minimap_bounds().unwrap());
    let br_center = ui.read(|cx| {
        canvas
            .read(cx)
            .view_to_window(bottom_right.center().unwrap())
    });

    // 1. Update placement + style during a minimap drag: stays deferred until pointer-up,
    // then flushes IMMEDIATELY on pointer-up without waiting for another frame/event.
    ui.simulate_mouse_down(br_center, MouseButton::Left, mods);
    assert!(ui.read(|cx| canvas.read(cx).is_minimap_dragging()));
    ui.update(|_, cx| {
        canvas.update(cx, |c, cx| {
            let mut scene = c.profile().scene;
            scene.minimap.placement = MiniMapPlacement::TopLeft;
            scene.minimap.size = jellyflow::ViewSize::new(150., 100.);
            c.set_scene_settings(scene, cx);
            c.set_appearance(
                CanvasAppearance::default()
                    .with_minimap_style(crate::CanvasTheme::floating_minimap_dark()),
                cx,
            );
        });
    });
    assert!(ui.read(|cx| canvas.read(cx).is_minimap_dragging()));
    assert_eq!(
        ui.read(|cx| canvas.read(cx).minimap_bounds()),
        Some(bottom_right)
    );

    ui.simulate_mouse_up(br_center, MouseButton::Left, mods);
    let after_up = ui.read(|cx| {
        let c = canvas.read(cx);
        assert!(!c.is_minimap_dragging());
        c.minimap_bounds().unwrap()
    });
    assert_ne!(after_up, bottom_right);
    assert!(
        after_up.origin.x < 100. && after_up.origin.y < 100.,
        "expected immediate TopLeft flush on pointer-up, got {after_up:?}"
    );
    assert_eq!(after_up.size, jellyflow::ViewSize::new(150., 100.));

    // 2. Refresh so the painted hit plan matches TopLeft, start another minimap drag,
    // defer a move back to BottomRight, then cancel_active_gesture() and assert immediate flush.
    ui.refresh().unwrap();
    let tl_center = ui.read(|cx| canvas.read(cx).view_to_window(after_up.center().unwrap()));
    ui.simulate_mouse_down(tl_center, MouseButton::Left, mods);
    assert!(ui.read(|cx| canvas.read(cx).is_minimap_dragging()));
    ui.update(|_, cx| {
        canvas.update(cx, |c, cx| {
            c.set_minimap_placement(MiniMapPlacement::BottomRight, cx);
        });
    });
    assert!(ui.read(|cx| canvas.read(cx).is_minimap_dragging()));
    assert_eq!(
        ui.read(|cx| canvas.read(cx).minimap_bounds()),
        Some(after_up)
    );

    ui.update(|window, cx| {
        canvas.update(cx, |c, cx| c.cancel_active_gesture(window, cx));
    });
    let after_cancel = ui.read(|cx| {
        let c = canvas.read(cx);
        assert!(!c.is_minimap_dragging());
        c.minimap_bounds().unwrap()
    });
    assert_ne!(after_cancel, after_up);
    assert!(
        after_cancel.origin.x > 500. && after_cancel.origin.y > 400.,
        "expected immediate BottomRight flush on cancel_active_gesture, got {after_cancel:?}"
    );
}

#[test]
fn key_sample_from_keystroke_maps_plus_equals_minus_and_triggers_keymap_overrides() {
    use jellyflow::{
        HostShortcut, KeyBinding, KeyChord, KeymapOverrides, LogicalKey, ModifiersState,
    };

    for (raw, expected) in [
        ("plus", LogicalKey::Plus),
        ("+", LogicalKey::Plus),
        ("=", LogicalKey::Plus),
        ("minus", LogicalKey::Minus),
        ("-", LogicalKey::Minus),
    ] {
        let mut ks = Keystroke::parse("a").unwrap();
        ks.key = raw.into();
        let sample = crate::key_sample_from_keystroke(&ks).unwrap();
        assert_eq!(sample.key, expected, "raw keystroke {raw:?}");
    }
    for (parsed, expected) in [
        ("+", LogicalKey::Plus),
        ("=", LogicalKey::Plus),
        ("-", LogicalKey::Minus),
    ] {
        let sample = crate::key_sample_from_keystroke(&Keystroke::parse(parsed).unwrap()).unwrap();
        assert_eq!(sample.key, expected, "parsed keystroke {parsed:?}");
    }

    let (handle, mut ui, canvas) = mount(Graph::new());
    ui.update(|_, cx| {
        canvas.update(cx, |c, cx| {
            c.set_host_reduce_motion(true, cx);
            let mut overrides = KeymapOverrides::default();
            overrides.bind(
                KeyChord::new(LogicalKey::Plus, ModifiersState::default()),
                KeyBinding::Shortcut(HostShortcut::ZoomIn),
            );
            overrides.bind(
                KeyChord::new(LogicalKey::Minus, ModifiersState::default()),
                KeyBinding::Shortcut(HostShortcut::ZoomOut),
            );
            c.set_keymap_overrides(overrides, cx);
        });
    });

    let zoom = |ui: &mut VisualTestContext| ui.read(|cx| canvas.read(cx).viewport().zoom);
    let mut prev = zoom(&mut ui);
    for key in ["+", "="] {
        ui.dispatch_keystroke(handle, Keystroke::parse(key).unwrap());
        let next = zoom(&mut ui);
        assert!(
            next > prev,
            "parsed {key:?} must trigger LogicalKey::Plus ZoomIn ({prev} -> {next})"
        );
        prev = next;
    }

    ui.dispatch_keystroke(handle, Keystroke::parse("-").unwrap());
    let after_minus = zoom(&mut ui);
    assert!(
        after_minus < prev,
        "parsed \"-\" must trigger LogicalKey::Minus ZoomOut ({prev} -> {after_minus})"
    );
    prev = after_minus;

    for (raw, expect_zoom_in) in [("plus", true), ("minus", false)] {
        let mut ks = Keystroke::parse("a").unwrap();
        ks.key = raw.into();
        ui.update(|window, cx| {
            canvas.update(cx, |c, cx| {
                c.handle_key_down(
                    &KeyDownEvent {
                        keystroke: ks.clone(),
                        is_held: false,
                        prefer_character_input: false,
                    },
                    window,
                    cx,
                );
            });
        });
        let next = zoom(&mut ui);
        if expect_zoom_in {
            assert!(next > prev, "raw {raw:?} must zoom in ({prev} -> {next})");
        } else {
            assert!(next < prev, "raw {raw:?} must zoom out ({prev} -> {next})");
        }
        prev = next;
    }
}

#[test]
fn native_copy_and_tab_preserve_held_and_composing_key_down_events() {
    use jellyflow::{CanvasKeyAction, HostShortcut, KeyBinding, KeyBindingOverride, LogicalKey};

    let copy = if cfg!(target_os = "macos") {
        "cmd-c"
    } else {
        "ctrl-c"
    };
    let mut graph = Graph::new();
    let node = graph.add_node(card(100., 100.));
    let (_, mut ui, canvas) = mount(graph);
    let samples = Rc::new(RefCell::new(Vec::new()));
    ui.update(|_, cx| {
        // Use Kit's native actions when registered and the ordinary raw keys in standalone GPUI.
        for (key, name) in [
            (copy, "input::Copy"),
            ("tab", "root::Tab"),
            ("shift-tab", "root::TabPrev"),
        ] {
            if let Ok(action) = cx.build_action(name, None) {
                let binding =
                    crate::backend::KeyBinding::load(key, action, None, false, None, cx).unwrap();
                cx.bind_keys([binding]);
            }
        }
        canvas.update(cx, |c, cx| {
            c.select_node(Some(node), cx);
            let seen = samples.clone();
            c.set_key_resolver(Some(Rc::new(move |sample| {
                seen.borrow_mut().push((sample.key, sample.repeat));
                KeyBindingOverride::Bind(match sample.key {
                    LogicalKey::Tab => KeyBinding::Action(CanvasKeyAction::ToggleCollapse),
                    _ => KeyBinding::Shortcut(HostShortcut::Duplicate),
                })
            })));
        });
    });
    ui.refresh().unwrap();
    for (key, logical) in [
        (copy, LogicalKey::Char('c')),
        ("tab", LogicalKey::Tab),
        ("shift-tab", LogicalKey::Tab),
    ] {
        samples.borrow_mut().clear();
        let keystroke = Keystroke::parse(key).unwrap();
        for (is_held, prefer_character_input) in [(false, false), (true, false), (false, true)] {
            ui.simulate_event(KeyDownEvent {
                keystroke: keystroke.clone(),
                is_held,
                prefer_character_input,
            });
        }
        ui.simulate_event(KeyUpEvent { keystroke });
        assert_eq!(*samples.borrow(), [(logical, false), (logical, true)]);
    }
    assert_eq!(
        ui.read(|cx| canvas.read(cx).source().read(cx).node_count()),
        2
    );
}

#[test]
fn resolve_key_binding_delegates_repeatable_key_resolver_bindings() {
    use jellyflow::{
        CanvasKeyAction, HostShortcut, KeyBinding, KeyBindingOverride, KeySample, LogicalKey,
        ModifiersState,
    };

    let (_, mut ui, canvas) = mount(Graph::new());
    ui.update(|_, cx| {
        canvas.update(cx, |c, _| {
            c.set_key_resolver(Some(Rc::new(|sample: KeySample| match sample.key {
                LogicalKey::Char('z') => {
                    KeyBindingOverride::Bind(KeyBinding::Shortcut(HostShortcut::ZoomIn))
                }
                LogicalKey::Char('t') => {
                    KeyBindingOverride::Bind(KeyBinding::Action(CanvasKeyAction::ToggleCollapse))
                }
                _ => KeyBindingOverride::Inherit,
            })));
        });
    });

    ui.read(|cx| {
        let c = canvas.read(cx);
        let z = KeySample::new(LogicalKey::Char('z'), ModifiersState::default());
        assert_eq!(
            c.resolve_key_binding(z.with_repeat(true)),
            Some(KeyBinding::Shortcut(HostShortcut::ZoomIn))
        );
        assert_eq!(c.resolve_key_binding(z.with_composing(true)), None);

        let t = KeySample::new(LogicalKey::Char('t'), ModifiersState::default());
        assert_eq!(
            c.resolve_key_binding(t.with_repeat(false)),
            Some(KeyBinding::Action(CanvasKeyAction::ToggleCollapse))
        );
        assert_eq!(c.resolve_key_binding(t.with_repeat(true)), None);
    });
}

#[test]
fn tactile_builders_and_live_setters_share_engine_settings() {
    use crate::{MarqueeSelectionMode, ZoomDetent};
    let detent = Some(ZoomDetent::hundred_percent());
    let mut app = TestAppContext::single();
    let source = app.new(|_| GraphStore::new(Graph::new()));
    let canvas: Entity<Canvas> = app.new(|cx| {
        FlowCanvas::new(
            "tactile",
            source,
            node_renderer(|_, _, _, _| div().size_full()),
            cx,
        )
        .with_suppress_hover_during_camera_motion(false)
        .with_zoom_detent(detent)
        .with_marquee_selection_mode(MarqueeSelectionMode::Directional)
        .with_marquee_select_edges(false)
    });
    canvas.update(&mut app, |c, cx| {
        let before = *c.engine().profile();
        assert_eq!(before.camera.zoom_detent, detent);
        assert_eq!(
            before.interaction.marquee_selection_mode,
            MarqueeSelectionMode::Directional
        );
        assert!(
            !before.interaction.marquee_select_edges
                && !before.interaction.suppress_hover_during_camera_motion
        );
        c.set_zoom_detent(None, cx);
        c.set_marquee_selection_mode(MarqueeSelectionMode::Contains, cx);
        c.set_marquee_select_edges(true, cx);
        c.set_suppress_hover_during_camera_motion(true, cx);
        let after = *c.engine().profile();
        assert_eq!(after.camera.zoom_detent, None);
        assert_eq!(
            after.interaction.marquee_selection_mode,
            MarqueeSelectionMode::Contains
        );
        assert!(
            after.interaction.marquee_select_edges
                && after.interaction.suppress_hover_during_camera_motion
        );
    });
}

#[test]
fn settle_delay_shortening_replaces_pending_timer_and_round_trip_resize_settles_once() {
    for immediate in [true, false] {
        let (_, mut ui, canvas) = mount(Graph::new());
        let events = Rc::new(RefCell::new(Vec::new()));
        ui.update(|_, cx| {
            let events = events.clone();
            cx.subscribe(&canvas, move |_, event, _| {
                if let FlowCanvasEvent::ViewportSettled { viewport_size, .. } = *event {
                    events.borrow_mut().push(viewport_size);
                }
            })
            .detach();
            canvas.update(cx, |c, _| {
                c.set_viewport_settle_delay(Duration::from_secs(1))
            });
        });
        for width in [1000., 900.] {
            ui.simulate_resize(size(px(width), px(640.)));
            ui.refresh().unwrap();
            ui.run_until_parked();
        }
        ui.update(|_, cx| {
            canvas.update(cx, |c, cx| {
                let old = c.viewport_settle_task.as_ref().unwrap().0;
                let short = Duration::from_millis(20);
                if immediate {
                    c.set_viewport_settle_delay_now(short, cx);
                    assert_ne!(old, c.viewport_settle_task.as_ref().unwrap().0);
                } else {
                    c.set_viewport_settle_delay(short);
                }
            })
        });
        ui.refresh().unwrap();
        ui.run_until_parked();
        assert!(events.borrow().is_empty());
        ui.executor().advance_clock(Duration::from_millis(25));
        ui.run_until_parked();
        assert_eq!(*events.borrow(), [jellyflow::ViewSize::new(900., 640.)]);
        ui.executor().advance_clock(Duration::from_secs(2));
        ui.run_until_parked();
        assert_eq!(events.borrow().len(), 1);
    }
}

#[test]
fn pinch_releases_outside_the_canvas_on_end_and_cancel() {
    use crate::backend::{PinchEvent, TouchPhase};
    let (_, mut ui, canvas) = mount(Graph::new());
    for phase in [TouchPhase::Ended, TouchPhase::Cancelled] {
        ui.simulate_mouse_move(point(px(180.), px(180.)), None, Modifiers::default());
        ui.simulate_event(PinchEvent {
            position: point(px(180.), px(180.)),
            phase: TouchPhase::Started,
            delta: 0.1,
            ..Default::default()
        });
        assert!(ui.read(|cx| canvas.read(cx).pinch_active));
        let end = PinchEvent {
            position: point(px(1100.), px(180.)),
            phase,
            ..Default::default()
        };
        ui.simulate_event(end.clone());
        assert!(!ui.read(|cx| canvas.read(cx).pinch_active));
        let before = ui.read(|cx| canvas.read(cx).viewport());
        ui.simulate_event(end);
        assert_eq!(before, ui.read(|cx| canvas.read(cx).viewport()));
    }
}
