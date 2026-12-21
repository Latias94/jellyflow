#[path = "layout_algorithms/matrix.rs"]
mod matrix;
#[path = "layout_algorithms/timeline.rs"]
mod timeline;

use std::collections::BTreeMap;

use jellyflow::{
    CanvasPoint, CanvasRect, CanvasSize, Graph, GraphChange, GraphStore, Node, NodeId, NodeSizing,
    Port, PortDirection,
};
use jellyflow_layout::{
    DistributeAxis, FreeformOptions, GroupPadding, LayoutAlgorithm, LayoutApplyOptions,
    LayoutConstraints, LayoutDirection, LayoutGeometry, LayoutRequest, LayoutResult, NodeAlignment,
    RadialOptions, TreeMode, TreeOptions, TreeSource, align_nodes, distribute_nodes,
    group_bounds_for_nodes, layout,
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
    store.connect_ports(ao, bi).unwrap();
    store.connect_ports(ao, ci).unwrap();
    (store, a, b, c)
}

#[test]
fn directional_algorithms_produce_non_overlapping_placements() {
    let (mut store, a, b, c) = sample_dag();
    let sizes = BTreeMap::from([
        (a, CanvasSize::new(260.0, 80.0)),
        (b, CanvasSize::new(260.0, 80.0)),
        (c, CanvasSize::new(260.0, 80.0)),
    ]);

    for dir in [
        LayoutDirection::LeftToRight,
        LayoutDirection::RightToLeft,
        LayoutDirection::TopToBottom,
        LayoutDirection::BottomToTop,
    ] {
        #[cfg(feature = "shoal")]
        let shoal = {
            let mut options = jellyflow_layout::ShoalOptions::default();
            options.direction = dir;
            LayoutAlgorithm::Shoal(options)
        };
        #[cfg(feature = "dagre")]
        let dagre = {
            let mut options = jellyflow_layout::DagreOptions::default();
            options.direction = dir;
            LayoutAlgorithm::Dagre(options)
        };
        let mut freeform = FreeformOptions::default();
        freeform.direction = dir;
        for algorithm in [
            #[cfg(feature = "shoal")]
            shoal,
            #[cfg(feature = "dagre")]
            dagre,
            LayoutAlgorithm::Tree(
                TreeOptions::new(dir.into()).with_source(TreeSource::BranchWithFlowFallback),
            ),
            LayoutAlgorithm::Radial(flow_radial_options(dir)),
            LayoutAlgorithm::Freeform(freeform),
        ] {
            let request = LayoutRequest::new(algorithm)
                .with_geometry(LayoutGeometry::default().with_node_sizes(sizes.clone()));
            let res = layout(&store, &request).expect("layout succeeds");
            assert_eq!(res.nodes.len(), 3);
            assert!(res.bounds.is_some());
            assert_no_pairwise_overlap(&res, &format!("{:?}/{dir:?}", request.algorithm));
        }
    }

    #[cfg(any(feature = "shoal", feature = "dagre"))]
    {
        #[cfg(feature = "shoal")]
        let request = LayoutRequest::shoal();
        #[cfg(all(feature = "dagre", not(feature = "shoal")))]
        let request = LayoutRequest::dagre();
        let dag = layout(
            &store,
            &request.with_geometry(LayoutGeometry::default().with_node_sizes(sizes.clone())),
        )
        .unwrap();
        let pos_a = dag.nodes.iter().find(|n| n.node == a).unwrap().pos;
        let pos_b = dag.nodes.iter().find(|n| n.node == b).unwrap().pos;
        assert!(pos_b.x > pos_a.x);
        store
            .apply_changes(&dag.into_changes(&store, &LayoutApplyOptions::moves_only()))
            .unwrap();
        assert_eq!(store.graph().nodes[&a].sizing, NodeSizing::auto());
    }

    let free = layout(
        &store,
        &LayoutRequest::freeform()
            .with_geometry(LayoutGeometry::default().with_node_sizes(sizes))
            .with_constraints(LayoutConstraints::default().with_pinned_nodes([a])),
    )
    .unwrap();
    assert_no_pairwise_overlap(&free, "freeform-pinned");
    let pinned_pos = free.nodes.iter().find(|n| n.node == a).unwrap().pos;
    assert_eq!(pinned_pos, store.graph().nodes[&a].pos);
    store
        .apply_changes(&free.into_changes(&store, &LayoutApplyOptions::moves_only()))
        .unwrap();
    assert_eq!(store.graph().nodes[&a].sizing, NodeSizing::auto());
}

fn flow_radial_options(direction: LayoutDirection) -> RadialOptions {
    RadialOptions::default()
        .with_direction(direction)
        .with_source(TreeSource::BranchWithFlowFallback)
}

#[test]
fn mind_map_dense_fanout_and_multi_component_trees_never_overlap() {
    let mut g: Graph = Graph::new();
    let root1 = g.add_node(Node::new("root", CanvasPoint::default(), ()));
    for i in 0..12 {
        let child = g.add_node(Node::new(format!("c{i}"), CanvasPoint::default(), ()));
        g.add_edge(jellyflow::Edge::between_nodes(root1, child));
    }
    let mut prev = g.add_node(Node::new("chain0", CanvasPoint::default(), ()));
    for d in 1..=5 {
        let next = g.add_node(Node::new(format!("chain{d}"), CanvasPoint::default(), ()));
        g.add_edge(jellyflow::Edge::between_nodes(prev, next));
        prev = next;
    }

    let store = GraphStore::new(g);
    let res = layout(
        &store,
        &LayoutRequest::new(LayoutAlgorithm::Radial(flow_radial_options(
            LayoutDirection::LeftToRight,
        ))),
    )
    .expect("radial layout succeeds");
    assert_eq!(res.nodes.len(), 19);
    assert_no_pairwise_overlap(&res, "mind_map dense + multi-component");

    let tidy = layout(
        &store,
        &LayoutRequest::new(LayoutAlgorithm::Tree(
            TreeOptions::new(TreeMode::Right).with_source(TreeSource::BranchWithFlowFallback),
        )),
    )
    .expect("tidy tree succeeds");
    assert_no_pairwise_overlap(&tidy, "tidy_tree multi-component LR");
}

#[test]
fn mind_map_reserves_bands_for_pinned_components_and_shifted_descendants() {
    let mut g: Graph = Graph::new();
    let centered_node = |kind, x| {
        Node::new(kind, CanvasPoint::new(x, 0.0), ())
            .with_origin((0.5, 0.5))
            .with_fixed_size(CanvasSize::new(100.0, 60.0))
    };
    let mut free_node = centered_node("free", 0.0);
    free_node.id = NodeId::from_u128(1);
    let free = g.add_node(free_node);
    let root = g.add_node(centered_node("root", -800.0));
    let pin = g.add_node(centered_node("pin", 50.0));
    let descendant = g.add_node(centered_node("descendant", 0.0));
    let other_pin = g.add_node(centered_node("other pin", 400.0));
    for (parent, child) in [(root, pin), (pin, descendant)] {
        g.add_edge(jellyflow::Edge::between_nodes(parent, child));
    }

    let store = GraphStore::new(g);
    for pinned_root in [None, Some(root)] {
        let radial = flow_radial_options(LayoutDirection::RightToLeft);
        let request = LayoutRequest::new(LayoutAlgorithm::Radial(radial)).with_constraints(
            LayoutConstraints::default()
                .with_pinned_nodes([pin, other_pin].into_iter().chain(pinned_root)),
        );
        let result = layout(&store, &request).unwrap();
        let placed = |id| result.nodes.iter().find(|n| n.node == id).unwrap();
        for id in [pin, other_pin].into_iter().chain(pinned_root) {
            assert_eq!(placed(id).pos, store.graph().nodes[&id].pos);
        }

        let free_left = placed(free).center.x - placed(free).size.width * 0.5;
        let component_gap = radial.component_gap.max(radial.node_gap);
        for id in [descendant, other_pin] {
            let occupied_right = placed(id).center.x + placed(id).size.width * 0.5;
            assert!(free_left >= occupied_right + component_gap - 1e-3);
        }
        assert_no_pairwise_overlap(&result, "mind_map pinned descendant bands");
        assert_eq!(layout(&store, &request).unwrap(), result);
    }
}

#[test]
fn mind_map_can_separate_coincident_roots_with_distinct_pinned_children() {
    let mut graph: Graph = Graph::new();
    let mut pins = Vec::new();
    for x in [1000.0, 2000.0] {
        let root = graph.add_node(Node::new("root", CanvasPoint::default(), ()));
        let pin = graph.add_node(Node::new("pin", CanvasPoint::new(x, 0.0), ()));
        graph.add_edge(jellyflow::Edge::between_nodes(root, pin));
        pins.push(pin);
    }
    let store = GraphStore::new(graph);
    let request = LayoutRequest::new(LayoutAlgorithm::Radial(flow_radial_options(
        LayoutDirection::LeftToRight,
    )))
    .with_constraints(LayoutConstraints::default().with_pinned_nodes(pins.iter().copied()));
    let result = layout(&store, &request).unwrap();
    for id in pins {
        assert_eq!(
            result
                .nodes
                .iter()
                .find(|node| node.node == id)
                .unwrap()
                .pos,
            store.graph().nodes[&id].pos
        );
    }
    assert_no_pairwise_overlap(&result, "mind_map with two movable roots");
}

#[test]
fn freeform_preserves_bt_rl_order_and_handles_small_spacing() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(Node::new("a", CanvasPoint::new(100.0, 100.0), ()));
    let b = g.add_node(Node::new("b", CanvasPoint::new(100.0, 200.0), ()));
    let store = GraphStore::new(g);

    let mut options = FreeformOptions::default();
    options.direction = LayoutDirection::BottomToTop;
    options.node_gap = 8.0;
    let res = layout(
        &store,
        &LayoutRequest::new(LayoutAlgorithm::Freeform(options)),
    )
    .expect("freeform BT");
    assert_no_pairwise_overlap(&res, "freeform BT");
    let ya = res.nodes.iter().find(|n| n.node == a).unwrap().center.y;
    let yb = res.nodes.iter().find(|n| n.node == b).unwrap().center.y;
    assert!(
        ya < yb,
        "BottomToTop should keep `a` above `b` (ya={ya}, yb={yb})"
    );
}

#[test]
fn align_distribute_group_bounds_and_auto_layout_skips_container_frames() {
    let mut g: Graph = Graph::new();
    let group_id = g.add_node(Node::container_frame(
        "group",
        CanvasRect::new(CanvasPoint::new(0.0, 0.0), CanvasSize::new(600.0, 300.0)),
        (),
    ));
    let a = g.add_node(
        Node::new("a", CanvasPoint::new(100.0, 50.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 60.0)),
    );
    let b = g.add_node(
        Node::new("b", CanvasPoint::new(260.0, 130.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 60.0))
            .with_origin((0.5, 0.5)),
    );
    let c = g.add_node(
        Node::new("c", CanvasPoint::new(400.0, 90.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 60.0)),
    );
    g.add_edge(jellyflow::Edge::between_nodes(a, b));

    let mut store = GraphStore::new(g);
    let sizes = BTreeMap::new();
    let fallback = CanvasSize::new(200.0, 100.0);

    let align_change = align_nodes(&store, [a, b, c], NodeAlignment::Top, &sizes, fallback)
        .expect("alignment change");
    store.apply_changes(&[align_change]).unwrap();
    assert!((store.graph().nodes[&a].pos.y - 50.0).abs() < 0.01);
    assert!((store.graph().nodes[&b].pos.y - 80.0).abs() < 0.01);
    assert!((store.graph().nodes[&c].pos.y - 50.0).abs() < 0.01);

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

    for request in [
        LayoutRequest::tree(TreeMode::Right),
        LayoutRequest::freeform(),
        #[cfg(feature = "shoal")]
        LayoutRequest::shoal(),
        #[cfg(feature = "dagre")]
        LayoutRequest::dagre(),
    ] {
        let result = layout(&store, &request).unwrap();
        assert_eq!(result.nodes.len(), 3);
        assert!(result.nodes.iter().all(|n| n.node != group_id));
    }
}

#[test]
fn distribute_keeps_center_ordered_anchors_when_an_inner_node_extends_past_them() {
    let sizes = BTreeMap::new();
    let fallback = CanvasSize::new(100.0, 40.0);
    for axis in [DistributeAxis::Horizontal, DistributeAxis::Vertical] {
        let point = |along, across| match axis {
            DistributeAxis::Horizontal => CanvasPoint::new(along, across),
            DistributeAxis::Vertical => CanvasPoint::new(across, along),
        };
        let node = |kind, along, across, extent| {
            let size = match axis {
                DistributeAxis::Horizontal => CanvasSize::new(extent, 40.0),
                DistributeAxis::Vertical => CanvasSize::new(40.0, extent),
            };
            Node::new(kind, point(along, across), ()).with_fixed_size(size)
        };
        let mut g: Graph = Graph::new();
        let first = g.add_node(node("first", 50.0, 20.0, 40.0));
        let middle = g.add_node(node("middle", 150.0, 80.0, 300.0).with_origin((0.5, 0.5)));
        let last = g.add_node(node("last", 400.0, 50.0, 100.0));
        let mut store = GraphStore::new(g);
        let change = distribute_nodes(&store, [last, first, middle], axis, &sizes, fallback)
            .expect("the middle box moves to leave gaps of five units");
        store.apply_changes(&[change]).unwrap();
        assert_eq!(store.graph().nodes[&first].pos, point(50.0, 20.0));
        assert_eq!(store.graph().nodes[&middle].pos, point(245.0, 80.0));
        assert_eq!(store.graph().nodes[&last].pos, point(400.0, 50.0));
        assert_eq!(
            distribute_nodes(&store, [first, middle, last], axis, &sizes, fallback),
            None
        );
    }
}

#[test]
fn distribute_allows_overlap_only_when_it_preserves_center_order() {
    for (boxes, expected_middle) in [
        ([(0.0, 100.0), (60.0, 100.0), (150.0, 100.0)], Some(75.0)),
        ([(-100.0, 200.0), (10.0, 20.0), (20.0, 20.0)], None),
    ] {
        let mut g: Graph = Graph::new();
        let nodes = boxes.map(|(start, extent)| {
            g.add_node(
                Node::new("node", CanvasPoint::new(start, 0.0), ())
                    .with_fixed_size(CanvasSize::new(extent, 40.0)),
            )
        });
        let change = distribute_nodes(
            &GraphStore::new(g),
            nodes,
            DistributeAxis::Horizontal,
            &BTreeMap::new(),
            CanvasSize::new(100.0, 40.0),
        );
        let expected = expected_middle
            .map(|x| GraphChange::MoveNodes(vec![(nodes[1], CanvasPoint::new(x, 0.0))]));
        assert_eq!(change, expected);
    }
}

#[test]
fn self_loops_asymmetric_mind_map_and_pinned_components() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(Node::new("a", CanvasPoint::new(0.0, 0.0), ()));
    let b = g.add_node(Node::new("b", CanvasPoint::new(0.0, 0.0), ()));
    g.add_edge(jellyflow::Edge::between_nodes(a, a));
    g.add_edge(jellyflow::Edge::between_nodes(a, b));
    let store = GraphStore::new(g);
    let tree = TreeOptions::new(TreeMode::Right).with_source(TreeSource::BranchWithFlowFallback);
    let tidy = layout(&store, &LayoutRequest::new(LayoutAlgorithm::Tree(tree)))
        .expect("tree with self-loop");
    assert_eq!(tidy.nodes.len(), 2);
    assert_no_pairwise_overlap(&tidy, "tidy_tree self-loop");
    let request = LayoutRequest::new(LayoutAlgorithm::Radial(flow_radial_options(
        LayoutDirection::LeftToRight,
    )));
    let radial = layout(&store, &request).expect("radial self-loop");
    assert_eq!(radial.nodes.len(), 2);
    assert_no_pairwise_overlap(&radial, "mind_map self-loop");

    let mut asym: Graph = Graph::new();
    let root = asym.add_node(Node::new("root", CanvasPoint::default(), ()));
    let heavy = asym.add_node(Node::new("heavy", CanvasPoint::default(), ()));
    asym.add_edge(jellyflow::Edge::between_nodes(root, heavy));
    for i in 0..8 {
        let leaf = asym.add_node(Node::new(format!("g{i}"), CanvasPoint::default(), ()));
        asym.add_edge(jellyflow::Edge::between_nodes(heavy, leaf));
    }
    for i in 0..2 {
        let sib = asym.add_node(Node::new(format!("s{i}"), CanvasPoint::default(), ()));
        asym.add_edge(jellyflow::Edge::between_nodes(root, sib));
    }
    let asym_store = GraphStore::new(asym);
    let asym_res = layout(&asym_store, &request).expect("asymmetric");
    assert_eq!(asym_res.nodes.len(), 12);
    assert_no_pairwise_overlap(&asym_res, "mind_map asymmetric fanout");

    let mut multi: Graph = Graph::new();
    let pinned_root = multi.add_node(Node::new("pr", CanvasPoint::new(100.0, 100.0), ()));
    for i in 0..3 {
        let ch = multi.add_node(Node::new(format!("pc{i}"), CanvasPoint::default(), ()));
        multi.add_edge(jellyflow::Edge::between_nodes(pinned_root, ch));
    }
    let free_root = multi.add_node(Node::new("fr", CanvasPoint::new(100.0, 100.0), ()));
    for i in 0..3 {
        let ch = multi.add_node(Node::new(format!("fc{i}"), CanvasPoint::default(), ()));
        multi.add_edge(jellyflow::Edge::between_nodes(free_root, ch));
    }
    let multi_store = GraphStore::new(multi);
    let multi_res = layout(
        &multi_store,
        &request.with_constraints(LayoutConstraints::default().with_pinned_nodes([pinned_root])),
    )
    .expect("pinned multi-component mind_map");
    assert_no_pairwise_overlap(&multi_res, "mind_map pinned + unpinned components");
}

#[test]
fn distribute_varying_sizes_vertical_axis_group_padding_and_freeform_stack() {
    let mut g: Graph = Graph::new();
    let top = g.add_node(
        Node::new("top", CanvasPoint::new(0.0, 0.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 40.0)),
    );
    let mid = g.add_node(
        Node::new("mid", CanvasPoint::new(0.0, 60.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 120.0)),
    );
    let bot = g.add_node(
        Node::new("bot", CanvasPoint::new(0.0, 300.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 60.0)),
    );
    let mut store = GraphStore::new(g);
    let empty_sizes = BTreeMap::new();
    let fallback = CanvasSize::new(100.0, 60.0);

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

    let mut stack: Graph = Graph::new();
    for i in 0..64 {
        stack.add_node(
            Node::new(format!("n{i}"), CanvasPoint::new(500.0, 300.0), ())
                .with_fixed_size(CanvasSize::new(140.0, 70.0)),
        );
    }
    let stack_store = GraphStore::new(stack);
    let free = layout(&stack_store, &LayoutRequest::freeform()).expect("freeform 64");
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
