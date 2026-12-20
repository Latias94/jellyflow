use super::commands::node_state_actions;
use super::{ShaderGraphWorkspace, StudioAction};
use crate::model::NodeTemplate;
use gpui_kit::{
    Context, Div, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    Stateful, StatefulInteractiveElement as _, Styled as _, Window, div, hsla,
    prelude::FluentBuilder as _, px,
};
use jellyflow::{ContextMenuRequest, HitTarget, ViewSize};

impl ShaderGraphWorkspace {
    fn render_context_menu(
        &self,
        request: ContextMenuRequest,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let graph = self.store.read(cx).graph();
        let node = match request.target {
            HitTarget::Node(node) | HitTarget::Resize(node, _) | HitTarget::Connect(node, _) => {
                Some(node)
            }
            HitTarget::Port(port) => graph.ports.get(&port).map(|port| port.node),
            _ => None,
        };
        let (heading, rows): (&str, Vec<(&str, Option<StudioAction>)>) = if let Some(node) = node {
            let mut rows: Vec<_> = [("Rename  F2", Some(StudioAction::Rename(node)))]
                .into_iter()
                .chain(
                    node_state_actions(graph, &[node])
                        .into_iter()
                        .map(|(label, action)| (label, Some(action))),
                )
                .collect();
            let group = (!self.alignment_targets(cx).is_empty()).then_some(StudioAction::Group);
            rows.insert(rows.len() - 1, ("Group Selected", group));
            ("Node", rows)
        } else if let HitTarget::Edge(edge)
        | HitTarget::Bend(edge)
        | HitTarget::Reconnect(edge, _) = request.target
        {
            (
                "Wire",
                vec![
                    (
                        "Insert Reroute Knot",
                        Some(StudioAction::InsertReroute(edge, request.view_pos)),
                    ),
                    ("Route Around Cards", Some(StudioAction::RouteWire(edge))),
                    ("Delete Wire", Some(StudioAction::DeleteWire(edge))),
                ],
            )
        } else {
            (
                "Quick Add Node",
                NodeTemplate::ALL
                    .iter()
                    .map(|&template| {
                        (
                            template.label(),
                            Some(StudioAction::AddNode(template, request.canvas_pos)),
                        )
                    })
                    .chain([
                        ("Shoal DAG Layout", Some(StudioAction::Layout)),
                        ("Fit View", Some(StudioAction::Fit)),
                    ])
                    .collect(),
            )
        };
        let pos = self.canvas.read(cx).clamp_overlay_pos(
            request.view_pos,
            ViewSize::new(204.0, 36.0 + rows.len() as f32 * 26.0),
            8.0,
        );
        studio_panel()
            .id("shader-context-menu")
            .occlude()
            .track_focus(&self.context_menu_focus)
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.context_menu = None;
                cx.notify();
            }))
            .absolute()
            .left(px(pos.x))
            .top(px(pos.y))
            .w(px(204.0))
            .p(px(5.0))
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(24.0))
                    .px(px(7.0))
                    .flex()
                    .items_center()
                    .border_b_1()
                    .border_color(hsla(0.62, 0.18, 0.28, 1.0))
                    .text_size(px(10.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(0.60, 0.16, 0.68, 1.0))
                    .child(heading.to_owned()),
            )
            .children(rows.into_iter().map(|(label, action)| {
                chrome_button(label.to_owned(), label.to_owned())
                    .h(px(26.0))
                    .justify_start()
                    .when(action.is_none(), |row| row.opacity(0.40))
                    .when_some(action, |row, action| {
                        row.on_click(cx.listener(move |this, _, window, cx| {
                            this.run_action(&action, window, cx)
                        }))
                    })
            }))
    }
}

impl Render for ShaderGraphWorkspace {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.reconcile_document(cx);

        div()
            .size_full()
            .capture_key_down(cx.listener(Self::handle_workspace_key))
            .bg(hsla(0.62, 0.24, 0.085, 1.0))
            .flex()
            .flex_col()
            .child(self.render_toolbar(cx))
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.0))
                    .w_full()
                    .flex()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .h_full()
                            .relative()
                            .child(self.canvas.clone())
                            .when_some(self.quick_add.as_ref(), |pane, menu| {
                                pane.child(self.render_quick_add_popup(menu, cx))
                            })
                            .when_some(self.search.as_ref(), |pane, search| {
                                pane.child(self.render_search(search, cx))
                            })
                            .when_some(self.context_menu, |pane, request| {
                                pane.child(self.render_context_menu(request, cx))
                            }),
                    )
                    .child(self.render_inspector(cx)),
            )
            .child(
                div()
                    .w_full()
                    .h(px(26.0))
                    .px(px(12.0))
                    .bg(hsla(0.62, 0.24, 0.095, 1.0))
                    .border_t_1()
                    .border_color(hsla(0.62, 0.18, 0.21, 0.95))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(hsla(0.60, 0.16, 0.76, 0.95))
                            .child(self.status_banner.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(9.5))
                            .text_color(hsla(0.60, 0.14, 0.58, 0.95))
                            .child("Blueprint Preset · Ctrl+C/V/D · Ctrl+Z/Y · Ctrl+RightDrag Cut"),
                    ),
            )
    }
}

pub(super) fn studio_panel() -> Div {
    div()
        .rounded(px(8.0))
        .bg(hsla(0.62, 0.23, 0.135, 0.99))
        .border_1()
        .border_color(hsla(0.62, 0.19, 0.35, 0.95))
        .shadow_md()
}

pub(super) fn chrome_button(
    id: impl Into<gpui_kit::ElementId>,
    label: impl Into<gpui_kit::SharedString>,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .flex()
        .justify_center()
        .items_center()
        .px(px(7.0))
        .py(px(3.0))
        .rounded(px(5.0))
        .text_size(px(11.0))
        .text_color(hsla(0.60, 0.14, 0.90, 1.0))
        .whitespace_nowrap()
        .cursor_pointer()
        .hover(|style| style.bg(hsla(0.54, 0.37, 0.24, 1.0)))
        .child(label.into())
}
