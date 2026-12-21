extern crate gpui_kit as gpui;

use gpui::base::ThemeAppearance;
use gpui::{
    AppContext as _, ParentElement as _, Styled as _, TestAppContext, VisualTestContext, div, px,
    size,
};
use jellyflow::{CanvasPoint, Graph, GraphSource as _, GraphStore, Node, NodeSizing, ToolMode};
use jellyflow_gpui_kit::{CanvasAppearance, CanvasTheme, FlowCanvas, node_renderer};

#[gpui::test]
fn best_practices_gpui_kit_recipe(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let mut graph: Graph = Graph::new();
    graph.add_node(
        Node::new("recipe", CanvasPoint::new(80., 80.), ())
            .with_sizing(NodeSizing::fixed(220., 100.)),
    );
    let source = cx.new(|_| GraphStore::new(graph));
    let window = cx.open_window(size(px(640.), px(480.)), move |_, cx| {
        FlowCanvas::new(
            "best-practices",
            source,
            node_renderer(|_, context, _, _| {
                div()
                    .size_full()
                    .child(context.selectable_text("body", "Study notes"))
            }),
            cx,
        )
        .with_tool_mode(ToolMode::Select)
        .with_appearance(
            CanvasAppearance::default()
                .with_theme(CanvasTheme::for_appearance(ThemeAppearance::Light)),
        )
        .with_edge_splice_resolver(|source, output, input| {
            source.port(output).is_some() && source.port(input).is_some()
        })
    });
    let canvas = window.root(cx).unwrap();
    let mut ui = VisualTestContext::from_window(window.into(), cx);
    ui.refresh().unwrap();
    ui.read(|cx| {
        let canvas = canvas.read(cx);
        assert_eq!(canvas.frame_stats().mounted_nodes, 1);
        assert_eq!(canvas.tool_mode(), ToolMode::Select);
        assert_eq!(
            canvas.appearance().theme,
            CanvasTheme::for_appearance(ThemeAppearance::Light)
        );
    });
    assert_eq!(
        CanvasTheme::for_appearance(ThemeAppearance::Dark),
        CanvasTheme::dark()
    );
}
