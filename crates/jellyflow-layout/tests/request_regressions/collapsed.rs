use super::*;
use jellyflow::NodeExtent;
use jellyflow_layout::{
    DistributeAxis, EdgeRouteResult, NodeAlignment, align_nodes_in_view, distribute_nodes_in_view,
    group_bounds_in_view,
};

const HEADER: CanvasSize = CanvasSize::new(120.0, 28.0);
const EXPANDED: CanvasSize = CanvasSize::new(240.0, 180.0);

fn folded_fixture() -> (GraphStore, CanvasView, NodeId, [NodeId; 3]) {
    let mut graph: Graph = Graph::new();
    let outer = graph
        .add_node(frame(420.0, 350.0, EXPANDED.width, EXPANDED.height).with_origin((0.5, 0.5)));
    let nested = graph.add_node(
        frame(330.0, 305.0, 80.0, 60.0)
            .with_container(outer)
            .with_container_collapsed(true),
    );
    let member = graph.add_node(card(340.0, 320.0).with_container(nested));
    let mut hidden = card(440.0, 380.0).with_container(outer);
    hidden.hidden = true;
    hidden.draggable = Some(false);
    let hidden = graph.add_node(hidden);
    let store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    assert!(view.set_view_container_collapsed(&store, outer, Some(true)));
    assert!(view.set_collapsed_container_size(&store, outer, Some(HEADER)));
    (store, view, outer, [nested, member, hidden])
}

fn moves(change: &GraphChange) -> &[(NodeId, CanvasPoint)] {
    let GraphChange::MoveNodes(moves) = change else {
        panic!("expected a move, got {change:?}")
    };
    moves
}

fn node_pos(store: &GraphStore, id: NodeId) -> CanvasPoint {
    store.node(id).unwrap().pos
}

#[test]
fn each_solver_uses_the_header_at_the_expanded_top_left() {
    let (store, view, outer, [nested, member, doc_hidden]) = folded_fixture();
    let geometry = LayoutGeometry::from_view(&store, &view);
    assert_eq!(
        geometry.visible_nodes.as_ref().unwrap(),
        &BTreeSet::from([outer])
    );
    assert_eq!(geometry.collapsed_containers[&outer], HEADER);
    assert_eq!(
        geometry.collapsed_containers[&nested],
        CanvasSize::new(80.0, 44.0)
    );
    assert_eq!(
        geometry.endpoint_proxies,
        BTreeMap::from([(nested, outer), (member, outer)])
    );
    let authored_top_left = CanvasPoint::new(300.0, 260.0);
    assert_eq!(
        view.node_rect(&store, outer),
        Some(CanvasRect::new(authored_top_left, HEADER))
    );
    assert!(!geometry.endpoint_proxies.contains_key(&doc_hidden));
    for request in [
        LayoutRequest::tree(TreeMode::Right),
        LayoutRequest::radial(),
        LayoutRequest::freeform(),
        #[cfg(feature = "shoal")]
        LayoutRequest::shoal(),
        #[cfg(feature = "shoal")]
        LayoutRequest::grid(),
        #[cfg(feature = "force")]
        LayoutRequest::force(),
        #[cfg(feature = "dagre")]
        LayoutRequest::dagre(),
    ] {
        let result = layout(&store, &request.with_geometry(geometry.clone())).unwrap();
        let [header] = result.nodes.as_slice() else {
            panic!("{:?}", result.nodes)
        };
        let rect = result.bounds.unwrap();
        assert_eq!(header.node, outer);
        assert_eq!(header.size, HEADER);
        assert_eq!(rect.size, HEADER);
        assert_eq!(header.center, rect.center().unwrap());
        assert_eq!(header.pos, rect.origin + CanvasPoint::new(120.0, 90.0));
        assert_eq!(result.collapsed_containers[&outer], HEADER);
        assert!(result.solved_containers.is_empty());
    }
    let request = LayoutRequest::freeform()
        .with_geometry(geometry)
        .with_constraints(LayoutConstraints::default().with_anchor_node(outer));
    let result = layout(&store, &request).unwrap();
    assert_eq!(result.bounds.unwrap().origin, authored_top_left);
    assert_eq!(result.nodes[0].pos, node_pos(&store, outer));
}

#[test]
fn a_collapsed_layout_move_carries_each_nested_member_once() {
    let (mut store, mut view, outer, hidden) = folded_fixture();
    let before = store.graph().clone();
    let request = LayoutRequest::tree(TreeMode::Right)
        .with_geometry(LayoutGeometry::from_view(&store, &view));
    let result = layout(&store, &request).unwrap();
    assert!(
        result
            .clone()
            .into_changes(
                &store,
                &LayoutApplyOptions::moves_only().with_position_epsilon(1000.0)
            )
            .is_empty()
    );
    let changes = result
        .clone()
        .into_changes(&store, &LayoutApplyOptions::moves_only());
    let [change] = changes.as_slice() else {
        panic!("{changes:?}")
    };
    let moved = moves(change);
    assert_eq!(moved.len(), 4);
    let positions = moved.iter().copied().collect::<BTreeMap<_, _>>();
    let delta = positions[&outer] - before.nodes[&outer].pos;
    assert_ne!(delta, CanvasPoint::default());
    for id in hidden {
        assert_eq!(positions[&id], before.nodes[&id].pos + delta);
    }
    store.apply_changes(&changes).unwrap();
    view.sync_graph(&store);
    assert_eq!(view.node_rect(&store, outer), result.bounds);
    assert_eq!(
        store.node(outer).unwrap().sizing,
        before.nodes[&outer].sizing
    );
    assert!(store.undo());
    assert_eq!(store.graph(), &before);
    assert!(store.redo());
    for (&id, &pos) in &positions {
        assert_eq!(node_pos(&store, id), pos);
    }
}

#[test]
fn fitting_treats_folded_frames_as_leaves_and_protects_constrained_expanded_bounds() {
    let fit = ContainerFitOptions::new(
        ContainerFitMode::Tight,
        GroupPadding::new(0.0, 0.0, 0.0, 0.0),
    );
    for extent in [NodeExtent::Unbounded, NodeExtent::Container] {
        for view_fold in [false, true] {
            let mut graph: Graph = Graph::new();
            let parent = graph.add_node(frame(0.0, 0.0, 900.0, 700.0));
            let folded = graph.add_node(
                frame(300.0, 260.0, EXPANDED.width, EXPANDED.height)
                    .with_origin((0.5, 0.5))
                    .with_container(parent)
                    .with_container_collapsed(!view_fold)
                    .with_extent(extent),
            );
            let nested = graph.add_node(frame(220.0, 200.0, 100.0, 75.0).with_container(folded));
            graph.add_node(card(500.0, 330.0).with_container(nested));
            let mut store = GraphStore::new(graph);
            let mut view = CanvasView::new();
            view.sync_graph(&store);
            if view_fold {
                assert!(view.set_view_container_collapsed(&store, folded, Some(true)));
                assert!(view.set_collapsed_container_size(&store, folded, Some(HEADER)));
            }
            let base = if view_fold {
                LayoutGeometry::from_view(&store, &view)
            } else {
                LayoutGeometry::default()
            };
            let fit_geometry = if view_fold {
                ContainerFitGeometry::from_view(&store, &view)
            } else {
                ContainerFitGeometry::from_sizes(&store, &BTreeMap::new())
            };
            let effective = view.node_rect(&store, folded).unwrap();
            let expected_size = if extent == NodeExtent::Container {
                EXPANDED
            } else {
                effective.size
            };
            let before = store.graph().clone();
            let changes = fit_containers(&store, &fit_geometry, &fit);
            store.apply_changes(&changes).unwrap();
            assert_eq!(store.graph().nodes[&folded], before.nodes[&folded]);
            assert_eq!(store.graph().nodes[&nested], before.nodes[&nested]);
            assert_eq!(node_pos(&store, parent), effective.origin);
            assert_eq!(
                store.node(parent).unwrap().sizing,
                NodeSizing::fixed_size(expected_size)
            );
            assert!(store.undo());

            let request = LayoutRequest::tree(TreeMode::Right)
                .with_geometry(base.clone())
                .with_constraints(LayoutConstraints::default().with_container_fit(fit.clone()));
            let result = layout(&store, &request)
                .unwrap()
                .with_solved_containers([folded]);
            let header = *result.nodes.iter().find(|p| p.node == folded).unwrap();
            let stored_fit = result
                .clone()
                .into_changes(&store, &LayoutApplyOptions::geometry());
            let explicit_fit = result.into_changes(
                &store,
                &LayoutApplyOptions::fitted(&LayoutGeometry::default(), fit.clone()),
            );
            assert_eq!(stored_fit, explicit_fit);
            store.apply_changes(&explicit_fit).unwrap();
            assert_eq!(
                store.node(folded).unwrap().sizing,
                before.nodes[&folded].sizing
            );
            assert_eq!(
                store.node(nested).unwrap().sizing,
                before.nodes[&nested].sizing
            );
            assert_eq!(
                node_pos(&store, parent),
                header.pos - CanvasPoint::new(120.0, 90.0)
            );
            assert_eq!(
                store.node(parent).unwrap().sizing,
                NodeSizing::fixed_size(expected_size)
            );
        }
    }
}

#[test]
fn view_alignment_distribution_and_bounds_use_resting_headers_and_carry_members() {
    let (mut store, mut view, outer, hidden) = folded_fixture();
    let first = NodeId::from_u64(9);
    let last = NodeId::from_u64(10);
    let filtered = NodeId::from_u64(11);
    store.add_node(card(300.0, 0.0).with_id(first)).unwrap();
    store.add_node(card(300.0, 500.0).with_id(last)).unwrap();
    store
        .add_node(card(300.0, 2000.0).with_id(filtered))
        .unwrap();
    view.sync_graph(&store);
    assert!(view.set_view_node_hidden(&store, filtered, true));
    view.set_view_layout_overrides(
        last,
        [(last, CanvasPoint::new(300.0, 440.0))]
            .into_iter()
            .collect(),
    );
    let selection = [first, outer, last, filtered, hidden[1]];
    let padding = GroupPadding::new(0.0, 0.0, 0.0, 0.0);
    assert_eq!(
        group_bounds_in_view(&store, &view, selection, padding),
        Some(CanvasRect::new(
            CanvasPoint::new(300.0, 0.0),
            CanvasSize::new(120.0, 470.0)
        ))
    );

    for (change, header_top) in [
        (
            align_nodes_in_view(&store, &view, selection, NodeAlignment::Bottom).unwrap(),
            442.0,
        ),
        (
            distribute_nodes_in_view(&store, &view, selection, DistributeAxis::Vertical).unwrap(),
            221.0,
        ),
    ] {
        let moved = moves(&change).iter().copied().collect::<BTreeMap<_, _>>();
        let delta = moved[&outer] - node_pos(&store, outer);
        assert_eq!(moved[&outer].y, header_top + 90.0);
        assert!(!moved.contains_key(&filtered));
        for id in hidden {
            assert_eq!(moved[&id], node_pos(&store, id) + delta);
            assert_eq!(
                moves(&change)
                    .iter()
                    .filter(|(moved, _)| *moved == id)
                    .count(),
                1
            );
        }
    }
    assert!(
        align_nodes_in_view(
            &store,
            &view,
            [outer, hidden[1], filtered],
            NodeAlignment::Top
        )
        .is_none()
    );
    assert!(
        distribute_nodes_in_view(
            &store,
            &view,
            [first, outer, filtered],
            DistributeAxis::Vertical
        )
        .is_none()
    );
}

#[test]
fn position_epsilon_is_positive_finite_and_euclidean() {
    let mut graph: Graph = Graph::new();
    let near = graph.add_node(card(0.0, 0.0));
    let far = graph.add_node(card(0.0, 0.0));
    let near_pos = CanvasPoint::new(3.0, 4.0);
    let far_pos = CanvasPoint::new(4.0, 4.0);
    let size = CanvasSize::new(40.0, 30.0);
    let result = LayoutResult::default().with_nodes([
        LayoutNodePosition::new(near, near_pos, near_pos, size),
        LayoutNodePosition::new(far, far_pos, far_pos, size),
    ]);
    let apply = |eps| {
        result.clone().into_changes(
            &graph,
            &LayoutApplyOptions::moves_only().with_position_epsilon(eps),
        )
    };
    assert_eq!(moves(&apply(5.0)[0]), &[(far, far_pos)]);
    for epsilon in [0.0, -1.0, f32::NAN, f32::INFINITY, 4.99] {
        assert_eq!(moves(&apply(epsilon)[0]).len(), 2);
    }
}

#[test]
fn route_conversions_use_only_interior_points_and_keep_labels_and_radius() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(0.0, 0.0));
    let b = graph.add_node(card(300.0, 200.0));
    let edge = graph.add_edge(Edge::between_nodes(a, b));
    let bend = CanvasPoint::new(150.0, 80.0);
    let label = CanvasPoint::new(180.0, 80.0);
    let route = LayoutEdgeRoute::new(
        edge,
        vec![
            CanvasPoint::new(40.0, 15.0),
            bend,
            CanvasPoint::new(300.0, 215.0),
        ],
    )
    .with_label_center(Some(label));
    let layout = LayoutResult::default().with_edge_routes([route.clone()]);
    let mut routed = EdgeRouteResult::default();
    routed.routes.extend([
        route,
        LayoutEdgeRoute::new(EdgeId::from_u64(99), vec![bend]),
    ]);
    let derived = layout.to_derived_edge_routes(9.0);
    assert_eq!(routed.to_derived_edge_routes(9.0), derived);
    let [derived_route] = derived.as_slice() else {
        panic!("{derived:?}")
    };
    assert_eq!(derived_route.edge, edge);
    assert_eq!(derived_route.points, [bend]);
    assert_eq!(derived_route.border_radius, 9.0);
    assert_eq!(derived_route.label_center, Some(label));
    assert_eq!(
        routed.to_derived_edge_routes(f32::NAN)[0].border_radius,
        0.0
    );
    let mut store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    assert!(view.set_derived_edge_routes(&store, derived));
    assert_eq!(
        view.resolve_edge_route(&store, edge)
            .unwrap()
            .path
            .label
            .point,
        label
    );
    let options = LayoutApplyOptions::geometry()
        .with_edge_routes(true)
        .with_edge_route_border_radius(9.0);
    store
        .apply_changes(&layout.clone().into_changes(&store, &options))
        .unwrap();
    assert_eq!(
        store.edge(edge).unwrap().route,
        EdgeRoute::polyline_rounded(9.0)
    );
    assert_eq!(store.edge(edge).unwrap().waypoints.as_ref(), &[bend]);
    assert!(layout.into_changes(&store, &options).is_empty());
}
