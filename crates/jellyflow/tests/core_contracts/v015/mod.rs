use jellyflow::*;

mod camera;
mod containers;
mod drop_and_resize;
mod export;
mod geometry;
mod labels;
mod routes;
mod tools;
mod transactions;
mod wave23_camera;
mod wave23_export;
mod wave23_geometry;
mod wave23_host;
mod wave23_scene;
mod wave23_store;
mod wave23_view;
mod wave24_audit;

const SIZE: ViewSize = ViewSize::new(800.0, 600.0);

fn point(x: f32, y: f32) -> CanvasPoint {
    CanvasPoint::new(x, y)
}

fn rect(x: f32, y: f32, width: f32, height: f32) -> CanvasRect {
    CanvasRect::new(point(x, y), CanvasSize::new(width, height))
}

fn card(id: u64, x: f32, y: f32) -> Node {
    Node::new("card", point(x, y), ())
        .with_id(NodeId::from_u64(id))
        .with_fixed_size(CanvasSize::new(100.0, 60.0))
}

fn pointer(x: f32, y: f32, seconds: f64) -> PointerSample {
    PointerSample::new(
        ViewPoint::new(x, y),
        PointerButton::Left,
        ModifiersState::default(),
        SIZE,
        seconds,
        1,
    )
}

fn focused() -> InputContext {
    let mut context = InputContext::default();
    context.has_keyboard_focus = true;
    context
}

fn send(engine: &mut CanvasEngine, store: &mut GraphStore, input: CanvasInput) -> CanvasEffects {
    engine.dispatch(store, input, focused())
}

fn frame(engine: &mut CanvasEngine, store: &GraphStore) -> FramePlan {
    let mount = engine.begin_frame(store, SIZE);
    engine.finish_frame(store, mount, [])
}

fn screen_rect(x: f32, y: f32, width: f32, height: f32) -> ViewRect {
    ViewRect::new(ViewPoint::new(x, y), ViewSize::new(width, height))
}

#[track_caller]
fn close(actual: f32, expected: f32) {
    assert!((actual - expected).abs() < 0.001, "{actual} != {expected}");
}
