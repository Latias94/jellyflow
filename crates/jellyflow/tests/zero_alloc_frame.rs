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
    for i in 0..24 {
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
