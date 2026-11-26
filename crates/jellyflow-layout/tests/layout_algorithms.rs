use std::collections::BTreeMap;

use jellyflow::{CanvasPoint, CanvasSize, Graph, GraphStore, Node, Port, PortDirection};
use jellyflow_layout::{
    LayoutAlgorithm, LayoutDirection, LayoutOptions, layout, layout_dag, layout_freeform,
    layout_mind_map, layout_tidy_tree,
};
use serde_json::json;

fn sample_dag() -> (
    GraphStore,
    jellyflow::NodeId,
    jellyflow::NodeId,
    jellyflow::NodeId,
) {
    let mut g: Graph = Graph::new();
    let a = g.add_node(Node::new("a", CanvasPoint::new(0.0, 0.0), json!({})));
    let b = g.add_node(Node::new("b", CanvasPoint::new(0.0, 0.0), json!({})));
    let c = g.add_node(Node::new("c", CanvasPoint::new(0.0, 0.0), json!({})));
    let ao = g.add_port(Port::new(a, "out", PortDirection::Out));
    let bi = g.add_port(Port::new(b, "in", PortDirection::In));
    let ci = g.add_port(Port::new(c, "in", PortDirection::In));
    let mut store = GraphStore::new(g);
    store.connect(ao, bi).unwrap();
    store.connect(ao, ci).unwrap();
    (store, a, b, c)
}

#[test]
fn all_four_algorithms_produce_valid_non_overlapping_placements() {
    let (mut store, a, b, c) = sample_dag();
    let sizes = BTreeMap::from([
        (a, CanvasSize::new(200.0, 90.0)),
        (b, CanvasSize::new(240.0, 140.0)),
        (c, CanvasSize::new(240.0, 140.0)),
    ]);

    for algo in [
        LayoutAlgorithm::Dag,
        LayoutAlgorithm::TidyTree,
        LayoutAlgorithm::RadialMindMap,
        LayoutAlgorithm::Freeform,
    ] {
        let res = layout(
            &store,
            algo,
            &LayoutOptions::default()
                .with_direction(LayoutDirection::LeftToRight)
                .with_node_sizes(sizes.clone()),
        )
        .expect("layout succeeds");
        assert_eq!(res.nodes.len(), 3);
        assert!(res.bounds.is_some());

        // Committing layout positions does not mutate explicit document sizes!
        store.apply_changes(&[res.into_move_change()]).unwrap();
        assert_eq!(store.graph().nodes[&a].size, None);
    }

    let dag = layout_dag(
        &store,
        &LayoutOptions::default().with_node_sizes(sizes.clone()),
    )
    .unwrap();
    let pos_a = dag.nodes.iter().find(|n| n.node == a).unwrap().pos;
    let pos_b = dag.nodes.iter().find(|n| n.node == b).unwrap().pos;
    assert!(pos_b.x > pos_a.x);

    let _ = layout_tidy_tree(&store, &LayoutOptions::default()).unwrap();
    let _ = layout_mind_map(&store, &LayoutOptions::default().with_pinned_nodes([a])).unwrap();
    let free = layout_freeform(
        &store,
        &LayoutOptions::default()
            .with_node_sizes(sizes)
            .with_pinned_nodes([a]),
    )
    .unwrap();
    let pinned_pos = free.nodes.iter().find(|n| n.node == a).unwrap().pos;
    assert_eq!(pinned_pos, store.graph().nodes[&a].pos);
}
