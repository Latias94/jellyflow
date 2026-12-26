use jellyflow::*;

fn branch_profile() -> CanvasProfile {
    let mut profile =
        CanvasProfile::mindmap().with_derived_structural_connectors(EdgeRoute::organic_trunk());
    profile.connection.node_connect_anchor_mode =
        NodeConnectAnchorMode::Floating(FloatingStrategy::HorizontalAuto);
    profile.scene.side_anchor_fan_out =
        SideAnchorFanOutPolicy::balanced().with_max_span_ratio(0.45);
    profile.scene.summary_bracket_shape = SummaryBracketShape::SquareBracket;
    profile
}

fn card(x: f32, y: f32) -> Node {
    Node::new("topic", CanvasPoint::new(x, y), ()).with_fixed_size(CanvasSize::new(100., 60.))
}

#[test]
fn best_practices_v020_fan_out_and_shared_stem() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(card(100., 180.));
    let anchor = EdgeAnchor::Floating(FloatingStrategy::HorizontalAuto);
    let edges = [60, 300].map(|y| {
        let child = graph.add_node(card(450., y as f32).with_branch_parent(root, y));
        graph.add_edge(
            Edge::with_anchors(root, anchor, child, anchor, ())
                .with_kind(EdgeKind::Reference)
                .with_route(EdgeRoute::Straight),
        )
    });
    let mut engine = CanvasEngine::new(branch_profile());
    let mount = engine.begin_frame(&graph, ViewSize::new(900., 600.));
    let frame = engine.finish_frame(&graph, mount, []);
    let [upper, lower] = edges.map(|id| {
        engine
            .view()
            .edge_route(id)
            .unwrap()
            .endpoints
            .source
            .point
            .y
    });
    assert!(upper < lower && lower - upper <= 60. * 0.45);
    let plan = &frame.edge_plan;
    assert_eq!(plan.shared_trunks.len(), 1);
    let trunk = &plan.shared_trunks[0];
    assert_eq!(trunk.member_count, 2);
    assert_eq!(plan.trunk_commands(trunk).unwrap().len(), 2);
    assert!(plan.trunk_crossing_gaps(trunk).is_empty());
}

fn place_toolbar(
    frame: &FramePlan,
    hits: &mut FrameHits,
    scratch: &mut PlacementScratch,
    group: NodeId,
    header: ViewRect,
    anchor: ViewRect,
) -> Option<ViewRect> {
    hits.push_adornment_with_role(group, 0, header, AdornmentRole::GroupHeader);
    let outcome = frame.place_anchored_overlay(
        frame.effective_safe_view_rect()?,
        anchor,
        ViewSize::new(120., 32.),
        OverlayPlacementOptions::default(),
        hits,
        &[],
        scratch,
    );
    match outcome {
        OverlayPlacementOutcome::Floating(placed) => Some(placed.rect),
        OverlayPlacementOutcome::DockSuggested { .. } => None,
        _ => None,
    }
}

#[test]
fn best_practices_v020_header_avoidance_and_docking() {
    let mut graph: Graph = Graph::new();
    let node = graph.add_node(card(300., 240.));
    let mut engine = CanvasEngine::new(CanvasProfile::workflow());
    let mut scratch = PlacementScratch::default();
    let mount = engine.begin_frame(&graph, ViewSize::new(800., 600.));
    let frame = engine.finish_frame(&graph, mount, []);
    let anchor = frame.foreground_nodes[0].screen_rect();
    let mut hits = engine.take_frame_hits_scratch();
    let safe = frame.effective_safe_view_rect().unwrap();
    let size = ViewSize::new(120., 32.);
    let request = OverlayPlacementRequest::new(anchor, size, safe, &[]);
    let header = place_overlay_avoiding_obstacles(&request)
        .floating_rect()
        .unwrap();
    let moved = place_toolbar(&frame, &mut hits, &mut scratch, node, header, anchor).unwrap();
    assert!(!moved.intersects(header));
    let mut crowded = FrameHits::default();
    assert!(place_toolbar(&frame, &mut crowded, &mut scratch, node, safe, anchor).is_none());
    let obstacles = [OverlayObstacle::new(safe, OverlayObstacleKind::Hud)];
    let request = OverlayPlacementRequest::new(anchor, moved.size, safe, &obstacles);
    assert!(matches!(
        place_overlay_avoiding_obstacles(&request),
        OverlayPlacementOutcome::DockSuggested { .. }
    ));
}

#[test]
fn best_practices_v020_palette_overrides_and_svg() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(10., 10.));
    let b = graph.add_node(card(300., 120.));
    let anchor = EdgeAnchor::Floating(FloatingStrategy::HorizontalAuto);
    graph.add_edge(Edge::with_anchors(a, anchor, b, anchor, ()).with_kind(EdgeKind::Reference));
    let mut view = CanvasView::new();
    view.sync_graph(&graph);
    let palette = CanvasPalette::from_semantic(SemanticPalette::light());
    let options = SvgExportOptions::default()
        .with_edge_crossings(EdgeCrossingPolicy::subtle())
        .with_canvas_background(CanvasBackground::legacy_dots(28.));
    let resolve = |target: EdgeStyleTarget<'_>| {
        let color = match target {
            EdgeStyleTarget::Edge { item, role } => {
                assert_eq!(role, target.role());
                if item.proxied {
                    palette.edges.proxied
                } else {
                    palette.edges.reference
                }
            }
            _ => palette.edges.structural,
        };
        SvgEdgeStyle::from(
            EdgeInkStyle::new()
                .with_color(color)
                .with_label_knockout(3.),
        )
    };
    let callbacks = SvgExportCallbacks::new()
        .with_style_resolver(&resolve)
        .with_hull_style(&|_| ContainerHullOverride::Hide);
    let svg = export_svg_with(&graph, &view, &options, &callbacks);
    assert!(svg.contains("<pattern"));
    assert!(svg.contains(&palette.edges.reference.to_css_rgba()));

    let retained: EdgeInkStyle = EdgeInkStyle::new().with_label_knockout(3.);
    let disabled = EdgeInkStyle::new().without_label_knockout();
    let style = EdgeStyle::merge_over_retained(&retained, &disabled);
    assert_eq!(style.label_knockout, LabelKnockout::Disabled);
    let input = EdgeInkInput::new(EdgeKind::Reference, style, 1., 2.)
        .with_emphasis_mode(EdgeEmphasisMode::None);
    assert_eq!(input.emphasis_mode, EdgeEmphasisMode::None);
    let hull = ContainerHullStyle::default();
    assert_eq!(
        resolve_container_hull(Some(&hull), ContainerHullOverride::<Rgba8>::Hide),
        None
    );
}
