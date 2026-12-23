use jellyflow::{
    CanvasEngine, CanvasPoint, CanvasRect, CanvasSize, CanvasView, Edge, EdgeAnchor,
    EdgeEndpointPosition, EdgeHitTestOptions, EdgeId, EdgePathAnchor, EdgePosition, EdgeRoute,
    Graph, GraphDelta, HandlePosition, MeasuredPort, MeasurementKind, PathCommand, Port,
    PortCapacity, PortDirection, Selection, SelectionMode, ViewPoint, ViewRect, edge_path_distance,
    resolve_edge_path, resolve_edge_path_ex,
};

use super::support::{VIEWPORT, card, frame};

#[test]
fn parallel_routes_keep_distinct_centerlines_for_opposite_directions() {
    for route in [
        EdgeRoute::Straight,
        EdgeRoute::bezier(),
        EdgeRoute::orthogonal(),
        EdgeRoute::smooth_step(),
        EdgeRoute::mindmap_branch(),
        EdgeRoute::polyline(),
    ] {
        for (x, y) in [(500.0, 100.0), (100.0, 500.0)] {
            for waypointed in [false, true] {
                let mut graph: Graph = Graph::new();
                let a = graph.add_node(card(1, 100.0, 100.0));
                let b = graph.add_node(card(2, x, y));
                let mut forward = Edge::between_nodes(a, b)
                    .with_route(route)
                    .with_id(EdgeId::from_u64(1));
                let mut reverse = Edge::between_nodes(b, a)
                    .with_route(route)
                    .with_id(EdgeId::from_u64(2));
                if waypointed {
                    let waypoint = if y == 100.0 {
                        CanvasPoint::new(340.0, 120.0)
                    } else {
                        CanvasPoint::new(140.0, 320.0)
                    };
                    forward.waypoints.push(waypoint);
                    reverse.waypoints.push(waypoint);
                }
                let forward = graph.add_edge(forward);
                let reverse = graph.add_edge(reverse);
                let mut view = CanvasView::new();
                view.sync_graph(&graph);
                let visible = view.visible_edge_ids(
                    &graph,
                    ViewRect::new(ViewPoint::default(), VIEWPORT),
                    None,
                );
                assert_eq!(visible, [forward, reverse]);
                let first = view.edge_route(forward).unwrap();
                let second = view.edge_route(reverse).unwrap();
                assert_eq!(first.endpoints.source, second.endpoints.target);
                assert_eq!(first.endpoints.target, second.endpoints.source);
                for progress in [0.25, 0.5, 0.75] {
                    let a = first
                        .path
                        .sample(EdgePathAnchor::Progress(progress))
                        .unwrap()
                        .point;
                    let b = second
                        .path
                        .sample(EdgePathAnchor::Progress(1.0 - progress))
                        .unwrap()
                        .point;
                    let separation = if y == 100.0 {
                        (a.y - b.y).abs()
                    } else {
                        (a.x - b.x).abs()
                    };
                    assert!(
                        separation >= 2.0,
                        "{route:?}, x={x}, y={y}, waypointed={waypointed}, progress={progress}, {a:?} {b:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn mindmap_branches_follow_each_anchor_side() {
    let source = CanvasPoint::new(300.0, 300.0);
    for (from, to, target, outward, arrival) in [
        (
            HandlePosition::Right,
            HandlePosition::Left,
            CanvasPoint::new(550.0, 370.0),
            CanvasPoint::new(1.0, 0.0),
            CanvasPoint::new(1.0, 0.0),
        ),
        (
            HandlePosition::Left,
            HandlePosition::Right,
            CanvasPoint::new(50.0, 370.0),
            CanvasPoint::new(-1.0, 0.0),
            CanvasPoint::new(-1.0, 0.0),
        ),
        (
            HandlePosition::Bottom,
            HandlePosition::Top,
            CanvasPoint::new(370.0, 550.0),
            CanvasPoint::new(0.0, 1.0),
            CanvasPoint::new(0.0, 1.0),
        ),
        (
            HandlePosition::Top,
            HandlePosition::Bottom,
            CanvasPoint::new(370.0, 50.0),
            CanvasPoint::new(0.0, -1.0),
            CanvasPoint::new(0.0, -1.0),
        ),
        (
            HandlePosition::Right,
            HandlePosition::Top,
            CanvasPoint::new(550.0, 550.0),
            CanvasPoint::new(1.0, 0.0),
            CanvasPoint::new(0.0, 1.0),
        ),
    ] {
        let endpoints = EdgePosition {
            source: EdgeEndpointPosition {
                point: source,
                position: from,
            },
            target: EdgeEndpointPosition {
                point: target,
                position: to,
            },
        };
        let path = resolve_edge_path(EdgeRoute::mindmap_branch(), endpoints).unwrap();
        assert!(path.is_finite());
        let start = path.sample(EdgePathAnchor::Source).unwrap();
        let end = path.sample(EdgePathAnchor::Target).unwrap();
        assert_eq!((start.point, start.tangent), (source, outward));
        assert_eq!((end.point, end.tangent), (target, arrival));
        for lane in [-11.0, 11.0] {
            let offset =
                resolve_edge_path_ex(EdgeRoute::mindmap_branch(), endpoints, &[], lane).unwrap();
            assert_eq!(offset.sample(EdgePathAnchor::Source).unwrap(), start);
            assert_eq!(offset.sample(EdgePathAnchor::Target).unwrap(), end);
            assert!((offset.label.point.distance_to(path.label.point) - lane.abs()).abs() < 0.001);
        }

        let underlined = resolve_edge_path(
            EdgeRoute::MindmapBranch {
                curvature: 0.45,
                underline: true,
            },
            endpoints,
        )
        .unwrap();
        if matches!(to, HandlePosition::Left | HandlePosition::Right) {
            assert_eq!(
                underlined.commands.last(),
                Some(&PathCommand::LineTo(target.offset(arrival.scale(16.0))))
            );
        } else {
            assert_eq!(underlined.commands, path.commands);
        }
    }
}

#[test]
fn parallel_waypoint_routes_separate_each_leg_of_a_dogleg() {
    let endpoints = EdgePosition {
        source: EdgeEndpointPosition {
            point: CanvasPoint::new(180.0, 120.0),
            position: HandlePosition::Right,
        },
        target: EdgeEndpointPosition {
            point: CanvasPoint::new(500.0, 120.0),
            position: HandlePosition::Left,
        },
    };
    let bends = [
        CanvasPoint::new(220.0, 120.0),
        CanvasPoint::new(220.0, 320.0),
        CanvasPoint::new(440.0, 320.0),
        CanvasPoint::new(440.0, 120.0),
    ];
    for route in [
        EdgeRoute::Straight,
        EdgeRoute::bezier(),
        EdgeRoute::orthogonal(),
        EdgeRoute::smooth_step(),
        EdgeRoute::mindmap_branch(),
        EdgeRoute::polyline(),
    ] {
        for offset in [-8.0, 8.0] {
            let path = resolve_edge_path_ex(route, endpoints, &bends, offset).unwrap();
            if route == EdgeRoute::orthogonal() {
                let mut previous = endpoints.source.point;
                for command in &path.commands {
                    let (PathCommand::LineTo(point) | PathCommand::MoveTo(point)) = command else {
                        panic!("Orthogonal route contains a curve");
                    };
                    assert!(point.x == previous.x || point.y == previous.y);
                    previous = *point;
                }
            }
            let distance = |point| {
                edge_path_distance(&path, point, EdgeHitTestOptions::default())
                    .unwrap()
                    .unwrap()
            };
            for point in [
                CanvasPoint::new(220.0 - offset, 220.0),
                CanvasPoint::new(330.0, 320.0 + offset),
                CanvasPoint::new(440.0 + offset, 220.0),
            ] {
                assert!(
                    distance(point) < 0.01,
                    "{route:?}, lane {offset}, point {point:?}"
                );
            }
        }
    }
}

#[test]
fn parallel_edges_using_the_same_ports_keep_separate_paths() {
    let mut graph: Graph = Graph::new();
    let start = graph.add_node(card(1, 100.0, 100.0));
    let end = graph.add_node(card(2, 500.0, 100.0));
    let from = graph
        .add_port(Port::new(start, "out", PortDirection::Out).with_capacity(PortCapacity::Multi));
    let to =
        graph.add_port(Port::new(end, "in", PortDirection::In).with_capacity(PortCapacity::Multi));
    let edge = |id| {
        Edge::between_ports(start, from, end, to)
            .with_id(EdgeId::from_u64(id))
            .with_route(EdgeRoute::Straight)
    };
    let first = graph.add_edge(edge(1));
    let second = graph.add_edge(edge(2));
    let mut view = CanvasView::new();
    view.sync_graph(&graph);
    view.refresh_routes(&graph);
    let first = view.edge_route(first).unwrap();
    let second = view.edge_route(second).unwrap();
    assert_eq!(first.endpoints, second.endpoints);
    assert!(
        first
            .path
            .sample(EdgePathAnchor::Center)
            .unwrap()
            .point
            .distance_to(second.path.sample(EdgePathAnchor::Center).unwrap().point)
            > 2.0
    );
}

#[test]
fn distinct_port_pairs_use_no_lanes_until_their_anchors_proxy_to_the_same_node() {
    let mut graph: Graph = Graph::new();
    let folded = graph.add_node(card(1, 60.0, 100.0));
    let start = graph.add_node(card(2, 210.0, 100.0).with_branch_parent(folded, 0));
    let end = graph.add_node(card(3, 550.0, 100.0));
    let first_port = graph.add_port(Port::new(start, "upper", PortDirection::Out));
    let second_port = graph.add_port(Port::new(start, "lower", PortDirection::Out));
    let to =
        graph.add_port(Port::new(end, "in", PortDirection::In).with_capacity(PortCapacity::Multi));
    let first = graph.add_edge(
        Edge::between_ports(start, first_port, end, to)
            .with_id(EdgeId::from_u64(1))
            .with_route(EdgeRoute::Straight),
    );
    let second = graph.add_edge(
        Edge::between_ports(start, second_port, end, to)
            .with_id(EdgeId::from_u64(2))
            .with_route(EdgeRoute::Straight),
    );
    let mut view = CanvasView::new();
    view.sync_graph(&graph);
    let port_measurement = |id, y| MeasuredPort {
        id,
        rect_in_node: CanvasRect::new(CanvasPoint::new(72.0, y), CanvasSize::new(8.0, 8.0)),
        side: HandlePosition::Right,
    };
    assert!(view.set_node_geometry(
        &graph,
        start,
        view.node_rect(&graph, start).unwrap(),
        Some(&[
            port_measurement(first_port, 4.0),
            port_measurement(second_port, 28.0)
        ]),
        MeasurementKind::Canonical,
    ));
    view.refresh_routes(&graph);
    for edge in [first, second] {
        let route = view.edge_route(edge).unwrap();
        assert_eq!(
            route.path,
            resolve_edge_path(EdgeRoute::Straight, route.endpoints).unwrap()
        );
    }
    assert_ne!(
        view.edge_route(first).unwrap().endpoints.source,
        view.edge_route(second).unwrap().endpoints.source
    );

    assert!(view.set_view_collapsed(&graph, folded, Some(true)));
    view.refresh_routes(&graph);
    let first_path = view.edge_route(first).unwrap();
    let second_path = view.edge_route(second).unwrap();
    assert!(first_path.proxied && second_path.proxied);
    assert_eq!(first_path.endpoints, second_path.endpoints);
    assert!(
        first_path
            .path
            .label
            .point
            .distance_to(second_path.path.label.point)
            > 2.0
    );

    assert!(view.set_view_collapsed(&graph, folded, Some(false)));
    view.refresh_routes(&graph);
    for edge in [first, second] {
        let route = view.edge_route(edge).unwrap();
        assert_eq!(route.path.commands.len(), 2);
    }
    graph.edges.get_mut(&second).unwrap().source_anchor = EdgeAnchor::Port(first_port);
    let mut delta = GraphDelta::default();
    delta.dirty_edges.push(second);
    view.sync_delta(&graph, &delta);
    view.refresh_routes(&graph);
    assert_eq!(
        view.edge_route(first).unwrap().endpoints,
        view.edge_route(second).unwrap().endpoints
    );
    assert_ne!(
        view.edge_route(first).unwrap().path,
        view.edge_route(second).unwrap().path
    );
}

#[test]
fn parallel_step_bend_handles_stay_on_the_editable_leg() {
    for route in [EdgeRoute::orthogonal(), EdgeRoute::smooth_step()] {
        let mut graph: Graph = Graph::new();
        let source = graph.add_node(card(1, 100.0, 100.0));
        let target = graph.add_node(card(2, 500.0, 260.0));
        let center = CanvasPoint::new(260.0, 200.0);
        let route = route.with_center(Some(center));
        let mut engine = CanvasEngine::default();
        let edges = [1, 2].map(|id| {
            graph.add_edge(
                Edge::with_anchors(
                    source,
                    EdgeAnchor::NodeSide {
                        side: HandlePosition::Right,
                        ratio: 0.5,
                    },
                    target,
                    EdgeAnchor::NodeSide {
                        side: HandlePosition::Left,
                        ratio: 0.5,
                    },
                    (),
                )
                .with_id(EdgeId::from_u64(id))
                .with_route(route),
            )
        });
        let mut selection = Selection::default();
        for edge in edges {
            selection.select_edge(edge, SelectionMode::Add);
        }
        engine.set_selection(&graph, selection);
        let layout = frame(&mut engine, &graph, VIEWPORT);
        for (edge, expected_x) in edges.into_iter().zip([271.0, 249.0]) {
            let item = layout
                .bend_handles()
                .iter()
                .find(|item| item.edge == edge)
                .unwrap();
            assert_eq!(item.screen_pos, ViewPoint::new(expected_x, 200.0));
            let path = &engine.view().edge_route(edge).unwrap().path;
            assert!(
                edge_path_distance(
                    path,
                    CanvasPoint::new(expected_x, 200.0),
                    EdgeHitTestOptions::default()
                )
                .unwrap()
                .unwrap()
                    < 0.01
            );
            assert_ne!(
                path.sample(EdgePathAnchor::Center).unwrap().point,
                path.label.point
            );
        }
    }
}

#[test]
fn short_orthogonal_leads_do_not_backtrack_past_the_anchors() {
    let source = CanvasPoint::new(180.0, 120.0);
    let target = CanvasPoint::new(182.0, 320.0);
    let endpoints = EdgePosition {
        source: EdgeEndpointPosition {
            point: source,
            position: HandlePosition::Right,
        },
        target: EdgeEndpointPosition {
            point: target,
            position: HandlePosition::Left,
        },
    };
    let waypoints = [
        CanvasPoint::new(181.0, 120.0),
        CanvasPoint::new(181.0, 320.0),
    ];
    for route in [
        EdgeRoute::Orthogonal {
            offset: 1.0,
            step_position: 0.5,
            center: None,
        },
        EdgeRoute::SmoothStep {
            offset: 1.0,
            step_position: 0.5,
            border_radius: 5.0,
            center: None,
        },
    ] {
        for bends in [&[][..], &waypoints[..]] {
            for offset in [-45.0, 45.0] {
                let path = resolve_edge_path_ex(route, endpoints, bends, offset).unwrap();
                let bounds = path.conservative_bounds().unwrap();
                assert!(
                    bounds.left() >= source.x && bounds.right() <= target.x,
                    "{path:?}"
                );
                let start = path.sample(EdgePathAnchor::Source).unwrap();
                let end = path.sample(EdgePathAnchor::Target).unwrap();
                assert_eq!((start.point, end.point), (source, target));
                assert_eq!(start.tangent, CanvasPoint::new(1.0, 0.0));
                assert_eq!(end.tangent, CanvasPoint::new(1.0, 0.0));
            }
        }
    }
}
