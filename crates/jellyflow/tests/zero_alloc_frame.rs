//! Counting allocator confined to this standalone test binary. Library code stays safe.
use jellyflow::*;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
thread_local! {static ALLOCS:Cell<usize>=const{Cell::new(0)};}
struct Counter;
#[global_allocator]
static ALLOCATOR: Counter = Counter;
fn count() {
    let _ = ALLOCS.try_with(|c| c.set(c.get() + 1));
}
// SAFETY: all pointers and layouts are forwarded unchanged to the system allocator.
unsafe impl GlobalAlloc for Counter {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        count();
        unsafe { System.alloc(l) }
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        count();
        unsafe { System.alloc_zeroed(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, size: usize) -> *mut u8 {
        count();
        unsafe { System.realloc(p, l, size) }
    }
}
fn allocations(f: impl FnOnce()) -> usize {
    ALLOCS.with(|c| {
        c.set(0);
        f();
        c.get()
    })
}
fn node_at(x: f32, y: f32) -> Node {
    Node::new("n", CanvasPoint::new(x, y), ())
}

#[test]
fn live_visibility_reuses_moving_hull_buffers() {
    let mut graph: Graph = Graph::new();
    let owner = graph.add_node(Node::container_frame(
        "owner",
        CanvasRect::new(CanvasPoint::new(500., 500.), CanvasSize::new(400., 300.)),
        (),
    ));
    let child = graph.add_node(
        node_at(200., 50.)
            .with_fixed_size(CanvasSize::new(100., 60.))
            .with_container(owner),
    );
    let mut view = CanvasView::new();
    view.sync_graph(&graph);
    view.set_container_hull(owner, Some(HullOptions::new(24., 4.)));
    let area = ViewRect::new(ViewPoint::default(), ViewSize::new(100., 100.));
    let mut live = InteractionPresentation::default();
    live.dragging_nodes.insert(child);
    for i in 0..32 {
        let visible = i % 2 == 0;
        live.drag_delta = CanvasPoint::new(if visible { -95. } else { 100. }, 0.);
        let n = allocations(|| {
            assert_eq!(
                view.has_live_visible_nodes(area, view.viewport(), &live),
                visible
            )
        });
        if i > 3 {
            assert_eq!(n, 0);
        }
    }
}

#[test]
fn default_keymap_and_idle_key_dispatch_are_allocation_free() {
    let mut engine = CanvasEngine::default();
    let graph: Graph = Graph::new();
    let mut store = GraphStore::new(graph);
    let mut ctx = InputContext::default();
    ctx.has_keyboard_focus = true;
    let mut effects = CanvasEffects::default();
    let base = engine.profile().bindings;
    let space = KeySample::new(LogicalKey::Space, Default::default());
    engine.dispatch_into(
        &mut store,
        CanvasInput::Key(space.with_pressed(false)),
        ctx,
        &mut effects,
    );
    assert_eq!(
        allocations(|| {
            let map = std::hint::black_box(KeymapOverrides::default());
            for sample in [
                KeySample::new(LogicalKey::Char('F'), Default::default()),
                KeySample::new(
                    LogicalKey::Char('v'),
                    ModifiersState::new(false, false, true, false, true),
                ),
                KeySample::new(LogicalKey::Char('?'), Default::default()),
                space,
                space.with_pressed(false),
                space.with_composing(true),
            ] {
                assert_eq!(map.resolve(base, sample), base.resolve(sample));
            }
            engine.set_keymap_overrides(map);
            for pressed in [true, false] {
                engine.dispatch_into(
                    &mut store,
                    CanvasInput::Key(space.with_pressed(pressed)),
                    ctx,
                    &mut effects,
                );
                assert!(effects.consumed);
            }
        }),
        0
    );
}

#[test]
fn warmed_frames_native_hits_and_input() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(Node::new("a", CanvasPoint::new(10., 10.), ()));
    let b = graph.add_node(Node::new("b", CanvasPoint::new(410., 110.), ()));
    graph.add_edge(Edge::between_nodes(a, b));
    let c = graph.add_node(node_at(10., 150.));
    let d = graph.add_node(node_at(410., 10.));
    graph.add_edge(Edge::between_nodes(c, d));
    let mut store = GraphStore::new(graph);
    let mut profile = CanvasProfile::default();
    profile.scene.edge_crossings = EdgeCrossingPolicy::Gap {
        width_px: 8.,
        max_crossings: 10,
    };
    let mut engine = CanvasEngine::new(profile);
    let mut mount = MountPlan::default();
    let mut frame = FramePlan::default();
    let mut hits = engine.take_frame_hits_scratch();
    let mut effects = CanvasEffects::default();
    let size = ViewSize::new(800., 600.);
    let measurement =
        NodeMeasurementRef::new(a, CanvasSize::new(100., 80.), PortMeasurementRef::Empty);
    let mut map = MiniMapScene::default();
    let panel = ViewRect::new(ViewPoint::new(580., 430.), ViewSize::new(200., 150.));
    engine.set_minimap_override(Some(Some(panel)), None);
    for i in 0..16 {
        let sample = PointerSample::new(
            ViewPoint::new(if i % 2 == 0 { 20. } else { 360. }, 40.),
            PointerButton::Left,
            Default::default(),
            size,
            i as f64,
            1,
        );
        let input = allocations(|| {
            engine.dispatch_into(
                &mut store,
                CanvasInput::PointerMove(sample),
                Default::default(),
                &mut effects,
            )
        });
        if i >= 6 {
            assert!(effects.events.iter().any(|event|matches!(event,CanvasEvent::HoverChanged{node,..} if *node==(i%2==0).then_some(a))));
        }
        let tick = allocations(|| engine.tick_into(&store, 0.016, &mut effects));
        let begin = allocations(|| engine.begin_frame_into(&store, size, &mut mount));
        let finish = allocations(|| {
            assert_eq!(
                engine.finish_frame_into(&store, &mut mount, &[measurement], &mut frame),
                FinishFrameStatus::Accepted
            )
        });
        let publish = allocations(|| {
            hits.clear();
            let r = frame.foreground_nodes[0].screen_rect();
            hits.push_adornment(a, 1, r);
            hits.push_overlay(OverlayId::new(9), panel, Some((a, r)));
            assert_eq!(
                engine.publish_frame_hits_reusing(&mut frame, &mut hits),
                PublishHitsOutcome::Published
            )
        });
        let minimap = allocations(|| {
            build_minimap_scene_into(
                &store,
                engine.view(),
                &frame.presentation,
                size,
                frame.minimap_projection.unwrap(),
                Default::default(),
                &mut map,
            )
        });
        if i >= 6 {
            assert_eq!(
                [input, tick, begin, finish, publish, minimap],
                [0; 6],
                "input tick begin finish publish minimap"
            )
        }
    }
}
#[test]
fn moving_and_stationary_labels_reuse_buckets() {
    let mut scratch = LabelLayoutScratch::default();
    let mut out = Vec::new();
    let viewport = ViewRect::new(ViewPoint::default(), ViewSize::new(9000., 800.));
    for i in 0..48 {
        let x = if i < 8 {
            100.
        } else {
            100. + (i % 16) as f32 * 512.
        };
        let labels = [EdgeLabelCandidate::new(ViewPoint::new(x, 100.), ViewSize::new(72., 25.)); 4];
        let n = allocations(|| scratch.resolve_into(viewport, &labels, &[], &mut out));
        assert_eq!(out.len(), 4);
        if i > 2 {
            assert_eq!(n, 0, "pass {i}")
        }
    }
}

#[test]
fn moving_card_and_camera_reuse_effects_and_snap_queries() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(node_at(100., 100.));
    let b = graph.add_node(node_at(490., 200.));
    graph.add_edge(Edge::between_nodes(a, b));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    let size = ViewSize::new(900., 600.);
    let mut m = MountPlan::default();
    let mut frame = FramePlan::default();
    let mut fx = CanvasEffects::default();
    let pointer = |x, y| {
        PointerSample::new(
            ViewPoint::new(x, y),
            PointerButton::Left,
            Default::default(),
            size,
            1.,
            1,
        )
    };
    engine.begin_frame_into(&store, size, &mut m);
    engine.finish_frame_into(&store, &mut m, &[], &mut frame);
    engine.dispatch_into(
        &mut store,
        CanvasInput::PointerDown(pointer(130., 140.)),
        Default::default(),
        &mut fx,
    );
    let regions = [CustomDropRegion::new(
        DropRegionId(23),
        CanvasRect::new(CanvasPoint::new(200., 230.), CanvasSize::new(160., 120.)),
    )];
    let mut scene = paint::DropPreviewScene::default();
    for i in 0..48 {
        if i == 24 {
            assert!(engine.set_custom_drop_regions(&regions));
        }
        let p = pointer(210. + i as f32, 240.);
        let input = allocations(|| {
            engine.dispatch_into(
                &mut store,
                CanvasInput::PointerMove(p),
                Default::default(),
                &mut fx,
            )
        });
        let tick = allocations(|| engine.tick_into(&store, 0.016, &mut fx));
        let begin = allocations(|| engine.begin_frame_into(&store, size, &mut m));
        let finish = allocations(|| {
            assert_eq!(
                engine.finish_frame_into(&store, &mut m, &[], &mut frame),
                FinishFrameStatus::Accepted
            )
        });
        assert_eq!(frame.presentation.dragging_nodes.len(), 1);
        if i >= 24 {
            let n = allocations(|| {
                assert!(!engine.set_custom_drop_regions(&regions));
                paint::build_drop_preview_primitives(
                    &frame,
                    &Default::default(),
                    &Default::default(),
                    &mut scene,
                );
                assert!(matches!(
                    scene.intent,
                    Some(DropIntent::CustomRegion { .. })
                ));
            });
            if i > 24 {
                assert_eq!(n, 0);
            }
        }
        if i > 6 {
            assert_eq!(
                [input, tick, begin, finish],
                [0; 4],
                "moving card input tick begin finish"
            )
        }
    }
    engine.dispatch_into(
        &mut store,
        CanvasInput::PointerCancel,
        Default::default(),
        &mut fx,
    );
    engine.animate_viewport_to(
        ViewportTransform::new(CanvasPoint::new(140., 40.), 1.2).unwrap(),
        ViewportTransition::millis(500),
    );
    for i in 0..20 {
        let n = allocations(|| engine.tick_into(&store, 0.016, &mut fx));
        if i > 3 {
            assert_eq!(n, 0, "animated camera tick")
        }
    }
}

#[test]
fn custom_tool_reuses_move_events_and_preserves_pressure_until_cancel() {
    let graph: Graph = Graph::new();
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    engine.set_tool_mode(ToolMode::Custom);
    let size = ViewSize::new(800., 600.);
    let mut out = CanvasEffects::default();
    let mut sample = PointerSample::new(
        ViewPoint::new(90., 100.),
        PointerButton::Left,
        Default::default(),
        size,
        1.,
        1,
    );
    for index in 0..12 {
        sample.view_pos.x += 1.;
        sample.pressure = Some(index.min(10) as f32 / 10.);
        let (input, phase) = match index {
            0 => (CanvasInput::PointerDown(sample), CustomPointerPhase::Down),
            11 => (CanvasInput::PointerCancel, CustomPointerPhase::Cancel),
            _ => (CanvasInput::PointerMove(sample), CustomPointerPhase::Move),
        };
        let count =
            allocations(|| engine.dispatch_into(&mut store, input, Default::default(), &mut out));
        let mut events = out.events.iter().filter_map(|event| match event {
            CanvasEvent::CustomPointer(p) => Some(p),
            _ => None,
        });
        let p = events.next().unwrap();
        assert_eq!((p.phase, p.pressure), (phase, sample.pressure));
        assert!(events.next().is_none());
        if (2..11).contains(&index) {
            assert_eq!(count, 0);
        }
    }
}
#[path = "zero_alloc_frame/crossings.rs"]
mod crossings;
#[path = "zero_alloc_frame/paint.rs"]
mod paint_workload;
#[path = "zero_alloc_frame/scenes.rs"]
mod scenes;
#[test]
fn deferred_waypoint_routes_keep_hits_labels_and_protocol_checks_allocation_free() {
    let mut g: Graph = Graph::new();
    let mut node = |x| g.add_node(node_at(x, 100.).with_fixed_size(CanvasSize::new(100., 60.)));
    let a = node(100.);
    let b = node(500.);
    let id = g.add_edge(
        Edge::between_nodes(a, b)
            .with_waypoints(vec![CanvasPoint::new(350., 300.)])
            .with_label("edge")
            .with_label_progress(0.25),
    );
    let s = GraphStore::new(g);
    let mut e = CanvasEngine::default();
    let policy = FrameBudgetPolicy {
        max_dirty_routes_per_frame: Some(0),
        ..Default::default()
    };
    e.set_frame_budget_policy(policy);
    let mut mount = MountPlan::default();
    let mut f = FramePlan::default();
    for i in 0..16 {
        let n = allocations(|| {
            assert!(!e.set_frame_budget_policy(policy));
            e.begin_frame_into(&s, ViewSize::new(800., 600.), &mut mount);
            assert_eq!(
                e.finish_frame_into(&s, &mut mount, &[], &mut f),
                FinishFrameStatus::Accepted
            );
            assert!(e.wake_demand().motion.deferred_routes);
            assert_eq!(e.frame_protocol_counters().unpublished_hit_frames, i);
            assert_eq!(f.stats.dirty_edges_resolved, 0);
            assert_eq!(f.edge_labels().len(), 1);
            assert_eq!(
                f.hit_plan.pick(e.view(), &s, ViewPoint::new(350., 130.)),
                HitTarget::Edge(id)
            );
        });
        if i > 5 {
            assert_eq!(n, 0);
        }
    }
    e.set_frame_budget_policy(FrameBudgetPolicy::default());
    e.begin_frame_into(&s, ViewSize::new(800., 600.), &mut mount);
    e.finish_frame_into(&s, &mut mount, &[], &mut f);
    assert!(e.view().edge_route(id).is_some());
    assert!(!e.tick_breakdown().deferred_routes);
}
#[test]
fn handle_wire_creation_preserves_pinned_and_floating_policy_without_allocations() {
    for mode in [
        NodeConnectAnchorMode::PinHandleSide,
        NodeConnectAnchorMode::Floating(jellyflow::FloatingStrategy::NearestSide),
    ] {
        let mut g: Graph = Graph::new();
        let id = g.add_node(node_at(180., 100.).with_fixed_size(CanvasSize::new(100., 60.)));
        let mut s = GraphStore::new(g);
        let mut profile = CanvasProfile::default();
        profile.connection.node_connect_handle_visibility =
            jellyflow::NodeConnectHandleVisibility::HoveredOrSelected;
        profile.connection.small_card_retreat_extent_px = 0.;
        profile.connection.node_connect_anchor_mode = mode;
        profile.connection.empty_wire_drop = EmptyWireDropPolicy::EmitWireDrop;
        let mut e = CanvasEngine::new(profile);
        e.select_node(&s, Some(id));
        let size = ViewSize::new(800., 600.);
        let m = e.begin_frame(&s, size);
        let f = e.finish_frame(&s, m, []);
        let handle = f
            .connect_handles()
            .iter()
            .find(|h| h.side == HandlePosition::Bottom)
            .unwrap();
        let sample =
            |p| PointerSample::new(p, PointerButton::Left, Default::default(), size, 1., 1);
        let end = sample(ViewPoint::new(230., 380.));
        e.dispatch(
            &mut s,
            CanvasInput::PointerDown(sample(handle.screen_pos)),
            Default::default(),
        );
        e.dispatch(&mut s, CanvasInput::PointerMove(end), Default::default());
        let fx = e.dispatch(&mut s, CanvasInput::PointerUp(end), Default::default());
        let drop = fx
            .events
            .iter()
            .find_map(|ev| {
                if let CanvasEvent::WireDropped(d) = ev {
                    Some(d)
                } else {
                    None
                }
            })
            .unwrap();
        assert_eq!(
            allocations(|| {
                let p = plan_wire_drop_creation(&s, e.view(), drop, Default::default()).unwrap();
                assert_eq!(p.existing_node, id);
                assert!(p.existing_is_source && p.existing_port.is_none());
                assert_eq!(
                    p.anchor_on_existing,
                    profile
                        .connection
                        .resolve_node_handle_anchor(HandlePosition::Bottom, p.edge_kind)
                );
                assert_eq!(
                    p.anchor_on_new,
                    profile
                        .connection
                        .resolve_node_handle_anchor(HandlePosition::Top, p.edge_kind)
                );
                assert!(p.position.y > drop.canvas_pos.y);
            }),
            0
        );
    }
}

#[test]
fn multi_selected_group_resize_chrome_is_allocation_free() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(node_at(80., 80.).with_fixed_size(CanvasSize::new(100., 60.)));
    let b = g.add_node(node_at(260., 140.).with_fixed_size(CanvasSize::new(120., 70.)));
    let c = g.add_node(node_at(160., 280.).with_fixed_size(CanvasSize::new(90., 50.)));
    let store = GraphStore::new(g).with_policy(GraphPolicy::default().with_resizable(true));
    let mut engine = CanvasEngine::default();
    engine.set_selection(
        &store,
        Selection {
            nodes: [a, b, c].into_iter().collect(),
            ..Selection::default()
        },
    );
    let size = ViewSize::new(800., 600.);
    let mut mount = MountPlan::default();
    let mut frame = FramePlan::default();
    for i in 0..16 {
        let begin = allocations(|| engine.begin_frame_into(&store, size, &mut mount));
        let finish = allocations(|| {
            assert_eq!(
                engine.finish_frame_into(&store, &mut mount, &[], &mut frame),
                FinishFrameStatus::Accepted
            )
        });
        assert!(frame.group_resize_bounds.is_some());
        assert!(!frame.group_resize_handles().is_empty());
        if i >= 6 {
            assert_eq!(
                [begin, finish],
                [0, 0],
                "multi-selected group resize chrome allocated on frame {i}"
            );
        }
    }
}

#[test]
fn active_group_resize_drag_with_selected_edge_and_offscreen_dirty_edges_is_allocation_free() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(node_at(80., 80.).with_fixed_size(CanvasSize::new(100., 60.)));
    let b = g.add_node(node_at(260., 140.).with_fixed_size(CanvasSize::new(120., 70.)));
    let c = g.add_node(node_at(160., 280.).with_fixed_size(CanvasSize::new(90., 50.)));
    let e_sel = g.add_edge(Edge::between_nodes(a, b));
    let o1 = g.add_node(node_at(4000., 4000.).with_fixed_size(CanvasSize::new(100., 60.)));
    let o2 = g.add_node(node_at(4400., 4000.).with_fixed_size(CanvasSize::new(100., 60.)));
    let _e_off = g.add_edge(Edge::between_nodes(o1, o2));

    let mut store = GraphStore::new(g).with_policy(GraphPolicy::default().with_resizable(true));
    let mut profile = CanvasProfile::default();
    profile.gestures.alignment_snap_px = None;
    let mut engine = CanvasEngine::new(profile);
    engine.set_selection(
        &store,
        Selection {
            nodes: [a, b, c].into_iter().collect(),
            edges: [e_sel].into_iter().collect(),
            ..Selection::default()
        },
    );
    let size = ViewSize::new(800., 600.);
    let mut mount = MountPlan::default();
    let mut frame = FramePlan::default();
    let mut fx = CanvasEffects::default();
    engine.begin_frame_into(&store, size, &mut mount);
    assert_eq!(
        engine.finish_frame_into(&store, &mut mount, &[], &mut frame),
        FinishFrameStatus::Accepted
    );
    let handle = frame
        .group_resize_handles()
        .iter()
        .find(|h| h.handle == ResizeHandle::BottomRight)
        .expect("BottomRight group resize handle")
        .screen_pos;
    let sample = |p| PointerSample::new(p, PointerButton::Left, Default::default(), size, 1., 1);
    engine.dispatch_into(
        &mut store,
        CanvasInput::PointerDown(sample(handle)),
        Default::default(),
        &mut fx,
    );
    for i in 0..16 {
        let p = ViewPoint::new(handle.x + 8. + i as f32 * 2., handle.y + 8. + i as f32 * 2.);
        let input = allocations(|| {
            engine.dispatch_into(
                &mut store,
                CanvasInput::PointerMove(sample(p)),
                Default::default(),
                &mut fx,
            );
        });
        let tick = allocations(|| engine.tick_into(&store, 0.016, &mut fx));
        let begin = allocations(|| engine.begin_frame_into(&store, size, &mut mount));
        let finish = allocations(|| {
            assert_eq!(
                engine.finish_frame_into(&store, &mut mount, &[], &mut frame),
                FinishFrameStatus::Accepted
            );
        });
        assert!(frame.presentation.group_resize.is_some());
        assert!(engine.view().selection().edges.contains(&e_sel));
        assert!(engine.diagnostics().dirty_edges > 0);
        if i >= 6 {
            assert_eq!(
                [input, tick, begin, finish],
                [0, 0, 0, 0],
                "active group resize drag + selected edge + offscreen dirty edge allocated on frame {i}"
            );
        }
    }
}

#[test]
fn minimap_drag_pointer_move_is_allocation_free() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(node_at(100., 100.).with_fixed_size(CanvasSize::new(100., 60.)));
    let b = g.add_node(node_at(500., 300.).with_fixed_size(CanvasSize::new(100., 60.)));
    g.add_edge(Edge::between_nodes(a, b));
    let mut store = GraphStore::new(g);
    let mut engine = CanvasEngine::default();
    let size = ViewSize::new(800., 600.);
    let panel = ViewRect::new(ViewPoint::new(580., 430.), ViewSize::new(200., 150.));
    engine.set_minimap_override(Some(Some(panel)), None);
    let mut mount = MountPlan::default();
    let mut frame = FramePlan::default();
    let mut fx = CanvasEffects::default();
    engine.begin_frame_into(&store, size, &mut mount);
    assert_eq!(
        engine.finish_frame_into(&store, &mut mount, &[], &mut frame),
        FinishFrameStatus::Accepted
    );
    let sample = |x, y| {
        PointerSample::new(
            ViewPoint::new(x, y),
            PointerButton::Left,
            Default::default(),
            size,
            1.,
            1,
        )
    };
    engine.dispatch_into(
        &mut store,
        CanvasInput::PointerDown(sample(640., 480.)),
        Default::default(),
        &mut fx,
    );
    assert!(engine.is_minimap_dragging());
    let start_pan = engine.viewport().pan;
    for i in 0..16 {
        let p = sample(642. + i as f32 * 3., 482. + i as f32 * 2.);
        let input = allocations(|| {
            engine.dispatch_into(
                &mut store,
                CanvasInput::PointerMove(p),
                Default::default(),
                &mut fx,
            );
        });
        assert!(
            fx.events
                .iter()
                .any(|e| matches!(e, CanvasEvent::ViewportChanged { .. }))
        );
        let tick = allocations(|| engine.tick_into(&store, 0.016, &mut fx));
        let begin = allocations(|| engine.begin_frame_into(&store, size, &mut mount));
        let finish = allocations(|| {
            assert_eq!(
                engine.finish_frame_into(&store, &mut mount, &[], &mut frame),
                FinishFrameStatus::Accepted
            );
        });
        if i >= 6 {
            assert_eq!(
                [input, tick, begin, finish],
                [0, 0, 0, 0],
                "minimap drag allocated on frame {i}"
            );
        }
    }
    assert_ne!(engine.viewport().pan, start_pan);
}

#[test]
fn single_and_group_resize_with_alignment_snap_are_allocation_free() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(
        node_at(80., 80.)
            .with_fixed_size(CanvasSize::new(100., 60.))
            .with_expand_container(true),
    );
    let b = g.add_node(node_at(260., 140.).with_fixed_size(CanvasSize::new(120., 70.)));
    let neighbor = g.add_node(node_at(520., 80.).with_fixed_size(CanvasSize::new(100., 60.)));
    g.add_edge(Edge::between_nodes(a, b));
    let mut store = GraphStore::new(g).with_policy(GraphPolicy::default().with_resizable(true));
    let mut profile = CanvasProfile::default();
    assert!(profile.gestures.alignment_snap_px.is_some());
    profile.gestures.alignment_snap_px = Some(8.0);
    let mut engine = CanvasEngine::new(profile);
    let size = ViewSize::new(900., 600.);
    let mut mount = MountPlan::default();
    let mut frame = FramePlan::default();
    let mut fx = CanvasEffects::default();
    let sample = |p| PointerSample::new(p, PointerButton::Left, Default::default(), size, 1., 1);

    // 1. Single-node resize with alignment_snap_px = Some(8.0) and expand_container = true.
    engine.select_node(&store, Some(a));
    engine.begin_frame_into(&store, size, &mut mount);
    assert_eq!(
        engine.finish_frame_into(&store, &mut mount, &[], &mut frame),
        FinishFrameStatus::Accepted
    );
    let handle = frame
        .resize_handles()
        .iter()
        .find(|h| h.node == a && h.handle == ResizeHandle::BottomRight)
        .expect("single resize handle")
        .screen_pos;
    engine.dispatch_into(
        &mut store,
        CanvasInput::PointerDown(sample(handle)),
        Default::default(),
        &mut fx,
    );
    for i in 0..16 {
        let p = ViewPoint::new(handle.x + 8. + i as f32 * 2., handle.y + 8. + i as f32 * 2.);
        let input = allocations(|| {
            engine.dispatch_into(
                &mut store,
                CanvasInput::PointerMove(sample(p)),
                Default::default(),
                &mut fx,
            );
        });
        let tick = allocations(|| engine.tick_into(&store, 0.016, &mut fx));
        let begin = allocations(|| engine.begin_frame_into(&store, size, &mut mount));
        let finish = allocations(|| {
            assert_eq!(
                engine.finish_frame_into(&store, &mut mount, &[], &mut frame),
                FinishFrameStatus::Accepted
            );
        });
        assert!(frame.presentation.resizing_node.is_some());
        if i >= 6 {
            assert_eq!(
                [input, tick, begin, finish],
                [0, 0, 0, 0],
                "single resize with alignment snap allocated on frame {i}"
            );
        }
    }
    engine.dispatch_into(
        &mut store,
        CanvasInput::PointerCancel,
        Default::default(),
        &mut fx,
    );

    // 2. Group resize with default alignment_snap_px = Some(8.0).
    let _ = neighbor;
    engine.set_selection(
        &store,
        Selection {
            nodes: [a, b].into_iter().collect(),
            ..Selection::default()
        },
    );
    engine.begin_frame_into(&store, size, &mut mount);
    assert_eq!(
        engine.finish_frame_into(&store, &mut mount, &[], &mut frame),
        FinishFrameStatus::Accepted
    );
    let group_handle = frame
        .group_resize_handles()
        .iter()
        .find(|h| h.handle == ResizeHandle::BottomRight)
        .expect("group resize handle")
        .screen_pos;
    engine.dispatch_into(
        &mut store,
        CanvasInput::PointerDown(sample(group_handle)),
        Default::default(),
        &mut fx,
    );
    for i in 0..16 {
        let p = ViewPoint::new(
            group_handle.x + 8. + i as f32 * 2.,
            group_handle.y + 8. + i as f32 * 2.,
        );
        let input = allocations(|| {
            engine.dispatch_into(
                &mut store,
                CanvasInput::PointerMove(sample(p)),
                Default::default(),
                &mut fx,
            );
        });
        let tick = allocations(|| engine.tick_into(&store, 0.016, &mut fx));
        let begin = allocations(|| engine.begin_frame_into(&store, size, &mut mount));
        let finish = allocations(|| {
            assert_eq!(
                engine.finish_frame_into(&store, &mut mount, &[], &mut frame),
                FinishFrameStatus::Accepted
            );
        });
        assert!(frame.presentation.group_resize.is_some());
        if i >= 6 {
            assert_eq!(
                [input, tick, begin, finish],
                [0, 0, 0, 0],
                "group resize with alignment snap allocated on frame {i}"
            );
        }
    }
    engine.dispatch_into(
        &mut store,
        CanvasInput::PointerCancel,
        Default::default(),
        &mut fx,
    );

    // 3. NodeDrag on a freestanding node with `expand_container = true` must not allocate.
    engine.select_node(&store, Some(a));
    engine.begin_frame_into(&store, size, &mut mount);
    assert_eq!(
        engine.finish_frame_into(&store, &mut mount, &[], &mut frame),
        FinishFrameStatus::Accepted
    );
    engine.dispatch_into(
        &mut store,
        CanvasInput::PointerDown(sample(ViewPoint::new(120., 110.))),
        Default::default(),
        &mut fx,
    );
    for i in 0..16 {
        let p = ViewPoint::new(140. + i as f32 * 2., 130. + i as f32);
        let input = allocations(|| {
            engine.dispatch_into(
                &mut store,
                CanvasInput::PointerMove(sample(p)),
                Default::default(),
                &mut fx,
            );
        });
        let tick = allocations(|| engine.tick_into(&store, 0.016, &mut fx));
        let begin = allocations(|| engine.begin_frame_into(&store, size, &mut mount));
        let finish = allocations(|| {
            assert_eq!(
                engine.finish_frame_into(&store, &mut mount, &[], &mut frame),
                FinishFrameStatus::Accepted
            );
        });
        assert_eq!(frame.presentation.dragging_nodes.len(), 1);
        if i >= 6 {
            assert_eq!(
                [input, tick, begin, finish],
                [0, 0, 0, 0],
                "node drag with expand_container=true allocated on frame {i}"
            );
        }
    }
}

#[test]
fn edge_bend_drag_pointer_move_is_allocation_free() {
    for route in [
        EdgeRoute::bezier(),
        EdgeRoute::arc(0.25),
        EdgeRoute::orthogonal(),
        EdgeRoute::smooth_step(),
    ] {
        let mut g: Graph = Graph::new();
        let a = g.add_node(node_at(100., 160.).with_fixed_size(CanvasSize::new(100., 60.)));
        let b = g.add_node(node_at(480., 160.).with_fixed_size(CanvasSize::new(100., 60.)));
        let e = g.add_edge(Edge::between_nodes(a, b).with_route(route));
        let mut store = GraphStore::new(g);
        let mut engine = CanvasEngine::default();
        engine.set_selection(
            &store,
            Selection {
                edges: [e].into_iter().collect(),
                ..Selection::default()
            },
        );
        let size = ViewSize::new(900., 600.);
        let mut mount = MountPlan::default();
        let mut frame = FramePlan::default();
        let mut fx = CanvasEffects::default();
        engine.begin_frame_into(&store, size, &mut mount);
        assert_eq!(
            engine.finish_frame_into(&store, &mut mount, &[], &mut frame),
            FinishFrameStatus::Accepted
        );
        let handle = frame
            .bend_handles()
            .iter()
            .find(|h| h.edge == e)
            .expect("bend handle")
            .screen_pos;
        let sample =
            |p| PointerSample::new(p, PointerButton::Left, Default::default(), size, 1., 1);
        engine.dispatch_into(
            &mut store,
            CanvasInput::PointerDown(sample(handle)),
            Default::default(),
            &mut fx,
        );
        for i in 0..16 {
            let p = ViewPoint::new(
                handle.x + 12. + i as f32 * 2.,
                handle.y + 30. + i as f32 * 2.,
            );
            let input = allocations(|| {
                engine.dispatch_into(
                    &mut store,
                    CanvasInput::PointerMove(sample(p)),
                    Default::default(),
                    &mut fx,
                );
            });
            let tick = allocations(|| engine.tick_into(&store, 0.016, &mut fx));
            let begin = allocations(|| engine.begin_frame_into(&store, size, &mut mount));
            let finish = allocations(|| {
                assert_eq!(
                    engine.finish_frame_into(&store, &mut mount, &[], &mut frame),
                    FinishFrameStatus::Accepted
                );
            });
            assert!(frame.presentation.bending_edge.is_some());
            if i >= 6 {
                assert_eq!(
                    [input, tick, begin, finish],
                    [0, 0, 0, 0],
                    "edge bend drag ({route:?}) allocated on frame {i}"
                );
            }
        }
    }
}

#[test]
fn node_anchored_connect_drag_pointer_move_is_allocation_free() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(node_at(120., 180.).with_fixed_size(CanvasSize::new(100., 60.)));
    let _b = g.add_node(node_at(460., 180.).with_fixed_size(CanvasSize::new(100., 60.)));
    let mut store = GraphStore::new(g);
    let mut profile = CanvasProfile::default();
    profile.connection.node_connect_handle_visibility =
        jellyflow::NodeConnectHandleVisibility::HoveredOrSelected;
    profile.connection.small_card_retreat_extent_px = 0.0;
    let mut engine = CanvasEngine::new(profile);
    engine.select_node(&store, Some(a));
    let size = ViewSize::new(900., 600.);
    let mut mount = MountPlan::default();
    let mut frame = FramePlan::default();
    let mut fx = CanvasEffects::default();
    engine.begin_frame_into(&store, size, &mut mount);
    assert_eq!(
        engine.finish_frame_into(&store, &mut mount, &[], &mut frame),
        FinishFrameStatus::Accepted
    );
    let handle = frame
        .connect_handles()
        .iter()
        .find(|h| h.node == a && h.side == HandlePosition::Right)
        .expect("right connect handle")
        .screen_pos;
    let sample = |p| PointerSample::new(p, PointerButton::Left, Default::default(), size, 1., 1);
    engine.dispatch_into(
        &mut store,
        CanvasInput::PointerDown(sample(handle)),
        Default::default(),
        &mut fx,
    );
    let mut hits = FrameHits::default();
    for i in 0..16 {
        // Oscillate near and onto target card `b` (x = 460..560) so `live_nodes_in_rect_into`
        // warms on early frames and steady-state moves exercise both proximity and snap paths.
        let p = ViewPoint::new(452. + (i % 4) as f32 * 4., 200. + (i % 3) as f32 * 3.);
        let input = allocations(|| {
            engine.dispatch_into(
                &mut store,
                CanvasInput::PointerMove(sample(p)),
                Default::default(),
                &mut fx,
            );
        });
        let tick = allocations(|| engine.tick_into(&store, 0.016, &mut fx));
        let begin = allocations(|| engine.begin_frame_into(&store, size, &mut mount));
        let finish = allocations(|| {
            assert_eq!(
                engine.finish_frame_into(&store, &mut mount, &[], &mut frame),
                FinishFrameStatus::Accepted
            );
        });
        let style_allocations = allocations(|| {
            hits.clear();
            hits.set_node_chrome_hint(
                a,
                NodeChromeHint {
                    corner_radius: Some(i as f32),
                },
            );
            let preview = frame.presentation.connection_preview.as_ref().unwrap();
            let target = EdgeStyleTarget::from_connection_preview(preview);
            assert_eq!(target.kind(), preview.kind);
            std::hint::black_box((target, target.preview_ports(), hits.node_chrome_hint(a)));
        });
        if i >= 6 {
            assert_eq!(style_allocations, 0);
        }
        assert!(frame.presentation.connection_preview.is_some());
        if i >= 6 {
            assert_eq!(
                [input, tick, begin, finish],
                [0, 0, 0, 0],
                "node-anchored connect drag allocated on frame {i}"
            );
        }
    }
}

#[test]
fn marquee_and_lasso_selection_pointer_move_are_allocation_free() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(node_at(160., 160.).with_fixed_size(CanvasSize::new(100., 60.)));
    let b = g.add_node(node_at(380., 160.).with_fixed_size(CanvasSize::new(100., 60.)));
    let c = g.add_node(node_at(600., 360.).with_fixed_size(CanvasSize::new(100., 60.)));
    g.add_edge(Edge::between_nodes(a, b));
    let mut store = GraphStore::new(g);
    let mut engine = CanvasEngine::default();
    let size = ViewSize::new(900., 600.);
    let mut mount = MountPlan::default();
    let mut frame = FramePlan::default();
    let mut fx = CanvasEffects::default();
    engine.begin_frame_into(&store, size, &mut mount);
    assert_eq!(
        engine.finish_frame_into(&store, &mut mount, &[], &mut frame),
        FinishFrameStatus::Accepted
    );
    let sample = |x, y, mods| {
        PointerSample::new(ViewPoint::new(x, y), PointerButton::Left, mods, size, 1., 1)
    };

    // 1. Marquee selection in Replace and Shift (Add) modes.
    for mods in [
        ModifiersState::default(),
        ModifiersState::new(true, false, false, false, false),
    ] {
        engine.select_node(&store, Some(c));
        engine.begin_frame_into(&store, size, &mut mount);
        assert_eq!(
            engine.finish_frame_into(&store, &mut mount, &[], &mut frame),
            FinishFrameStatus::Accepted
        );
        engine.dispatch_into(
            &mut store,
            CanvasInput::PointerDown(sample(100., 100., mods)),
            Default::default(),
            &mut fx,
        );
        for i in 0..16 {
            let p = sample(310. + i as f32 * 2., 260. + i as f32, mods);
            let input = allocations(|| {
                engine.dispatch_into(
                    &mut store,
                    CanvasInput::PointerMove(p),
                    Default::default(),
                    &mut fx,
                );
            });
            let tick = allocations(|| engine.tick_into(&store, 0.016, &mut fx));
            let begin = allocations(|| engine.begin_frame_into(&store, size, &mut mount));
            let finish = allocations(|| {
                assert_eq!(
                    engine.finish_frame_into(&store, &mut mount, &[], &mut frame),
                    FinishFrameStatus::Accepted
                );
            });
            assert!(frame.presentation.marquee_rect.is_some());
            assert!(engine.view().selection().nodes.contains(&a));
            if i >= 6 {
                assert_eq!(
                    [input, tick, begin, finish],
                    [0, 0, 0, 0],
                    "marquee selection ({mods:?}) allocated on frame {i}"
                );
            }
        }
        engine.dispatch_into(
            &mut store,
            CanvasInput::PointerCancel,
            Default::default(),
            &mut fx,
        );
    }

    // 2. Lasso selection in steady-state polygon sweep.
    engine.set_tool_mode(ToolMode::Lasso);
    engine.select_node(&store, Some(c));
    engine.begin_frame_into(&store, size, &mut mount);
    assert_eq!(
        engine.finish_frame_into(&store, &mut mount, &[], &mut frame),
        FinishFrameStatus::Accepted
    );
    let toggle = ModifiersState::new(false, false, true, false, true);
    engine.dispatch_into(
        &mut store,
        CanvasInput::PointerDown(sample(100., 100., toggle)),
        Default::default(),
        &mut fx,
    );
    // Warm the polygon enclosing `a` (and pre-grow `mount.presentation.lasso_polygon` past 16
    // points) before measuring steady-state zero-alloc sweeps along the outer rim.
    for (x, y) in [
        (320., 100.),
        (320., 160.),
        (320., 220.),
        (320., 280.),
        (260., 280.),
        (200., 280.),
        (140., 280.),
        (100., 280.),
    ] {
        engine.dispatch_into(
            &mut store,
            CanvasInput::PointerMove(sample(x, y, toggle)),
            Default::default(),
            &mut fx,
        );
        engine.begin_frame_into(&store, size, &mut mount);
        engine.finish_frame_into(&store, &mut mount, &[], &mut frame);
    }
    for i in 0..16 {
        let p = sample(100., 275. - i as f32 * 5., toggle);
        let input = allocations(|| {
            engine.dispatch_into(
                &mut store,
                CanvasInput::PointerMove(p),
                Default::default(),
                &mut fx,
            );
        });
        let tick = allocations(|| engine.tick_into(&store, 0.016, &mut fx));
        let begin = allocations(|| engine.begin_frame_into(&store, size, &mut mount));
        let finish = allocations(|| {
            assert_eq!(
                engine.finish_frame_into(&store, &mut mount, &[], &mut frame),
                FinishFrameStatus::Accepted
            );
        });
        assert!(!frame.presentation.lasso_polygon.is_empty());
        assert_eq!(input, 0, "lasso input allocated on frame {i}");
        if (10..16).contains(&i) {
            assert_eq!(
                [input, tick, begin, finish],
                [0, 0, 0, 0],
                "lasso selection allocated on frame {i}"
            );
        }
    }
}

#[test]
fn resolve_edge_ink_and_prepare_edge_stroke_into_are_allocation_free() {
    #[derive(Debug, Clone, Copy, PartialEq)]
    struct Rgba(f32, f32, f32, f32);
    let palette = EdgeInkPalette::new(Rgba(0.05, 0.05, 0.05, 1.0), Rgba(0.5, 0.5, 0.5, 1.0))
        .with_structural(Rgba(0.2, 0.4, 0.6, 1.0))
        .with_flow(Rgba(0.3, 0.5, 0.7, 1.0))
        .with_selected(Rgba(0.1, 0.7, 0.9, 1.0));
    let commands = [
        PathCommand::MoveTo(CanvasPoint::new(20.0, 80.0)),
        PathCommand::CubicTo {
            control1: CanvasPoint::new(140.0, 10.0),
            control2: CanvasPoint::new(260.0, 210.0),
            to: CanvasPoint::new(420.0, 120.0),
        },
    ];
    let viewport = ViewportTransform::default();
    let crossing_gaps = [EdgeCrossingGap::new(
        CanvasPoint::new(220.0, 105.0),
        0.5,
        12.0,
    )];
    let label_rects = [ViewRect::new(
        ViewPoint::new(190.0, 90.0),
        ViewSize::new(64.0, 24.0),
    )];
    let style = EdgeStyle::new()
        .with_gradient(Rgba(0.2, 0.6, 0.9, 1.0), Rgba(0.9, 0.4, 0.2, 1.0))
        .with_taper(4.0, 2.0)
        .with_markers(EdgeMarkerKind::Bar, EdgeMarkerKind::Arrow)
        .with_endpoint_backoff(2.0, 3.0)
        .with_label_knockout(4.0)
        .with_animated(true);
    let mut scratch = StrokeWalkScratch::default();
    for i in 0..16 {
        let count = allocations(|| {
            let input = EdgeInkInput::new(EdgeKind::Flow, style, viewport.zoom, 2.0)
                .with_role(EdgeVisualRole::Selected)
                .with_markers(EdgeMarkerKind::None, EdgeMarkerKind::Arrow, 2.5)
                .with_motion(false, f64::from(i) * 0.016);
            let ink = resolve_edge_ink(
                input,
                &palette,
                |c, a| Rgba(c.0, c.1, c.2, c.3 * a),
                |c| c.3 > 0.0,
            )
            .expect("resolved edge ink");
            let prepared = prepare_edge_stroke_into(
                &commands,
                viewport,
                &crossing_gaps,
                &label_rects,
                ink.stroke_prepare_options(),
                &mut scratch,
            )
            .expect("prepared edge stroke");
            assert!(ink.moving);
            assert!(prepared.total_length_px > 400.0);
            assert!(prepared.marker_poses[0].is_some());
            assert!(prepared.marker_poses[1].is_some());
            assert_eq!(scratch.gaps.len(), 1);
            assert_eq!(scratch.knockouts.len(), 1);
        });
        if i >= 2 {
            assert_eq!(
                count, 0,
                "resolve_edge_ink + prepare_edge_stroke_into allocated on iteration {i}"
            );
        }
    }
}

#[test]
fn finish_frame_measurements_into_and_frame_prepare_edge_stroke_are_allocation_free() {
    #[derive(Debug, Clone, Copy, PartialEq)]
    struct Rgba(f32, f32, f32, f32);

    let mut graph: Graph = Graph::new();
    let a = graph.add_node(node_at(60.0, 140.0));
    let b = graph.add_node(node_at(420.0, 140.0));
    let c = graph.add_node(node_at(240.0, 30.0));
    let d = graph.add_node(node_at(240.0, 260.0));
    let a_out = graph.add_port(Port::new(a, "out", PortDirection::Out));
    let b_in = graph.add_port(Port::new(b, "in", PortDirection::In));
    graph.add_edge(Edge::with_anchors(
        a,
        EdgeAnchor::port(a_out),
        b,
        EdgeAnchor::port(b_in),
        (),
    ));
    graph.add_edge(Edge::between_nodes(c, d));

    let store = GraphStore::new(graph);
    let mut profile = CanvasProfile::default();
    profile.scene.edge_crossings = EdgeCrossingPolicy::Gap {
        width_px: 10.0,
        max_crossings: 8,
    };
    let mut engine = CanvasEngine::new(profile);
    let viewport = ViewSize::new(900.0, 600.0);

    let measurements = vec![
        NodeMeasurement::new(
            a,
            CanvasSize::new(120.0, 64.0),
            PortMeasurement::Measured(vec![MeasuredPort {
                id: a_out,
                rect_in_node: CanvasRect::new(
                    CanvasPoint::new(112.0, 26.0),
                    CanvasSize::new(8.0, 12.0),
                ),
                side: HandlePosition::Right,
            }]),
        ),
        NodeMeasurement::new(
            b,
            CanvasSize::new(120.0, 64.0),
            PortMeasurement::Measured(vec![MeasuredPort {
                id: b_in,
                rect_in_node: CanvasRect::new(
                    CanvasPoint::new(0.0, 26.0),
                    CanvasSize::new(8.0, 12.0),
                ),
                side: HandlePosition::Left,
            }]),
        ),
        NodeMeasurement::new(c, CanvasSize::new(110.0, 56.0), PortMeasurement::Empty),
        NodeMeasurement::new(d, CanvasSize::new(110.0, 56.0), PortMeasurement::Empty),
    ];

    let palette = EdgeInkPalette::new(Rgba(0.05, 0.05, 0.05, 1.0), Rgba(0.6, 0.6, 0.6, 1.0))
        .with_flow(Rgba(0.2, 0.5, 0.9, 1.0));
    let style = EdgeStyle::new()
        .with_markers(EdgeMarkerKind::Bar, EdgeMarkerKind::ArrowClosed)
        .with_label_knockout(4.0);
    let label_rects = [ViewRect::new(
        ViewPoint::new(250.0, 156.0),
        ViewSize::new(56.0, 22.0),
    )];

    let mut mount = MountPlan::default();
    let mut frame = FramePlan::default();
    let mut scratch = StrokeWalkScratch::default();

    for i in 0..12 {
        let begin = allocations(|| engine.begin_frame_into(&store, viewport, &mut mount));
        let finish = allocations(|| {
            assert_eq!(
                engine.finish_frame_measurements_into(
                    &store,
                    &mut mount,
                    &measurements,
                    &mut frame
                ),
                FinishFrameStatus::Accepted
            );
        });
        let stroke = allocations(|| {
            let mut prepared_count = 0usize;
            for item in frame
                .edge_plan
                .resting_edges
                .iter()
                .chain(&frame.edge_plan.elevated_edges)
            {
                let input = EdgeInkInput::from_edge_item(
                    item,
                    &frame.presentation,
                    style,
                    frame.viewport.zoom,
                    2.0,
                );
                let ink = resolve_edge_ink(
                    input,
                    &palette,
                    |c, alpha| Rgba(c.0, c.1, c.2, c.3 * alpha),
                    |c| c.3 > 0.0,
                )
                .expect("resolved ink");
                let prepared = frame
                    .prepare_edge_stroke_into(
                        item,
                        engine.view(),
                        &label_rects,
                        ink.stroke_prepare_options(),
                        &mut scratch,
                    )
                    .expect("prepared frame edge stroke");
                assert!(prepared.total_length_px > 50.0);
                assert!(scratch.flatten_segments.is_empty());
                assert_eq!(scratch.knockouts.len(), 1);
                prepared_count += 1;
            }
            assert_eq!(prepared_count, 2);
        });
        if i >= 4 {
            assert_eq!(
                [begin, finish, stroke],
                [0, 0, 0],
                "finish_frame_measurements_into + FramePlan::prepare_edge_stroke_into allocated on frame {i}"
            );
        }
    }
}

#[test]
fn programmatic_zero_handle_connect_pointer_move_is_allocation_free() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(node_at(160., 160.).with_fixed_size(CanvasSize::new(120., 80.)));
    let b = g.add_node(node_at(460., 160.).with_fixed_size(CanvasSize::new(120., 80.)));
    let _c = g.add_node(node_at(460., 340.).with_fixed_size(CanvasSize::new(120., 80.)));
    let mut store = GraphStore::new(g);
    let mut profile = CanvasProfile::spatial_hypertext();
    profile.connection.show_node_connect_handles = false;
    let mut engine = CanvasEngine::new(profile);
    let size = ViewSize::new(900., 600.);
    let mut mount = MountPlan::default();
    let mut frame = FramePlan::default();
    let mut fx = CanvasEffects::default();
    engine.begin_frame_into(&store, size, &mut mount);
    assert_eq!(
        engine.finish_frame_into(&store, &mut mount, &[], &mut frame),
        FinishFrameStatus::Accepted
    );
    let _ = engine.begin_connect_from_node(&store, a, None);
    assert!(engine.is_connecting());
    let sample = |p| PointerSample::new(p, PointerButton::Left, Default::default(), size, 1., 1);
    for i in 0..16 {
        let p = ViewPoint::new(452. + (i % 4) as f32 * 4., 200. + (i % 3) as f32 * 3.);
        let input = allocations(|| {
            engine.dispatch_into(
                &mut store,
                CanvasInput::PointerMove(sample(p)),
                Default::default(),
                &mut fx,
            );
        });
        let render = allocations(|| {
            engine.begin_frame_into(&store, size, &mut mount);
            assert_eq!(
                engine.finish_frame_into(&store, &mut mount, &[], &mut frame),
                FinishFrameStatus::Accepted
            );
        });
        if i >= 6 {
            assert_eq!(
                (input, render),
                (0, 0),
                "programmatic zero-handle connect allocated on move {i}"
            );
        }
    }
    assert!(
        frame
            .presentation
            .connection_preview
            .as_ref()
            .and_then(|p| p.target.as_ref())
            .is_some_and(|(ep, d)| ep.node == b && d.is_allowed())
    );
}

#[test]
fn camera_sync_and_optical_handle_frames_reuse_scratch() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(
        node_at(160., 160.)
            .with_fixed_size(CanvasSize::new(120., 80.))
            .with_resizable(true),
    );
    let b = g.add_node(node_at(460., 160.).with_fixed_size(CanvasSize::new(120., 80.)));
    let edge = g.add_edge(Edge::between_nodes(a, b).with_route(EdgeRoute::workflow_bezier()));
    let mut store = GraphStore::new(g);
    let mut profile = CanvasProfile::workflow();
    profile.motion = MotionProfile::snappy();
    profile.connection.show_node_connect_handles = false;
    let mut engine = CanvasEngine::new(profile);
    let size = ViewSize::new(900., 600.);
    let mut mount = MountPlan::default();
    let mut frame = FramePlan::default();
    let mut fx = CanvasEffects::default();
    let mut selection = Selection::default();
    selection.nodes.insert(a);
    selection.edges.insert(edge);
    engine.set_selection(&store, selection);
    let mut render = |e: &mut CanvasEngine, s: &GraphStore, f: &mut FramePlan| {
        e.begin_frame_into(s, size, &mut mount);
        assert_eq!(
            e.finish_frame_into(s, &mut mount, &[], f),
            FinishFrameStatus::Accepted
        );
    };
    render(&mut engine, &store, &mut frame);
    let pos = frame.resize_handles()[0].screen_pos;
    let bend = frame.bend_handles()[0].screen_pos;
    let sample =
        |pos| PointerSample::new(pos, PointerButton::Left, Default::default(), size, 1., 1);
    for i in 0..32 {
        let input = CanvasInput::PointerMove(sample(if i % 2 == 0 { pos } else { bend }));
        let count = allocations(|| {
            engine.dispatch_into(&mut store, input, Default::default(), &mut fx);
            engine.tick_into(&store, 0.016, &mut fx);
            render(&mut engine, &store, &mut frame);
        });
        if i >= 8 {
            assert_eq!(count, 0, "optical handle transition {i}");
            assert!(
                frame.resize_handles()[0].hover_progress > 0.
                    && frame.bend_handles()[0].hover_progress > 0.
            );
        }
    }
    engine.begin_connect_from_node(&store, a, None);
    let pointer = ViewPoint::new(350., 300.);
    engine.dispatch_into(
        &mut store,
        CanvasInput::PointerMove(sample(pointer)),
        Default::default(),
        &mut fx,
    );
    for i in 0..32 {
        let pan = ViewDelta::new(if i % 2 == 0 { 4. } else { -4. }, 0.);
        let input = CanvasInput::Pinch(PinchSample::new(pointer, 1., size).with_pan_delta(pan));
        let zoom = CanvasInput::Wheel(
            WheelSample::new(
                ViewPoint::new(320., 260.),
                ViewDelta::new(0., pan.x),
                Default::default(),
                size,
            )
            .with_source(WheelSource::MouseWheel),
        );
        let count = allocations(|| {
            engine.dispatch_into(&mut store, input, Default::default(), &mut fx);
            engine.dispatch_into(&mut store, zoom, Default::default(), &mut fx);
            let before = engine.viewport();
            engine.tick_into(&store, 0.016, &mut fx);
            assert_ne!(engine.viewport(), before);
            render(&mut engine, &store, &mut frame);
        });
        if i >= 8 {
            assert_eq!(count, 0, "wire camera sync {i}");
        }
        assert_eq!(
            frame
                .presentation
                .connection_preview
                .as_ref()
                .unwrap()
                .cursor_canvas,
            pointer.to_canvas_point(engine.viewport()).unwrap()
        );
    }
}

#[test]
fn stationary_lasso_and_knife_tips_do_not_grow_with_camera_frames() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(node_at(100., 100.).with_fixed_size(CanvasSize::new(120., 80.)));
    let b = g.add_node(node_at(500., 100.).with_fixed_size(CanvasSize::new(120., 80.)));
    let edge = g.add_edge(Edge::between_nodes(a, b).with_route(EdgeRoute::Straight));
    let mut store = GraphStore::new(g);
    let size = ViewSize::new(800., 600.);
    let sample = |y| {
        PointerSample::new(
            ViewPoint::new(350., y),
            PointerButton::Left,
            Default::default(),
            size,
            1.,
            1,
        )
    };
    for tool in [ToolMode::Lasso, ToolMode::Cut] {
        let mut e = CanvasEngine::new(CanvasProfile::workflow());
        e.set_tool_mode(tool);
        let mut fx = CanvasEffects::default();
        let mut presentation = InteractionPresentation::default();
        for input in [
            CanvasInput::PointerDown(sample(80.)),
            CanvasInput::PointerMove(sample(180.)),
        ] {
            e.dispatch_into(&mut store, input, Default::default(), &mut fx);
        }
        for i in 0..160 {
            let retract = i % 2 == 0;
            let delta = ViewDelta::new(0., if retract { 70. } else { -70. });
            let input = CanvasInput::Pinch(
                PinchSample::new(sample(180.).view_pos, 1., size).with_pan_delta(delta),
            );
            let count = allocations(|| {
                e.dispatch_into(&mut store, input, Default::default(), &mut fx);
                e.populate_presentation_into(&store, &mut presentation);
            });
            if i > 5 {
                assert_eq!(count, 0, "{tool:?} camera step {i}");
            }
            if tool == ToolMode::Cut {
                assert_eq!(presentation.cut_polyline.len(), 2);
                assert_eq!(presentation.cut_edges.contains(&edge), !retract);
            } else {
                assert_eq!(presentation.lasso_polygon.len(), 2);
            }
        }
    }
}

#[test]
fn stationary_card_hover_reuses_hit_geometry_during_camera_animation() {
    camera_hover_workload(false);
}

#[test]
fn stationary_card_hover_during_combined_camera_and_layout_animation() {
    camera_hover_workload(true);
}

fn camera_hover_workload(animate_layout: bool) {
    let mut graph: Graph = Graph::new();
    let id = graph.add_node(
        node_at(100., 100.)
            .with_fixed_size(CanvasSize::new(180., 120.))
            .with_resizable(true),
    );
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::new(CanvasProfile::workflow());
    engine.set_suppress_hover_during_camera_motion(false);
    engine.select_node(&store, Some(id));
    let size = ViewSize::new(900., 600.);
    let mut mount = MountPlan::default();
    let mut frame = FramePlan::default();
    let mut fx = CanvasEffects::default();
    engine.begin_frame_into(&store, size, &mut mount);
    engine.finish_frame_into(&store, &mut mount, &[], &mut frame);
    engine.dispatch_into(
        &mut store,
        CanvasInput::PointerMove(PointerSample::new(
            ViewPoint::new(190., 160.),
            PointerButton::Left,
            Default::default(),
            size,
            0.,
            1,
        )),
        Default::default(),
        &mut fx,
    );
    for i in 0..6 {
        let x = if i % 2 == 0 { 24. } else { 0. };
        if animate_layout {
            // Finish the previous transition so the same destination starts a fresh flight.
            engine.settle_animations();
            let before = LayoutSnapshot::new(
                [(id, CanvasPoint::new(80., 100.))].into_iter().collect(),
                Default::default(),
            );
            assert!(engine.animate_layout_from(&before, &store));
        }
        engine.animate_viewport_to(
            ViewportTransform::new(CanvasPoint::new(x, 0.), 1.).unwrap(),
            ViewportTransition::FAST,
        );
        for j in 0..8 {
            let before = engine.viewport();
            let count = allocations(|| {
                engine.tick_into(&store, 0.008, &mut fx);
                engine.begin_frame_into(&store, size, &mut mount);
                assert_eq!(
                    engine.finish_frame_into(&store, &mut mount, &[], &mut frame),
                    FinishFrameStatus::Accepted
                );
            });
            assert_ne!(engine.viewport(), before);
            assert_eq!(frame.presentation.hovered_node, Some(id));
            assert_eq!(engine.is_layout_animating(), animate_layout);
            assert!(engine.is_camera_active());
            if i > 0 {
                assert_eq!(count, 0, "camera hover {i}/{j}");
            }
        }
    }
}

#[test]
fn large_scene_500_nodes_1000_edges_frame_and_drag_are_zero_alloc() {
    let mut graph: Graph = Graph::new();
    let cols = 25usize;
    let rows = 20usize;
    let mut ids = Vec::with_capacity(cols * rows);
    for r in 0..rows {
        for c in 0..cols {
            let x = c as f32 * 48.0;
            let y = r as f32 * 36.0;
            let id = graph.add_node(
                Node::new("n", CanvasPoint::new(x, y), ())
                    .with_fixed_size(CanvasSize::new(36.0, 24.0)),
            );
            ids.push(id);
        }
    }
    for i in 0..ids.len() {
        let next = (i + 1) % ids.len();
        let jump = (i + cols) % ids.len();
        graph.add_edge(Edge::between_nodes(ids[i], ids[next]));
        graph.add_edge(Edge::between_nodes(ids[i], ids[jump]));
    }
    assert_eq!(ids.len(), 500);
    assert_eq!(graph.edges.len(), 1_000);

    let mut store = GraphStore::for_profile(&CanvasProfile::shader_graph(), graph);
    let mut profile = CanvasProfile::shader_graph();
    profile.motion = MotionProfile::instant();
    let mut engine = CanvasEngine::new(profile);
    engine.set_alignment_snap(None);
    engine.set_grid_snap(None);
    let size = ViewSize::new(1400.0, 900.0);
    engine.set_viewport(ViewportTransform::new(CanvasPoint::new(20.0, 20.0), 1.0).unwrap());

    let mut mount = MountPlan::default();
    let mut frame = FramePlan::default();
    let mut fx = CanvasEffects::default();

    // Warm up scene buffers and effects storage across all 500 visible nodes and 1,000 edges.
    for i in 0..4 {
        engine.set_viewport_into(
            ViewportTransform::new(CanvasPoint::new(20.0 + (i % 2) as f32 * 2.0, 20.0), 1.0)
                .unwrap(),
            &mut fx,
        );
        engine.begin_frame_into(&store, size, &mut mount);
        assert_eq!(
            engine.finish_frame_into(&store, &mut mount, &[], &mut frame),
            FinishFrameStatus::Accepted
        );
    }
    assert_eq!(frame.foreground_nodes.len(), 500);
    assert_eq!(mount.visible_edges.len(), 1_000);

    // 1. Forced-rebuild pan across 500 visible nodes must stay strictly 0-alloc
    //    (catches std driftsort scratch allocations in sort_nodes_for_paint).
    for i in 0..6 {
        let pan_x = 20.0 + if i % 2 == 0 { 4.0 } else { 0.0 };
        let vp_allocs = allocations(|| {
            engine.set_viewport_into(
                ViewportTransform::new(CanvasPoint::new(pan_x, 20.0), 1.0).unwrap(),
                &mut fx,
            );
        });
        let begin_allocs = allocations(|| {
            engine.begin_frame_into(&store, size, &mut mount);
        });
        let finish_allocs = allocations(|| {
            assert_eq!(
                engine.finish_frame_into(&store, &mut mount, &[], &mut frame),
                FinishFrameStatus::Accepted
            );
        });
        assert_eq!(frame.foreground_nodes.len(), 500);
        assert_eq!(vp_allocs, 0, "500-node set_viewport_into iter {i}");
        assert_eq!(begin_allocs, 0, "500-node begin_frame_into iter {i}");
        assert_eq!(finish_allocs, 0, "500-node finish_frame_into iter {i}");
    }

    // Record pre-drag foreground paint order for non-dragged nodes.
    let target = ids[0];
    let expected_non_dragged: Vec<NodeId> = frame
        .foreground_nodes
        .iter()
        .map(|item| item.id)
        .filter(|&id| id != target)
        .collect();

    // Start dragging node 0 (positioned at canvas (0, 0) -> screen (20, 20) .. (56, 44)).
    let down = PointerSample::new(
        ViewPoint::new(38.0, 32.0),
        PointerButton::Left,
        Default::default(),
        size,
        1.0,
        1,
    );
    engine.dispatch_into(
        &mut store,
        CanvasInput::PointerDown(down),
        Default::default(),
        &mut fx,
    );
    // Warm up live drag across double-buffered hit pools, dragged_foreground scratch,
    // SpliceEdge preview state, and stretched incident Bezier flatten capacity, then verify
    // every steady-state drag frame across 500 visible nodes allocates 0 bytes.
    for step in 1..=20 {
        let phase = if step <= 10 { step } else { 20 - step };
        let mv = PointerSample::new(
            ViewPoint::new(38.0 + phase as f32 * 5.0, 32.0 + phase as f32 * 3.0),
            PointerButton::Left,
            Default::default(),
            size,
            1.0 + step as f64 * 0.016,
            1,
        );
        let move_allocs = allocations(|| {
            engine.dispatch_into(
                &mut store,
                CanvasInput::PointerMove(mv),
                Default::default(),
                &mut fx,
            );
        });
        let begin_allocs = allocations(|| {
            engine.begin_frame_into(&store, size, &mut mount);
        });
        let finish_allocs = allocations(|| {
            assert_eq!(
                engine.finish_frame_into(&store, &mut mount, &[], &mut frame),
                FinishFrameStatus::Accepted
            );
        });
        assert_eq!(frame.foreground_nodes.len(), 500);
        if step >= 3 {
            // Dragged node must be painted last while all 499 others preserve relative order.
            assert_eq!(frame.foreground_nodes.last().map(|n| n.id), Some(target));
            assert!(
                frame.foreground_nodes[..499]
                    .iter()
                    .map(|n| n.id)
                    .eq(expected_non_dragged.iter().copied()),
                "non-dragged paint order must be preserved"
            );
        }
        if step >= 12 {
            assert_eq!(
                (move_allocs, begin_allocs, finish_allocs),
                (0, 0, 0),
                "500-node live drag iter {step} (move, begin, finish)"
            );
        }
    }
}

#[test]
fn dense_500_edge_placement_reuses_the_frame_cache_and_bounds_scans() {
    let mut graph: Graph = Graph::new();
    let mut edge = None;
    for i in 0..500 {
        let y = 50. + i as f32;
        let [a, b] = [10., 720.]
            .map(|x| graph.add_node(node_at(x, y).with_fixed_size(CanvasSize::new(60., 24.))));
        edge = Some(graph.add_edge(Edge::between_nodes(a, b).with_route(EdgeRoute::Straight)));
    }
    let edge = edge.unwrap();
    let store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    let mut mount = MountPlan::default();
    let mut frame = FramePlan::default();
    let size = ViewSize::new(800., 600.);
    let safe = ViewRect::new(ViewPoint::default(), size);
    let mut scratch = PlacementScratch::default();
    let mut hits = FrameHits::default();
    let body = ViewRect::new(ViewPoint::new(310., 230.), ViewSize::new(160., 70.));
    let label = ViewRect::new(ViewPoint::new(340., 430.), ViewSize::new(100., 24.));
    hits.push_label(edge, 0, Some(label));
    for i in 0..8 {
        engine.begin_frame_into(&store, size, &mut mount);
        assert_eq!(
            engine.finish_frame_into(&store, &mut mount, &[], &mut frame),
            FinishFrameStatus::Accepted
        );
        let id = frame.foreground_nodes[0].id;
        frame.selection_screen_bounds = Some(body);
        frame.hovered_node_rect = Some((id, body));
        frame.hovered_edge_midpoint = Some((edge, label.center().unwrap()));
        let n = allocations(|| {
            let bar = frame
                .place_selection_overlay_avoiding(
                    safe,
                    ViewSize::new(140., 30.),
                    4.,
                    None,
                    &hits,
                    &[],
                    &mut scratch,
                )
                .unwrap()
                .floating_rect()
                .unwrap();
            let hover = frame
                .place_node_hover_chrome_avoiding(
                    safe,
                    ViewSize::new(60., 28.),
                    4.,
                    None,
                    &hits,
                    &[bar],
                    &mut scratch,
                )
                .unwrap()
                .2
                .floating_rect()
                .unwrap();
            let button = frame
                .place_edge_hover_action_avoiding(
                    safe,
                    ViewSize::new(28., 28.),
                    None,
                    &hits,
                    &[bar, hover],
                    &mut scratch,
                )
                .unwrap()
                .2
                .floating_rect()
                .unwrap();
            assert!(!bar.intersects(hover) && !button.intersects(label));
            let cache = scratch.edge_corridors();
            assert!(cache.segment_count() >= 500);
            assert!((1..=256).contains(&cache.chunks_scanned()));
            assert!((1..=512).contains(&cache.segments_scanned()));
            let popover = engine.place_popover_for_node_with_scratch(
                &store,
                id,
                size,
                ViewSize::new(90., 30.),
                PopoverPlacement::Right,
                4.,
                4.,
                &mut scratch,
            );
            assert!(popover.is_some());
        });
        if i >= 3 {
            assert_eq!(n, 0, "placement pass {i}");
        }
    }
}

#[test]
fn indicator_publication_and_multi_panel_geometry_reuse_all_buffers() {
    let mut g: Graph = Graph::new();
    let card = g.add_node(node_at(300., 220.).with_fixed_size(CanvasSize::new(120., 80.)));
    g.add_node(node_at(1400., 260.));
    let store = GraphStore::new(g);
    let mut profile = CanvasProfile::default();
    profile.scene.offscreen_indicators = OffscreenIndicatorPolicy::standard();
    let mut engine = CanvasEngine::new(profile);
    let size = ViewSize::new(800., 600.);
    let safe = engine.safe_viewport_rect(size);
    let extent = ViewSize::new(80., 28.);
    let pos = ViewPoint::new(400., 268.);
    let panels = [
        ViewRect::new(pos, ViewSize::new(140., 120.)),
        ViewRect::new(ViewPoint::new(230., 170.), ViewSize::new(140., 170.)),
    ];
    engine.set_occluders(&panels);
    let (mut out, mut next, mut placed, mut obstacles) = (vec![], vec![], vec![], vec![]);
    let (mut f, mut mount, mut hits, mut scratch) = (
        FramePlan::default(),
        MountPlan::default(),
        FrameHits::default(),
        PlacementScratch::default(),
    );
    for i in 0..24 {
        engine.begin_frame_into(&store, size, &mut mount);
        assert_eq!(
            engine.finish_frame_into(&store, &mut mount, &[], &mut f),
            FinishFrameStatus::Accepted
        );
        let n = allocations(|| {
            subtract_disjoint_rects_into(safe, &panels, &mut next, &mut out);
            assert!(out.len() > 1);
            maximal_free_rects_into(safe, &panels, 4., &mut next, &mut out);
            assert!(out.len() > 1);
            assert_ne!(
                engine.clamp_overlay_pos_with_scratch(size, pos, extent, 3., &mut scratch),
                pos
            );
            assert!(
                engine
                    .place_popover_for_node_with_scratch(
                        &store,
                        card,
                        size,
                        extent,
                        PopoverPlacement::Bottom,
                        2.,
                        3.,
                        &mut scratch
                    )
                    .is_some()
            );
            assert!(
                engine
                    .place_popover_at_point_with_scratch(
                        size,
                        pos,
                        extent,
                        PopoverPlacement::Right,
                        2.,
                        3.,
                        &mut scratch
                    )
                    .is_some()
            );
            let blocked = [safe];
            let chrome = if i % 3 == 1 { &blocked[..] } else { &[] };
            f.place_offscreen_indicators_with_hits_into(
                safe,
                &[extent],
                &hits,
                chrome,
                &mut placed,
                &mut obstacles,
            );
            assert_eq!(placed.len(), 1);
            let item = &placed[0];
            assert_eq!(
                f.publish_indicator_bounds(&mut hits, item, chrome),
                i % 3 != 1
            );
            assert_eq!(
                engine.publish_frame_hits_reusing(&mut f, &mut hits),
                PublishHitsOutcome::Published
            );
            assert_eq!(f.hit_plan.indicator_bounds(item).is_some(), i % 3 != 1);
        });
        if i >= 9 {
            assert_eq!(n, 0, "indicator frame {i}");
        }
    }
}
