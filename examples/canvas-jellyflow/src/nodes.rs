use jellyflow::{
    CanvasPoint, CanvasRect, CanvasSize, Edge, EdgeId, EdgeRoute, Graph, GraphPolicy, GraphStore,
    HandlePosition, Node, NodeId, Port, PortCapacity, PortDirection,
};
use jellyflow_open_gpui::{
    EdgeMarker, EdgeVisualStyle, GroupFrame, NodeCard, NodeContext, NodeDef, NodeRegistry, PortDef,
    PortShape,
};
use open_gpui::prelude::FluentBuilder;
use open_gpui::{
    AppContext, Context, Hsla, IntoElement, ParentElement, Render, Styled, Window, div, hsla, px,
};
use open_gpui_ui_components::listbox::ListboxOption;
use open_gpui_ui_components::prelude::{Sizable, Size};
use open_gpui_ui_components::{Button, ButtonVariant, NumberInput, Select, TextInput};
use serde::{Deserialize, Serialize};

pub const FLOAT_COLOR: Hsla = hsla(0.54, 0.85, 0.62, 1.0);
pub const EXEC_COLOR: Hsla = hsla(0.11, 0.90, 0.62, 1.0);
pub const AI_COLOR: Hsla = hsla(0.75, 0.78, 0.68, 1.0);

/// Strongly typed port signal metadata (zero JSON!).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SignalType {
    #[default]
    Float,
    Exec,
}

/// Strongly typed node payload union for both Shader Graph and Workflow demos (zero JSON!).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ShowcaseNodeData {
    FloatConst { value: f32 },
    Multiply { factor: f32 },
    SurfaceOutput { channel: String },
    Start { trigger: String },
    Llm { prompt: String, model: String },
    Condition { next_branch: usize },
    Group { title: String, accent_hue: f32 },
}

impl ShowcaseNodeData {
    #[must_use]
    pub fn summary(&self) -> String {
        match self {
            Self::FloatConst { value } => format!("Float ({value:.2})"),
            Self::Multiply { factor } => format!("Multiply ({factor:.2}x)"),
            Self::SurfaceOutput { channel } => format!("Surface Output ({channel})"),
            Self::Start { trigger } => format!("Start ({trigger})"),
            Self::Llm { model, .. } => format!("LLM ({model})"),
            Self::Condition { next_branch } => format!("Condition ({next_branch} branches)"),
            Self::Group { title, .. } => format!("Group: {title}"),
        }
    }
}

pub type ShowcaseStore = GraphStore<ShowcaseNodeData, (), SignalType>;
pub type ShowcaseRegistry = NodeRegistry<ShowcaseStore>;

// ---------------------------------------------------------------------------
// 1. Shader Graph Nodes (~35-55 LOC each, zero per-frame JSON!)
// ---------------------------------------------------------------------------

struct FloatConstNode {
    ctx: NodeContext<ShowcaseStore>,
}

impl Render for FloatConstNode {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let value = match self.ctx.node_data(cx) {
            Some(ShowcaseNodeData::FloatConst { value }) => *value,
            _ => 1.0,
        };
        let ctx = self.ctx.clone();
        NodeCard::new("Float")
            .badge("SHADER")
            .accent(FLOAT_COLOR)
            .width(220.0)
            .row(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        NumberInput::new(("float", self.ctx.node_id().as_u128() as u64), "Value")
                            .value(value)
                            .min(-16.0)
                            .max(16.0)
                            .step(0.1)
                            .with_size(Size::Small)
                            .on_change(move |ev, _, cx| {
                                let next = ev.value();
                                ctx.update_node_data_coalesced(cx, "val", |d| {
                                    if let ShowcaseNodeData::FloatConst { value } = d {
                                        *value = next;
                                    }
                                });
                            }),
                    )
                    .child(self.ctx.port("value", cx)),
            )
            .build(&self.ctx, cx)
    }
}

struct MultiplyNode {
    ctx: NodeContext<ShowcaseStore>,
    preview_open: bool,
}

impl Render for MultiplyNode {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let factor = match self.ctx.node_data(cx) {
            Some(ShowcaseNodeData::Multiply { factor }) => *factor,
            _ => 1.0,
        };
        let a_connected = self.ctx.is_port_connected("a", cx);
        let ctx = self.ctx.clone();
        let node_salt = self.ctx.node_id().as_u128() as u64;

        let weak_self = cx.weak_entity();
        let mut card = NodeCard::new("Multiply")
            .badge("FLOAT")
            .accent(FLOAT_COLOR)
            .width(260.0)
            .header_action(
                Button::new(
                    ("preview", node_salt),
                    if self.preview_open { "Hide" } else { "Preview" },
                )
                .variant(ButtonVariant::Ghost)
                .with_size(Size::XSmall)
                .on_activate(move |_, _, cx| {
                    if let Some(node) = weak_self.upgrade() {
                        node.update(cx, |this, cx| {
                            this.preview_open = !this.preview_open;
                            cx.notify();
                        });
                    }
                }),
            )
            .row(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.0))
                    .child(self.ctx.port("a", cx))
                    .when(!a_connected, |el| {
                        el.child(
                            NumberInput::new(("factor", node_salt), "Factor")
                                .value(factor)
                                .min(-16.0)
                                .max(16.0)
                                .step(0.05)
                                .with_size(Size::Small)
                                .on_change(move |ev, _, cx| {
                                    let next = ev.value();
                                    ctx.update_node_data_coalesced(cx, "factor", |d| {
                                        if let ShowcaseNodeData::Multiply { factor } = d {
                                            *factor = next;
                                        }
                                    });
                                }),
                        )
                    })
                    .child(self.ctx.port("result", cx)),
            )
            .row(self.ctx.port("b", cx));

        if self.preview_open {
            card = card.footer(format!("Preview scale: {factor:.2}x"));
        }
        card.build(&self.ctx, cx)
    }
}

struct OutputNode {
    ctx: NodeContext<ShowcaseStore>,
}

impl Render for OutputNode {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let connected = self.ctx.is_port_connected("surface", cx);
        NodeCard::new("Surface Output")
            .badge("MASTER")
            .accent(FLOAT_COLOR)
            .width(220.0)
            .row(self.ctx.port("surface", cx))
            .footer(if connected {
                "Signal linked"
            } else {
                "Connect a float signal"
            })
            .build(&self.ctx, cx)
    }
}

// ---------------------------------------------------------------------------
// 2. Dify-Style Workflow Nodes (~35-75 LOC each)
// ---------------------------------------------------------------------------

struct StartNode {
    ctx: NodeContext<ShowcaseStore>,
}

impl Render for StartNode {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.ctx.theme(cx);
        let trigger = match self.ctx.node_data(cx) {
            Some(ShowcaseNodeData::Start { trigger }) => trigger.clone(),
            _ => "User Message".into(),
        };
        NodeCard::new("Start")
            .badge("TRIGGER")
            .accent(EXEC_COLOR)
            .width(220.0)
            .row(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_xs().text_color(theme.node_text).child(trigger))
                    .child(self.ctx.port("next", cx)),
            )
            .build(&self.ctx, cx)
    }
}

struct LlmNode {
    ctx: NodeContext<ShowcaseStore>,
}

impl Render for LlmNode {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (prompt, model) = match self.ctx.node_data(cx) {
            Some(ShowcaseNodeData::Llm { prompt, model }) => (prompt.clone(), model.clone()),
            _ => (String::new(), "gpt-4.1".into()),
        };
        let salt = self.ctx.node_id().as_u128() as u64;
        let prompt_ctx = self.ctx.clone();
        let model_ctx = self.ctx.clone();

        NodeCard::new("LLM")
            .badge("AI")
            .accent(AI_COLOR)
            .width(290.0)
            .row(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(self.ctx.port("in", cx))
                    .child(self.ctx.port("out", cx)),
            )
            .row(
                TextInput::new(("prompt", salt), "Prompt")
                    .value(prompt)
                    .placeholder("Summarize the input...")
                    .with_size(Size::Small)
                    .on_change(move |next, _, cx| {
                        prompt_ctx.update_node_data_coalesced(cx, "prompt", |d| {
                            if let ShowcaseNodeData::Llm { prompt, .. } = d {
                                *prompt = next.clone();
                            }
                        });
                    }),
            )
            .row(
                Select::new(("model", salt), "Model")
                    .selected(Some(model))
                    .with_size(Size::Small)
                    .option(ListboxOption::new("gpt-4.1", "GPT-4.1"))
                    .option(ListboxOption::new("claude-sonnet", "Claude Sonnet"))
                    .option(ListboxOption::new("gemini-2.5-pro", "Gemini 2.5 Pro"))
                    .on_select(move |sel, _, cx| {
                        let next = sel.value().to_owned();
                        model_ctx.update_node_data(cx, |d| {
                            if let ShowcaseNodeData::Llm { model, .. } = d {
                                *model = next;
                            }
                        });
                    }),
            )
            .build(&self.ctx, cx)
    }
}

struct ConditionNode {
    ctx: NodeContext<ShowcaseStore>,
}

impl Render for ConditionNode {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let salt = self.ctx.node_id().as_u128() as u64;
        let add_ctx = self.ctx.clone();
        let branches: Vec<_> = self
            .ctx
            .ports(cx)
            .into_iter()
            .filter(|(_, _, dir)| *dir == PortDirection::Out)
            .collect();

        let mut card = NodeCard::new("Condition")
            .badge("BRANCH")
            .accent(EXEC_COLOR)
            .width(260.0)
            .header_action(
                Button::new(("add-branch", salt), "+ Case")
                    .variant(ButtonVariant::Ghost)
                    .with_size(Size::XSmall)
                    .on_activate(move |_, _, cx| {
                        let node_id = add_ctx.node_id();
                        // Atomic transaction: increments branch counter + adds real port in ONE undo step!
                        let _ = add_ctx.transaction(cx, |tx| {
                            let idx = tx.update_node_data(node_id, |d| match d {
                                ShowcaseNodeData::Condition { next_branch } => {
                                    let current = *next_branch;
                                    *next_branch += 1;
                                    current
                                }
                                _ => 1,
                            })?;
                            let port = Port::with_data(
                                node_id,
                                format!("case_{idx}"),
                                PortDirection::Out,
                                SignalType::Exec,
                            )
                            .with_side(HandlePosition::Right);
                            tx.add_port(port)?;
                            Ok(())
                        });
                    }),
            )
            .row(self.ctx.port("in", cx));

        for (port_id, key, _) in branches {
            let remove_ctx = self.ctx.clone();
            let can_remove = key != "else";
            let label = key.replace('_', " ");
            card = card.row(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.0))
                    .child(if can_remove {
                        Button::new(("rm", port_id.as_u128() as u64), "×")
                            .variant(ButtonVariant::Ghost)
                            .with_size(Size::XSmall)
                            .on_activate(move |_, _, cx| remove_ctx.remove_port(port_id, cx))
                            .into_any_element()
                    } else {
                        div().into_any_element()
                    })
                    .child(self.ctx.port_by_id(
                        port_id,
                        PortDirection::Out,
                        &label,
                        HandlePosition::Right,
                        PortShape::Diamond,
                        Some(EXEC_COLOR),
                        cx,
                    )),
            );
        }

        card.build(&self.ctx, cx)
    }
}

struct GroupBoxNode {
    ctx: NodeContext<ShowcaseStore>,
}

impl Render for GroupBoxNode {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (title, hue) = match self.ctx.node_data(cx) {
            Some(ShowcaseNodeData::Group { title, accent_hue }) => (title.clone(), *accent_hue),
            _ => ("Group".to_owned(), 0.58),
        };
        GroupFrame::new(title)
            .badge("GROUP")
            .accent(hsla(hue, 0.72, 0.58, 1.0))
            .build(&self.ctx, cx)
    }
}

/// Creates a backdrop resizable spatial group frame wrapping `bounds`.
#[must_use]
pub fn make_group_frame(
    bounds: CanvasRect,
    title: impl Into<String>,
    accent_hue: f32,
) -> Node<ShowcaseNodeData> {
    Node::group_frame(
        "common.group",
        bounds,
        ShowcaseNodeData::Group {
            title: title.into(),
            accent_hue,
        },
    )
}

// ---------------------------------------------------------------------------
// Unified Registry, Typed Instantiation & Typed Edge Styling
// ---------------------------------------------------------------------------

pub fn build_registry() -> ShowcaseRegistry {
    let mut reg = NodeRegistry::new();

    reg.register(
        NodeDef::new("shader.const", "Float", |ctx, _, cx| {
            cx.new(|_| FloatConstNode { ctx })
        })
        .category(["Shader", "Input"])
        .port(PortDef::output("value", "Value").with_color(FLOAT_COLOR)),
    );

    reg.register(
        NodeDef::new("shader.multiply", "Multiply", |ctx, _, cx| {
            cx.new(|_| MultiplyNode {
                ctx,
                preview_open: true,
            })
        })
        .category(["Shader", "Math"])
        .port(PortDef::input("a", "A").with_color(FLOAT_COLOR))
        .port(PortDef::input("b", "B").with_color(FLOAT_COLOR))
        .port(PortDef::output("result", "Result").with_color(FLOAT_COLOR)),
    );

    reg.register(
        NodeDef::new("shader.output", "Surface Output", |ctx, _, cx| {
            cx.new(|_| OutputNode { ctx })
        })
        .category(["Shader", "Output"])
        .port(PortDef::input("surface", "Surface").with_color(FLOAT_COLOR)),
    );

    reg.register(
        NodeDef::new("workflow.start", "Start", |ctx, _, cx| {
            cx.new(|_| StartNode { ctx })
        })
        .category(["Workflow", "Flow"])
        .port(
            PortDef::output("next", "Next")
                .with_shape(PortShape::Diamond)
                .with_color(EXEC_COLOR),
        ),
    );

    reg.register(
        NodeDef::new("workflow.llm", "LLM", |ctx, _, cx| {
            cx.new(|_| LlmNode { ctx })
        })
        .category(["Workflow", "AI"])
        .port(
            PortDef::input("in", "In")
                .with_capacity(PortCapacity::Multi)
                .with_shape(PortShape::Diamond)
                .with_color(EXEC_COLOR),
        )
        .port(
            PortDef::output("out", "Success")
                .with_shape(PortShape::Diamond)
                .with_color(EXEC_COLOR),
        ),
    );

    reg.register(
        NodeDef::new("workflow.condition", "Condition", |ctx, _, cx| {
            cx.new(|_| ConditionNode { ctx })
        })
        .category(["Workflow", "Flow"])
        .port(
            PortDef::input("in", "In")
                .with_capacity(PortCapacity::Multi)
                .with_shape(PortShape::Diamond)
                .with_color(EXEC_COLOR),
        )
        .port(
            PortDef::output("case_1", "Case 1")
                .with_shape(PortShape::Diamond)
                .with_color(EXEC_COLOR),
        )
        .port(
            PortDef::output("else", "Else")
                .with_shape(PortShape::Diamond)
                .with_color(EXEC_COLOR),
        ),
    );

    reg.register(
        NodeDef::new("common.group", "Group Frame", |ctx, _, cx| {
            cx.new(|_| GroupBoxNode { ctx })
        })
        .category(["Layout"]),
    );

    reg
}

/// Instantiates a strongly typed `(Node<ShowcaseNodeData>, Vec<Port<SignalType>>)` for `kind`.
#[must_use]
pub fn instantiate_showcase_node(
    registry: &ShowcaseRegistry,
    kind: &str,
    pos: CanvasPoint,
) -> Option<(Node<ShowcaseNodeData>, Vec<Port<SignalType>>)> {
    let def = registry.get(kind)?;
    let (data, signal) = match kind {
        "shader.const" => (
            ShowcaseNodeData::FloatConst { value: 2.0 },
            SignalType::Float,
        ),
        "shader.multiply" => (
            ShowcaseNodeData::Multiply { factor: 1.5 },
            SignalType::Float,
        ),
        "shader.output" => (
            ShowcaseNodeData::SurfaceOutput {
                channel: "roughness".into(),
            },
            SignalType::Float,
        ),
        "workflow.start" => (
            ShowcaseNodeData::Start {
                trigger: "User Prompt".into(),
            },
            SignalType::Exec,
        ),
        "workflow.llm" => (
            ShowcaseNodeData::Llm {
                prompt: "Classify the user request into Billing or Technical.".into(),
                model: "gpt-4.1".into(),
            },
            SignalType::Exec,
        ),
        "workflow.condition" => (
            ShowcaseNodeData::Condition { next_branch: 2 },
            SignalType::Exec,
        ),
        _ => return None,
    };
    let mut node = Node::new(def.kind.clone(), pos, data);
    node.size = def.default_size;
    let node_id = node.id;
    let ports = def
        .ports
        .iter()
        .map(|p| p.to_port_with_data(node_id, signal))
        .collect();
    Some((node, ports))
}

fn spawn_into_graph(
    registry: &ShowcaseRegistry,
    graph: &mut Graph<ShowcaseNodeData, (), SignalType>,
    kind: &str,
    pos: CanvasPoint,
) -> NodeId {
    let (node, ports) = instantiate_showcase_node(registry, kind, pos).expect("registered kind");
    let id = graph.add_node(node);
    for port in ports {
        graph.add_port(port);
    }
    id
}

/// Typed edge style resolver reading `Port<SignalType>::data` directly (zero JSON!).
pub fn edge_style_for_signal(
    edge_id: EdgeId,
    store: &ShowcaseStore,
    selected: bool,
    hovered: bool,
) -> EdgeVisualStyle {
    let signal = store
        .graph()
        .edges
        .get(&edge_id)
        .and_then(|e| store.graph().ports.get(&e.from))
        .map(|p| p.data)
        .unwrap_or(SignalType::Float);
    let base = match signal {
        SignalType::Float => FLOAT_COLOR,
        SignalType::Exec => EXEC_COLOR,
    };
    let color = if selected {
        hsla(base.h, 0.95, 0.72, 1.0)
    } else if hovered {
        hsla(base.h, 0.90, 0.68, 1.0)
    } else {
        base.opacity(0.85)
    };
    let width = if selected || hovered { 3.0 } else { 2.25 };
    EdgeVisualStyle::solid(color, width).with_target_marker(EdgeMarker::Arrow)
}

fn signal_type_validator(
    g: &Graph<ShowcaseNodeData, (), SignalType>,
    from: jellyflow::PortId,
    to: jellyflow::PortId,
) -> Result<(), String> {
    let t_from = g.ports.get(&from).map(|p| p.data);
    let t_to = g.ports.get(&to).map(|p| p.data);
    if t_from == t_to {
        Ok(())
    } else {
        Err("incompatible signal types".into())
    }
}

/// Returns the signal type emitted/accepted by a showcase node `kind`.
#[must_use]
pub fn signal_type_for_kind(kind: &str) -> Option<SignalType> {
    if kind.starts_with("shader.") {
        Some(SignalType::Float)
    } else if kind.starts_with("workflow.") {
        Some(SignalType::Exec)
    } else {
        None
    }
}

pub fn shader_demo_store(registry: &ShowcaseRegistry) -> ShowcaseStore {
    let mut graph = Graph::new();
    graph.add_node(make_group_frame(
        CanvasRect::new(CanvasPoint::new(16.0, 44.0), CanvasSize::new(612.0, 224.0)),
        "Float Math Stage (Alt+Drag detaches frame)",
        0.54,
    ));
    let c1 = spawn_into_graph(
        registry,
        &mut graph,
        "shader.const",
        CanvasPoint::new(40.0, 120.0),
    );
    let mul = spawn_into_graph(
        registry,
        &mut graph,
        "shader.multiply",
        CanvasPoint::new(340.0, 90.0),
    );
    let out = spawn_into_graph(
        registry,
        &mut graph,
        "shader.output",
        CanvasPoint::new(690.0, 110.0),
    );

    let p_c1 = graph.find_port(c1, "value").unwrap().id;
    let p_b = graph.find_port(mul, "b").unwrap().id;
    let p_res = graph.find_port(mul, "result").unwrap().id;
    let p_out = graph.find_port(out, "surface").unwrap().id;

    graph.add_edge(Edge::new(p_c1, p_b).with_label("float"));
    graph.add_edge(Edge::new(p_res, p_out).with_label("surface"));

    GraphStore::new(graph)
        .with_policy(
            GraphPolicy::default()
                .with_cycles(false)
                .with_resizable(true),
        )
        .with_connection_validator(signal_type_validator)
}

pub fn workflow_demo_store(registry: &ShowcaseRegistry) -> ShowcaseStore {
    let mut graph = Graph::new();
    graph.add_node(make_group_frame(
        CanvasRect::new(CanvasPoint::new(304.0, 52.0), CanvasSize::new(664.0, 290.0)),
        "AI Routing Stage (Alt+Drag detaches frame)",
        0.75,
    ));
    let start = spawn_into_graph(
        registry,
        &mut graph,
        "workflow.start",
        CanvasPoint::new(40.0, 140.0),
    );
    let llm = spawn_into_graph(
        registry,
        &mut graph,
        "workflow.llm",
        CanvasPoint::new(330.0, 100.0),
    );
    let cond = spawn_into_graph(
        registry,
        &mut graph,
        "workflow.condition",
        CanvasPoint::new(700.0, 100.0),
    );

    let p_start = graph.find_port(start, "next").unwrap().id;
    let p_llm_in = graph.find_port(llm, "in").unwrap().id;
    let p_llm_out = graph.find_port(llm, "out").unwrap().id;
    let p_cond_in = graph.find_port(cond, "in").unwrap().id;

    graph.add_edge(
        Edge::new(p_start, p_llm_in)
            .with_route(EdgeRoute::smooth_step())
            .with_label("prompt"),
    );
    graph.add_edge(
        Edge::new(p_llm_out, p_cond_in)
            .with_route(EdgeRoute::smooth_step())
            .with_label("result"),
    );

    GraphStore::new(graph)
        .with_policy(GraphPolicy::default().with_resizable(true))
        .with_connection_validator(signal_type_validator)
}
