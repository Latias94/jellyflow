use jellyflow::*;

fn card(id: u64, x: f32, y: f32) -> Node {
    Node::new("card", CanvasPoint::new(x, y), ())
        .with_id(NodeId::from_u64(id))
        .with_fixed_size(CanvasSize::new(80., 40.))
}

fn fixture() -> (Graph, [NodeId; 5]) {
    let mut graph = Graph::new();
    let root = graph.add_node(card(1, 0., 100.));
    let first = graph.add_node(
        card(2, 180., 0.)
            .with_branch_parent(root, 1)
            .with_branch_side(BranchSide::Right),
    );
    let last = graph.add_node(
        card(3, 180., 200.)
            .with_branch_parent(root, 3)
            .with_branch_side(BranchSide::Right),
    );
    let owner = graph.add_node(
        card(4, 320., 100.).with_branch_summary(BranchSummary::new(root, [first, last, first])),
    );
    let leaf = graph.add_node(card(5, 480., 100.).with_branch_parent(owner, 0));
    (graph, [root, first, last, owner, leaf])
}

#[test]
fn hierarchy_is_exclusive_acyclic_and_contiguous_on_one_wing() {
    let (mut graph, [root, first, last, owner, leaf]) = fixture();
    let mut store = GraphStore::new(graph.clone());
    assert!(store.reparent_branch(owner, Some(root), 2, None).is_err());
    assert!(store.reparent_branch(root, Some(leaf), 2, None).is_err());
    assert!(
        store
            .set_branch_summary(first, Some(BranchSummary::new(root, [last])))
            .is_err()
    );
    assert!(
        store
            .set_branch_summary(root, Some(BranchSummary::new(owner, [leaf])))
            .is_err()
    );
    assert!(
        store
            .set_branch_summary(owner, Some(BranchSummary::new(root, [])))
            .is_err()
    );
    assert!(
        store
            .add_node(
                card(9, 0., 0.)
                    .with_branch_parent(root, 4)
                    .with_branch_summary(BranchSummary::new(root, [first]))
            )
            .is_err()
    );
    assert!(
        store
            .transaction(|tx| tx.merge_node_topology(root, leaf, Default::default()))
            .is_err()
    );
    graph.nodes.get_mut(&root).unwrap().branch_parent = Some(leaf);
    assert!(graph.validate().is_err());
    graph.nodes.get_mut(&root).unwrap().branch_parent = None;
    let gap = graph.add_node(
        card(6, 0., 0.)
            .with_branch_parent(root, 2)
            .with_branch_side(BranchSide::Right),
    );
    assert!(graph.validate().is_err());
    graph.nodes.get_mut(&gap).unwrap().branch_side = BranchSide::Left;
    graph.validate().unwrap();
    graph.nodes.get_mut(&last).unwrap().branch_side = BranchSide::Left;
    assert!(graph.validate().is_err());
}

#[test]
fn pruning_is_indexed_reversible_and_atomic() {
    let (graph, [root, first, last, owner, leaf]) = fixture();
    let mut store = GraphStore::new(graph.clone());
    let mut roots = Vec::new();
    store.for_each_branch_child(None, &mut |id| roots.push(id));
    assert_eq!(roots, [root]);
    let result = store.transaction(|tx| {
        tx.delete([first], []);
        let mut owners = Vec::new();
        tx.as_source()
            .for_each_summary_for_target(first, &mut |id| owners.push(id));
        assert!(owners.is_empty());
        tx.reparent_branch(root, Some(leaf), 1, None)
    });
    assert!(result.is_err());
    assert_eq!(store.graph(), &graph);
    for action in 0..5 {
        let outcome = store
            .try_transaction_receipt::<StoreError>(|tx| {
                match action {
                    0 => {
                        tx.delete([first], []);
                    }
                    1 => {
                        tx.reparent_branch(first, Some(last), 1, None)?;
                    }
                    2 => {
                        tx.reparent_branch(first, Some(root), 1, Some(BranchSide::Left))?;
                    }
                    3 => {
                        tx.merge_node_topology(first, last, Default::default())?;
                    }
                    _ => {
                        tx.delete([root], []);
                    }
                }
                Ok(())
            })
            .unwrap();
        let ApplyOutcome::Applied(receipt) = outcome else {
            panic!()
        };
        assert!(receipt.delta.dirty_nodes.contains(&owner));
        assert!(receipt.delta.hierarchy_changed);
        assert_eq!(
            store.node(owner).unwrap().branch_summary.cloned(),
            (action != 4).then(|| BranchSummary::new(root, [last]))
        );
        assert_eq!(store.node(leaf).unwrap().branch_parent, Some(owner));
        let after = store.graph().clone();
        assert!(store.undo());
        assert_eq!(store.graph(), &graph);
        assert!(store.redo());
        assert_eq!(store.graph(), &after);
        assert!(store.undo());
    }
    let mut raw = graph;
    raw.remove_node(first);
    raw.remove_node(last);
    assert!(raw.nodes[&owner].branch_summary.is_none());
    raw.validate().unwrap();
}

#[test]
fn clipboard_remaps_partial_ranges_and_rejects_corruption() {
    let (mut graph, [root, first, last, owner, _]) = fixture();
    let style = BranchConnectorStyle::new().with_route(EdgeRoute::fork_spine());
    graph.nodes.get_mut(&owner).unwrap().branch_connector = Some(style);
    let mut store = GraphStore::new(graph);
    let mut clip = store.copy_subgraph([root, first, owner]);
    let (ids, _) = store
        .paste_subgraph(&mut clip, CanvasPoint::default())
        .unwrap();
    let copied = store.node(ids[2]).unwrap();
    assert_eq!(copied.branch_connector, Some(style));
    assert_eq!(
        copied.branch_summary,
        Some(&BranchSummary::new(ids[0], [ids[1]]))
    );
    assert!(
        store.copy_subgraph([owner]).nodes[0]
            .branch_summary
            .is_none()
    );
    clip.nodes[2].branch_summary = Some(BranchSummary::new(root, [last]));
    assert!(
        store
            .paste_subgraph(&mut clip, CanvasPoint::default())
            .is_err()
    );
    clip.nodes[2].branch_summary = Some(BranchSummary::new(root, [first]));
    clip.nodes[2].branch_parent = Some(root);
    assert!(
        store
            .paste_subgraph(&mut clip, CanvasPoint::default())
            .is_err()
    );
}

fn derived(source: &dyn GraphSource) -> CanvasView {
    let mut view = CanvasView::new();
    view.set_structural_connectors(StructuralConnectorMode::derived(EdgeRoute::fork_spine()));
    view.sync_graph(source);
    view
}

#[test]
fn summaries_follow_visibility_focus_and_live_geometry() {
    let (mut graph, [root, first, last, owner, leaf]) = fixture();
    let outside = graph.add_node(card(6, -180., 100.));
    let edge = graph.add_edge(Edge::reference(leaf, outside));
    let mut view = derived(&graph);
    assert_eq!(
        view.build_outline_projection()
            .iter()
            .map(|row| row.node)
            .collect::<Vec<_>>(),
        [root, first, last, owner, leaf, outside]
    );
    let mut presentation = InteractionPresentation::default();
    let initial = view.build_edge_paint_plan_for_edges(&graph, &presentation, &[]);
    assert_eq!(initial.summary_brackets.len(), 1);
    presentation.dragging_nodes.insert(last);
    presentation.drag_delta = CanvasPoint::new(15., 100.);
    let live = view.build_edge_paint_plan_for_edges(&graph, &presentation, &[]);
    assert_ne!(
        initial.bracket_path(&initial.summary_brackets[0]),
        live.bracket_path(&live.summary_brackets[0])
    );
    view.set_view_collapsed(&graph, root, Some(true));
    assert_eq!(view.collapsed_descendant_count(root), 4);
    assert_eq!(view.visible_endpoint_or_proxy(leaf), Some(root));
    view.set_view_collapsed(&graph, root, None);
    view.set_focus_root(&graph, Some(root));
    assert!(view.is_node_effectively_visible(owner));
    view.set_focus_root(&graph, Some(owner));
    assert_eq!(view.build_outline_projection()[0].depth, 0);
    assert!(
        view.build_edge_paint_plan_for_edges(&graph, &presentation, &[])
            .summary_brackets
            .is_empty()
    );
    view.set_focus_root(&graph, None);
    for (id, hidden) in [(first, true), (last, true), (first, false)] {
        graph.nodes.get_mut(&id).unwrap().hidden = hidden;
        let mut delta = GraphDelta::default();
        delta.dirty_nodes.push(id);
        delta.hierarchy_changed = true;
        view.sync_delta(&graph, &delta);
        let mut full = derived(&graph);
        assert_eq!(
            view.build_outline_projection(),
            full.build_outline_projection()
        );
        assert_eq!(
            view.visible_endpoint_or_proxy(leaf),
            full.visible_endpoint_or_proxy(leaf)
        );
        let paint = |view: &mut CanvasView| {
            view.build_edge_paint_plan_for_edges(&graph, &Default::default(), &[edge])
        };
        assert_eq!(paint(&mut view), paint(&mut full));
        if id == last {
            assert_eq!(view.visible_endpoint_or_proxy(leaf), Some(root));
            assert!(
                paint(&mut view)
                    .resting_edges
                    .iter()
                    .any(|item| item.proxied && item.effective_source == root)
            );
        }
    }
}

#[test]
fn inherited_underline_paints_full_width_and_excludes_decoration_from_hits() {
    let (mut graph, [root, first, _, _, _]) = fixture();
    let narrow = graph.add_node(
        card(7, 400., 0.)
            .with_fixed_size(CanvasSize::new(8., 40.))
            .with_branch_parent(first, 0),
    );
    let mut store = GraphStore::new(graph);
    let mut view = derived(&store);
    let style = BranchConnectorStyle::new()
        .with_attachment(BranchAttachment::bottom_underline(1))
        .with_route(EdgeRoute::MindmapBranch {
            curvature: 0.5,
            underline: true,
        });
    let before = store.revisions();
    let ApplyOutcome::Applied(receipt) = store
        .try_transaction_receipt::<StoreError>(|tx| {
            tx.apply_changes(&[GraphChange::SetBranchConnector {
                node: root,
                connector: Some(style),
            }])?;
            Ok(())
        })
        .unwrap()
    else {
        panic!()
    };
    assert!(receipt.revisions.geometry > before.geometry);
    assert_eq!(receipt.revisions.topology, before.topology);
    view.sync_delta(&store, &receipt.delta);
    let full = derived(&store);
    for id in [first, narrow] {
        assert_eq!(view.structural_route(id), full.structural_route(id));
    }
    let route = view.structural_route(narrow).unwrap();
    assert_eq!(route.endpoints.source.point, CanvasPoint::new(260., 40.));
    assert_eq!(
        route.flattened.segments.last().unwrap().to,
        CanvasPoint::new(400., 40.)
    );
    assert_eq!(
        route.path.commands.last(),
        Some(&PathCommand::LineTo(CanvasPoint::new(408., 40.)))
    );
    assert_eq!(
        route
            .path
            .commands
            .iter()
            .filter(|command| matches!(command, PathCommand::LineTo(_)))
            .count(),
        1
    );
    assert!(route.bounds.right() >= 408.);
    assert_eq!(
        view.pick_view_edge(&store, ViewPoint::new(404., 40.), 1.),
        None
    );
    assert_eq!(
        view.pick_view_edge(&store, ViewPoint::new(240., 40.), 1.),
        None
    );
    assert_eq!(
        view.pick_view_edge(&store, ViewPoint::new(330., 40.), 1.),
        Some(ViewEdgeId::Structural(narrow))
    );
    store
        .set_branch_connector(
            first,
            Some(BranchConnectorStyle::new().with_attachment(BranchAttachment::SideCenter)),
        )
        .unwrap();
    view.sync_graph(&store);
    assert_eq!(
        view.structural_route(narrow)
            .unwrap()
            .endpoints
            .source
            .point
            .y,
        20.
    );
    assert!(store.undo());
    assert!(store.undo());
    assert_eq!(store.node(root).unwrap().branch_connector, None);
}

#[test]
fn floating_anchors_disable_fork_trunks() {
    let (mut graph, [root, first, last, _, _]) = fixture();
    let floating = BranchAttachment::Floating(FloatingStrategy::RectIntersection);
    graph.nodes.get_mut(&root).unwrap().branch_connector =
        Some(BranchConnectorStyle::new().with_attachment(floating));
    let mut view = derived(&graph);
    let plan = view.build_edge_paint_plan_for_edges(&graph, &Default::default(), &[]);
    assert!(plan.shared_trunks.is_empty());
    for child in [first, last] {
        assert!(
            view.structural_route(child)
                .unwrap()
                .trunk_segment
                .is_none()
        );
        assert!(
            plan.resting_edges
                .iter()
                .any(|item| item.target == child && item.trunk_group.is_none())
        );
    }
}
