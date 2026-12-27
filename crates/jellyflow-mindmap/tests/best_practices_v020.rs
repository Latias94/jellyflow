use jellyflow::*;
use jellyflow_layout::{LayoutGeometry, LayoutScratch};
use jellyflow_mindmap::*;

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
    let indices = document_root_branch_indices(source);
    let palette = theme.to_canvas_palette();
    let options = SvgExportOptions::default()
        .with_label_knockout_scope(LabelKnockoutScope::AllIntersectingInk)
        .with_edge_crossings(EdgeCrossingPolicy::subtle())
        .with_canvas_background(theme.to_canvas_background());
    let resolve = |target: EdgeStyleTarget<'_>| {
        let mut ink = theme.to_edge_style_with_index(target, 2., |id| indices.get(&id).copied());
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
    let topic = |x, y| {
        Node::new("topic", CanvasPoint::new(x, y), ()).with_fixed_size(CanvasSize::new(100., 40.))
    };
    let root = graph.add_node(topic(40., 240.));
    let branches = [0, 1, 2]
        .map(|i| graph.add_node(topic(340., 60. + 180. * i as f32).with_branch_parent(root, i)));
    let nested = branches[1];
    graph.add_node(topic(640., 170.).with_branch_parent(nested, 0));
    graph.add_node(topic(640., 310.).with_branch_parent(nested, 1));
    let mut engine = CanvasEngine::new(profile);
    let mount = engine.begin_frame(&graph, ViewSize::new(900., 600.));
    let frame = engine.finish_frame(&graph, mount, []);
    let theme = MindmapTheme::organic_trunk_rainbow();
    let palette = theme.to_canvas_palette();
    assert_eq!(palette.surface.background, theme.palette.surface.background);
    let indices = document_root_branch_indices(&graph);
    let mut ink = EdgeInkPlan::<Rgba8>::new();
    let resolve = |target: EdgeStyleTarget<'_>| {
        theme.to_edge_style_with_index(target, 2., |id| indices.get(&id).copied())
    };
    ink.resolve_frame_into(
        &frame,
        &palette.edges,
        EdgeInkPlanOptions::default(),
        |c, alpha| c.with_alpha_f32(f32::from(c.a) / 255. * alpha),
        |c| c.a != 0,
        resolve,
    );
    let plan = &frame.edge_plan;
    let mut order = plan.draw_order();
    let svg = export_topics(&graph, engine.view(), &theme);
    let assert_color = |attr: &str, id: NodeId, color: Rgba8| {
        let tag = format!(r#"{attr}="{id}""#);
        let css = color.to_css_rgba();
        assert!(
            svg.split('>').any(|s| s.contains(&tag) && s.contains(&css)),
            "{tag} must use {css}"
        );
    };
    let colors = &theme.palette.branch_colors[..3];
    assert_eq!(colors.iter().collect::<FxHashSet<_>>().len(), 3);
    assert_eq!(plan.shared_trunks.len(), 2);
    for (i, trunk) in plan.shared_trunks.iter().enumerate() {
        assert_eq!(order.next(), Some(EdgePaintOrderItem::SharedTrunk(i)));
        let parent = trunk.group.parent;
        assert_eq!(trunk.is_root_trunk(), parent == root);
        assert_eq!(
            resolve(EdgeStyleTarget::from_trunk(trunk)).color,
            (parent == root).then_some(theme.palette.neutral_trunk)
        );
        let expected = if parent == root {
            theme.palette.neutral_trunk
        } else {
            assert_eq!(parent, nested);
            colors[1]
        };
        assert_eq!(ink.shared_trunk(i).unwrap().start_color, expected);
        assert_color("data-trunk", parent, expected);
    }
    for (i, child) in branches.into_iter().enumerate() {
        let node = frame
            .foreground_nodes
            .iter()
            .find(|n| n.id == child)
            .unwrap();
        assert_eq!(node.branch_depth, Some(1));
        assert_eq!(node.root_branch, Some(child));
        let slot = plan
            .resting_edges
            .iter()
            .position(|e| e.target == child)
            .unwrap();
        let target =
            EdgeStyleTarget::from_edge_item(&plan.resting_edges[slot], &frame.presentation);
        assert_eq!(
            resolve(target),
            theme.resolve_edge_style(1, i).to_edge_style()
        );
        assert_eq!(ink.resting_edge(slot).unwrap().start_color, colors[i]);
        assert_color("data-structural", child, colors[i]);
    }
}

#[test]
fn best_practices_detached_frame_survives_the_pane() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(Node::new("root", CanvasPoint::default(), ()));
    graph.add_node(Node::new("child", CanvasPoint::new(420., 80.), ()).with_branch_parent(root, 0));
    let mut engine = CanvasEngine::new(topic_tree().0);
    let mount = engine.begin_frame(&graph, ViewSize::new(900., 600.));
    let mut frame = engine.finish_frame(&graph, mount, []);
    let plan = &frame.edge_plan;
    let expected = plan
        .path(&plan.resting_edges[0], engine.view())
        .unwrap()
        .to_owned();
    let mut edges = plan.clone();
    assert!(!edges.detach(&CanvasView::new()));
    assert!(edges.detach(engine.view()));
    assert!(frame.detach(engine.view()));
    drop(engine);
    for plan in [&edges, &frame.edge_plan] {
        let path = plan.path_detached(&plan.resting_edges[0]).unwrap();
        assert_eq!(path.commands, expected.commands);
    }
}

#[test]
fn best_practices_bridge_halo_and_tapered_outlines() {
    let commands = [
        PathCommand::MoveTo(CanvasPoint::default()),
        PathCommand::LineTo(CanvasPoint::new(100., 0.)),
    ];
    let gaps = [EdgeCrossingGap::new(CanvasPoint::new(50., 0.), 0.5, 20.)];
    let viewport = ViewportTransform::default();
    let mut walk = StrokeWalkScratch::default();
    let mut bridge = Vec::new();
    assert!(build_bridge_path_into(
        &commands,
        viewport,
        &gaps,
        &mut walk,
        &mut bridge
    ));
    assert!(
        bridge
            .iter()
            .any(|cmd| matches!(cmd, PathCommand::CubicTo { .. }))
    );
    let outlines = tapered_stroke_outlines(&bridge, 6., 2.);
    let mut ribbon = RibbonScratch::default();
    let mut outline = Vec::new();
    let mut expected = outlines.iter();
    assert!(walk_tapered_stroke_outlines_into(
        &bridge,
        viewport,
        6.,
        2.,
        StrokeCap::Round,
        &mut walk,
        &mut ribbon,
        &mut outline,
        |points| assert_eq!(points, expected.next().unwrap()),
    ));
    assert!(expected.next().is_none());

    // Halo is a separate rendering of the original crossing.
    let mut cuts = [40.0..60.0];
    let (mut fades, mut stops) = (Vec::new(), Vec::new());
    prepare_crossing_fades_into(true, &mut cuts, &mut fades, &mut stops);
    assert_eq!(cuts[0], 44.5..55.5);
    assert_eq!(stops, [40., 44.5, 55.5, 60.]);
    assert_eq!(crossing_coverage(&fades, 50.), 0.);
}

#[test]
fn best_practices_unmeasured_card_and_underline() {
    let mut graph: Graph = Graph::new();
    let mut card = Node::new("card", CanvasPoint::new(10., 20.), ());
    let fallback = CanvasSize::new(160., 80.);
    card.sizing = NodeSizing::auto().with_fallback(fallback);
    let id = graph.add_node(card);
    let port = graph.add_port(Port::new(id, "out", PortDirection::Out).with_fallback_ratio(0.25));
    let mut engine = CanvasEngine::default();
    assert!(engine.set_default_node_size(&graph, CanvasSize::new(240., 100.)));
    let view = engine.view();
    let geometry = LayoutGeometry::from_view(&graph, view);
    let rect = geometry.node_rect(&graph, id).unwrap();
    assert_eq!(rect.size, fallback);
    assert_eq!(view.node_rect(&graph, id), Some(rect));
    assert_eq!(
        view.port_anchor(&graph, port).unwrap().point,
        CanvasPoint::new(170., 40.)
    );
    assert_eq!(
        graph.nodes[&id]
            .sizing
            .resolve_axes([None, Some(48.)], geometry.default_node_size),
        CanvasSize::new(160., 48.)
    );

    let theme = MindmapTheme::organic_underline_light();
    let style = theme.resolve_node_style(1, Some(1));
    let attachment = BranchAttachment::bottom_underline_ratio(1, 0.75).with_inset_px(3.);
    let viewport = ViewportTransform::new(CanvasPoint::default(), 2.).unwrap();
    let screen = ViewportMetrics::new(viewport, ViewSize::new(900., 600.), ViewInsets::default())
        .canvas_rect_to_view(rect)
        .unwrap();
    let fallback_line = |has_line| {
        theme.resolve_fallback_underline(&style, has_line, screen, viewport.zoom, Some(attachment))
    };
    let line: ResolvedUnderline = fallback_line(false).unwrap();
    assert_eq!(line.start.y, attachment.underline_y(rect) * viewport.zoom);
    assert_eq!(line.end.y, line.start.y);
    assert!(fallback_line(true).is_none());
}

#[test]
fn best_practices_touch_and_resting_fit() {
    let mut profile = CanvasProfile::mindmap().with_touch_defaults();
    let gestures: &mut GestureSettings = &mut profile.gestures;
    gestures.double_click_timeout_secs = 0.7;
    gestures.double_click_slop_px = 12.;
    let mut graph: Graph = Graph::new();
    graph.add_node(Node::new("topic", CanvasPoint::default(), ()));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::new(profile);
    let size = ViewSize::new(640., 480.);
    assert!(engine.fit_content_avoiding_panel_with_geometry(
        &store,
        size,
        None,
        24.,
        None,
        FitGeometry::Resting,
    ));
    let mut touch = TouchGestureTranslator::new();
    let mut send = |id, phase, x, time| {
        let events = touch.translate(TouchId(id), phase, ViewPoint::new(x, 240.), size, time);
        for event in events.iter().flatten().cloned() {
            engine.dispatch(&mut store, event, InputContext::default());
        }
        events
    };
    assert!(matches!(
        send(1, TouchPhase::Start, 300., 0.),
        [Some(CanvasInput::PointerDown(_)), None]
    ));
    assert!(matches!(send(2, TouchPhase::Start, 340., 0.1),
        [Some(CanvasInput::PointerCancel), Some(CanvasInput::Pinch(p))] if p.phase == GesturePhase::Start));
    assert!(matches!(send(2, TouchPhase::End, 340., 0.2),
        [Some(CanvasInput::Pinch(p)), None] if p.phase == GesturePhase::End));
    assert_eq!(send(1, TouchPhase::End, 300., 0.3), [None, None]);
}

#[test]
fn best_practices_preview_and_insert_topic() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(Node::new("root", CanvasPoint::default(), ()));
    let sibling =
        graph.add_node(Node::new("topic", CanvasPoint::default(), ()).with_branch_parent(root, 0));
    let mut store = GraphStore::new(graph);
    let policy = MindmapPolicy::default().with_layout(MindmapLayout::Right);
    let mut engine = CanvasEngine::new(CanvasProfile::mindmap());
    engine.set_default_node_size(&store, policy.default_card_size);
    engine.sync(&store);
    let mut scratch = LayoutScratch::default();
    let id = NodeId::new();
    let spec = PendingNodeSpec::new(id, CanvasSize::new(160., 72.)).with_fallback_from_hint();
    let preview = DropPreview::new(
        DropIntent::AsChild {
            parent: root,
            side: BranchSide::Auto,
        },
        Some(root),
        None,
    );
    let positions = plan_ghost_slot_with_spec(
        &store,
        engine.view(),
        &policy,
        &preview,
        &[],
        Some(&spec),
        &mut scratch,
    )
    .unwrap();
    assert!(!positions.contains_key(&id));
    let geometry = LayoutGeometry::from_view(&store, engine.view());
    let command = MindmapCommand::InsertChild {
        parent: root,
        new_node: spec,
        side: None,
    };
    let report = apply_mindmap_command_to_engine(
        &mut engine,
        &mut store,
        &policy,
        &geometry,
        &mut scratch,
        &command,
        |_| Node::new("topic", CanvasPoint::default(), ()),
        false,
    )
    .unwrap();
    assert!(matches!(report.apply_outcome, ApplyOutcome::Applied(_)));
    assert_eq!(report.effects.committed_receipts().count(), 1);
    assert_eq!(store.graph().nodes[&id].branch_parent, Some(root));
    assert_eq!(store.graph().nodes[&sibling].pos, positions[&sibling]);
    assert!(engine.is_spatially_synced_with(&store));
}

#[test]
fn best_practices_external_container_placement() {
    let mut graph: Graph = Graph::new();
    let rect = CanvasRect::new(CanvasPoint::default(), CanvasSize::new(400., 300.));
    let container = graph.add_node(Node::container_frame("frame", rect, ()));
    let store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    engine.sync(&store);
    let mut request = DropRequest::new(
        DropPreview::new(
            DropIntent::InsideContainer { container },
            Some(container),
            Some(rect),
        ),
        vec![],
        vec![],
        CanvasPoint::default(),
        CanvasPoint::default(),
        Some("topic".into()),
        ChangeBatch::default(),
    );
    request.drop_canvas_pos = Some(CanvasPoint::new(390., 290.));
    let supplied = CanvasPoint::new(60., 40.);
    let spec =
        PendingNodeSpec::new(NodeId::new(), CanvasSize::new(160., 80.)).with_fallback_from_hint();
    for (placement, expected) in [
        (
            ContainerDropPlacement::ClampToRelease,
            CanvasPoint::new(240., 220.),
        ),
        (ContainerDropPlacement::PreserveProvidedPosition, supplied),
    ] {
        let policy = MindmapPolicy::default().with_container_drop_placement(placement);
        let plan = try_plan_external_mindmap_drop_with_position(
            &store,
            engine.view(),
            &request,
            &policy,
            &mut LayoutScratch::default(),
            Some(spec.clone()),
            Some(supplied),
        )
        .unwrap()
        .unwrap();
        assert_eq!(plan.create_nodes[0].pos, expected);
    }
}
