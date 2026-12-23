//! Compile-checked integration recipes mirroring `docs/best-practices.md` Section 7B.

mod rendering_v015;

use gpui::{
    AppContext as _, Context, IntoElement as _, ParentElement as _, Styled as _, TestAppContext,
    div, px,
};
use jellyflow::{
    BranchLayoutMode, CanvasPoint, CanvasSize, DropCommitOutcome, DropIntent, Edge, EdgeAnchor,
    Graph, GraphChange, GraphStore, Node, NodeSizing, ViewportTransition,
};
use jellyflow_gpui::{FlowCanvas, node_renderer};

use crate::support::mount_canvas;

#[gpui::test]
fn best_practices_gpui_integration_recipe_compiles_and_runs(cx: &mut TestAppContext) {
    let mut graph = Graph::new();
    let a = graph.add_node(
        Node::new("card", CanvasPoint::new(0.0, 0.0), ())
            .with_sizing(NodeSizing::fixed(120.0, 60.0)),
    );
    let b = graph.add_node(
        Node::new("card", CanvasPoint::new(260.0, 0.0), ())
            .with_sizing(NodeSizing::fixed(120.0, 60.0)),
    );
    graph.add_edge(Edge::between_nodes(a, b));
    let store = cx.new(|_| GraphStore::new(graph));

    let renderer = node_renderer(|_source, ctx, _window, _cx| {
        let size = ctx
            .item
            .explicit_size
            .unwrap_or(CanvasSize::new(120.0, 60.0));
        if !ctx.item.shows_full_detail() {
            return div()
                .w(px(size.width))
                .h(px(size.height))
                .overflow_hidden()
                .into_any_element();
        }
        let body = ctx.nowheel(ctx.nodrag(div().size_full()));
        div()
            .w(px(size.width))
            .h(px(size.height))
            .child(body)
            .into_any_element()
    });

    let (_handle, mut vcx, canvas) =
        mount_canvas(cx, move |cx: &mut Context<FlowCanvas<GraphStore>>| {
            FlowCanvas::new("my-canvas", store, renderer, cx)
                .with_workflow_preset()
                .with_drop_handler(|target, _view, request| {
                    if let (DropIntent::SpliceEdge { edge, .. }, [node]) =
                        (request.preview.intent, request.drag_roots.as_slice())
                    {
                        let mut batch = request.default_batch;
                        batch.changes.push(GraphChange::SpliceNodeOntoEdge {
                            edge,
                            node: *node,
                            in_anchor: EdgeAnchor::default(),
                            out_anchor: EdgeAnchor::default(),
                            allow_replace_existing: false,
                        });
                        return DropCommitOutcome::from_apply(
                            target.apply_change_batch(&batch),
                            true,
                        );
                    }
                    DropCommitOutcome::Unhandled
                })
        });

    vcx.update(|window, cx| {
        canvas.update(cx, |canvas, cx| {
            canvas.set_branch_layout_mode(BranchLayoutMode::Right, cx);
            assert!(canvas.fit_content_avoiding_minimap(
                24.0,
                Some(ViewportTransition::SPRING),
                window,
                cx,
            ));
            assert!(!canvas.is_content_offscreen());
        });
    });
}
