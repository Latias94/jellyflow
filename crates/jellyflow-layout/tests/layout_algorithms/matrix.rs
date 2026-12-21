use jellyflow::{
    CanvasPoint, CanvasRect, CanvasSize, CanvasView, Edge, Graph, GraphChange, GraphStore, Node,
    NodeId,
};
use jellyflow_layout::{
    GroupPadding, LayoutAlgorithm, LayoutApplyOptions, LayoutBudget, LayoutConstraints,
    LayoutError, LayoutGeometry, LayoutRequest, LayoutResult, LayoutScope, LayoutScratch,
    MatrixCellPacking, MatrixCellSpec, MatrixGeometry, MatrixOptions, compute_matrix_geometry,
    layout, layout_with_scratch,
};

fn card(width: f32, height: f32) -> Node {
    Node::new("card", CanvasPoint::default(), ()).with_fixed_size(CanvasSize::new(width, height))
}

fn rect(result: &LayoutResult, id: NodeId) -> CanvasRect {
    let placed = result.nodes.iter().find(|node| node.node == id).unwrap();
    CanvasRect::new(
        placed.center - CanvasPoint::new(placed.size.width * 0.5, placed.size.height * 0.5),
        placed.size,
    )
}

#[track_caller]
fn assert_inside(outer: CanvasRect, inner: CanvasRect) {
    assert!(
        outer.left() < inner.left() && inner.right() < outer.right(),
        "{inner:?} in {outer:?}"
    );
    assert!(
        outer.top() < inner.top() && inner.bottom() < outer.bottom(),
        "{inner:?} in {outer:?}"
    );
}

fn matrix(graph: &Graph, options: MatrixOptions) -> (LayoutResult, MatrixGeometry) {
    let request = LayoutRequest::matrix(options.clone());
    let result = layout(graph, &request).unwrap();
    let geometry = compute_matrix_geometry(graph, &request, &options).unwrap();
    assert_eq!(result.matrix.as_ref(), Some(&geometry));
    (result, geometry)
}

#[test]
fn zero_gap_fractional_tracks_share_dividers_and_hit_boundaries() {
    let graph: Graph = Graph::new();
    for (count, width, margin) in [(3, 100.1, 32.), (4, 200.7, 40.)] {
        for horizontal in [false, true] {
            let options = MatrixOptions::default()
                .with_rows(if horizontal { 1 } else { count })
                .with_cols(if horizontal { count } else { 1 })
                .with_min_cell_size(CanvasSize::new(width, width))
                .with_col_gap(0.)
                .with_row_gap(0.);
            let request = LayoutRequest::matrix(options.clone()).with_constraints(
                LayoutConstraints::default().with_margin(CanvasSize::new(margin, margin)),
            );
            let geometry = compute_matrix_geometry(&graph, &request, &options).unwrap();
            assert_eq!(
                layout(&graph, &request).unwrap().matrix,
                Some(geometry.clone())
            );
            let (dividers, tracks) = if horizontal {
                (&geometry.col_dividers, &geometry.cols)
            } else {
                (&geometry.row_dividers, &geometry.rows)
            };
            let point = |coord| {
                if horizontal {
                    CanvasPoint::new(coord, margin)
                } else {
                    CanvasPoint::new(margin, coord)
                }
            };
            let cell = |index| if horizontal { (0, index) } else { (index, 0) };
            for (index, &seam) in dividers.iter().enumerate() {
                let previous = tracks[index].track_rect;
                let next = tracks[index + 1].track_rect;
                let (end, start) = if horizontal {
                    (previous.right(), next.left())
                } else {
                    (previous.bottom(), next.top())
                };
                assert_eq!(end, seam);
                assert_eq!(seam, start);
                assert_eq!(
                    seam,
                    (f64::from(margin) + (index + 1) as f64 * f64::from(width)) as f32
                );
                assert_eq!(
                    geometry.cell_at_point(point(seam.next_down())),
                    Some(cell(index))
                );
                assert_eq!(geometry.cell_at_point(point(seam)), Some(cell(index + 1)));
            }
            assert!(dividers.windows(2).all(|seam| seam[0] < seam[1]));
        }
    }
}

#[test]
fn zero_header_gap_uses_the_rounded_header_end_on_both_axes() {
    let mut graph: Graph = Graph::new();
    let mut node = card(40., 30.);
    node.pos = CanvasPoint::new(70.4, 70.4);
    let anchor = graph.add_node(node);
    let options = MatrixOptions::comparison(1, 1)
        .with_row_header_width(200.7)
        .with_col_header_height(200.7)
        .with_header_gap(0.);
    let request = LayoutRequest::matrix(options.clone())
        .with_constraints(LayoutConstraints::default().with_anchor_node(anchor));
    let geometry = compute_matrix_geometry(&graph, &request, &options).unwrap();
    assert_eq!(
        layout(&graph, &request).unwrap().matrix,
        Some(geometry.clone())
    );
    let corner = geometry.corner_header_rect.unwrap();
    let cell = geometry.cell(0, 0).unwrap().rect;
    assert_eq!(cell.origin, corner.checked_max().unwrap());
    assert_eq!(geometry.cell_at_point(cell.origin), Some((0, 0)));
}

#[test]
fn comparison_matrix_sizes_shared_tracks_and_headers() {
    let mut graph: Graph = Graph::new();
    let [tall, short, wide, regular, unassigned] = [
        (80., 180.),
        (80., 42.),
        (270., 56.),
        (150., 50.),
        (42., 32.),
    ]
    .map(|(w, h)| graph.add_node(card(w, h)));
    let edge = graph.add_edge(Edge::between_nodes(tall, wide));
    let padding = GroupPadding::new(10., 22., 14., 28.);
    let options = MatrixOptions::comparison(3, 4)
        .with_cell_padding(padding)
        .with_row_gap(18.)
        .with_col_gap(24.)
        .with_header_gap(10.)
        .with_items([
            (tall, MatrixCellSpec::new(1, 0)),
            (short, MatrixCellSpec::new(1, 0).with_order(-1)),
        ])
        .with_item(wide, 0, 2)
        .with_item(regular, 2, 3);
    let margin = CanvasPoint::new(70., 90.);
    let request = LayoutRequest::matrix(options.clone()).with_constraints(
        LayoutConstraints::default().with_margin(CanvasSize::new(margin.x, margin.y)),
    );
    let result = layout(&graph, &request).unwrap();
    let geometry = compute_matrix_geometry(&graph, &request, &options).unwrap();
    assert_eq!(result.matrix.as_ref(), Some(&geometry));
    assert_eq!(
        (
            geometry.rows.len(),
            geometry.cols.len(),
            geometry.cells.len()
        ),
        (3, 4, 12)
    );
    assert_eq!(geometry.bounds.origin, margin);
    assert_eq!(
        geometry.corner_header_rect,
        Some(CanvasRect::new(margin, CanvasSize::new(160., 52.)))
    );
    assert_eq!(
        geometry.cells_bounds.origin,
        margin + CanvasPoint::new(170., 62.)
    );
    assert_eq!(
        geometry.bounds.checked_max(),
        geometry.cells_bounds.checked_max()
    );
    assert!(geometry.rows[1].track_rect.size.height > geometry.rows[0].track_rect.size.height);
    assert!(geometry.cols[2].track_rect.size.width > geometry.cols[0].track_rect.size.width);

    for row in &geometry.rows {
        let header = row.header_rect.unwrap();
        assert_eq!(header.left(), margin.x);
        assert_eq!(header.top(), row.track_rect.top());
        assert_eq!(header.size.height, row.track_rect.size.height);
        assert_eq!(header.right() + options.header_gap, row.track_rect.left());
    }
    for col in &geometry.cols {
        let header = col.header_rect.unwrap();
        assert_eq!(header.top(), margin.y);
        assert_eq!(header.left(), col.track_rect.left());
        assert_eq!(header.size.width, col.track_rect.size.width);
        assert_eq!(header.bottom() + options.header_gap, col.track_rect.top());
    }
    for (index, cell) in geometry.cells.iter().enumerate() {
        assert_eq!((cell.row, cell.col), (index / 4, index % 4));
        assert_eq!(geometry.cell(cell.row, cell.col), Some(cell));
        let row = geometry.rows[cell.row].track_rect;
        let col = geometry.cols[cell.col].track_rect;
        assert_eq!(
            (cell.rect.top(), cell.rect.bottom()),
            (row.top(), row.bottom())
        );
        assert_eq!(
            (cell.rect.left(), cell.rect.right()),
            (col.left(), col.right())
        );
        assert_eq!(cell.content_rect.top(), cell.rect.top() + padding.top);
        assert_eq!(cell.content_rect.left(), cell.rect.left() + padding.left);
        assert_eq!(cell.content_rect.right(), cell.rect.right() - padding.right);
        assert_eq!(
            cell.content_rect.bottom(),
            cell.rect.bottom() - padding.bottom
        );
    }
    for (id, row, col) in [
        (tall, 1, 0),
        (short, 1, 0),
        (wide, 0, 2),
        (regular, 2, 3),
        (unassigned, 0, 0),
    ] {
        assert_inside(
            geometry.cell(row, col).unwrap().content_rect,
            rect(&result, id),
        );
    }
    assert_eq!(
        rect(&result, short).bottom() + options.item_gap,
        rect(&result, tall).top()
    );
    super::assert_no_pairwise_overlap(&result, "comparison matrix");
    let [route] = result.edge_routes.as_slice() else {
        panic!("expected one edge route")
    };
    assert_eq!(route.edge, edge);
    assert_eq!(
        route.points,
        [
            rect(&result, tall).center().unwrap(),
            rect(&result, wide).center().unwrap()
        ]
    );
    let without_routes = layout(&graph, &request.with_edge_routes(false)).unwrap();
    assert!(without_routes.edge_routes.is_empty());
    assert_eq!(without_routes.nodes, result.nodes);
    assert_eq!(without_routes.matrix, Some(geometry));
}

#[test]
fn quadrant_keeps_empty_cells_the_same_size_and_marks_the_crosshair() {
    for populated in [2, 3] {
        let mut graph: Graph = Graph::new();
        let assignments: Vec<_> = [(0, 0, 302., 32.), (1, 1, 55., 208.), (0, 1, 170., 40.)]
            .into_iter()
            .take(populated)
            .map(|(row, col, w, h)| (graph.add_node(card(w, h)), MatrixCellSpec::new(row, col)))
            .collect();
        let options = MatrixOptions::quadrant().with_items(assignments.iter().copied());
        let request = LayoutRequest::quadrant(assignments.iter().copied());
        assert_eq!(request.algorithm, LayoutAlgorithm::Matrix(options.clone()));
        let result = layout(&graph, &request).unwrap();
        let geometry = result.matrix.as_ref().unwrap();
        let size = geometry.cells[0].rect.size;
        assert_eq!(geometry.cells.len(), 4);
        assert!(geometry.cells.iter().all(|cell| cell.rect.size == size));
        assert!(size.width > 302. && size.height > 208.);
        assert_eq!(
            geometry.row_dividers,
            [geometry.rows[0].track_rect.bottom() + options.row_gap * 0.5]
        );
        assert_eq!(
            geometry.col_dividers,
            [geometry.cols[0].track_rect.right() + options.col_gap * 0.5]
        );
        assert_eq!(
            geometry.cells_bounds.center(),
            Some(CanvasPoint::new(
                geometry.col_dividers[0],
                geometry.row_dividers[0]
            ))
        );
        for (id, spec) in &assignments {
            assert_inside(
                geometry.cell(spec.row, spec.col).unwrap().content_rect,
                rect(&result, *id),
            );
        }
    }
}

#[test]
fn packing_modes_use_explicit_order_then_node_id_with_variable_sizes() {
    let mut graph: Graph = Graph::new();
    let [a, b, c, d, e] = [(80., 32.), (40., 58.), (96., 46.), (72., 60.), (24., 16.)]
        .map(|(w, h)| graph.add_node(card(w, h)));
    let specs = [
        (d, MatrixCellSpec::new(0, 0).with_order(-4)),
        (c, MatrixCellSpec::new(0, 0)),
        (b, MatrixCellSpec::new(0, 0).with_order(-4)),
        (a, MatrixCellSpec::new(0, 0).with_order(8)),
    ];
    let options = MatrixOptions::default()
        .with_items(specs)
        .with_min_cell_size(CanvasSize::new(1., 1.))
        .with_cell_padding(GroupPadding::all(0.))
        .with_item_gap(7.);
    let mut ordered = [a, b, c, d, e];
    ordered.sort_unstable_by_key(|id| {
        (
            options.items.get(id).copied().unwrap_or_default().order,
            *id,
        )
    });
    for (mode, columns) in [
        (MatrixCellPacking::VerticalStack, 1),
        (MatrixCellPacking::HorizontalStack, 5),
        (MatrixCellPacking::WrapGrid { columns: 2 }, 2),
    ] {
        let opts = options.clone().with_cell_packing(mode);
        let (result, geometry) = matrix(&graph, opts.clone());
        assert_eq!(
            result,
            layout(
                &graph,
                &LayoutRequest::matrix(opts.with_items(specs.into_iter().rev()))
            )
            .unwrap()
        );
        let cell = geometry.cell(0, 0).unwrap();
        let rects = ordered.map(|id| rect(&result, id));
        let mut previous_bottom = None;
        let mut col_lefts = Vec::new();
        for row in rects.chunks(columns) {
            if let Some(bottom) = previous_bottom {
                assert_eq!(row[0].top(), bottom + options.item_gap, "{mode:?}");
            } else {
                col_lefts.extend(row.iter().map(|rect| rect.left()));
            }
            for (index, &rect) in row.iter().enumerate() {
                assert_eq!(rect.top(), row[0].top());
                assert_eq!(rect.left(), col_lefts[index]);
                assert_inside(cell.content_rect, rect);
            }
            for pair in row.windows(2) {
                assert!(pair[1].left() - pair[0].right() >= options.item_gap);
            }
            previous_bottom = Some(
                row.iter()
                    .map(|rect| rect.bottom())
                    .fold(f32::NEG_INFINITY, f32::max),
            );
        }
        super::assert_no_pairwise_overlap(&result, "cell packing");
    }
}

#[test]
fn point_queries_split_half_gaps_and_clamp_on_both_axes() {
    let graph: Graph = Graph::new();
    for (row_gap, col_gap) in [(26., 18.), (0., 0.)] {
        let options = MatrixOptions::comparison(3, 4)
            .with_row_gap(row_gap)
            .with_col_gap(col_gap);
        let (_, geometry) = matrix(&graph, options);
        for cell in &geometry.cells {
            assert_eq!(
                geometry.cell_at_point(cell.rect.center().unwrap()),
                Some((cell.row, cell.col))
            );
        }
        let origin = geometry.cells[0].rect.center().unwrap();
        assert!(geometry.row_dividers.is_sorted_by(|a, b| a < b));
        assert!(geometry.col_dividers.is_sorted_by(|a, b| a < b));
        for (index, &divider) in geometry.row_dividers.iter().enumerate() {
            assert_eq!(
                divider,
                geometry.rows[index].track_rect.bottom() + row_gap * 0.5
            );
            for (y, row) in [
                (divider.next_down(), index),
                (divider, index + 1),
                (divider.next_up(), index + 1),
            ] {
                let point = CanvasPoint::new(origin.x, y);
                assert_eq!(geometry.cell_at_point(point), Some((row, 0)));
                assert_eq!(geometry.nearest_cell(point), Some((row, 0)));
            }
        }
        for (index, &divider) in geometry.col_dividers.iter().enumerate() {
            assert_eq!(
                divider,
                geometry.cols[index].track_rect.right() + col_gap * 0.5
            );
            for (x, col) in [
                (divider.next_down(), index),
                (divider, index + 1),
                (divider.next_up(), index + 1),
            ] {
                let point = CanvasPoint::new(x, origin.y);
                assert_eq!(geometry.cell_at_point(point), Some((0, col)));
                assert_eq!(geometry.nearest_cell(point), Some((0, col)));
            }
        }
        for (point, nearest) in [
            (CanvasPoint::new(-f32::MAX, origin.y), (0, 0)),
            (CanvasPoint::new(f32::MAX, origin.y), (0, 3)),
            (CanvasPoint::new(origin.x, -f32::MAX), (0, 0)),
            (CanvasPoint::new(origin.x, f32::MAX), (2, 0)),
            (
                geometry.corner_header_rect.unwrap().center().unwrap(),
                (0, 0),
            ),
        ] {
            assert_eq!(geometry.cell_at_point(point), None);
            assert_eq!(geometry.nearest_cell(point), Some(nearest));
        }
        for point in [
            CanvasPoint::new(f32::NAN, 0.),
            CanvasPoint::new(0., f32::INFINITY),
        ] {
            assert_eq!(geometry.cell_at_point(point), None);
            assert_eq!(geometry.nearest_cell(point), None);
        }
        assert_eq!(geometry.cell(0, geometry.cols.len()), None);
        assert_eq!(geometry.cell(usize::MAX, 0), None);
    }
}

#[test]
fn empty_matrix_uses_explicit_counts_and_infers_zero_without_dimensions() {
    let graph: Graph = Graph::new();
    let (result, geometry) = matrix(&graph, MatrixOptions::quadrant());
    assert!(result.nodes.is_empty());
    assert!(geometry.bounds.is_positive_finite());
    assert!(geometry.cells_bounds.is_positive_finite());
    assert_eq!(geometry.cells.len(), 4);
    assert_eq!(geometry.bounds.origin, CanvasPoint::new(32., 32.));
    assert!(
        geometry
            .cells
            .iter()
            .all(|cell| cell.rect.size == CanvasSize::new(240., 160.))
    );
    assert_eq!(
        geometry.nearest_cell(geometry.cells_bounds.origin),
        Some((0, 0))
    );

    let (_, geometry) = matrix(&graph, MatrixOptions::default());
    assert!(geometry.cells.is_empty());
    assert_eq!(geometry.cell_at_point(geometry.cells_bounds.origin), None);
    assert_eq!(geometry.nearest_cell(geometry.cells_bounds.origin), None);
}

#[test]
fn collapsed_card_uses_view_size_and_carries_hidden_members_on_apply() {
    let mut graph: Graph = Graph::new();
    let expanded_size = CanvasSize::new(320., 240.);
    let collapsed_size = CanvasSize::new(126., 30.);
    let frame = graph.add_node(
        Node::container_frame(
            "frame",
            CanvasRect::new(CanvasPoint::new(520., 480.), expanded_size),
            (),
        )
        .with_origin((0.5, 0.5)),
    );
    let member = graph.add_node(card(40., 30.).with_container(frame));
    let mut hidden = card(80., 50.).with_container(frame);
    hidden.hidden = true;
    hidden.pos = CanvasPoint::new(450., 360.);
    let hidden = graph.add_node(hidden);
    let mut store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    assert!(view.set_view_container_collapsed(&store, frame, Some(true)));
    assert!(view.set_collapsed_container_size(&store, frame, Some(collapsed_size)));

    let options = MatrixOptions::quadrant()
        .with_item(frame, 1, 1)
        .with_item(member, usize::MAX, usize::MAX)
        .with_item(hidden, 8, 8);
    let request = LayoutRequest::matrix(options.clone())
        .with_geometry(LayoutGeometry::from_view(&store, &view));
    let result = layout(&store, &request).unwrap();
    let geometry = compute_matrix_geometry(&store, &request, &options).unwrap();
    assert_eq!(result.matrix.as_ref(), Some(&geometry));
    assert_eq!(geometry.cells.len(), 4);
    let [placed] = result.nodes.as_slice() else {
        panic!("expected only the collapsed header")
    };
    assert_eq!((placed.node, placed.size), (frame, collapsed_size));
    let placed_rect = rect(&result, frame);
    assert_inside(geometry.cell(1, 1).unwrap().content_rect, placed_rect);
    assert_eq!(
        placed.pos,
        placed_rect.origin + CanvasPoint::new(160., 120.)
    );
    let before = store.graph().clone();
    let before_frame = &before.nodes[&frame];
    let delta = placed.pos - before_frame.pos;
    assert_ne!(delta, CanvasPoint::default());
    let changes = result.into_changes(&store, &LayoutApplyOptions::geometry());
    assert!(matches!(changes.as_slice(), [GraphChange::MoveNodes(..)]));
    store.apply_changes(&changes).unwrap();
    view.sync_graph(&store);
    assert_eq!(view.node_rect(&store, frame), Some(placed_rect));
    assert_eq!(store.graph().nodes[&frame].sizing, before_frame.sizing);
    for id in [member, hidden] {
        assert_eq!(store.graph().nodes[&id].pos, before.nodes[&id].pos + delta);
    }
}

#[test]
fn scoped_matrix_and_anchor_share_the_card_coordinate_frame() {
    let mut graph: Graph = Graph::new();
    let expanded = graph.add_node(card(500., 300.).with_is_container(true));
    let mut a = card(80., 60.)
        .with_origin((0.5, 0.5))
        .with_container(expanded);
    a.pos = CanvasPoint::new(-48.5, 112.25);
    let a = graph.add_node(a);
    let mut b = card(100., 74.).with_origin((0.25, 0.5));
    b.pos = CanvasPoint::new(300., -100.);
    let b = graph.add_node(b);
    let outside = graph.add_node(card(30., 30.));
    let options = MatrixOptions::default()
        .with_rows(1)
        .with_cols(1)
        .with_row_header_width(70.)
        .with_item(b, 1, 2)
        .with_item(outside, usize::MAX, usize::MAX);
    let scope = LayoutScope::nodes([a, b, expanded]);
    let request = LayoutRequest::matrix(options.clone()).with_scope(scope.clone());
    let scoped = layout(&graph, &request).unwrap();
    assert_eq!(scoped.nodes.len(), 2);
    assert_eq!(
        scoped.bounds.unwrap().origin,
        CanvasPoint::new(-88.5, -137.)
    );
    assert!(scoped.matrix.as_ref().unwrap().corner_header_rect.is_none());

    let constraints = LayoutConstraints::default()
        .with_anchor_node(a)
        .with_pinned_nodes([outside]);
    let anchored = layout(
        &graph,
        &request.clone().with_constraints(constraints.clone()),
    )
    .unwrap();
    assert_eq!(
        anchored
            .nodes
            .iter()
            .find(|node| node.node == a)
            .unwrap()
            .pos,
        graph.nodes[&a].pos
    );
    for (result, constraints) in [
        (&scoped, LayoutConstraints::default()),
        (&anchored, constraints),
    ] {
        let geometry = compute_matrix_geometry(
            &graph,
            &LayoutRequest::default()
                .with_scope(scope.clone())
                .with_constraints(constraints),
            &options,
        )
        .unwrap();
        assert_eq!(result.matrix.as_ref(), Some(&geometry));
        assert_eq!((geometry.rows.len(), geometry.cols.len()), (2, 3));
        assert_inside(geometry.cell(0, 0).unwrap().content_rect, rect(result, a));
        assert_inside(geometry.cell(1, 2).unwrap().content_rect, rect(result, b));
    }
    let pinned = request
        .clone()
        .with_constraints(LayoutConstraints::default().with_pinned_nodes([b]));
    assert_eq!(layout(&graph, &pinned), Err(LayoutError::UnsupportedPin(b)));

    let explicitly_listed = options.with_item(expanded, 0, 1);
    let request = LayoutRequest::matrix(explicitly_listed).with_scope(scope);
    let result = layout(&graph, &request).unwrap();
    assert_eq!(result.nodes.len(), 3);
    assert_inside(
        result
            .matrix
            .as_ref()
            .unwrap()
            .cell(0, 1)
            .unwrap()
            .content_rect,
        rect(&result, expanded),
    );
}

#[test]
fn invalid_options_and_dense_allocation_limits_report_consistent_errors() {
    let mut graph: Graph = Graph::new();
    let node = graph.add_node(card(40., 30.));
    let options = MatrixOptions::default();
    let mut scratch = LayoutScratch::default();
    for bad in [
        options.clone().with_item_gap(f32::NAN),
        options.clone().with_row_gap(-1.0),
        options.clone().with_col_gap(f32::INFINITY),
        options.clone().with_header_gap(-1.0),
        options.clone().with_row_header_width(f32::NAN),
        options.clone().with_col_header_height(-1.0),
        options
            .clone()
            .with_cell_padding(GroupPadding::new(0., 0., -1., 0.)),
        options
            .clone()
            .with_cell_padding(GroupPadding::all(f32::INFINITY)),
        options
            .clone()
            .with_cell_packing(MatrixCellPacking::WrapGrid { columns: 0 }),
        options
            .clone()
            .with_min_cell_size(CanvasSize::new(0., 160.)),
        options.clone().with_item(node, usize::MAX, 0),
        options.clone().with_rows(500).with_cols(500),
        options.clone().with_rows(usize::MAX).with_cols(2),
    ] {
        let request = LayoutRequest::matrix(bad.clone());
        let result = layout_with_scratch(&graph, &request, &mut scratch);
        assert!(
            matches!(result, Err(LayoutError::InvalidOptions(_))),
            "{bad:?}: {result:?}"
        );
        assert_eq!(
            compute_matrix_geometry(&graph, &request, &bad).unwrap_err(),
            result.unwrap_err()
        );
    }
    for large in [
        options.clone().with_item(node, 1_000_000, 0),
        options.clone().with_rows(40).with_cols(40),
    ] {
        let request = LayoutRequest::matrix(large.clone()).with_budget(LayoutBudget::steps(200));
        assert_eq!(
            layout(&graph, &request),
            Err(LayoutError::WorkBudgetExceeded)
        );
        assert_eq!(
            compute_matrix_geometry(&graph, &request, &large),
            Err(LayoutError::WorkBudgetExceeded)
        );
    }
    let request = LayoutRequest::matrix(options.clone()).with_constraints(
        LayoutConstraints::default().with_margin(CanvasSize::new(10., f32::INFINITY)),
    );
    assert!(matches!(
        layout(&graph, &request),
        Err(LayoutError::InvalidOptions(_))
    ));
    assert!(layout_with_scratch(&graph, &LayoutRequest::matrix(options), &mut scratch).is_ok());
}

#[test]
fn projection_rejects_lost_track_or_card_clearance() {
    let mut graph: Graph = Graph::new();
    for _ in 0..2 {
        graph.add_node(card(100., 48.).with_origin((0.5, 0.5)));
    }
    let options = MatrixOptions::default()
        .with_cols(2)
        .with_row_gap(0.)
        .with_col_gap(2.);
    let request = LayoutRequest::matrix(options.clone());
    assert!(layout(&graph, &request).is_ok());
    for margin in [
        CanvasSize::new(134_217_728., 32.),
        CanvasSize::new(32., 134_217_728.),
    ] {
        let request = request
            .clone()
            .with_constraints(LayoutConstraints::default().with_margin(margin));
        assert_eq!(layout(&graph, &request), Err(LayoutError::InvalidBounds));
        assert_eq!(
            compute_matrix_geometry(&graph, &request, &options),
            Err(LayoutError::InvalidBounds)
        );
    }
}

#[test]
fn to_view_positions_projects_non_destructively_and_carries_collapsed_members() {
    let mut graph: Graph = Graph::new();
    let mut pinned_node = card(120., 60.);
    pinned_node.pos = CanvasPoint::new(15., 25.);
    let pinned = graph.add_node(pinned_node);
    let frame = graph.add_node(Node::container_frame(
        "frame",
        CanvasRect::new(CanvasPoint::new(100., 120.), CanvasSize::new(260., 180.)),
        (),
    ));
    let mut member_node = card(90., 50.).with_container(frame);
    member_node.pos = CanvasPoint::new(130., 160.);
    let member = graph.add_node(member_node);
    let store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    assert!(view.set_view_container_collapsed(&store, frame, Some(true)));

    let options = MatrixOptions::quadrant()
        .with_item(pinned, 0, 0)
        .with_item(frame, 1, 1);
    let request = LayoutRequest::matrix(options)
        .with_geometry(LayoutGeometry::from_view(&store, &view))
        .with_constraints(LayoutConstraints::default().with_anchor_node(pinned));
    let result = layout(&store, &request).unwrap();
    let positions = result.to_view_positions(&store);
    assert_eq!(positions.get(&pinned), Some(&CanvasPoint::new(15., 25.)));
    let frame_pos = positions[&frame];
    let delta = frame_pos - CanvasPoint::new(100., 120.);
    assert_ne!(delta, CanvasPoint::default());
    assert_eq!(
        positions.get(&member),
        Some(&(CanvasPoint::new(130., 160.) + delta))
    );
    // Applying the projected map to a CanvasEngine view leaves the stored graph untouched.
    let mut engine = jellyflow::CanvasEngine::default();
    engine.sync(&store);
    assert!(engine.set_view_layout_overrides(pinned, positions.into_iter().collect(), false));
    assert_eq!(engine.view().view_resting_pos(frame), Some(frame_pos));
    assert_eq!(
        store.graph().nodes[&frame].pos,
        CanvasPoint::new(100., 120.)
    );
}
