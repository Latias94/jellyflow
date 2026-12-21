use jellyflow::{
    CanvasEffects, CanvasEngine, CanvasInput, CanvasPoint, CanvasRect, CanvasSize, Edge, EdgeRoute,
    FramePlan, Graph, GraphCommandTarget, GraphSource, GraphStore, InputContext, KeySample,
    LogicalKey, ModifiersState, Node, NodeId, PointerButton, PointerSample, Port, PortDirection,
    PortId, Selection, SelectionMode, ViewPoint, ViewSize,
};
use serde::{Deserialize, Serialize};

pub(super) const VIEWPORT: ViewSize = ViewSize::new(1000.0, 700.0);

pub(super) fn pointer(
    engine: &mut CanvasEngine,
    target: &mut impl GraphCommandTarget,
    input: fn(PointerSample) -> CanvasInput,
    pos: (f32, f32),
) -> CanvasEffects {
    engine.dispatch(
        target,
        input(PointerSample::new(
            ViewPoint::new(pos.0, pos.1),
            engine.captured_button().unwrap_or(PointerButton::Left),
            ModifiersState::default(),
            VIEWPORT,
            f64::NAN,
            1,
        )),
        InputContext::default(),
    )
}

pub(super) fn frame(engine: &mut CanvasEngine, source: &impl GraphSource) -> FramePlan {
    let mount = engine.begin_frame(source, VIEWPORT);
    engine.finish_frame(source, mount, [])
}

pub(super) fn select_edge(
    engine: &mut CanvasEngine,
    source: &impl GraphSource,
    edge: jellyflow::EdgeId,
) {
    let mut selection = Selection::default();
    selection.select_edge(edge, SelectionMode::Replace);
    engine.set_selection(source, selection);
}

pub(super) fn key(
    engine: &mut CanvasEngine,
    target: &mut impl GraphCommandTarget,
    key: LogicalKey,
) -> CanvasEffects {
    let mut context = InputContext::default();
    context.has_keyboard_focus = true;
    engine.dispatch(
        target,
        CanvasInput::Key(KeySample::new(key, ModifiersState::default())),
        context,
    )
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct MathNode {
    pub(super) factor: f32,
    pub(super) label: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum SignalKind {
    #[default]
    Float,
    Exec,
}

pub(super) fn two_node_store() -> (
    GraphStore<MathNode, (), SignalKind>,
    jellyflow::NodeId,
    jellyflow::PortId,
    jellyflow::NodeId,
    jellyflow::PortId,
) {
    let mut g: Graph<MathNode, (), SignalKind> = Graph::new();
    let n1 = g.add_node(
        Node::new(
            "math.const",
            CanvasPoint::new(0.0, 0.0),
            MathNode {
                factor: 2.0,
                label: "A".into(),
            },
        )
        .with_fixed_size(CanvasSize::new(200.0, 100.0)),
    );
    let p1 = g.add_port(Port::with_data(
        n1,
        "out",
        PortDirection::Out,
        SignalKind::Float,
    ));

    let n2 = g.add_node(
        Node::new(
            "math.mul",
            CanvasPoint::new(320.0, 40.0),
            MathNode {
                factor: 1.5,
                label: "B".into(),
            },
        )
        .with_fixed_size(CanvasSize::new(200.0, 100.0)),
    );
    let p2 = g.add_port(Port::with_data(
        n2,
        "in",
        PortDirection::In,
        SignalKind::Float,
    ));
    (GraphStore::new(g), n1, p1, n2, p2)
}

pub(super) fn scene_graph() -> (
    GraphStore,
    NodeId,
    NodeId,
    NodeId,
    PortId,
    jellyflow::EdgeId,
) {
    let mut graph = Graph::new();
    let group = graph.add_node(Node::container_frame(
        "group",
        CanvasRect::new(CanvasPoint::default(), CanvasSize::new(620.0, 300.0)),
        (),
    ));
    let start = graph.add_node(
        Node::new("source", CanvasPoint::new(40.0, 50.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 80.0))
            .with_resizable(true),
    );
    let end = graph.add_node(
        Node::new("target", CanvasPoint::new(400.0, 50.0), ())
            .with_fixed_size(CanvasSize::new(120.0, 80.0)),
    );
    let from = graph.add_port(Port::new(start, "out", PortDirection::Out));
    let to = graph.add_port(Port::new(end, "in", PortDirection::In));
    let edge = graph.add_edge(
        Edge::between_ports(start, from, end, to)
            .with_label("condition")
            .with_route(EdgeRoute::smooth_step()),
    );
    (GraphStore::new(graph), group, start, end, to, edge)
}
