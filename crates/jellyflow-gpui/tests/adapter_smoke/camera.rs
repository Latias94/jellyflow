use gpui::{
    AppContext as _, Entity, Focusable as _, Keystroke, Modifiers, MouseButton, Styled as _,
    TestAppContext, div, point, px,
};
use jellyflow::{
    CanvasPoint, Graph, GraphStore, Node, NodeSizing, ViewportTransform, ViewportTransition,
};
use jellyflow_gpui::{FlowCanvas, FlowCanvasEvent, node_renderer};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use super::support::{mount_canvas, mount_with_side_pane};

#[gpui::test]
fn first_layout_is_silent_and_size_only_changes_settle_once(cx: &mut TestAppContext) {
    use gpui::{VisualTestContext, size};
    use jellyflow::ViewSize;

    let store = cx.new(|_| GraphStore::new(Graph::new()));
    let events = Rc::new(RefCell::new(Vec::new()));
    let observed = events.clone();
    let window = cx.open_window(size(px(800.), px(600.)), move |_, cx| {
        let canvas = FlowCanvas::new(
            "resize",
            store,
            node_renderer(|_: &Entity<GraphStore>, _, _, _| div()),
            cx,
        )
        .with_viewport_settle_delay(Duration::from_millis(100));
        assert_eq!(canvas.viewport_size(), ViewSize::default());
        cx.subscribe_self(move |_, event, _| {
            if let FlowCanvasEvent::ViewportSettled {
                viewport,
                viewport_size,
                ..
            } = *event
            {
                observed.borrow_mut().push((viewport, viewport_size));
            }
        })
        .detach();
        canvas
    });
    let canvas = window.root(cx).unwrap();
    let viewport = cx.read(|cx| canvas.read(cx).viewport());
    let mut ui = VisualTestContext::from_window(window.into(), cx);
    ui.refresh().unwrap();
    let moving = |ui: &VisualTestContext| ui.read(|cx| canvas.read(cx).is_viewport_moving());
    assert_eq!(
        ui.read(|cx| canvas.read(cx).viewport_size()),
        ViewSize::new(800., 600.)
    );
    assert!(!moving(&ui));
    assert!(events.borrow().is_empty());

    ui.simulate_resize(size(px(1000.), px(600.)));
    ui.refresh().unwrap();
    assert!(moving(&ui));
    ui.run_until_parked();
    ui.executor().advance_clock(Duration::from_millis(99));
    assert!(moving(&ui));
    assert!(events.borrow().is_empty());
    ui.executor().advance_clock(Duration::from_millis(1));
    ui.run_until_parked();
    assert!(!moving(&ui));
    assert_eq!(*events.borrow(), [(viewport, ViewSize::new(1000., 600.))]);

    ui.update(|_, cx| canvas.update(cx, |c, _| c.set_viewport_settle_delay(Duration::ZERO)));
    ui.simulate_resize(size(px(1000.), px(700.)));
    ui.refresh().unwrap();
    assert!(!moving(&ui));
    assert_eq!(events.borrow().len(), 2);
    assert_eq!(events.borrow()[1], (viewport, ViewSize::new(1000., 700.)));
}

#[gpui::test]
fn inverted_zoom_bounds_do_not_panic_on_programmatic_zoom_by(cx: &mut TestAppContext) {
    let mut graph = Graph::<String, (), ()>::new();
    graph.add_node(
        Node::new("card", CanvasPoint::new(100.0, 100.0), "z".to_owned())
            .with_sizing(NodeSizing::fixed(140.0, 80.0)),
    );
    let store = cx.new(|_| GraphStore::new(graph));
    let renderer =
        node_renderer(|_src: &Entity<GraphStore<String, (), ()>>, _ctx, _, _| div().size_full());
    let (_, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new("zoom-bounds", store, renderer, cx)
    });

    vcx.update(|window, cx| {
        canvas.update(cx, |c, cx| {
            let mut profile = c.profile();
            profile.camera.zoom_range = jellyflow::ZoomRange::new(2.0, 0.5);
            c.set_profile(profile, cx);
            c.zoom_by(1.5, None, window, cx);
        });
    });
    let zoom = vcx.read(|cx| canvas.read(cx).viewport().zoom);
    assert!((0.5..=2.0).contains(&zoom));
}

#[gpui::test]
fn offscreen_canvas_can_return_to_its_content(cx: &mut TestAppContext) {
    let mut graph: Graph = Graph::new();
    graph.add_node(
        Node::new("card", CanvasPoint::new(1500.0, 1000.0), ())
            .with_sizing(NodeSizing::fixed(160.0, 80.0)),
    );
    let store = cx.new(|_| GraphStore::new(graph));
    let renderer = node_renderer(|_: &Entity<GraphStore>, _, _, _| div().size_full());
    let (_, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new("offscreen", store, renderer, cx).with_spatial_preset()
    });
    vcx.read(|cx| {
        assert!(!canvas.read(cx).has_visible_nodes());
        assert!(canvas.read(cx).is_content_offscreen());
    });
    vcx.update(|window, cx| {
        canvas.update(cx, |c, cx| assert!(c.back_to_content(None, window, cx)));
    });
    vcx.refresh().unwrap();
    vcx.read(|cx| {
        assert!(canvas.read(cx).has_visible_nodes());
        assert!(!canvas.read(cx).is_content_offscreen());
        assert_eq!(canvas.read(cx).visible_node_ids().len(), 1);
    });
}

#[gpui::test]
fn camera_navigation_records_discrete_moves_and_restores_bookmark_focus(cx: &mut TestAppContext) {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(Node::new("card", CanvasPoint::new(80.0, 120.0), ()));
    let b = graph.add_node(Node::new("card", CanvasPoint::new(1000.0, 400.0), ()));
    let store = cx.new(|_| GraphStore::new(graph));
    let renderer = node_renderer(|_: &Entity<GraphStore>, _, _, _| div().size(px(100.0)));
    let (window, mut vcx, canvas) =
        mount_canvas(cx, move |cx| FlowCanvas::new("camera", store, renderer, cx));
    let branch_viewport = vcx.update(|window, cx| {
        cx.set_reduce_motion(true);
        window.focus(&canvas.read(cx).focus_handle(cx), cx);
        canvas.update(cx, |c, cx| {
            c.save_bookmark("overview", cx);
            assert!(!c.can_navigate_back());
            c.fit_view(40.0, None, window, cx);
            let fitted_all = c.viewport();
            c.fit_nodes(&[a], 40.0, None, window, cx);
            let fitted_a = c.viewport();
            assert_ne!(fitted_all, fitted_a);
            c.fit_nodes(&[a], 40.0, None, window, cx);
            c.focus_node(b, false, None, window, cx);
            let focused_b = c.viewport();
            assert_ne!(focused_b, fitted_a);
            c.navigate_back(None, window, cx);
            assert_eq!(c.viewport(), fitted_a);
            c.navigate_back(None, window, cx);
            assert_eq!(c.viewport(), fitted_all);
            assert!(c.can_navigate_forward());
            c.navigate_forward(None, window, cx);
            assert_eq!(c.viewport(), fitted_a);
            c.navigate_forward(None, window, cx);
            assert_eq!(c.viewport(), focused_b);
            assert!(!c.can_navigate_forward());

            c.set_focus_root(Some(a), false, window, cx);
            c.fit_view(50.0, None, window, cx);
            c.save_bookmark("branch", cx);
            let branch = c.viewport();
            assert!(c.goto_bookmark("overview", None, window, cx));
            assert_eq!(c.viewport(), ViewportTransform::default());
            assert_eq!(c.engine().view().focus_root(), None);
            assert!(c.goto_bookmark("branch", Some(ViewportTransition::FAST), window, cx));
            assert_eq!(c.viewport(), branch);
            assert_eq!(c.engine().view().focus_root(), Some(a));
            assert!(c.remove_bookmark("branch", cx));
            assert!(!c.goto_bookmark("branch", None, window, cx));
            branch
        })
    });
    vcx.refresh().unwrap();
    vcx.dispatch_keystroke(window, Keystroke::parse("alt-left").unwrap());
    assert_eq!(
        vcx.read(|cx| canvas.read(cx).viewport()),
        ViewportTransform::default()
    );
    vcx.dispatch_keystroke(window, Keystroke::parse("alt-right").unwrap());
    assert_eq!(vcx.read(|cx| canvas.read(cx).viewport()), branch_viewport);
    assert!(!vcx.read(|cx| canvas.read(cx).engine().needs_tick()));
}

#[gpui::test]
fn unfolding_spawns_only_revealed_descendants_and_settles(cx: &mut TestAppContext) {
    let mut graph: Graph = Graph::new();
    let anchor = CanvasPoint::new(120.0, 100.0);
    let target = CanvasPoint::new(340.0, 160.0);
    let root = graph.add_node(Node::new("root", anchor, ()).with_collapsed(true));
    let child = graph.add_node(
        Node::new("child", target, ())
            .with_branch_parent(root, 0)
            .with_collapsed(true),
    );
    let folded = graph.add_node(
        Node::new("grandchild", CanvasPoint::new(560.0, 180.0), ()).with_branch_parent(child, 0),
    );
    let store = cx.new(|_| GraphStore::new(graph));
    let renderer = node_renderer(|_: &Entity<GraphStore>, _, _, _| div().size(px(100.0)));
    let (_, mut vcx, canvas) =
        mount_canvas(cx, move |cx| FlowCanvas::new("spawn", store, renderer, cx));
    let measured_events = Rc::new(Cell::new(0usize));
    let measured_counter = measured_events.clone();
    vcx.update(|window, cx| {
        cx.subscribe(&canvas, move |_, event, _| {
            if matches!(event, FlowCanvasEvent::GeometryMeasured) {
                measured_counter.set(measured_counter.get() + 1);
            }
        })
        .detach();
        cx.set_reduce_motion(false);
        canvas.update(cx, |c, cx| {
            c.toggle_view_collapsed(root, window, cx);
            let engine = c.engine();
            assert!(engine.view().is_node_effectively_visible(child));
            assert!(!engine.view().is_node_effectively_visible(folded));
            let presentation = engine.presentation(c.source().read(cx));
            assert_eq!(presentation.node_visual_overrides.len(), 1);
            assert_eq!(
                presentation.node_visual_overrides.get(&child),
                Some(&anchor)
            );
            assert!(engine.needs_tick());
        });
    });
    let mut previous_x = anchor.x;
    let mut intermediate_frames = 0;
    for _ in 0..32 {
        if !vcx.read(|cx| canvas.read(cx).engine().needs_tick()) {
            break;
        }
        vcx.executor().advance_clock(Duration::from_millis(16));
        assert!(vcx.update(|window, cx| window.simulate_next_frame(cx)) > 0);
        vcx.read(|cx| {
            let canvas = canvas.read(cx);
            let source = canvas.source().read(cx);
            let presentation = canvas.engine().presentation(source);
            if let Some(pos) = presentation.node_visual_overrides.get(&child) {
                assert!(
                    pos.x > previous_x && pos.x < target.x,
                    "frame position: {pos:?}"
                );
                previous_x = pos.x;
                intermediate_frames += 1;
            }
            assert_eq!(source.graph().nodes[&child].pos, target);
        });
    }
    assert!(intermediate_frames > 1);
    vcx.read(|cx| {
        let canvas = canvas.read(cx);
        let engine = canvas.engine();
        assert!(!engine.needs_tick());
        assert!(
            engine
                .presentation(canvas.source().read(cx))
                .node_visual_overrides
                .is_empty()
        );
    });
    // Settling allows the newly revealed child's first canonical measurement, emitting one
    // deferred GeometryMeasured notification before the canvas goes completely idle.
    let measured_before_drain = measured_events.get();
    vcx.update(|window, cx| {
        assert_eq!(window.simulate_next_frame(cx), 1);
        assert_eq!(window.simulate_next_frame(cx), 0);
    });
    assert_eq!(measured_events.get(), measured_before_drain + 1);
    vcx.update(|window, cx| {
        cx.set_reduce_motion(true);
        canvas.update(cx, |c, cx| {
            c.toggle_view_collapsed(root, window, cx);
            c.toggle_view_collapsed(root, window, cx);
            assert!(c.engine().view().is_node_effectively_visible(child));
            assert!(!c.engine().needs_tick());
        });
    });
}

#[gpui::test]
fn viewport_settled_and_moving_signals_cover_pan_animation_wheel_debounce_and_doc_swap(
    cx: &mut TestAppContext,
) {
    let mut graph = Graph::new();
    graph.add_node(
        Node::new("card", CanvasPoint::new(160.0, 120.0), ())
            .with_sizing(NodeSizing::fixed(180.0, 90.0)),
    );
    let store = cx.new(|_| GraphStore::new(graph));

    let observed_moving = Rc::new(Cell::new(false));
    let observed_moving_ref = observed_moving.clone();
    let renderer = node_renderer(move |_: &Entity<GraphStore>, ctx, _, _| {
        observed_moving_ref.set(ctx.is_viewport_moving);
        div().size_full()
    });

    let mut profile = jellyflow::CanvasProfile::default();
    // Exercise the one-shot debounce independently of the wheel spring.
    profile.motion.wheel_zoom_smoothing = None;
    profile.scene.compact_zoom = Some(0.55);
    profile.scene.overview_zoom = Some(0.28);
    let (_window, mut vcx, canvas) = mount_canvas(cx, {
        let store = store.clone();
        move |cx| {
            FlowCanvas::new("viewport-settled-canvas", store, renderer, cx)
                .with_profile(profile)
                .with_viewport_settle_delay(Duration::from_millis(150))
        }
    });

    let settled_events: Rc<
        RefCell<Vec<(ViewportTransform, jellyflow::ViewSize, jellyflow::NodeLod)>>,
    > = Rc::new(RefCell::new(Vec::new()));
    vcx.update(|_, cx| {
        cx.set_reduce_motion(false);
        let settled_events = settled_events.clone();
        cx.subscribe(&canvas, move |_, event, _| {
            if let FlowCanvasEvent::ViewportSettled {
                viewport,
                viewport_size,
                lod,
            } = *event
            {
                settled_events
                    .borrow_mut()
                    .push((viewport, viewport_size, lod));
            }
        })
        .detach();
    });

    // 1. Initial mount is calm: no spurious ViewportSettled, not moving, Full LOD.
    assert!(settled_events.borrow().is_empty());
    assert!(!vcx.read(|cx| canvas.read(cx).is_viewport_moving()));
    assert_eq!(
        vcx.read(|cx| canvas.read(cx).lod()),
        jellyflow::NodeLod::Full
    );
    assert!(!observed_moving.get());

    // 2. Zero-pixel middle-mouse press+release does not emit ViewportSettled.
    let pan_start = point(px(500.0), px(340.0));
    vcx.simulate_mouse_down(pan_start, MouseButton::Middle, Modifiers::default());
    vcx.simulate_mouse_up(pan_start, MouseButton::Middle, Modifiers::default());
    assert!(settled_events.borrow().is_empty());

    // 3. Real pan drag marks moving during drag and settles at 0ms on mouse-up.
    vcx.simulate_mouse_down(pan_start, MouseButton::Middle, Modifiers::default());
    vcx.simulate_mouse_move(
        point(px(620.0), px(390.0)),
        Some(MouseButton::Middle),
        Modifiers::default(),
    );
    vcx.refresh().unwrap();
    assert!(vcx.read(|cx| canvas.read(cx).is_viewport_moving()));
    assert!(observed_moving.get());
    assert!(settled_events.borrow().is_empty());

    vcx.simulate_mouse_up(
        point(px(620.0), px(390.0)),
        MouseButton::Middle,
        Modifiers::default(),
    );
    assert_eq!(settled_events.borrow().len(), 1);
    assert!(!vcx.read(|cx| canvas.read(cx).is_viewport_moving()));
    vcx.refresh().unwrap();
    assert!(!observed_moving.get());
    let (pan_vp, pan_size, pan_lod) = settled_events.borrow()[0];
    assert_eq!(pan_vp, vcx.read(|cx| canvas.read(cx).viewport()));
    assert!(pan_size.is_positive_finite());
    assert_eq!(pan_lod, jellyflow::NodeLod::Full);

    // 4. Smooth camera animation settles on the exact completion tick with updated LOD.
    vcx.update(|window, cx| {
        canvas.update(cx, |c, cx| {
            c.set_zoom(0.45, Some(ViewportTransition::FAST), window, cx);
        });
    });
    assert!(vcx.read(|cx| canvas.read(cx).is_viewport_moving()));
    assert_eq!(settled_events.borrow().len(), 1);
    for _ in 0..32 {
        if !vcx.read(|cx| canvas.read(cx).engine().needs_tick()) {
            break;
        }
        vcx.executor().advance_clock(Duration::from_millis(16));
        assert!(vcx.update(|window, cx| window.simulate_next_frame(cx)) > 0);
    }
    assert!(!vcx.read(|cx| canvas.read(cx).is_viewport_moving()));
    assert_eq!(settled_events.borrow().len(), 2);
    assert_eq!(settled_events.borrow()[1].2, jellyflow::NodeLod::Compact);

    // 5. Wheel zoom burst debounces cleanly; unrelated hover does NOT fire settle early.
    let wheel = gpui::ScrollEvent {
        position: point(px(450.0), px(320.0)),
        delta: gpui::ScrollDelta::Lines(point(0.0, -3.0)),
        modifiers: Modifiers::default(),
        touch_phase: gpui::TouchPhase::Moved,
        source: gpui::ScrollSource::default(),
    };
    vcx.simulate_event(wheel.clone());
    vcx.refresh().unwrap();
    assert!(vcx.read(|cx| canvas.read(cx).is_viewport_moving()));
    assert!(observed_moving.get());
    assert_eq!(settled_events.borrow().len(), 2);

    vcx.executor().advance_clock(Duration::from_millis(60));
    vcx.simulate_mouse_move(point(px(460.0), px(325.0)), None, Modifiers::default());
    assert_eq!(
        settled_events.borrow().len(),
        2,
        "unrelated pointer move during wheel debounce must not settle early"
    );
    assert!(vcx.read(|cx| canvas.read(cx).is_viewport_moving()));

    // A second wheel tick resets the 150ms quiescence timer.
    vcx.simulate_event(wheel.clone());
    vcx.executor().advance_clock(Duration::from_millis(100));
    assert_eq!(settled_events.borrow().len(), 2);
    assert!(vcx.read(|cx| canvas.read(cx).is_viewport_moving()));

    // Advancing past the remaining 50ms fires ViewportSettled exactly once and clears moving state.
    vcx.executor().advance_clock(Duration::from_millis(60));
    vcx.run_until_parked();
    vcx.refresh().unwrap();
    assert_eq!(settled_events.borrow().len(), 3);
    assert!(!vcx.read(|cx| canvas.read(cx).is_viewport_moving()));
    assert!(!observed_moving.get());
    assert_eq!(
        settled_events.borrow()[2].0,
        vcx.read(|cx| canvas.read(cx).viewport())
    );

    // Both a new ID and a fresh instance of the same document cancel pending settlement.
    for reload in [true, false] {
        vcx.simulate_event(wheel.clone());
        assert!(vcx.read(|cx| canvas.read(cx).is_viewport_moving()));
        vcx.update(|_, cx| {
            store.update(cx, |s, cx| {
                if reload {
                    s.reload_graph(s.graph().clone()).unwrap();
                } else {
                    *s = GraphStore::new(Graph::new());
                }
                cx.notify();
            });
        });
        vcx.executor().advance_clock(Duration::from_millis(300));
        vcx.run_until_parked();
        assert_eq!(settled_events.borrow().len(), 3);
        assert!(!vcx.read(|cx| canvas.read(cx).is_viewport_moving()));
    }
}

#[gpui::test]
fn reveals_preserve_keyboard_focus_and_world_shift_settles_only_on_change(cx: &mut TestAppContext) {
    use jellyflow::{CanvasRect, CanvasSize, NodeLod};
    use jellyflow_gpui::{
        RevealOptions, RevealPlan, RevealRestore, RevealTarget, RevealZoomPolicy,
    };
    let mut graph = Graph::new();
    let parent =
        graph.add_node(Node::new("parent", CanvasPoint::new(80., 100.), ()).with_collapsed(true));
    let child = graph.add_node(
        Node::new("child", CanvasPoint::new(1700., 80.), ()).with_branch_parent(parent, 0),
    );
    let store = cx.new(|_| GraphStore::new(graph));
    let canvas = cx.new(|cx| {
        FlowCanvas::new(
            "reveal",
            store,
            node_renderer(|_, _, _, _| div().size_full()),
            cx,
        )
    });
    let (_, mut vcx, focus) = mount_with_side_pane(cx, canvas.clone());
    vcx.update(|window, cx| {
        window.focus(&focus, cx);
        canvas.update(cx, |c, cx| {
            let before = c.viewport();
            let opts = RevealOptions::default().with_zoom_policy(RevealZoomPolicy::Preserve);
            assert!(
                c.reveal_node(child, opts.with_allow_unfold(false), None, cx)
                    .is_none()
            );
            let plan: RevealPlan = c.reveal_node(child, opts, None, cx).unwrap();
            assert!(plan.moved);
            assert_eq!(plan.unfolded_ancestors, [parent]);
            assert_eq!(c.viewport(), plan.target_viewport);
            assert!(!c.engine().view().is_collapsed(parent));
            let restore: RevealRestore = plan.restore;
            c.restore_reveal(&restore, None, cx);
            assert!(c.engine().view().is_collapsed(parent));
            assert_eq!(c.viewport(), before);
            let target = RevealTarget::CanvasRect(CanvasRect::new(
                CanvasPoint::new(100., 100.),
                CanvasSize::new(50., 50.),
            ));
            assert!(!c.reveal_target(target, opts, None, cx).unwrap().moved);
            assert!(c.set_node_lod_override(parent, Some(NodeLod::Compact), cx));
            assert!(!c.set_node_lod_override(parent, Some(NodeLod::Compact), cx));
            assert_eq!(
                c.engine().view().node_lod_override(parent),
                Some(NodeLod::Compact)
            );
            c.clear_node_lod_overrides(cx);
            assert_eq!(c.engine().view().node_lod_override(parent), None);
        });
    });
    vcx.refresh().unwrap();
    let settled = Rc::new(Cell::new(0));
    vcx.update(|window, cx| {
        assert!(focus.is_focused(window));
        let events = settled.clone();
        cx.subscribe(&canvas, move |_, event, _| {
            if matches!(event, FlowCanvasEvent::ViewportSettled { .. }) {
                events.set(events.get() + 1);
            }
        })
        .detach();
        canvas.update(cx, |c, cx| {
            let before = c.viewport();
            let shift = CanvasPoint::new(15., -30.);
            c.compensate_world_shift(shift, cx);
            c.compensate_world_shift(CanvasPoint::default(), cx);
            assert_eq!(c.viewport().pan, before.pan - shift);
            assert!(!c.engine().needs_tick());
        });
    });
    assert_eq!(settled.get(), 1);
}

#[gpui::test]
fn canvas_bookmarks_round_trip_through_view_state_and_clear_on_switch(cx: &mut TestAppContext) {
    let mut graph: Graph = Graph::new();
    let node = graph.add_node(Node::new("topic", CanvasPoint::new(120., 80.), ()));
    let store = cx.new(|_| GraphStore::new(graph));
    let (_, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new(
            "bookmarks",
            store,
            node_renderer(|_, _, _, _| div().size_full()),
            cx,
        )
    });
    vcx.update(|w, cx| {
        canvas.update(cx, |c, cx| {
            c.set_focus_root(Some(node), false, w, cx);
            c.save_bookmark("topic", cx);
            let state = c.engine().view().save_state();
            assert_eq!(state.bookmarks.len(), 1);
            assert_eq!(state.bookmarks[0].focus_root, Some(node));
            assert!(c.remove_bookmark("topic", cx));
            assert!(c.engine().bookmarks().is_empty());
            c.engine_mut()
                .restore_view_state(c.source().read(cx), state.clone());
            assert_eq!(&*c.bookmarks(), state.bookmarks.as_slice());
            assert_eq!(c.bookmark("topic").as_deref(), state.bookmarks.first());
            c.source().update(cx, |store, cx| {
                *store = GraphStore::new(Graph::new());
                cx.notify();
            });
            c.sync_now(cx);
            assert!(c.bookmarks().is_empty());
            assert!(c.engine().view().save_state().bookmarks.is_empty());
        })
    });
}

#[gpui::test]
fn direct_camera_changes_settle_once_and_preview_history_survives_scrubbing(
    cx: &mut TestAppContext,
) {
    let mut graph: Graph = Graph::new();
    graph.add_node(
        Node::new("topic", CanvasPoint::new(100., 100.), ())
            .with_sizing(NodeSizing::fixed(140., 80.)),
    );
    let store = cx.new(|_| GraphStore::new(graph));
    let (_, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new(
            "preview",
            store,
            node_renderer(|_, _, _, _| div().size_full()),
            cx,
        )
    });
    let observed = Rc::new(RefCell::new(Vec::new()));
    let target = ViewportTransform::new(CanvasPoint::new(15., 25.), 1.5).unwrap();
    vcx.update(|_, cx| {
        let events = observed.clone();
        cx.subscribe(&canvas, move |_, event, _| {
            if let FlowCanvasEvent::ViewportSettled { viewport, .. } = event {
                events.borrow_mut().push(*viewport);
            }
        })
        .detach();
        canvas.update(cx, |c, cx| {
            c.engine_mut().set_viewport(target);
            cx.notify();
        });
    });
    vcx.refresh().unwrap();
    vcx.refresh().unwrap();
    assert_eq!(*observed.borrow(), [target]);
    vcx.update(|w, cx| {
        canvas.update(cx, |c, cx| {
            let scrub = ViewportTransform::new(CanvasPoint::new(55., 5.), 0.8).unwrap();
            assert!(c.begin_camera_preview(cx));
            assert!(c.is_camera_preview_active());
            c.preview_viewport(scrub, w, cx);
            assert_eq!(c.viewport(), scrub);
            c.cancel_camera_preview(None, w, cx);
            assert_eq!(c.viewport(), target);
            assert!(c.begin_camera_preview(cx));
            c.preview_viewport(ViewportTransform::default(), w, cx);
            c.preview_viewport(scrub, w, cx);
            c.commit_camera_preview(None, w, cx);
            assert!(!c.is_camera_preview_active());
            c.navigate_back(None, w, cx);
            assert_eq!(c.viewport(), target);
            c.save_bookmark("current", cx);
            c.reset_profile_preserving_view(jellyflow::CanvasProfile::mindmap(), cx);
            assert_eq!(c.viewport(), target);
            assert!(c.bookmark("current").is_some());
            let panel = c.minimap_bounds();
            assert!(c.fit_content_avoiding_panel(panel, 20., None, w, cx));
        })
    });
}

#[gpui::test]
fn branch_orientation_preserves_motion_and_minimap_fit_reads_the_os_preference(
    cx: &mut TestAppContext,
) {
    use jellyflow::{BranchLayoutMode, GraphSource, fit_viewport_avoiding_panel};

    let mut graph: Graph = Graph::new();
    graph.add_node(
        Node::new("topic", CanvasPoint::new(100., 100.), ())
            .with_sizing(NodeSizing::fixed(600., 400.)),
    );
    let store = cx.new(|_| GraphStore::new(graph));
    let (_, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new("minimap-fit", store, node_renderer(|_, _, _, _| div()), cx)
    });
    let transition = Some(ViewportTransition::millis(250));
    vcx.update(|window, cx| {
        cx.set_reduce_motion(false);
        canvas.update(cx, |c, cx| {
            c.set_zoom(1.5, transition, window, cx);
            assert!(c.engine().needs_tick());
            c.set_branch_layout_mode(BranchLayoutMode::TopDown, cx);
            assert_eq!(c.profile().drop.orientation, BranchLayoutMode::TopDown);
            assert!(c.engine().needs_tick());
        });

        cx.set_reduce_motion(true);
        canvas.update(cx, |c, cx| {
            let panel = c.minimap_bounds().unwrap();
            let viewport_size = c.viewport_size();
            let camera = c.profile().camera;
            let content = c.with_engine_mut(cx, |engine, source| {
                assert!(engine.reduce_motion() && !engine.needs_tick());
                assert_eq!(source.node_count(), 1);
                engine.view().content_bounds(source, false).unwrap()
            });
            let expected = fit_viewport_avoiding_panel(
                content,
                viewport_size,
                camera.safe_insets,
                Some(panel),
                20.,
                camera.zoom_range.min(),
                camera.zoom_range.max(),
                camera.constraints,
            )
            .unwrap();
            assert!(c.fit_content_avoiding_minimap(20., transition, window, cx));
            assert_eq!(c.viewport(), expected);
            assert!(!c.engine().needs_tick());
        });
    });
}

#[gpui::test]
fn deleted_bookmark_root_does_not_change_focus_or_camera(cx: &mut TestAppContext) {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(Node::new("a", CanvasPoint::default(), ()));
    let b = graph.add_node(Node::new("b", CanvasPoint::new(600., 300.), ()));
    let source = cx.new(|_| GraphStore::new(graph));
    let (_, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new(
            "deleted-root",
            source,
            node_renderer(|_, _, _, _| div().size(px(100.))),
            cx,
        )
    });
    vcx.update(|w, cx| {
        canvas.update(cx, |c, cx| {
            c.set_focus_root(Some(a), false, w, cx);
            c.save_bookmark("a", cx);
            c.set_focus_root(Some(b), false, w, cx);
            c.fit_view(20., None, w, cx);
            let before = c.viewport();
            c.source().update(cx, |store, cx| {
                store.delete([a], []);
                cx.notify();
            });
            c.sync_now(cx);
            assert!(!c.goto_bookmark("a", None, w, cx));
            assert_eq!(c.engine().view().focus_root(), Some(b));
            assert_eq!(c.viewport(), before);
        })
    });
}
