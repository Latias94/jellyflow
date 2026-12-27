use jellyflow::*;

const SIZE: ViewSize = ViewSize::new(1000., 700.);

fn card(x: f32, y: f32) -> Node {
    Node::new("card", CanvasPoint::new(x, y), ()).with_fixed_size(CanvasSize::new(80., 40.))
}

fn frame(engine: &mut CanvasEngine, source: &impl GraphSource) -> FramePlan {
    let mount = engine.begin_frame(source, SIZE);
    engine.finish_frame(source, mount, [])
}

#[test]
fn released_axes_use_node_estimates_without_becoming_measurements() {
    let estimate = CanvasSize::new(131., 71.);
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(0., 0.).with_sizing(NodeSizing::fixed_width(80.)));
    let b = g.add_node(card(150., 0.).with_sizing(NodeSizing::fixed_height(40.)));
    let c = g.add_node(Node::new("auto", CanvasPoint::new(350., 0.), ()));
    let mut engine = CanvasEngine::default();
    let mount = engine.begin_frame(&g, SIZE);
    let size = CanvasSize::new(80., 40.);
    engine.finish_frame(
        &g,
        mount,
        [a, b].map(|id| NodeMeasurement::new(id, size, PortMeasurement::Unreported)),
    );
    for id in [a, b] {
        g.nodes.get_mut(&id).unwrap().sizing = NodeSizing::auto().with_fallback(estimate);
    }
    let first = frame(&mut engine, &g);
    assert!(first.foreground_nodes.iter().all(|n| !n.measured));
    let default = CanvasSize::new(151., 98.);
    assert!(engine.set_default_node_size(&g, default));
    assert_eq!(engine.default_node_size(), default);
    assert!(!engine.set_default_node_size(&g, default));
    assert!(!engine.set_default_node_size(&g, CanvasSize::default()));
    for (id, expected) in [
        (a, CanvasSize::new(131., 40.)),
        (b, CanvasSize::new(80., 71.)),
        (c, default),
    ] {
        assert_eq!(engine.view().node_rect(&g, id).unwrap().size, expected);
        assert_eq!(engine.view().node_size(id), None);
    }
    engine.invalidate_measurements([a, b]);
    assert_eq!(engine.view().node_rect(&g, a).unwrap().size, estimate);
    let mut sizing = NodeSizing::fixed_height(20.).with_fallback(estimate);
    sizing.width = AxisSize::range(None, Some(120.));
    assert_eq!(
        sizing.resolve_axes([Some(f32::NAN), Some(87.)], default),
        CanvasSize::new(120., 20.)
    );
    assert!(!sizing.with_fallback(CanvasSize::default()).is_valid());
    assert_eq!(
        serde_json::from_str::<NodeSizing>("{}").unwrap(),
        NodeSizing::auto()
    );
    assert!(
        serde_json::to_value(NodeSizing::auto())
            .unwrap()
            .get("fallback")
            .is_none()
    );
}

#[test]
fn port_estimates_drive_queries_routes_and_hits_until_measured() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(0., 0.));
    let b = g.add_node(card(310., 50.));
    let out = g.add_port(Port::new(a, "out", PortDirection::Out).with_fallback_ratio(0.25));
    let input = g.add_port(
        Port::new(b, "in", PortDirection::In)
            .with_side(HandlePosition::Top)
            .with_fallback_ratio(0.75),
    );
    let edge = g.add_edge(Edge::with_anchors(
        a,
        EdgeAnchor::Port(out),
        b,
        EdgeAnchor::Port(input),
        (),
    ));
    let mut view = CanvasView::new();
    for (ratio, y) in [(0.25, 10.), (0.75, 30.)] {
        g.ports.get_mut(&out).unwrap().fallback_ratio = Some(ratio);
        view.sync_graph(&g);
        let start = CanvasPoint::new(80., y);
        assert_eq!(view.port_anchor(&g, out).unwrap().point, start);
        assert_eq!(
            view.pick_port(&g, ViewPoint::new(80., y), 1., |_| true),
            Some(out)
        );
        assert!(view.cached_edge_route(edge).is_none());
        let endpoints = view.resolve_edge_route(&g, edge).unwrap().endpoints;
        assert_eq!(endpoints.source.point, start);
        assert_eq!(endpoints.target.point, CanvasPoint::new(370., 50.));
    }
    assert!(view.set_derived_edge_routes(
        &g,
        [DerivedEdgeRoute::new(
            edge,
            vec![CanvasPoint::new(200., 120.)]
        )]
    ));
    assert!(view.has_active_derived_route(edge));
    g.ports.get_mut(&input).unwrap().fallback_ratio = Some(0.5);
    view.sync_graph(&g);
    assert!(!view.has_active_derived_route(edge));
    let screen = ViewRect::new(ViewPoint::new(150., 42.), ViewSize::new(20., 16.));
    let measure = |zoom| {
        MeasuredPort::from_view_rect(
            out,
            HandlePosition::Right,
            screen,
            ViewPoint::new(10., 10.),
            zoom,
        )
    };
    assert!(measure(0.).is_none() && measure(f32::NAN).is_none());
    let m = measure(2.).unwrap();
    assert_eq!(
        m.rect_in_node,
        CanvasRect::new(CanvasPoint::new(70., 16.), CanvasSize::new(10., 8.))
    );
    assert!(view.set_node_geometry(
        &g,
        a,
        view.node_rect(&g, a).unwrap(),
        Some(&[m]),
        MeasurementKind::Canonical
    ));
    view.refresh_routes(&g);
    assert_eq!(
        view.edge_route(edge).unwrap().endpoints.source.point,
        CanvasPoint::new(80., 20.)
    );
    let store = GraphStore::new(g.clone());
    assert_eq!(store.node_ports(a).map(|p| p.id).collect::<Vec<_>>(), [out]);
    assert_eq!(store.port(out).unwrap().fallback_ratio, Some(0.75));
    for r in [-0.01, 1.1, f32::NAN, f32::INFINITY] {
        g.ports.get_mut(&out).unwrap().fallback_ratio = Some(r);
        assert!(
            g.validate()
                .unwrap_err()
                .contains(&GraphValidationError::InvalidPortFallbackRatio(out))
        );
    }
}

#[test]
fn radial_organic_downgrade_stops_at_the_target_without_a_stub() {
    let mut g: Graph = Graph::new();
    let root = g.add_node(card(20., 70.));
    let child = g.add_node(card(350., 100.).with_branch_parent(root, 0));
    let mut profile = CanvasProfile::mindmap();
    profile.drop.orientation = BranchLayoutMode::Radial;
    profile.scene.structural_connectors = StructuralConnectorMode::derived_with_attachment(
        EdgeRoute::OrganicTrunk {
            stem_offset: 24.,
            curvature: 0.5,
            min_tangent_run: 14.,
            underline: true,
        },
        BranchAttachment::bottom_underline(0),
    );
    let mut engine = CanvasEngine::new(profile);
    let plan = frame(&mut engine, &g);
    let route = engine.view().structural_route(child).unwrap();
    assert!(route.trunk_segment.is_none());
    assert!(
        matches!(route.path.commands.last(), Some(PathCommand::CubicTo {to,..}) if *to == route.endpoints.target.point)
    );
    assert!(!plan.edge_plan.resting_edges[0].has_underline_segment);
}

#[test]
fn outline_rail_and_detached_paths_keep_the_same_paint_only_baseline() {
    let mut g: Graph = Graph::new();
    let root = g.add_node(card(10., 10.).with_branch_layout(BranchLayoutMode::IndentOutline));
    let child = g.add_node(card(60., 100.).with_branch_parent(root, 0));
    let attachment = BranchAttachment::bottom_underline_ratio(1, 0.75).with_inset_px(3.);
    assert!(!attachment.with_baseline_ratio(1.1).is_valid());
    let mut profile = CanvasProfile::mindmap();
    profile.scene.structural_connectors =
        StructuralConnectorMode::derived_with_attachment(EdgeRoute::mindmap_branch(), attachment);
    let mut engine = CanvasEngine::new(profile);
    let live = frame(&mut engine, &g);
    let mut copy = live.clone();
    let empty = CanvasView::new();
    assert!(!copy.detach(&empty));
    assert!(copy.detach(engine.view()));
    assert!(copy.detach(&empty));
    let plan = &copy.edge_plan;
    let item = &plan.resting_edges[0];
    assert_eq!(item.target, child);
    assert_eq!(item.target_side, HandlePosition::Left);
    assert!(item.has_underline_segment);
    let start = CanvasPoint::new(60., 127.);
    assert_eq!(
        plan.structural_underline_segment(item, &empty),
        Some((start, CanvasPoint::new(140., 127.)))
    );
    assert_eq!(
        plan.query_segments(item, &empty)
            .unwrap()
            .last()
            .unwrap()
            .to,
        start
    );
    let original = &live.edge_plan.resting_edges[0];
    assert!(live.edge_plan.path_detached(original).is_none());
    assert_eq!(
        plan.path_detached(item),
        live.edge_plan.path(original, engine.view())
    );
    assert!(plan.shared_trunks[0].is_root_trunk());
}

#[test]
fn hierarchy_and_trunks_keep_document_depth_across_focus_changes() {
    let mut g: Graph = Graph::new();
    let root = g.add_node(card(0., 100.));
    let a = g.add_node(card(200., 20.).with_branch_parent(root, 0));
    let b = g.add_node(card(200., 200.).with_branch_parent(root, 1));
    let summary =
        g.add_node(card(400., 100.).with_branch_summary(BranchSummary::new(root, [a, b])));
    let leaf = g.add_node(card(600., 100.).with_branch_parent(summary, 0));
    let solo = g.add_node(card(20., 340.));
    let mut profile = CanvasProfile::mindmap();
    profile.drop.orientation = BranchLayoutMode::Right;
    profile.scene.structural_connectors = StructuralConnectorMode::derived_with_attachment(
        EdgeRoute::organic_trunk(),
        BranchAttachment::bottom_underline_ratio(1, 0.75).with_inset_px(3.),
    );
    let mut engine = CanvasEngine::new(profile);
    let f = frame(&mut engine, &g);
    let item = |id| f.foreground_nodes.iter().find(|n| n.id == id).unwrap();
    assert_eq!(item(root).hierarchy_depth, Some(0));
    assert_eq!(item(root).fold_badge_count(), Some(0));
    assert_eq!(item(solo).hierarchy_depth, None);
    assert_eq!(item(solo).fold_badge_count(), None);
    assert!(item(solo).measured);
    assert!(item(summary).is_summary);
    assert_eq!(item(summary).branch_depth, Some(0));
    assert_eq!(item(summary).hierarchy_depth, Some(1));
    assert_eq!(item(leaf).hierarchy_depth, Some(2));
    assert_eq!(
        engine.view().branch_metadata(leaf),
        Some((2, Some(summary)))
    );
    assert_eq!(engine.view().branch_metadata(NodeId::new()), None);
    let plan = &f.edge_plan;
    assert_eq!(
        plan.bracket_path(&plan.summary_brackets[0])
            .unwrap()
            .label
            .point,
        CanvasPoint::new(400., 127.)
    );
    assert!(
        plan.shared_trunks
            .iter()
            .any(|t| t.group.parent == root && t.is_root_trunk())
    );
    let mut view = CanvasView::new();
    view.set_structural_connectors(profile.scene.structural_connectors);
    view.sync_graph(&g);
    view.set_focus_root(&g, Some(summary));
    let focused = view.build_edge_paint_plan(&g, SIZE, &Default::default());
    let trunk = focused
        .shared_trunks
        .iter()
        .find(|t| t.group.parent == summary)
        .unwrap();
    assert_eq!(trunk.parent_branch_depth, Some(1));
    assert_eq!(trunk.root_branch, Some(summary));
    assert!(trunk.parent_is_summary && !trunk.is_root_trunk());
}

#[test]
fn painter_order_preserves_indices_and_crossing_policy() {
    use EdgePaintOrderItem::*;
    let mut g: Graph = Graph::new();
    let root = g.add_node(card(0., 100.));
    let a = g.add_node(card(220., 20.).with_branch_parent(root, 0));
    let b = g.add_node(card(220., 200.).with_branch_parent(root, 1));
    g.add_node(card(440., 100.).with_branch_summary(BranchSummary::new(root, [a, b])));
    let mut view = CanvasView::new();
    view.set_structural_connectors(StructuralConnectorMode::derived(EdgeRoute::organic_trunk()));
    view.sync_graph(&g);
    let crossings = EdgeCrossingPolicy::Gap {
        width_px: 6.,
        max_crossings: 5,
    };
    let mut presentation = InteractionPresentation::default();
    presentation.hovered_structural_branch = Some(a);
    let mut plan = view.build_edge_paint_plan_with_options(
        &g,
        SIZE,
        &presentation,
        EdgeLodPolicy::Full,
        crossings,
    );
    assert_eq!(plan.edge_crossings, crossings);
    let mut elevated = plan.summary_brackets[0].clone();
    elevated.selected = true;
    plan.summary_brackets.insert(0, elevated);
    assert_eq!(
        plan.draw_order().collect::<Vec<_>>(),
        [
            SharedTrunk(0),
            RestingEdge(0),
            RestingBracket(1),
            ElevatedEdge(0),
            ElevatedBracket(0)
        ]
    );
    assert!(plan.detach(&view));
    assert!(plan.path_detached(&plan.elevated_edges[0]).is_some());
    let old = plan.elevated_edges[0];
    plan.clear();
    assert_eq!(plan.edge_crossings, EdgeCrossingPolicy::Off);
    assert!(plan.path_detached(&old).is_none());
}

#[test]
fn touch_pinch_cancels_the_press_and_never_releases_a_phantom_click() {
    use TouchPhase::*;
    let mut translator = TouchGestureTranslator::new();
    let mut event =
        |id, phase, x| translator.translate(TouchId(id), phase, ViewPoint::new(x, 20.), SIZE, 2.);
    assert!(matches!(
        event(1, Start, 5.),
        [Some(CanvasInput::PointerDown(_)), None]
    ));
    assert!(matches!(
        event(1, Move, 10.),
        [Some(CanvasInput::PointerMove(_)), None]
    ));
    assert!(
        matches!(event(2,Start,30.),[Some(CanvasInput::PointerCancel),Some(CanvasInput::Pinch(p))] if p.phase == GesturePhase::Start)
    );
    assert_eq!(event(3, Start, 70.), [None, None]);
    assert!(
        matches!(event(2,Move,50.),[Some(CanvasInput::Pinch(p)),None] if p.phase == GesturePhase::Update && p.pan_delta == ViewDelta::new(10.,0.) && p.scale_factor == 2. && p.view_pos == ViewPoint::new(20.,20.))
    );
    assert!(
        matches!(event(1,End,10.),[Some(CanvasInput::Pinch(p)),None] if p.phase == GesturePhase::End)
    );
    assert_eq!(event(2, End, 50.), [None, None]);
    assert!(matches!(
        event(1, Start, 5.),
        [Some(CanvasInput::PointerDown(_)), None]
    ));
    assert!(matches!(
        event(1, Cancel, 5.),
        [Some(CanvasInput::PointerCancel), None]
    ));
    let _ = event(1, Start, 5.);
    assert!(matches!(
        event(1, End, 5.),
        [Some(CanvasInput::PointerUp(_)), None]
    ));
}

#[test]
fn touch_profile_and_double_click_settings_reach_the_engine() {
    let mut profile = CanvasProfile::default().with_touch_defaults();
    assert_eq!(
        profile.connection.node_handle_trigger,
        ConnectTriggerMode::ClickEmitOrDrag
    );
    assert_eq!(
        profile.connection.node_connect_handle_visibility,
        NodeConnectHandleVisibility::HoveredOrSelected
    );
    assert!(profile.scene.min_measured_port_hit_size_px.unwrap() >= 40.);
    profile.scene.reconnect_knob_min_span_px = 87.;
    profile.scene.reconnect_knob_inset_px = 21.;
    let opts = profile.scene.layout_options(SIZE);
    assert_eq!(
        (
            opts.reconnect_knob_min_span_px,
            opts.reconnect_knob_inset_px
        ),
        (87., 21.)
    );
    let mut g: Graph = Graph::new();
    g.add_node(card(0., 0.));
    let mut store = GraphStore::new(g);
    for (timeout, slop, double) in [(1., 12., true), (0.5, 12., false), (1., 6., false)] {
        profile.gestures.double_click_timeout_secs = timeout;
        profile.gestures.double_click_slop_px = slop;
        let mut engine = CanvasEngine::new(profile);
        frame(&mut engine, &store);
        let mut click = |x, time| {
            let sample = PointerSample::new(
                ViewPoint::new(x, 20.),
                PointerButton::Left,
                Default::default(),
                SIZE,
                time,
                1,
            );
            engine.dispatch(
                &mut store,
                CanvasInput::PointerDown(sample),
                InputContext::default(),
            );
            engine
                .dispatch(
                    &mut store,
                    CanvasInput::PointerUp(sample),
                    InputContext::default(),
                )
                .events
                .iter()
                .any(|e| matches!(e, CanvasEvent::NodeDoubleClicked { .. }))
        };
        assert!(!click(30., 1.));
        assert_eq!(click(40., 1.7), double);
    }
}

#[test]
fn fit_can_use_resting_bounds_while_layout_is_in_flight() {
    let mut g: Graph = Graph::new();
    let id = g.add_node(card(20., 40.));
    let mut store = GraphStore::new(g);
    let mut engine = CanvasEngine::default();
    frame(&mut engine, &store);
    let snapshot = engine.capture_layout_position_snapshot(&store);
    store
        .move_nodes([(id, CanvasPoint::new(1400., 40.))])
        .unwrap();
    assert!(engine.animate_layout_from(&snapshot, &store));
    assert_eq!(engine.content_bounds(&store).unwrap().left(), 20.);
    let resting = engine
        .content_bounds_for(&store, FitGeometry::Resting)
        .unwrap();
    assert_eq!(resting.left(), 1400.);
    assert!(engine.fit_content_avoiding_panel_with_geometry(
        &store,
        SIZE,
        None,
        20.,
        None,
        FitGeometry::Resting
    ));
    assert!(engine.is_rect_in_safe_viewport(resting, SIZE));
}

#[test]
fn identical_first_measurement_updates_a_reused_frame() {
    let mut g: Graph = Graph::new();
    let size = CanvasSize::new(120., 50.);
    let id = g.add_node(
        Node::new("card", CanvasPoint::default(), ())
            .with_sizing(NodeSizing::auto().with_fallback(size)),
    );
    let store = GraphStore::new(g);
    let mut engine = CanvasEngine::default();
    let mount = engine.begin_frame(&store, SIZE);
    assert!(!mount.foreground_nodes[0].measured);
    let f = engine.finish_frame(
        &store,
        mount,
        [NodeMeasurement::new(id, size, PortMeasurement::Unreported)],
    );
    assert!(!f.geometry_measured);
    assert!(f.foreground_nodes[0].measured);
}

#[test]
fn authored_legs_keep_their_group_when_exiting() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(10., 100.));
    let b = g.add_node(card(320., 100.));
    let edge = g.add_edge(
        Edge::with_anchors(
            a,
            EdgeAnchor::side(HandlePosition::Right),
            b,
            EdgeAnchor::side(HandlePosition::Left),
            (),
        )
        .with_route(EdgeRoute::organic_trunk()),
    );
    let mut store = GraphStore::new(g);
    let mut profile = CanvasProfile::default();
    profile.motion.exit_ghost.enabled = true;
    let mut engine = CanvasEngine::new(profile);
    let mut plan = frame(&mut engine, &store).edge_plan;
    let trunk = plan.shared_trunks[0];
    assert_eq!(trunk.parent_branch_depth, None);
    assert!(!trunk.is_root_trunk());
    assert!(plan.detach(engine.view()));
    assert_eq!(plan.resting_edges[0].target_side, HandlePosition::Left);
    assert!(plan.path_detached(&plan.resting_edges[0]).is_some());
    store.disconnect(edge).unwrap();
    let next = frame(&mut engine, &store);
    assert_eq!(next.exiting_edges[0].trunk_group, Some(trunk.group));
}

#[test]
fn unmeasured_port_fallback_ratio_matches_connection_preview() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(
        Node::new("a", CanvasPoint::new(0., 0.), ()).with_fixed_size(CanvasSize::new(100., 100.)),
    );
    let b = g.add_node(
        Node::new("b", CanvasPoint::new(300., 0.), ()).with_fixed_size(CanvasSize::new(100., 100.)),
    );
    let out_port = g.add_port(
        Port::new(a, "out", PortDirection::Out)
            .with_side(HandlePosition::Right)
            .with_fallback_ratio(0.25),
    );
    let in_port = g.add_port(
        Port::new(b, "in", PortDirection::In)
            .with_side(HandlePosition::Left)
            .with_fallback_ratio(0.75),
    );
    let mut store = GraphStore::new(g);
    let mut engine = CanvasEngine::default();
    let _ = frame(&mut engine, &store);
    let start = engine.view().port_anchor(&store, out_port).unwrap().point;
    let end = engine.view().port_anchor(&store, in_port).unwrap().point;
    assert_eq!(start, CanvasPoint::new(100., 25.));
    assert_eq!(end, CanvasPoint::new(300., 75.));
    let pointer = |p: CanvasPoint| {
        PointerSample::new(
            ViewPoint::new(p.x, p.y),
            PointerButton::Left,
            ModifiersState::default(),
            SIZE,
            1.,
            1,
        )
    };
    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(start)),
        InputContext::default(),
    );
    engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(end)),
        InputContext::default(),
    );
    let presentation = engine.presentation(&store);
    let preview = presentation
        .connection_preview
        .as_ref()
        .expect("active connection preview");
    let path = preview.path.as_ref().expect("preview path");
    assert_eq!(path.commands.first(), Some(&PathCommand::MoveTo(start)));
    let last_point = match path.commands.last() {
        Some(PathCommand::CubicTo { to, .. } | PathCommand::LineTo(to)) => *to,
        other => panic!("unexpected terminal preview command: {other:?}"),
    };
    assert_eq!(last_point, end);
}

#[test]
fn mixed_authored_and_structural_root_trunk_stays_root_trunk() {
    let mut g: Graph = Graph::new();
    let root = g.add_node(card(0., 100.));
    let child_a = g.add_node(card(220., 20.).with_branch_parent(root, 0));
    let _child_b = g.add_node(card(220., 200.).with_branch_parent(root, 1));
    let reference = g.add_edge(
        Edge::with_anchors(
            root,
            EdgeAnchor::side(HandlePosition::Right),
            child_a,
            EdgeAnchor::side(HandlePosition::Left),
            (),
        )
        .with_kind(EdgeKind::Reference)
        .with_route(EdgeRoute::organic_trunk()),
    );
    let mut view = CanvasView::new();
    view.set_structural_connectors(StructuralConnectorMode::derived(EdgeRoute::organic_trunk()));
    view.sync_graph(&g);
    let plan = view.build_edge_paint_plan(&g, SIZE, &Default::default());
    assert_eq!(plan.shared_trunks.len(), 1);
    let trunk = plan.shared_trunks[0];
    assert_eq!(trunk.member_count, 3);
    assert_eq!(trunk.kind, EdgeKind::Structural);
    assert!(trunk.is_root_trunk());

    // A non-structural trunk with no structural members remains non-root.
    let mut non_structural: Graph = Graph::new();
    let r = non_structural.add_node(card(0., 100.));
    let t = non_structural.add_node(card(220., 20.));
    non_structural.add_edge(
        Edge::with_anchors(
            r,
            EdgeAnchor::side(HandlePosition::Right),
            t,
            EdgeAnchor::side(HandlePosition::Left),
            (),
        )
        .with_kind(EdgeKind::Reference)
        .with_route(EdgeRoute::organic_trunk()),
    );
    let _ = reference;
    let mut plain_view = CanvasView::new();
    plain_view.sync_graph(&non_structural);
    let plain_plan = plain_view.build_edge_paint_plan(&non_structural, SIZE, &Default::default());
    assert_eq!(plain_plan.shared_trunks.len(), 1);
    assert_eq!(plain_plan.shared_trunks[0].kind, EdgeKind::Reference);
    assert!(!plain_plan.shared_trunks[0].is_root_trunk());
}
