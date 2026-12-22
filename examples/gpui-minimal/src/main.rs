#![forbid(unsafe_code)]

#[cfg(any(
    target_os = "windows",
    target_os = "macos",
    target_os = "linux",
    target_os = "freebsd"
))]
use gpui::{
    App, AppContext as _, Bounds, Entity, FontWeight, ParentElement as _, QuitMode, Styled as _,
    WindowBounds, WindowOptions, div, px, size,
};
#[cfg(any(
    test,
    target_os = "windows",
    target_os = "macos",
    target_os = "linux",
    target_os = "freebsd"
))]
use jellyflow::{CanvasPoint, Edge, Graph, GraphStore, Node, NodeSizing};
#[cfg(any(
    target_os = "windows",
    target_os = "macos",
    target_os = "linux",
    target_os = "freebsd"
))]
use jellyflow_gpui::{CanvasAppearance, CanvasTheme, FlowCanvas, MiniMapStyle, node_renderer_mut};

#[cfg(any(
    test,
    target_os = "windows",
    target_os = "macos",
    target_os = "linux",
    target_os = "freebsd"
))]
fn example_graph() -> GraphStore<&'static str, (), ()> {
    let mut graph = Graph::new();
    let mut add_card = |title, x, y| {
        graph.add_node(
            Node::new("card", CanvasPoint::new(x, y), title)
                .with_sizing(NodeSizing::fixed(176.0, 64.0)),
        )
    };
    let idea = add_card("Idea", 150.0, 225.0);
    let sketch = add_card("Sketch", 450.0, 150.0);
    add_card("Notes", 390.0, 340.0);
    graph.add_edge(Edge::between_nodes(idea, sketch));
    GraphStore::new(graph)
}

#[cfg(any(
    target_os = "windows",
    target_os = "macos",
    target_os = "linux",
    target_os = "freebsd"
))]
fn main() {
    gpui_platform::application()
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(|cx: &mut App| {
            let bounds = Bounds::centered(None, size(px(860.0), px(580.0)), cx);
            let opening = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    ..WindowOptions::default()
                },
                |window, cx| {
                    window.set_window_title("Jellyflow GPUI Canvas");
                    let appearance_kind = window.appearance();
                    let theme = CanvasTheme::for_window_appearance(appearance_kind);
                    let minimap_style = if theme.background.l < 0.5 {
                        MiniMapStyle::floating_dark()
                    } else {
                        MiniMapStyle::floating_light()
                    };
                    let store = cx.new(|_| example_graph());
                    let renderer = node_renderer_mut(
                        move |store: &Entity<GraphStore<&'static str, (), ()>>, context, _, cx| {
                            let Some(node) = store.read(cx).graph().nodes.get(&context.id()) else {
                                return div();
                            };
                            context.set_accessible_label(node.data);
                            let border = if context.item.selected {
                                theme.handle_stroke
                            } else if context.item.hovered {
                                theme.edge_hover
                            } else {
                                theme.minimap_border
                            };
                            let card = div()
                                .size_full()
                                .flex()
                                .items_center()
                                .gap(px(context.scale_px(10.0)))
                                .px(px(context.scale_px(14.0)))
                                .rounded(px(context.scale_px(10.0)))
                                .bg(theme.handle_fill)
                                .border_color(border)
                                .shadow_sm()
                                .child(
                                    div()
                                        .w(px(context.scale_clamped(3.5, 2.0, 6.0)))
                                        .h(px(context.scale_px(24.0)))
                                        .rounded_full()
                                        .bg(theme.handle_stroke),
                                )
                                .child(
                                    div()
                                        .text_color(theme.edge_label_text)
                                        .text_size(px(context.font_px(14.5, 9.0, 24.0)))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(node.data),
                                );
                            if context.item.selected {
                                card.border_2()
                            } else {
                                card.border_1()
                            }
                        },
                    );
                    cx.new(|cx| {
                        FlowCanvas::new("spatial-canvas", store, renderer, cx)
                            .with_spatial_preset()
                            .with_offscreen_indicator_policy(
                                jellyflow::OffscreenIndicatorPolicy::standard(),
                            )
                            .with_appearance(
                                CanvasAppearance::default()
                                    .with_theme(theme)
                                    .with_minimap_style(minimap_style),
                            )
                    })
                },
            );
            cx.spawn(async move |cx| {
                if let Err(error) = opening.await {
                    eprintln!("Could not open the canvas window: {error}");
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();
        });
}

#[cfg(not(any(
    target_os = "windows",
    target_os = "macos",
    target_os = "linux",
    target_os = "freebsd"
)))]
fn main() {
    eprintln!("The canvas example requires a desktop GPUI platform.");
}

#[cfg(test)]
mod tests {
    #[test]
    fn example_contains_three_cards_and_one_edge() {
        let store = super::example_graph();
        assert_eq!(store.graph().nodes.len(), 3);
        assert_eq!(store.graph().edges.len(), 1);
        assert!(store.graph().validate().is_ok());
    }
}
