use egui::{
    Event, FullOutput, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Sense, pos2, vec2,
};
use jellyflow::{
    CanvasEvent, CanvasPoint, CanvasSize, Graph, GraphStore, HitTarget, Node, ViewPoint,
    ViewportTransform,
};
use jellyflow_egui::{FlowCanvasCallbacks, FlowCanvasResponse, FlowCanvasState, NodeRenderContext};

pub(super) fn raw_frame(time: f64, events: Vec<Event>) -> RawInput {
    RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(640.0, 480.0))),
        time: Some(time),
        events,
        ..Default::default()
    }
}

pub(super) fn run_frame(
    ctx: &egui::Context,
    raw: RawInput,
    f: impl FnMut(&mut egui::Ui),
) -> FullOutput {
    let mut out = ctx.run_ui(raw, f);
    out.textures_delta.clear();
    out
}

pub(super) fn button(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    }
}

pub(super) fn key(key: Key, modifiers: Modifiers, pressed: bool) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers,
    }
}

pub(super) fn card(ui: &mut egui::Ui, _: &GraphStore, ctx: &mut NodeRenderContext<'_>) {
    let size = ctx
        .item
        .explicit_size
        .unwrap_or(CanvasSize::new(140.0, 80.0));
    ui.allocate_exact_size(vec2(size.width, size.height) * ctx.zoom, Sense::hover());
}

pub(super) fn step_canvas(
    ctx: &egui::Context,
    canvas: &mut FlowCanvasState,
    store: &mut GraphStore,
    time: f64,
    events: Vec<Event>,
) -> FlowCanvasResponse {
    let mut response = None;
    run_frame(ctx, raw_frame(time, events), |ui| {
        response = Some(canvas.show(ui, store, &mut FlowCanvasCallbacks::new(&mut card)));
    });
    response.unwrap()
}

pub(super) fn step_split_canvases(
    ctx: &egui::Context,
    canvases: &mut [FlowCanvasState; 2],
    stores: &mut [GraphStore; 2],
    time: f64,
    events: Vec<Event>,
) -> [FlowCanvasResponse; 2] {
    let mut responses = [None, None];
    run_frame(ctx, raw_frame(time, events), |ui| {
        for (column, (canvas, store)) in canvases.iter_mut().zip(&mut *stores).enumerate() {
            let min = pos2(320.0 * column as f32, 0.0);
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt(column)
                    .max_rect(Rect::from_min_size(min, vec2(320.0, 480.0))),
            );
            responses[column] =
                Some(canvas.show(&mut child, store, &mut FlowCanvasCallbacks::new(&mut card)));
        }
    });
    responses.map(Option::unwrap)
}

pub(super) fn hit(canvas: &FlowCanvasState, store: &GraphStore, pos: Pos2) -> HitTarget {
    canvas.engine.hit_plan().unwrap().pick(
        canvas.engine.view(),
        store,
        ViewPoint::new(pos.x, pos.y),
    )
}

pub(super) fn assert_point(actual: Pos2, expected: Pos2) {
    assert!(
        actual.distance(expected) < 0.5,
        "expected {expected:?}, got {actual:?}"
    );
}

pub(super) fn store_with_graph_clipboard() -> GraphStore {
    let mut graph = Graph::new();
    let node = graph.add_node(
        Node::new("card", CanvasPoint::new(60.0, 80.0), ())
            .with_fixed_size(CanvasSize::new(140.0, 80.0)),
    );
    let mut store = GraphStore::new(graph);
    assert!(store.copy_to_clipboard([node]));
    store
}

pub(super) fn viewport_changes(response: &FlowCanvasResponse) -> Vec<ViewportTransform> {
    response
        .events
        .iter()
        .filter_map(|event| match event {
            CanvasEvent::ViewportChanged { viewport, .. } => Some(*viewport),
            _ => None,
        })
        .collect()
}

pub(super) fn copied_text(out: &FullOutput) -> Option<&str> {
    out.platform_output
        .commands
        .iter()
        .find_map(|cmd| match cmd {
            egui::OutputCommand::CopyText(text) => Some(text.as_str()),
            _ => None,
        })
}
