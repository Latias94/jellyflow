use jellyflow::{GraphChange, GraphSource};
use jellyflow_open_gpui::{EdgeLabelContext, NodeToolbarContext};
use open_gpui::{
    AnyElement, App, Focusable, IntoElement, ParentElement, Styled, WeakEntity, Window, div, px,
};
use open_gpui_ui_components::prelude::{Sizable, Size};
use open_gpui_ui_components::{Button, ButtonVariant};

use crate::nodes::ShowcaseStore;

use super::{ShowcaseApp, on_btn};

pub(super) fn node_toolbar(
    context: NodeToolbarContext<ShowcaseStore>,
    app: &WeakEntity<ShowcaseApp>,
    cx: &App,
) -> Option<AnyElement> {
    let canvas = context.canvas.upgrade()?;
    let theme = canvas.read(cx).theme();
    let store = context.source.read(cx);
    let node = context.node;
    let facts = store.node(node)?;
    let mut tools = div()
        .flex()
        .items_center()
        .gap(px(3.0))
        .p(px(3.0))
        .rounded(px(7.0))
        .bg(theme.node_header_bg)
        .border_1()
        .border_color(theme.node_border)
        .child(
            Button::new("toolbar-duplicate-node", "Duplicate Node")
                .variant(ButtonVariant::Ghost)
                .with_size(Size::XSmall)
                .on_activate(on_btn(context.canvas.clone(), |canvas, window, cx| {
                    canvas.duplicate_selection(cx);
                    canvas.focus_handle(cx).focus(window, cx);
                })),
        );
    if !facts.group {
        tools = tools.child(
            Button::new("toolbar-wrap-node", "Wrap in Group")
                .variant(ButtonVariant::Ghost)
                .with_size(Size::XSmall)
                .on_activate(on_btn(app.clone(), move |app, window, cx| {
                    if let Some(bounds) = app.bounds_for_group([node], cx) {
                        app.add_group_frame(bounds, cx);
                    }
                    cx.focus_view(app.canvas(), window);
                })),
        );
    }
    if store.policy().node_deletable(&facts) {
        tools = tools.child(
            Button::new("toolbar-delete-node", "Delete Node")
                .variant(ButtonVariant::Ghost)
                .with_size(Size::XSmall)
                .on_activate(on_btn(context.canvas, move |canvas, window, cx| {
                    canvas.apply_changes(
                        &[GraphChange::Delete {
                            nodes: vec![node],
                            edges: Vec::new(),
                        }],
                        cx,
                    );
                    canvas.focus_handle(cx).focus(window, cx);
                })),
        );
    }
    Some(tools.into_any_element())
}

pub(super) fn workflow_edge_label(
    context: EdgeLabelContext<ShowcaseStore>,
    _window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let text = context.label?;
    let canvas = context.canvas.upgrade()?;
    let theme = canvas.read(cx).theme();
    let edge = context.edge;
    let store = context.source.read(cx);
    let facts = store.edge(edge)?;
    let border = if context.selected {
        theme.edge_selected
    } else if context.hovered {
        theme.edge_hover
    } else {
        theme.edge_label_border
    };
    let mut chip = div()
        .flex()
        .items_center()
        .gap(px(4.0))
        .px(px(6.0))
        .py(px(2.0))
        .bg(theme.edge_label_bg)
        .rounded(px(6.0))
        .border_1()
        .border_color(border)
        .child(
            div()
                .text_xs()
                .text_color(theme.edge_label_text)
                .child(text),
        );
    if context.selected || context.hovered {
        let bent = facts.route.center().is_some();
        if bent || store.policy().edge_deletable(&facts) {
            let label = if bent {
                "Reset Edge Bend"
            } else {
                "Delete Edge"
            };
            chip = chip.child(
                Button::new("workflow-edge-action", label)
                    .variant(ButtonVariant::Ghost)
                    .with_size(Size::XSmall)
                    .on_activate(on_btn(context.canvas, move |canvas, window, cx| {
                        if bent {
                            canvas.reset_edge_bend(edge, cx);
                        } else {
                            canvas.apply_changes(&[GraphChange::Disconnect(edge)], cx);
                        }
                        canvas.focus_handle(cx).focus(window, cx);
                    })),
            );
        }
    }
    Some(chip.into_any_element())
}
