use jellyflow::*;

fn card(id: u64, x: f32, y: f32) -> Node {
    Node::new("card", CanvasPoint::new(x, y), ())
        .with_id(NodeId::from_u64(id))
        .with_fixed_size(CanvasSize::new(80., 40.))
}

fn fixture() -> (Graph, [NodeId; 5]) {
    let mut graph = Graph::new();
    let root = graph.add_node(card(1, 0., 100.));
    let a = graph.add_node(card(2, 180., 0.).with_branch_parent(root, 0));
    let b = graph.add_node(card(3, 180., 200.).with_branch_parent(root, 10));
    let owner =
        graph.add_node(card(4, 320., 100.).with_branch_summary(BranchSummary::new(root, [a, b])));
    let leaf = graph.add_node(card(5, 480., 100.).with_branch_parent(owner, 0));
    (graph, [root, a, b, owner, leaf])
}

fn derived(graph: &Graph) -> CanvasView {
    let mut view = CanvasView::new();
    view.set_structural_connectors(StructuralConnectorMode::derived(EdgeRoute::fork_spine()));
    view.sync_graph(graph);
    view
}

fn compare(view: &mut CanvasView, graph: &Graph, dirty: NodeId) {
    let mut delta = GraphDelta::default();
    delta.dirty_nodes.push(dirty);
    delta.hierarchy_changed = true;
    view.sync_delta(graph, &delta);
    let mut fresh = CanvasView::new();
    fresh.set_structural_connectors(view.structural_connectors());
    fresh.sync_graph(graph);
    fresh.set_focus_root(graph, view.focus_root());
    for &id in graph.nodes.keys() {
        assert_eq!(
            view.is_node_effectively_visible(id),
            fresh.is_node_effectively_visible(id)
        );
        assert_eq!(
            view.visible_endpoint_or_proxy(id),
            fresh.visible_endpoint_or_proxy(id)
        );
        assert_eq!(
            view.collapsed_descendant_count(id),
            fresh.collapsed_descendant_count(id)
        );
        assert_eq!(view.structural_route(id), fresh.structural_route(id));
    }
    let paint = |view: &mut CanvasView| {
        view.build_edge_paint_plan(graph, ViewSize::new(1000., 800.), &Default::default())
    };
    assert_eq!(paint(view), paint(&mut fresh));
}

#[test]
fn hidden_ranges_use_no_fold_counts_and_follow_focus_and_projection_changes() {
    let (mut graph, [root, a, b, owner, leaf]) = fixture();
    graph.add_edge(Edge::between_nodes(root, a).with_kind(EdgeKind::Structural));
    let mut view = derived(&graph);
    for (id, hidden) in [
        (owner, true),
        (owner, false),
        (a, true),
        (b, true),
        (root, true),
    ] {
        graph.nodes.get_mut(&id).unwrap().hidden = hidden;
        compare(&mut view, &graph, id);
        assert_eq!(view.collapsed_descendant_count(root), 0);
        if id == owner {
            assert!(view.is_node_effectively_visible(leaf));
        }
        if id == b {
            assert_eq!(view.visible_endpoint_or_proxy(leaf), Some(root));
        }
    }
    assert!(!view.is_node_effectively_visible(owner));
    assert_eq!(view.visible_endpoint_or_proxy(leaf), None);
    view.set_focus_root(&graph, Some(owner));
    assert!(view.is_node_effectively_visible(owner));
    graph.nodes.get_mut(&root).unwrap().branch_layout = Some(BranchLayoutMode::Left);
    compare(&mut view, &graph, root);
    graph.nodes.get_mut(&leaf).unwrap().sibling_order = 5;
    compare(&mut view, &graph, leaf);
    view.set_focus_root(&graph, None);
    for id in [root, a, b] {
        graph.nodes.get_mut(&id).unwrap().hidden = false;
        compare(&mut view, &graph, id);
    }
    view.set_structural_connectors(StructuralConnectorMode::ExplicitEdges);
    compare(&mut view, &graph, leaf);
    assert_eq!(
        view.build_edge_paint_plan(&graph, ViewSize::new(1000., 800.), &Default::default())
            .resting_edges
            .len(),
        1
    );
}

#[test]
fn derived_queries_follow_summary_owners_and_inherited_auto_wings() {
    let (mut graph, [root, _, _, owner, leaf]) = fixture();
    let parent =
        graph.add_node(card(6, -200., 100.).with_branch_layout(BranchLayoutMode::Bilateral));
    graph.nodes.get_mut(&root).unwrap().branch_parent = Some(parent);
    let mut view = derived(&graph);
    assert!(
        view.connected_neighborhood(&graph, [owner], 1, false)
            .nodes
            .contains(&root)
    );
    assert!(
        view.upstream_subgraph(&graph, [leaf], None)
            .nodes
            .contains(&parent)
    );
    assert!(
        view.downstream_subgraph(&graph, [root], None)
            .nodes
            .contains(&leaf)
    );
    assert_eq!(
        view.shortest_path(&graph, root, leaf),
        Some(vec![root, owner, leaf])
    );
    let before = view.structural_route(leaf).unwrap().endpoints;
    graph.nodes.get_mut(&root).unwrap().pos.x = -500.;
    compare(&mut view, &graph, root);
    assert_ne!(before, view.structural_route(leaf).unwrap().endpoints);
}

#[test]
fn underline_brace_uses_the_bottom_corner_and_culls_offscreen_paths() {
    let (mut graph, [_, _, _, owner, _]) = fixture();
    let mut view = derived(&graph);
    view.set_structural_connectors(StructuralConnectorMode::derived_with_attachment(
        EdgeRoute::fork_spine(),
        BranchAttachment::BottomUnderline {
            baseline_ratio: None,
            min_depth: 1,
            inset_px: 3.,
        },
    ));
    for y in [-900., 100., 900.] {
        graph.nodes.get_mut(&owner).unwrap().pos.y = y;
        view.sync_graph(&graph);
        let plan = view.build_edge_paint_plan_for_edges(&graph, &Default::default(), &[]);
        let path = plan.bracket_path(&plan.summary_brackets[0]).unwrap();
        assert_eq!(path.label.point, CanvasPoint::new(320., y + 37.));
        let controls: Vec<_> = path
            .commands
            .iter()
            .filter_map(|cmd| match cmd {
                PathCommand::CubicTo {
                    control1, control2, ..
                } => Some([control1.y, control2.y]),
                _ => None,
            })
            .flatten()
            .collect();
        assert!(controls.windows(2).all(|pair| pair[0] <= pair[1]));
        assert!(
            view.build_edge_paint_plan(&graph, ViewSize::new(60., 40.), &Default::default())
                .summary_brackets
                .is_empty()
        );
    }
}

#[test]
fn coincident_forks_keep_both_parents_and_underlines_have_finite_hit_exclusion() {
    let mut graph: Graph = Graph::new();
    let mut parents = Vec::new();
    for id in [1, 3] {
        let parent = graph.add_node(card(id, 0., 0.));
        parents.push(parent);
        graph.add_node(card(id + 1, 300., 150.).with_branch_parent(parent, 0));
    }
    let mut view = derived(&graph);
    let plan = view.build_edge_paint_plan_for_edges(&graph, &Default::default(), &[]);
    for parent in parents {
        assert_eq!(
            plan.shared_trunks
                .iter()
                .filter(|trunk| trunk.group.parent == parent)
                .map(|t| plan.trunk_commands(t).unwrap().len() / 2)
                .sum::<usize>(),
            2
        );
    }
    let mut graph: Graph = Graph::new();
    let parent = graph.add_node(card(1, 300., 0.));
    let child = graph.add_node(card(2, 10., 0.).with_branch_parent(parent, 1));
    let mut view = CanvasView::new();
    view.set_structural_connectors(StructuralConnectorMode::derived_with_attachment(
        EdgeRoute::Straight,
        BranchAttachment::BottomUnderline {
            baseline_ratio: None,
            min_depth: 0,
            inset_px: 0.,
        },
    ));
    view.sync_graph(&graph);
    assert_eq!(
        view.pick_view_edge(&graph, ViewPoint::new(50., 40.), 1.),
        None
    );
    assert_eq!(
        view.pick_view_edge(&graph, ViewPoint::new(160., 40.), 1.),
        Some(ViewEdgeId::Structural(child))
    );
}

#[test]
fn unilateral_drop_modes_offer_only_the_growth_side() {
    let mut graph: Graph = Graph::new();
    let parent = graph.add_node(card(1, 100., 100.));
    let view = derived(&graph);
    for (mode, allowed) in [
        (BranchLayoutMode::Right, BranchSide::Right),
        (BranchLayoutMode::IndentOutline, BranchSide::Right),
        (BranchLayoutMode::Left, BranchSide::Left),
    ] {
        let mut policy = CanvasProfile::spatial_hypertext().drop;
        policy.orientation = mode;
        let probe = |x, config| {
            evaluate_drop_zone(
                &graph,
                &view,
                CanvasPoint::new(x, 120.),
                DragSubject::External("card"),
                &Default::default(),
                &Default::default(),
                config,
                ModifiersState::default(),
                1.,
            )
        };
        let badges = probe(140., policy);
        assert_eq!(
            badges
                .side_badges_iter()
                .map(|b| b.side)
                .collect::<Vec<_>>(),
            [allowed]
        );
        for (x, side) in [(46., BranchSide::Left), (234., BranchSide::Right)] {
            assert_eq!(
                probe(x, policy).intent == DropIntent::AsChild { parent, side },
                allowed == side
            );
        }
        policy.child_zone = ChildDropZoneMode::BodyEdgeRatio(0.3);
        for (x, side) in [(101., BranchSide::Left), (179., BranchSide::Right)] {
            assert_eq!(
                probe(x, policy).intent == DropIntent::AsChild { parent, side },
                allowed == side
            );
        }
    }
}

#[test]
fn structural_drag_release_on_blank_canvas_immediately_clears_hover() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(card(1, 100., 180.));
    let child = graph.add_node(card(2, 400., 100.).with_branch_parent(root, 0));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::new(
        CanvasProfile::mindmap().with_derived_structural_connectors(EdgeRoute::fork_spine()),
    );
    let size = ViewSize::new(1000., 800.);
    let mount = engine.begin_frame(&store, size);
    engine.finish_frame(&store, mount, []);
    let sample = |x, y| {
        PointerSample::new(
            ViewPoint::new(x, y),
            PointerButton::Left,
            ModifiersState::default(),
            size,
            0.,
            1,
        )
    };
    let hit = sample(300., 120.);
    let blank = sample(600., 500.);
    for input in [
        CanvasInput::PointerMove(hit),
        CanvasInput::PointerDown(hit),
        CanvasInput::PointerMove(blank),
    ] {
        engine.dispatch(&mut store, input, InputContext::default());
    }
    assert_eq!(
        engine.presentation(&store).hovered_structural_branch,
        Some(child)
    );
    let effects = engine.dispatch(
        &mut store,
        CanvasInput::PointerUp(blank),
        InputContext::default(),
    );
    assert!(effects.events.iter().any(|event| matches!(
        event,
        CanvasEvent::HoverChanged {
            structural_branch: None,
            ..
        }
    )));
    assert_eq!(engine.presentation(&store).hovered_structural_branch, None);
}

#[test]
fn a_summary_above_its_sector_uses_the_facing_edge() {
    let (mut graph, [_, _, _, owner, _]) = fixture();
    graph.nodes.get_mut(&owner).unwrap().pos = CanvasPoint::new(180., -200.);
    let mut view = derived(&graph);
    let plan = view.build_edge_paint_plan_for_edges(&graph, &Default::default(), &[]);
    let bracket = &plan.summary_brackets[0];
    assert_eq!(bracket.side, HandlePosition::Top);
    assert_eq!(
        plan.bracket_path(bracket).unwrap().label.point,
        CanvasPoint::new(220., -160.)
    );
    assert!(
        plan.bracket_path(bracket)
            .unwrap()
            .to_owned()
            .conservative_bounds()
            .unwrap()
            .bottom()
            <= 0.
    );
}

#[test]
fn hidden_summary_proxy_loses_its_edge_when_the_leaf_becomes_hidden() {
    let (mut graph, [root, a, b, _, leaf]) = fixture();
    for id in [a, b] {
        graph.nodes.get_mut(&id).unwrap().hidden = true;
    }
    let other = graph.add_node(card(9, 600., 100.));
    let edge = graph.add_edge(Edge::between_nodes(leaf, other));
    let mut view = derived(&graph);
    assert_eq!(
        view.resolve_edge_route(&graph, edge)
            .unwrap()
            .effective_source,
        root
    );
    for hidden in [true, false] {
        graph.nodes.get_mut(&leaf).unwrap().hidden = hidden;
        compare(&mut view, &graph, leaf);
        assert_eq!(view.resolve_edge_route(&graph, edge).is_none(), hidden);
    }
}

#[test]
fn vertical_auto_summary_uses_opposite_brace_and_card_normals() {
    let (mut graph, [_, _, _, owner, _]) = fixture();
    let node = graph.nodes.get_mut(&owner).unwrap();
    node.branch_connector = Some(
        BranchConnectorStyle::new()
            .with_attachment(BranchAttachment::Floating(FloatingStrategy::VerticalAuto)),
    );
    for (y, side, apex) in [
        (-200., HandlePosition::Top, -160.),
        (400., HandlePosition::Bottom, 400.),
    ] {
        graph.nodes.get_mut(&owner).unwrap().pos = CanvasPoint::new(180., y);
        let mut view = derived(&graph);
        let plan = view.build_edge_paint_plan_for_edges(&graph, &Default::default(), &[]);
        let bracket = &plan.summary_brackets[0];
        assert_eq!(bracket.side, side);
        assert_eq!(
            plan.bracket_path(bracket).unwrap().label.point,
            CanvasPoint::new(220., apex)
        );
    }
}

#[test]
fn vertical_auto_summary_between_targets_keeps_horizontal_growth() {
    let (mut graph, [_, _, _, owner, _]) = fixture();
    let summary = graph.nodes.get_mut(&owner).unwrap();
    summary.pos = CanvasPoint::new(250., 159.);
    summary.branch_connector = Some(
        BranchConnectorStyle::new()
            .with_attachment(BranchAttachment::Floating(FloatingStrategy::VerticalAuto)),
    );
    let mut view = derived(&graph);
    let plan = view.build_edge_paint_plan_for_edges(&graph, &Default::default(), &[]);
    let bracket = &plan.summary_brackets[0];
    assert_eq!(bracket.side, HandlePosition::Right);
    assert!(
        plan.bracket_path(bracket)
            .unwrap()
            .to_owned()
            .conservative_bounds()
            .unwrap()
            .left()
            >= 260.
    );
}
