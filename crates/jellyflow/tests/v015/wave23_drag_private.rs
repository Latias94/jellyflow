use super::{expand_drag_carry, visit_container_subtree};
use crate::{CanvasPoint, CanvasView, GestureSettings, Graph, GraphPolicy, Node};
use rustc_hash::FxHashSet;

#[test]
fn nested_collapsed_containers_visit_each_hidden_member_once() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(
        Node::new("root", CanvasPoint::default(), ())
            .with_is_container(true)
            .with_container_collapsed(true),
    );
    let mut members = vec![root];
    for depth in 1..512 {
        let child = graph.add_node(
            Node::new("nested", CanvasPoint::new(0.0, depth as f32), ())
                .with_is_container(true)
                .with_container_collapsed(true)
                .with_container(*members.last().unwrap()),
        );
        members.push(child);
    }
    let leaf = graph.add_node(
        Node::new("leaf", CanvasPoint::new(0.0, 512.0), ())
            .with_container(*members.last().unwrap()),
    );
    let mut view = CanvasView::new();
    view.sync_graph(&graph);
    assert!(view.is_node_effectively_visible(root));
    assert!(!view.is_node_effectively_visible(leaf));

    let mut visited = FxHashSet::default();
    let mut visited_children = Vec::new();
    for &seed in &members {
        visit_container_subtree(&view, seed, &mut visited, |child| {
            visited_children.push(child)
        });
    }
    members.push(leaf);
    assert_eq!(visited.len(), members.len());
    assert_eq!(visited_children, &members[1..]);

    let mut carried = vec![root];
    expand_drag_carry(
        &graph,
        &view,
        &GraphPolicy::default(),
        GestureSettings::default(),
        &mut carried,
    );
    assert_eq!(carried, members);
}
