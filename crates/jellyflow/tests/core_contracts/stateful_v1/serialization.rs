use jellyflow::{
    AxisSize, BranchSide, CanvasPoint, CanvasRect, CanvasSize, ChangeBatch, EdgeAnchor,
    EdgeEndpoint, EdgeId, EdgeKind, EdgeRoute, FloatingStrategy, GraphChange, GraphId,
    HandlePosition, NodeExtent, NodeId, NodeSizing, PortId,
};

use super::support::json_roundtrip;

#[test]
fn serde_roundtrips_v1_geometry_and_graph_changes() {
    let a = NodeId::from_u64(1);
    let b = NodeId::from_u64(2);
    let edge = EdgeId::from_u64(3);
    let pos = CanvasPoint::new(-40.0, 32.0);
    let rect = CanvasRect::new(pos, CanvasSize::new(240.0, 160.0));
    let sizing = NodeSizing {
        fallback: None,
        width: AxisSize::fixed(170.0),
        height: AxisSize::range(Some(30.0), Some(160.0)),
    };
    let extents = [
        NodeExtent::Unbounded,
        NodeExtent::Container,
        NodeExtent::Rect(rect),
    ];
    let sizes = [NodeSizing::auto(), sizing, NodeSizing::fixed_height(60.0)];
    let anchors = [
        EdgeAnchor::port(PortId::from_u64(4)),
        EdgeAnchor::side_at(HandlePosition::Bottom, 0.25),
        EdgeAnchor::floating(FloatingStrategy::NearestSide),
        EdgeAnchor::floating(FloatingStrategy::RectIntersection),
        EdgeAnchor::floating(FloatingStrategy::HorizontalAuto),
        EdgeAnchor::floating(FloatingStrategy::VerticalAuto),
    ];
    assert_eq!(json_roundtrip(&extents), extents);
    assert_eq!(json_roundtrip(&sizes), sizes);
    assert_eq!(json_roundtrip(&anchors), anchors);
    let changes = vec![
        GraphChange::MoveNodes(vec![(a, pos)]),
        GraphChange::ResizeNode { node: a, sizing },
        GraphChange::ReparentBranch {
            node: a,
            parent: Some(b),
            sibling_order: i64::MIN,
            side: Some(BranchSide::Left),
        },
        GraphChange::ReorderSiblings {
            parent: None,
            ordered_nodes: vec![a, b],
        },
        GraphChange::SetContainer {
            node: a,
            container: Some(b),
        },
        GraphChange::SetContainer {
            node: a,
            container: None,
        },
        GraphChange::SetCollapsed {
            node: b,
            collapsed: true,
        },
        GraphChange::Connect {
            source: a,
            source_anchor: anchors[0],
            target: b,
            target_anchor: anchors[1],
            kind: EdgeKind::Reference,
        },
        GraphChange::Reconnect {
            edge,
            endpoint: EdgeEndpoint::Target,
            node: a,
            anchor: anchors[4],
        },
        GraphChange::Disconnect(edge),
        GraphChange::SetEdgeRoute {
            edge,
            route: EdgeRoute::polyline(),
            waypoints: Some(vec![pos]),
        },
        GraphChange::Delete {
            nodes: vec![a],
            edges: vec![edge],
        },
    ];
    assert_eq!(json_roundtrip(&changes), changes);
    let batch = ChangeBatch::new(changes)
        .with_source_id(GraphId::from_u64(10))
        .with_expected_topology_rev(u64::MAX)
        .with_expected_geometry_rev(42);
    assert_eq!(json_roundtrip(&batch), batch);
}
