use super::*;

#[test]
fn measured_expanded_sizes_survive_fold_and_scene_setting_changes() {
    let mut graph: Graph = Graph::new();
    let container = graph.add_node(
        Node::new("frame", point(300.0, 250.0), ())
            .with_id(NodeId::from_u64(1))
            .with_origin((0.5, 0.5))
            .with_is_container(true),
    );
    let store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    view.set_node_geometry(
        &store,
        container,
        rect(100.0, 100.0, 400.0, 300.0),
        None,
        MeasurementKind::Canonical,
    );
    view.set_view_container_collapsed(&store, container, Some(true));
    assert_eq!(
        view.node_rect(&store, container),
        Some(rect(100.0, 100.0, 400.0, 44.0))
    );
    assert_eq!(
        view.node_size(container),
        Some(CanvasSize::new(400.0, 300.0))
    );
    view.set_view_container_collapsed(&store, container, None);
    assert_eq!(
        view.node_rect(&store, container),
        Some(rect(100.0, 100.0, 400.0, 300.0))
    );
    let mut engine = CanvasEngine::default();
    engine.sync(&store);
    engine.set_view_container_collapsed_with_animation(&store, container, Some(true), false);
    let mut scene = engine.profile().scene;
    scene.collapsed_container_sizing = CollapsedContainerSizing::Fixed {
        width: 140.0,
        height: 28.0,
    };
    engine.set_scene_settings(scene);
    let expanded = engine.view().expanded_node_rect(container).unwrap();
    assert_eq!(
        engine.view().node_rect(&store, container),
        Some(CanvasRect::new(
            expanded.origin,
            CanvasSize::new(140.0, 28.0)
        ))
    );
    let mut store = store;
    let effects = engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(700.0, 100.0, 1.0)),
        InputContext::default(),
    );
    assert_eq!(effects.events.iter().filter(|event| matches!(event, CanvasEvent::ContainerFoldChanged { node, collapsed: true } if *node == container)).count(), 1);
    assert!(engine.drain_pending_events().is_empty());
}

fn scene() -> (GraphStore, CanvasView, [NodeId; 6]) {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(card(1, 10.0, 200.0));
    let container = graph.add_node(
        card(2, 150.0, 100.0)
            .with_is_container(true)
            .with_fixed_size(CanvasSize::new(400.0, 300.0)),
    );
    let member = graph.add_node(
        card(3, 180.0, 160.0)
            .with_container(container)
            .with_branch_parent(root, 0),
    );
    let nested = graph.add_node(
        card(4, 320.0, 250.0)
            .with_container(container)
            .with_is_container(true),
    );
    let inner = graph.add_node(
        card(5, 320.0, 280.0)
            .with_container(nested)
            .with_branch_parent(member, 0),
    );
    let outside = graph.add_node(card(6, 650.0, 200.0));
    let store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    (
        store,
        view,
        [root, container, member, nested, inner, outside],
    )
}

#[test]
fn container_fold_api_counts_hidden_members_and_preserves_expanded_rect() {
    let (store, mut view, [root, container, member, nested, inner, _]) = scene();
    let expanded = view.expanded_node_rect(container).unwrap();
    assert_eq!(view.container_ancestors(inner), vec![nested, container]);
    assert_eq!(
        view.container_descendants(container),
        vec![member, nested, inner]
    );
    assert_eq!(view.visible_descendant_count(root), 2);
    assert!(view.set_view_container_collapsed(&store, container, Some(true)));
    assert!(view.is_container_collapsed(container));
    assert_eq!(view.container_fold_override(container), Some(true));
    assert_eq!(view.collapsed_member_count(container), 3);
    assert_eq!(view.visible_descendant_count(root), 0);
    assert_eq!(
        view.node_rect(&store, container),
        Some(rect(150.0, 100.0, 400.0, 44.0))
    );
    assert_eq!(view.expanded_node_rect(container), Some(expanded));
    for node in [member, nested, inner] {
        assert!(!view.is_node_effectively_visible(node));
        assert_eq!(view.visible_endpoint_or_proxy(node), Some(container));
    }
    assert!(view.set_collapsed_container_size(
        &store,
        container,
        Some(CanvasSize::new(180.0, 32.0))
    ));
    assert_eq!(
        view.node_rect(&store, container).unwrap().size,
        CanvasSize::new(180.0, 32.0)
    );
    assert!(!view.set_collapsed_container_size(
        &store,
        container,
        Some(CanvasSize::new(f32::NAN, 32.0))
    ));
    assert!(view.set_collapsed_container_size(&store, container, None));
    assert!(view.toggle_view_container_collapsed(&store, container));
    assert_eq!(view.node_rect(&store, container), Some(expanded));
    assert_eq!(view.collapsed_member_count(container), 0);
    assert!(view.clear_view_container_fold_overrides(&store));
    assert_eq!(view.container_fold_override(container), None);
    assert!(!view.clear_view_container_fold_overrides(&store));
}

#[test]
fn layout_corridors_follow_collapsed_headers_and_expire_on_unfold() {
    let (store, mut view, [_, container, member, _, _, outside]) = scene();
    let mut graph = store.graph().clone();
    let edge = graph.add_edge(
        Edge::with_anchors(
            member,
            EdgeAnchor::side(HandlePosition::Top),
            outside,
            EdgeAnchor::side(HandlePosition::Left),
            (),
        )
        .with_route(EdgeRoute::smooth_step()),
    );
    let store = GraphStore::new(graph);
    view.set_view_container_collapsed(&store, container, Some(true));
    let bend = point(600.0, 320.0);
    let corridor = DerivedEdgeRoute::new(edge, vec![bend]).with_label_center(Some(bend));
    assert!(view.set_derived_edge_routes(&store, [corridor]));
    assert!(view.has_active_derived_route(edge));
    let resolved = view.resolve_edge_route(&store, edge).unwrap();
    assert!(resolved.proxied);
    assert_eq!(resolved.endpoints.source.position, HandlePosition::Bottom);
    assert!(resolved.path.commands.contains(&PathCommand::LineTo(bend)));
    assert_eq!(resolved.path.label.point, bend);
    if let Ok(path) = std::env::var("JELLYFLOW_SVG_ARTIFACT") {
        std::fs::write(
            std::path::Path::new(&path).with_file_name("derived-proxy-collapsed.svg"),
            export_svg(&store, &view, &SvgExportOptions::default()),
        )
        .unwrap();
    }

    view.set_view_container_collapsed(&store, container, None);
    assert!(!view.has_active_derived_route(edge));
    let unfolded = view.resolve_edge_route(&store, edge).unwrap();
    assert!(!unfolded.proxied);
    assert_eq!(unfolded.endpoints.source.position, HandlePosition::Top);
    assert!(!unfolded.path.commands.contains(&PathCommand::LineTo(bend)));
    if let Ok(path) = std::env::var("JELLYFLOW_SVG_ARTIFACT") {
        std::fs::write(
            std::path::Path::new(&path).with_file_name("derived-proxy-expanded.svg"),
            export_svg(&store, &view, &SvgExportOptions::default()),
        )
        .unwrap();
    }
    view.set_view_container_collapsed(&store, container, Some(true));
    assert!(!view.has_active_derived_route(edge));
}

#[test]
fn loops_hidden_by_the_same_container_proxy_disappear_from_paint_and_hits() {
    let (store, _, [_, container, member, _, inner, _]) = scene();
    let mut graph = store.graph().clone();
    let mut add_edge = |from, to, bend| {
        graph.add_edge(
            Edge::between_nodes(from, to)
                .with_route(EdgeRoute::polyline())
                .with_waypoints(vec![bend]),
        )
    };
    let member_bend = point(630.0, 300.0);
    let native_bend = point(90.0, 50.0);
    let member_loop = add_edge(member, member, member_bend);
    let intra = add_edge(member, inner, point(630.0, 400.0));
    let native_loop = add_edge(container, container, native_bend);
    let store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    let expanded = frame(&mut engine, &store);
    let member_hit = member_bend.to_view_point(engine.viewport()).unwrap();
    assert_eq!(
        expanded.hit_plan.pick(engine.view(), &store, member_hit),
        HitTarget::Edge(member_loop)
    );

    engine.set_view_container_collapsed_with_animation(&store, container, Some(true), false);
    let folded = frame(&mut engine, &store);
    let edges: Vec<_> = folded
        .edge_plan
        .resting_edges
        .iter()
        .filter_map(|item| item.authored_edge())
        .collect();
    assert!(!edges.contains(&member_loop) && !edges.contains(&intra));
    assert!(edges.contains(&native_loop));
    assert_eq!(
        folded.hit_plan.pick(engine.view(), &store, member_hit),
        HitTarget::Background
    );
    let native_hit = native_bend.to_view_point(engine.viewport()).unwrap();
    assert_eq!(
        folded.hit_plan.pick(engine.view(), &store, native_hit),
        HitTarget::Edge(native_loop)
    );
}

#[test]
fn centered_origin_folded_headers_do_not_move_or_accept_canonical_measurement() {
    let mut graph: Graph = Graph::new();
    let container = graph.add_node(
        card(1, 300.0, 250.0)
            .with_origin((0.5, 0.5))
            .with_is_container(true)
            .with_fixed_size(CanvasSize::new(400.0, 300.0))
            .with_container_collapsed(true),
    );
    let store = GraphStore::new(graph);
    let mut profile = CanvasProfile::default();
    profile.scene.collapsed_container_sizing = CollapsedContainerSizing::Fixed {
        width: 180.0,
        height: 36.0,
    };
    let mut engine = CanvasEngine::new(profile);
    let mount = engine.begin_frame(&store, SIZE);
    let header = mount
        .foreground_nodes
        .iter()
        .find(|item| item.id == container)
        .unwrap();
    assert!(header.container_collapsed);
    assert!(!header.accepts_canonical_measurement());
    assert!(!header.resizable);
    assert_eq!(header.screen_top_left, ViewPoint::new(100.0, 100.0));
    assert_eq!(header.explicit_size, Some(CanvasSize::new(180.0, 36.0)));
    assert_eq!(
        header.sizing.explicit_size(),
        Some(CanvasSize::new(180.0, 36.0))
    );
    let mut presentation = InteractionPresentation::default();
    presentation
        .node_visual_overrides
        .insert(container, point(320.0, 280.0));
    assert_eq!(
        engine.view().effective_node_rect(container, &presentation),
        Some(rect(120.0, 130.0, 180.0, 36.0))
    );
    let mut view = engine.view().clone();
    assert!(!view.set_node_geometry(
        &store,
        container,
        rect(100.0, 100.0, 180.0, 36.0),
        None,
        MeasurementKind::Canonical
    ));
    assert_eq!(
        view.expanded_node_rect(container),
        Some(rect(100.0, 100.0, 400.0, 300.0))
    );
    assert!(engine.set_view_container_collapsed_with_animation(
        &store,
        container,
        Some(false),
        false
    ));
    assert_eq!(
        engine.view().node_rect(&store, container),
        Some(rect(100.0, 100.0, 400.0, 300.0))
    );
    assert_eq!(
        engine.drain_pending_events(),
        vec![CanvasEvent::ContainerFoldChanged {
            node: container,
            collapsed: false
        }]
    );
    assert!(engine.drain_pending_events().is_empty());
}

#[test]
fn tri_axis_folds_hidden_filters_and_focus_hoisting_obey_proxy_postcondition() {
    let (store, mut view, [root, container, member, _, inner, outside]) = scene();
    view.set_view_container_collapsed(&store, container, Some(true));
    view.set_view_collapsed(&store, root, Some(true));
    assert_eq!(view.visible_endpoint_or_proxy(inner), Some(container));
    assert_eq!(view.visible_endpoint_or_proxy(member), Some(container));
    view.set_view_node_hidden(&store, container, true);
    assert_eq!(view.visible_endpoint_or_proxy(member), Some(root));
    view.set_view_node_hidden(&store, root, true);
    assert_eq!(view.visible_endpoint_or_proxy(inner), None);
    view.clear_view_hidden_nodes(&store);
    assert!(view.set_focus_root(&store, Some(member)));
    assert!(view.is_node_effectively_visible(member));
    assert!(view.is_node_effectively_visible(inner));
    assert!(!view.is_node_effectively_visible(container));
    assert!(!view.is_node_effectively_visible(outside));
    assert_eq!(view.visible_endpoint_or_proxy(inner), Some(inner));
    view.set_view_hidden_nodes(&store, [inner]);
    assert!(view.is_view_hidden(inner));
    assert_eq!(view.visible_endpoint_or_proxy(inner), None);
    for &node in store.graph().nodes.keys() {
        if let Some(proxy) = view.visible_endpoint_or_proxy(node) {
            assert!(view.is_node_effectively_visible(proxy));
        }
    }
    view.sync_graph(&GraphStore::new(store.graph().clone()));
    assert!(!view.is_view_hidden(inner));
    assert!(!view.is_container_collapsed(container));
}

#[test]
fn mutual_cross_axis_fold_cycles_have_no_invisible_proxy() {
    let mut graph: Graph = Graph::new();
    let container = NodeId::from_u64(1);
    let member = NodeId::from_u64(2);
    graph.add_node(
        card(1, 100.0, 100.0)
            .with_is_container(true)
            .with_container_collapsed(true)
            .with_branch_parent(member, 0),
    );
    graph.add_node(
        card(2, 200.0, 200.0)
            .with_container(container)
            .with_collapsed(true),
    );
    graph.validate().unwrap();
    let store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    for node in [container, member] {
        assert!(!view.is_node_effectively_visible(node));
        assert_eq!(view.visible_endpoint_or_proxy(node), None);
    }
}

#[test]
fn folded_same_container_edges_suppress_only_induced_loops_and_hide_structural_connectors() {
    let (store, _, [root, container, member, _, inner, outside]) = scene();
    let mut graph = store.graph().clone();
    graph.nodes.get_mut(&container).unwrap().container_collapsed = true;
    let induced = graph.add_edge(Edge::between_nodes(member, inner));
    let native = graph.add_edge(Edge::between_nodes(container, container));
    let reference = graph.add_edge(Edge::reference(member, outside));
    let store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.set_structural_connectors(StructuralConnectorMode::derived(EdgeRoute::orthogonal()));
    view.sync_graph(&store);
    assert!(view.resolve_edge_route(&store, induced).is_none());
    assert!(view.resolve_edge_route(&store, native).is_some());
    assert_eq!(
        view.resolve_edge_route(&store, reference)
            .unwrap()
            .effective_source,
        container
    );
    assert!(view.structural_route(member).is_none());
    assert!(view.structural_route(inner).is_none());
    assert!(view.is_node_effectively_visible(root));
}

#[test]
fn summary_visibility_uses_combined_container_and_view_filters_and_reveal_unfolds_targets() {
    let (store, _, [root, container, member, _, _, _]) = scene();
    let mut graph = store.graph().clone();
    graph.nodes.get_mut(&container).unwrap().container_collapsed = true;
    let owner = graph
        .add_node(card(9, 600.0, 280.0).with_branch_summary(BranchSummary::new(root, [member])));
    let store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    engine.begin_frame(&store, SIZE);
    assert!(!engine.view().is_node_effectively_visible(owner));
    let plan = engine
        .plan_reveal(
            &store,
            RevealTarget::Node(owner),
            SIZE,
            RevealOptions::default(),
        )
        .unwrap();
    assert_eq!(plan.unfolded_containers, vec![container]);
    assert_eq!(
        plan.restore.previous_container_fold_overrides,
        vec![(container, None)]
    );
    engine.apply_reveal(&store, &plan, Some(ViewportTransition::INSTANT));
    assert!(engine.view().is_node_effectively_visible(owner));
    engine.restore_reveal(&store, &plan.restore, Some(ViewportTransition::INSTANT));
    assert_eq!(engine.view().container_fold_override(container), None);
    assert!(!engine.view().is_node_effectively_visible(owner));
    assert!(engine.set_view_hidden_nodes(&store, [member]));
    assert!(
        engine
            .plan_reveal(
                &store,
                RevealTarget::Node(owner),
                SIZE,
                RevealOptions::default()
            )
            .is_none()
    );
}

#[test]
fn revealing_a_visible_summary_leaves_its_other_targets_folded() {
    let (store, _, [root, container, member, _, _, _]) = scene();
    let mut graph = store.graph().clone();
    graph.nodes.get_mut(&container).unwrap().container_collapsed = true;
    let visible_target = graph.add_node(card(7, 570.0, 350.0).with_branch_parent(root, 1));
    let summary = graph.add_node(
        card(8, 580.0, 450.0)
            .with_branch_summary(BranchSummary::new(root, [member, visible_target])),
    );
    let store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    engine.sync(&store);
    assert!(!engine.view().is_node_effectively_visible(member));
    assert!(engine.view().is_node_effectively_visible(summary));
    for allow_unfold in [false, true] {
        let plan = engine
            .plan_reveal(
                &store,
                RevealTarget::Node(summary),
                SIZE,
                RevealOptions::default().with_allow_unfold(allow_unfold),
            )
            .unwrap();
        assert!(plan.unfolded_containers.is_empty());
        assert!(plan.restore.previous_container_fold_overrides.is_empty());
        engine.apply_reveal(&store, &plan, Some(ViewportTransition::INSTANT));
        assert!(engine.view().is_container_collapsed(container));
    }
}

#[test]
fn chained_reveals_restore_exact_optional_container_overrides() {
    let (store, _, [_, container, member, nested, inner, _]) = scene();
    let mut engine = CanvasEngine::default();
    engine.begin_frame(&store, SIZE);
    engine.set_view_container_collapsed_with_animation(&store, container, Some(true), false);
    engine.set_view_container_collapsed_with_animation(&store, nested, Some(true), false);
    assert!(
        engine
            .plan_reveal(
                &store,
                RevealTarget::Node(inner),
                SIZE,
                RevealOptions::default().with_allow_unfold(false)
            )
            .is_none()
    );
    let (first, _) = engine
        .begin_peek_reveal(
            &store,
            RevealTarget::Node(member),
            RevealOptions::default(),
            Some(ViewportTransition::INSTANT),
        )
        .unwrap();
    assert_eq!(first.unfolded_containers, vec![container]);
    let (second, _) = engine
        .begin_peek_reveal(
            &store,
            RevealTarget::Node(inner),
            RevealOptions::default(),
            Some(ViewportTransition::INSTANT),
        )
        .unwrap();
    assert_eq!(second.unfolded_containers, vec![nested]);
    engine
        .end_peek_reveal(&store, Some(ViewportTransition::INSTANT))
        .unwrap();
    for node in [container, nested] {
        assert_eq!(engine.view().container_fold_override(node), Some(true));
        assert!(engine.view().is_container_collapsed(node));
    }
}

#[test]
fn outline_container_projection_and_skipped_ancestor_sibling_numbers_are_stable() {
    let (store, mut view, [root, container, member, nested, inner, outside]) = scene();
    let rows =
        view.build_outline_projection_with_options(OutlineOptions::new().with_containers(true));
    assert_eq!(
        rows.iter().find(|row| row.node == nested).unwrap().parent,
        Some(container)
    );
    assert_eq!(
        rows.iter().find(|row| row.node == member).unwrap().parent,
        Some(root)
    );
    assert_eq!(
        rows.iter().find(|row| row.node == inner).unwrap().parent,
        Some(member)
    );
    view.set_view_hidden_nodes(&store, [root, container]);
    for options in [
        OutlineOptions::default(),
        OutlineOptions::new().with_containers(true),
    ] {
        let rows = view.build_outline_projection_with_options(options);
        let roots: Vec<_> = rows.iter().filter(|row| row.parent.is_none()).collect();
        assert_eq!(roots.len(), 3);
        assert_eq!(
            roots
                .iter()
                .map(|row| row.sibling_index)
                .collect::<Vec<_>>(),
            vec![0, 1, 2]
        );
        assert!(roots.iter().any(|row| row.node == outside));
    }
}

#[test]
fn dragging_collapsed_container_carries_locked_hidden_members_atomically() {
    let mut graph: Graph = Graph::new();
    let container = graph.add_node(
        card(1, 100.0, 100.0)
            .with_is_container(true)
            .with_fixed_size(CanvasSize::new(300.0, 240.0))
            .with_container_collapsed(true),
    );
    let mut member = card(2, 150.0, 180.0).with_container(container);
    member.draggable = Some(false);
    let member = graph.add_node(member);
    let nested = graph.add_node(card(3, 220.0, 220.0).with_container(member));
    let original = graph.clone();
    let mut store = GraphStore::new(graph);
    let mut profile = CanvasProfile::default();
    profile.gestures.grid_snap = None;
    profile.gestures.alignment_snap_px = None;
    let mut engine = CanvasEngine::new(profile);
    let context = InputContext::default();
    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(150.0, 115.0, 1.0)),
        context,
    );
    engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(200.0, 145.0, 1.1)),
        context,
    );
    assert!(engine.presentation(&store).dragging_nodes.contains(&member));
    engine.dispatch(
        &mut store,
        CanvasInput::PointerUp(pointer(200.0, 145.0, 1.2)),
        context,
    );
    for node in [container, member, nested] {
        assert_eq!(
            store.graph().nodes[&node].pos,
            original.nodes[&node].pos + point(50.0, 30.0)
        );
    }
    assert!(store.undo());
    assert_eq!(store.graph(), &original);
    assert!(!store.can_undo());
}

#[test]
fn dropping_on_folded_header_assigns_container_without_overwriting_expanded_size() {
    let mut graph: Graph = Graph::new();
    let container = graph.add_node(
        card(1, 100.0, 100.0)
            .with_is_container(true)
            .with_fixed_size(CanvasSize::new(300.0, 240.0))
            .with_container_collapsed(true),
    );
    let moving = graph.add_node(card(2, 500.0, 100.0).with_expand_container(true));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    let context = InputContext::default();
    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(550.0, 120.0, 1.0)),
        context,
    );
    engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(250.0, 120.0, 1.1)),
        context,
    );
    assert_eq!(
        engine.presentation(&store).drop_preview.unwrap().intent,
        DropIntent::InsideContainer { container }
    );
    engine.dispatch(
        &mut store,
        CanvasInput::PointerUp(pointer(250.0, 120.0, 1.2)),
        context,
    );
    assert_eq!(store.graph().nodes[&moving].container, Some(container));
    assert_eq!(
        store.graph().nodes[&container].sizing,
        NodeSizing::fixed(300.0, 240.0)
    );
}
