use jellyflow::*;

const SIZE: ViewSize = ViewSize::new(800., 600.);
fn card(x: f32, y: f32) -> Node {
    Node::new("Card", CanvasPoint::new(x, y), ()).with_fixed_size(CanvasSize::new(100., 60.))
}
fn wire(a: NodeId, b: NodeId) -> Edge {
    Edge::with_anchors(
        a,
        EdgeAnchor::side(HandlePosition::Right),
        b,
        EdgeAnchor::side(HandlePosition::Left),
        (),
    )
    .with_route(EdgeRoute::organic_trunk())
}
fn frame(engine: &mut CanvasEngine, store: &GraphStore) -> FramePlan {
    let mount = engine.begin_frame(store, SIZE);
    engine.finish_frame(store, mount, [])
}
fn siblings() -> (GraphStore, [EdgeId; 2]) {
    let mut g: Graph = Graph::new();
    let root = g.add_node(card(30., 150.));
    let edges = [60., 240.].map(|y| {
        let child = g.add_node(card(440., y));
        g.add_edge(wire(root, child))
    });
    (GraphStore::new(g), edges)
}

#[test]
fn departing_leg_keeps_its_own_junction_after_sibling_restyles_the_stem() {
    let (mut store, [first, _]) = siblings();
    let mut profile = CanvasProfile::default();
    profile.motion.exit_ghost.enabled = true;
    let mut engine = CanvasEngine::new(profile);
    let live = frame(&mut engine, &store);
    let mut ink = EdgeInkPlan::new();
    let resolve = |plan: &mut EdgeInkPlan<u8>, f: &FramePlan, stem_width| {
        let mut calls = [0; 3];
        plan.resolve_frame_into(
            f,
            &EdgeInkPalette::new(0, 1),
            Default::default(),
            |c, _| c,
            |_| true,
            |target| match target {
                EdgeStyleTarget::SharedTrunk { .. } => {
                    calls[0] += 1;
                    EdgeStyle::new()
                        .with_taper(stem_width, stem_width)
                        .with_endpoint_backoff(52., 0.)
                }
                EdgeStyleTarget::Edge { .. } => {
                    calls[1] += 1;
                    EdgeStyle::new()
                        .with_taper(4., 2.)
                        .with_source_marker(EdgeMarkerKind::Circle)
                        .with_color(8)
                }
                EdgeStyleTarget::ExitingEdge { .. } => {
                    calls[2] += 1;
                    EdgeStyle::new()
                        .with_source_marker(EdgeMarkerKind::Diamond)
                        .with_endpoint_backoff(99., 0.)
                }
                _ => unreachable!(),
            },
        );
        assert_eq!(
            calls,
            [1, f.edge_plan.resting_edges.len(), f.exiting_edges.len()]
        );
    };
    resolve(&mut ink, &live, 12.);
    let slot = live
        .edge_plan
        .resting_edges
        .iter()
        .position(|e| e.authored_edge() == Some(first))
        .unwrap();
    let leg = *ink.resting_edge(slot).unwrap();
    assert_eq!(leg.width_px, 12.);
    assert!(leg.source_backoff_px > 0.);
    store.disconnect(first).unwrap();
    let mut fade = frame(&mut engine, &store);
    assert!(fade.exiting_trunks.is_empty());
    assert_eq!(fade.exiting_edges.len(), 1);
    for _ in 0..3 {
        resolve(&mut ink, &fade, 3.);
        let ghost = ink.exiting_edge(0).unwrap();
        assert!(ghost.shared_leg && ghost.tapered);
        assert_eq!(ghost.source_marker, EdgeMarkerKind::None);
        assert_eq!(ghost.source_backoff_px, leg.source_backoff_px);
        assert_eq!(
            (ghost.width_px, ghost.end_width_px),
            (leg.width_px, leg.end_width_px)
        );
        assert_eq!(ghost.start_color, 8);
        assert_eq!(ink.resting_edge(0).unwrap().width_px, 3.);
        assert!(ink.resting_edge(1).is_none());
        assert_eq!(ink.corridor_half_width_px(), 1.5);
        let input = ink.accumulator().exiting_edge_input(
            &fade.exiting_edges[0],
            EdgeStyle::new()
                .with_source_marker(EdgeMarkerKind::Circle)
                .with_endpoint_backoff(14., 0.),
            1.,
            2.,
        );
        assert_eq!(
            (input.style.source_marker, input.style.source_backoff_px),
            (None, 0.)
        );
        fade.exiting_edges[0].trunk_group = None;
        fade.exiting_edges[0].opacity *= 0.5;
    }
    let empty = FramePlan::default();
    ink.resolve_frame_into(
        &empty,
        &EdgeInkPalette::new(0, 1),
        Default::default(),
        |c, _| c,
        |_| true,
        |_| unreachable!(),
    );
    assert!(ink.exiting_edge(0).is_none() && ink.shared_trunk(0).is_none());
    assert_eq!(ink.corridor_half_width_px(), 0.);
    let input = ink.accumulator().exiting_edge_input(
        &fade.exiting_edges[0],
        EdgeStyle::new().with_source_marker(EdgeMarkerKind::Diamond),
        1.,
        2.,
    );
    assert_eq!(input.style.source_marker, Some(EdgeMarkerKind::Diamond));
}

#[test]
fn authored_ports_and_active_preview_are_resolved_once() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(50., 100.));
    let b = graph.add_node(card(300., 100.));
    let from = graph.add_port(Port::new(a, "from", PortDirection::Out));
    let to = graph.add_port(Port::new(b, "to", PortDirection::In));
    graph.add_edge(Edge::between_ports(a, from, b, to));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::new(CanvasProfile::workflow());
    let f = frame(&mut engine, &store);
    let target = EdgeStyleTarget::from_edge_item(&f.edge_plan.resting_edges[0], &f.presentation);
    assert_eq!(target.ports(&store), Some((Some(from), Some(to))));
    assert_eq!(
        target.ports(&GraphStore::new(Graph::<(), (), ()>::new())),
        None
    );
    let pointer = |x| {
        PointerSample::new(
            ViewPoint::new(x, 130.),
            PointerButton::Left,
            Default::default(),
            SIZE,
            1.,
            1,
        )
    };
    let mut fx = CanvasEffects::default();
    for input in [
        CanvasInput::PointerDown(pointer(150.)),
        CanvasInput::PointerMove(pointer(224.)),
    ] {
        engine.dispatch_into(&mut store, input, Default::default(), &mut fx);
    }
    let mut f = frame(&mut engine, &store);
    let mut ink = EdgeInkPlan::new();
    for active in [true, false] {
        let mut calls = 0;
        ink.resolve_frame_into(
            &f,
            &EdgeInkPalette::new(0, 1),
            Default::default(),
            |c, _| c,
            |_| true,
            |target| {
                if matches!(target, EdgeStyleTarget::ConnectionPreview { .. }) {
                    calls += 1;
                    assert_eq!(target.ports(&store), Some((Some(from), None)));
                    EdgeStyle::new().with_width(40.)
                } else {
                    EdgeStyle::new()
                }
            },
        );
        assert_eq!(calls, usize::from(active));
        assert_eq!(ink.connection_preview().is_some(), active);
        assert!(ink.corridor_half_width_px() < 20.);
        f.presentation.connection_preview.as_mut().unwrap().path = None;
    }
}

#[test]
fn svg_knockouts_follow_label_ownership() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(0., 100.));
    let b = g.add_node(card(500., 100.));
    let line = wire(a, b).with_route(EdgeRoute::Straight);
    let owner = g.add_edge(line.with_label("Owner").with_label_placement(
        EdgeLabelPlacement::canvas_point(CanvasPoint::new(300., 130.)),
    ));
    let other = g.add_edge(wire(a, b).with_route(EdgeRoute::Straight));
    let store = GraphStore::new(g);
    let mut view = CanvasView::new();
    view.set_parallel_edge_spacing(0.);
    view.sync_graph(&store);
    let options = SvgExportOptions::new();
    let all = export_svg(&store, &view, &options);
    let own = export_svg(
        &store,
        &view,
        &options.with_label_knockout_scope(LabelKnockoutScope::OwnEdge),
    );
    let mask = |edge| format!("jf-edge-{edge}-labels");
    assert!(all.contains(&mask(owner)) && all.contains(&mask(other)));
    assert!(own.contains(&mask(owner)) && !own.contains(&mask(other)));
}

#[test]
fn svg_trunk_css_and_endpoint_overrides_obey_resets() {
    let (store, _) = siblings();
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    let render = |backoff, custom: EdgeInkStyle| {
        export_svg_with(
            &store,
            &view,
            &SvgExportOptions::new().with_stroke_color("#789abc"),
            &SvgExportCallbacks::new().with_style_resolver(&|target| {
                if matches!(target, EdgeStyleTarget::SharedTrunk { .. }) {
                    SvgEdgeStyle::from(custom)
                } else {
                    SvgEdgeStyle::from(EdgeInkStyle::new().with_endpoint_backoff(backoff, 0.))
                        .with_stroke_css("#123456")
                        .with_dash_array("7 3")
                }
            }),
        )
    };
    let inherited = render(9., EdgeInkStyle::new());
    let trunk = inherited
        .lines()
        .find(|l| l.contains("data-trunk="))
        .unwrap();
    assert!(trunk.contains("#123456") && trunk.contains("7 3"));
    let reset = EdgeInkStyle::new()
        .reset(EdgeStyleField::Color)
        .reset(EdgeStyleField::Dash)
        .reset(EdgeStyleField::EndpointBackoff);
    let svg = render(9., reset);
    let trunk = svg.lines().find(|l| l.contains("data-trunk=")).unwrap();
    assert!(trunk.contains("#789abc") && !trunk.contains("dasharray"));
    for value in [0., 3.] {
        assert_eq!(
            render(9., EdgeInkStyle::new().with_endpoint_backoff(value, 0.)),
            render(value, EdgeInkStyle::new())
        );
    }
    assert_ne!(inherited, render(0., EdgeInkStyle::new()));
}

#[test]
fn summary_order_and_vignette_are_world_space_and_keep_the_prefix_composite() {
    let mut g: Graph = Graph::new();
    let root = g.add_node(card(30., 160.));
    let [a, b] = [60., 260.].map(|y| {
        g.add_node(
            card(330., y)
                .with_branch_parent(root, y as i64)
                .with_branch_side(BranchSide::Right),
        )
    });
    let summary =
        g.add_node(card(570., 160.).with_branch_summary(BranchSummary::new(root, [a, b])));
    let store = GraphStore::new(g);
    let mut engine = CanvasEngine::new(
        CanvasProfile::mindmap().with_derived_structural_connectors(EdgeRoute::fork_spine()),
    );
    let mut selection = Selection::default();
    selection.select_structural_branch(b, SelectionMode::Replace);
    engine.set_selection(&store, selection);
    let f = frame(&mut engine, &store);
    let mut ink = EdgeInkPlan::new();
    let mut calls = 0;
    ink.resolve_frame_into(
        &f,
        &EdgeInkPalette::new(0, 1),
        Default::default(),
        |c, _| c,
        |_| true,
        |t| {
            calls += 1;
            assert_eq!(t.ports(&store), None);
            if matches!(t, EdgeStyleTarget::SummaryBracket { .. }) {
                EdgeStyle::new().with_width(50.)
            } else {
                EdgeStyle::new()
            }
        },
    );
    assert_eq!(calls, 4);
    assert!(ink.summary_bracket(0).unwrap().width_px > 30.);
    assert!(ink.corridor_half_width_px() < 10.);
    let mut view = engine.view().clone();
    let background = CanvasBackground::default().with_vignette(BackgroundVignette::new(
        [28, 45, 92, 255],
        0.45,
        0.25,
    ));
    let opts = SvgExportOptions::new()
        .with_background(Some("white".into()))
        .with_padding(48.)
        .with_canvas_background(background);
    let callbacks = SvgExportCallbacks::new()
        .with_style_resolver(&|_| SvgEdgeStyle::new().with_opacity(0.6).with_stroke_width(4.));
    let svg = export_svg_with(&store, &view, &opts, &callbacks);
    let at = |s: &str| svg.find(s).unwrap();
    assert_eq!(
        svg.matches(r#"<linearGradient id="jf-vignette-"#).count(),
        4
    );
    assert_eq!(svg.matches(r#"fill="url(#jf-vignette-"#).count(), 4);
    assert!(at("jf-grid-") < at(r#"data-layer="vignette""#));
    assert!(at(r#"data-layer="vignette""#) < at("data-trunk="));
    let resting = at(&format!(r#"data-structural="{a}""#));
    let elevated = at(&format!(r#"data-structural="{b}""#));
    let bracket = at(&format!(r#"data-summary="{summary}""#));
    assert!(at("data-trunk=") < resting && resting < bracket && bracket < elevated);
    assert!(svg[..resting].contains(r#"<g opacity="0.6">"#));
    view.set_viewport(ViewportTransform::new(CanvasPoint::new(65., -70.), 2.5).unwrap());
    assert_eq!(svg, export_svg_with(&store, &view, &opts, &callbacks));
    view.selection_mut().nodes.insert(summary);
    let selected = export_svg_with(&store, &view, &opts, &callbacks);
    assert!(
        selected.find(&format!(r#"data-structural="{b}""#)).unwrap()
            < selected.find("data-summary=").unwrap()
    );
    for strength in [0., f32::NAN] {
        let bg =
            CanvasBackground::none().with_vignette(BackgroundVignette::new([1; 4], strength, 0.2));
        assert!(
            !export_svg(&store, &view, &opts.clone().with_canvas_background(bg))
                .contains("vignette")
        );
    }
}

#[test]
fn exit_alpha_minimap_priority_and_indicator_direction() {
    let mut g: Graph = Graph::new();
    let id = g.add_node(card(80., 100.));
    g.add_node(card(1450., 270.));
    let mut store = GraphStore::new(g);
    let mut profile = CanvasProfile::default();
    profile.motion.exit_ghost.enabled = true;
    profile.scene.offscreen_indicators = OffscreenIndicatorPolicy::standard();
    let mut engine = CanvasEngine::new(profile);
    engine.set_minimap_override(
        Some(Some(ViewRect::new(
            ViewPoint::new(580., 430.),
            ViewSize::new(200., 150.),
        ))),
        None,
    );
    let f = frame(&mut engine, &store);
    let palette = CanvasPalette::light();
    let map = build_minimap_scene(
        &store,
        engine.view(),
        &f.presentation,
        SIZE,
        f.minimap_projection.unwrap(),
        Default::default(),
    );
    let mut node = map.nodes[0];
    let colors = palette.minimap;
    assert_eq!(
        resolve_minimap_node_ink(&node, &colors, None).fill,
        colors.node
    );
    node.emphasis = NodeEmphasis::Highlighted;
    assert_eq!(
        resolve_minimap_node_ink(&node, &colors, None).border,
        Some((colors.viewport_stroke, 1.))
    );
    node.is_container = true;
    let container = resolve_minimap_node_ink(&node, &colors, None);
    assert_eq!((container.fill, container.border), (colors.container, None));
    node.selected = true;
    assert_eq!(
        resolve_minimap_node_ink(&node, &colors, None).fill,
        colors.node_selected
    );
    let custom = MiniMapNodeStyle::new()
        .with_fill(colors.background)
        .with_border(colors.border);
    let ink = resolve_minimap_node_ink(&node, &colors, Some(&custom));
    assert_eq!(
        (ink.fill, ink.border),
        (colors.background, Some((colors.border, 1.)))
    );
    let mut item = f.offscreen_indicators()[0];
    for sign in [-1., 1.] {
        item.direction = ViewPoint::new(sign, 0.);
        let result = resolve_indicator_geometry(
            &item,
            Some(ViewSize::new(24., 28.)),
            &Default::default(),
            2.,
        );
        assert_eq!(result.pill_rect.center().unwrap(), item.screen_pos);
        assert_eq!(result.pill_rect.size, ViewSize::new(84., 44.));
        let text = result.caption_origin.unwrap();
        let [a, tip, b] = result.arrow;
        assert!((tip.x - a.x) * sign > 0. && (tip.x - b.x) * sign > 0.);
        assert!((tip.x - text.x - 12.) * sign > 0.);
        assert_eq!(text.y, item.screen_pos.y - 14.);
    }
    let mut outline = Vec::new();
    for radius in [0., 8., 200., f32::NAN] {
        rounded_rect_outline_into(item.screen_rect, radius, &mut outline);
        assert_eq!(outline.first(), outline.last());
        assert_eq!(outline.len() == 5, !radius.is_finite() || radius == 0.);
    }
    store.delete([id], []);
    engine.sync(&store);
    let mut ghost = frame(&mut engine, &store).exiting_nodes[0];
    for container in [false, true] {
        ghost.is_container = container;
        for alpha in [1., 0.85, 0.] {
            ghost.opacity = alpha;
            let s = resolve_exiting_node_style(&ghost, &palette, |c, a| c.with_alpha_f32(a));
            let accent = if container {
                palette.edges.proxied
            } else {
                palette.edges.structural
            };
            assert_eq!(s.fill.a, (255. * alpha).round() as u8);
            assert_eq!(s.border, accent.with_alpha_f32(alpha));
        }
    }
}
