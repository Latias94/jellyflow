use jellyflow::{
    CanvasPoint, Graph, GraphPolicy, GraphStore, HandlePosition, Port, PortCapacity, PortDirection,
};
use jellyflow_open_gpui::{NodeCard, NodeContext, NodeDef, NodeRegistry, PortDef, PortShape};
use open_gpui::prelude::FluentBuilder;
use open_gpui::{
    AppContext, Context, IntoElement, ParentElement, Render, Styled, Window, div, hsla, px,
};
use open_gpui_ui_components::listbox::ListboxOption;
use open_gpui_ui_components::prelude::{Sizable, Size};
use open_gpui_ui_components::{Button, ButtonVariant, NumberInput, Select, TextInput};
use serde::{Deserialize, Serialize};
use serde_json::json;

const FLOAT_COLOR: open_gpui::Hsla = hsla(0.54, 0.85, 0.62, 1.0);
const EXEC_COLOR: open_gpui::Hsla = hsla(0.11, 0.90, 0.62, 1.0);
const AI_COLOR: open_gpui::Hsla = hsla(0.75, 0.78, 0.68, 1.0);

// ---------------------------------------------------------------------------
// 1. Shader Graph Nodes (~40-55 LOC each!)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FloatConstData {
    pub value: f32,
}

struct FloatConstNode {
    ctx: NodeContext,
}

impl Render for FloatConstNode {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let value = self.ctx.data::<FloatConstData>(cx).map_or(1.0, |d| d.value);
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
                                ctx.update_data_coalesced::<FloatConstData>(cx, "val", |d| {
                                    d.value = next;
                                });
                            }),
                    )
                    .child(self.ctx.port("value", cx)),
            )
            .build(&self.ctx, cx)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MultiplyData {
    pub factor: f32,
}

struct MultiplyNode {
    ctx: NodeContext,
    preview_open: bool,
}

impl Render for MultiplyNode {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let factor = self.ctx.data::<MultiplyData>(cx).map_or(1.0, |d| d.factor);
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
                                    ctx.update_data_coalesced::<MultiplyData>(cx, "factor", |d| {
                                        d.factor = next;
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OutputData {
    pub channel: String,
}

struct OutputNode {
    ctx: NodeContext,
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
// 2. Dify-Style Workflow Nodes (~40-80 LOC each!)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StartData {
    pub trigger: String,
}

struct StartNode {
    ctx: NodeContext,
}

impl Render for StartNode {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let trigger = self
            .ctx
            .data::<StartData>(cx)
            .map_or_else(|| "User Message".into(), |d| d.trigger);
        NodeCard::new("Start")
            .badge("TRIGGER")
            .accent(EXEC_COLOR)
            .width(220.0)
            .row(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_xs().child(trigger))
                    .child(self.ctx.port("next", cx)),
            )
            .build(&self.ctx, cx)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlmData {
    pub prompt: String,
    pub model: String,
}

struct LlmNode {
    ctx: NodeContext,
}

impl Render for LlmNode {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let data = self.ctx.data::<LlmData>(cx).unwrap_or(LlmData {
            prompt: String::new(),
            model: "gpt-4.1".into(),
        });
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
                    .value(data.prompt)
                    .placeholder("Summarize the input...")
                    .with_size(Size::Small)
                    .on_change(move |next, _, cx| {
                        prompt_ctx.update_data_coalesced::<LlmData>(cx, "prompt", |d| {
                            d.prompt = next.clone();
                        });
                    }),
            )
            .row(
                Select::new(("model", salt), "Model")
                    .selected(Some(data.model))
                    .full_width(true)
                    .with_size(Size::Small)
                    .option(ListboxOption::new("gpt-4.1", "GPT-4.1"))
                    .option(ListboxOption::new("claude-sonnet", "Claude Sonnet"))
                    .option(ListboxOption::new("gemini-2.5-pro", "Gemini 2.5 Pro"))
                    .on_select(move |sel, _, cx| {
                        let next = sel.value().to_owned();
                        model_ctx.update_data::<LlmData>(cx, |d| d.model = next.clone());
                    }),
            )
            .build(&self.ctx, cx)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConditionData {
    pub next_branch: usize,
}

struct ConditionNode {
    ctx: NodeContext,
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
                        let idx = add_ctx
                            .data::<ConditionData>(cx)
                            .map_or(1, |d| d.next_branch);
                        add_ctx.update_data::<ConditionData>(cx, |d| d.next_branch += 1);
                        let port =
                            Port::new(add_ctx.node_id(), format!("case_{idx}"), PortDirection::Out)
                                .with_side(HandlePosition::Right)
                                .with_data(json!({ "type": "exec" }));
                        add_ctx.add_port(port, cx);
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

// ---------------------------------------------------------------------------
// Unified Registry & Demo Graph Builders
// ---------------------------------------------------------------------------

pub fn build_registry() -> NodeRegistry {
    let mut reg = NodeRegistry::new();

    reg.register(
        NodeDef::new(
            "shader.const",
            "Float",
            FloatConstData { value: 2.0 },
            |ctx, _, cx| cx.new(|_| FloatConstNode { ctx }),
        )
        .category(["Shader", "Input"])
        .port(
            PortDef::output("value", "Value")
                .with_color(FLOAT_COLOR)
                .with_data(json!({ "type": "float" })),
        ),
    );

    reg.register(
        NodeDef::new(
            "shader.multiply",
            "Multiply",
            MultiplyData { factor: 1.5 },
            |ctx, _, cx| {
                cx.new(|_| MultiplyNode {
                    ctx,
                    preview_open: true,
                })
            },
        )
        .category(["Shader", "Math"])
        .port(
            PortDef::input("a", "A")
                .with_color(FLOAT_COLOR)
                .with_data(json!({ "type": "float" })),
        )
        .port(
            PortDef::input("b", "B")
                .with_color(FLOAT_COLOR)
                .with_data(json!({ "type": "float" })),
        )
        .port(
            PortDef::output("result", "Result")
                .with_color(FLOAT_COLOR)
                .with_data(json!({ "type": "float" })),
        ),
    );

    reg.register(
        NodeDef::new(
            "shader.output",
            "Surface Output",
            OutputData {
                channel: "roughness".into(),
            },
            |ctx, _, cx| cx.new(|_| OutputNode { ctx }),
        )
        .category(["Shader", "Output"])
        .port(
            PortDef::input("surface", "Surface")
                .with_color(FLOAT_COLOR)
                .with_data(json!({ "type": "float" })),
        ),
    );

    reg.register(
        NodeDef::new(
            "workflow.start",
            "Start",
            StartData {
                trigger: "User Prompt".into(),
            },
            |ctx, _, cx| cx.new(|_| StartNode { ctx }),
        )
        .category(["Workflow", "Flow"])
        .port(
            PortDef::output("next", "Next")
                .with_shape(PortShape::Diamond)
                .with_color(EXEC_COLOR)
                .with_data(json!({ "type": "exec" })),
        ),
    );

    reg.register(
        NodeDef::new(
            "workflow.llm",
            "LLM",
            LlmData {
                prompt: "Classify the user request into Billing or Technical.".into(),
                model: "gpt-4.1".into(),
            },
            |ctx, _, cx| cx.new(|_| LlmNode { ctx }),
        )
        .category(["Workflow", "AI"])
        .port(
            PortDef::input("in", "In")
                .with_capacity(PortCapacity::Multi)
                .with_shape(PortShape::Diamond)
                .with_color(EXEC_COLOR)
                .with_data(json!({ "type": "exec" })),
        )
        .port(
            PortDef::output("out", "Success")
                .with_shape(PortShape::Diamond)
                .with_color(EXEC_COLOR)
                .with_data(json!({ "type": "exec" })),
        ),
    );

    reg.register(
        NodeDef::new(
            "workflow.condition",
            "Condition",
            ConditionData { next_branch: 2 },
            |ctx, _, cx| cx.new(|_| ConditionNode { ctx }),
        )
        .category(["Workflow", "Flow"])
        .port(
            PortDef::input("in", "In")
                .with_capacity(PortCapacity::Multi)
                .with_shape(PortShape::Diamond)
                .with_color(EXEC_COLOR)
                .with_data(json!({ "type": "exec" })),
        )
        .port(
            PortDef::output("case_1", "Case 1")
                .with_shape(PortShape::Diamond)
                .with_color(EXEC_COLOR)
                .with_data(json!({ "type": "exec" })),
        )
        .port(
            PortDef::output("else", "Else")
                .with_shape(PortShape::Diamond)
                .with_color(EXEC_COLOR)
                .with_data(json!({ "type": "exec" })),
        ),
    );

    reg
}

pub fn shader_demo_store(registry: &NodeRegistry) -> GraphStore {
    let mut graph = Graph::new();
    let c1 = registry
        .spawn_into(&mut graph, "shader.const", CanvasPoint::new(40.0, 120.0))
        .unwrap();
    let mul = registry
        .spawn_into(&mut graph, "shader.multiply", CanvasPoint::new(340.0, 90.0))
        .unwrap();
    let out = registry
        .spawn_into(&mut graph, "shader.output", CanvasPoint::new(690.0, 110.0))
        .unwrap();

    let p_c1 = graph.find_port(c1, "value").unwrap().id;
    let p_b = graph.find_port(mul, "b").unwrap().id;
    let p_res = graph.find_port(mul, "result").unwrap().id;
    let p_out = graph.find_port(out, "surface").unwrap().id;

    let mut store = GraphStore::new(graph)
        .with_policy(GraphPolicy::default().with_cycles(false))
        .with_connection_validator(|g, from, to| {
            let t_from = g.ports.get(&from).and_then(|p| p.data.get("type"));
            let t_to = g.ports.get(&to).and_then(|p| p.data.get("type"));
            if t_from == t_to {
                Ok(())
            } else {
                Err("incompatible port types".into())
            }
        });
    let _ = store.connect(p_c1, p_b);
    let _ = store.connect(p_res, p_out);
    store
}

pub fn workflow_demo_store(registry: &NodeRegistry) -> GraphStore {
    let mut graph = Graph::new();
    let start = registry
        .spawn_into(&mut graph, "workflow.start", CanvasPoint::new(40.0, 140.0))
        .unwrap();
    let llm = registry
        .spawn_into(&mut graph, "workflow.llm", CanvasPoint::new(330.0, 100.0))
        .unwrap();
    let cond = registry
        .spawn_into(
            &mut graph,
            "workflow.condition",
            CanvasPoint::new(700.0, 100.0),
        )
        .unwrap();

    let p_start = graph.find_port(start, "next").unwrap().id;
    let p_llm_in = graph.find_port(llm, "in").unwrap().id;
    let p_llm_out = graph.find_port(llm, "out").unwrap().id;
    let p_cond_in = graph.find_port(cond, "in").unwrap().id;

    let mut store = GraphStore::new(graph);
    let _ = store.connect(p_start, p_llm_in);
    let _ = store.connect(p_llm_out, p_cond_in);
    store
}
