use jellyflow::{
    CanvasPoint, CanvasSize, EdgeEndpointPosition, EdgeId, HandlePosition, NodeId, PortId,
};
use jellyflow_layout::{
    AlignmentAxis, ContainerFitMode, ContainerFitOptions, GroupPadding, LayoutAlgorithm,
    LayoutBudget, LayoutConstraints, LayoutGeometry, LayoutRequest, LayoutScope, MatrixCellPacking,
    MatrixCellSpec, MatrixOptions, TimelineAxis, TimelineItemSpec, TimelineOptions,
    TimelinePosition, TimelineScale, TreeMode,
};
use serde::{Serialize, de::DeserializeOwned};

fn round_trip<Value: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(value: &Value) {
    let encoded = serde_json::to_string(value).unwrap();
    let decoded: Value = serde_json::from_str(&encoded).unwrap();
    assert_eq!(&decoded, value);
    assert_eq!(
        serde_json::to_value(&decoded).unwrap(),
        serde_json::to_value(value).unwrap()
    );
}

#[test]
fn sparse_label_slots_round_trip_as_nested_json_objects() {
    let edge = EdgeId::from_u64(12);
    let legacy = CanvasSize::new(90., 30.);
    let geometry = LayoutGeometry::default().with_edge_label_sizes([(edge, legacy)]);
    assert!(
        serde_json::to_value(&geometry)
            .unwrap()
            .get("edge_label_slot_sizes")
            .is_none()
    );
    assert_eq!(geometry.resolved_edge_label_size(edge), Some(legacy));
    let slot = CanvasSize::new(45., 18.);
    let geometry = geometry.with_edge_label_slot_size(edge, 12, slot);
    assert_eq!(geometry.resolved_edge_label_size(edge), Some(slot));
    let geometry = geometry.with_edge_label_slot_size(edge, 0, CanvasSize::new(54., 12.));
    round_trip(&geometry);
    let json = serde_json::to_value(&geometry).unwrap();
    assert_eq!(
        json["edge_label_slot_sizes"][edge.to_string()]["12"]["width"],
        45.
    );
    assert_eq!(
        geometry.resolved_edge_label_size(edge),
        Some(CanvasSize::new(54., 30.))
    );
}

#[test]
fn frozen_layout_requests_keep_defaults_scope_constraints_and_geometry() {
    let minimal: LayoutRequest = serde_json::from_str(
        r#"{"algorithm":{"tree":{"mode":"bilateral"}},"legacy_layout_hint":true}"#,
    )
    .unwrap();
    assert_eq!(minimal, LayoutRequest::tree(TreeMode::Bilateral));
    round_trip(&minimal);
    let fixture = r#"{
        "algorithm": {"matrix": {"rows": 2, "cols": 3}},
        "scope": {"nodes": ["00000000-0000-0000-0000-000000000001"]},
        "constraints": {
            "pinned_nodes": ["00000000-0000-0000-0000-000000000001"],
            "anchor_node": "00000000-0000-0000-0000-000000000002",
            "container_fit": {"mode": "expand_only"}
        },
        "geometry": {
            "node_sizes": {"00000000-0000-0000-0000-000000000001": {"width": 80.0, "height": 40.0}},
            "port_anchors": {"00000000-0000-0000-0000-000000000004": {"point": {"x": 80.0, "y": 20.0}, "position": "right"}},
            "port_ratios": {"00000000-0000-0000-0000-000000000004": 0.5},
            "visible_nodes": ["00000000-0000-0000-0000-000000000001"],
            "collapsed_containers": {"00000000-0000-0000-0000-000000000001": {"width": 80.0, "height": 28.0}},
            "endpoint_proxies": {"00000000-0000-0000-0000-000000000002": "00000000-0000-0000-0000-000000000001"}
        },
        "budget": {"max_work_steps": 1234},
        "compute_edge_routes": false
    }"#;
    let request: LayoutRequest = serde_json::from_str(fixture).unwrap();
    let first = NodeId::from_u64(1);
    let second = NodeId::from_u64(2);
    let port = PortId::from_u64(4);
    let geometry = LayoutGeometry::default()
        .with_node_sizes([(first, CanvasSize::new(80., 40.))].into())
        .with_port_anchors([(
            port,
            EdgeEndpointPosition {
                point: CanvasPoint::new(80., 20.),
                position: HandlePosition::Right,
            },
        )])
        .with_port_ratios([(port, 0.5)])
        .with_visible_nodes([first])
        .with_collapsed_containers([(first, CanvasSize::new(80., 28.))])
        .with_endpoint_proxies([(second, first)]);
    let expected = LayoutRequest::matrix(MatrixOptions::default().with_rows(2).with_cols(3))
        .with_scope(LayoutScope::nodes([first]))
        .with_geometry(geometry)
        .with_constraints(
            LayoutConstraints::default()
                .with_pinned_nodes([first])
                .with_anchor_node(second)
                .with_container_fit(ContainerFitOptions::new(
                    ContainerFitMode::ExpandOnly,
                    GroupPadding::default(),
                )),
        )
        .with_budget(LayoutBudget::steps(1234))
        .with_edge_routes(false);
    assert_eq!(request, expected);
    assert!(matches!(request.algorithm, LayoutAlgorithm::Matrix(_)));
    round_trip(&request);
    let branches: LayoutScope =
        serde_json::from_str(r#"{"branches":["00000000-0000-0000-0000-000000000001"]}"#).unwrap();
    assert_eq!(branches, LayoutScope::Branches(vec![first]));
    round_trip(&branches);
}

#[test]
fn frozen_matrix_options_keep_assignments_packing_and_missing_defaults() {
    let fixture = r#"{
        "rows": 2, "cols": 3,
        "items": {"00000000-0000-0000-0000-000000000001": {"row":1,"col":2}},
        "cell_packing": {"wrap_grid": {"columns": 2}},
        "uniform_cols": true, "legacy_padding": 8
    }"#;
    let options: MatrixOptions = serde_json::from_str(fixture).unwrap();
    let expected = MatrixOptions::default()
        .with_rows(2)
        .with_cols(3)
        .with_items([(NodeId::from_u64(1), MatrixCellSpec::new(1, 2))])
        .with_cell_packing(MatrixCellPacking::WrapGrid { columns: 2 })
        .with_uniform_cols(true);
    assert_eq!(options, expected);
    round_trip(&options);
    for (fixture, packing) in [
        (r#""vertical_stack""#, MatrixCellPacking::VerticalStack),
        (r#""horizontal_stack""#, MatrixCellPacking::HorizontalStack),
    ] {
        assert_eq!(
            serde_json::from_str::<MatrixCellPacking>(fixture).unwrap(),
            packing
        );
        assert_eq!(serde_json::to_string(&packing).unwrap(), fixture);
    }
}

#[test]
fn frozen_timeline_options_default_new_lane_bindings_and_tie_breaks() {
    let fixture = r#"{
        "axis": "vertical",
        "scale": {"linear": {"pixels_per_unit": 2.0, "min_step_px": 1.0, "max_gap_px": null}},
        "lane_count": 3,
        "items": [
            {"node":"00000000-0000-0000-0000-000000000001","lane":0,"position":{"point":12.5}},
            {"node":"00000000-0000-0000-0000-000000000002","lane":1,"position":{"span":{"start":12.5,"end":18.0}}},
            {"node":"00000000-0000-0000-0000-000000000003","lane":2,"position":{"undated":{"relative_order":-2}},"tie_break":7}
        ], "legacy_track_hint": false
    }"#;
    let options: TimelineOptions = serde_json::from_str(fixture).unwrap();
    let expected = TimelineOptions::default()
        .with_axis(TimelineAxis::Vertical)
        .with_scale(TimelineScale::Linear {
            pixels_per_unit: 2.,
            min_step_px: 1.,
            max_gap_px: None,
        })
        .with_lane_count(3)
        .with_items([
            TimelineItemSpec::new(NodeId::from_u64(1), 0, TimelinePosition::Point(12.5)),
            TimelineItemSpec::new(
                NodeId::from_u64(2),
                1,
                TimelinePosition::Span {
                    start: 12.5,
                    end: 18.,
                },
            ),
            TimelineItemSpec::new(
                NodeId::from_u64(3),
                2,
                TimelinePosition::Undated { relative_order: -2 },
            )
            .with_tie_break(7),
        ]);
    assert_eq!(options, expected);
    assert!(options.lanes.is_empty());
    round_trip(&options);
    let bound: TimelineOptions = serde_json::from_str(
        r#"{"lanes":[{}, {"container":"00000000-0000-0000-0000-000000000004"}]}"#,
    )
    .unwrap();
    assert_eq!(bound.lanes[0].container, None);
    assert_eq!(bound.lanes[1].container, Some(NodeId::from_u64(4)));
    round_trip(&bound);
}

#[test]
fn frozen_container_fit_options_keep_constraints_and_default_new_fields() {
    let fixture = r#"{
        "mode": "expand_only",
        "padding": {"top": 8.0, "right": 12.0, "bottom": 10.0, "left": 5.0},
        "pinned_containers": ["00000000-0000-0000-0000-000000000001"],
        "legacy_minimum_size": null
    }"#;
    let options: ContainerFitOptions = serde_json::from_str(fixture).unwrap();
    assert_eq!(
        options,
        ContainerFitOptions::new(
            ContainerFitMode::ExpandOnly,
            GroupPadding::new(8., 12., 10., 5.)
        )
        .with_pinned_containers([NodeId::from_u64(1)])
    );
    assert_eq!(options.anchor_node, None);
    round_trip(&options);
    let anchored: ContainerFitOptions =
        serde_json::from_str(r#"{"anchor_node":"00000000-0000-0000-0000-000000000002"}"#).unwrap();
    assert_eq!(
        anchored,
        ContainerFitOptions::default().with_anchor_node(NodeId::from_u64(2))
    );
    round_trip(&anchored);
}

#[test]
fn frozen_alignment_axes_keep_their_wire_names() {
    for (fixture, axis) in [
        (r#""horizontal""#, AlignmentAxis::Horizontal),
        (r#""vertical""#, AlignmentAxis::Vertical),
    ] {
        assert_eq!(
            serde_json::from_str::<AlignmentAxis>(fixture).unwrap(),
            axis
        );
        assert_eq!(serde_json::to_string(&axis).unwrap(), fixture);
        round_trip(&axis);
    }
}
