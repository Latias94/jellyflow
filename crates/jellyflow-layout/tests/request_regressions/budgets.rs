use super::*;
use jellyflow_layout::{
    LayoutBudget, MatrixOptions, TimelineItemSpec, TimelineOptions, TimelinePosition,
};

#[test]
fn timeline_sort_search_and_lane_heaps_consume_the_shared_budget() {
    let mut graph: Graph = Graph::new();
    let items: Vec<_> = (0..256)
        .map(|index| {
            let node = graph.add_node(card(0., 0.).with_id(NodeId::from_u64(index + 1)));
            TimelineItemSpec::new(
                node,
                index as usize % 4,
                TimelinePosition::Span {
                    start: index as f64,
                    end: index as f64 + 64.,
                },
            )
        })
        .collect();
    let request = LayoutRequest::timeline(TimelineOptions::default().with_items(items))
        .with_edge_routes(false);
    for steps in [0, 512, 2048, 4096] {
        assert_eq!(
            layout(
                &graph,
                &request.clone().with_budget(LayoutBudget::steps(steps))
            ),
            Err(LayoutError::BudgetExceeded)
        );
    }
    let generous = request.clone().with_budget(LayoutBudget::steps(100_000));
    assert_eq!(
        layout(&graph, &generous).unwrap(),
        layout(&graph, &request).unwrap()
    );
    assert_eq!(
        layout(&graph, &generous).unwrap(),
        layout(&graph, &generous).unwrap()
    );
}

#[test]
fn container_fit_snapshot_generation_uses_the_remaining_budget() {
    let mut graph: Graph = Graph::new();
    let node = graph.add_node(card(0., 0.).with_id(NodeId::from_u64(1)));
    let geometry = LayoutGeometry::default().with_node_sizes(
        (1..=512)
            .map(|id| (NodeId::from_u64(id), CanvasSize::new(40., 30.)))
            .collect(),
    );
    let request = LayoutRequest::tree(TreeMode::Right)
        .with_scope(LayoutScope::nodes([node]))
        .with_geometry(geometry)
        .with_edge_routes(false)
        .with_budget(LayoutBudget::steps(256));
    assert!(layout(&graph, &request).is_ok());
    let fitted = request.with_constraints(
        LayoutConstraints::default().with_container_fit(ContainerFitOptions::default()),
    );
    assert_eq!(layout(&graph, &fitted), Err(LayoutError::BudgetExceeded));
    assert!(layout(&graph, &fitted.with_budget(LayoutBudget::steps(4096))).is_ok());
}

#[test]
fn dense_timeline_and_matrix_output_cannot_escape_postprocessing_budget() {
    let graph: Graph = Graph::new();
    for (request, steps) in [
        (
            LayoutRequest::timeline(TimelineOptions::default().with_lane_count(1024)),
            1024,
        ),
        (
            LayoutRequest::matrix(MatrixOptions::default().with_rows(16).with_cols(16)),
            288,
        ),
    ] {
        assert_eq!(
            layout(
                &graph,
                &request.clone().with_budget(LayoutBudget::steps(steps))
            ),
            Err(LayoutError::BudgetExceeded)
        );
        let generous = request.clone().with_budget(LayoutBudget::steps(20_000));
        assert_eq!(
            layout(&graph, &generous).unwrap(),
            layout(&graph, &request).unwrap()
        );
    }
}
