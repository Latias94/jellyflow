use jellyflow::{
    BranchAttachment, BranchLayoutMode, CanvasPoint, CanvasProfile, CanvasSize, EdgeRoute,
    FloatingStrategy, Graph, Node, NodeId, StructuralConnectorMode,
};
use jellyflow_layout::{
    LayoutAlgorithm, LayoutBudget, LayoutDirection, LayoutGeometry, LayoutRequest, LayoutScope,
    LayoutScratch, RadialOptions, layout,
};
use jellyflow_mindmap::{
    BlankDragBehavior, MindmapCommand, MindmapLayout, MindmapPolicy, MindmapRadialOptions,
    MindmapSkeleton, MindmapTheme, NodeShape, ReflowPolicy, ThemeColor, plan_mindmap_command,
};
use serde_json::json;

#[test]
fn legacy_policy_has_one_source_of_radial_spacing() {
    // v0.14 hosts could serialize the public policy fields. Its Radial variant
    // used the layout crate's wire format, including the three shadowed gaps.
    let policy: MindmapPolicy =
        serde_json::from_str(include_str!("fixtures/v0_14_policy.json")).unwrap();
    assert_eq!(policy.budget, LayoutBudget::default());
    assert_eq!(policy.reflow, ReflowPolicy::KeepEditedNode);
    assert_eq!(policy.blank_drag, BlankDragBehavior::DetachZone);
    assert!(policy.balance_on_first_attach);
    assert_eq!(policy.default_card_size, CanvasSize::new(168., 92.));
    let mut profile = CanvasProfile::mindmap();
    policy.sync_profile(&mut profile);
    assert_eq!(profile.drop.orientation, BranchLayoutMode::Radial);

    let wire = serde_json::to_value(&policy).unwrap();
    assert_eq!(
        wire["spacing"],
        json!({ "nodesep": 57., "ranksep": 121., "edgesep": 285. })
    );
    assert_eq!(
        wire["layout"]["Radial"],
        json!({
            "direction": "top_to_bottom", "source": "branch_hierarchy",
            "margin": { "width": 29., "height": 37. }, "include_containers": false,
        })
    );
    assert_eq!(
        serde_json::from_value::<MindmapPolicy>(wire).unwrap(),
        policy
    );
    assert_eq!(
        serde_json::from_value::<MindmapLayout>(json!({ "Radial": {} })).unwrap(),
        MindmapLayout::Radial(MindmapRadialOptions::default()),
    );

    let mut graph: Graph = Graph::new();
    let card = |id| Node::new("topic", CanvasPoint::default(), ()).with_id(NodeId::from_u64(id));
    let root = graph.add_node(card(1));
    graph.add_node(card(2).with_branch_parent(root, 0));
    graph.add_node(card(3).with_branch_parent(root, 1));
    let other = graph.add_node(card(4));
    graph.add_node(card(5).with_branch_parent(other, 0));
    let mut expected = RadialOptions::default().with_direction(LayoutDirection::TopToBottom);
    expected.margin = CanvasSize::new(29., 37.);
    expected.node_gap = 57.;
    expected.rank_gap = 121.;
    expected.component_gap = 285.;
    let geometry = LayoutGeometry::default().with_default_node_size(CanvasSize::new(168., 92.));
    let request = LayoutRequest::new(LayoutAlgorithm::Radial(expected))
        .with_scope(LayoutScope::Branches(vec![root, other]))
        .with_geometry(geometry.clone())
        .with_edge_routes(false);
    let expected = layout(&graph, &request)
        .unwrap()
        .try_to_view_positions(&graph)
        .unwrap();
    let plan = plan_mindmap_command(
        &graph,
        &policy,
        &geometry,
        &mut LayoutScratch::default(),
        &MindmapCommand::TidyAllForest {
            clear_manual_offsets: false,
            rebalance_wings: false,
        },
    )
    .unwrap();
    assert_eq!(plan.preview_positions, expected.into_iter().collect());
}

#[test]
fn v0_14_radial_skeleton_keeps_connector_and_level_rules() {
    let skeleton: MindmapSkeleton =
        serde_json::from_str(include_str!("fixtures/v0_14_skeleton.json")).unwrap();
    assert_eq!(skeleton, MindmapSkeleton::radial_bloom());
    let theme = MindmapTheme::compose(skeleton, Default::default());
    assert_eq!(
        theme.structural_connector_mode(),
        StructuralConnectorMode::derived_with_attachment(
            EdgeRoute::MindmapBranch {
                curvature: 0.35,
                underline: false
            },
            BranchAttachment::Floating(FloatingStrategy::RectIntersection),
        )
    );
    assert_eq!(
        theme.resolve_node_style(1, Some(0)).shape,
        NodeShape::RoundedRect { radius_px: 14. }
    );
    assert_eq!(
        theme.resolve_node_style(40, Some(0)).shape,
        NodeShape::Borderless
    );
}

#[test]
fn v0_14_theme_still_resolves_palette_and_taper() {
    let theme: MindmapTheme =
        serde_json::from_str(include_str!("fixtures/v0_14_theme.json")).unwrap();
    assert_eq!(theme, MindmapTheme::radial_bloom_dark());
    assert!(theme.palette.surface.dark);
    assert_eq!(
        theme.resolve_node_style(0, None).fill,
        ThemeColor::from_hex(0xb8ceff)
    );
    let stroke = theme.resolve_edge_style(2, 7);
    assert_eq!(stroke.start_color, ThemeColor::from_hex(0x67d4b3));
    assert_eq!(stroke.start_width_px, 3.75);
    assert!(stroke.is_tapered);
}

#[test]
fn historical_edge_gradient_and_theme_bridge_round_trip() {
    use jellyflow_mindmap::{ResolvedEdgeTheme, ThemeGridKind};
    let old = json!({"start_color":ThemeColor::rgb(1,2,3),"end_color":ThemeColor::rgb(8,9,10),"start_width_px":5.,"end_width_px":2.,"is_tapered":true});
    let edge: ResolvedEdgeTheme = serde_json::from_value(old).unwrap();
    assert_eq!(
        edge.to_edge_style().target_color,
        Some(ThemeColor::rgb(8, 9, 10))
    );
    assert_eq!(
        serde_json::from_value::<ResolvedEdgeTheme>(serde_json::to_value(edge).unwrap()).unwrap(),
        edge
    );
    let mut theme = MindmapTheme::radial_bloom_dark();
    theme.palette.surface.grid_kind = ThemeGridKind::Cross;
    assert!(matches!(
        theme.to_canvas_background().pattern,
        jellyflow::BackgroundPattern::Cross { .. }
    ));
    assert_eq!(
        theme.to_canvas_palette().surface.background,
        theme.palette.surface.background
    );
    assert_eq!(
        theme.resolve_edge_style(2, 1).to_edge_style().target_color,
        None
    );
}
