use gpui::{
    AppContext as _, Entity, Focusable as _, Modifiers, Styled as _, TestAppContext, div, px,
};
use jellyflow::{CanvasEvent, CanvasPoint, Edge, Graph, GraphStore, Node, NodeSizing, ToolMode};
use jellyflow_gpui::{FlowCanvas, FlowCanvasEvent, node_renderer};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::support::{mount_canvas, secondary_keystroke};

#[gpui::test]
fn knife_cut_tool_slices_edge_and_restores_on_secondary_z_undo(cx: &mut TestAppContext) {
    let mut graph = Graph::<String, (), ()>::new();
    let a = graph.add_node(
        Node::new("node", CanvasPoint::new(60.0, 200.0), "A".to_owned())
            .with_sizing(NodeSizing::fixed(140.0, 80.0)),
    );
    let b = graph.add_node(
        Node::new("node", CanvasPoint::new(420.0, 200.0), "B".to_owned())
            .with_sizing(NodeSizing::fixed(140.0, 80.0)),
    );
    let edge_id = graph.add_edge(Edge::between_nodes(a, b));
    let store = cx.new(|_| GraphStore::new(graph));
    let renderer =
        node_renderer(|_src: &Entity<GraphStore<String, (), ()>>, _ctx, _, _| div().size_full());

    let (window, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new("knife-cut-canvas", store, renderer, cx)
    });

    let cut_events = Rc::new(RefCell::new(Vec::<jellyflow::EdgeId>::new()));
    let cut_events_c = cut_events.clone();
    vcx.update(|_window, cx| {
        cx.subscribe(&canvas, move |_c, ev, _cx| {
            if let FlowCanvasEvent::Engine(CanvasEvent::EdgesCut { edges }) = ev {
                cut_events_c.borrow_mut().extend(edges.iter().copied());
            }
        })
        .detach();
        canvas.update(cx, |c, cx| {
            c.set_tool_mode(ToolMode::Cut, cx);
        });
    });
    vcx.refresh().expect("refresh in cut mode");

    // Drag knife vertically across the horizontal edge spanning x = 200..420, y = 240.
    vcx.simulate_mouse_down(
        gpui::point(px(310.0), px(140.0)),
        gpui::MouseButton::Left,
        Modifiers::default(),
    );
    vcx.simulate_mouse_move(
        gpui::point(px(310.0), px(340.0)),
        Some(gpui::MouseButton::Left),
        Modifiers::default(),
    );
    vcx.simulate_mouse_up(
        gpui::point(px(310.0), px(340.0)),
        gpui::MouseButton::Left,
        Modifiers::default(),
    );
    vcx.refresh().expect("refresh after knife cut");

    assert_eq!(*cut_events.borrow(), vec![edge_id]);
    assert!(
        vcx.read(|cx| canvas.read(cx).source().read(cx).graph().edges.is_empty()),
        "edge must be removed after knife cut"
    );

    // Undo via Cmd/Ctrl+Z restores the cut edge.
    vcx.dispatch_keystroke(window, secondary_keystroke("z", false));
    vcx.refresh().expect("refresh after undo");
    assert!(
        vcx.read(|cx| canvas
            .read(cx)
            .source()
            .read(cx)
            .graph()
            .edges
            .contains_key(&edge_id)),
        "Cmd/Ctrl+Z must restore the cut edge"
    );

    // Redo via Cmd/Ctrl+Shift+Z re-cuts the edge.
    vcx.dispatch_keystroke(window, secondary_keystroke("z", true));
    vcx.refresh().expect("refresh after redo");
    assert!(
        vcx.read(|cx| canvas.read(cx).source().read(cx).graph().edges.is_empty()),
        "Cmd/Ctrl+Shift+Z must re-apply the cut"
    );
}

#[gpui::test]
fn clipboard_copy_paste_and_duplicate_shortcuts_preserve_internal_edges(cx: &mut TestAppContext) {
    let mut graph = Graph::<String, (), ()>::new();
    let a = graph.add_node(
        Node::new("node", CanvasPoint::new(80.0, 120.0), "A".to_owned())
            .with_sizing(NodeSizing::fixed(140.0, 70.0)),
    );
    let b = graph.add_node(
        Node::new("node", CanvasPoint::new(320.0, 120.0), "B".to_owned())
            .with_sizing(NodeSizing::fixed(140.0, 70.0)),
    );
    graph.add_edge(Edge::between_nodes(a, b));
    let store = cx.new(|_| GraphStore::new(graph));
    let renderer =
        node_renderer(|_src: &Entity<GraphStore<String, (), ()>>, _ctx, _, _| div().size_full());

    let (window, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new("clipboard-canvas", store, renderer, cx)
    });

    let copies = Rc::new(Cell::new(0));
    let paste_counts = Rc::new(RefCell::new(Vec::new()));
    let selection_events = Rc::new(RefCell::new(Vec::new()));
    vcx.update(|window, cx| {
        let copies = copies.clone();
        let paste_counts = paste_counts.clone();
        let selection_events = selection_events.clone();
        cx.subscribe(&canvas, move |_, event, _| match event {
            FlowCanvasEvent::ClipboardCopied => copies.set(copies.get() + 1),
            FlowCanvasEvent::Engine(CanvasEvent::ClipboardPasted { nodes, edges }) => {
                paste_counts.borrow_mut().push((nodes.len(), edges.len()));
            }
            FlowCanvasEvent::Engine(CanvasEvent::SelectionChanged {
                selection,
                origin: jellyflow::ChangeOrigin::User,
            }) => selection_events.borrow_mut().push(selection.clone()),
            _ => {}
        })
        .detach();
        window.focus(&canvas.read(cx).focus_handle(cx), cx);
        canvas.update(cx, |c, cx| assert!(c.select_nodes([a, b], cx)));
    });
    vcx.refresh().expect("refresh with selection");

    // Copy and paste the selected nodes and their internal edge through canvas shortcuts.
    vcx.dispatch_keystroke(window, secondary_keystroke("c", false));
    assert_eq!(copies.get(), 1);
    vcx.dispatch_keystroke(window, secondary_keystroke("v", false));
    vcx.refresh().expect("refresh after paste");
    let selected_after_paste = vcx.read(|cx| canvas.read(cx).selection());
    let (nodes_after_paste, edges_after_paste) = vcx.read(|cx| {
        let g = canvas.read(cx).source().read(cx).graph();
        (g.nodes.len(), g.edges.len())
    });
    assert_eq!((nodes_after_paste, edges_after_paste), (4, 2));

    // Duplicate creates another 2 nodes + 1 internal edge.
    vcx.dispatch_keystroke(window, secondary_keystroke("d", false));
    vcx.refresh().expect("refresh after duplicate");
    let selected_after_duplicate = vcx.read(|cx| canvas.read(cx).selection());
    let (nodes_after_dup, edges_after_dup) = vcx.read(|cx| {
        let g = canvas.read(cx).source().read(cx).graph();
        (g.nodes.len(), g.edges.len())
    });
    assert_eq!((nodes_after_dup, edges_after_dup), (6, 3));
    assert_eq!(paste_counts.borrow().as_slice(), [(2, 1), (2, 1)]);

    // Undo removes the duplicated subgraph cleanly in one step.
    vcx.dispatch_keystroke(window, secondary_keystroke("z", false));
    vcx.refresh().expect("refresh after undo duplicate");
    let (nodes_after_undo, edges_after_undo) = vcx.read(|cx| {
        let g = canvas.read(cx).source().read(cx).graph();
        (g.nodes.len(), g.edges.len())
    });
    assert_eq!((nodes_after_undo, edges_after_undo), (4, 2));
    let selected_after_undo = vcx.read(|cx| canvas.read(cx).selection());
    assert_eq!(
        selection_events.borrow().as_slice(),
        [
            selected_after_paste,
            selected_after_duplicate,
            selected_after_undo
        ],
    );
}

#[gpui::test]
fn extra_modifier_shortcut_does_not_trigger_copy_and_paste_filters_focus_root(
    cx: &mut TestAppContext,
) {
    let mut graph = Graph::<String, (), ()>::new();
    let root = graph.add_node(
        Node::new("node", CanvasPoint::new(80.0, 120.0), "Root".to_owned())
            .with_sizing(NodeSizing::fixed(140.0, 70.0)),
    );
    let store = cx.new(|_| GraphStore::new(graph));
    let renderer =
        node_renderer(|_src: &Entity<GraphStore<String, (), ()>>, _ctx, _, _| div().size_full());

    let (window, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new("shortcut-focus-canvas", store, renderer, cx)
    });

    vcx.update(|window, cx| {
        window.focus(&canvas.read(cx).focus_handle(cx), cx);
        canvas.update(cx, |c, cx| assert!(c.select_node(Some(root), cx)));
    });
    vcx.refresh().expect("refresh selection");

    // Ctrl/Cmd + Alt + C must NOT trigger canvas copy (exact modifier check).
    let mut extra_mod = secondary_keystroke("c", false);
    extra_mod.modifiers.alt = true;
    vcx.dispatch_keystroke(window, extra_mod);
    vcx.dispatch_keystroke(window, secondary_keystroke("v", false));
    assert_eq!(
        vcx.read(|cx| canvas.read(cx).source().read(cx).graph().nodes.len()),
        1
    );

    vcx.update(|window, cx| {
        canvas.update(cx, |c, cx| c.set_focus_root(Some(root), false, window, cx));
    });
    vcx.refresh().expect("refresh focus root");
    vcx.dispatch_keystroke(window, secondary_keystroke("d", false));
    vcx.refresh()
        .expect("refresh after duplicate under focus root");

    let selected_after_dup =
        vcx.read(|cx| canvas.read(cx).engine().view().selection().nodes.clone());
    assert!(
        selected_after_dup.iter().all(|&id| id == root),
        "pasted invisible nodes outside focus_root must not be selected: {selected_after_dup:?}"
    );
}

#[gpui::test]
fn reload_revokes_bookmarks_copy_precedence_and_stale_selection(cx: &mut TestAppContext) {
    let mut graph: Graph = Graph::new();
    let id = graph.add_node(Node::new("card", CanvasPoint::new(100., 100.), ()));
    let source = cx.new(|_| GraphStore::new(graph));
    let (window, mut vcx, canvas) = mount_canvas(cx, move |cx| {
        FlowCanvas::new(
            "reload",
            source,
            node_renderer(|_, _, _, _| div().size_full()),
            cx,
        )
    });
    vcx.update(|w, cx| {
        w.focus(&canvas.read(cx).focus_handle(cx), cx);
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("system".into()));
        canvas.update(cx, |c, cx| {
            let mut selection = jellyflow::Selection::default();
            selection.nodes.insert(id);
            assert!(c.set_selection(selection.clone(), cx));
            assert!(!c.set_selection(selection, cx));
            c.save_bookmark("old", cx);
            assert!(c.copy_selection(cx));
            c.source().update(cx, |store, cx| {
                store.reload_graph(store.graph().clone()).unwrap();
                assert!(store.has_clipboard());
                cx.notify();
            });
            // The observer has not run yet. Even reused node IDs must be inert.
            assert!(!c.copy_selection(cx));
            assert!(!c.duplicate_selection(CanvasPoint::new(20., 20.), w, cx));
            assert!(c.bookmark("old").is_none());
        });
    });
    vcx.dispatch_keystroke(window, secondary_keystroke("v", false));
    assert_eq!(
        vcx.read(|cx| canvas.read(cx).source().read(cx).graph().nodes.len()),
        1
    );
}
