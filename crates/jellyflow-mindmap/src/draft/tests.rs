use super::*;
use jellyflow::{Edge, EdgeAnchor, Graph, GraphStore, Node};

#[test]
fn partial_reorder_preserves_live_siblings_and_deletion_filters_incident_edges() {
    let [root, a, b, c] = [1, 2, 3, 4].map(NodeId::from_u64);
    let mut graph = Graph::new();
    for (order, id) in [root, a, b, c].into_iter().enumerate() {
        let mut node = Node::new("card", CanvasPoint::default(), ()).with_id(id);
        node.branch_parent = (id != root).then_some(root);
        node.sibling_order = order as i64;
        graph.add_node(node);
    }
    for (i, target) in [(1, b), (2, c)] {
        graph.add_edge(
            Edge::with_anchors(a, EdgeAnchor::default(), target, EdgeAnchor::default(), ())
                .with_id(EdgeId::from_u64(i)),
        );
    }
    let store = GraphStore::<(), (), ()>::new(graph);
    let mut draft = Draft::new(&store);
    draft.set_children(Some(root), vec![a, c]);
    assert_eq!(children(&draft, Some(root)), [a, b, c]);
    draft.remove(FxHashSet::from_iter([b])).unwrap();
    assert_eq!(children(&draft, Some(root)), [a, c]);
    let mut incident = vec![];
    draft.for_each_node_edge(a, &mut |edge| incident.push(edge));
    assert_eq!(incident, [EdgeId::from_u64(2)]);
    draft.for_each_node_edge(b, &mut |_| panic!("deleted node has an edge"));
}
