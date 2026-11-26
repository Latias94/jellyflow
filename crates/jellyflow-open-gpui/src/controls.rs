use jellyflow::GraphStore;
use open_gpui::{
    AnyElement, Context, CursorStyle, InteractiveElement, IntoElement, MouseButton, ParentElement,
    Render, ScrollWheelIntent, Styled, Subscription, WeakEntity, Window, div, px,
};

use crate::canvas::{CanvasDataSource, GraphCanvas};
use crate::minimap::{HudCorner, position_in_corner};
use crate::theme::GraphTheme;

/// Configuration for the floating [`CanvasControls`] HUD.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CanvasControlsConfig {
    pub corner: HudCorner,
    pub margin_px: f32,
    pub show_zoom_percent: bool,
}

impl Default for CanvasControlsConfig {
    fn default() -> Self {
        Self {
            corner: HudCorner::BottomLeft,
            margin_px: 12.0,
            show_zoom_percent: true,
        }
    }
}

impl CanvasControlsConfig {
    #[must_use]
    pub const fn with_corner(mut self, corner: HudCorner) -> Self {
        self.corner = corner;
        self
    }

    #[must_use]
    pub const fn with_zoom_percent(mut self, show: bool) -> Self {
        self.show_zoom_percent = show;
        self
    }
}

/// Standalone Open GPUI zoom/reset/fit controls bar bound to a `GraphCanvas<S>`.
pub struct CanvasControls<S: CanvasDataSource + 'static = GraphStore> {
    canvas: WeakEntity<GraphCanvas<S>>,
    config: CanvasControlsConfig,
    canvas_sub: Option<Subscription>,
}

impl<S: CanvasDataSource + 'static> CanvasControls<S> {
    #[must_use]
    pub fn new(canvas: WeakEntity<GraphCanvas<S>>, config: CanvasControlsConfig) -> Self {
        Self {
            canvas,
            config,
            canvas_sub: None,
        }
    }
}

impl<S: CanvasDataSource + 'static> Render for CanvasControls<S> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(canvas_entity) = self.canvas.upgrade() else {
            return div().into_any_element();
        };
        if self.canvas_sub.is_none() {
            self.canvas_sub = Some(cx.observe(&canvas_entity, |_, _, cx| cx.notify()));
        }
        let canvas_ref = canvas_entity.read(cx);
        let theme = canvas_ref.resolve_theme(window, cx);
        render_controls_bar(
            self.canvas.clone(),
            canvas_ref.viewport().zoom,
            theme,
            self.config,
        )
    }
}

pub(crate) fn render_controls_overlay<S: CanvasDataSource + 'static>(
    canvas: WeakEntity<GraphCanvas<S>>,
    zoom: f32,
    theme: GraphTheme,
    config: CanvasControlsConfig,
) -> AnyElement {
    let bar = render_controls_bar(canvas, zoom, theme, config);
    position_in_corner(bar, config.corner, config.margin_px)
}

fn render_controls_bar<S: CanvasDataSource + 'static>(
    canvas: WeakEntity<GraphCanvas<S>>,
    zoom: f32,
    theme: GraphTheme,
    config: CanvasControlsConfig,
) -> AnyElement {
    let zoom_out_weak = canvas.clone();
    let zoom_reset_weak = canvas.clone();
    let zoom_in_weak = canvas.clone();
    let fit_weak = canvas;

    let mut bar = div()
        .flex()
        .items_center()
        .gap(px(2.0))
        .p(px(4.0))
        .rounded(px(8.0))
        .bg(theme.node_header_bg.opacity(0.94))
        .border_1()
        .border_color(theme.node_border)
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
        .on_scroll(|_, _, _| ScrollWheelIntent::handled().stop_propagation())
        .child(control_button("-", theme, move |_, cx| {
            if let Some(c) = zoom_out_weak.upgrade() {
                c.update(cx, |this, cx| this.zoom_by(1.0 / 1.2, cx));
            }
        }));

    if config.show_zoom_percent {
        let pct = format!("{}%", (zoom * 100.0).round() as i32);
        bar = bar.child(control_button(pct, theme, move |_, cx| {
            if let Some(c) = zoom_reset_weak.upgrade() {
                c.update(cx, |this, cx| this.reset_zoom(cx));
            }
        }));
    }

    bar = bar
        .child(control_button("+", theme, move |_, cx| {
            if let Some(c) = zoom_in_weak.upgrade() {
                c.update(cx, |this, cx| this.zoom_by(1.2, cx));
            }
        }))
        .child(
            div()
                .w(px(1.0))
                .h(px(14.0))
                .mx(px(2.0))
                .bg(theme.node_border),
        )
        .child(control_button("Fit", theme, move |_, cx| {
            if let Some(c) = fit_weak.upgrade() {
                c.update(cx, |this, cx| {
                    this.fit_view(false, cx);
                });
            }
        }));

    bar.into_any_element()
}

fn control_button(
    label: impl Into<String>,
    theme: GraphTheme,
    on_click: impl Fn(&mut Window, &mut open_gpui::App) + 'static,
) -> AnyElement {
    div()
        .px(px(7.0))
        .py(px(3.0))
        .rounded(px(5.0))
        .cursor(CursorStyle::PointingHand)
        .text_xs()
        .text_color(theme.node_title)
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            cx.stop_propagation();
            on_click(window, cx);
        })
        .child(label.into())
        .into_any_element()
}
