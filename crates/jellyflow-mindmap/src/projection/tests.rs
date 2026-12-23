use super::*;
use jellyflow::{BranchSummary, CanvasPoint, Graph, Node};

#[test]
fn projected_visibility_and_proxies_match_both_live_hierarchies() {
    let id = NodeId::from_u64;
    let card = |i| Node::new("card", CanvasPoint::default(), ()).with_id(id(i));
    let child = |i, parent| card(i).with_branch_parent(id(parent), i as i64);
    let mut hidden = child(8, 1).with_collapsed(true);
    hidden.hidden = true;
    let mut graph: Graph = Graph::new();
    for node in [
        card(1),
        child(2, 1).with_container(id(11)),
        child(3, 1),
        card(4).with_branch_summary(BranchSummary::new(id(1), [id(2), id(3)])),
        child(5, 4).with_collapsed(true),
        child(6, 5),
        child(7, 5).with_container(id(11)),
        hidden,
        child(9, 8),
        child(10, 1)
            .with_is_container(true)
            .with_container_collapsed(true),
        child(11, 1).with_is_container(true).with_container(id(10)),
        card(12).with_collapsed(true),
        child(13, 12),
    ] {
        graph.add_node(node);
    }
    let mut base = CanvasView::default();
    base.sync_graph(&graph);
    base.set_view_node_hidden(&graph, id(3), true);
    base.set_view_container_collapsed(&graph, id(11), Some(true));
    base.set_collapsed_container_size(&graph, id(11), Some(CanvasSize::new(130., 26.)));
    base.set_view_container_collapsed(&graph, id(11), Some(false));
    base.set_focus_root(&graph, Some(id(12)));
    for focus in [None, Some(id(1)), Some(id(4)), Some(id(5))] {
        for outer in [false, true] {
            for inner in [false, true] {
                for folded in [false, true] {
                    let mut live = base.clone();
                    live.set_focus_root(&graph, focus);
                    live.set_view_collapsed(&graph, id(5), Some(folded));
                    live.set_container_fold_overrides_batch(
                        &graph,
                        [(id(10), Some(outer)), (id(11), Some(inner))],
                    );
                    let changes = Overrides {
                        folds: FxHashMap::from_iter([(id(5), folded)]),
                        containers: FxHashMap::from_iter([(id(10), outer), (id(11), inner)]),
                        focus: Some(focus),
                    };
                    let view = SpeculativeView::project(&graph, &base, changes);
                    for i in 1..=13 {
                        let node = id(i);
                        let expected = live.is_node_effectively_visible(node);
                        assert_eq!(view.is_node_effectively_visible(node), expected, "node {i}");
                        assert_eq!(
                            view.visible_endpoint_or_proxy(node),
                            live.visible_endpoint_or_proxy(node),
                            "node {i}"
                        );
                        assert_eq!(
                            view.header_size(&graph, node),
                            live.is_container_collapsed(node)
                                .then(|| live.node_rect(&graph, node).unwrap().size)
                        );
                    }
                    if focus.is_none() {
                        assert!(view.is_node_effectively_visible(id(9)));
                        assert_eq!(view.is_node_effectively_visible(id(4)), !outer && !inner);
                        assert_eq!(
                            view.visible_endpoint_or_proxy(id(7)),
                            Some(id(if outer {
                                10
                            } else if inner {
                                11
                            } else if folded {
                                5
                            } else {
                                7
                            }))
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn a_tail_inherits_its_actual_cycle_parent() {
    let id = NodeId::from_u64;
    // Visit the tail first. A is the synthetic root and B is its folded child.
    let mut graph: Graph = Graph::new();
    for (node, parent) in [(1, 2), (2, 3), (3, 2)] {
        graph.add_node(
            Node::new("card", CanvasPoint::default(), ())
                .with_id(id(node))
                .with_branch_parent(id(parent), 0),
        );
    }
    let mut live = CanvasView::new();
    live.sync_graph(&graph);
    let changes = Overrides::toggle(&live, id(3));
    let projected = SpeculativeView::project(&graph, &live, changes);
    let mut expected = CanvasView::new();
    expected.sync_graph(&graph);
    expected.set_view_collapsed(&graph, id(3), Some(true));
    for i in 1..=3 {
        assert_eq!(
            projected.is_node_effectively_visible(id(i)),
            expected.is_node_effectively_visible(id(i)),
            "node {i}"
        );
    }
    assert!(projected.is_node_effectively_visible(id(1)));
}

#[test]
fn header_size_matches_live_focus_exit_clearing_container_rect_overrides() {
    let id = NodeId::from_u64;
    let mut graph: Graph = Graph::new();
    graph.add_node(Node::new("root", CanvasPoint::default(), ()).with_id(id(1)));
    graph.add_node(
        Node::new("focus", CanvasPoint::new(220., 0.), ())
            .with_id(id(2))
            .with_branch_parent(id(1), 0),
    );
    graph.add_node(
        Node::container_frame(
            "default_header",
            CanvasRect::new(CanvasPoint::new(220., 160.), CanvasSize::new(500., 220.)),
            (),
        )
        .with_id(id(3))
        .with_branch_parent(id(1), 1)
        .with_container_collapsed(true),
    );
    graph.add_node(
        Node::container_frame(
            "custom_header",
            CanvasRect::new(CanvasPoint::new(220., 420.), CanvasSize::new(500., 220.)),
            (),
        )
        .with_id(id(4))
        .with_branch_parent(id(1), 2)
        .with_container_collapsed(true),
    );
    let mut base = CanvasView::new();
    base.sync_graph(&graph);
    assert!(base.set_focus_root(&graph, Some(id(2))));
    assert!(base.set_collapsed_container_size(&graph, id(4), Some(CanvasSize::new(150., 28.))));
    assert!(base.set_view_container_rect_overrides([
        (
            id(3),
            CanvasRect::new(CanvasPoint::new(220., 160.), CanvasSize::new(120., 80.)),
        ),
        (
            id(4),
            CanvasRect::new(CanvasPoint::new(220., 420.), CanvasSize::new(120., 80.)),
        ),
    ]));

    let mut live = base.clone();
    assert!(live.set_focus_root(&graph, None));
    assert!(live.view_container_rect_overrides().is_empty());

    let projected = SpeculativeView::project(
        &graph,
        &base,
        Overrides {
            focus: Some(None),
            ..Overrides::default()
        },
    );
    for node in [id(3), id(4)] {
        assert_eq!(
            projected.header_size(&graph, node),
            Some(live.node_rect(&graph, node).unwrap().size)
        );
    }
    assert_eq!(
        projected.header_size(&graph, id(3)),
        Some(CanvasSize::new(500., 44.))
    );
    assert_eq!(
        projected.header_size(&graph, id(4)),
        Some(CanvasSize::new(150., 28.))
    );
}
