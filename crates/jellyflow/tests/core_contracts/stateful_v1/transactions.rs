use jellyflow::GraphSource as _;
use jellyflow::{
    ApplyOutcome, CanvasEngine, CanvasPoint, ChangeBatch, Edge, Graph, GraphChange, GraphStore,
    Node, NodeId,
};

use super::support::{VIEWPORT, applied, card, json_roundtrip};

#[test]
fn mute_and_lock_are_atomic_undo_steps_and_reach_the_scene() {
    let mut graph = Graph::new();
    let a = graph.add_node(card(1, 100.0, 100.0));
    let mut custom = card(2, 300.0, 100.0).with_resizable(true);
    custom.draggable = Some(true);
    let b = graph.add_node(custom);
    let edge = graph.add_edge(Edge::between_nodes(a, b));
    let mut store: GraphStore = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    engine.sync(&store);

    let missing = NodeId::from_u64(3);
    let original_revisions = store.revisions();
    assert!(store.set_nodes_muted([a, missing], true).is_err());
    assert!(store.set_nodes_locked([b, missing], true).is_err());
    assert!(!store.node(a).unwrap().muted);
    assert_eq!(store.node(b).unwrap().resizable, Some(true));
    assert!(!store.undo());
    assert_eq!(store.revisions(), original_revisions);

    assert!(store.set_nodes_muted([a, b, a], true).unwrap());
    let muted_revisions = store.revisions();
    assert_ne!(
        muted_revisions.spatial_key(),
        original_revisions.spatial_key()
    );
    assert!(!store.set_nodes_muted([a, b], true).unwrap());
    assert_eq!(store.revisions(), muted_revisions);
    assert!(store.set_nodes_locked([a, b], true).unwrap());
    assert!(!store.set_nodes_locked([a, b], true).unwrap());
    let plan = engine.begin_frame(&store, VIEWPORT);
    assert_eq!(plan.foreground_nodes.len(), 2);
    assert!(
        plan.foreground_nodes
            .iter()
            .all(|item| { item.muted && item.locked && !item.resizable })
    );
    assert_eq!(plan.visible_edges, [edge]);

    assert!(store.undo());
    assert_eq!(store.node(a).unwrap().draggable, None);
    assert_eq!(store.node(a).unwrap().resizable, None);
    assert_eq!(store.node(b).unwrap().draggable, Some(true));
    assert_eq!(store.node(b).unwrap().resizable, Some(true));
    let unlocked = engine.begin_frame(&store, VIEWPORT);
    assert!(
        unlocked
            .foreground_nodes
            .iter()
            .all(|item| item.muted && !item.locked)
    );
    assert!(store.undo());
    assert!(!store.node(a).unwrap().muted && !store.node(b).unwrap().muted);
    assert!(!store.undo());
    assert!(store.redo() && store.redo());
    let restored = engine.begin_frame(&store, VIEWPORT);
    assert!(
        restored
            .foreground_nodes
            .iter()
            .all(|item| item.muted && item.locked)
    );

    let edits = json_roundtrip(&[
        GraphChange::SetNodesMuted {
            nodes: vec![a, b],
            muted: false,
        },
        GraphChange::SetNodesLocked {
            nodes: vec![a, b],
            locked: false,
        },
    ]);
    let receipt = applied(store.apply_change_batch(&ChangeBatch::new(Vec::from(edits))));
    assert_eq!(receipt.delta.dirty_nodes, [a, b]);
    assert!(!store.node(a).unwrap().muted);
    assert!(!store.node(a).unwrap().locked);
    assert_eq!(store.node(a).unwrap().draggable, None);
    assert_eq!(store.node(a).unwrap().resizable, None);
    assert!(store.undo());
    assert!(store.node(a).unwrap().muted && store.node(b).unwrap().muted);
    assert!(store.node(a).unwrap().locked && store.node(b).unwrap().locked);
    assert_eq!(store.node(a).unwrap().draggable, None);
    assert_eq!(store.node(b).unwrap().resizable, Some(true));
    assert!(matches!(
        store.apply_change_batch(&ChangeBatch::new(vec![
            GraphChange::SetNodesMuted {
                nodes: vec![a, b],
                muted: false
            },
            GraphChange::SetNodesLocked {
                nodes: vec![missing],
                locked: false
            },
        ])),
        ApplyOutcome::Rejected(_)
    ));
    assert!(store.node(a).unwrap().muted && store.node(b).unwrap().muted);

    let mut clipboard = store.copy_subgraph([a, b]);
    let (pasted, edges) = store
        .paste_subgraph(&mut clipboard, CanvasPoint::new(0.0, 100.0))
        .unwrap();
    assert_eq!(edges.len(), 1);
    assert!(pasted.iter().all(|&id| store.node(id).unwrap().muted));

    let mut legacy = serde_json::to_value(card(4, 0.0, 0.0).with_muted(true)).unwrap();
    assert_eq!(
        legacy.as_object_mut().unwrap().remove("muted"),
        Some(true.into())
    );
    assert!(!serde_json::from_value::<Node>(legacy).unwrap().muted);
}

#[test]
fn deleting_cycles_clears_both_parent_axes_on_the_survivor() {
    let mut graph: Graph = Graph::new();
    let first = NodeId::from_u64(1);
    let second = NodeId::from_u64(2);
    graph.add_node(
        card(1, 100.0, 100.0)
            .with_is_container(true)
            .with_branch_parent(second, 0)
            .with_container(second),
    );
    graph.add_node(
        card(2, 200.0, 100.0)
            .with_is_container(true)
            .with_branch_parent(first, 0)
            .with_container(first),
    );
    let survivor = graph.add_node(
        card(3, 300.0, 100.0)
            .with_branch_parent(first, 0)
            .with_container(second),
    );
    assert!(graph.validate().is_err());
    let mut store = GraphStore::new(graph);
    assert_eq!(
        store.delete([first, second], []).removed_nodes,
        [first, second]
    );
    let node = store.node(survivor).unwrap();
    assert_eq!((node.branch_parent, node.container), (None, None));
    assert!(store.graph().validate().is_ok());
    assert!(store.undo());
    let node = store.node(survivor).unwrap();
    assert_eq!(
        (node.branch_parent, node.container),
        (Some(first), Some(second))
    );
    assert!(store.redo());
    let node = store.node(survivor).unwrap();
    assert_eq!((node.branch_parent, node.container), (None, None));
}
