use super::{ShaderGraphWorkspace, StudioAction};
use crate::model::NodeTemplate;
use gpui_kit::{
    Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, hsla, prelude::FluentBuilder as _, px,
};
use jellyflow::{ToolMode, ViewportTransition};
use jellyflow_layout::{DistributeAxis, NodeAlignment};

impl ShaderGraphWorkspace {
    pub(super) fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let canvas = self.canvas.read(cx);
        let active_tool = canvas.tool_mode();
        let flow_on = self.animate_flow.get();
        let zoom_pct = (canvas.viewport().zoom * 100.0).round() as i32;
        let can_back = canvas.can_navigate_back();
        let can_forward = canvas.can_navigate_forward();
        let can_dissolve = !canvas.selection().nodes.is_empty();
        let can_undo = self.store.read(cx).can_undo();
        let can_redo = self.store.read(cx).can_redo();

        let btn = |id: &'static str, label: &'static str, active: bool| {
            let (bg, border, fg) = if active {
                (
                    hsla(0.54, 0.72, 0.30, 0.95),
                    hsla(0.54, 0.88, 0.62, 0.95),
                    hsla(0.0, 0.0, 1.0, 1.0),
                )
            } else {
                (
                    hsla(0.62, 0.20, 0.16, 0.95),
                    hsla(0.62, 0.18, 0.28, 0.90),
                    hsla(0.60, 0.14, 0.86, 0.95),
                )
            };
            div()
                .id(id)
                .px(px(8.0))
                .py(px(4.0))
                .rounded(px(6.0))
                .bg(bg)
                .border_1()
                .border_color(border)
                .text_size(px(10.5))
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(fg)
                .whitespace_nowrap()
                .cursor_pointer()
                .hover(|s| s.bg(hsla(0.62, 0.24, 0.22, 0.98)))
                .child(label)
        };

        let sep = || {
            div()
                .w(px(1.0))
                .h(px(18.0))
                .mx(px(1.0))
                .bg(hsla(0.62, 0.18, 0.25, 0.85))
        };

        div()
            .w_full()
            .min_h(px(46.0))
            .px(px(12.0))
            .py(px(6.0))
            .bg(hsla(0.62, 0.24, 0.105, 1.0))
            .border_b_1()
            .border_color(hsla(0.62, 0.18, 0.22, 0.95))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(6.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(5.0))
                    // Studio title
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .mr(px(4.0))
                            .child(
                                div()
                                    .w(px(9.0))
                                    .h(px(9.0))
                                    .rounded_full()
                                    .bg(hsla(0.73, 0.88, 0.72, 1.0)),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(hsla(0.0, 0.0, 0.96, 1.0))
                                    .whitespace_nowrap()
                                    .child("Jellyflow Shader Studio"),
                            ),
                    )
                    .child(sep())
                    // Tool modes
                    .child(btn("tool-select", "Select", active_tool == ToolMode::Select).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.canvas.update(cx, |c, cx| c.set_tool_mode(ToolMode::Select, cx));
                            cx.notify();
                        }),
                    ))
                    .child(btn("tool-hand", "Hand", active_tool == ToolMode::Hand).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.canvas.update(cx, |c, cx| c.set_tool_mode(ToolMode::Hand, cx));
                            cx.notify();
                        }),
                    ))
                    .child(btn("tool-cut", "Cut", active_tool == ToolMode::Cut).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.canvas.update(cx, |c, cx| c.set_tool_mode(ToolMode::Cut, cx));
                            this.status_banner =
                                "Knife Cut active — drag across wires to sever them in 1 atomic Undo.".into();
                            cx.notify();
                        }),
                    ))
                    .child(btn("tool-lasso", "Lasso", active_tool == ToolMode::Lasso).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.canvas.update(cx, |c, cx| c.set_tool_mode(ToolMode::Lasso, cx));
                            cx.notify();
                        }),
                    ))
                    .child(sep())
                    // Layout, Wire Style & Align
                    .child(btn("layout-shoal", "Shoal DAG", false).on_click(cx.listener(
                        |this, _, window, cx| {
                            this.run_shoal_dag_layout(window, cx);
                        },
                    )))
                    .child(btn("wire-style", self.wire_preset.label(), false).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.cycle_wire_style(cx);
                        }),
                    ))
                    .child(btn("align-left", "Align L", false).on_click(cx.listener(
                        |this, _, window, cx| {
                            this.run_alignment(NodeAlignment::Left, window, cx);
                        },
                    )))
                    .child(btn("align-top", "Align T", false).on_click(cx.listener(
                        |this, _, window, cx| {
                            this.run_alignment(NodeAlignment::Top, window, cx);
                        },
                    )))
                    .child(btn("dist-h", "Dist H", false).on_click(cx.listener(
                        |this, _, window, cx| {
                            this.run_distribute(DistributeAxis::Horizontal, window, cx);
                        },
                    )))
                    .child(btn("wrap-group", "Group", false).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.wrap_selection_in_group(cx);
                        },
                    )))
                    .child(sep())
                    // Quick Spawn & Flow Anim
                    .child(btn("add-mul", "+ Mul", false).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.spawn_standalone_node(NodeTemplate::Multiply, cx);
                        },
                    )))
                    .child(btn("add-inv", "+ Inv", false).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.spawn_standalone_node(NodeTemplate::Invert, cx);
                        },
                    )))
                    .child(btn("toggle-flow", "Flow", flow_on).on_click(cx.listener(
                        |this, _, _, cx| {
                            let next = !this.animate_flow.get();
                            this.animate_flow.set(next);
                            this.status_banner = if next {
                                "Flow Animation ON — marching-dash pulses streaming along typed wires.".into()
                            } else {
                                "Flow Animation OFF — back to zero idle frame ticks.".into()
                            };
                            this.canvas.update(cx, |_, cx| cx.notify());
                            cx.notify();
                        },
                    )))
                    .child(
                        btn("toggle-lineage", "Lineage", self.lineage_emphasis)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.lineage_emphasis = !this.lineage_emphasis;
                                if this.search.is_some() {
                                    this.refresh_search(cx);
                                } else {
                                    this.set_lineage_emphasis(cx);
                                }
                                cx.notify();
                            })),
                    )
                    .child(btn("btn-dissolve", "Dissolve", false)
                        .opacity(if can_dissolve { 1.0 } else { 0.42 })
                        .when(can_dissolve, |btn| btn.on_click(cx.listener(|this, _, window, cx| {
                            this.dissolve_selection(window, cx);
                        })))),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .child(btn("btn-find", "Find", self.search.is_some()).on_click(cx.listener(
                        |this, _, window, cx| this.toggle_search(window, cx),
                    )))
                    .child(
                        btn("btn-undo", "Undo", false)
                            .opacity(if can_undo { 1.0 } else { 0.42 })
                            .on_click(cx.listener(|this, _, window, cx| {
                                if this.canvas.update(cx, |c, cx| c.undo(window, cx)) {
                                    this.last_param_step = None;
                                    this.reconcile_document(cx);
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        btn("btn-redo", "Redo", false)
                            .opacity(if can_redo { 1.0 } else { 0.42 })
                            .on_click(cx.listener(|this, _, window, cx| {
                                if this.canvas.update(cx, |c, cx| c.redo(window, cx)) {
                                    this.last_param_step = None;
                                    this.reconcile_document(cx);
                                    cx.notify();
                                }
                            })),
                    )
                    .child(btn("btn-fit", "Fit", false).on_click(cx.listener(
                        |this, _, window, cx| this.run_action(&StudioAction::Fit, window, cx),
                    )))
                    .child(
                        btn("camera-back", "←", false)
                            .aria_label("Previous camera view")
                            .opacity(if can_back { 1.0 } else { 0.42 })
                            .when(can_back, |button| button.on_click(cx.listener(|this, _, window, cx| {
                                this.canvas.update(cx, |canvas, cx| canvas.navigate_back(Some(ViewportTransition::FAST), window, cx));
                                cx.notify();
                            }))),
                    )
                    .child(
                        btn("camera-forward", "→", false)
                            .aria_label("Next camera view")
                            .opacity(if can_forward { 1.0 } else { 0.42 })
                            .when(can_forward, |button| button.on_click(cx.listener(|this, _, window, cx| {
                                this.canvas.update(cx, |canvas, cx| canvas.navigate_forward(Some(ViewportTransition::FAST), window, cx));
                                cx.notify();
                            }))),
                    )
                    .child(
                        div()
                            .px(px(7.0))
                            .py(px(4.0))
                            .rounded(px(5.0))
                            .bg(hsla(0.62, 0.22, 0.14, 1.0))
                            .text_size(px(10.5))
                            .text_color(hsla(0.60, 0.14, 0.78, 1.0))
                            .child(format!("{zoom_pct}%")),
                    ),
            )
    }
}
