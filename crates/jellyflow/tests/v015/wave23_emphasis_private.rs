use std::sync::Arc;

use crate::{
    CanvasPoint, CanvasSize, CanvasView, Edge, EmphasisMode, Graph, GraphDelta, GraphStore, Node,
    NodeSizing, SelectionMode,
};

#[test]
fn geometry_only_deltas_keep_the_emphasis_reach() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(Node::new("root", CanvasPoint::default(), ()));
    let next = graph.add_node(Node::new("next", CanvasPoint::new(200.0, 0.0), ()));
    let edge = graph.add_edge(Edge::between_nodes(root, next));
    let mut store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    view.selection_mut()
        .select_node(root, SelectionMode::Replace);
    view.set_emphasis_mode(EmphasisMode::selection_neighborhood(1));

    let initial = view.cached_emphasis(&store).unwrap();
    assert!(initial.nodes.contains(&next));
    let mut delta = GraphDelta::default();
    delta.dirty_nodes.push(next);
    store
        .move_nodes([(next, CanvasPoint::new(300.0, 6.0))])
        .unwrap();
    view.sync_delta(&store, &delta);
    assert!(Arc::ptr_eq(
        &initial,
        &view.cached_emphasis(&store).unwrap()
    ));
    store
        .resize_node(next, NodeSizing::fixed_size(CanvasSize::new(80.0, 36.0)))
        .unwrap();
    view.sync_delta(&store, &delta);
    assert!(Arc::ptr_eq(
        &initial,
        &view.cached_emphasis(&store).unwrap()
    ));

    assert!(view.set_view_node_hidden(&store, next, true));
    let hidden = view.cached_emphasis(&store).unwrap();
    assert!(!Arc::ptr_eq(&initial, &hidden));
    assert!(!hidden.nodes.contains(&next));
    assert!(view.set_view_node_hidden(&store, next, false));
    let visible = view.cached_emphasis(&store).unwrap();
    assert!(visible.nodes.contains(&next));

    store.delete([], [edge]);
    let mut delta = GraphDelta::default();
    delta.removed_edges.push(edge);
    view.sync_delta(&store, &delta);
    let disconnected = view.cached_emphasis(&store).unwrap();
    assert!(!Arc::ptr_eq(&visible, &disconnected));
    assert!(!disconnected.nodes.contains(&next));
}
