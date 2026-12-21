use super::{Arc, CanvasPoint, CanvasRect, CanvasView, LiveNodeRects};
use crate::{
    BranchSummary, CanvasSize, Graph, GraphStore, MeasurementKind, Node, ViewportTransform,
};

#[test]
fn summary_bounds_reuse_resting_and_live_snapshots_until_relevant_geometry_changes() {
    let mut graph: Graph = Graph::new();
    let parent = graph.add_node(Node::new("root", CanvasPoint::default(), ()));
    let target = graph.add_node(
        Node::new("target", CanvasPoint::new(220.0, 0.0), ()).with_branch_parent(parent, 0),
    );
    let leaf = graph.add_node(
        Node::new("leaf", CanvasPoint::new(400.0, 180.0), ()).with_branch_parent(target, 0),
    );
    graph.add_node(
        Node::new("outer summary", CanvasPoint::new(660.0, 64.0), ())
            .with_branch_summary(BranchSummary::new(parent, [target])),
    );
    graph.add_node(
        Node::new("inner summary", CanvasPoint::new(560.0, 120.0), ())
            .with_branch_summary(BranchSummary::new(target, [leaf])),
    );
    let mut store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    let resting = LiveNodeRects::default();
    let cached = view.summary_bounds(&resting);
    assert!(cached.subtrees[&target].right() >= cached.subtrees[&leaf].right());
    assert!(Arc::ptr_eq(&cached, &view.clone().summary_bounds(&resting)));
    assert!(view.set_viewport(ViewportTransform::new(CanvasPoint::default(), 2.0).unwrap()));
    assert!(Arc::ptr_eq(&cached, &view.summary_bounds(&resting)));

    let mut live = LiveNodeRects::default();
    let leaf_rect = CanvasRect::new(
        CanvasPoint::new(1200.0, 180.0),
        CanvasSize::new(100.0, 50.0),
    );
    live.insert(leaf, Some(leaf_rect));
    let preview = view.summary_bounds(&live);
    assert_eq!(preview.subtrees[&leaf], leaf_rect);
    assert_eq!(preview.subtrees[&target].right(), leaf_rect.right());
    assert!(Arc::ptr_eq(&preview, &view.summary_bounds(&live)));
    assert!(Arc::ptr_eq(&cached, &view.summary_bounds(&resting)));
    live.insert(leaf, leaf_rect.translated(CanvasPoint::new(150.0, 0.0)));
    assert!(!Arc::ptr_eq(&preview, &view.summary_bounds(&live)));

    assert!(view.set_node_geometry(&store, leaf, leaf_rect, None, MeasurementKind::Canonical));
    let measured = view.summary_bounds(&resting);
    assert_eq!(measured.subtrees[&leaf].size, leaf_rect.size);
    assert!(!Arc::ptr_eq(&cached, &measured));
    assert!(view.set_view_collapsed(&store, target, Some(true)));
    let folded = view.summary_bounds(&resting);
    assert!(!folded.subtrees.contains_key(&leaf));
    assert_eq!(
        folded.subtrees[&target],
        view.node_rect(&store, target).unwrap()
    );

    store.delete([leaf], []);
    view.sync_graph(&store);
    assert!(!Arc::ptr_eq(&folded, &view.summary_bounds(&resting)));

    let source = store.graph();
    let mut raw_view = CanvasView::new();
    raw_view.sync_graph(source);
    let before = raw_view.summary_bounds(&resting);
    let mut snapshot = raw_view.clone();
    snapshot.sync_graph(source);
    assert!(Arc::ptr_eq(&before, &snapshot.summary_bounds(&resting)));
}
