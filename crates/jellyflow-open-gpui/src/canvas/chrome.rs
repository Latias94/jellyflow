use jellyflow::{
    BendHandleItem, EdgeLabelItem, GraphSource, InteractionPresentation, ReconnectKnobItem,
    ResizeHandle, ResizeHandleItem, ViewRect, ViewSize, ViewportTransform,
};
use open_gpui::{
    AnyElement, App, Bounds, CursorStyle, Element, ElementId, GlobalElementId, InspectorElementId,
    InteractiveElement, IntoElement, LayoutId, MouseButton, ParentElement, Pixels, Styled,
    WeakEntity, Window, div, point, px,
};

use crate::theme::GraphTheme;

use super::{CanvasDataSource, GraphCanvas, slots::ToolbarPlacement};

/// Renders pill badges at edge midpoints (offset upward when a bend handle occupies the midpoint).
pub(crate) fn render_edge_labels(
    labels: Vec<EdgeLabelItem>,
    src: &impl GraphSource,
    theme: GraphTheme,
) -> Vec<AnyElement> {
    labels
        .into_iter()
        .filter_map(|label| {
            let text = src.edge(label.edge)?.label?.into_owned();
            Some(render_edge_label_pill(label, text, theme))
        })
        .collect()
}

pub(super) fn position_edge_label(item: EdgeLabelItem, child: impl IntoElement) -> AnyElement {
    let mut anchor = div().absolute().left(px(item.screen_pos.x));
    if item.has_bend_handle {
        anchor = anchor
            .top(px(item.screen_pos.y - 12.0))
            .h_0()
            .flex()
            .items_end();
    } else {
        anchor = anchor.top(px(item.screen_pos.y - 10.0));
    }
    anchor.child(child).into_any_element()
}

pub(super) fn render_edge_label_pill(
    label: EdgeLabelItem,
    text: String,
    theme: GraphTheme,
) -> AnyElement {
    let pill = div()
        .px(px(6.0))
        .py(px(1.5))
        .rounded(px(999.0))
        .bg(theme.edge_label_bg)
        .border_1()
        .border_color(if label.selected {
            theme.edge_selected
        } else {
            theme.edge_label_border
        })
        .text_xs()
        .text_color(theme.edge_label_text)
        .child(text);
    position_edge_label(label, pill)
}

pub(super) fn position_toolbar(
    node: ViewRect,
    viewport: ViewSize,
    placement: ToolbarPlacement,
    gap: f32,
    child: AnyElement,
) -> AnyElement {
    div()
        .absolute()
        .left_0()
        .top_0()
        .child(ToolbarElement {
            node,
            viewport,
            placement,
            gap,
            child,
        })
        .into_any_element()
}

struct ToolbarElement {
    node: ViewRect,
    viewport: ViewSize,
    placement: ToolbarPlacement,
    gap: f32,
    child: AnyElement,
}

impl Element for ToolbarElement {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let width = bounds.size.width.as_f32();
        let height = bounds.size.height.as_f32();
        let node = self.node;
        let left = node.origin.x - self.gap - width;
        let right = node.origin.x + node.size.width + self.gap;
        let top = node.origin.y - self.gap - height;
        let bottom = node.origin.y + node.size.height + self.gap;
        let center_x = node.origin.x + (node.size.width - width) * 0.5;
        let center_y = node.origin.y + (node.size.height - height) * 0.5;
        let max_x = (self.viewport.width - width).max(0.0);
        let max_y = (self.viewport.height - height).max(0.0);
        let flip = |preferred, opposite, max| {
            if (0.0..=max).contains(&preferred) || !(0.0..=max).contains(&opposite) {
                preferred
            } else {
                opposite
            }
        };
        let (x, y) = match self.placement {
            ToolbarPlacement::Top => (center_x, flip(top, bottom, max_y)),
            ToolbarPlacement::Bottom => (center_x, flip(bottom, top, max_y)),
            ToolbarPlacement::Left => (flip(left, right, max_x), center_y),
            ToolbarPlacement::Right => (flip(right, left, max_x), center_y),
        };
        let offset = point(px(x.clamp(0.0, max_x)), px(y.clamp(0.0, max_y)));
        window.with_element_offset(offset, |window| self.child.prepaint(window, cx));
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

/// Renders zoom-invariant screen-space 4-corner resize handles for selected resizable nodes.
pub(crate) fn render_resize_handles<S: CanvasDataSource + 'static>(
    handles: Vec<ResizeHandleItem>,
    theme: GraphTheme,
    canvas_weak: WeakEntity<GraphCanvas<S>>,
) -> Vec<AnyElement> {
    handles
        .into_iter()
        .map(|item| {
            let cursor = match item.handle {
                ResizeHandle::TopLeft | ResizeHandle::BottomRight => {
                    CursorStyle::ResizeUpLeftDownRight
                }
                ResizeHandle::TopRight | ResizeHandle::BottomLeft => {
                    CursorStyle::ResizeUpRightDownLeft
                }
                ResizeHandle::Right => CursorStyle::ResizeLeftRight,
                ResizeHandle::Bottom => CursorStyle::ResizeUpDown,
            };
            let weak = canvas_weak.clone();
            div()
                .absolute()
                .left(px(item.screen_pos.x - 7.0))
                .top(px(item.screen_pos.y - 7.0))
                .size(px(14.0))
                .flex()
                .items_center()
                .justify_center()
                .cursor(cursor)
                .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                    let win_ev = ev.window_event();
                    cx.stop_propagation();
                    if let Some(canvas) = weak.upgrade() {
                        canvas.update(cx, |this, cx| {
                            this.handle_resize_handle_mouse_down(
                                item.node,
                                item.handle,
                                win_ev.position,
                                window,
                                cx,
                            );
                        });
                    }
                })
                .child(
                    div()
                        .size(px(8.0))
                        .rounded(px(2.0))
                        .bg(theme.node_bg)
                        .border_2()
                        .border_color(theme.node_selected_border),
                )
                .into_any_element()
        })
        .collect()
}

/// Renders floating endpoint reconnect grab knobs on selected edges.
pub(crate) fn render_reconnect_knobs<S: CanvasDataSource + 'static>(
    knobs: Vec<ReconnectKnobItem>,
    theme: GraphTheme,
    canvas_weak: WeakEntity<GraphCanvas<S>>,
) -> Vec<AnyElement> {
    knobs
        .into_iter()
        .map(|item| {
            let knob_weak = canvas_weak.clone();
            div()
                .absolute()
                .left(px(item.screen_pos.x - 8.0))
                .top(px(item.screen_pos.y - 8.0))
                .size(px(16.0))
                .flex()
                .items_center()
                .justify_center()
                .cursor(CursorStyle::OpenHand)
                .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                    let win_ev = ev.window_event();
                    cx.stop_propagation();
                    if let Some(canvas) = knob_weak.upgrade() {
                        canvas.update(cx, |this, cx| {
                            this.handle_edge_reconnect_mouse_down(
                                item.edge,
                                item.endpoint,
                                win_ev.position,
                                window,
                                cx,
                            );
                        });
                    }
                })
                .child(
                    div()
                        .size(px(10.0))
                        .rounded(px(999.0))
                        .bg(theme.node_bg)
                        .border_2()
                        .border_color(theme.edge_selected),
                )
                .into_any_element()
        })
        .collect()
}

/// Renders floating midpoint bend handles on selected `Orthogonal` / `SmoothStep` edges.
/// Dragging shifts `EdgeRoute::center`; double-clicking resets to automatic routing (`center: None`).
pub(crate) fn render_edge_bend_handles<S: CanvasDataSource + 'static>(
    handles: Vec<BendHandleItem>,
    theme: GraphTheme,
    canvas_weak: WeakEntity<GraphCanvas<S>>,
) -> Vec<AnyElement> {
    handles
        .into_iter()
        .map(|item| {
            let weak = canvas_weak.clone();
            div()
                .absolute()
                .left(px(item.screen_pos.x - 8.0))
                .top(px(item.screen_pos.y - 8.0))
                .size(px(16.0))
                .flex()
                .items_center()
                .justify_center()
                .cursor(CursorStyle::OpenHand)
                .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                    let win_ev = ev.window_event();
                    cx.stop_propagation();
                    if let Some(canvas) = weak.upgrade() {
                        canvas.update(cx, |this, cx| {
                            if win_ev.click_count >= 2 {
                                this.reset_edge_bend(item.edge, cx);
                            } else {
                                this.handle_edge_bend_mouse_down(
                                    item.edge,
                                    win_ev.position,
                                    window,
                                    cx,
                                );
                            }
                        });
                    }
                })
                .child(
                    div()
                        .size(px(9.0))
                        .rounded(px(2.5))
                        .bg(if item.has_custom_center {
                            theme.edge_selected
                        } else {
                            theme.node_bg
                        })
                        .border_2()
                        .border_color(theme.edge_selected),
                )
                .into_any_element()
        })
        .collect()
}

/// Renders a compact floating badge explaining why a snapped candidate connection was rejected.
pub(crate) fn render_rejection_badge(
    presentation: &InteractionPresentation,
    viewport: ViewportTransform,
    theme: GraphTheme,
) -> Option<AnyElement> {
    let preview = presentation.connection_preview.as_ref()?;
    if preview.valid != Some(false) {
        return None;
    }
    let reason = preview.rejection.as_ref()?.to_string();
    let screen = viewport.screen_point_for_canvas(preview.cursor_canvas)?;
    Some(
        div()
            .absolute()
            .left(px(screen.x + 14.0))
            .top(px((screen.y - 26.0).max(6.0)))
            .px(px(8.0))
            .py(px(3.0))
            .rounded(px(6.0))
            .bg(theme.node_header_bg.opacity(0.96))
            .border_1()
            .border_color(theme.edge_preview_invalid)
            .text_xs()
            .text_color(theme.edge_preview_invalid)
            .child(reason)
            .into_any_element(),
    )
}
