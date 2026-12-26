use jellyflow::*;
use jellyflow_mindmap::{MindmapDensity, MindmapPolicy, MindmapTheme};

fn topic_tree() -> (CanvasProfile, MindmapPolicy) {
    let mut profile =
        CanvasProfile::mindmap().with_derived_structural_connectors(EdgeRoute::organic_trunk());
    profile.connection.node_connect_anchor_mode =
        NodeConnectAnchorMode::Floating(FloatingStrategy::HorizontalAuto);
    profile.scene.side_anchor_fan_out =
        SideAnchorFanOutPolicy::balanced().with_max_span_ratio(0.45);
    profile.scene.summary_bracket_shape = SummaryBracketShape::SquareBracket;
    let policy = MindmapPolicy::default().with_density(MindmapDensity::Comfortable);
    policy.sync_profile(&mut profile);
    (profile, policy)
}

fn export_topics(source: &Graph, view: &CanvasView, theme: &MindmapTheme) -> String {
    let palette = theme.to_canvas_palette();
    let options = SvgExportOptions::default()
        .with_edge_crossings(EdgeCrossingPolicy::subtle())
        .with_canvas_background(theme.to_canvas_background());
    let resolve = |target: EdgeStyleTarget<'_>| {
        let mut ink = theme.to_edge_style(target, 2.);
        if let EdgeStyleTarget::Edge { item, role } = target
            && item.proxied
            && role != EdgeVisualRole::Selected
        {
            ink = ink.with_color(palette.edges.proxied);
        }
        SvgEdgeStyle::from(ink)
    };
    let callbacks = SvgExportCallbacks::new()
        .with_style_resolver(&resolve)
        .with_hull_style(&|_| ContainerHullOverride::Inherit);
    export_svg_with(source, view, &options, &callbacks)
}

#[test]
fn best_practices_v020_density_and_theme() {
    let (profile, policy) = topic_tree();
    assert_eq!(policy.spacing.ranksep, 120.);
    assert_eq!(policy.root_rank_gap, Some(148.));
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(Node::new("root", CanvasPoint::new(60., 80.), ()));
    let child = graph
        .add_node(Node::new("child", CanvasPoint::new(420., 80.), ()).with_branch_parent(root, 0));
    let mut engine = CanvasEngine::new(profile);
    let mount = engine.begin_frame(&graph, ViewSize::new(900., 600.));
    let frame = engine.finish_frame(&graph, mount, []);
    let node = frame
        .foreground_nodes
        .iter()
        .find(|n| n.id == child)
        .unwrap();
    assert_eq!(node.branch_depth, Some(1));
    assert_eq!(node.root_branch, Some(child));
    let theme = MindmapTheme::balanced_rainbow_light();
    let palette = theme.to_canvas_palette();
    let item = &frame.edge_plan.resting_edges[0];
    let target = EdgeStyleTarget::from_edge_item(item, &frame.presentation);
    let style = theme.to_edge_style(target, 2.);
    assert_eq!(style, theme.resolve_edge_style(1, 0).to_edge_style());
    assert_eq!(palette.surface.background, theme.palette.surface.background);
    let svg = export_topics(&graph, engine.view(), &theme);
    assert!(svg.contains("<path"));
}
