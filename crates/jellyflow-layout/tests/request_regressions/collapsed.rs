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
fn persistent_collapsed_move_preserves_document_offsets_after_unfolding() {
    let mut graph: Graph = Graph::new();
    let outer = graph.add_node(frame(0., 0., 300., 240.).with_container_collapsed(true));
    let direct = graph.add_node(card(20., 30.).with_container(outer));
    let nested = graph.add_node(
        frame(80., 70., 160., 120.)
            .with_container(outer)
            .with_container_collapsed(true),
    );
    let member = graph.add_node(card(105., 110.).with_container(nested));
    let mut store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    view.set_view_layout_overrides(
        outer,
        [
            (outer, CanvasPoint::new(100., 50.)),
            (direct, CanvasPoint::new(120., 80.)),
            (nested, CanvasPoint::new(190., 130.)),
            (member, CanvasPoint::new(220., 175.)),
        ],
    );
    let request = LayoutRequest::freeform().with_geometry(LayoutGeometry::from_view(&store, &view));
    let solve = jellyflow_layout::layout_stamped(&store, &request, None).unwrap();
    let batch = solve.try_into_batch(&store).unwrap();
    assert!(matches!(
        store.apply_change_batch(&batch),
        jellyflow::ApplyOutcome::Applied(_)
    ));
    store.set_container_collapsed(outer, false).unwrap();
    store.set_container_collapsed(nested, false).unwrap();
    let mut unfolded = CanvasView::new();
    unfolded.sync_graph(&store);
    for (id, expected) in [
        (outer, CanvasPoint::new(100., 50.)),
        (direct, CanvasPoint::new(120., 80.)),
        (nested, CanvasPoint::new(180., 120.)),
        (member, CanvasPoint::new(205., 160.)),
    ] {
        assert_eq!(node_pos(&store, id), expected);
        assert_eq!(unfolded.node_rect(&store, id).unwrap().origin, expected);
    }
}

#[test]
fn collapsed_view_patch_preserves_resting_offsets() {
    let (store, mut view, outer, [nested, member, _]) = folded_fixture();
    view.set_view_layout_overrides(
        outer,
        [
            (outer, CanvasPoint::new(520., 450.)),
            (nested, CanvasPoint::new(450., 420.)),
            (member, CanvasPoint::new(465., 440.)),
        ],
    );
    let request = LayoutRequest::tree(TreeMode::Right)
        .with_geometry(LayoutGeometry::from_view(&store, &view));
    let result = layout(&store, &request).unwrap();
    let patch = result.to_view_layout_patch(&store).unwrap();
    let pos = patch.positions[&outer];
    assert_eq!(patch.positions[&nested], pos - CanvasPoint::new(70., 30.));
    assert_eq!(patch.positions[&member], pos - CanvasPoint::new(55., 10.));
}

#[test]
fn a_pinned_or_anchored_hidden_member_holds_the_collapsed_header_in_place() {
    let (mut store, mut view, outer, [nested, member, hidden]) = folded_fixture();
    store.set_container_collapsed(outer, true).unwrap();
    let free = NodeId::from_u64(70);
    store.add_node(card(900., 800.).with_id(free)).unwrap();
    view.sync_graph(&store);
    for geometry in [
        LayoutGeometry::default(),
        LayoutGeometry::from_view(&store, &view),
    ] {
        for constraints in [
            LayoutConstraints::default().with_pinned_nodes([member]),
            LayoutConstraints::default().with_pinned_nodes([nested, member, hidden]),
            LayoutConstraints::default().with_anchor_node(member),
        ] {
            let result = layout(
                &store,
                &LayoutRequest::tree(TreeMode::Right)
                    .with_geometry(geometry.clone())
                    .with_constraints(constraints),
            )
            .unwrap();
            let positions = result.to_view_positions(&store);
            assert_eq!(result.try_to_view_positions(&store).unwrap(), positions);
            assert_eq!(positions[&outer], node_pos(&store, outer));
            for placed in &result.nodes {
                assert_eq!(placed.pos, positions[&placed.node]);
                let rect = CanvasRect::new(
                    placed.center
                        - CanvasPoint::new(placed.size.width * 0.5, placed.size.height * 0.5),
                    placed.size,
                );
                assert!(result.bounds.unwrap().contains_rect(rect));
            }
            let header = result.nodes.iter().find(|node| node.node == outer).unwrap();
            assert_eq!(header.pos, node_pos(&store, outer));
            assert_eq!(
                header.center,
                node_pos(&store, outer) - CanvasPoint::new(120., 90.)
                    + CanvasPoint::new(header.size.width * 0.5, header.size.height * 0.5)
            );
            for id in [nested, member, hidden] {
                assert!(!positions.contains_key(&id));
            }
            assert_ne!(positions[&free], node_pos(&store, free));
            let changes = result
                .try_into_changes(&store, &LayoutApplyOptions::geometry())
                .unwrap();
            assert_eq!(
                result
                    .clone()
                    .into_changes(&store, &LayoutApplyOptions::geometry()),
                changes
            );
            let mut applied = GraphStore::new(store.graph().clone());
            applied.apply_changes(&changes).unwrap();
            for placed in &result.nodes {
                assert_eq!(placed.pos, node_pos(&applied, placed.node));
            }
            let [change] = changes.as_slice() else {
                panic!("{changes:?}");
            };
            assert_eq!(moves(change), &[(free, positions[&free])]);
        }
    }
}

#[test]
fn collapsed_members_use_f64_translation_and_preserve_atomic_resizes() {
    let mut graph: Graph = Graph::new();
    let outer = graph.add_node(frame(-3.0e38, -3.0e38, 240., 180.).with_container_collapsed(true));
    let inner = graph.add_node(frame(-3.0e38, -3.0e38, 100., 80.).with_container(outer));
    let member = graph.add_node(card(-3.0e38, -3.0e38).with_container(inner));
    let resize = graph.add_node(frame(0., 0., 50., 40.));
    let pos = CanvasPoint::new(3.0e38, 3.0e38);
    let size = CanvasSize::new(300., 200.);
    let mut result = LayoutResult::default()
        .with_nodes([
            LayoutNodePosition::new(outer, pos, pos, HEADER),
            LayoutNodePosition::new(
                resize,
                CanvasPoint::default(),
                CanvasPoint::new(150., 100.),
                size,
            ),
        ])
        .with_solved_containers([resize]);
    result.collapsed_containers.insert(outer, HEADER);
    let positions = result.try_to_view_positions(&graph).unwrap();
    assert_eq!(positions[&outer], pos);
    assert_eq!(positions[&inner], pos);
    assert_eq!(positions[&member], pos);
    let options = LayoutApplyOptions::geometry();
    let changes = result.try_into_changes(&graph, &options).unwrap();
    assert_eq!(result.clone().into_changes(&graph, &options), changes);
    let [
        GraphChange::MoveNodes(moved),
        GraphChange::ResizeNode { node, sizing },
    ] = changes.as_slice()
    else {
        panic!("{changes:?}");
    };
    assert_eq!(*node, resize);
    assert_eq!(*sizing, NodeSizing::fixed_size(size));
    assert_eq!(moved.len(), 3);
    let mut store = GraphStore::new(graph);
    let before = store.graph().clone();
    store.apply_changes(&changes).unwrap();
    for id in [outer, inner, member] {
        assert_eq!(node_pos(&store, id), pos);
    }
    assert_eq!(
        store.node(resize).unwrap().sizing,
        NodeSizing::fixed_size(size)
    );
    assert!(store.undo());
    assert_eq!(store.graph(), &before);
}

#[test]
fn collapsed_member_overflow_is_an_error_not_an_empty_batch() {
    let mut graph: Graph = Graph::new();
    let outer = graph.add_node(frame(-3.0e38, 0., 240., 180.).with_container_collapsed(true));
    let member = graph.add_node(card(3.0e38, 0.).with_container(outer));
    let resize = graph.add_node(frame(0., 0., 50., 40.));
    let pos = CanvasPoint::new(3.0e38, 0.);
    let size = CanvasSize::new(300., 200.);
    let mut result = LayoutResult::default()
        .with_nodes([
            LayoutNodePosition::new(outer, pos, pos, HEADER),
            LayoutNodePosition::new(
                resize,
                CanvasPoint::default(),
                CanvasPoint::new(150., 100.),
                size,
            ),
        ])
        .with_solved_containers([resize]);
    result.collapsed_containers.insert(outer, HEADER);
    assert_eq!(
        result.try_to_view_positions(&graph),
        Err(LayoutError::InvalidGeometry)
    );
    assert_eq!(
        result.try_into_changes(&graph, &LayoutApplyOptions::geometry()),
        Err(LayoutError::InvalidGeometry)
    );
    assert_eq!(graph.nodes[&member].pos, pos);
    assert_eq!(
        result
            .try_into_changes(&graph, &LayoutApplyOptions::geometry().with_moves(false))
            .unwrap(),
        [GraphChange::ResizeNode {
            node: resize,
            sizing: NodeSizing::fixed_size(size)
        }]
    );
}

#[test]
fn fallible_conversions_reject_non_finite_authored_placements() {
    let mut graph: Graph = Graph::new();
    let node = graph.add_node(card(0., 0.));
    for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let result = LayoutResult::default().with_nodes([LayoutNodePosition::new(
            node,
            CanvasPoint::new(value, 0.),
            CanvasPoint::default(),
            CanvasSize::new(40., 30.),
        )]);
        assert_eq!(
            result.try_to_view_positions(&graph),
            Err(LayoutError::InvalidGeometry)
        );
        assert_eq!(
            result.try_into_changes(&graph, &LayoutApplyOptions::geometry()),
            Err(LayoutError::InvalidGeometry)
        );
    }
}

#[test]
fn hidden_member_pins_are_rejected_by_backends_without_pin_support() {
    let (store, view, outer, [_, member, _]) = folded_fixture();
    for geometry in [
        LayoutGeometry::default().with_collapsed_containers([(outer, HEADER)]),
        LayoutGeometry::from_view(&store, &view),
    ] {
        for request in [
            jellyflow_layout::LayoutRequest::timeline(jellyflow_layout::TimelineOptions::default()),
            jellyflow_layout::LayoutRequest::matrix(jellyflow_layout::MatrixOptions::default()),
            #[cfg(feature = "shoal")]
            LayoutRequest::shoal(),
            #[cfg(feature = "shoal")]
            LayoutRequest::grid(),
            #[cfg(feature = "dagre")]
            LayoutRequest::dagre(),
        ] {
            let result = layout(
                &store,
                &request
                    .with_geometry(geometry.clone())
                    .with_constraints(LayoutConstraints::default().with_pinned_nodes([member])),
            );
            assert!(
                matches!(result, Err(LayoutError::UnsupportedPin(_))),
                "{result:?}"
            );
        }
    }
}

#[test]
fn hidden_member_anchors_translate_timeline_and_matrix_snapshots_together() {
    use jellyflow_layout::{MatrixOptions, TimelineItemSpec, TimelineOptions, TimelinePosition};

    let (mut store, mut view, outer, [_, member, _]) = folded_fixture();
    store.set_container_collapsed(outer, true).unwrap();
    let free = NodeId::from_u64(70);
    store.add_node(card(900., 800.).with_id(free)).unwrap();
    let edge = EdgeId::from_u64(80);
    let mut graph = store.graph().clone();
    graph.add_edge(Edge::between_nodes(member, free).with_id(edge));
    let store = GraphStore::new(graph);
    view.sync_graph(&store);
    for geometry in [
        LayoutGeometry::default(),
        LayoutGeometry::from_view(&store, &view),
    ] {
        for request in [
            LayoutRequest::timeline(TimelineOptions::default().with_items([
                TimelineItemSpec::new(outer, 0, TimelinePosition::Point(0.)),
                TimelineItemSpec::new(free, 0, TimelinePosition::Point(1.)),
            ])),
            LayoutRequest::matrix(
                MatrixOptions::default()
                    .with_item(outer, 0, 0)
                    .with_item(free, 0, 1),
            ),
        ] {
            let result = layout(
                &store,
                &request
                    .with_geometry(geometry.clone())
                    .with_constraints(LayoutConstraints::default().with_anchor_node(member)),
            )
            .unwrap();
            let placed = |id| {
                result
                    .nodes
                    .iter()
                    .find(|placed| placed.node == id)
                    .unwrap()
            };
            assert_eq!(placed(outer).pos, node_pos(&store, outer));
            let positions = result.try_to_view_positions(&store).unwrap();
            for node in &result.nodes {
                assert_eq!(node.pos, positions[&node.node]);
            }
            let route = result
                .edge_routes
                .iter()
                .find(|route| route.edge == edge)
                .unwrap();
            assert_eq!(route.points.first(), Some(&placed(outer).center));
            assert_eq!(route.points.last(), Some(&placed(free).center));
            if let Some(timeline) = &result.timeline {
                assert_eq!(
                    timeline.ticks[0].1,
                    view.node_rect(&store, outer).unwrap().left()
                );
            }
            if let Some(matrix) = &result.matrix {
                assert!(
                    matrix
                        .cell(0, 0)
                        .unwrap()
                        .rect
                        .contains_point(placed(outer).center)
                );
            }
            let changes = result
                .try_into_changes(&store, &LayoutApplyOptions::geometry())
                .unwrap();
            let mut applied = GraphStore::new(store.graph().clone());
            applied.apply_changes(&changes).unwrap();
            let mut applied_view = if geometry.visible_nodes.is_some() {
                view.clone()
            } else {
                CanvasView::new()
            };
            applied_view.sync_graph(&applied);
            let mut bounds: Option<CanvasRect> = None;
            for node in &result.nodes {
                assert_eq!(node.pos, node_pos(&applied, node.node));
                let rect = applied_view.node_rect(&applied, node.node).unwrap();
                bounds = Some(bounds.map_or(rect, |bounds| bounds.union(rect).unwrap()));
            }
            assert_eq!(result.bounds, bounds);
        }
    }
}

#[cfg(feature = "force")]
#[test]
fn force_fits_a_parent_around_the_expanded_size_of_a_constrained_fold() {
    for extent in [NodeExtent::Container, NodeExtent::Unbounded] {
        let mut graph: Graph = Graph::new();
        let outer = graph.add_node(frame(0., 0., 900., 700.));
        let inner = graph.add_node(
            frame(300., 260., EXPANDED.width, EXPANDED.height)
                .with_origin((0.5, 0.5))
                .with_container(outer)
                .with_container_collapsed(true)
                .with_extent(extent),
        );
        graph.add_node(card(240., 210.).with_container(inner));
        let mut store = GraphStore::new(graph);
        let request = LayoutRequest::force().with_constraints(
            LayoutConstraints::default().with_group_padding(GroupPadding::all(12.)),
        );
        let result = layout(&store, &request).unwrap();
        let placed = |id| result.nodes.iter().find(|node| node.node == id).unwrap();
        assert_eq!(placed(inner).size, CanvasSize::new(EXPANDED.width, 44.));
        let expected_height = if extent == NodeExtent::Container {
            EXPANDED.height
        } else {
            44.
        };
        assert_eq!(
            placed(outer).size,
            CanvasSize::new(EXPANDED.width + 24., expected_height + 24.)
        );
        store
            .apply_changes(&result.into_changes(&store, &LayoutApplyOptions::geometry()))
            .unwrap();
        if extent == NodeExtent::Container {
            store.set_container_collapsed(inner, false).unwrap();
            let mut view = CanvasView::new();
            view.sync_graph(&store);
            let expanded = view.node_rect(&store, inner).unwrap();
            assert_eq!(expanded.size, EXPANDED);
            assert!(
                view.node_rect(&store, outer)
                    .unwrap()
                    .contains_rect(expanded)
            );
        }
    }
}

#[test]
fn ordinary_nodes_with_container_members_use_their_folded_header() {
    let mut graph: Graph = Graph::new();
    let parent = graph.add_node(
        card(300., 260.)
            .with_origin((0.5, 0.5))
            .with_fixed_size(EXPANDED),
    );
    let child = graph.add_node(card(240., 210.).with_container(parent));
    let mut store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    assert!(view.toggle_view_container_collapsed(&store, parent));
    assert!(view.set_collapsed_container_size(&store, parent, Some(HEADER)));
    let view_geometry = LayoutGeometry::from_view(&store, &view);
    store.set_container_collapsed(parent, true).unwrap();
    let facts = store.node(parent).unwrap();
    assert!(!facts.is_container);
    for (geometry, header_size) in [
        (view_geometry, HEADER),
        (
            LayoutGeometry::default(),
            CanvasSize::new(EXPANDED.width, 44.),
        ),
    ] {
        assert!(geometry.is_container_collapsed(&facts));
        let request = LayoutRequest::freeform()
            .with_geometry(geometry)
            .with_constraints(LayoutConstraints::default().with_anchor_node(parent));
        let result = layout(&store, &request).unwrap();
        assert!(result.nodes.iter().all(|placement| placement.node != child));
        assert_eq!(result.nodes.len(), 1);
        assert_eq!(
            result.bounds,
            Some(CanvasRect::new(CanvasPoint::new(180., 170.), header_size))
        );
        assert!(result.solved_containers.is_empty());
    }
    assert!(view.toggle_view_container_collapsed(&store, parent));
    assert!(!LayoutGeometry::from_view(&store, &view).is_container_collapsed(&facts));
}

#[test]
fn document_folds_proxy_both_cross_container_endpoints_to_the_outermost_headers() {
    let mut graph: Graph = Graph::new();
    let left = graph.add_node(frame(300., 200., 240., 180.).with_container_collapsed(true));
    let nested = graph.add_node(
        frame(320., 240., 120., 100.)
            .with_container(left)
            .with_container_collapsed(true),
    );
    let member = graph.add_node(card(340., 270.).with_container(nested));
    let right = graph.add_node(frame(700., 200., 200., 180.).with_container_collapsed(true));
    let other = graph.add_node(card(740., 270.).with_container(right));
    let cross = graph.add_edge(Edge::between_nodes(member, other));
    graph.add_edge(Edge::between_nodes(member, nested));
    graph.add_edge(Edge::between_nodes(member, member));
    let native_loop = graph.add_edge(Edge::between_nodes(left, left));
    let store = GraphStore::new(graph);
    for source in [store.graph() as &dyn GraphSource, &store] {
        let mut view = CanvasView::new();
        view.sync_graph(source);
        for geometry in [
            LayoutGeometry::default(),
            LayoutGeometry::from_view(source, &view),
        ] {
            for request in [
                LayoutRequest::tree(TreeMode::Right),
                LayoutRequest::radial(),
                LayoutRequest::freeform(),
                #[cfg(feature = "shoal")]
                LayoutRequest::shoal(),
                #[cfg(feature = "shoal")]
                LayoutRequest::grid(),
                #[cfg(feature = "dagre")]
                LayoutRequest::dagre(),
                #[cfg(feature = "force")]
                LayoutRequest::force(),
            ] {
                let result = layout(source, &request.with_geometry(geometry.clone())).unwrap();
                assert_eq!(
                    result
                        .nodes
                        .iter()
                        .map(|placement| placement.node)
                        .collect::<BTreeSet<_>>(),
                    BTreeSet::from([left, right])
                );
                assert_eq!(
                    result
                        .edge_routes
                        .iter()
                        .map(|route| route.edge)
                        .collect::<BTreeSet<_>>(),
                    BTreeSet::from([cross, native_loop])
                );
                let route = result
                    .edge_routes
                    .iter()
                    .find(|route| route.edge == cross)
                    .unwrap();
                assert!(route.points.len() >= 2);
                assert!(route.points.iter().all(|point| point.is_finite()));
            }
        }
        #[cfg(feature = "shoal")]
        {
            let document = jellyflow_layout::route_edges(
                source,
                &jellyflow_layout::EdgeRouteRequest::new([cross]),
            )
            .unwrap();
            let measured = jellyflow_layout::route_edges(
                source,
                &jellyflow_layout::EdgeRouteRequest::new([cross])
                    .with_geometry(LayoutGeometry::from_view(source, &view)),
            )
            .unwrap();
            assert_eq!(document.routes.len(), 1);
            assert_eq!(document, measured);
        }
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
    view.set_view_layout_overrides(last, [(last, CanvasPoint::new(300.0, 440.0))]);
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
