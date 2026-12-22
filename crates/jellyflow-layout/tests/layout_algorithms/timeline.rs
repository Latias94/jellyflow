use jellyflow::{CanvasPoint, CanvasRect, CanvasSize, Edge, Graph, GraphStore, Node, NodeId};
use jellyflow_layout::{
    LayoutApplyOptions, LayoutBudget, LayoutConstraints, LayoutError, LayoutGeometry,
    LayoutRequest, LayoutResult, LayoutScope, LayoutScratch, TimelineAxis,
    TimelineItemSpec as Item, TimelineOptions,
    TimelinePosition::{Point, Span, Undated},
    TimelineScale, compute_timeline_bands, layout, layout_with_scratch,
};

use super::assert_no_pairwise_overlap;
use jellyflow::{GraphChange, NodeSizing};
use jellyflow_layout::TimelineLane;

#[test]
fn lane_containers_apply_band_geometry_atomically_with_items() {
    for axis in [TimelineAxis::Horizontal, TimelineAxis::Vertical] {
        let mut graph: Graph = Graph::new();
        let frame = |name, horizontal| {
            Node::container_frame(
                name,
                CanvasRect::new(
                    CanvasPoint::new(horizontal, 400.),
                    CanvasSize::new(600., 300.),
                ),
                (),
            )
        };
        let first = graph.add_node(frame("Bound lane", 500.).with_origin((0.5, 0.5)));
        let unbound = graph.add_node(frame("Unbound frame", 1200.));
        let empty = graph.add_node(frame("Empty bound lane", 1900.));
        let left = graph.add_node(
            Node::new("First event", CanvasPoint::new(520., 420.), ())
                .with_fixed_size(CanvasSize::new(120., 50.))
                .with_container(first),
        );
        let right = graph.add_node(
            Node::new("Later event", CanvasPoint::new(600., 420.), ())
                .with_fixed_size(CanvasSize::new(100., 40.))
                .with_container(first),
        );
        let other = graph.add_node(
            Node::new("Unbound event", CanvasPoint::new(1250., 430.), ())
                .with_fixed_size(CanvasSize::new(110., 45.))
                .with_container(unbound),
        );
        let options = TimelineOptions::default()
            .with_axis(axis)
            .with_lanes([
                TimelineLane::default().with_container(first),
                TimelineLane::default(),
                TimelineLane::default().with_container(empty),
            ])
            .with_items([
                Item::new(left, 0, Point(0.)),
                Item::new(right, 0, Point(1.)),
                Item::new(other, 1, Point(0.)),
            ]);
        let mut store = GraphStore::new(graph);
        let before = store.graph().clone();
        let request = LayoutRequest::timeline(options);
        let result = layout(&store, &request).unwrap();
        assert_eq!(result.timeline_bands().unwrap().len(), 3);
        assert_eq!(result.nodes.len(), 5);
        assert_eq!(result.solved_containers, [first, empty].into());
        assert!(result.nodes.iter().all(|placed| placed.node != unbound));
        let positions = result.try_to_view_positions(&store).unwrap();
        let changes = result
            .try_into_changes(&store, &LayoutApplyOptions::geometry())
            .unwrap();
        let fit_geometry = LayoutGeometry::default();
        let fitted_changes = result
            .try_into_changes(
                &store,
                &LayoutApplyOptions::fitted(
                    &fit_geometry,
                    jellyflow_layout::ContainerFitOptions::default(),
                ),
            )
            .unwrap();
        let mut fitted_store = GraphStore::new(before.clone());
        fitted_store.apply_changes(&fitted_changes).unwrap();
        for (id, lane) in [(first, 0), (empty, 2)] {
            let band = result.timeline_bands().unwrap()[lane].rect;
            assert_eq!(
                fitted_store.graph().nodes[&id].sizing,
                NodeSizing::fixed_size(band.size)
            );
            assert_eq!(fitted_store.graph().nodes[&id].pos, positions[&id]);
        }
        assert_eq!(
            result
                .clone()
                .into_changes(&store, &LayoutApplyOptions::geometry()),
            changes
        );
        let moved: Vec<_> = changes
            .iter()
            .filter_map(|change| {
                if let GraphChange::MoveNodes(nodes) = change {
                    Some(nodes)
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(moved.len(), 1);
        assert_eq!(moved[0].len(), 5);
        assert_eq!(
            changes
                .iter()
                .filter(|change| matches!(change, GraphChange::ResizeNode { .. }))
                .count(),
            2
        );
        store.apply_changes(&changes).unwrap();
        for (id, lane) in [(first, 0), (empty, 2)] {
            let band = result.timeline_bands().unwrap()[lane].rect;
            let placed = result
                .nodes
                .iter()
                .find(|placed| placed.node == id)
                .unwrap();
            assert_eq!(store.graph().nodes[&id].pos, positions[&id]);
            assert_eq!(store.graph().nodes[&id].pos, placed.pos);
            assert_eq!(
                store.graph().nodes[&id].sizing,
                NodeSizing::fixed_size(band.size)
            );
            assert_eq!(placed.center, band.center().unwrap());
        }
        assert_eq!(store.graph().nodes[&unbound], before.nodes[&unbound]);
        for placed in &result.nodes {
            assert_eq!(store.graph().nodes[&placed.node].pos, placed.pos);
        }
        let mut view = jellyflow::CanvasView::new();
        view.sync_graph(&store);
        for (id, lane) in [(first, 0), (empty, 2)] {
            assert_eq!(
                view.node_rect(&store, id),
                Some(result.timeline_bands().unwrap()[lane].rect)
            );
        }
        let svg = jellyflow::export_svg(&store, &view, &jellyflow::SvgExportOptions::default());
        if let Some(directory) = std::env::var_os("JELLYFLOW_LAYOUT_ARTIFACT_DIR") {
            std::fs::write(
                std::path::Path::new(&directory).join(format!("timeline-{axis:?}.svg")),
                svg,
            )
            .unwrap();
        }
        assert!(store.undo());
        assert_eq!(store.graph(), &before);
        assert!(store.redo());
        assert_eq!(
            result
                .try_into_changes(&store, &LayoutApplyOptions::geometry())
                .unwrap(),
            []
        );
    }
}

#[test]
fn lane_bindings_validate_ownership_visibility_and_constraints() {
    let mut graph: Graph = Graph::new();
    let container = graph.add_node(Node::container_frame(
        "lane",
        CanvasRect::new(CanvasPoint::default(), CanvasSize::new(400., 300.)),
        (),
    ));
    let item = graph.add_node(Node::new("item", CanvasPoint::default(), ()));
    let bound = TimelineLane::default().with_container(container);
    for options in [
        TimelineOptions::default().with_lanes([bound, bound]),
        TimelineOptions::default()
            .with_lanes([bound])
            .with_items([Item::new(container, 0, Point(0.))]),
        TimelineOptions::default().with_lanes([TimelineLane::default().with_container(item)]),
        TimelineOptions::default()
            .with_lanes([TimelineLane::default().with_container(NodeId::from_u64(900))]),
    ] {
        assert!(matches!(
            layout(&graph, &LayoutRequest::timeline(options)),
            Err(LayoutError::InvalidOptions(_))
        ));
    }
    let request = LayoutRequest::timeline(TimelineOptions::default().with_lanes([bound]));
    assert_eq!(
        layout(
            &graph,
            &request
                .clone()
                .with_constraints(LayoutConstraints::default().with_pinned_nodes([container]))
        ),
        Err(LayoutError::UnsupportedPin(container))
    );
    for geometry in [
        LayoutGeometry::default().with_visible_nodes([item]),
        LayoutGeometry::default()
            .with_collapsed_containers([(container, CanvasSize::new(100., 28.))]),
    ] {
        assert!(matches!(
            layout(&graph, &request.clone().with_geometry(geometry)),
            Err(LayoutError::InvalidOptions(_))
        ));
    }
}

#[test]
fn fractional_lane_anchors_share_the_applied_band_snapshot() {
    for axis in [TimelineAxis::Horizontal, TimelineAxis::Vertical] {
        for origin in [(0., 0.), (0.5, 0.5), (0.37, 0.61), (1., 1.)] {
            for margin in [32., 0.1] {
                let mut graph: Graph = Graph::new();
                let container = graph.add_node(
                    Node::container_frame(
                        "lane",
                        CanvasRect::new(CanvasPoint::new(600., 400.), CanvasSize::new(900., 700.)),
                        (),
                    )
                    .with_origin(origin),
                );
                let item = graph.add_node(
                    Node::new("event", CanvasPoint::new(620., 420.), ())
                        .with_fixed_size(CanvasSize::new(120.4, 50.2))
                        .with_container(container),
                );
                let options = TimelineOptions::default()
                    .with_axis(axis)
                    .with_margin(CanvasSize::new(margin, margin))
                    .with_lane_padding(CanvasSize::new(20.2, 20.3))
                    .with_lanes([TimelineLane::default().with_container(container)])
                    .with_items([Item::new(item, 0, Point(0.))]);
                let request = LayoutRequest::timeline(options);
                let mut store = GraphStore::new(graph);
                let result = layout(&store, &request).unwrap();
                store
                    .apply_changes(
                        &result
                            .try_into_changes(&store, &LayoutApplyOptions::geometry())
                            .unwrap(),
                    )
                    .unwrap();
                let mut view = jellyflow::CanvasView::new();
                view.sync_graph(&store);
                let applied = view.node_rect(&store, container).unwrap();
                assert_eq!(result.timeline_bands().unwrap()[0].rect, applied);
                assert_eq!(
                    result.bounds,
                    view.node_rect(&store, item).unwrap().union(applied)
                );
                let placed = result
                    .nodes
                    .iter()
                    .find(|placed| placed.node == container)
                    .unwrap();
                assert_eq!(placed.pos, store.graph().nodes[&container].pos);
                assert_eq!(Some(placed.center), applied.center());
                assert_eq!(placed.size, applied.size);
                assert_eq!(
                    compute_timeline_bands(&store, &request, &result)[0].rect,
                    applied
                );
            }
        }
    }
}

fn rect(result: &LayoutResult, id: NodeId) -> CanvasRect {
    let n = result.nodes.iter().find(|n| n.node == id).unwrap();
    CanvasRect::new(
        CanvasPoint::new(
            n.center.x - n.size.width / 2.0,
            n.center.y - n.size.height / 2.0,
        ),
        n.size,
    )
}

fn assert_bands(graph: &Graph, options: &TimelineOptions, result: &LayoutResult) {
    let request = LayoutRequest::timeline(options.clone());
    let bands = compute_timeline_bands(graph, &request, result);
    let geometry = result.timeline.as_ref().unwrap();
    assert_eq!(bands, geometry.lanes);
    assert!(std::ptr::eq(
        result.timeline_bands().unwrap(),
        geometry.lanes.as_slice()
    ));
    assert_eq!(geometry.axis, options.axis);
    let horizontal = options.axis == TimelineAxis::Horizontal;
    for pair in bands.windows(2) {
        let (a, b) = (pair[0].rect, pair[1].rect);
        let gap = if horizontal {
            b.top() - a.bottom()
        } else {
            b.left() - a.right()
        };
        assert_eq!(gap, options.lane_gap);
    }
    let pad = options.lane_padding;
    for node in &result.nodes {
        let lane = options
            .items
            .iter()
            .find(|item| item.node == node.node)
            .map_or(0, |i| i.lane);
        assert_eq!(bands[lane].lane, lane);
        let band = bands[lane].rect;
        let card = rect(result, node.node);
        assert!(card.left() >= band.left() + pad.width && card.right() <= band.right() - pad.width);
        assert!(
            card.top() >= band.top() + pad.height && card.bottom() <= band.bottom() - pad.height
        );
    }
    assert_no_pairwise_overlap(result, "timeline");
}

#[test]
fn evidence_timeline_is_stable_across_axes_scales_and_apply() {
    let mut graph: Graph = Graph::new();
    let [a, b, c, d, e, f, letter, note, missing] = [
        "19:20", "19:40", "19:50", "first", "span", "report", "letter", "note", "missing",
    ]
    .map(|name| graph.add_node(Node::new(name, CanvasPoint::default(), ())));
    graph.add_edge(Edge::between_nodes(a, f));
    let items = [
        Item::new(a, 0, Point(1160.0)),
        Item::new(b, 0, Point(1180.0)).with_tie_break(1),
        Item::new(c, 0, Point(1190.0)),
        Item::new(d, 0, Point(1180.0)).with_tie_break(-1),
        Item::new(
            e,
            0,
            Span {
                start: 1160.0,
                end: 1190.0,
            },
        ),
        Item::new(f, 2, Point(1180.0)),
        Item::new(
            letter,
            0,
            Undated {
                relative_order: i64::MAX,
            },
        ),
        Item::new(
            note,
            0,
            Undated {
                relative_order: i64::MIN,
            },
        ),
    ];
    let sizes = LayoutGeometry::default()
        .with_default_node_size(CanvasSize::new(96.0, 42.0))
        .with_node_sizes(
            [
                (b, CanvasSize::new(156.0, 58.0)),
                (f, CanvasSize::new(200.0, 82.0)),
            ]
            .into(),
        );
    let mut scratch = LayoutScratch::default();
    for axis in [TimelineAxis::Horizontal, TimelineAxis::Vertical] {
        for scale in [
            TimelineScale::Compressed,
            TimelineScale::Linear {
                pixels_per_unit: 4.0,
                min_step_px: 44.0,
                max_gap_px: Some(72.0),
            },
        ] {
            let options = TimelineOptions::default()
                .with_items(items.clone())
                .with_axis(axis)
                .with_scale(scale)
                .with_lane_count(4)
                .with_lane_padding(CanvasSize::new(12.0, 16.0))
                .with_margin(CanvasSize::new(24.0, 28.0));
            let request = LayoutRequest::timeline(options.clone()).with_geometry(sizes.clone());
            let mut store = GraphStore::new(graph.clone());
            let result = layout_with_scratch(&store, &request, &mut scratch).unwrap();
            assert_bands(&graph, &options, &result);
            let geo = result.timeline.as_ref().unwrap();
            assert_eq!(geo.lanes.len(), 4);
            assert_eq!(geo.lanes[0].rect.origin, CanvasPoint::new(24.0, 28.0));
            assert_eq!(result.edge_routes.len(), 1);
            let horizontal = axis == TimelineAxis::Horizontal;
            let along = |id| {
                let r = rect(&result, id);
                if horizontal { r.left() } else { r.top() }
            };
            let end = |id| {
                let r = rect(&result, id);
                if horizontal { r.right() } else { r.bottom() }
            };
            let cross = |id| {
                let r = rect(&result, id);
                if horizontal { r.top() } else { r.left() }
            };
            assert_eq!(
                geo.ticks,
                [(1160.0, along(a)), (1180.0, along(b)), (1190.0, along(c))]
            );
            assert!(along(a) < along(b) && along(b) < along(c));
            assert_eq!(along(b), along(f));
            assert_eq!(along(b), along(d));
            assert_eq!(along(a), along(e));
            assert!(cross(d) < cross(b));
            assert_ne!(cross(e), cross(c));
            assert_eq!(geo.undated_start, Some(along(note)));
            assert_eq!(geo.axis_bounds, (along(a), end(letter)));
            assert!(
                along(note)
                    >= [a, b, c, d, e, f].map(end).into_iter().fold(0.0, f32::max)
                        + options.undated_gap
            );
            assert_eq!(end(note) + options.item_gap, along(missing));
            assert_eq!(end(missing) + options.item_gap, along(letter));
            if scale == TimelineScale::Compressed {
                assert_eq!(along(c), end(f) + options.column_gap);
                assert_eq!(
                    cross(b) - cross(e),
                    (if horizontal { 42.0 } else { 96.0 }) + options.track_gap
                );
            } else {
                assert_eq!(along(b) - along(a), 72.0);
                assert_eq!(along(c) - along(b), 44.0);
            }
            let mut reversed = options.clone();
            reversed.items.reverse();
            assert_eq!(
                result,
                layout(
                    &store,
                    &LayoutRequest::timeline(reversed).with_geometry(sizes.clone())
                )
                .unwrap()
            );
            let apply = LayoutApplyOptions::moves_only();
            store
                .apply_changes(&result.clone().into_changes(&store, &apply))
                .unwrap();
            let repeated = layout_with_scratch(&store, &request, &mut scratch).unwrap();
            assert_eq!(result, repeated);
            assert!(repeated.into_changes(&store, &apply).is_empty());
        }
    }
}

#[test]
fn shared_year_columns_reserve_spans_and_reuse_the_lowest_free_track() {
    let mut graph: Graph = Graph::new();
    let [span, early, mid, late, peer, last] =
        ["era", "2014", "2017", "2025", "peer", "last"].map(|name| {
            graph.add_node(
                Node::new(name, CanvasPoint::default(), ())
                    .with_fixed_size(CanvasSize::new(100.0, 54.0)),
            )
        });
    let options = TimelineOptions::default()
        .with_items([
            Item::new(
                span,
                0,
                Span {
                    start: 2012.0,
                    end: 2017.0,
                },
            ),
            Item::new(early, 0, Point(2014.0)),
            Item::new(mid, 0, Point(2017.0)),
            Item::new(late, 0, Point(2025.0)),
            Item::new(peer, 1, Point(2017.0)),
            Item::new(
                last,
                3,
                Span {
                    start: 2017.0,
                    end: 2024.0,
                },
            ),
        ])
        .with_item_gap(0.0);
    let result = layout(&graph, &LayoutRequest::timeline(options.clone())).unwrap();
    assert_bands(&graph, &options, &result);
    let geo = result.timeline.as_ref().unwrap();
    assert_eq!(geo.lanes.len(), 4);
    assert_eq!(geo.lanes[2].rect.size.height, options.min_lane_breadth);
    assert_eq!(geo.undated_start, None);
    assert_eq!(
        geo.ticks.iter().map(|t| t.0).collect::<Vec<_>>(),
        [2012., 2014., 2017., 2024., 2025.]
    );
    let r = |id| rect(&result, id);
    assert!(
        r(span).left() < r(early).left()
            && r(early).left() < r(mid).left()
            && r(mid).left() < r(late).left()
    );
    assert_eq!(r(early).top(), r(span).bottom() + options.track_gap);
    assert_eq!(r(mid).top(), r(early).top());
    assert_eq!(r(late).top(), r(span).top());
    assert_eq!(r(mid).left(), r(peer).left());
    assert_eq!(r(mid).left(), r(last).left());
}

#[test]
fn scoped_and_anchored_bands_follow_nonzero_card_origins() {
    let mut graph: Graph = Graph::new();
    let root = graph
        .add_node(Node::new("root", CanvasPoint::new(300.0, 50.0), ()).with_origin((0.5, 0.5)));
    let child = graph.add_node(
        Node::new("child", CanvasPoint::new(10.0, 100.0), ()).with_branch_parent(root, 0),
    );
    let other = graph.add_node(Node::new("other", CanvasPoint::default(), ()));
    let options = TimelineOptions::default().with_items([
        Item::new(root, 1, Point(7.0)),
        Item::new(child, 2, Point(8.0)),
        Item::new(other, 10, Point(f64::NAN)),
    ]);
    let request = LayoutRequest::timeline(options.clone())
        .with_scope(LayoutScope::Branches(vec![root]))
        .with_edge_routes(false);
    let scoped = layout(&graph, &request).unwrap();
    assert_eq!(scoped.nodes.len(), 2);
    assert_eq!(scoped.bounds.unwrap().origin, CanvasPoint::new(10.0, -10.0));
    assert_bands(&graph, &options, &scoped);
    let constraints = LayoutConstraints::default()
        .with_anchor_node(root)
        .with_pinned_nodes([other]);
    let anchored = layout(&graph, &request.clone().with_constraints(constraints)).unwrap();
    assert_eq!(
        anchored.nodes.iter().find(|n| n.node == root).unwrap().pos,
        graph.nodes[&root].pos
    );
    assert_bands(&graph, &options, &anchored);
    let geo = anchored.timeline.unwrap();
    assert_eq!(geo.lanes.len(), 3);
    assert_eq!(geo.ticks[0], (7.0, 190.0));
    assert_eq!(geo.lanes[1].rect.top(), -30.0);
    let pinned = request.with_constraints(LayoutConstraints::default().with_pinned_nodes([child]));
    assert_eq!(
        layout(&graph, &pinned),
        Err(LayoutError::UnsupportedPin(child))
    );
}

#[test]
fn empty_and_undated_only_scopes_have_no_ticks_or_phantom_date_gap() {
    let mut graph: Graph = Graph::new();
    let opts = TimelineOptions::default().with_lane_count(3);
    let request = LayoutRequest::timeline(opts.clone());
    let empty = layout(&graph, &request).unwrap().timeline.unwrap();
    assert_eq!(empty.lanes.len(), 3);
    assert_eq!(empty.lanes[0].rect.origin, CanvasPoint::new(32.0, 32.0));
    assert_eq!(empty.undated_start, None);
    assert!(empty.ticks.is_empty());
    for _ in 0..4 {
        graph.add_node(Node::new("unknown", CanvasPoint::default(), ()));
    }
    let result = layout(&graph, &request).unwrap();
    assert_bands(&graph, &opts, &result);
    let geo = result.timeline.unwrap();
    assert!(geo.ticks.is_empty());
    assert_eq!(geo.undated_start, Some(52.0));
    assert!(result.nodes.windows(2).all(|p| p[0].pos.x < p[1].pos.x));
    assert_eq!(
        layout(&graph, &request.with_budget(LayoutBudget::steps(4))),
        Err(LayoutError::WorkBudgetExceeded)
    );
}

#[test]
fn invalid_time_scale_and_lane_requests_fail_without_poisoning_scratch() {
    let mut graph: Graph = Graph::new();
    let id = graph.add_node(Node::new("card", CanvasPoint::default(), ()));
    let mut scratch = LayoutScratch::default();
    let options = TimelineOptions::default();
    for bad in [
        options
            .clone()
            .with_items([Item::new(id, 0, Point(f64::NAN))]),
        options.clone().with_items([Item::new(
            id,
            0,
            Span {
                start: 1.,
                end: f64::INFINITY,
            },
        )]),
        options
            .clone()
            .with_items([Item::new(id, 0, Span { start: 2., end: 1. })]),
        options
            .clone()
            .with_items([Item::new(id, usize::MAX, Point(0.))]),
        options.clone().with_lane_count(usize::MAX),
        options.clone().with_column_gap(-1.0),
        options.clone().with_scale(TimelineScale::Linear {
            pixels_per_unit: 2.0,
            min_step_px: 50.0,
            max_gap_px: Some(10.0),
        }),
    ] {
        assert!(matches!(
            layout_with_scratch(&graph, &LayoutRequest::timeline(bad), &mut scratch),
            Err(LayoutError::InvalidOptions(_))
        ));
    }
    assert!(layout_with_scratch(&graph, &LayoutRequest::timeline(options), &mut scratch).is_ok());
}
#[test]
fn simultaneous_cards_sort_by_node_id_and_leave_room_for_every_track() {
    let mut graph: Graph = Graph::new();
    let mut ids: Vec<_> = (0..128)
        .map(|_| graph.add_node(Node::new("event", CanvasPoint::default(), ())))
        .collect();
    ids.sort_unstable();
    let options = TimelineOptions::default()
        .with_items(ids.iter().rev().map(|&id| Item::new(id, 0, Point(1.0))));
    let result = layout(&graph, &LayoutRequest::timeline(options.clone())).unwrap();
    assert_bands(&graph, &options, &result);
    for pair in ids.windows(2) {
        assert_eq!(
            rect(&result, pair[1]).top(),
            rect(&result, pair[0]).bottom() + options.track_gap
        );
    }
}

#[test]
fn sparse_lane_requests_are_rejected_before_dense_allocation() {
    let mut graph: Graph = Graph::new();
    for count in [65_537, 110_000_000] {
        let request = LayoutRequest::timeline(TimelineOptions::default().with_lane_count(count));
        assert!(matches!(
            layout(&graph, &request),
            Err(LayoutError::InvalidOptions(_))
        ));
    }
    let id = graph.add_node(Node::new("card", CanvasPoint::default(), ()));
    for lane in [65_536, 109_999_999] {
        let options = TimelineOptions::default().with_items([Item::new(id, lane, Point(0.))]);
        assert!(matches!(
            layout(&graph, &LayoutRequest::timeline(options)),
            Err(LayoutError::InvalidOptions(_))
        ));
    }
    assert!(LayoutResult::default().timeline_bands().is_none());
}

#[test]
fn zero_gaps_allow_touching_cards_and_a_touching_undated_region() {
    let mut graph: Graph = Graph::new();
    let [a, b, c] = ["a", "b", "c"].map(|name| {
        graph.add_node(
            Node::new(name, CanvasPoint::default(), ()).with_fixed_size(CanvasSize::new(80., 48.)),
        )
    });
    for axis in [TimelineAxis::Horizontal, TimelineAxis::Vertical] {
        for dated in [false, true] {
            let options = TimelineOptions::default()
                .with_axis(axis)
                .with_item_gap(0.)
                .with_undated_gap(0.)
                .with_items([
                    Item::new(
                        a,
                        0,
                        if dated {
                            Point(1.)
                        } else {
                            Undated { relative_order: 0 }
                        },
                    ),
                    Item::new(b, 0, Undated { relative_order: 1 }),
                    Item::new(c, 0, Undated { relative_order: 2 }),
                ]);
            let result = layout(&graph, &LayoutRequest::timeline(options)).unwrap();
            let [a, b, c] = [a, b, c].map(|id| rect(&result, id));
            if axis == TimelineAxis::Horizontal {
                assert_eq!((a.right(), b.right()), (b.left(), c.left()));
            } else {
                assert_eq!((a.bottom(), b.bottom()), (b.top(), c.top()));
            }
        }
    }
}

#[test]
fn equal_timestamp_cards_must_align_with_the_tick_after_anchor_rounding() {
    let mut graph: Graph = Graph::new();
    let items = [0., 0.5].map(|origin| {
        let id = graph.add_node(
            Node::new("card", CanvasPoint::default(), ())
                .with_fixed_size(CanvasSize::new(48., 48.))
                .with_origin((origin, origin)),
        );
        Item::new(id, 0, Point(1.))
    });
    for axis in [TimelineAxis::Horizontal, TimelineAxis::Vertical] {
        let margin = if axis == TimelineAxis::Horizontal {
            CanvasSize::new(134_217_728., 0.)
        } else {
            CanvasSize::new(0., 134_217_728.)
        };
        let options = TimelineOptions::default()
            .with_items(items.clone())
            .with_axis(axis)
            .with_lane_padding(CanvasSize::new(20., 20.));
        layout(&graph, &LayoutRequest::timeline(options.clone())).unwrap();
        assert_eq!(
            layout(
                &graph,
                &LayoutRequest::timeline(options.with_margin(margin))
            ),
            Err(LayoutError::InvalidBounds)
        );
    }
}

#[test]
fn rounded_cards_must_stay_separate_even_when_ticks_are_distinct() {
    let mut graph: Graph = Graph::new();
    let [a, b, c] = ["first", "last", "unknown"].map(|name| {
        graph.add_node(
            Node::new(name, CanvasPoint::default(), ())
                .with_fixed_size(CanvasSize::new(144., 144.))
                .with_origin((0., 0.)),
        )
    });
    for axis in [TimelineAxis::Horizontal, TimelineAxis::Vertical] {
        for (lane, position) in [
            (0, Undated { relative_order: 0 }),
            (1, Undated { relative_order: 0 }),
            (0, Point(2_147_483_926.)),
        ] {
            let options = TimelineOptions::default()
                .with_axis(axis)
                .with_scale(TimelineScale::Linear {
                    pixels_per_unit: 1.,
                    min_step_px: 0.,
                    max_gap_px: None,
                })
                .with_items([
                    Item::new(a, 0, Point(0.)),
                    Item::new(b, 0, Point(2_147_483_726.)),
                    Item::new(c, lane, position),
                ]);
            assert_eq!(
                layout(&graph, &LayoutRequest::timeline(options)),
                Err(LayoutError::InvalidBounds)
            );
        }
    }
}

#[test]
fn distinct_tracks_must_remain_disjoint_after_cross_axis_rounding() {
    let mut graph: Graph = Graph::new();
    let items = (0..3).map(|_| {
        let id = graph.add_node(
            Node::new("card", CanvasPoint::default(), ())
                .with_fixed_size(CanvasSize::new(100., 144.)),
        );
        Item::new(id, 0, Point(1.))
    });
    // The second and third track tops both round to the same 256-pixel step.
    let options = TimelineOptions::default()
        .with_items(items)
        .with_margin(CanvasSize::new(32., 2_147_483_648.));
    assert_eq!(
        layout(&graph, &LayoutRequest::timeline(options)),
        Err(LayoutError::InvalidBounds)
    );
}
