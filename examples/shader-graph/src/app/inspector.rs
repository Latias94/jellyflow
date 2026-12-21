use super::{SPHERE_CELL_PX, SPHERE_GRID_SIZE, ShaderGraphWorkspace};
use crate::model::{PortType, ShaderNode};
use gpui_kit::base::SelectableText;
use gpui_kit::{
    ClipboardItem, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, hsla, prelude::FluentBuilder as _, px,
};
use jellyflow::NodeId;
use std::time::Duration;

// A burst of clicks on one stepper is one edit. A pause starts another undo step.
const STEP_BURST: Duration = Duration::from_millis(500);

fn stepped_value(data: &ShaderNode, is_b: bool, direction: f32) -> Option<f32> {
    let (value, (lo, hi, step)) = if is_b {
        (data.param_b, data.param_b_range)
    } else {
        (data.param_a, data.param_a_range)
    };
    let next = (value + direction * step).clamp(lo, hi);
    (next != value).then_some(next)
}

impl ShaderGraphWorkspace {
    pub(super) fn nudge_param(
        &mut self,
        node_id: NodeId,
        is_param_b: bool,
        delta_sign: f32,
        cx: &mut Context<Self>,
    ) {
        let Some(node) = self.store.read(cx).graph().nodes.get(&node_id) else {
            return;
        };
        let Some(value) = stepped_value(&node.data, is_param_b, delta_sign) else {
            return;
        };
        let now = cx.background_executor().now();
        let key = format!("shader:{node_id:?}:{is_param_b}:{delta_sign}");
        let result = self.store.update(cx, |store, cx| {
            if store.can_redo()
                || self
                    .last_param_step
                    .is_none_or(|last| now.duration_since(last) > STEP_BURST)
            {
                store.seal_undo_group();
            }
            let result = store.update_node_data_coalesced(node_id, key, |data| {
                if is_param_b {
                    data.param_b = value;
                } else {
                    data.param_a = value;
                }
            });
            if result.is_ok() {
                cx.notify();
            }
            result
        });
        match result {
            Ok(()) => {
                self.last_param_step = Some(now);
                self.reconcile_document(cx);
            }
            Err(error) => self.status_banner = format!("Cannot change parameter: {error}"),
        }
        cx.notify();
    }

    pub(super) fn render_inspector(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let grid_size = SPHERE_GRID_SIZE;
        let cell_px = SPHERE_CELL_PX;
        let mut sphere_box = div()
            .w(px(grid_size as f32 * cell_px))
            .h(px(grid_size as f32 * cell_px))
            .flex()
            .flex_col();

        for row in 0..grid_size {
            let mut row_div = div().flex().h(px(cell_px));
            for col in 0..grid_size {
                let color = self
                    .cached_sphere
                    .get(row * grid_size + col)
                    .copied()
                    .flatten();
                let mut cell = div().w(px(cell_px)).h(px(cell_px));
                if let Some(hsla_col) = color {
                    cell = cell.bg(hsla_col);
                }
                row_div = row_div.child(cell);
            }
            sphere_box = sphere_box.child(row_div);
        }

        let selected_info = self.inspector_node(cx).and_then(|nid| {
            self.store
                .read(cx)
                .graph()
                .nodes
                .get(&nid)
                .map(|n| (nid, n.data.clone()))
        });
        let (node_count, edge_count) = {
            let g = self.store.read(cx).graph();
            (
                g.nodes
                    .values()
                    .filter(|n| !n.data.is_comment_group())
                    .count(),
                g.edges.len(),
            )
        };

        let legend_pill = |ty: PortType| {
            div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .px(px(6.0))
                .py(px(2.0))
                .rounded(px(99.0))
                .bg(hsla(0.62, 0.20, 0.145, 0.95))
                .border_1()
                .border_color(hsla(0.62, 0.18, 0.24, 0.85))
                .child(div().w(px(6.5)).h(px(6.5)).rounded_full().bg(ty.color()))
                .child(
                    div()
                        .text_size(px(9.0))
                        .text_color(hsla(0.60, 0.14, 0.84, 0.95))
                        .child(ty.label()),
                )
        };

        let wgsl_copy = self.cached_wgsl.clone();
        let wgsl_selection_tint = hsla(0.54, 0.88, 0.62, 0.28);

        div()
            .w(px(372.0))
            .h_full()
            .bg(hsla(0.62, 0.24, 0.10, 1.0))
            .border_l_1()
            .border_color(hsla(0.62, 0.18, 0.22, 0.95))
            .p(px(12.0))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .overflow_hidden()
            // 1. Live PBR Material Preview Swatch.
            .child(
                div()
                    .w_full()
                    .rounded(px(10.0))
                    .bg(hsla(0.62, 0.24, 0.075, 1.0))
                    .border_1()
                    .border_color(hsla(0.62, 0.18, 0.23, 0.95))
                    .p(px(10.0))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(hsla(0.0, 0.0, 0.94, 1.0))
                                    .child("Live PBR Material Preview"),
                            )
                            .child(
                                div()
                                    .text_size(px(9.5))
                                    .text_color(hsla(0.54, 0.78, 0.68, 0.92))
                                    .child(format!("{node_count} nodes · {edge_count} wires")),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(184.0))
                            .rounded(px(8.0))
                            .bg(hsla(0.63, 0.26, 0.06, 1.0))
                            .border_1()
                            .border_color(hsla(0.62, 0.18, 0.19, 0.9))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(sphere_box),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(5.0))
                            .child(legend_pill(PortType::Float))
                            .child(legend_pill(PortType::Vec2))
                            .child(legend_pill(PortType::Vec3))
                            .child(legend_pill(PortType::Vec4))
                            .child(legend_pill(PortType::Texture2D)),
                    ),
            )
            // 2. Selected Node Inspector & Parameter Steppers.
            .child(
                div()
                    .w_full()
                    .rounded(px(10.0))
                    .bg(hsla(0.62, 0.22, 0.125, 1.0))
                    .border_1()
                    .border_color(hsla(0.62, 0.18, 0.24, 0.95))
                    .p(px(10.0))
                    .flex()
                    .flex_col()
                    .gap(px(7.0))
                    .when_some(selected_info.clone(), |panel, (nid, data)| {
                        panel
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .w(px(7.0))
                                                    .h(px(7.0))
                                                    .rounded_full()
                                                    .bg(data.category().badge_color()),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(hsla(0.0, 0.0, 0.95, 1.0))
                                                    .child(data.title.clone()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(9.5))
                                            .text_color(hsla(0.60, 0.14, 0.68, 0.9))
                                            .child(data.display_subtitle(self.store.read(cx), nid).into_owned()),
                                    ),
                            )
                            .when(data.has_param_a(), |p| {
                                p.child(self.render_param_stepper(
                                    nid,
                                    false,
                                    &data,
                                    cx,
                                ))
                            })
                            .when(data.has_param_b(), |p| {
                                p.child(self.render_param_stepper(
                                    nid,
                                    true,
                                    &data,
                                    cx,
                                ))
                            })
                            .when(!data.has_param_a() && !data.has_param_b(), |p| {
                                p.child(
                                    div()
                                        .text_size(px(10.0))
                                        .text_color(hsla(0.60, 0.12, 0.65, 0.9))
                                        .child("No scalar parameters on this node."),
                                )
                            })
                    })
                    .when(selected_info.is_none(), |panel| {
                        panel.child(
                            div()
                                .text_size(px(10.0))
                                .text_color(hsla(0.60, 0.12, 0.65, 0.9))
                                .child("Select a node to inspect parameters."),
                        )
                    }),
            )
            // 3. Live Topological WGSL Fragment Shader Preview + Copy WGSL + Selectable Lines.
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.0))
                    .w_full()
                    .rounded(px(10.0))
                    .bg(hsla(0.62, 0.25, 0.075, 1.0))
                    .border_1()
                    .border_color(hsla(0.62, 0.18, 0.22, 0.95))
                    .p(px(10.0))
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .overflow_hidden()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(hsla(0.54, 0.82, 0.72, 1.0))
                                    .child("Live WGSL Fragment Shader (Preview)"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .text_size(px(9.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if self.cached_has_cycle {
                                                hsla(0.02, 0.86, 0.64, 0.98)
                                            } else {
                                                hsla(0.43, 0.75, 0.58, 0.95)
                                            })
                                            .child(if self.cached_has_cycle {
                                                "Cycle Detected"
                                            } else {
                                                "DAG Valid"
                                            }),
                                    )
                                    .child(
                                        div()
                                            .id("copy-wgsl-btn")
                                            .px(px(6.0))
                                            .py(px(2.0))
                                            .rounded(px(4.5))
                                            .bg(hsla(0.62, 0.20, 0.18, 0.95))
                                            .border_1()
                                            .border_color(hsla(0.62, 0.18, 0.30, 0.9))
                                            .text_size(px(9.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(hsla(0.60, 0.14, 0.88, 0.98))
                                            .cursor_pointer()
                                            .hover(|s| s.bg(hsla(0.54, 0.56, 0.30, 0.95)))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    wgsl_copy.clone(),
                                                ));
                                                this.status_banner =
                                                    "Copied generated WGSL fragment shader to clipboard."
                                                        .into();
                                                cx.notify();
                                            }))
                                            .child("Copy WGSL"),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .id("wgsl-code-scroll")
                            .flex_1()
                            .min_h(px(0.0))
                            .overflow_y_scroll()
                            .cursor_text()
                            .flex()
                            .flex_col()
                            .gap(px(2.5))
                            .children(self.cached_wgsl.lines().enumerate().map(|(ix, line)| {
                                let col = if line.trim_start().starts_with("//") {
                                    hsla(0.60, 0.14, 0.52, 0.95)
                                } else if line.trim_start().starts_with("@")
                                    || line.trim_start().starts_with("fn ")
                                    || line.trim_start().starts_with("return ")
                                {
                                    hsla(0.73, 0.82, 0.78, 0.98)
                                } else {
                                    hsla(0.57, 0.26, 0.84, 0.95)
                                };
                                div()
                                    .text_size(px(9.2))
                                    .text_color(col)
                                    .child(
                                        SelectableText::new(("wgsl-line", ix), line.to_owned())
                                            .selection_color(wgsl_selection_tint),
                                    )
                            })),
                    ),
            )
    }

    fn render_param_stepper(
        &self,
        node_id: NodeId,
        is_param_b: bool,
        data: &ShaderNode,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (label, value) = if is_param_b {
            (data.param_b_label, data.param_b)
        } else {
            (data.param_a_label, data.param_a)
        };
        let dec_id = if is_param_b {
            "param-b-dec"
        } else {
            "param-a-dec"
        };
        let inc_id = if is_param_b {
            "param-b-inc"
        } else {
            "param-a-inc"
        };
        let step_btn = |id: &'static str, text: &'static str, direction: f32| {
            let enabled = stepped_value(data, is_param_b, direction).is_some();
            div()
                .id(id)
                .w(px(22.0))
                .h(px(20.0))
                .rounded(px(4.0))
                .bg(hsla(0.62, 0.20, 0.20, 1.0))
                .border_1()
                .border_color(hsla(0.62, 0.18, 0.32, 0.9))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(11.0))
                .font_weight(FontWeight::BOLD)
                .text_color(hsla(0.0, 0.0, 0.92, 1.0))
                .opacity(if enabled { 1.0 } else { 0.42 })
                .when(enabled, |button| {
                    button
                        .cursor_pointer()
                        .hover(|s| s.bg(hsla(0.54, 0.62, 0.34, 1.0)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.nudge_param(node_id, is_param_b, direction, cx);
                        }))
                })
                .child(text)
        };
        div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_size(px(10.5))
                    .text_color(hsla(0.60, 0.14, 0.78, 0.95))
                    .child(label),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(step_btn(dec_id, "-", -1.0))
                    .child(
                        div()
                            .w(px(44.0))
                            .text_size(px(10.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(0.54, 0.88, 0.74, 1.0))
                            .flex()
                            .justify_center()
                            .child(format!("{value:.2}")),
                    )
                    .child(step_btn(inc_id, "+", 1.0)),
            )
    }
}
