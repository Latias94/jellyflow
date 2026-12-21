use gpui::{AppContext as _, Entity, Focusable as _, Styled as _, TestAppContext, div};
use jellyflow::{
    CanvasPoint, Graph, GraphChange, GraphCommandTarget as _, GraphStore, Node, NodeSizing,
};
use jellyflow_gpui::{FlowCanvas, FlowCanvasEvent, node_renderer};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::support::{RejectingStore, mount_canvas, secondary_keystroke};

#[gpui::test]
fn controlled_source_rejection_emits_mutation_rejected_not_graph_mutated(cx: &mut TestAppContext) {
    let mut graph = Graph::<String, (), ()>::new();
    let id = graph.add_node(
        Node::new("card", CanvasPoint::new(10.0, 20.0), "locked".to_owned())
            .with_sizing(NodeSizing::fixed(160.0, 80.0)),
    );
    let store = cx.new(|_| RejectingStore {
        port_scans: Cell::new(0),
        inner: GraphStore::new(graph),
    });
    let renderer = node_renderer(|_src: &Entity<RejectingStore>, _ctx, _, _| div().size_full());
    let (_, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new("rejecting-canvas", store, renderer, cx)
    });

    let mutated = Rc::new(Cell::new(false));
    let rejected_msg = Rc::new(RefCell::new(None::<String>));
    let mutated_c = mutated.clone();
    let rejected_c = rejected_msg.clone();

    vcx.update(|_window, cx| {
        cx.subscribe(&canvas, move |_c, ev, _cx| match ev {
            FlowCanvasEvent::GraphMutated => mutated_c.set(true),
            FlowCanvasEvent::MutationRejected(error) => {
                *rejected_c.borrow_mut() = Some(error.to_string());
            }
            _ => {}
        })
        .detach();
    });

    let applied = vcx.update(|window, cx| {
        canvas.update(cx, |c, cx| {
            c.apply_layout_animated(window, cx, |_, _| {
                Ok::<_, ()>(vec![GraphChange::MoveNodes(vec![(
                    id,
                    CanvasPoint::new(400.0, 300.0),
                )])])
            })
            .unwrap()
        })
    });
    assert!(!applied, "rejected mutation must return Ok(false)");
    assert!(!mutated.get(), "GraphMutated must NOT fire on rejection");
    assert_eq!(rejected_msg.borrow().as_deref(), Some("read-only document"));
}

#[gpui::test]
fn successful_custom_copy_takes_precedence_without_a_clipboard_hint(cx: &mut TestAppContext) {
    let mut graph = Graph::new();
    let id = graph.add_node(Node::new("card", CanvasPoint::default(), String::new()));
    let source = cx.new(|_| RejectingStore {
        port_scans: Cell::new(0),
        inner: GraphStore::new(graph),
    });
    let (window, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new(
            "custom-clipboard",
            source,
            node_renderer(|_, _, _, _| div().size_full()),
            cx,
        )
    });
    vcx.update(|w, cx| {
        w.focus(&canvas.read(cx).focus_handle(cx), cx);
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("system".into()));
        canvas.update(cx, |c, cx| {
            c.select_node(Some(id), cx);
            assert!(c.copy_selection(cx));
            assert!(!c.source().read(cx).has_graph_clipboard());
        });
    });
    vcx.dispatch_keystroke(window, secondary_keystroke("v", false));
    assert_eq!(
        vcx.read(|cx| canvas.read(cx).source().read(cx).inner.graph().nodes.len()),
        2
    );
}
