use std::collections::BTreeMap;

use jellyflow::{
    CanvasPoint, CanvasRect, CanvasSize, Graph, GraphStore, Node, Port, PortDirection,
};
use jellyflow_layout::{
    DistributeAxis, GroupPadding, LayoutAlgorithm, LayoutDirection, LayoutOptions, LayoutResult,
    LayoutSpacing, NodeAlignment, align_nodes, distribute_nodes, group_bounds_for_nodes, layout,
    layout_dag, layout_freeform, layout_mind_map, layout_tidy_tree,
};

fn assert_no_pairwise_overlap(res: &LayoutResult, label: &str) {
    let rects: Vec<(jellyflow::NodeId, CanvasRect)> = res
        .nodes
        .iter()
        .map(|n| {
            let rect = CanvasRect::new(
                CanvasPoint::new(
                    n.center.x - n.size.width * 0.5,
                    n.center.y - n.size.height * 0.5,
                ),
                n.size,
            );
            (n.node, rect)
        })
        .collect();
    for i in 0..rects.len() {
        for j in (i + 1)..rects.len() {
            let (id_a, a) = rects[i];
            let (id_b, b) = rects[j];
            let a_max = a.checked_max().unwrap();
            let b_max = b.checked_max().unwrap();
            let overlaps = a.origin.x < b_max.x - 1e-3
                && a_max.x > b.origin.x + 1e-3
                && a.origin.y < b_max.y - 1e-3
                && a_max.y > b.origin.y + 1e-3;
            assert!(
                !overlaps,
                "{label}: nodes {id_a} ({a:?}) and {id_b} ({b:?}) overlap!"
            );
        }
    }
}

fn sample_dag() -> (
    GraphStore,
    jellyflow::NodeId,
    jellyflow::NodeId,
    jellyflow::NodeId,
) {
    let mut g: Graph = Graph::new();
    let a = g.add_node(Node::new("a", CanvasPoint::new(0.0, 0.0), ()));
    let b = g.add_node(Node::new("b", CanvasPoint::new(0.0, 0.0), ()));
    let c = g.add_node(Node::new("c", CanvasPoint::new(0.0, 0.0), ()));
    let ao = g.add_port(Port::new(a, "out", PortDirection::Out));
    let bi = g.add_port(Port::new(b, "in", PortDirection::In));
    let ci = g.add_port(Port::new(c, "in", PortDirection::In));
    let mut store = GraphStore::new(g);
    store.connect(ao, bi).unwrap();
    store.connect(ao, ci).unwrap();
    (store, a, b, c)
}

#[test]
fn all_four_algorithms_and_directions_produce_non_overlapping_placements() {
    let (mut store, a, b, c) = sample_dag();
    // Wide aspect ratio cards (260x80) specifically stress LR/RL axis handling!
    let sizes = BTreeMap::from([
        (a, CanvasSize::new(260.0, 80.0)),
        (b, CanvasSize::new(260.0, 80.0)),
        (c, CanvasSize::new(260.0, 80.0)),
    ]);

    for algo in [
        LayoutAlgorithm::Dag,
        LayoutAlgorithm::TidyTree,
        LayoutAlgorithm::RadialMindMap,
        LayoutAlgorithm::Freeform,
    ] {
        for dir in [
            LayoutDirection::LeftToRight,
            LayoutDirection::RightToLeft,
            LayoutDirection::TopToBottom,
            LayoutDirection::BottomToTop,
        ] {
            let res = layout(
                &store,
                algo,
                &LayoutOptions::default()
                    .with_direction(dir)
                    .with_node_sizes(sizes.clone()),
            )
            .expect("layout succeeds");
            assert_eq!(res.nodes.len(), 3);
            assert!(res.bounds.is_some());
            assert_no_pairwise_overlap(&res, &format!("{algo:?}/{dir:?}"));
        }
    }

    // Committing layout positions does not mutate explicit document sizes!
    let dag = layout_dag(
        &store,
        &LayoutOptions::default()
            .with_direction(LayoutDirection::LeftToRight)
            .with_node_sizes(sizes.clone()),
    )
    .unwrap();
    store.apply_changes(&[dag.into_move_change()]).unwrap();
    assert_eq!(store.graph().nodes[&a].size, None);
    let pos_a = dag.nodes.iter().find(|n| n.node == a).unwrap().pos;
    let pos_b = dag.nodes.iter().find(|n| n.node == b).unwrap().pos;
    assert!(pos_b.x > pos_a.x);

    // Pinned node stays fixed in freeform and mind_map
    let free = layout_freeform(
        &store,
        &LayoutOptions::default()
            .with_node_sizes(sizes)
            .with_pinned_nodes([a]),
    )
    .unwrap();
    assert_no_pairwise_overlap(&free, "freeform-pinned");
    let pinned_pos = free.nodes.iter().find(|n| n.node == a).unwrap().pos;
    assert_eq!(pinned_pos, store.graph().nodes[&a].pos);
}

#[test]
fn mind_map_dense_fanout_and_multi_component_trees_never_overlap() {
    let mut g: Graph = Graph::new();
    // Component 1: root with 12 children (stresses ring circumference)
    let root1 = g.add_node(Node::new("root", CanvasPoint::default(), ()));
    let r1_out = g.add_port(Port::new(root1, "out", PortDirection::Out));
    for i in 0..12 {
        let child = g.add_node(Node::new(format!("c{i}"), CanvasPoint::default(), ()));
        let ci = g.add_port(Port::new(child, "in", PortDirection::In));
        g.add_edge(jellyflow::Edge::new(r1_out, ci));
    }
    // Component 2: deep chain of depth 5 (stresses O(depth) ring radii & component separation)
    let mut prev = g.add_node(Node::new("chain0", CanvasPoint::default(), ()));
    for d in 1..=5 {
        let po = g.add_port(Port::new(prev, format!("out{d}"), PortDirection::Out));
        let next = g.add_node(Node::new(format!("chain{d}"), CanvasPoint::default(), ()));
        let ni = g.add_port(Port::new(next, "in", PortDirection::In));
        g.add_edge(jellyflow::Edge::new(po, ni));
        prev = next;
    }

    let store = GraphStore::new(g);
    let res = layout_mind_map(&store, &LayoutOptions::default()).expect("mind map succeeds");
    assert_eq!(res.nodes.len(), 19);
    assert_no_pairwise_overlap(&res, "mind_map dense + multi-component");

    // Also verify tidy_tree on multi-component wide forest
    let tidy = layout_tidy_tree(
        &store,
        &LayoutOptions::default().with_direction(LayoutDirection::LeftToRight),
    )
    .expect("tidy tree succeeds");
    assert_no_pairwise_overlap(&tidy, "tidy_tree multi-component LR");
}

#[test]
fn freeform_preserves_bt_rl_order_and_handles_small_spacing() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(Node::new("a", CanvasPoint::new(100.0, 100.0), ()));
    let b = g.add_node(Node::new("b", CanvasPoint::new(100.0, 200.0), ()));
    let store = GraphStore::new(g);

    let opts = LayoutOptions::default()
        .with_direction(LayoutDirection::BottomToTop)
        .with_spacing(LayoutSpacing {
            nodesep: 8.0,
            ranksep: 40.0,
            edgesep: 12.0,
        });
    let res = layout_freeform(&store, &opts).expect("freeform BT");
    assert_no_pairwise_overlap(&res, "freeform BT");
    let ya = res.nodes.iter().find(|n| n.node == a).unwrap().center.y;
    let yb = res.nodes.iter().find(|n| n.node == b).unwrap().center.y;
    assert!(
        ya < yb,
        "BottomToTop should keep `a` above `b` (ya={ya}, yb={yb})"
    );
}

#[test]
fn align_distribute_group_bounds_and_auto_layout_skips_group_frames() {
    let mut g: Graph = Graph::new();
    let group_id = g.add_node(Node::group_frame(
        "group",
        CanvasRect::new(CanvasPoint::new(0.0, 0.0), CanvasSize::new(600.0, 300.0)),
        (),
    ));
    let a = g.add_node(
        Node::new("a", CanvasPoint::new(100.0, 50.0), ()).with_size(CanvasSize::new(100.0, 60.0)),
    );
    // Centered origin (0.5, 0.5): center at (260, 130) -> top-left at (210, 100)
    let b = g.add_node(
        Node::new("b", CanvasPoint::new(260.0, 130.0), ())
            .with_size(CanvasSize::new(100.0, 60.0))
            .with_origin((0.5, 0.5)),
    );
    let c = g.add_node(
        Node::new("c", CanvasPoint::new(400.0, 90.0), ()).with_size(CanvasSize::new(100.0, 60.0)),
    );
    let ao = g.add_port(Port::new(a, "out", PortDirection::Out));
    let bi = g.add_port(Port::new(b, "in", PortDirection::In));
    g.add_edge(jellyflow::Edge::new(ao, bi));

    let mut store = GraphStore::new(g);
    let sizes = BTreeMap::new();
    let fallback = CanvasSize::new(200.0, 100.0);

    // 1. Align Top aligns all top edges to y = 50 (preserving b's centered origin -> pos.y = 80!)
    let align_change = align_nodes(&store, [a, b, c], NodeAlignment::Top, &sizes, fallback)
        .expect("alignment change");
    store.apply_changes(&[align_change]).unwrap();
    assert!((store.graph().nodes[&a].pos.y - 50.0).abs() < 0.01);
    assert!((store.graph().nodes[&b].pos.y - 80.0).abs() < 0.01);
    assert!((store.graph().nodes[&c].pos.y - 50.0).abs() < 0.01);

    // 2. Distribute Horizontally places b evenly between a (left=100..200) and c (left=400..500) -> b left=250, pos.x=300
    let dist_change = distribute_nodes(
        &store,
        [a, b, c],
        DistributeAxis::Horizontal,
        &sizes,
        fallback,
    )
    .expect("distribute change");
    store.apply_changes(&[dist_change]).unwrap();
    assert!((store.graph().nodes[&b].pos.x - 300.0).abs() < 0.01);

    // 3. group_bounds_for_nodes wraps [a, b, c] with exact asymmetric padding
    let bounds = group_bounds_for_nodes(
        &store,
        [a, b, c],
        &sizes,
        fallback,
        GroupPadding::new(40.0, 20.0, 20.0, 20.0),
    )
    .expect("group bounds");
    assert_eq!(bounds.origin, CanvasPoint::new(80.0, 10.0));
    assert_eq!(bounds.size, CanvasSize::new(440.0, 120.0));

    // 4. Whole-graph auto-layout skips backdrop group frames automatically!
    let dag = layout_dag(&store, &LayoutOptions::default()).expect("dag layout");
    assert_eq!(dag.nodes.len(), 3);
    assert!(dag.nodes.iter().all(|n| n.node != group_id));
}

#[test]
fn wave7_self_loops_asymmetric_mind_map_and_pinned_components() {
    // 1. Self-loops must not break spanning forest construction in tidy_tree or mind_map
    let mut g: Graph = Graph::new();
    let a = g.add_node(Node::new("a", CanvasPoint::new(0.0, 0.0), ()));
    let b = g.add_node(Node::new("b", CanvasPoint::new(0.0, 0.0), ()));
    let ao = g.add_port(Port::new(a, "out", PortDirection::Out));
    let ai = g.add_port(Port::new(a, "in", PortDirection::In));
    let bi = g.add_port(Port::new(b, "in", PortDirection::In));
    g.add_edge(jellyflow::Edge::new(ao, ai)); // self-loop!
    g.add_edge(jellyflow::Edge::new(ao, bi));
    let store = GraphStore::new(g);
    let tidy = layout_tidy_tree(&store, &LayoutOptions::default()).expect("tidy with self-loop");
    assert_eq!(tidy.nodes.len(), 2);
    assert_no_pairwise_overlap(&tidy, "tidy_tree self-loop");
    let radial = layout_mind_map(&store, &LayoutOptions::default()).expect("mind_map self-loop");
    assert_eq!(radial.nodes.len(), 2);
    assert_no_pairwise_overlap(&radial, "mind_map self-loop");

    // 2. Asymmetric fanout mind_map (heavy subtree + tiny siblings) must not overlap
    let mut asym: Graph = Graph::new();
    let root = asym.add_node(Node::new("root", CanvasPoint::default(), ()));
    let r_out = asym.add_port(Port::new(root, "out", PortDirection::Out));
    let heavy = asym.add_node(Node::new("heavy", CanvasPoint::default(), ()));
    let heavy_in = asym.add_port(Port::new(heavy, "in", PortDirection::In));
    let heavy_out = asym.add_port(Port::new(heavy, "out", PortDirection::Out));
    asym.add_edge(jellyflow::Edge::new(r_out, heavy_in));
    for i in 0..8 {
        let leaf = asym.add_node(Node::new(format!("g{i}"), CanvasPoint::default(), ()));
        let li = asym.add_port(Port::new(leaf, "in", PortDirection::In));
        asym.add_edge(jellyflow::Edge::new(heavy_out, li));
    }
    for i in 0..2 {
        let sib = asym.add_node(Node::new(format!("s{i}"), CanvasPoint::default(), ()));
        let si = asym.add_port(Port::new(sib, "in", PortDirection::In));
        asym.add_edge(jellyflow::Edge::new(r_out, si));
    }
    let asym_store = GraphStore::new(asym);
    let asym_res = layout_mind_map(&asym_store, &LayoutOptions::default()).expect("asymmetric");
    assert_eq!(asym_res.nodes.len(), 12);
    assert_no_pairwise_overlap(&asym_res, "mind_map asymmetric fanout");

    // 3. Multi-component mind_map with pinned root never collides with unpinned component
    let mut multi: Graph = Graph::new();
    let pinned_root = multi.add_node(Node::new("pr", CanvasPoint::new(100.0, 100.0), ()));
    let pro = multi.add_port(Port::new(pinned_root, "out", PortDirection::Out));
    for i in 0..3 {
        let ch = multi.add_node(Node::new(format!("pc{i}"), CanvasPoint::default(), ()));
        let ci = multi.add_port(Port::new(ch, "in", PortDirection::In));
        multi.add_edge(jellyflow::Edge::new(pro, ci));
    }
    let free_root = multi.add_node(Node::new("fr", CanvasPoint::new(100.0, 100.0), ()));
    let fro = multi.add_port(Port::new(free_root, "out", PortDirection::Out));
    for i in 0..3 {
        let ch = multi.add_node(Node::new(format!("fc{i}"), CanvasPoint::default(), ()));
        let ci = multi.add_port(Port::new(ch, "in", PortDirection::In));
        multi.add_edge(jellyflow::Edge::new(fro, ci));
    }
    let multi_store = GraphStore::new(multi);
    let multi_res = layout_mind_map(
        &multi_store,
        &LayoutOptions::default().with_pinned_nodes([pinned_root]),
    )
    .expect("pinned multi-component mind_map");
    assert_no_pairwise_overlap(&multi_res, "mind_map pinned + unpinned components");
}

#[test]
fn wave7_distribute_varying_sizes_vertical_axis_group_padding_and_freeform_stack() {
    let mut g: Graph = Graph::new();
    let top = g.add_node(
        Node::new("top", CanvasPoint::new(0.0, 0.0), ()).with_size(CanvasSize::new(100.0, 40.0)),
    );
    let mid = g.add_node(
        Node::new("mid", CanvasPoint::new(0.0, 60.0), ()).with_size(CanvasSize::new(100.0, 120.0)),
    );
    let bot = g.add_node(
        Node::new("bot", CanvasPoint::new(0.0, 300.0), ()).with_size(CanvasSize::new(100.0, 60.0)),
    );
    let mut store = GraphStore::new(g);
    let empty_sizes = BTreeMap::new();
    let fallback = CanvasSize::new(100.0, 60.0);

    // Total span: 0..360 = 360. Heights: 40 + 120 + 60 = 220. Remaining gap = 140 -> 70 each!
    // Expected mid top = 40 + 70 = 110.
    let change = distribute_nodes(
        &store,
        [top, mid, bot],
        DistributeAxis::Vertical,
        &empty_sizes,
        fallback,
    )
    .expect("vertical distribute");
    store.apply_changes(&[change]).unwrap();
    assert!((store.graph().nodes[&top].pos.y - 0.0).abs() < 0.01);
    assert!((store.graph().nodes[&mid].pos.y - 110.0).abs() < 0.01);
    assert!((store.graph().nodes[&bot].pos.y - 300.0).abs() < 0.01);

    // Invalid GroupPadding (NaN / negative) rejected cleanly
    assert_eq!(
        group_bounds_for_nodes(
            &store,
            [top, mid],
            &empty_sizes,
            fallback,
            GroupPadding::new(f32::NAN, 10.0, 10.0, 10.0),
        ),
        None
    );
    assert_eq!(
        group_bounds_for_nodes(
            &store,
            [top, mid],
            &empty_sizes,
            fallback,
            GroupPadding::new(-5.0, 10.0, 10.0, 10.0),
        ),
        None
    );

    // 64 stacked nodes in freeform resolve non-overlapping cleanly and preserve canvas coordinates
    let mut stack: Graph = Graph::new();
    for i in 0..64 {
        stack.add_node(
            Node::new(format!("n{i}"), CanvasPoint::new(500.0, 300.0), ())
                .with_size(CanvasSize::new(140.0, 70.0)),
        );
    }
    let stack_store = GraphStore::new(stack);
    let free = layout_freeform(&stack_store, &LayoutOptions::default()).expect("freeform 64");
    assert_eq!(free.nodes.len(), 64);
    assert_no_pairwise_overlap(&free, "freeform 64 stacked nodes");
    let min_x = free
        .nodes
        .iter()
        .map(|n| n.pos.x)
        .fold(f32::INFINITY, f32::min);
    assert!(
        min_x >= 499.0,
        "freeform must preserve canvas coordinate anchor around (500, 300), got min_x={min_x}"
    );
}
