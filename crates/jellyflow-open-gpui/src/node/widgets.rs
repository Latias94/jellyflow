use jellyflow::CanvasSize;
use open_gpui::{
    AnyElement, App, Hsla, InteractiveElement, IntoElement, MouseButton, ParentElement, Styled,
    div, px,
};

use crate::canvas::CanvasDataSource;

use super::context::NodeContext;

/// Optional styled node card helper for fast, consistent custom node authoring.
pub struct NodeCard {
    title: String,
    badge: Option<String>,
    accent: Option<Hsla>,
    width: Option<f32>,
    header_action: Option<AnyElement>,
    rows: Vec<AnyElement>,
    footer: Option<AnyElement>,
}

impl NodeCard {
    #[must_use]
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            badge: None,
            accent: None,
            width: None,
            header_action: None,
            rows: Vec::new(),
            footer: None,
        }
    }

    #[must_use]
    pub fn badge(mut self, badge: impl Into<String>) -> Self {
        self.badge = Some(badge.into());
        self
    }

    #[must_use]
    pub const fn accent(mut self, color: Hsla) -> Self {
        self.accent = Some(color);
        self
    }

    #[must_use]
    pub const fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    #[must_use]
    pub fn header_action(mut self, el: impl IntoElement) -> Self {
        self.header_action = Some(el.into_any_element());
        self
    }

    #[must_use]
    pub fn row(mut self, el: impl IntoElement) -> Self {
        self.rows.push(el.into_any_element());
        self
    }

    #[must_use]
    pub fn footer(mut self, el: impl IntoElement) -> Self {
        self.footer = Some(el.into_any_element());
        self
    }

    /// Finishes the card using `ctx` for theme, selection border, and header drag handle.
    ///
    /// Clicking anywhere inside the body or footer bubbles to `NodeFrameElement` (which selects
    /// and raises the node without stealing focus from inner inputs or starting a card drag).
    #[must_use]
    pub fn build<S: CanvasDataSource + 'static>(
        self,
        ctx: &NodeContext<S>,
        cx: &App,
    ) -> AnyElement {
        let theme = ctx.theme(cx);
        let selected = ctx.is_selected(cx);
        let border_color = if selected {
            theme.node_selected_border
        } else {
            theme.node_border
        };

        let mut header_left = div().flex().items_center().gap(px(6.0)).child(
            div()
                .text_sm()
                .text_color(theme.node_title)
                .child(self.title),
        );
        if let Some(badge) = self.badge {
            header_left = header_left.child(
                div()
                    .px(px(6.0))
                    .py(px(1.0))
                    .rounded(px(4.0))
                    .bg(self.accent.unwrap_or(theme.port_border).opacity(0.22))
                    .text_xs()
                    .text_color(self.accent.unwrap_or(theme.node_title))
                    .child(badge),
            );
        }

        let mut header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .px(px(10.0))
            .py(px(7.0))
            .bg(theme.node_header_bg)
            .border_b_1()
            .border_color(theme.node_border)
            .child(header_left);
        if let Some(action) = self.header_action {
            header = header.child(
                div()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(action),
            );
        }

        let mut body = div().flex().flex_col().flex_1().gap(px(8.0)).p(px(10.0));
        for row in self.rows {
            body = body.child(row);
        }

        let mut card = div()
            .flex()
            .flex_col()
            .rounded(px(theme.node_radius))
            .bg(theme.node_bg)
            .border_1()
            .border_color(border_color)
            .overflow_hidden()
            .child(ctx.drag_handle(header, cx))
            .child(body);

        if let Some(sz) = ctx.explicit_size(cx) {
            card = card.w(px(sz.width)).h(px(sz.height));
        } else if let Some(width) = self.width {
            card = card.w(px(width));
        }
        if let Some(footer) = self.footer {
            card = card.child(
                div()
                    .px(px(10.0))
                    .py(px(6.0))
                    .border_t_1()
                    .border_color(theme.node_border)
                    .text_xs()
                    .text_color(theme.node_muted)
                    .child(footer),
            );
        }
        card.into_any_element()
    }
}

/// Optional styled backdrop frame helper for spatial group/comment nodes (`Node::group_frame`).
///
/// Renders a translucent tinted container with a draggable header strip so dragging the header
/// carries contained higher-`z_index` nodes (or hold `Alt`/`Option` to move the frame alone).
pub struct GroupFrame {
    title: String,
    badge: Option<String>,
    accent: Option<Hsla>,
    header_action: Option<AnyElement>,
}

impl GroupFrame {
    #[must_use]
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            badge: None,
            accent: None,
            header_action: None,
        }
    }

    #[must_use]
    pub fn badge(mut self, badge: impl Into<String>) -> Self {
        self.badge = Some(badge.into());
        self
    }

    #[must_use]
    pub const fn accent(mut self, color: Hsla) -> Self {
        self.accent = Some(color);
        self
    }

    #[must_use]
    pub fn header_action(mut self, el: impl IntoElement) -> Self {
        self.header_action = Some(el.into_any_element());
        self
    }

    #[must_use]
    pub fn build<S: CanvasDataSource + 'static>(
        self,
        ctx: &NodeContext<S>,
        cx: &App,
    ) -> AnyElement {
        let theme = ctx.theme(cx);
        let selected = ctx.is_selected(cx);
        let accent = self.accent.unwrap_or(theme.node_selected_border);
        let border_color = if selected {
            theme.node_selected_border
        } else {
            accent.opacity(0.42)
        };
        let sz = ctx
            .explicit_size(cx)
            .unwrap_or(CanvasSize::new(360.0, 220.0));

        let mut header_left = div().flex().items_center().gap(px(6.0)).child(
            div()
                .text_xs()
                .text_color(theme.node_title)
                .child(self.title),
        );
        if let Some(badge) = self.badge {
            header_left = header_left.child(
                div()
                    .px(px(5.0))
                    .py(px(1.0))
                    .rounded(px(4.0))
                    .bg(accent.opacity(0.22))
                    .text_xs()
                    .text_color(accent)
                    .child(badge),
            );
        }

        let mut header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .px(px(10.0))
            .py(px(6.0))
            .bg(accent.opacity(0.16))
            .border_b_1()
            .border_color(border_color)
            .child(header_left);
        if let Some(action) = self.header_action {
            header = header.child(
                div()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(action),
            );
        }

        div()
            .w(px(sz.width))
            .h(px(sz.height))
            .flex()
            .flex_col()
            .rounded(px(theme.node_radius + 2.0))
            .bg(accent.opacity(0.06))
            .border_1()
            .border_color(border_color)
            .overflow_hidden()
            .child(ctx.drag_handle(header, cx))
            .child(div().flex_1())
            .into_any_element()
    }
}
